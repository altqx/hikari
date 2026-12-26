use std::cell::Cell;
use std::collections::BTreeSet;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, Context, Div, Entity, EventEmitter,
    FocusHandle, Focusable, FontFeatures, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render,
    ScrollStrategy, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, UniformListScrollHandle, Window, accesskit, canvas, div,
    prelude::FluentBuilder as _, px, uniform_list,
};
use gpui_component::input::{InputEvent, TextareaState};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, ICON, JoinedEdges, LinkButton, ScrollBar, TextArea,
    ToolButton, button_height, icon_element, push_button_focused, rgba, with_tooltip,
};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, panel_padding_px,
    shell_window_of,
};
use hikari_theme::{Colour, ThemeMetrics};
use hikari_vcs::{
    ChangedFile, CommitAction, CommitBlocked, FileState, LocalBranch, MIN_GIT_VERSION,
    RepoOperation, SideBarNotice, UpstreamDistance, in_repo,
};
use hikari_workspace::explorer::{FileKind, classify};

use super::actions::{Actions, PickedRef};
use super::menus::{show_commit_menu, show_row_menu};
use super::rows::{Row, RowKey, Section, can_change, rows};
use super::service::{GitState, Repository, SourceControl, SourceControlHandle};
use super::text::{tr, tr_args, tr_name};

pub const PANEL_SOURCE_CONTROL: &str = "SourceControl";

const ROW_HEIGHT: f32 = 24.0;
const ROW_GAP: f32 = 6.0;
const INDENT: f32 = 14.0;
const SMALL_GAP: f32 = ThemeMetrics::SPACING[0];
const GAP: f32 = ThemeMetrics::SPACING[1];
const MESSAGE_LINES: (usize, usize) = (3, 8);

const WRITE_BUTTON_SIDE: f32 = 20.0;
const MESSAGE_TEXT_LEFT: f32 = 8.0;
const MESSAGE_TEXT_TOP: f32 = 6.0;
const COMMIT_KEY: &str = if cfg!(target_os = "macos") {
    "⌘Enter"
} else {
    "Ctrl+Enter"
};

const INSTALL_GIT_PAGE: &str = if cfg!(windows) {
    "https://git-scm.com/install/windows"
} else if cfg!(target_os = "macos") {
    "https://git-scm.com/install/mac"
} else {
    "https://git-scm.com/install/linux"
};

/// The Source control side bar (docs/ux/source-control.md).
pub struct SourceControlPanelView {
    source_control: Entity<SourceControl>,
    shell: WindowId,
    message: Entity<TextareaState>,
    message_of: Option<PathBuf>,
    focus: ListFocus,
    folded: BTreeSet<Section>,
    rows: Vec<Row>,
    selected: Option<RowKey>,
    scroll: UniformListScrollHandle,
    commit_menu_below: Rc<Cell<Bounds<Pixels>>>,
    list_bounds: Rc<Cell<Bounds<Pixels>>>,
    _subscriptions: Vec<Subscription>,
}

