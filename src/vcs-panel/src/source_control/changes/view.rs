use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment, ListState,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, accesskit, div, list, prelude::FluentBuilder as _, px,
};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ControlColours, ScrollBar, Segment, SegmentedButtons, ToolButton, rgba,
};
use hikari_shell::{
    CommandError, LocaleDirectionExt as _, TabView, ViewTabState, command_window, open_view_tab,
    panel_padding_px,
};
use hikari_vcs::hosts::discussion::TextLine;
use hikari_vcs::{AssDiff, Compared, FileVersion};
use serde_json::Value;

use super::super::actions::{Actions, ChosenPart, PickedPart};
use super::super::panel::{PANEL_SOURCE_CONTROL, direction};
use super::super::row_marks::short_name;
use super::super::rows::can_change;
use super::super::service::{RepositoryChecked, SourceControl};
use super::super::text::{tr, tr_args, tr_name};
use super::cells::{self, Column};
use super::load::{LineChanges, Loaded, ShownFile};
use super::remarks::{Remarks, line_of};
use super::rows::{Row, TextRow, line_rows, step, text_rows};

const ROW_HEIGHT: f32 = 24.0;
const OVERDRAW: f32 = 400.0;
const GAP: f32 = 8.0;
pub(crate) const NEXT_CHANGE: &str = "source_control.next_change";
pub(crate) const PREVIOUS_CHANGE: &str = "source_control.previous_change";

/// Compares two sides of a file. A window has one such tab for all files it shows, and a pull
/// request's tab has one of its own.
pub(crate) struct ChangesView {
    source_control: Entity<SourceControl>,
    opened_in: WindowId,
    file: ShownFile,
    loaded: Option<Result<Loaded, SharedString>>,
    shows_text: bool,
    is_side_by_side: bool,
    /// The folds that are open, by the first row they hid.
    unfolded: BTreeSet<usize>,
    rows: Vec<Row>,
    columns: Vec<Column>,
    remarks: Option<Remarks>,
    wanted_remark: Option<SharedString>,
    selected: Option<usize>,
    /// The Line to select once the file is loaded.
    wanted_line: Option<usize>,
    list: ListState,
    focus: FocusHandle,
    loading: Task<()>,
    _checked: Subscription,
}

/// Shows `file` in the window's Changes tab.
pub(in super::super) fn show_changes(
    source_control: &Entity<SourceControl>,
    file: ShownFile,
    window: WindowId,
    cx: &mut App,
) {
    show_changes_at(source_control, file, None, window, cx);
}

/// As [`show_changes`], and selects the Line at this row of the newer side.
pub(in super::super) fn show_changes_at(
    source_control: &Entity<SourceControl>,
    file: ShownFile,
    line: Option<usize>,
    window: WindowId,
    cx: &mut App,
) {
    let open = source_control.read(cx).changes_tab(window);
    let view = match open {
        Some(view) => {
            view.update(cx, |view, cx| view.show(file, cx));
            view
        }
        None => {
            let view = cx.new(|cx| ChangesView::new(source_control.clone(), file, window, cx));
            source_control.update(cx, |it, _| it.set_changes_tab(window, &view));
            view
        }
    };
    if let Some(line) = line {
        view.update(cx, |view, cx| view.go_to_line(line, cx));
    }
    open_view_tab(view, window, cx);
}

impl ChangesView {
    pub fn new(
        source_control: Entity<SourceControl>,
        file: ShownFile,
        opened_in: WindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let on_checked =
            |this: &mut Self, _, RepositoryChecked(root): &_, cx: &mut Context<Self>| {
                if *root == this.file.root {
                    this.load(cx);
                }
            };
        let mut this = Self {
            _checked: cx.subscribe(&source_control, on_checked),
            source_control,
            opened_in,
            file,
            loaded: None,
            shows_text: false,
            is_side_by_side: false,
            unfolded: BTreeSet::new(),
            rows: Vec::new(),
            columns: Vec::new(),
            remarks: None,
            wanted_remark: None,
            selected: None,
            wanted_line: None,
            list: ListState::new(0, ListAlignment::Top, px(OVERDRAW)),
            focus: cx.focus_handle().tab_stop(true),
            loading: Task::ready(()),
        };
        this.load(cx);
        this
    }

