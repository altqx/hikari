use std::collections::BTreeSet;
use std::path::PathBuf;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, Context, Div, Entity, FocusHandle, Focusable,
    InteractiveElement as _, IntoElement, KeyDownEvent, ListAlignment, ListState,
    ParentElement as _, Render, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Task, Window, accesskit, div, list, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, TextareaState};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ControlColours, FieldError, ScrollBar, Segment, SegmentedButtons, TextArea, ToolButton,
    rgba,
};
use hikari_shell::{
    CommandError, LocaleDirectionExt as _, TabView, UiFont, ViewTabState, WorkspaceHandle,
    active_theme, command_window,
};
use hikari_vcs::{BadAnswer, Compared, FileMerge, MergeAnswer, RepoOperation};
use serde_json::Value;

use super::super::actions::Actions;
use super::super::changes::cells::{self, Column};
use super::super::changes::rows::{Row, line_rows, step};
use super::super::changes::{LineChanges, NEXT_CHANGE, PREVIOUS_CHANGE, ShownFile, show_changes};
use super::super::flow::ask;
use super::super::panel::{PANEL_SOURCE_CONTROL, direction};
use super::super::questions;
use super::super::rows::can_change;
use super::super::service::{Repository, RepositoryChecked, SourceControl};
use super::super::text::{tr, tr_args};
use super::card::{SideNames, resolved_text, versions};
use super::tab_key;

const ROW_HEIGHT: f32 = 24.0;
const OVERDRAW: f32 = 400.0;
const GAP: f32 = 8.0;
const EDITOR_LINES: (usize, usize) = (2, 12);

/// An answer being written by hand.
struct Editing {
    conflict: usize,
    text: Entity<TextareaState>,
    is_bad: bool,
    _changes: Subscription,
}

/// What the answers so far change in the current branch's version.
struct AllChanges {
    changes: LineChanges,
    columns: Vec<Column>,
    rows: Vec<Row>,
    unfolded: BTreeSet<usize>,
    selected: Option<usize>,
}

/// The tab that answers one file's conflicts.
pub(super) struct MergeView {
    source_control: Entity<SourceControl>,
    opened_in: WindowId,
    root: PathBuf,
    merge: Arc<FileMerge>,
    answers: Vec<Option<MergeAnswer>>,
    current: usize,
    editing: Vec<Editing>,
    /// The same conflict, with what something else wrote to the file since the tab opened.
    rewritten: Option<Arc<FileMerge>>,
    shows_all: bool,
    all: Option<AllChanges>,
    cards: ListState,
    list: ListState,
    focus: FocusHandle,
    reading: Task<()>,
    comparing: Task<()>,
    _checked: Subscription,
}

impl MergeView {
    pub fn new(
        source_control: Entity<SourceControl>,
        root: PathBuf,
        merge: FileMerge,
        opened_in: WindowId,
        cx: &mut Context<Self>,
    ) -> Self {
        let on_checked =
            |this: &mut Self, _, RepositoryChecked(root): &_, cx: &mut Context<Self>| {
                if *root == this.root {
                    this.check(cx);
                }
            };
        let list = || ListState::new(0, ListAlignment::Top, px(OVERDRAW));
        let mut this = Self {
            _checked: cx.subscribe(&source_control, on_checked),
            source_control,
            opened_in,
            root,
            answers: Vec::new(),
            merge: Arc::new(merge),
            current: 0,
            editing: Vec::new(),
            rewritten: None,
            shows_all: false,
            all: None,
            cards: list(),
            list: list(),
            focus: cx.focus_handle().tab_stop(true),
            reading: Task::ready(()),
            comparing: Task::ready(()),
        };
        this.start_over();
        this
    }

    fn start_over(&mut self) {
        let count = self.merge.conflicts.len();
        self.answers = vec![None; count];
        self.current = 0;
        self.editing.clear();
        self.rewritten = None;
        self.cards.reset(count);
    }

