use std::cell::Cell;
use std::collections::BTreeSet;
use std::path::PathBuf;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, ClickEvent, ClipboardItem, Context, Div, Entity,
    EventEmitter, FocusHandle, Focusable, FontWeight, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, Render,
    ScrollHandle, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window, accesskit, div, prelude::FluentBuilder as _, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_settings::WindowId;
use hikari_shell::controls::{
    Button, ComboBox, ControlColours, FieldError, ICON, ScrollBar, TextField, ToolButton,
    icon_element, push_button_focused, rgba, with_tooltip,
};
use hikari_shell::{
    ContextMenuSpec, EmptyStateView, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, MenuItem, PanelDescriptor, PanelRegistration, active_theme,
    panel_padding_px, record_bounds, shell_window_of, show_context_menu,
};
use hikari_theme::{Colour, ThemeMetrics};
use hikari_vcs::hosts::overview::{PullRequestRow, ReviewState};
use hikari_vcs::hosts::{CheckStatus, HostKind, PullRequestState};
use hikari_vcs::{VcsFailure, VcsProblem};

use super::by_kind;
use super::rows::{Row, RowKey, Section, rows};
use super::service::{PullRequests, PullRequestsHandle, Whereabouts};
use super::tab::open_pull_request;
use crate::accounts::{connect_host, sign_in_to};
use crate::source_control::{
    Actions, GitState, ListFocus, SourceControl, age, buttons, column, direction, filling,
    needs_git, one_line, reason_of, tnum, tr, tr_args, tr_name,
};

pub const PANEL_PULL_REQUESTS: &str = "PullRequests";

const HEADING_HEIGHT: f32 = 24.0;
const ROW_HEIGHT: f32 = 40.0;
const ROW_GAP: f32 = 6.0;
const INDENT: f32 = 14.0;
const GAP: f32 = ThemeMetrics::SPACING[1];

/// The Pull requests side bar (docs/ux/source-control.md).
pub struct PullRequestsPanelView {
    pull_requests: Entity<PullRequests>,
    source_control: Entity<SourceControl>,
    shell: WindowId,
    filter: Entity<InputState>,
    focus: ListFocus,
    folded: BTreeSet<Section>,
    rows: Vec<Row>,
    selected: Option<RowKey>,
    scroll: ScrollHandle,
    list_bounds: Rc<Cell<Bounds<Pixels>>>,
    _subscriptions: Vec<Subscription>,
}