    pub fn set_remarks(&mut self, remarks: Remarks, cx: &mut Context<Self>) {
        self.remarks = Some(remarks);
        self.update_rows(cx);
    }

    /// Scrolls to a remark, as soon as it shows.
    pub fn show_remark(&mut self, id: SharedString, cx: &mut Context<Self>) {
        self.wanted_remark = Some(id);
        self.go_to_wanted_remark();
        cx.notify();
    }

    fn go_to_wanted_remark(&mut self) {
        let (Some(wanted), Some(remarks)) = (&self.wanted_remark, &self.remarks) else {
            return;
        };
        let is_wanted = |row: &Row| match row {
            Row::Remark(at) => remarks.all[*at].id == *wanted,
            _ => false,
        };
        if let Some(index) = self.rows.iter().position(is_wanted) {
            self.list.scroll_to_reveal_item(index);
            self.wanted_remark = None;
        }
    }

    pub fn show(&mut self, file: ShownFile, cx: &mut Context<Self>) {
        if self.file == file {
            return;
        }
        self.file = file;
        self.loaded = None;
        self.unfolded.clear();
        self.selected = None;
        self.wanted_line = None;
        self.update_rows(cx);
        self.load(cx);
    }

    fn go_to_line(&mut self, line: usize, cx: &mut Context<Self>) {
        self.wanted_line = Some(line);
        if self.shows_text {
            self.show_as_text(false, cx);
        }
        self.select_wanted_line(cx);
    }

    fn show_as_text(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.shows_text = is_on;
        self.unfolded.clear();
        self.selected = None;
        self.update_rows(cx);
    }

    fn select_wanted_line(&mut self, cx: &mut Context<Self>) {
        let (Some(wanted), Some(diff)) = (self.wanted_line, self.lines()) else {
            return;
        };
        let is_wanted = |row: &Row| match row {
            Row::Line(line) => diff.lines[*line].new_index == Some(wanted),
            _ => false,
        };
        if let Some(index) = self.rows.iter().position(is_wanted) {
            self.wanted_line = None;
            self.select(index, cx);
        }
    }

    fn load(&mut self, cx: &mut Context<Self>) {
        let git = self.source_control.read(cx).engine_for(&self.file.root, cx);
        let file = self.file.clone();
        let loading = cx.background_spawn(async move { file.load(&git) });
        self.loading = cx.spawn(async move |this, cx| {
            let loaded = loading.await;
            let _ = this.update(cx, |this, cx| this.take(loaded, cx));
        });
    }

    fn take(&mut self, loaded: Result<Loaded, hikari_vcs::VcsFailure>, cx: &mut Context<Self>) {
        let is_same = match (&self.loaded, &loaded) {
            (Some(Ok(shown)), Ok(loaded)) => shown.change == loaded.change,
            _ => false,
        };
        if is_same {
            return;
        }
        if self.loaded.is_some() {
            self.unfolded.clear();
        }
        self.loaded = Some(loaded.map_err(|failure| {
            let reason = failure.message.lines().next().unwrap_or_default();
            reason.to_owned().into()
        }));
        self.update_rows(cx);
        self.select_wanted_line(cx);
    }

    fn shown(&self) -> Option<&Loaded> {
        self.loaded.as_ref()?.as_ref().ok()
    }

    fn lines(&self) -> Option<&AssDiff> {
        self.line_changes().map(LineChanges::shown)
    }

    fn line_changes(&self) -> Option<&LineChanges> {
        self.shown()?.lines.as_ref().filter(|_| !self.shows_text)
    }