    fn check(&mut self, cx: &mut Context<Self>) {
        let path = &self.merge.path;
        let is_in_conflict = self.repository(cx).is_some_and(|repo| {
            let mut conflicts = repo.groups.conflicts.iter();
            conflicts.any(|file| file.path == *path)
        });
        if !is_in_conflict {
            self.close(cx);
            return;
        }
        let git = self.source_control.read(cx).engine_for(&self.root, cx);
        let (root, path) = (self.root.clone(), path.clone());
        let reading = cx.background_spawn(async move { git.open_merge(&root, &path) });
        self.reading = cx.spawn(async move |this, cx| {
            let read = reading.await;
            let _ = this.update(cx, |this, cx| match read {
                Ok(Some(merge)) => this.take(merge, cx),
                Ok(None) => this.close(cx),
                Err(_) => {}
            });
        });
    }

    fn take(&mut self, merge: FileMerge, cx: &mut Context<Self>) {
        if merge.is_same_conflict_as(&self.merge) {
            let is_rewritten = merge.is_other_file_than(&self.merge);
            self.rewritten = is_rewritten.then(|| Arc::new(merge));
        } else {
            self.merge = Arc::new(merge);
            self.start_over();
            self.compare(cx);
        }
        cx.notify();
    }

    fn close(&self, cx: &mut Context<Self>) {
        let key = self.tab_key();
        cx.defer(move |cx| {
            let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) else {
                return;
            };
            if let Some(tab) = workspace.read(cx).find_view(&key) {
                workspace.update(cx, |it, cx| it.close_tab(tab.into(), cx));
            }
        });
    }

    fn repository<'a>(&self, cx: &'a App) -> Option<&'a Repository> {
        self.source_control.read(cx).repository(&self.root)
    }

    fn left(&self) -> usize {
        let all = 0..self.answers.len();
        all.filter(|index| self.settled(*index).is_none()).count()
    }

    fn settled(&self, index: usize) -> Option<&MergeAnswer> {
        let answer = self.answers[index].as_ref();
        answer.filter(|_| self.editor_of(index).is_none())
    }

    fn editor_of(&self, index: usize) -> Option<&Editing> {
        self.editing.iter().find(|it| it.conflict == index)
    }

    fn answer(&mut self, index: usize, answer: MergeAnswer, cx: &mut Context<Self>) {
        self.answers[index] = Some(answer);
        self.current = index;
        self.editing.retain(|it| it.conflict != index);
        self.cards.remeasure_items(index..index + 1);
        self.compare(cx);
        cx.notify();
    }

    fn edit(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let conflict = &self.merge.conflicts[index];
        let text = |side: &Option<hikari_vcs::MergeSide>| side.as_ref().map(|it| it.text.clone());
        let (yours, theirs) = (text(&conflict.yours), text(&conflict.theirs));
        let start = match &self.answers[index] {
            Some(MergeAnswer::Custom(text)) => Some(text.clone()),
            Some(MergeAnswer::Theirs) => theirs.or(yours),
            _ => yours.or(theirs),
        };
        let text = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_auto_grow(EDITOR_LINES.0, EDITOR_LINES.1, cx);
            state.set_value(start.unwrap_or_default(), window, cx);
            state
        });
        let changes = cx.subscribe(&text, move |this, _, event: &InputEvent, cx| {
            let mut editors = this.editing.iter_mut();
            let editing = editors.find(|it| it.conflict == index);
            if let (InputEvent::Change, Some(editing)) = (event, editing) {
                editing.is_bad = false;
                this.cards.remeasure_items(index..index + 1);
                cx.notify();
            }
        });
        window.focus(&text.read(cx).focus_handle(cx), cx);
        self.editing.push(Editing {
            conflict: index,
            text,
            is_bad: false,
            _changes: changes,
        });
        self.current = index;
        self.cards.remeasure();
        cx.notify();
    }

    fn stop_editing(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.editing.retain(|it| it.conflict != index);
        self.cards.remeasure();
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn use_text(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut editors = self.editing.iter_mut();
        let Some(editing) = editors.find(|it| it.conflict == index) else {
            return;
        };
        let text = editing.text.read(cx).value().trim_end().to_owned();
        let written = MergeAnswer::Custom(text);
        let mut answers = vec![MergeAnswer::Yours; self.answers.len()];
        answers[index] = written.clone();
        if self.merge.result(&answers).is_err() {
            editing.is_bad = true;
            self.cards.remeasure_items(index..index + 1);
            cx.notify();
            return;
        }
        self.answer(index, written, cx);
        window.focus(&self.focus, cx);
    }

    fn go_to(&mut self, index: usize, cx: &mut Context<Self>) {
        self.current = index;
        self.cards.scroll_to_reveal_item(index);
        cx.notify();
    }

    fn step(&mut self, is_next: bool, cx: &mut Context<Self>) {
        if !self.shows_all {
            let all = 0..self.answers.len();
            let all_answered = self.left() == 0;
            let wanted = all.filter(|index| all_answered || self.settled(*index).is_none());
            let wanted: Vec<usize> = wanted.collect();
            if let Some(index) = step(&wanted, Some(self.current), is_next) {
                self.go_to(index, cx);
            }
            return;
        }
        let Some(all) = &mut self.all else {
            return;
        };
        let diff = all.changes.shown();
        let rows = all.rows.iter().enumerate();
        let changed = rows.filter(|(_, row)| row.is_change(Some(diff)));
        let changed: Vec<usize> = changed.map(|(index, _)| index).collect();
        if let Some(index) = step(&changed, all.selected, is_next) {
            all.selected = Some(index);
            self.list.scroll_to_reveal_item(index);
            cx.notify();
        }
    }

    fn show_all(&mut self, is_on: bool, cx: &mut Context<Self>) {
        self.shows_all = is_on;
        self.all = None;
        self.compare(cx);
        cx.notify();
    }

    fn compare(&mut self, cx: &mut Context<Self>) {
        if !self.shows_all {
            return;
        }
        let answers = self.answers.iter().cloned();
        let answers: Vec<_> = answers.map(|it| it.unwrap_or(MergeAnswer::Yours)).collect();
        let merge = Arc::clone(&self.merge);
        let comparing = cx.background_spawn(async move {
            let result = merge.result(&answers).ok()?;
            LineChanges::between(merge.yours(), &result, &merge.path)
        });
        self.comparing = cx.spawn(async move |this, cx| {
            let changes = comparing.await;
            let _ = this.update(cx, |this, cx| {
                let unfolded = this.all.take().map(|it| it.unfolded).unwrap_or_default();
                this.all = changes.map(|changes| AllChanges {
                    columns: cells::columns(changes.shown()),
                    rows: line_rows(changes.shown(), &unfolded, |_| false),
                    changes,
                    unfolded,
                    selected: None,
                });
                this.reset_rows(cx);
            });
        });
    }

    fn reset_rows(&mut self, cx: &mut Context<Self>) {
        let top = self.list.logical_scroll_top();
        let count = self.all.as_ref().map_or(0, |it| it.rows.len());
        self.list.reset_with_uniform_height(count, px(ROW_HEIGHT));
        self.list.scroll_to(top);
        cx.notify();
    }

    fn click_row(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(all) = &mut self.all else {
            return;
        };
        if let Row::Fold(hidden) = &all.rows[index] {
            all.unfolded.insert(hidden.start);
            all.rows = line_rows(all.changes.shown(), &all.unfolded, |_| false);
            all.selected = None;
            self.reset_rows(cx);
        } else {
            all.selected = Some(index);
            cx.notify();
        }
    }

    fn act(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
        run: impl FnOnce(&Actions<'_>, &mut Window, &mut App),
    ) {
        let shell = command_window(Some(&*window), cx).unwrap_or(self.opened_in);
        let actions = Actions::new(&self.source_control, shell).in_repository(&self.root);
        run(&actions, window, cx);
    }

    fn can_finish(&self, cx: &App) -> bool {
        self.left() == 0 && self.repository(cx).is_some_and(can_change)
    }

    fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answers: Vec<MergeAnswer> = self.answers.iter().flatten().cloned().collect();
        match self.merge.result(&answers) {
            Ok(result) => {
                let merge = self.rewritten.as_ref().unwrap_or(&self.merge);
                let merge = Arc::clone(merge);
                self.act(window, cx, |it, window, cx| {
                    it.finish_merge(merge, result, window, cx);
                });
            }
            Err(BadAnswer(index)) if index < self.answers.len() => {
                self.answers[index] = None;
                self.go_to(index, cx);
            }
            Err(_) => {}
        }
    }

    fn open_as_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        let shell = command_window(Some(&*window), cx).unwrap_or(self.opened_in);
        let source_control = self.source_control.clone();
        let file = ShownFile {
            root: self.root.clone(),
            path: self.merge.path.clone(),
            old_path: None,
            compared: Compared::Unmerged,
            is_stashed: false,
        };
        cx.defer(move |cx| show_changes(&source_control, file, shell, cx));
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        if modifiers.control || modifiers.alt || modifiers.platform || self.shows_all {
            return;
        }
        let last = self.answers.len().saturating_sub(1);
        let wanted = match event.keystroke.key.as_str() {
            "up" => self.current.saturating_sub(1),
            "down" => (self.current + 1).min(last),
            "home" => 0,
            "end" => last,
            _ => return,
        };
        if !self.answers.is_empty() {
            self.go_to(wanted, cx);
        }
        cx.stop_propagation();
    }
}

