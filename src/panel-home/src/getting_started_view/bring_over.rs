use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, FontWeight,
    InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, ScrollStrategy,
    StatefulInteractiveElement as _, Styled as _, Subscription, UniformListScrollHandle, Window,
    div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_i18n::FluentArgs;
use hikari_settings::{MemoryStorage, SettingValue, Settings};
use hikari_settings_import::{
    RowView, SettingsImportController, SettingsImportStore, SharedMacroProblemFn, program_folder,
};
use hikari_shell::controls::{CheckBox, Segment, SegmentedButtons, TextField};
use hikari_shell::widgets::icon;
use hikari_shell::{
    LocaleDirectionExt as _, SettingsHandle, active_theme, colour_to_rgba, type_role_size,
};

use super::{GettingStartedView, tr};
use crate::home_view::direction;

pub(super) const INTERPRETATION: &str = "import.interpretation";
const ROW_HEIGHT: f32 = 28.0;
const VALUE_COLUMN: f32 = 160.0;
const STATUS_COLUMN: f32 = 84.0;

type Importer = SettingsImportController<Settings<MemoryStorage>>;

/// Qt's `SettingsImport` behind Getting started's "Bring over" page. The importer reads a copy of
/// the stored settings; what it stages takes effect at the next start.
pub(super) struct BringOver {
    pub(super) names: Vec<String>,
    importer: Importer,
    pub(super) problem: String,
    conflicts_only: bool,
    search: String,
    search_field: Option<(Entity<InputState>, Subscription)>,
    current: Option<usize>,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl BringOver {
    pub(super) fn discover(
        user_folder: &Path,
        renderers: &[String],
        macro_problem: SharedMacroProblemFn,
        cx: &mut App,
    ) -> Option<Self> {
        let stored = cx
            .try_global::<SettingsHandle>()
            .and_then(|settings| {
                Some(
                    settings
                        .0
                        .read(cx)
                        .file_store()?
                        .files()
                        .to_memory_storage(),
                )
            })
            .unwrap_or_default();
        let mut store = SettingsImportStore::for_user_folder(Settings::new(stored), user_folder);
        let renderers = renderers.to_vec();
        store.renderer_installed = Some(Arc::new(move |name| renderers.iter().any(|r| r == name)));
        store.macro_problem = Some(macro_problem);
        let candidates =
            SettingsImportStore::<Settings<MemoryStorage>>::default_candidates(&program_folder());
        let mut importer = SettingsImportController::new(Some(store), candidates);
        importer.discover(&[]);
        let roots = importer.roots();
        let first = roots.first()?.path.clone();
        let mut names: Vec<String> = Vec::new();
        for root in &roots {
            if !names.contains(&root.name) {
                names.push(root.name.clone());
            }
        }
        let problem = if importer.choose(&first) {
            String::new()
        } else {
            importer.status().to_owned()
        };
        let mut bring = Self {
            names,
            importer,
            problem,
            conflicts_only: true,
            search: String::new(),
            search_field: None,
            current: None,
            list_focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        };
        bring.reset();
        Some(bring)
    }

    pub(super) fn chosen_values(&self) -> BTreeMap<String, SettingValue> {
        if self.importer.plan().is_none() {
            return BTreeMap::new();
        }
        self.importer.chosen_values()
    }

    pub(super) fn interpretation(&self) -> i64 {
        i64::from(self.importer.interpretation())
    }

    pub(super) fn shows_interpretation(&self) -> bool {
        self.importer.ambiguous_encoding() || self.importer.interpretation() > 0
    }

    pub(super) fn set_interpretation(&mut self, index: usize) {
        self.importer
            .set_interpretation(i32::try_from(index).unwrap_or(0));
        self.reset();
    }

    pub(super) fn read_again(&mut self) {
        let root = self.importer.root().map(|p| p.display().to_string());
        self.problem = match root {
            Some(root) if self.importer.choose(&root) => String::new(),
            _ => self.importer.status().to_owned(),
        };
        self.reset();
    }

    fn reset(&mut self) {
        self.conflicts_only = true;
        self.search.clear();
        self.search_field = None;
        self.current = (!self.shown_rows().is_empty()).then_some(0);
    }

    /// Qt's `importChosenBut`: stages every chosen row except the settings the later pages set.
    pub(super) fn import(&mut self, pages: &BTreeSet<String>) -> bool {
        let staged = self.importer.import_chosen_but(pages);
        if !staged {
            self.problem = self.importer.status().to_owned();
        }
        staged
    }

    fn rows(&self) -> Vec<RowView> {
        self.importer.rows()
    }

    fn conflicts(&self) -> Vec<RowView> {
        self.rows().into_iter().filter(|r| r.selectable).collect()
    }

    fn shown_rows(&self) -> Vec<RowView> {
        let needle = self.search.trim().to_lowercase();
        let rows = if self.conflicts_only {
            self.conflicts()
        } else {
            self.rows()
        };
        rows.into_iter()
            .filter(|r| {
                needle.is_empty()
                    || [&r.key, &r.destination, &r.value, &r.current, &r.source]
                        .iter()
                        .any(|t| t.to_lowercase().contains(&needle))
            })
            .collect()
    }

    fn choose_shown(&mut self, on: bool) {
        for row in self.shown_rows() {
            if row.selectable {
                self.importer.set_chosen(&row.id, on);
            }
        }
    }

    fn toggle(&mut self, row: &RowView) {
        if row.selectable {
            let chosen = self.importer.chosen().contains(&row.id);
            self.importer.set_chosen(&row.id, !chosen);
        }
    }
}

fn status_of(row: &RowView, cx: &App) -> String {
    let id = if row.selectable {
        "settings-import-conflict"
    } else {
        match row.disposition.as_str() {
            "unchanged" | "missing" => "settings-import-same",
            "unresolved" => "settings-import-unresolved",
            "read" => "settings-import-file-read",
            _ => "settings-import-not-here",
        }
    };
    tr(id, cx)
}

fn tr_args(id: &str, args: &[(&str, String)], cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    cx.global::<hikari_shell::I18nHandle>()
        .0
        .read(cx)
        .format(id, &fluent)
}

fn details(row: Option<&RowView>, cx: &App) -> String {
    let Some(row) = row else {
        return tr("settings-import-choose-a-row-to-see", cx);
    };
    let mut first = format!("{} › {}", row.source, row.key);
    if !row.raw.is_empty() {
        first.push_str(&format!(" = {}", row.raw));
    }
    if !row.destination.is_empty() {
        first.push_str(&format!("  →  {}", row.destination));
    }
    let paths = (!row.paths.is_empty()).then(|| {
        tr_args(
            "settings-import-paths-not-found-kept-as",
            &[("arg1", row.paths.join(", "))],
            cx,
        )
    });
    [Some(first), Some(row.reason.clone()), paths]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

impl GettingStartedView {
    fn bring_over_mut(&mut self) -> Option<&mut BringOver> {
        self.imported.as_mut()
    }

    pub(super) fn render_import_extras(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let search = self.render_search(window, cx);
        let Some(bring) = self.imported.as_ref().filter(|_| self.importing) else {
            return Vec::new();
        };
        let roles = active_theme(cx).roles;
        let mut out = Vec::new();
        if !bring.problem.is_empty() {
            out.push(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_start()
                    .gap(px(8.0))
                    .children(
                        icon(
                            "notice-error",
                            14.0,
                            roles.danger(),
                            roles.danger(),
                            window,
                            cx,
                        )
                        .map(|img| div().mt(px(2.0)).flex_none().child(img)),
                    )
                    .child(
                        div()
                            .id("import-problem")
                            .role(Role::Alert)
                            .aria_label(bring.problem.clone())
                            .flex_1()
                            .min_w_0()
                            .text_color(colour_to_rgba(roles.danger()))
                            .child(bring.problem.clone()),
                    )
                    .child(self.render_link(
                        "read-again",
                        "refresh",
                        tr("getting-started-read-again", cx),
                        |this, _, cx| {
                            if let Some(bring) = this.bring_over_mut() {
                                bring.read_again();
                            }
                            cx.notify();
                        },
                        cx,
                    ))
                    .into_any_element(),
            );
        }
        if bring.shows_interpretation() {
            let items = vec![
                tr("settings-import-choose", cx),
                tr("settings-import-latin-1-iso-8859-1", cx),
                tr("settings-import-windows-1252", cx),
            ];
            let name = tr("settings-import-files-that-are-not-utf", cx);
            out.push(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(name.clone())
                    .child(self.render_choice(INTERPRETATION, name, items, 200.0, true, cx))
                    .into_any_element(),
            );
        }
        out.push(self.render_review(bring, search, cx));
        out
    }

    fn render_review(
        &self,
        bring: &BringOver,
        search: AnyElement,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let conflicts = bring.conflicts().len();
        let all = bring.rows().len();
        let shown = bring.shown_rows();
        let current = bring.current.filter(|i| *i < shown.len());
        let view = cx.weak_entity();
        let filter = SegmentedButtons::new(
            "settings-import-filter",
            vec![
                Segment::new(tr_args(
                    "settings-import-conflicts",
                    &[("arg1", conflicts.to_string())],
                    cx,
                )),
                Segment::new(tr_args(
                    "settings-import-all",
                    &[("arg1", all.to_string())],
                    cx,
                )),
            ],
            usize::from(!bring.conflicts_only),
        )
        .on_activate(move |index, _, cx| {
            let _ = view.update(cx, |this, cx| {
                if let Some(bring) = this.bring_over_mut() {
                    bring.conflicts_only = index == 0;
                    bring.current = (!bring.shown_rows().is_empty()).then_some(0);
                }
                cx.notify();
            });
        });
        let summary = tr_args(
            "settings-import-of-chosen",
            &[
                ("arg1", bring.importer.chosen_ids().len().to_string()),
                ("arg2", conflicts.to_string()),
            ],
            cx,
        );
        let toolbar = div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(10.0))
            .mt(px(6.0))
            .child(div().flex_none().child(filter))
            .child(search)
            .child(div().flex_1())
            .child(
                div()
                    .text_color(colour_to_rgba(roles.muted()))
                    .child(summary),
            );
        let header_cell = |text: String, width: Option<f32>| {
            let cell = div()
                .text_color(colour_to_rgba(roles.muted()))
                .truncate()
                .child(text);
            match width {
                Some(w) => cell.w(px(w)).flex_none(),
                None => cell.flex_1().min_w_0(),
            }
        };
        let header = div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_none()
            .items_center()
            .gap(px(10.0))
            .h(px(ROW_HEIGHT))
            .px(px(10.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_b_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(div().w(px(16.0)).flex_none())
            .child(header_cell(tr("settings-import-setting", cx), None))
            .child(header_cell(
                tr("settings-import-legacy", cx),
                Some(VALUE_COLUMN),
            ))
            .child(header_cell(
                tr("settings-import-now", cx),
                Some(VALUE_COLUMN),
            ))
            .child(header_cell(
                tr("settings-import-status", cx),
                Some(STATUS_COLUMN),
            ));
        let list: AnyElement = if shown.is_empty() {
            let empty = if bring.conflicts_only && bring.search.is_empty() {
                "settings-import-no-conflicts-the-legacy-settings"
            } else {
                "settings-import-nothing-matches"
            };
            div()
                .flex_1()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .justify_center()
                .text_color(colour_to_rgba(roles.muted()))
                .child(tr(empty, cx))
                .into_any_element()
        } else {
            uniform_list(
                "settings-import-rows",
                shown.len(),
                cx.processor(|this, range: Range<usize>, window, cx| {
                    this.render_review_rows(range, window, cx)
                }),
            )
            .track_scroll(&bring.scroll)
            .flex_1()
            .into_any_element()
        };
        let frame = div()
            .id("settings-import-frame")
            .role(Role::List)
            .aria_label(tr("settings-import-settings-to-review", cx))
            .track_focus(&bring.list_focus)
            .on_key_down(cx.listener(Self::on_review_key))
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(140.0))
            .p(px(1.0))
            .bg(colour_to_rgba(roles.field()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .child(header)
            .child(list);
        let details = div()
            .flex_none()
            .h(px(68.0))
            .px(px(10.0))
            .py(px(8.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .overflow_hidden()
            .child(
                div()
                    .line_clamp(3)
                    .child(details(current.and_then(|i| shown.get(i)), cx)),
            );
        let links = div()
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(16.0))
            .child(self.render_link(
                "settings-import-proposed",
                "restore-default",
                tr("settings-import-proposed-choice", cx),
                |this, _, cx| {
                    if let Some(bring) = this.bring_over_mut() {
                        bring.importer.choose_all("proposed", true);
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(self.render_link(
                "settings-import-all-conflicts",
                "select-all",
                tr("settings-import-all-conflicts", cx),
                |this, _, cx| {
                    if let Some(bring) = this.bring_over_mut() {
                        bring.choose_shown(true);
                    }
                    cx.notify();
                },
                cx,
            ))
            .child(self.render_link(
                "settings-import-none",
                "clear",
                tr("settings-import-none", cx),
                |this, _, cx| {
                    if let Some(bring) = this.bring_over_mut() {
                        bring.choose_shown(false);
                    }
                    cx.notify();
                },
                cx,
            ));
        div()
            .flex()
            .flex_col()
            .flex_1()
            .min_h(px(140.0))
            .gap(px(6.0))
            .child(toolbar)
            .child(frame)
            .child(details)
            .child(links)
            .into_any_element()
    }

    fn render_review_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let Some(bring) = self.imported.as_ref() else {
            return Vec::new();
        };
        let roles = active_theme(cx).roles;
        let shown = bring.shown_rows();
        let chosen = bring.importer.chosen().clone();
        let current = bring.current;
        range
            .filter_map(|index| shown.get(index).cloned().map(|row| (index, row)))
            .map(|(index, row)| {
                let highlighted = current == Some(index);
                let ink = if row.selectable {
                    roles.text()
                } else {
                    roles.muted()
                };
                let (chip_border, chip_ink) = if row.selectable {
                    (roles.accent(), roles.text())
                } else if row.disposition == "unresolved" {
                    (roles.warning(), roles.warning())
                } else {
                    (roles.line(), roles.muted())
                };
                let name = if row.destination.is_empty() {
                    row.key.clone()
                } else {
                    row.destination.clone()
                };
                let toggled = row.clone();
                let view = cx.weak_entity();
                let choose = CheckBox::new(("settings-import-choose", index), "")
                    .aria_label(name.clone())
                    .checked(chosen.contains(&row.id))
                    .disabled(!row.selectable)
                    .no_focus()
                    .on_toggle(move |_, _, cx| {
                        let _ = view.update(cx, |this, cx| {
                            if let Some(bring) = this.bring_over_mut() {
                                bring.toggle(&toggled);
                            }
                            cx.notify();
                        });
                        cx.stop_propagation();
                    });
                div()
                    .id(("settings-import-row", index))
                    .role(Role::ListItem)
                    .aria_label(format!("{name}, {}", status_of(&row, cx)))
                    .aria_selected(highlighted)
                    .relative()
                    .w_full()
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_center()
                    .gap(px(10.0))
                    .h(px(ROW_HEIGHT))
                    .px(px(10.0))
                    .text_color(colour_to_rgba(ink))
                    .when(highlighted, |d| {
                        d.bg(colour_to_rgba(roles.select())).child(
                            div()
                                .absolute()
                                .left_0()
                                .top_0()
                                .bottom_0()
                                .w(px(3.0))
                                .bg(colour_to_rgba(roles.accent())),
                        )
                    })
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        let focus = this.bring_over_mut().map(|bring| {
                            bring.current = Some(index);
                            bring.list_focus.clone()
                        });
                        if let Some(focus) = focus {
                            window.focus(&focus, cx);
                        }
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(22.0))
                            .flex_none()
                            .map(|d| super::margin_start(d, -6.0, cx))
                            .when(!row.selectable, |d| d.opacity(0.4))
                            .child(choose),
                    )
                    .child(div().flex_1().min_w_0().truncate().child(name))
                    .child(
                        div()
                            .w(px(VALUE_COLUMN))
                            .flex_none()
                            .truncate()
                            .child(row.value.clone()),
                    )
                    .child(
                        div()
                            .w(px(VALUE_COLUMN))
                            .flex_none()
                            .truncate()
                            .child(row.current.clone()),
                    )
                    .child(
                        div()
                            .w(px(STATUS_COLUMN))
                            .flex_none()
                            .flex()
                            .flex_row_for(direction(cx))
                            .child(
                                div()
                                    .flex()
                                    .flex_none()
                                    .flex_row_for(direction(cx))
                                    .items_center()
                                    .justify_center()
                                    .h(px(20.0))
                                    .px(px(6.0))
                                    .rounded(px(2.0))
                                    .bg(colour_to_rgba(roles.panel()))
                                    .border_1()
                                    .border_color(colour_to_rgba(chip_border))
                                    .text_size(type_role_size(11.0))
                                    .text_color(colour_to_rgba(chip_ink))
                                    .when(row.selectable, |d| d.font_weight(FontWeight::SEMIBOLD))
                                    .child(status_of(&row, cx)),
                            ),
                    )
                    .into_any_element()
            })
            .collect()
    }

    fn render_search(&mut self, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let label = tr("settings-import-search-settings", cx);
        let Some(bring) = self.imported.as_mut() else {
            return div().into_any_element();
        };
        let (field, _) = bring.search_field.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(label.clone()));
            let edits = cx.subscribe(&field, |this: &mut Self, field, event, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let typed = field.read(cx).value().to_string();
                if let Some(bring) = this.bring_over_mut() {
                    bring.search = typed;
                    bring.current = (!bring.shown_rows().is_empty()).then_some(0);
                }
                cx.notify();
            });
            (field, edits)
        });
        div()
            .flex_none()
            .w(px(240.0))
            .child(TextField::new("settings-import-search", field).aria_label(label))
            .into_any_element()
    }

    fn on_review_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(bring) = self.bring_over_mut() else {
            return;
        };
        let shown = bring.shown_rows();
        if shown.is_empty() {
            return;
        }
        let last = shown.len() - 1;
        let at = bring.current.unwrap_or(0).min(last);
        match event.keystroke.key.as_str() {
            "down" => bring.current = Some((at + 1).min(last)),
            "up" => bring.current = Some(at.saturating_sub(1)),
            "space" => bring.toggle(&shown[at]),
            _ => return,
        }
        if let Some(index) = bring.current {
            bring.scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
        cx.stop_propagation();
        cx.notify();
    }
}