impl SourceControlPanelView {
    pub fn new(
        source_control: Entity<SourceControl>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shell = shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0));
        let message = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx);
            state.set_auto_grow(MESSAGE_LINES.0, MESSAGE_LINES.1, cx);
            state
        });
        let mut subscriptions = vec![
            cx.observe(&message, |_, _, cx| cx.notify()),
            cx.observe_in(&source_control, window, |this, _, window, cx| {
                this.sync(window, cx);
            }),
            cx.subscribe_in(
                &message,
                window,
                |this, message, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => {
                        let text = message.read(cx).value().to_string();
                        if let Some(root) = this.message_of.clone() {
                            this.source_control
                                .update(cx, |it, cx| it.set_message(&root, text, cx));
                        }
                    }
                    InputEvent::PressEnter {
                        secondary: true, ..
                    } => this.actions().commit(window, cx),
                    _ => {}
                },
            ),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) {
            subscriptions.push(cx.subscribe_in(
                &i18n,
                window,
                |this, _, _: &LocaleChanged, window, cx| this.sync(window, cx),
            ));
        }
        subscriptions.push(cx.observe_window_activation(window, |this, window, cx| {
            let repo = this.source_control.read(cx).current(this.shell);
            if repo.is_some_and(|repo| repo.is_unwatched) && window.is_window_active() {
                this.refresh(cx);
            }
        }));
        let mut this = Self {
            source_control,
            shell,
            message,
            message_of: None,
            focus: ListFocus::new(cx),
            folded: Section::folded_at_first(),
            rows: Vec::new(),
            selected: None,
            scroll: UniformListScrollHandle::new(),
            commit_menu_below: Rc::default(),
            list_bounds: Rc::default(),
            _subscriptions: subscriptions,
        };
        this.sync(window, cx);
        this
    }

    fn sync(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current = self.source_control.read(cx).current(self.shell);
        self.rows = current.map_or_else(Vec::new, |repo| rows(repo, &self.folded));
        let root = current.map(|repo| repo.root.clone());
        let text = current.map(|repo| repo.message.clone()).unwrap_or_default();
        self.message_of = root;
        self.message.update(cx, |message, cx| {
            if *message.value() != *text {
                message.set_value(text, window, cx);
            }
        });
        cx.notify();
    }

    fn actions(&self) -> Actions<'_> {
        Actions::new(&self.source_control, self.shell)
    }

    fn row_of(&self, key: &RowKey) -> Option<usize> {
        self.rows.iter().position(|row| row.key() == *key)
    }

    fn selected_index(&self) -> Option<usize> {
        self.row_of(self.selected.as_ref()?)
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.key());
            self.scroll.scroll_to_item(index, ScrollStrategy::Nearest);
            cx.notify();
        }
    }

    fn set_folded(&mut self, section: Section, is_folded: bool, cx: &mut Context<Self>) {
        if is_folded {
            self.folded.insert(section);
        } else {
            self.folded.remove(&section);
        }
        if let Some(repo) = self.source_control.read(cx).current(self.shell) {
            self.rows = rows(repo, &self.folded);
        }
        cx.notify();
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(index).cloned() {
            Some(Row::Heading {
                section, is_folded, ..
            }) => self.set_folded(section, !is_folded, cx),
            Some(Row::File {
                section: Section::Conflicts,
                file,
            }) => self.actions().open_merge(&file.path, window, cx),
            Some(Row::File { file, .. }) => self.open_file(&file.path, window, cx),
            Some(Row::Branch(branch)) if !branch.current => {
                let target = PickedRef::Branch(branch.name);
                self.actions().switch_to(target, window, cx);
            }
            Some(Row::RemoteBranch(branch)) => {
                let target = PickedRef::RemoteBranch(branch.name);
                self.actions().switch_to(target, window, cx);
            }
            _ => {}
        }
    }

    fn open_file(&self, path: &str, window: &mut Window, cx: &mut Context<Self>) {
        let source_control = self.source_control.read(cx);
        if let Some(repo) = source_control.current(self.shell) {
            let (app, path) = (source_control.app(), in_repo(&repo.root, path));
            app.open_file(&path, window, cx);
        }
    }

    fn click(
        &mut self,
        index: usize,
        event: &ClickEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(index, cx);
        window.focus(&self.focus.list, cx);
        match self.rows.get(index) {
            Some(Row::File {
                section: Section::Conflicts,
                file,
            }) if event.click_count() == 1 => {
                self.actions().open_merge(&file.path, window, cx);
            }
            Some(Row::File { section, file }) if event.click_count() == 1 => {
                self.actions().show_changes(*section, &file.path, cx);
            }
            Some(Row::Heading { .. }) => self.activate(index, window, cx),
            _ if event.click_count() == 2 => self.activate(index, window, cx),
            _ => {}
        }
    }

    fn open_menu(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(index, cx);
        if let Some(row) = self.rows.get(index).cloned() {
            show_row_menu((&self.source_control, self.shell), &row, at, window, cx);
        }
    }

    fn toggle_staged(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(Row::File { section, file }) = self.rows.get(index).cloned() else {
            return;
        };
        match section {
            Section::Staged => self.actions().unstage(vec![file.path], window, cx),
            Section::Conflicts => self.actions().mark_resolved(file.path, window, cx),
            _ => self.actions().stage(vec![file.path], window, cx),
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let last = self.rows.len().saturating_sub(1);
        let index = self.selected_index();
        let modifiers = event.keystroke.modifiers;
        let key = event.keystroke.key.as_str();
        if modifiers.control || modifiers.alt || modifiers.platform {
            return;
        }
        match (key, index) {
            ("up", _) => self.select(index.map_or(last, |at| at.saturating_sub(1)), cx),
            ("down", _) => self.select(index.map_or(0, |at| (at + 1).min(last)), cx),
            ("home", _) => self.select(0, cx),
            ("end", _) => self.select(last, cx),
            ("left" | "right", Some(at)) => {
                if let Some(&Row::Heading { section, .. }) = self.rows.get(at) {
                    let fold_key = if direction(cx).is_rtl() {
                        "right"
                    } else {
                        "left"
                    };
                    self.set_folded(section, key == fold_key, cx);
                }
            }
            ("enter", Some(at)) if !push_button_focused(window, cx) => {
                self.activate(at, window, cx)
            }
            ("space", Some(at)) if !push_button_focused(window, cx) => {
                self.toggle_staged(at, window, cx)
            }
            ("delete", Some(at)) => {
                if let Some(Row::File {
                    section: Section::Changes,
                    file,
                }) = self.rows.get(at)
                    && !file.is_submodule
                {
                    self.actions().discard(vec![file.path.clone()], window, cx);
                }
            }
            ("menu", Some(at)) => self.open_menu_at_row(at, window, cx),
            ("f10", Some(at)) if modifiers.shift => self.open_menu_at_row(at, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_menu_at_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let mut at = self.list_bounds.get().origin;
        let scrolled = self.scroll.0.borrow().base_handle.offset().y;
        at.x += px(INDENT);
        at.y += px((index + 1) as f32 * ROW_HEIGHT) + scrolled;
        self.open_menu(index, at, window, cx);
    }
}

impl EventEmitter<PanelEvent> for SourceControlPanelView {}

impl BasePanel for SourceControlPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_SOURCE_CONTROL
    }
}

impl Panel for SourceControlPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr(cx, "source-control-panel-title")
    }
}

/// Shows the [`SourceControlHandle`]'s repositories.
pub struct SourceControlPanelRegistration;

impl PanelRegistration for SourceControlPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("source-control".into()),
            preferred_placement: DockPlacement::Right,
            ..PanelDescriptor::new(PANEL_SOURCE_CONTROL, "source-control-panel-title")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let source_control = cx.global::<SourceControlHandle>().0.clone();
        let view = cx.new(|cx| SourceControlPanelView::new(source_control, window, cx));
        DockPanelEntry::new(meta, view)
    }
}

impl Focusable for SourceControlPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.panel.clone()
    }
}

/// The dock tracks the panel's own focus around the panel, so the list inside has another one.
pub(crate) struct ListFocus {
    pub panel: FocusHandle,
    pub list: FocusHandle,
}