impl Focusable for MergeView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TabView for MergeView {
    fn tab_key(&self) -> SharedString {
        tab_key(&self.root, &self.merge.path)
    }

    fn tab_state(&self, cx: &App) -> ViewTabState {
        let path = &self.merge.path;
        let name = path.rsplit('/').next().unwrap_or_default();
        let has_stops = self.shows_all || !self.answers.is_empty();
        ViewTabState {
            title: tr_args(
                cx,
                "source-control-merge-tab-title",
                [("file", name.into())],
            ),
            icon: "merge",
            tooltip: Some(path.clone().into()),
            changed: !self.editing.is_empty() || self.answers.iter().any(Option::is_some),
            commands: vec![(NEXT_CHANGE, has_stops), (PREVIOUS_CHANGE, has_stops)],
            guide_panel: Some(PANEL_SOURCE_CONTROL),
        }
    }

    fn may_close(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Task<bool> {
        cx.spawn_in(window, async move |_, cx| {
            ask(cx, |_, cx| questions::leave_merge(cx)).await.is_ok()
        })
    }

    fn run_command(
        &mut self,
        id: &str,
        _: &Value,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<Value, CommandError> {
        match id {
            NEXT_CHANGE | PREVIOUS_CHANGE => self.step(id == NEXT_CHANGE, cx),
            _ => return Err(CommandError::NoHandler(id.to_owned())),
        }
        Ok(Value::Null)
    }
}

impl Render for MergeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let warning = active_theme(cx).roles.warning();
        let rewritten = self.rewritten.is_some().then(|| {
            div()
                .px(px(GAP))
                .py(px(4.0))
                .text_color(rgba(warning))
                .child(tr(cx, "source-control-merge-file-rewritten"))
        });
        div()
            .id("merge")
            .role(accesskit::Role::Group)
            .aria_label(self.tab_state(cx).title)
            .size_full()
            .flex()
            .flex_col()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .child(self.toolbar(cx))
            .children(rewritten)
            .child(self.body(window, cx))
    }
}