    fn update_rows(&mut self, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        self.columns = self.lines().map(cells::columns).unwrap_or_default();
        let has_remark = |row: Row| match (&self.remarks, self.shown()) {
            (Some(remarks), Some(shown)) => remarks.is_on(&row, shown),
            _ => false,
        };
        let rows = match (self.lines(), self.shown()) {
            (Some(diff), _) => {
                line_rows(diff, &self.unfolded, |index| has_remark(Row::Line(index)))
            }
            (None, Some(shown)) => text_rows(
                &shown.hunks,
                shown.old_text.len(),
                self.is_side_by_side,
                &self.unfolded,
                |row| has_remark(Row::Text(row.clone())),
            ),
            (None, None) => Vec::new(),
        };
        self.rows = match (&self.remarks, self.shown()) {
            (Some(remarks), Some(shown)) => remarks.among(rows, shown),
            _ => rows,
        };
        self.selected = self.selected.filter(|index| *index < self.rows.len());
        self.list
            .reset_with_uniform_height(self.rows.len(), px(ROW_HEIGHT));
        self.list.scroll_to(top);
        self.go_to_wanted_remark();
        cx.notify();
    }

    fn unfold(&mut self, first: usize, cx: &mut Context<Self>) {
        self.unfolded.insert(first);
        self.update_rows(cx);
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.rows.len() {
            self.selected = Some(index);
            self.list.scroll_to_reveal_item(index);
            cx.notify();
        }
    }

    fn continues(&self, index: usize) -> bool {
        let mut before = self.rows[..index.min(self.rows.len())].iter().rev();
        let above = before.find(|row| !matches!(row, Row::Remark(_)));
        match (self.rows.get(index), above) {
            (Some(Row::Text(row)), Some(Row::Text(above))) => {
                row.hunk.is_some() && row.hunk == above.hunk
            }
            (Some(Row::Property(row)), Some(Row::Property(above))) => match self.line_changes() {
                Some(LineChanges::Hss(changes)) => {
                    let key = |property: usize| changes.of_property(property).map(|it| &it.key);
                    key(*row) == key(*above)
                }
                _ => false,
            },
            _ => false,
        }
    }

    fn starts_change(&self, index: usize) -> bool {
        self.rows[index].is_change(self.lines()) && !self.continues(index)
    }

    fn go_to_change(&mut self, is_next: bool, cx: &mut Context<Self>) {
        let indices = 0..self.rows.len();
        let starts: Vec<usize> = indices.filter(|&index| self.starts_change(index)).collect();
        if let Some(index) = step(&starts, self.selected, is_next) {
            self.select(index, cx);
        }
    }

    fn part_at(&self, index: usize) -> Option<PickedPart> {
        let shown = self.shown().filter(|_| self.has_two_sides())?;
        let chosen = match self.rows.get(index)? {
            Row::Line(line) if self.rows[index].is_change(self.lines()) => {
                match self.line_changes()? {
                    LineChanges::Ass(_) => ChosenPart::Line([*line]),
                    LineChanges::Hss(changes) => ChosenPart::Block(changes.of_line(*line)?.clone()),
                }
            }
            Row::Property(property) => match self.line_changes()? {
                LineChanges::Ass(_) => return None,
                LineChanges::Hss(changes) => {
                    ChosenPart::Block(changes.of_property(*property)?.clone())
                }
            },
            Row::Text(TextRow {
                hunk: Some(hunk), ..
            }) => ChosenPart::Hunk([shown.hunks[*hunk].clone()]),
            _ => return None,
        };
        Some(PickedPart {
            of: Arc::clone(&shown.change),
            chosen,
        })
    }

    fn act(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&Actions<'_>, &mut Window, &mut App),
    ) {
        let shell = command_window(Some(&*window), cx).unwrap_or(self.opened_in);
        let actions = Actions::new(&self.source_control, shell).in_repository(&self.file.root);
        run(&actions, window, cx);
    }

    fn stage_or_unstage(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(part) = self.part_at(index) else {
            return;
        };
        self.act(window, cx, |it, window, cx| match part.of.compared {
            Compared::WorkingTree => it.stage_part(part, window, cx),
            Compared::Staged => it.unstage_part(part, window, cx),
            Compared::Unmerged | Compared::Commit(_) | Compared::Between { .. } => {}
        });
    }