impl PullRequestsPanelView {
    pub fn new(
        pull_requests: Entity<PullRequests>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let shell = shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0));
        let source_control = pull_requests.read(cx).source_control().clone();
        let filter = cx.new(|cx| InputState::new(window, cx));
        let mut subscriptions = vec![
            cx.observe(&pull_requests, |this, _, cx| this.sync(cx)),
            cx.observe(&source_control, |this, _, cx| this.sync(cx)),
            cx.subscribe(&filter, |this, _, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    this.sync(cx);
                }
            }),
        ];
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) {
            subscriptions.push(cx.subscribe_in(
                &i18n,
                window,
                |this, _, _: &LocaleChanged, window, cx| this.name_filter(window, cx),
            ));
        }
        let mut this = Self {
            pull_requests,
            source_control,
            shell,
            filter,
            focus: ListFocus::new(cx),
            folded: BTreeSet::new(),
            rows: Vec::new(),
            selected: None,
            scroll: ScrollHandle::new(),
            list_bounds: Rc::default(),
            _subscriptions: subscriptions,
        };
        this.name_filter(window, cx);
        this.sync(cx);
        this
    }

    fn name_filter(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let hint = tr(cx, "source-control-pr-filter-placeholder");
        self.filter
            .update(cx, |filter, cx| filter.set_placeholder(hint, window, cx));
        cx.notify();
    }

    fn actions(&self) -> Actions<'_> {
        Actions::new(&self.source_control, self.shell)
    }

    fn root(&self, cx: &App) -> Option<PathBuf> {
        let current = self.source_control.read(cx).current(self.shell)?;
        Some(current.root.clone())
    }

    fn sync(&mut self, cx: &mut Context<Self>) {
        let filter = self.filter.read(cx).value();
        let can_create = self.actions().can_create_pull_request(cx);
        let lists = self.pull_requests.read(cx).current(self.shell, cx);
        let overview = lists.and_then(|lists| lists.overview.as_ref());
        self.rows = overview.map_or_else(Vec::new, |overview| {
            rows(overview, &self.folded, &filter, can_create)
        });
        cx.notify();
    }

    fn request(&self, number: u64, cx: &App) -> Option<PullRequestRow> {
        let lists = self.pull_requests.read(cx).current(self.shell, cx)?;
        lists.overview.as_ref()?.row(number).cloned()
    }

    fn selected_index(&self) -> Option<usize> {
        let selected = self.selected?;
        self.rows.iter().position(|row| row.key() == selected)
    }

    fn select(&mut self, index: usize, cx: &mut Context<Self>) {
        if let Some(row) = self.rows.get(index) {
            self.selected = Some(row.key());
            self.scroll.scroll_to_item(index);
            cx.notify();
        }
    }

    fn set_folded(&mut self, section: Section, is_folded: bool, cx: &mut Context<Self>) {
        if is_folded {
            self.folded.insert(section);
        } else {
            self.folded.remove(&section);
        }
        self.sync(cx);
    }

    fn activate(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        match self.rows.get(index).copied() {
            Some(Row::Heading {
                section, is_folded, ..
            }) => self.set_folded(section, !is_folded, cx),
            Some(Row::PullRequest(_, number)) => {
                if let Some(root) = self.root(cx) {
                    open_pull_request(&root, number, self.shell, window, cx);
                }
            }
            Some(Row::Create) => self.actions().create_pull_request(window, cx),
            Some(Row::ShowMore) => {
                if let Some(root) = self.root(cx) {
                    self.pull_requests
                        .update(cx, |it, cx| it.show_more(&root, cx));
                }
            }
            None => {}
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
            ("menu", Some(at)) => self.open_menu_at_row(at, window, cx),
            ("f10", Some(at)) if modifiers.shift => self.open_menu_at_row(at, window, cx),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn open_menu_at_row(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let row = self.scroll.bounds_for_item(index);
        let mut at = row.map_or(self.list_bounds.get().origin, |row| row.bottom_left());
        at.x += px(INDENT);
        self.open_menu(index, at, window, cx);
    }

    fn open_menu(
        &mut self,
        index: usize,
        at: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.select(index, cx);
        let Some(&Row::PullRequest(_, number)) = self.rows.get(index) else {
            return;
        };
        let Some(request) = self.request(number, cx) else {
            return;
        };
        let row = |id: &'static str, icon| MenuItem::literal(id, tr(cx, id)).icon(icon).into();
        let items = vec![
            row("source-control-pr-open-at-site", "open-link"),
            row("source-control-pr-copy-link", "link"),
        ];
        let menu = ContextMenuSpec::new(at, items).on_activate(move |id, _, _, cx| {
            match id {
                "source-control-pr-open-at-site" if !request.url.is_empty() => {
                    cx.open_url(&request.url);
                }
                "source-control-pr-copy-link" => {
                    cx.write_to_clipboard(ClipboardItem::new_string(request.url.clone()));
                }
                _ => return false,
            }
            true
        });
        show_context_menu(window, cx, menu);
    }
}

impl EventEmitter<PanelEvent> for PullRequestsPanelView {}

impl BasePanel for PullRequestsPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_PULL_REQUESTS
    }
}

impl Panel for PullRequestsPanelView {
    fn title(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        tr(cx, "source-control-pull-requests-title")
    }
}

/// Shows the [`PullRequestsHandle`]'s lists.
pub struct PullRequestsPanelRegistration;

impl PanelRegistration for PullRequestsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        PanelDescriptor {
            icon: Some("pull-request".into()),
            preferred_placement: DockPlacement::Right,
            ..PanelDescriptor::new(PANEL_PULL_REQUESTS, "source-control-pull-requests-title")
        }
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let pull_requests = cx.global::<PullRequestsHandle>().0.clone();
        let view = cx.new(|cx| PullRequestsPanelView::new(pull_requests, window, cx));
        DockPanelEntry::new(meta, view)
    }
}

impl Focusable for PullRequestsPanelView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.panel.clone()
    }
}