impl MergeView {
    fn toolbar(&self, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let left = match self.left() {
            0 => tr(cx, "source-control-merge-all-resolved"),
            left => tr_args(
                cx,
                "source-control-merge-conflicts-left",
                [("count", left.into())],
            ),
        };
        let alone = (self.merge.merged_alone > 0).then(|| {
            let count = self.merge.merged_alone.into();
            let text = tr_args(cx, "source-control-merged-alone", [("count", count)]);
            div().text_color(rgba(c.muted)).child(text)
        });
        let go = |id, icon, name, is_next| {
            ToolButton::new(id, icon, tr(cx, name))
                .on_click(cx.listener(move |this, _, _, cx| this.step(is_next, cx)))
        };
        let (previous, next) = if self.shows_all {
            (
                "source-control-previous-change",
                "source-control-next-change",
            )
        } else {
            (
                "source-control-previous-conflict",
                "source-control-next-conflict",
            )
        };
        let view = cx.weak_entity();
        let names = [
            "source-control-merge-conflicts-only",
            "source-control-merge-all-changes",
        ];
        let segments = names.map(|name| Segment::new(tr(cx, name))).to_vec();
        let shown = SegmentedButtons::new("merge-shown", segments, usize::from(self.shows_all))
            .aria_label(tr(cx, "source-control-changes-mode"))
            .on_activate(move |index, _, cx| {
                let _ = view.update(cx, |this, cx| this.show_all(index == 1, cx));
            });
        let as_text = Button::new("open-as-text", tr(cx, "source-control-merge-open-as-text"))
            .on_click(cx.listener(|this, _, window, cx| this.open_as_text(window, cx)));
        let finish = Button::new("finish-merge", tr(cx, "source-control-merge-finish"))
            .primary()
            .disabled(!self.can_finish(cx))
            .on_click(cx.listener(|this, _, window, cx| this.finish(window, cx)));
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_wrap()
            .items_center()
            .gap(px(GAP))
            .p(px(GAP))
            .border_b_1()
            .border_color(rgba(c.line))
            .child(left)
            .children(alone)
            .child(go("previous-conflict", "change-previous", previous, false))
            .child(go("next-conflict", "change-next", next, true))
            .child(div().flex_1())
            .child(div().h(px(24.0)).flex_shrink_0().child(shown))
            .child(as_text)
            .children(self.abort_button(cx))
            .child(finish)
    }