    fn open_at(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        if self.file.compared != Compared::WorkingTree {
            return;
        }
        let line = match self.rows.get(index) {
            Some(Row::Line(line)) => self.lines().and_then(|diff| diff.lines[*line].new_index),
            _ => None,
        };
        let app = self.source_control.read(cx).app();
        let path = self.file.root.join(&self.file.path);
        window.defer(cx, move |window, cx| match line {
            Some(line) => app.open_at_line(&path, line, window, cx),
            None => app.open_file(&path, window, cx),
        });
    }

    fn click(
        &mut self,
        index: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus, cx);
        match self.rows.get(index) {
            Some(Row::Fold(hidden)) => self.unfold(hidden.start, cx),
            Some(Row::Remark(_)) | None => {}
            Some(_) => {
                self.select(index, cx);
                if event.click_count() == 2 {
                    self.open_at(index, window, cx);
                }
            }
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let is_typing = !self.focus.is_focused(window);
        if is_typing || modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        let last = self.rows.len().saturating_sub(1);
        match (event.keystroke.key.as_str(), self.selected) {
            ("up", at) => self.select(at.map_or(last, |at| at.saturating_sub(1)), cx),
            ("down", at) => self.select(at.map_or(0, |at| (at + 1).min(last)), cx),
            ("home", _) => self.select(0, cx),
            ("end", _) => self.select(last, cx),
            ("space", Some(at)) => self.stage_or_unstage(at, window, cx),
            ("enter", Some(at)) => match self.rows.get(at) {
                Some(Row::Fold(hidden)) => self.unfold(hidden.start, cx),
                _ => match self.comment_line(at) {
                    Some((line, remarks)) => {
                        let start = remarks.start.clone();
                        window.defer(cx, move |window, cx| start(line, window, cx));
                    }
                    None => self.open_at(at, window, cx),
                },
            },
            _ => return,
        }
        cx.stop_propagation();
    }

    fn can_change(&self, cx: &App) -> bool {
        let repo = self.source_control.read(cx).repository(&self.file.root);
        let is_open = matches!(self.file.compared, Compared::WorkingTree | Compared::Staged);
        is_open && repo.is_some_and(can_change)
    }
}

impl Focusable for ChangesView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TabView for ChangesView {
    fn tab_key(&self) -> SharedString {
        format!("changes:{}", self.opened_in.0).into()
    }

    fn tab_state(&self, cx: &App) -> ViewTabState {
        let name = self.file.path.rsplit('/').next().unwrap_or_default();
        let has_changes = self.shown().is_some_and(|shown| !shown.hunks.is_empty());
        ViewTabState {
            title: tr_args(
                cx,
                "source-control-changes-tab-title",
                [("file", name.into())],
            ),
            icon: "changes",
            tooltip: Some(self.file.path.clone().into()),
            changed: false,
            commands: vec![(NEXT_CHANGE, has_changes), (PREVIOUS_CHANGE, has_changes)],
            guide_panel: Some(PANEL_SOURCE_CONTROL),
        }
    }

    fn run_command(
        &mut self,
        id: &str,
        _: &Value,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, CommandError> {
        match id {
            NEXT_CHANGE | PREVIOUS_CHANGE => self.go_to_change(id == NEXT_CHANGE, cx),
            _ => return Err(CommandError::NoHandler(id.to_owned())),
        }
        Ok(Value::Null)
    }
}

impl Render for ChangesView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let body = match &self.loaded {
            None => div().into_any_element(),
            Some(Err(reason)) => message(reason.clone(), &c),
            Some(Ok(shown)) => match self.instead_of_rows(shown, cx) {
                Some(text) => message(text, &c),
                None => self.table(window, cx),
            },
        };
        div()
            .id("changes")
            .role(accesskit::Role::Group)
            .aria_label(self.tab_state(cx).title)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .child(self.toolbar(cx))
            .child(body)
    }
}

