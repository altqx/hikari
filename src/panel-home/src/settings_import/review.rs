use std::collections::BTreeSet;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use gpui::accesskit::Role;
use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, FocusHandle, FontFeatures,
    FontWeight, InteractiveElement as _, IntoElement, KeyDownEvent, ParentElement as _, Render,
    ScrollStrategy, StatefulInteractiveElement as _, Styled as _, Subscription,
    UniformListScrollHandle, Window, div, prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_settings::{MemoryStorage, Settings};
use hikari_settings_import::{
    ImportStatus, RowNote, RowView, SettingsImportController, SettingsImportStore,
    SharedMacroProblemFn, program_folder,
};
use hikari_shell::controls::{CheckBox, LinkButton, Segment, SegmentedButtons, TextField};
use hikari_shell::{
    LayoutDirection, LocaleDirectionExt as _, SettingsHandle, active_theme, colour_to_rgba,
    dialog_text_size,
};
use hikari_theme::UiFont;

use super::{tr, tr_args};
use crate::home_view::direction;

const ROW_HEIGHT: f32 = 28.0;
const VALUE_COLUMN: f32 = 160.0;
const STATUS_COLUMN: f32 = 84.0;
const DETAIL_LINES: f32 = 3.0;

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

pub(crate) type Importer = SettingsImportController<Settings<MemoryStorage>>;