    fn abort_button(&self, cx: &mut Context<Self>) -> Option<Button> {
        let repo = self.repository(cx)?;
        let open = repo.snapshot.as_ref()?.operation.as_ref()?;
        let is_merge = open.kind == RepoOperation::Merge;
        let label = if is_merge {
            "source-control-abort-merge"
        } else {
            "source-control-abort-rebase"
        };
        let button = Button::new("abort-operation", tr(cx, label)).disabled(!can_change(repo));
        Some(button.on_click(cx.listener(move |this, _, window, cx| {
            this.act(window, cx, |it, window, cx| it.abort(is_merge, window, cx));
        })))
    }

    fn body(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let (shown, label) = if self.shows_all {
            (&self.list, "source-control-merge-all-changes")
        } else {
            (&self.cards, "source-control-merge-conflicts-only")
        };
        let has_changes = |all: &AllChanges| all.changes.shown().has_changes();
        let nothing = if self.shows_all {
            let is_same = self.all.as_ref().is_some_and(|all| !has_changes(all));
            is_same.then_some("source-control-merge-same-as-yours")
        } else {
            let is_empty = self.answers.is_empty();
            is_empty.then_some("source-control-merge-no-conflicts")
        };
        if let Some(text) = nothing {
            let text = tr(cx, text);
            let text = div().p(px(GAP)).text_color(rgba(c.muted)).child(text);
            return text.into_any_element();
        }
        let header = self
            .all
            .as_ref()
            .filter(|_| self.shows_all)
            .map(|all| cells::header(&all.columns, cx));
        let is_focused = self.focus.is_focused(window);
        let (view, shows_all) = (cx.entity(), self.shows_all);
        let rows = list(shown.clone(), move |index, window, cx| {
            view.update(cx, |this, cx| {
                if shows_all {
                    this.row(index, window, cx)
                } else {
                    this.card(index, cx)
                }
            })
        });
        let scroll = ScrollBar::vertical("merge-scroll", shown).at_edge();
        div()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .children(header)
            .child(
                div()
                    .id("merge-rows")
                    .role(accesskit::Role::List)
                    .aria_label(tr(cx, label))
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .track_focus(&self.focus)
                    .on_key_down(cx.listener(Self::on_key_down))
                    .child(rows.size_full())
                    .child(scroll)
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

    fn row(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let Some(all) = &self.all else {
            return div().into_any_element();
        };
        let is_selected = all.selected == Some(index);
        let base = div()
            .id(("merged", index))
            .role(accesskit::Role::ListItem)
            .w_full()
            .min_h(px(ROW_HEIGHT))
            .px(px(GAP))
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(GAP))
            .when(is_selected, |row| row.bg(rgba(c.select)))
            .when(!is_selected, |row| row.hover(|row| row.bg(rgba(c.hover))))
            .on_click(cx.listener(move |this, _, _, cx| this.click_row(index, cx)));
        let diff = all.changes.shown();
        let row = match &all.rows[index] {
            Row::Heading {
                section,
                source_line,
            } => base
                .items_center()
                .child(cells::heading(section, *source_line, cx)),
            Row::Fold(hidden) => {
                cells::fold(base, hidden, "source-control-unchanged-lines", window, cx)
            }
            Row::Property(at) => cells::property(base, &diff.properties[*at], cx),
            Row::Style(at) => cells::style(base, &diff.styles[*at], cx),
            Row::Line(at) => {
                let others = match &all.changes {
                    LineChanges::Hss(changes) => changes.other_fields(*at).collect(),
                    LineChanges::Ass(_) => Vec::new(),
                };
                cells::line(base, &diff.lines[*at], &all.columns, &others, cx)
            }
            Row::Text(_) | Row::Remark(_) => base,
        };
        row.into_any_element()
    }

    fn side_names(&self, cx: &App) -> SideNames {
        let repo = self.repository(cx);
        let open = repo.and_then(|repo| repo.snapshot.as_ref()?.operation.clone());
        let named = |side: SharedString, name: Option<String>| match name {
            Some(name) => format!("{side} · {name}").into(),
            None => side,
        };
        let head = repo.and_then(Repository::head);
        let theirs = tr(cx, "source-control-merge-theirs");
        let (yours_name, theirs) = match open {
            Some(open) if open.kind == RepoOperation::Merge => (head, named(theirs, open.branch)),
            Some(open) => (open.branch, theirs),
            None => (head, tr(cx, "source-control-merge-stashed")),
        };
        SideNames([
            tr(cx, "source-control-merge-base"),
            named(tr(cx, "source-control-merge-yours"), yours_name),
            theirs,
        ])
    }

    fn card(&self, index: usize, cx: &mut Context<Self>) -> AnyElement {
        let c = ControlColours::active(cx);
        let roles = active_theme(cx).roles;
        let Some(conflict) = self.merge.conflicts.get(index) else {
            return div().into_any_element();
        };
        let answer = self.settled(index);
        let number = tr_args(
            cx,
            "source-control-merge-conflict-number",
            [
                ("number", (index + 1).into()),
                ("count", self.answers.len().into()),
            ],
        );
        let state = if answer.is_some() {
            roles.success()
        } else {
            roles.warning()
        };
        let head = div()
            .flex()
            .flex_row_for(direction(cx))
            .gap(px(GAP))
            .child(number.clone())
            .children(conflict.name.clone())
            .children(conflict.source_line.map(|line| cells::made_from(line, cx)))
            .child(div().flex_1())
            .child(
                div()
                    .text_color(rgba(state))
                    .child(tr(cx, resolved_text(answer))),
            );
        let is_current = self.current == index;
        let editing = self.editor_of(index);
        let written = match answer {
            Some(MergeAnswer::Custom(text)) => Some(
                div()
                    .p(px(GAP))
                    .bg(rgba(active_theme(cx).success_fill()))
                    .font_family(UiFont::mono_family(cx))
                    .child(text.clone()),
            ),
            _ => None,
        };
        let names = self.side_names(cx);
        div()
            .p(px(GAP))
            .child(
                div()
                    .id(("conflict", index))
                    .role(accesskit::Role::ListItem)
                    .aria_label(number)
                    .flex()
                    .flex_col()
                    .gap(px(GAP))
                    .p(px(GAP))
                    .bg(rgba(c.raised))
                    .border_1()
                    .border_color(rgba(if is_current { c.accent } else { c.line }))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.current = index;
                        cx.notify();
                    }))
                    .child(head)
                    .child(versions(conflict, &names, answer, cx))
                    .children(written)
                    .map(|card| match editing {
                        Some(editing) => card.child(editor(editing, cx)),
                        None => card.child(self.answer_buttons(index, cx)),
                    }),
            )
            .into_any_element()
    }

    fn answer_buttons(&self, index: usize, cx: &mut Context<Self>) -> Div {
        let answer = self.answers[index].as_ref();
        let take = |id: &'static str, name, taken: MergeAnswer| {
            Button::new((id, index), tr(cx, name))
                .checked(answer == Some(&taken))
                .on_click(cx.listener(move |this, _, _, cx| this.answer(index, taken.clone(), cx)))
        };
        let yours = take(
            "take-yours",
            "source-control-merge-take-yours",
            MergeAnswer::Yours,
        );
        let theirs = take(
            "take-theirs",
            "source-control-merge-take-theirs",
            MergeAnswer::Theirs,
        );
        let both = self.merge.conflicts[index].allows_both.then(|| {
            take(
                "take-both",
                "source-control-merge-take-both",
                MergeAnswer::Both,
            )
        });
        let edit = Button::new(("edit", index), tr(cx, "source-control-merge-edit"))
            .checked(matches!(answer, Some(MergeAnswer::Custom(_))))
            .on_click(cx.listener(move |this, _, window, cx| this.edit(index, window, cx)));
        div()
            .flex()
            .flex_row_for(direction(cx))
            .flex_wrap()
            .gap(px(GAP))
            .child(yours)
            .child(theirs)
            .children(both)
            .child(edit)
    }
}