fn message(text: SharedString, c: &ControlColours) -> AnyElement {
    div()
        .p(panel_padding_px())
        .text_color(rgba(c.muted))
        .child(text)
        .into_any_element()
}

fn size_text(bytes: u64, cx: &App) -> String {
    let megabytes = bytes as f64 / f64::from(1 << 20);
    let size = format!("{megabytes:.1}");
    tr_args(cx, "source-control-megabytes", [("size", size.into())]).into()
}

impl ChangesView {
    fn instead_of_rows(&self, shown: &Loaded, cx: &App) -> Option<SharedString> {
        let size = |version: &FileVersion| match version {
            FileVersion::Missing => tr(cx, "source-control-no-file").to_string(),
            FileVersion::Text(text) => size_text(text.len() as u64, cx),
            FileVersion::Binary { size } | FileVersion::TooLarge { size } => size_text(*size, cx),
        };
        let (old, new) = (&shown.change.old, &shown.change.new);
        let is = |wanted: fn(&FileVersion) -> bool| wanted(old) || wanted(new);
        let id = if is(|it| matches!(it, FileVersion::Binary { .. })) {
            "source-control-binary-file"
        } else if is(|it| matches!(it, FileVersion::TooLarge { .. })) {
            "source-control-file-too-large"
        } else if shown.hunks.is_empty() {
            return Some(tr(cx, "source-control-no-differences"));
        } else {
            return None;
        };
        let sizes = [("old", size(old).into()), ("new", size(new).into())];
        Some(tr_args(cx, id, sizes))
    }