impl Render for PullRequestsPanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let is_listed = self.is_listed(cx);
        self.focus.follow(is_listed, window, cx);
        let c = ControlColours::active(cx);
        let panel = column()
            .id("pull-requests")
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
        let Some(root) = self.root(cx) else {
            let title = tr(cx, "source-control-no-repository");
            return panel.child(filling(empty_state(title)));
        };
        let whereabouts = self.pull_requests.read(cx).whereabouts(&root, cx);
        let picker = self.repository_picker(cx);
        let account = match whereabouts {
            Some(Whereabouts::At(at)) => at.user,
            Some(other) => {
                let picker = picker.map(|it| div().p(panel_padding_px()).child(it));
                return panel.children(picker).children(self.not_there(other, cx));
            }
            None => return panel,
        };
        let top = column()
            .flex_shrink_0()
            .gap(px(GAP))
            .p(panel_padding_px())
            .children(picker)
            .child(self.account_row(account, window, cx))
            .children(self.problem(cx))
            .child(
                TextField::new("pull-request-filter", &self.filter)
                    .aria_label(tr(cx, "source-control-pr-filter-placeholder")),
            );
        panel.child(top).child(self.list(window, cx))
    }
}

fn empty_state(title: SharedString) -> EmptyStateView {
    EmptyStateView::new(title).with_icon("pull-request")
}

impl PullRequestsPanelView {
    fn repository_picker(&self, cx: &Context<Self>) -> Option<ComboBox> {
        let source_control = self.source_control.read(cx);
        let current = source_control.current(self.shell)?;
        let open = source_control.repositories_in(self.shell);
        let (roots, names): (Vec<PathBuf>, Vec<SharedString>) = open
            .map(|repo| (repo.root.clone(), repo.name().into()))
            .unzip();
        if roots.len() < 2 {
            return None;
        }
        let at = roots.iter().position(|root| *root == current.root);
        let (picker, shell) = (self.source_control.clone(), self.shell);
        let picker = ComboBox::new("pull-requests-repository", names, at)
            .aria_label(tr(cx, "source-control-repository"))
            .on_select(move |index, _, cx| {
                picker.update(cx, |it, cx| it.pick(shell, &roots[index], cx));
            });
        Some(picker)
    }

    fn not_there(&self, whereabouts: Whereabouts, cx: &mut Context<Self>) -> Option<Div> {
        Some(filling(match whereabouts {
            Whereabouts::Asking | Whereabouts::At(_) => return None,
            Whereabouts::NoRemote => {
                let publish = Button::new("publish", tr(cx, "source-control-publish"))
                    .primary()
                    .disabled(!self.actions().can_publish(cx))
                    .on_click(cx.listener(|this, _, window, cx| {
                        this.actions().publish(window, cx);
                    }));
                let title = tr(cx, "source-control-pr-no-remote");
                empty_state(title).with_button(publish)
            }
            Whereabouts::NotAtSite => empty_state(tr(cx, "source-control-pr-not-at-site")),
            Whereabouts::UnknownSite(host) => {
                let title = tr_name(cx, "source-control-pr-unknown-site", &host);
                let connect = Button::new("connect", tr(cx, "source-control-connect-host"))
                    .primary()
                    .on_click(move |_, window, cx| connect_host(Some(&host), window, cx));
                empty_state(title).with_button(connect)
            }
            Whereabouts::SignedOut(instance) => {
                let title = tr(cx, "source-control-pr-signed-out");
                let label = tr_name(cx, "source-control-sign-in-at", &instance.host);
                let sign_in =
                    Button::new("sign-in", label)
                        .primary()
                        .on_click(move |_, window, cx| {
                            sign_in_to(instance.clone(), window, cx, |_, _| {});
                        });
                empty_state(title).with_button(sign_in)
            }
        }))
    }