impl ListFocus {
    pub fn new(cx: &mut App) -> Self {
        Self {
            panel: cx.focus_handle(),
            list: cx.focus_handle().tab_stop(true),
        }
    }

    /// Hands the panel's focus on to its list, and back when the list isn't shown any more.
    pub fn follow(&self, is_listed: bool, window: &mut Window, cx: &mut App) {
        let (from, to) = match is_listed {
            true => (&self.panel, &self.list),
            false => (&self.list, &self.panel),
        };
        if from.is_focused(window) {
            let to = to.clone();
            window.defer(cx, move |window, cx| window.focus(&to, cx));
        }
    }
}

pub(crate) fn direction(cx: &App) -> LayoutDirection {
    cx.try_global::<I18nHandle>()
        .map_or(LayoutDirection::Ltr, |i18n| i18n.0.read(cx).direction())
}

pub(crate) fn column() -> Div {
    div().flex().flex_col()
}

pub(crate) fn one_line(text: impl Into<SharedString>) -> Div {
    div()
        .min_w_0()
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .child(text.into())
}

pub(crate) fn measured(bounds: &Rc<Cell<Bounds<Pixels>>>) -> impl IntoElement + use<> {
    let bounds = Rc::clone(bounds);
    canvas(move |seen, _, _| bounds.set(seen), |_, _, _, _| {})
        .absolute()
        .inset_0()
}

impl Render for SourceControlPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.source_control.read(cx).is_used() {
            let source_control = self.source_control.clone();
            cx.defer(move |cx| source_control.update(cx, |it, cx| it.begin_use(cx)));
        }
        let is_listed = self.is_listed(cx);
        self.focus.follow(is_listed, window, cx);
        let c = ControlColours::active(cx);
        let panel = column()
            .id("source-control")
            .size_full()
            .min_h_0()
            .bg(rgba(c.panel))
            .text_color(rgba(c.text))
            .text_align_for(direction(cx));
        let source_control = self.source_control.read(cx);
        match source_control.git() {
            GitState::Checking => return panel,
            GitState::Missing => return panel.child(needs_git(&self.source_control, None, cx)),
            GitState::TooOld(version) => {
                let version = version.to_string();
                return panel.child(needs_git(&self.source_control, Some(&version), cx));
            }
            GitState::Ready(_) => {}
        }
        let Some(repo) = source_control.current(self.shell) else {
            return panel.child(self.without_repository(cx));
        };
        if repo.snapshot.is_none() {
            let failure = repo.cannot_read.as_ref();
            let reason = failure.map(|it| it.message.lines().next().unwrap_or("").to_owned());
            return panel.children(reason.map(|reason| self.cannot_read(reason, cx)));
        }
        let top = column()
            .flex_shrink_0()
            .gap(px(GAP))
            .p(panel_padding_px())
            .child(self.header(window, cx))
            .children(self.old_list_bar(window, cx))
            .children(self.notice_bar(window, cx))
            .child(self.commit_box(window, cx))
            .children(self.job_row(cx));
        panel.child(top).child(self.list(cx))
    }
}

impl SourceControlPanelView {
    fn is_listed(&self, cx: &App) -> bool {
        let source_control = self.source_control.read(cx);
        let repo = source_control.current(self.shell);
        matches!(source_control.git(), GitState::Ready(_))
            && repo.is_some_and(|repo| repo.snapshot.is_some())
    }

    fn without_repository(&self, cx: &mut Context<Self>) -> Div {
        if self.source_control.read(cx).is_searching(self.shell) {
            return div();
        }
        let clone = Button::new(
            "clone-repository",
            tr(cx, "source-control-clone-repository"),
        )
        .on_click(cx.listener(|this, _, window, cx| {
            this.actions().clone_repository(window, cx);
        }));
        let offer = self.offer(cx);
        if !self.source_control.read(cx).has_project(self.shell) {
            if let Some(offer) = offer {
                return filling(offer.with_icon("source-control"));
            }
            let open = Button::new("open-folder", tr(cx, "source-control-open-folder")).on_click(
                cx.listener(|this, _, window, cx| {
                    let app = this.source_control.read(cx).app();
                    app.open_folder(window, cx);
                }),
            );
            return filling(
                empty_state(tr(cx, "source-control-no-repository"))
                    .with_button(open)
                    .with_button(clone),
            );
        }
        let can_start = self
            .source_control
            .read(cx)
            .can_start_repository(self.shell, cx);
        let start = Button::new(
            "start-repository",
            tr(cx, "source-control-start-repository"),
        )
        .primary()
        .disabled(!can_start)
        .when(!can_start, |button| {
            button.tooltip(tr(cx, "source-control-trust-first"))
        })
        .on_click(cx.listener(|this, _, window, cx| {
            this.actions().start_repository(window, cx);
        }));
        let folder = self.source_control.read(cx).folder(self.shell);
        let trust = folder.filter(|_| !can_start).map(|folder| {
            let folder = folder.to_path_buf();
            Button::new("trust-folder", tr(cx, "project-trust-folder-ask")).on_click(cx.listener(
                move |this, _, _, cx| {
                    this.source_control
                        .update(cx, |it, cx| it.ask_to_trust(&folder, cx));
                },
            ))
        });
        let title = tr(cx, "source-control-folder-has-no-repository");
        let start = empty_state(title)
            .with_button(start)
            .when_some(trust, EmptyStateView::with_button)
            .with_button(clone);
        column()
            .flex_1()
            .min_h_0()
            .child(filling(start))
            .children(offer.map(filling))
    }

