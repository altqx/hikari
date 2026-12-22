use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::Range;
use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyElement, App, ClickEvent, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, KeyDownEvent, ParentElement as _, ScrollStrategy, StatefulInteractiveElement as _,
    Styled as _, UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px,
    uniform_list,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{MemoryStorage, SettingValue, Settings, WindowId};
use hikari_settings_import::{RowView, SettingsImportController, SettingsImportStore};
use hikari_shell::widgets::icon;
use hikari_shell::{
    LocaleDirectionExt as _, SettingsHandle, active_theme, check_box, colour_to_rgba,
    line_edit_key, line_field, segmented_buttons, type_role_size,
};

use super::{GettingStartedView, tr};
use crate::home_view::direction;

pub(super) const INTERPRETATION: &str = "import.interpretation";
const ROW_HEIGHT: f32 = 28.0;
const VALUE_COLUMN: f32 = 160.0;
const STATUS_COLUMN: f32 = 84.0;

type Importer = SettingsImportController<Settings<MemoryStorage>>;

/// Qt's `SettingsImport` behind Getting started's "Bring over" page. The importer works on a
/// copy of the live settings and records what it writes, so Finish can apply exactly that.
pub(super) struct BringOver {
    pub(super) names: Vec<String>,
    importer: Importer,
    written: Rc<RefCell<BTreeSet<&'static str>>>,
    pub(super) problem: String,
    conflicts_only: bool,
    search: String,
    current: Option<usize>,
    search_focus: FocusHandle,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl BringOver {
    pub(super) fn discover(user_folder: &Path, cx: &mut App) -> Option<Self> {
        let mut copy = Settings::new(MemoryStorage::default());
        if let Some(settings) = cx.try_global::<SettingsHandle>() {
            let live = settings.0.read(cx);
            for id in live.modified_setting_ids(WindowId(0)) {
                let _ = copy.set(id, live.value(id, WindowId(0)));
            }
        }
        let written = Rc::new(RefCell::new(BTreeSet::new()));
        let record = Rc::clone(&written);
        copy.set_observer(move |setting| {
            record.borrow_mut().insert(setting.id);
        });
        let store = SettingsImportStore::new(copy, user_folder, "default");
        let candidates =
            SettingsImportStore::<Settings<MemoryStorage>>::default_candidates(Path::new(""));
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
            written,
            problem,
            conflicts_only: true,
            search: String::new(),
            current: None,
            search_focus: cx.focus_handle(),
            list_focus: cx.focus_handle(),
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
        self.current = (!self.shown_rows().is_empty()).then_some(0);
    }

    /// Qt's `importChosenBut`: imports every chosen row except the settings the later pages
    /// set, then writes what changed into the live settings.
    pub(super) fn import(&mut self, pages: &BTreeSet<String>, cx: &mut App) -> bool {
        self.written.borrow_mut().clear();
        if !self.importer.import_chosen_but(pages) {
            self.problem = self.importer.status().to_owned();
            return false;
        }
        let ids = std::mem::take(&mut *self.written.borrow_mut());
        let (Some(store), Some(settings)) = (
            self.importer.store(),
            cx.try_global::<SettingsHandle>().map(|s| s.0.clone()),
        ) else {
            return true;
        };
        let copy = store.settings();
        let changes: Vec<(&'static str, Option<SettingValue>)> = ids
            .into_iter()
            .map(|id| (id, copy.is_set(id).then(|| copy.value(id))))
            .collect();
        settings.update(cx, |live, cx| {
            for (id, value) in changes {
                match value {
                    Some(value) => {
                        let _ = live.set(id, value, cx);
                    }
                    None => live.reset(id, cx),
                }
            }
        });
        true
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
        &self,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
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
                        window,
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
            out.push(
                div()
                    .flex()
                    .flex_row_for(direction(cx))
                    .items_center()
                    .gap(px(8.0))
                    .child(tr("settings-import-files-that-are-not-utf", cx))
                    .child(self.render_choice(INTERPRETATION, items, 200.0, true, window, cx))
                    .into_any_element(),
            );
        }
        out.push(self.render_review(bring, window, cx));
        out
    }

    fn render_review(
        &self,
        bring: &BringOver,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let roles = active_theme(cx).roles;
        let conflicts = bring.conflicts().len();
        let all = bring.rows().len();
        let shown = bring.shown_rows();
        let current = bring.current.filter(|i| *i < shown.len());
        let filter = segmented_buttons(
            "settings-import-filter",
            &[
                tr_args(
                    "settings-import-conflicts",
                    &[("arg1", conflicts.to_string())],
                    cx,
                ),
                tr_args("settings-import-all", &[("arg1", all.to_string())], cx),
            ],
            usize::from(!bring.conflicts_only),
            110.0,
            {
                let view = cx.weak_entity();
                move |index, _, cx| {
                    let _ = view.update(cx, |this, cx| {
                        if let Some(bring) = this.bring_over_mut() {
                            bring.conflicts_only = index == 0;
                            bring.current = (!bring.shown_rows().is_empty()).then_some(0);
                        }
                        cx.notify();
                    });
                }
            },
            cx,
        );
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
            .child(filter)
            .child(self.render_search(bring, window, cx))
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
                window,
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
                window,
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
                window,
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
                div()
                    .id(("settings-import-row", index))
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
                            .child(
                                check_box(
                                    ("settings-import-choose", index),
                                    "",
                                    chosen.contains(&row.id),
                                    row.selectable,
                                    cx,
                                )
                                .when(!row.selectable, |d| d.opacity(0.4))
                                .when(row.selectable, |d| {
                                    d.on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                        if let Some(bring) = this.bring_over_mut() {
                                            bring.toggle(&toggled);
                                        }
                                        cx.stop_propagation();
                                        cx.notify();
                                    }))
                                }),
                            ),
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

    fn render_search(
        &self,
        bring: &BringOver,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        line_field(
            "settings-import-search",
            &bring.search_focus,
            &bring.search,
            tr("settings-import-search-settings", cx),
            240.0,
            window,
            cx,
        )
        .on_key_down(cx.listener(Self::on_search_key))
        .into_any_element()
    }

    fn on_search_key(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let Some(bring) = self.bring_over_mut() else {
            return;
        };
        if !line_edit_key(&mut bring.search, event) {
            return;
        }
        bring.current = (!bring.shown_rows().is_empty()).then_some(0);
        cx.stop_propagation();
        cx.notify();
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