    fn account_row(&self, user: String, window: &Window, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let lists = self.pull_requests.read(cx).current(self.shell, cx);
        let is_reading = lists.is_some_and(|lists| lists.is_reading());
        let refresh = ToolButton::new(
            "refresh-pull-requests",
            "refresh",
            tr(cx, "source-control-refresh"),
        )
        .disabled(is_reading)
        .on_click(cx.listener(|this, _, _, cx| {
            if let Some(root) = this.root(cx) {
                this.pull_requests.update(cx, |it, cx| it.read(&root, cx));
            }
        }));
        div()
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(ROW_GAP))
            .children(icon_element("account", ICON, c.muted, false, window, cx))
            .child(one_line(user).flex_1().text_color(rgba(c.muted)))
            .child(refresh)
    }

    fn problem(&self, cx: &mut Context<Self>) -> Option<Div> {
        let lists = self.pull_requests.read(cx).current(self.shell, cx)?;
        let problem = lists.problem.as_ref()?;
        let instance = lists.at.instance.clone();
        let error = FieldError::new(
            "pull-requests-problem",
            explain(problem, &instance.host, cx),
        );
        let is_signed_out = problem.problem == VcsProblem::SignInNeeded;
        let label = tr_name(cx, "source-control-sign-in-at", &instance.host);
        let sign_in = Button::new("sign-in-again", label).on_click(move |_, window, cx| {
            sign_in_to(instance.clone(), window, cx, |_, _| {});
        });
        Some(
            column()
                .gap(px(GAP))
                .child(error)
                .when(is_signed_out, |it| it.child(buttons(cx).child(sign_in))),
        )
    }

    fn is_listed(&self, cx: &App) -> bool {
        let is_ready = matches!(self.source_control.read(cx).git(), GitState::Ready(_));
        let at = self.root(cx);
        let at = at.and_then(|root| self.pull_requests.read(cx).whereabouts(&root, cx));
        is_ready && matches!(at, Some(Whereabouts::At(_)))
    }

    fn list(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let rows: Vec<AnyElement> = (0..self.rows.len())
            .map(|index| self.row(index, window, cx))
            .collect();
        let list = column()
            .id("pull-request-rows")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .children(rows);
        div()
            .id("pull-request-list")
            .role(accesskit::Role::Tree)
            .aria_label(tr(cx, "source-control-pull-requests-title"))
            .relative()
            .flex_1()
            .min_h_0()
            .track_focus(&self.focus.list)
            .on_key_down(cx.listener(Self::on_key_down))
            .child(record_bounds(&self.list_bounds))
            .child(list)
            .child(ScrollBar::vertical("pull-request-scroll", &self.scroll).at_edge())
    }

    fn row(&self, index: usize, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let row = self.rows[index];
        let c = ControlColours::active(cx);
        let is_selected = self.selected == Some(row.key());
        let is_heading = matches!(row, Row::Heading { .. });
        let inset = px(if is_heading { GAP } else { GAP + INDENT });
        let is_rtl = direction(cx).is_rtl();
        let height = if matches!(row, Row::PullRequest(..)) {
            ROW_HEIGHT
        } else {
            HEADING_HEIGHT
        };
        let base = div()
            .id(("pull-request-row", index))
            .role(accesskit::Role::TreeItem)
            .aria_selected(is_selected)
            .w_full()
            .flex_shrink_0()
            .h(px(height))
            .flex()
            .flex_row_for(direction(cx))
            .items_center()
            .gap(px(ROW_GAP))
            .px(px(GAP))
            .map(|row| if is_rtl { row.pr(inset) } else { row.pl(inset) })
            .when(is_selected, |row| row.bg(rgba(c.select)))
            .when(!is_selected, |row| row.hover(move |s| s.bg(rgba(c.raised))))
            .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| {
                this.select(index, cx);
                window.focus(&this.focus.list, cx);
                this.activate(index, window, cx);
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
            } => {
                let title = tr(cx, section.title());
                let chevron = match (is_folded, is_rtl) {
                    (false, _) => "chevron-down",
                    (true, false) => "chevron-right",
                    (true, true) => "chevron-left",
                };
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
                    .into_any_element()
            }
            Row::PullRequest(_, number) => match self.request(number, cx) {
                Some(request) => request_row(base, &request, window, cx),
                None => base.into_any_element(),
            },
            Row::Create => {
                let label = self.create_label(cx);
                base.aria_label(label.clone())
                    .children(icon_element(
                        "pull-request-new",
                        ICON,
                        c.text,
                        false,
                        window,
                        cx,
                    ))
                    .child(one_line(label))
                    .into_any_element()
            }
            Row::ShowMore => {
                let label = tr(cx, "source-control-pr-show-more");
                base.aria_label(label.clone())
                    .child(one_line(label).text_color(rgba(c.muted)))
                    .into_any_element()
            }
        }
    }

    fn create_label(&self, cx: &App) -> SharedString {
        let lists = self.pull_requests.read(cx).current(self.shell, cx);
        let kind = lists.map_or(HostKind::GitHub, |lists| lists.at.instance.kind);
        let is_pushed = lists.is_some_and(|lists| lists.at.head.is_some());
        let id = if is_pushed {
            by_kind(kind, "source-control-pr-create", "source-control-mr-create")
        } else {
            by_kind(
                kind,
                "source-control-pr-publish-and-create",
                "source-control-mr-publish-and-create",
            )
        };
        tr(cx, id)
    }
}