/// The importer reads a copy of the stored settings; what it stages takes effect at the next start.
pub(crate) fn importer(
    user_folder: &Path,
    renderers: &[String],
    macro_problem: SharedMacroProblemFn,
    cx: &App,
) -> Importer {
    let stored = cx
        .try_global::<SettingsHandle>()
        .and_then(|settings| {
            let store = settings.0.read(cx).file_store()?;
            Some(store.files().to_memory_storage())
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
    importer
}

/// qt-final's `SettingsImportReview`: the records read from the old settings, to tick or leave.
pub(crate) struct ImportReview {
    importer: Importer,
    conflicts_only: bool,
    search: String,
    search_field: Option<(Entity<InputState>, Subscription)>,
    current: Option<usize>,
    list_focus: FocusHandle,
    scroll: UniformListScrollHandle,
}

impl ImportReview {
    pub(crate) fn new(importer: Importer, cx: &mut Context<Self>) -> Self {
        Self {
            importer,
            conflicts_only: true,
            search: String::new(),
            search_field: None,
            current: None,
            list_focus: cx.focus_handle().tab_stop(true),
            scroll: UniformListScrollHandle::new(),
        }
    }

    pub(crate) fn importer(&self) -> &Importer {
        &self.importer
    }

    /// Reads the settings in `root`; on failure says why.
    pub(crate) fn choose(&mut self, root: &str, cx: &mut Context<Self>) -> ImportStatus {
        let read = self.importer.choose(root);
        self.reset(cx);
        if read {
            ImportStatus::Clear
        } else {
            self.importer.status().clone()
        }
    }

    pub(crate) fn add_root(&mut self, folder: &str) -> bool {
        self.importer.add_root(folder)
    }

    pub(crate) fn conflicts_only(&self) -> bool {
        self.conflicts_only
    }

    pub(crate) fn shows_interpretation(&self) -> bool {
        self.importer.ambiguous_encoding() || self.importer.interpretation() > 0
    }

    pub(crate) fn set_interpretation(&mut self, index: usize, cx: &mut Context<Self>) {
        self.importer
            .set_interpretation(i32::try_from(index).unwrap_or(0));
        self.reset(cx);
    }

    pub(crate) fn import(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.importer.import_chosen()
    }

    /// Imports the chosen rows except the settings in `skip`.
    pub(crate) fn import_but(&mut self, skip: &BTreeSet<String>, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.importer.import_chosen_but(skip)
    }

    pub(crate) fn roll_back(&mut self, cx: &mut Context<Self>) -> bool {
        cx.notify();
        self.importer.rollback()
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        self.conflicts_only = true;
        self.search.clear();
        self.search_field = None;
        self.show_first();
        cx.notify();
    }

    pub(crate) fn show_first(&mut self) {
        self.current = (!self.shown_rows().is_empty()).then_some(0);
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

fn note_text(note: &RowNote, cx: &App) -> String {
    let args: Vec<_> = ["arg1", "arg2"]
        .into_iter()
        .zip(note.args.iter().cloned())
        .collect();
    tr_args(note.ftl, &args, cx)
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
    let notes: Vec<String> = row.notes.iter().map(|note| note_text(note, cx)).collect();
    let paths = (!row.paths.is_empty()).then(|| {
        tr_args(
            "settings-import-paths-not-found-kept-as",
            &[("arg1", row.paths.join(", "))],
            cx,
        )
    });
    [Some(first), Some(notes.join(" · ")), paths]
        .into_iter()
        .flatten()
        .filter(|t| !t.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

impl Render for ImportReview {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.render_search(window, cx);
        let roles = active_theme(cx).roles;
        let conflicts = self.conflicts().len();
        let all = self.rows().len();
        let shown = self.shown_rows();
        let current = self.current.filter(|i| *i < shown.len());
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
            usize::from(!self.conflicts_only),
        )
        .on_activate(move |index, _, cx| {
            let _ = view.update(cx, |this, cx| {
                this.conflicts_only = index == 0;
                this.show_first();
                cx.notify();
            });
        });
        let summary = tr_args(
            "settings-import-of-chosen",
            &[
                ("arg1", self.importer.chosen_ids().len().to_string()),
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
                    .whitespace_nowrap()
                    .font_features(tabular_figures())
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
            let empty = if self.conflicts_only && self.search.is_empty() {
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
            .track_scroll(&self.scroll)
            .flex_1()
            .into_any_element()
        };
        let frame = div()
            .id("settings-import-frame")
            .role(Role::List)
            .aria_label(tr("settings-import-settings-to-review", cx))
            .track_focus(&self.list_focus)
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
        let line = UiFont::label_height(cx);
        let details = div()
            .flex_none()
            .px(px(9.0))
            .py(px(7.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .overflow_hidden()
            .child(
                div()
                    .line_height(line)
                    .h(line * DETAIL_LINES)
                    .overflow_hidden()
                    .child(details(current.and_then(|i| shown.get(i)), cx)),
            );
        let link = |id: &'static str,
                    role: &'static str,
                    label: &str,
                    choose: fn(&mut Self),
                    cx: &mut Context<Self>| {
            LinkButton::new(id, tr(label, cx))
                .icon(role)
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                    choose(this);
                    cx.notify();
                }))
        };
        let links = div()
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(16.0))
            .child(link(
                "settings-import-proposed",
                "restore-default",
                "settings-import-proposed-choice",
                |this| this.importer.choose_all("proposed", true),
                cx,
            ))
            .child(link(
                "settings-import-all-conflicts",
                "select-all",
                "settings-import-all-conflicts",
                |this| this.choose_shown(true),
                cx,
            ))
            .child(link(
                "settings-import-none",
                "clear",
                "settings-import-none",
                |this| this.choose_shown(false),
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
    }
}

impl ImportReview {
    fn render_review_rows(
        &mut self,
        range: Range<usize>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let roles = active_theme(cx).roles;
        let dir = direction(cx);
        let rtl = dir.is_rtl();
        let hover = colour_to_rgba(roles.hover());
        let shown = self.shown_rows();
        let chosen = self.importer.chosen().clone();
        let current = self.current;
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
                            this.toggle(&toggled);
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
                    .cursor_pointer()
                    .text_color(colour_to_rgba(ink))
                    .when(highlighted, |d| {
                        d.bg(colour_to_rgba(roles.select())).child(
                            div()
                                .absolute()
                                .when(rtl, |s| s.right_0())
                                .when(!rtl, |s| s.left_0())
                                .top_0()
                                .bottom_0()
                                .w(px(3.0))
                                .bg(colour_to_rgba(roles.accent())),
                        )
                    })
                    .when(!highlighted, |d| d.hover(move |s| s.bg(hover)))
                    .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                        this.current = Some(index);
                        window.focus(&this.list_focus, cx);
                        cx.notify();
                    }))
                    .child(
                        div()
                            .w(px(22.0))
                            .flex_none()
                            .map(|d| match direction(cx) {
                                LayoutDirection::Ltr => d.ml(px(-6.0)),
                                LayoutDirection::Rtl => d.mr(px(-6.0)),
                            })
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
                                    .text_size(dialog_text_size(11.0, cx))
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
        let (field, _) = self.search_field.get_or_insert_with(|| {
            let field = cx.new(|cx| InputState::new(window, cx).placeholder(label.clone()));
            let edits = cx.subscribe(&field, |this: &mut Self, field, event, cx| {
                if !matches!(event, InputEvent::Change) {
                    return;
                }
                let typed = field.read(cx).value().to_string();
                this.search = typed;
                this.show_first();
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
        let shown = self.shown_rows();
        if shown.is_empty() {
            return;
        }
        let last = shown.len() - 1;
        let at = self.current.unwrap_or(0).min(last);
        match event.keystroke.key.as_str() {
            "down" => self.current = Some((at + 1).min(last)),
            "up" => self.current = Some(at.saturating_sub(1)),
            "space" => self.toggle(&shown[at]),
            _ => return,
        }
        if let Some(index) = self.current {
            self.scroll.scroll_to_item(index, ScrollStrategy::Top);
        }
        cx.stop_propagation();
        cx.notify();
    }
}