    fn offer(&self, cx: &mut Context<Self>) -> Option<EmptyStateView> {
        let source_control = self.source_control.read(cx);
        let root = source_control.offered(self.shell)?.to_path_buf();
        let title = tr_name(
            cx,
            "source-control-wide-repository",
            &root.to_string_lossy(),
        );
        let detail = tr(cx, "source-control-wide-repository-detail");
        let open = Button::new("open-offered", tr(cx, "source-control-open-repository")).on_click(
            cx.listener(move |this, _, _, cx| {
                this.source_control
                    .update(cx, |it, cx| it.open_offered(root.clone(), cx));
            }),
        );
        Some(
            EmptyStateView::new(title)
                .with_detail(detail)
                .with_button(open),
        )
    }

    fn cannot_read(&self, reason: String, cx: &mut Context<Self>) -> Div {
        let again = self.read_again(cx);
        let title = tr(cx, "source-control-cannot-read");
        filling(empty_state(title).with_detail(reason).with_button(again))
    }

    fn header(&self, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let source_control = self.source_control.read(cx);
        let Some(current) = source_control.current(self.shell) else {
            return div().into_any_element();
        };
        let c = ControlColours::active(cx);
        let head = current.head().unwrap_or_default();
        let row = div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(ROW_GAP));
        let repositories: Vec<&Repository> = source_control.repositories_in(self.shell).collect();
        if repositories.len() < 2 {
            return row
                .child(one_line(current.name()).font_weight(FontWeight::SEMIBOLD))
                .children(icon_element("branch", ICON, c.muted, false, window, cx))
                .child(one_line(head).flex_1().text_color(rgba(c.muted)))
                .children(self.sync_buttons(current, cx))
                .into_any_element();
        }
        let roots: Vec<PathBuf> = repositories.iter().map(|repo| repo.root.clone()).collect();
        let names = repositories
            .iter()
            .map(|repo| match repo.head() {
                Some(head) => format!("{} · {head}", repo.name()).into(),
                None => repo.name().into(),
            })
            .collect();
        let at = roots.iter().position(|root| *root == current.root);
        let sync = self.sync_buttons(current, cx);
        let (picker, shell) = (self.source_control.clone(), self.shell);
        let picker = ComboBox::new("source-control-repository", names, at)
            .aria_label(tr(cx, "source-control-repository"))
            .on_select(move |index, _, cx| {
                picker.update(cx, |it, cx| it.pick(shell, &roots[index], cx));
            });
        row.child(div().flex_1().min_w_0().child(picker))
            .children(sync)
            .into_any_element()
    }

    fn sync_buttons(&self, repo: &Repository, cx: &Context<Self>) -> [ToolButton; 2] {
        let bar = repo.side_bar().filter(|_| !repo.is_busy());
        let publishes = bar.is_some_and(|bar| bar.publishes_branch());
        let push = if publishes {
            "source-control-publish-branch"
        } else {
            "source-control-push"
        };
        let can_publish = self.actions().can_publish(cx);
        let push = if can_publish {
            ToolButton::new("publish", "publish", tr(cx, "source-control-publish")).on_click(
                cx.listener(|this, _, window, cx| {
                    this.actions().publish(window, cx);
                }),
            )
        } else {
            ToolButton::new("push", "push", tr(cx, push))
                .disabled(!bar.is_some_and(|bar| bar.pushed_branch().is_some()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.actions().push(window, cx);
                }))
        };
        [
            ToolButton::new("pull", "pull", tr(cx, "source-control-pull"))
                .disabled(!bar.is_some_and(|bar| bar.can_pull()))
                .on_click(cx.listener(|this, _, window, cx| {
                    this.actions().pull(false, window, cx);
                })),
            push,
        ]
    }

    fn notice_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let repo = self.source_control.read(cx).current(self.shell)?;
        let Some(notice) = repo.side_bar()?.notice() else {
            return self.cannot_watch_bar(window, cx);
        };
        let is_busy = repo.is_busy();
        let root = repo.root.clone();
        let into = repo.head().unwrap_or_default();
        let (icon, text, button) = match notice {
            SideBarNotice::Untrusted => (
                "untrusted",
                tr_name(cx, "source-control-untrusted-banner", &repo.name()),
                Button::new("trust-folder", tr(cx, "project-trust-folder-ask")).on_click(
                    cx.listener(move |this, _, _, cx| {
                        this.source_control
                            .update(cx, |it, cx| it.ask_to_trust(&root, cx));
                    }),
                ),
            ),
            SideBarNotice::DriversMissing => (
                "merge",
                tr(cx, "source-control-drivers-missing"),
                Button::new("define-drivers", tr(cx, "source-control-define-drivers"))
                    .disabled(is_busy)
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.actions().define_drivers(window, cx);
                    })),
            ),
            SideBarNotice::Operation { open, conflicts } => {
                let is_merge = open.kind == RepoOperation::Merge;
                let id = match (is_merge, open.branch.is_some()) {
                    (true, true) => "source-control-merge-in-progress",
                    (true, false) => "source-control-unnamed-merge-in-progress",
                    (false, _) => "source-control-rebase-in-progress",
                };
                let values = [
                    ("name", open.branch.unwrap_or_default().into()),
                    ("into", into.into()),
                    ("conflicts", conflicts.into()),
                ];
                let label = if is_merge {
                    "source-control-abort-merge"
                } else {
                    "source-control-abort-rebase"
                };
                (
                    if is_merge { "merge" } else { "branch" },
                    tr_args(cx, id, values),
                    Button::new("abort-operation", tr(cx, label))
                        .disabled(is_busy)
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.actions().abort(is_merge, window, cx);
                        })),
                )
            }
        };
        Some(bar(icon, text, button, window, cx))
    }

    fn old_list_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let repo = self.source_control.read(cx).current(self.shell)?;
        let failure = repo.cannot_read.as_ref()?;
        let title = tr(cx, "source-control-cannot-read");
        let reason = failure.message.lines().next().unwrap_or_default();
        let text = format!("{title}. {reason}").into();
        Some(bar("notice-error", text, self.read_again(cx), window, cx))
    }

    fn read_again(&self, cx: &mut Context<Self>) -> Button {
        Button::new("read-again", tr(cx, "source-control-check-again")).on_click(cx.listener(
            |this, _, _, cx| {
                this.source_control
                    .update(cx, |it, cx| it.update_engines(cx));
            },
        ))
    }

    fn cannot_watch_bar(&self, window: &Window, cx: &mut Context<Self>) -> Option<Div> {
        let repo = self.source_control.read(cx).current(self.shell)?;
        if !repo.is_unwatched {
            return None;
        }
        let refresh = Button::new("refresh", tr(cx, "source-control-refresh"))
            .on_click(cx.listener(|this, _, _, cx| this.refresh(cx)));
        let text = tr(cx, "source-control-cannot-watch");
        Some(bar("notice-warning", text, refresh, window, cx))
    }

    fn refresh(&self, cx: &App) {
        self.source_control.read(cx).refresh(self.shell);
    }

    fn commit_box(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(repo) = self.source_control.read(cx).current(self.shell) else {
            return div();
        };
        let Some(bar) = repo.side_bar() else {
            return div();
        };
        let button = bar.commit_button(&repo.message);
        let (can_write, is_busy) = (bar.can_write(), repo.is_busy());
        let head = repo.head().unwrap_or_default();
        let label = match button.action {
            CommitAction::Commit => "source-control-commit",
            CommitAction::CommitAll => "source-control-commit-all",
            CommitAction::ContinueRebase => "source-control-continue-rebase",
        };
        let help = button.blocked.map(|blocked| match blocked {
            CommitBlocked::Untrusted => "source-control-trust-to-commit",
            CommitBlocked::Conflicts => "source-control-commit-disabled-conflicts",
            CommitBlocked::NothingToCommit => "source-control-commit-disabled-no-changes",
            CommitBlocked::OnlyMedia => "source-control-only-media",
            CommitBlocked::NoMessage => "source-control-commit-disabled-no-message",
        });
        let commit = Button::new("commit", tr(cx, label))
            .primary()
            .joined(JoinedEdges {
                left: false,
                right: true,
            })
            .disabled(help.is_some() || is_busy)
            .when_some(help, |button, help| button.tooltip(tr(cx, help)))
            .on_click(cx.listener(|this, _, window, cx| this.actions().commit(window, cx)));
        let more = Button::new("commit-more", "")
            .icon("chevron-down")
            .height(button_height(window, cx))
            .primary()
            .joined(JoinedEdges {
                left: true,
                right: false,
            })
            .disabled(!can_write || is_busy)
            .tooltip(tr(cx, "source-control-more-ways-to-commit"))
            .on_click(cx.listener(|this, _, window, cx| {
                let below = this.commit_menu_below.get();
                show_commit_menu((&this.source_control, this.shell), below, window, cx);
            }));
        let split = div()
            .relative()
            .flex()
            .flex_row_for(direction(cx))
            .child(measured(&self.commit_menu_below))
            .child(column().flex_1().min_w_0().child(commit))
            .child(more);
        column()
            .gap(px(SMALL_GAP))
            .child(self.message_box(head, can_write, cx))
            .child(split)
    }

    fn message_box(&self, head: String, can_write: bool, cx: &mut Context<Self>) -> Div {
        let hint = tr_args(
            cx,
            "source-control-message-placeholder",
            [("key", COMMIT_KEY.into()), ("branch", head.into())],
        );
        let button = self.write_message_button(cx);
        let at_end = if button.is_some() {
            WRITE_BUTTON_SIDE + SMALL_GAP
        } else {
            MESSAGE_TEXT_LEFT
        };
        let (left, right) = match direction(cx) {
            LayoutDirection::Ltr => (MESSAGE_TEXT_LEFT, at_end),
            LayoutDirection::Rtl => (at_end, MESSAGE_TEXT_LEFT),
        };
        let muted = rgba(ControlColours::active(cx).muted);
        let is_empty = self.message.read(cx).value().is_empty();
        div()
            .relative()
            .child(
                TextArea::new("commit-message", &self.message)
                    .aria_label(tr(cx, "source-control-message"))
                    .aria_description(hint.clone())
                    .disabled(!can_write),
            )
            .when(is_empty, |message_box| {
                let hint = one_line(hint).absolute().top(px(MESSAGE_TEXT_TOP));
                message_box.child(hint.left(px(left)).right(px(right)).text_color(muted))
            })
            .children(button)
    }

    fn write_message_button(&self, cx: &mut Context<Self>) -> Option<Div> {
        let actions = self.actions();
        let is_writing = actions.current(cx)?.is_writing_message();
        if !is_writing && !actions.can_write_message(cx) {
            return None;
        }
        let (icon, label) = if is_writing {
            ("media-stop", "source-control-stop-writing-message")
        } else {
            ("ai-assistant", "source-control-write-message")
        };
        let button = ToolButton::new("write-message", icon, tr(cx, label))
            .side(WRITE_BUTTON_SIDE)
            .on_click(cx.listener(|this, _, window, cx| {
                this.actions().write_message(window, cx);
            }));
        let corner = div().absolute().top(px(2.0));
        let corner = match direction(cx) {
            LayoutDirection::Ltr => corner.right(px(2.0)),
            LayoutDirection::Rtl => corner.left(px(2.0)),
        };
        Some(corner.child(button))
    }

    fn job_row(&self, cx: &mut Context<Self>) -> Option<Div> {
        let repo = self.source_control.read(cx).current(self.shell)?;
        let job = repo.slow_job()?;
        let root = repo.root.clone();
        let mut text = tr(cx, job.doing).to_string();
        if let Some(progress) = &job.progress {
            text = format!("{text} {}%", progress.percent);
        }
        let c = ControlColours::active(cx);
        let cancel = LinkButton::new("cancel-job", tr(cx, "source-control-cancel")).on_click(
            cx.listener(move |this, _, _, cx| {
                this.source_control
                    .update(cx, |it, _| it.cancel_slow_job(&root));
            }),
        );
        Some(
            div()
                .flex()
                .flex_row_for(direction(cx))
                .items_center()
                .gap(px(GAP))
                .child(one_line(text).flex_1().text_color(rgba(c.muted)))
                .child(cancel),
        )
    }

    fn list(&self, cx: &mut Context<Self>) -> Stateful<Div> {
        let count = self.rows.len();
        let scrolled = self.scroll.0.borrow().base_handle.clone();
        let list = uniform_list(
            "source-control-rows",
            count,
            cx.processor(|this, range: Range<usize>, window, cx| {
                range
                    .map(|index| this.row(index, window, cx))
                    .collect::<Vec<_>>()
            }),
        )
        .track_scroll(&self.scroll)
        .size_full();
        div()
            .id("source-control-list")
            .role(accesskit::Role::Tree)
            .aria_label(tr(cx, "source-control-panel-title"))
            .relative()
            .flex_1()
            .min_h_0()
            .track_focus(&self.focus.list)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(measured(&self.list_bounds))
            .child(list)
            .child(ScrollBar::vertical("source-control-scroll", &scrolled).at_edge())
    }

    fn is_selected(&self, index: usize) -> bool {
        let row = self.rows.get(index).map(Row::key);
        row.is_some() && row == self.selected
    }

    fn row(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let Some(row) = self.rows.get(index) else {
            return div().into_any_element();
        };
        let c = ControlColours::active(cx);
        let is_selected = self.is_selected(index);
        let depth = match row {
            Row::Heading { section, .. } => u8::from(section.is_inside_branches()),
            Row::RemoteBranch(_) | Row::Tag(_) => 2,
            _ => 1,
        };
        let inset = px(GAP + f32::from(depth) * INDENT);
        let is_rtl = direction(cx).is_rtl();
        let base = div()
            .id(("source-control-row", index))
            .group(row_group(index))
            .role(accesskit::Role::TreeItem)
            .aria_selected(is_selected)
            .relative()
            .w_full()
            .h(px(ROW_HEIGHT))
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(ROW_GAP))
            .px(px(GAP))
            .map(|row| if is_rtl { row.pr(inset) } else { row.pl(inset) })
            .when(is_selected, |row| row.bg(rgba(c.select)))
            .when(!is_selected, |row| row.hover(move |s| s.bg(rgba(c.raised))))
            .on_click(cx.listener(move |this, event, window, cx| {
                this.click(index, event, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, event: &MouseDownEvent, window, cx| {
                    this.open_menu(index, event.position, window, cx);
                }),
            );
        match row {
            Row::Heading {
                section,
                count,
                is_folded,
            } => self.heading_row(base, index, (*section, *count, *is_folded), window, cx),
            Row::File { section, file } => self.file_row(base, index, *section, file, window, cx),
            Row::Branch(branch) => branch_row(base, branch, window, cx),
            Row::RemoteBranch(branch) => ref_row(base, "branch", &branch.name, window, cx),
            Row::Tag(tag) => ref_row(base, "checkpoint", &tag.name, window, cx),
            Row::Stash(stash) => base
                .aria_label(stash.message.clone())
                .children(icon_element("stash", ICON, c.muted, false, window, cx))
                .child(one_line(stash.message.clone()).flex_1())
                .child(
                    div()
                        .flex_shrink_0()
                        .text_color(rgba(c.muted))
                        .child(age(stash.time, cx)),
                )
                .into_any_element(),
        }
    }

    fn heading_row(
        &self,
        base: Stateful<Div>,
        index: usize,
        (section, count, is_folded): (Section, usize, bool),
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let title = tr(cx, section.title());
        let chevron = match (is_folded, direction(cx).is_rtl()) {
            (false, _) => "chevron-down",
            (true, false) => "chevron-right",
            (true, true) => "chevron-left",
        };
        let can_change = self
            .source_control
            .read(cx)
            .current(self.shell)
            .is_some_and(can_change);
        let actions =
            row_buttons(index, self.is_selected(index), cx).when(
                can_change,
                |actions| match section {
                    Section::Staged => actions.child(
                        ToolButton::new(
                            ("unstage-all", index),
                            "unstage",
                            tr(cx, "source-control-unstage-all"),
                        )
                        .no_focus()
                        .on_click(on_button(cx, |this, window, cx| {
                            this.actions().unstage_all(window, cx);
                        })),
                    ),
                    Section::Changes => actions
                        .child(
                            ToolButton::new(
                                ("discard-all", index),
                                "discard",
                                tr(cx, "source-control-discard-all"),
                            )
                            .no_focus()
                            .on_click(on_button(
                                cx,
                                |this, window, cx| {
                                    this.actions().discard_all(window, cx);
                                },
                            )),
                        )
                        .child(
                            ToolButton::new(
                                ("stage-all", index),
                                "stage",
                                tr(cx, "source-control-stage-all"),
                            )
                            .no_focus()
                            .on_click(on_button(
                                cx,
                                |this, window, cx| {
                                    this.actions().stage_all(window, cx);
                                },
                            )),
                        ),
                    _ => actions,
                },
            );
        base.aria_label(format!("{title}, {count}"))
            .aria_expanded(!is_folded)
            .children(icon_element(chevron, ICON, c.muted, false, window, cx))
            .child(one_line(title).font_weight(FontWeight::SEMIBOLD))
            .child(
                div()
                    .font_features(tnum())
                    .text_color(rgba(c.muted))
                    .child(count.to_string()),
            )
            .child(actions)
            .into_any_element()
    }

    fn file_row(
        &self,
        base: Stateful<Div>,
        index: usize,
        section: Section,
        file: &ChangedFile,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let c = ControlColours::active(cx);
        let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        let is_left_out = section == Section::Changes && file.is_media;
        let note = if is_left_out {
            tr(cx, "source-control-left-out")
        } else {
            folder.to_owned().into()
        };
        let what = tr(cx, change_name(file.change));
        let can_change = self
            .source_control
            .read(cx)
            .current(self.shell)
            .is_some_and(can_change);
        let shown = file.path.clone();
        let is_in_conflict = section == Section::Conflicts;
        let (icon, label) = if is_in_conflict {
            ("merge", "source-control-resolve-conflicts")
        } else {
            ("changes", "source-control-open-changes")
        };
        let changes = ToolButton::new(("open-changes", index), icon, tr(cx, label))
            .no_focus()
            .on_click(on_button(cx, move |this, window, cx| {
                if is_in_conflict {
                    this.actions().open_merge(&shown, window, cx);
                } else {
                    this.actions().show_changes(section, &shown, cx);
                }
            }));
        let opened = file.path.clone();
        let open = ToolButton::new(
            ("open-file", index),
            "open-subtitles",
            tr(cx, "source-control-open-file"),
        )
        .no_focus()
        .on_click(on_button(cx, move |this, window, cx| {
            this.open_file(&opened, window, cx)
        }));
        let discarded = file.path.clone();
        let discard = ToolButton::new(
            ("discard", index),
            "discard",
            tr(cx, "source-control-discard-ellipsis"),
        )
        .no_focus()
        .on_click(on_button(cx, move |this, window, cx| {
            this.actions().discard(vec![discarded.clone()], window, cx);
        }));
        let (stage_icon, stage_label) = match section {
            Section::Staged => ("unstage", "source-control-unstage"),
            Section::Conflicts => ("check-passed", "source-control-mark-resolved"),
            _ => ("stage", "source-control-stage"),
        };
        let stage = ToolButton::new(("stage", index), stage_icon, tr(cx, stage_label))
            .no_focus()
            .on_click(on_button(cx, move |this, window, cx| {
                this.toggle_staged(index, window, cx)
            }));
        let actions = row_buttons(index, self.is_selected(index), cx)
            .child(changes)
            .child(open)
            .when(
                can_change && section == Section::Changes && !file.is_submodule,
                |actions| actions.child(discard),
            )
            .when(can_change, |actions| actions.child(stage));
        let letter = div()
            .id(("change", index))
            .flex_shrink_0()
            .w(px(12.0))
            .text_center()
            .text_color(rgba(change_colour(file.change, cx)))
            .child(file.change.letter().to_string());
        base.aria_label(format!("{name}, {what}, {note}"))
            .children(icon_element(
                file_icon(name),
                ICON,
                c.text,
                false,
                window,
                cx,
            ))
            .child(one_line(name.to_owned()))
            .child(one_line(note).flex_1().text_color(rgba(c.muted)))
            .child(with_tooltip(letter, Some(what)))
            .child(actions)
            .into_any_element()
    }
}