    fn sides(&self, cx: &App) -> SharedString {
        match &self.file.compared {
            Compared::WorkingTree => tr(cx, "source-control-disk-and-staged"),
            Compared::Staged => tr(cx, "source-control-staged-and-commit"),
            Compared::Unmerged => tr(cx, "source-control-disk-and-before-merge"),
            Compared::Commit(_) if self.file.is_stashed => {
                tr(cx, "source-control-stashed-and-before")
            }
            Compared::Commit(commit) => {
                let short: String = commit.chars().take(7).collect();
                tr_name(cx, "source-control-commit-and-parent", &short)
            }
            Compared::Between { base, head } => {
                format!("{} ↔ {}", short_name(head), short_name(base)).into()
            }
        }
    }

    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let has_changes = self.shown().is_some_and(|shown| !shown.hunks.is_empty());
        let can_show_lines = self.shown().is_some_and(|shown| shown.lines.is_some());
        let go = |id, icon, name, is_next| {
            ToolButton::new(id, icon, tr(cx, name))
                .disabled(!has_changes)
                .on_click(cx.listener(move |this, _, _, cx| this.go_to_change(is_next, cx)))
        };
        let previous = go(
            "previous-change",
            "change-previous",
            "source-control-previous-change",
            false,
        );
        let next = go(
            "next-change",
            "change-next",
            "source-control-next-change",
            true,
        );
        let view = cx.weak_entity();
        let modes = can_show_lines.then(|| {
            let names = ["source-control-changes-lines", "source-control-changes-raw"];
            let segments = names.map(|name| Segment::new(tr(cx, name))).to_vec();
            let view = view.clone();
            SegmentedButtons::new("changes-mode", segments, usize::from(self.shows_text))
                .aria_label(tr(cx, "source-control-changes-mode"))
                .on_activate(move |index, _, cx| {
                    let _ = view.update(cx, |this, cx| this.show_as_text(index == 1, cx));
                })
        });
        let layouts = (has_changes && self.lines().is_none()).then(|| {
            let names = ["source-control-inline", "source-control-side-by-side"];
            let segments = names.map(|name| Segment::new(tr(cx, name))).to_vec();
            SegmentedButtons::new(
                "changes-layout",
                segments,
                usize::from(self.is_side_by_side),
            )
            .aria_label(tr(cx, "source-control-changes-layout"))
            .on_activate(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| {
                    this.is_side_by_side = index == 1;
                    this.unfolded.clear();
                    this.selected = None;
                    this.update_rows(cx);
                });
            })
        });
        let strip = |it: SegmentedButtons| div().h(px(24.0)).flex_shrink_0().child(it);
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_wrap()
            .items_center()
            .gap(px(GAP))
            .p(px(GAP))
            .border_b_1()
            .border_color(rgba(c.line))
            .child(div().text_color(rgba(c.muted)).child(self.sides(cx)))
            .child(previous)
            .child(next)
            .child(div().flex_1())
            .children(self.file_buttons(cx))
            .children(layouts.map(strip))
            .children(modes.map(strip))
    }

    fn file_buttons(&self, cx: &mut Context<Self>) -> Vec<Button> {
        if !self.can_change(cx) || self.shown().is_none_or(|shown| shown.hunks.is_empty()) {
            return Vec::new();
        }
        let path = vec![self.file.path.clone()];
        let button = |id, name, run: fn(&Actions<'_>, Vec<String>, &Window, &mut App)| {
            let path = path.clone();
            Button::new(id, tr(cx, name)).on_click(cx.listener(move |this, _, window, cx| {
                let path = path.clone();
                this.act(window, cx, |it, window, cx| run(it, path, window, cx));
            }))
        };
        if self.file.compared == Compared::Staged {
            return vec![button(
                "unstage-file",
                "source-control-unstage",
                |it, path, window, cx| {
                    it.unstage(path, window, cx);
                },
            )];
        }
        vec![
            button(
                "stage-file",
                "source-control-stage",
                |it, path, window, cx| {
                    it.stage(path, window, cx);
                },
            ),
            button(
                "discard-file",
                "source-control-discard-ellipsis",
                |it, path, window, cx| {
                    it.discard(path, window, cx);
                },
            ),
        ]
    }

    fn table(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let header = self
            .lines()
            .is_some()
            .then(|| cells::header(&self.columns, cx));
        let is_focused = self.focus.is_focused(window);
        let view = cx.entity();
        let rows = list(self.list.clone(), move |index, window, cx| {
            view.update(cx, |this, cx| this.row(index, window, cx))
        });
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(header)
            .child(
                div()
                    .id("changes-rows")
                    .role(accesskit::Role::List)
                    .aria_label(self.sides(cx))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key_down))
                    .child(rows.size_full())
                    .child(ScrollBar::vertical("changes-scroll", &self.list).at_edge())
                    .when(is_focused, |rows| {
                        rows.child(
                            div()
                                .absolute()
                                .inset_0()
                                .border_1()
                                .border_color(rgba(c.focus)),
                        )
                    }),
            )
            .into_any_element()
    }

    fn row(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let (Some(row), Some(shown)) = (self.rows.get(index), self.shown()) else {
            return div().into_any_element();
        };
        if let (Row::Remark(at), Some(remarks)) = (row, &self.remarks) {
            let drawn = (remarks.draw)(&remarks.all[*at].id, window, cx);
            let row = div().w_full().px(px(GAP)).py(px(4.0));
            return row.child(drawn).into_any_element();
        }
        let is_selected = self.selected == Some(index);
        let base = div()
            .id(("change", index))
            .group(row_group(index))
            .role(accesskit::Role::ListItem)
            .relative()
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .px(px(GAP))
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(GAP))
            .when(is_selected, |row| row.bg(rgba(c.select)))
            .when(!is_selected, |row| row.hover(|row| row.bg(rgba(c.hover))))
            .on_click(cx.listener(move |this, event, window, cx| {
                this.click(index, event, window, cx);
            }));
        let base = match (row, self.lines()) {
            (
                Row::Heading {
                    section,
                    source_line,
                },
                _,
            ) => base
                .items_center()
                .child(cells::heading(section, *source_line, cx)),
            (Row::Fold(hidden), _) => {
                let text = if self.lines().is_some() {
                    "source-control-unchanged-lines"
                } else {
                    "source-control-unchanged-text-lines"
                };
                cells::fold(base, hidden, text, window, cx)
            }
            (Row::Property(at), Some(diff)) => cells::property(base, &diff.properties[*at], cx),
            (Row::Style(at), Some(diff)) => cells::style(base, &diff.styles[*at], cx),
            (Row::Line(at), Some(diff)) => {
                let others = match self.line_changes() {
                    Some(LineChanges::Hss(changes)) => changes.other_fields(*at).collect(),
                    _ => Vec::new(),
                };
                cells::line(base, &diff.lines[*at], &self.columns, &others, cx)
            }
            (Row::Text(row), _) => cells::text(
                base,
                row,
                (&shown.old_text, &shown.new_text),
                self.is_side_by_side,
                cx,
            ),
            _ => base,
        };
        let buttons = match self.comment_button(index, cx) {
            Some(button) => vec![button],
            None => self.part_buttons(index, cx),
        };
        let shown_on_hover = (!buttons.is_empty()).then(|| on_hover(index, buttons, cx));
        base.children(shown_on_hover).into_any_element()
    }

    fn comment_line(&self, index: usize) -> Option<(TextLine, &Remarks)> {
        let (remarks, shown) = (self.remarks.as_ref()?, self.shown()?);
        let line = line_of(self.rows.get(index)?, shown)?;
        remarks.can_start(line, shown).then_some((line, remarks))
    }

    fn comment_button(&self, index: usize, cx: &App) -> Option<ToolButton> {
        let (line, remarks) = self.comment_line(index)?;
        let start = remarks.start.clone();
        let name = tr(cx, "source-control-pr-comment-here");
        let button = ToolButton::new(("comment", index), "add", name).no_focus();
        Some(button.on_click(move |_, window, cx| {
            cx.stop_propagation();
            start(line, window, cx);
        }))
    }

    fn has_two_sides(&self) -> bool {
        let change = self.shown().map(|shown| &shown.change);
        change.is_some_and(|change| {
            matches!(change.old, FileVersion::Text(_)) && matches!(change.new, FileVersion::Text(_))
        })
    }

    fn part_buttons(&self, index: usize, cx: &mut Context<Self>) -> Vec<ToolButton> {
        if self.continues(index) || !self.can_change(cx) {
            return Vec::new();
        }
        let Some(part) = self.part_at(index) else {
            return Vec::new();
        };
        let is_line = part.chosen.is_line();
        let is_staged = self.file.compared == Compared::Staged;
        let (icon, name) = match (is_staged, is_line) {
            (true, true) => ("unstage", "source-control-unstage-line"),
            (true, false) => ("unstage", "source-control-unstage-change"),
            (false, true) => ("stage", "source-control-stage-line"),
            (false, false) => ("stage", "source-control-stage-change"),
        };
        let stage = ToolButton::new(("stage-part", index), icon, tr(cx, name))
            .no_focus()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.stage_or_unstage(index, window, cx);
            }));
        if is_staged {
            return vec![stage];
        }
        let name = if is_line {
            "source-control-discard-line"
        } else {
            "source-control-discard-change"
        };
        let discard = ToolButton::new(("discard-part", index), "discard", tr(cx, name))
            .no_focus()
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if let Some(part) = this.part_at(index) {
                    this.act(window, cx, |it, window, cx| {
                        it.discard_part(part, window, cx)
                    });
                }
            }));
        vec![discard, stage]
    }
}

fn on_hover(index: usize, buttons: Vec<ToolButton>, cx: &App) -> Div {
    let direction = direction(cx);
    div()
        .absolute()
        .top_0()
        .map(|it| match direction.is_rtl() {
            true => it.left(px(GAP)),
            false => it.right(px(2.0 * GAP)),
        })
        .flex()
        .flex_row_for(direction)
        .bg(rgba(ControlColours::active(cx).raised))
        .invisible()
        .group_hover(row_group(index), |buttons| buttons.visible())
        .children(buttons)
}

fn row_group(index: usize) -> SharedString {
    format!("change-row-{index}").into()
}