pub(crate) fn explain(problem: &VcsFailure, host: &str, cx: &App) -> SharedString {
    match problem.problem {
        VcsProblem::Unreachable | VcsProblem::TimedOut => {
            tr_name(cx, "source-control-site-unreachable", host)
        }
        VcsProblem::SignInNeeded => tr(cx, "source-control-not-signed-in"),
        VcsProblem::TooManyRequests => tr_name(cx, "source-control-site-asked-too-much", host),
        _ => reason_of(problem, cx),
    }
}

pub(crate) fn state_glyph(
    state: PullRequestState,
    cx: &App,
) -> (&'static str, &'static str, Colour) {
    let roles = active_theme(cx).roles;
    match state {
        PullRequestState::Open => (
            "pull-request",
            "source-control-pr-state-open",
            roles.success(),
        ),
        PullRequestState::Draft => (
            "pull-request-draft",
            "source-control-pr-state-draft",
            roles.muted(),
        ),
        PullRequestState::Merged => (
            "pull-request-merged",
            "source-control-pr-state-merged",
            roles.accent(),
        ),
        PullRequestState::Closed => (
            "pull-request-closed",
            "source-control-pr-state-closed",
            roles.danger(),
        ),
    }
}

pub(crate) fn checks_glyph(
    checks: CheckStatus,
    cx: &App,
) -> Option<(&'static str, &'static str, Colour)> {
    let roles = active_theme(cx).roles;
    match checks {
        CheckStatus::Passed => Some((
            "check-passed",
            "source-control-checks-passed",
            roles.success(),
        )),
        CheckStatus::Failed => Some((
            "check-failed",
            "source-control-checks-failed",
            roles.danger(),
        )),
        CheckStatus::Running => Some(("sync", "source-control-checks-running", roles.accent())),
        CheckStatus::Neutral => None,
    }
}

fn review_glyph(review: ReviewState, cx: &App) -> (&'static str, SharedString, Colour) {
    let roles = active_theme(cx).roles;
    match review {
        ReviewState::Approved => (
            "review-approved",
            tr(cx, "source-control-pr-approved"),
            roles.success(),
        ),
        ReviewState::ChangesRequested => (
            "review-changes-requested",
            tr(cx, "source-control-pr-changes-requested"),
            roles.danger(),
        ),
        ReviewState::Approvals { given, needed } => {
            let values = [("given", given.into()), ("needed", needed.into())];
            let text = tr_args(cx, "source-control-pr-approvals", values);
            ("review-comment", text, roles.muted())
        }
    }
}

fn request_row(
    base: Stateful<Div>,
    request: &PullRequestRow,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let c = ControlColours::active(cx);
    let number = request.number;
    let glyph = |id: &'static str, icon: &str, name: SharedString, colour: Colour| {
        let icon = icon_element(icon, ICON, colour, false, window, cx);
        with_tooltip(
            div()
                .id((id, number as usize))
                .flex_shrink_0()
                .children(icon),
            Some(name),
        )
    };
    let (state_icon, state, state_colour) = state_glyph(request.state, cx);
    let state = tr(cx, state);
    let checks = request.checks.and_then(|checks| checks_glyph(checks, cx));
    let review = request.review.map(|review| review_glyph(review, cx));
    let where_to = [
        ("author", request.author.as_str().into()),
        ("branch", request.head_branch.as_str().into()),
        ("base", request.base_branch.as_str().into()),
        ("age", age(request.created, cx).to_string().into()),
    ];
    let detail = tr_args(cx, "source-control-pr-detail", where_to);
    let mut spoken = vec![
        format!("#{number} {}", request.title),
        state.to_string(),
        detail.to_string(),
    ];
    spoken.extend(checks.map(|(_, name, _)| tr(cx, name).to_string()));
    spoken.extend(review.iter().map(|(_, name, _)| name.to_string()));
    let first = div()
        .flex()
        .flex_row_for(direction(cx))
        .gap(px(ROW_GAP))
        .child(one_line(request.title.clone()))
        .child(
            div()
                .flex_shrink_0()
                .font_features(tnum())
                .text_color(rgba(c.muted))
                .child(format!("#{number}")),
        );
    base.aria_label(spoken.join(", "))
        .child(glyph("request-state", state_icon, state, state_colour))
        .child(
            column()
                .flex_1()
                .min_w_0()
                .child(first)
                .child(one_line(detail).text_color(rgba(c.muted))),
        )
        .children(
            checks.map(|(icon, name, colour)| glyph("request-checks", icon, tr(cx, name), colour)),
        )
        .children(review.map(|(icon, name, colour)| glyph("request-review", icon, name, colour)))
        .into_any_element()
}