pub(crate) fn filling(empty: EmptyStateView) -> Div {
    div().flex_1().min_h_0().child(empty)
}

pub(crate) fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

fn empty_state(title: SharedString) -> EmptyStateView {
    EmptyStateView::new(title).with_icon("source-control")
}

pub(crate) fn needs_git(
    source_control: &Entity<SourceControl>,
    too_old: Option<&str>,
    cx: &App,
) -> Div {
    let (title, detail) = match too_old {
        Some(version) => {
            let versions = [
                ("version", version.into()),
                ("needed", needed_version().into()),
            ];
            (tr_args(cx, "source-control-git-too-old", versions), None)
        }
        None => (
            tr(cx, "source-control-git-missing"),
            Some(tr_name(
                cx,
                "source-control-git-missing-detail",
                &needed_version(),
            )),
        ),
    };
    let install = Button::new("install-git", tr(cx, "source-control-install-git"))
        .on_click(|_, _, cx| cx.open_url(INSTALL_GIT_PAGE));
    let it = source_control.clone();
    let choose = Button::new("choose-git", tr(cx, "source-control-choose-git"))
        .on_click(move |_, window, cx| it.read(cx).app().choose_git(window, cx));
    let it = source_control.clone();
    let again = Button::new("check-git", tr(cx, "source-control-check-again"))
        .on_click(move |_, _, cx| it.update(cx, |it, cx| it.check_git(cx)));
    filling(
        empty_state(title)
            .when_some(detail, EmptyStateView::with_detail)
            .with_button(install)
            .with_button(choose)
            .with_button(again),
    )
}