fn editor(editing: &Editing, cx: &mut Context<MergeView>) -> Div {
    let index = editing.conflict;
    let label = tr(cx, "source-control-merge-edit-label");
    let bad = editing
        .is_bad
        .then(|| tr(cx, "source-control-merge-bad-text"));
    let done = Button::new("use-text", tr(cx, "source-control-merge-use-text"))
        .on_click(cx.listener(move |this, _, window, cx| this.use_text(index, window, cx)));
    let cancel = Button::new("stop-editing", tr(cx, "source-control-merge-stop-editing"))
        .on_click(cx.listener(move |this, _, window, cx| this.stop_editing(index, window, cx)));
    div()
        .flex()
        .flex_col()
        .gap(px(GAP))
        .child(
            TextArea::new("merged-text", &editing.text)
                .aria_label(label)
                .error(editing.is_bad),
        )
        .children(bad.map(|bad| FieldError::new("merged-text-problem", bad)))
        .child(
            div()
                .flex()
                .flex_row_for(direction(cx))
                .gap(px(GAP))
                .child(done)
                .child(cancel),
        )
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::rc::Rc;

    use hikari_shell::{DialogHost, I18nEntity, install_shell_globals};
    use hikari_test_support::{run_headless_no_gpu, viewport};
    use hikari_vcs::{RefName, VcsProblem};

    use super::super::super::tests::{Folder, SHELL, TestApp, new_repository};
    use super::*;

    #[test]
    fn text_being_typed_keeps_its_conflict_open_and_outlives_another_editor() {
        let folder = Folder::new();
        let root = folder.0.clone();
        let git = new_repository(&root);
        let commit = |texts: [&str; 2]| {
            let head = "[Script Info]\n\n[Events]\nFormat: Layer, Start, End, Style, Name, \
                MarginL, MarginR, MarginV, Effect, Text\n";
            let lines =
                texts.map(|text| format!("Dialogue: 0,0:00:01.00,0:00:02.00,A,,0,0,0,,{text}\n"));
            fs::write(root.join("ep01.ass"), format!("{head}{}", lines.concat())).unwrap();
            git.stage_files(&root, &["ep01.ass"]).unwrap();
            git.commit(&root, "Lines", false).unwrap();
        };
        commit(["one", "two"]);
        git.create_branch(&root, "side", None).unwrap();
        commit(["one, ours", "two, ours"]);
        git.switch_branch(&root, "side").unwrap();
        commit(["one, theirs", "two, theirs"]);
        git.switch_branch(&root, "main").unwrap();
        let merged = git.merge(&root, RefName::Branch("side"));
        assert_eq!(merged.unwrap_err().problem, VcsProblem::Conflict);
        let merge = git.open_merge(&root, "ep01.ass").unwrap().unwrap();
        assert_eq!(merge.conflicts.len(), 2);

        run_headless_no_gpu(move |session| async move {
            let view = session.update(|cx| {
                install_shell_globals(cx);
                let source_control = cx.new(|cx| SourceControl::new(Rc::new(TestApp), git, cx));
                cx.new(|cx| MergeView::new(source_control, root, merge, SHELL, cx))
            });
            let window = session
                .open_window(viewport(640, 480), |_, cx| {
                    let i18n = cx.new(|_| I18nEntity::bundled());
                    cx.new(|_| DialogHost::new(i18n))
                })
                .await?;
            session.update_window(window, |_, window, cx| {
                view.update(cx, |view, cx| {
                    for index in [0, 1] {
                        view.answer(index, MergeAnswer::Yours, cx);
                    }
                    assert_eq!(view.left(), 0);
                    view.edit(0, window, cx);
                    let first = view.editor_of(0).unwrap();
                    let written = first.text.read(cx).value().replace("ours", "by hand");
                    let typed = written.clone();
                    first
                        .text
                        .clone()
                        .update(cx, |text, cx| text.set_value(typed, window, cx));
                    view.edit(1, window, cx);
                    assert_eq!(view.left(), 2);
                    view.use_text(0, window, cx);
                    assert_eq!(view.left(), 1);
                    view.stop_editing(1, window, cx);
                    assert_eq!(view.left(), 0);
                    let answers = [MergeAnswer::Custom(written), MergeAnswer::Yours];
                    assert_eq!(view.answers, answers.map(Some));
                });
            })?;
            Ok(())
        })
        .unwrap();
    }
}