fn on_button<F>(
    cx: &Context<SourceControlPanelView>,
    run: F,
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<F>
where
    F: Fn(&mut SourceControlPanelView, &mut Window, &mut Context<SourceControlPanelView>) + 'static,
{
    let view = cx.weak_entity();
    move |_, window, cx| {
        cx.stop_propagation();
        let _ = view.update(cx, |view, cx| run(view, window, cx));
    }
}

fn row_group(index: usize) -> SharedString {
    format!("source-control-row-{index}").into()
}

fn row_buttons(index: usize, is_selected: bool, cx: &App) -> Div {
    const BESIDE_LETTER: f32 = 24.0;
    let c = ControlColours::active(cx);
    div()
        .absolute()
        .top_0()
        .h_full()
        .map(|buttons| {
            if direction(cx).is_rtl() {
                buttons.left(px(BESIDE_LETTER))
            } else {
                buttons.right(px(BESIDE_LETTER))
            }
        })
        .flex()
        .flex_row_for(direction(cx))
        .items_center()
        .bg(rgba(if is_selected { c.select } else { c.raised }))
        .invisible()
        .group_hover(row_group(index), |s| s.visible())
}

fn bar(icon: &str, text: SharedString, button: Button, window: &Window, cx: &App) -> Div {
    let c = ControlColours::active(cx);
    let text = div()
        .flex()
        .flex_row_for(direction(cx))
        .gap(px(ROW_GAP))
        .children(icon_element(icon, ICON, c.warning, false, window, cx))
        .child(div().flex_1().min_w_0().child(text));
    column()
        .gap(px(GAP))
        .p(px(GAP))
        .rounded(px(ThemeMetrics::RADIUS))
        .bg(rgba(c.raised))
        .border_1()
        .border_color(rgba(c.line))
        .child(text)
        .child(buttons(cx).child(button))
}

pub(crate) fn buttons(cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .flex_row_for(direction(cx))
        .gap(px(GAP))
}

fn branch_row(base: Stateful<Div>, branch: &LocalBranch, window: &Window, cx: &App) -> AnyElement {
    let c = ControlColours::active(cx);
    let distance = branch
        .upstream
        .as_ref()
        .and_then(|upstream| match upstream.distance {
            UpstreamDistance::Gone => Some(tr(cx, "source-control-upstream-gone")),
            UpstreamDistance::Commits {
                ahead: 0,
                behind: 0,
            } => None,
            UpstreamDistance::Commits { ahead, behind } => {
                Some(format!("↓{behind} ↑{ahead}").into())
            }
        });
    let name = one_line(branch.name.clone()).flex_1();
    base.aria_label(branch.name.clone())
        .children(icon_element("branch", ICON, c.muted, false, window, cx))
        .child(if branch.current {
            name.font_weight(FontWeight::SEMIBOLD)
        } else {
            name
        })
        .children(distance.map(|text| {
            div()
                .flex_shrink_0()
                .font_features(tnum())
                .text_color(rgba(c.muted))
                .child(text)
        }))
        .into_any_element()
}

fn ref_row(base: Stateful<Div>, icon: &str, name: &str, window: &Window, cx: &App) -> AnyElement {
    let c = ControlColours::active(cx);
    base.aria_label(name.to_owned())
        .children(icon_element(icon, ICON, c.muted, false, window, cx))
        .child(one_line(name.to_owned()).flex_1())
        .into_any_element()
}

fn needed_version() -> String {
    format!("{}.{}", MIN_GIT_VERSION.major, MIN_GIT_VERSION.minor)
}

fn change_colour(change: FileState, cx: &App) -> Colour {
    let roles = active_theme(cx).roles;
    match change {
        FileState::Modified | FileState::Renamed => roles.accent(),
        FileState::Added | FileState::New => roles.success(),
        FileState::Deleted => roles.danger(),
        FileState::Conflict => roles.warning(),
    }
}

fn change_name(change: FileState) -> &'static str {
    match change {
        FileState::Modified => "source-control-modified",
        FileState::Added => "source-control-added",
        FileState::New => "source-control-new",
        FileState::Deleted => "source-control-deleted",
        FileState::Renamed => "source-control-renamed",
        FileState::Conflict => "source-control-in-conflict",
    }
}

pub(crate) fn file_icon(name: &str) -> &'static str {
    match classify(name) {
        _ if Path::new(name).extension().is_some_and(|e| e == "hss") => "file-subtitles",
        FileKind::Subtitles => "file-subtitles",
        FileKind::Video => "file-video",
        FileKind::Audio => "file-audio",
        FileKind::Keyframes => "file-keyframes",
        FileKind::Timecodes => "file-timecodes",
        FileKind::Fonts | FileKind::Chapters | FileKind::Other => "file-other",
    }
}

pub(crate) fn age(time: i64, cx: &App) -> SharedString {
    const MINUTE: i64 = 60;
    const HOUR: i64 = 60 * MINUTE;
    const DAY: i64 = 24 * HOUR;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |now| i64::try_from(now.as_secs()).unwrap_or(i64::MAX));
    let seconds = (now - time).max(0);
    let (id, count) = match seconds {
        ..MINUTE => return tr(cx, "source-control-just-now"),
        MINUTE..HOUR => ("source-control-minutes-ago", seconds / MINUTE),
        HOUR..DAY => ("source-control-hours-ago", seconds / HOUR),
        _ => ("source-control-days-ago", seconds / DAY),
    };
    tr_args(cx, id, [("count", count.into())])
}
