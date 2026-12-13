use std::borrow::Cow;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    MouseDownEvent, Render, Rgba, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Roles, ThemeMetrics};
use hikari_vcs::ass_diff::{ChangeKind, LineDiffKind, TextDiffKind};
use hikari_vcs::ass_merge::{ConflictResolution, HeaderResolution};
use hikari_vcs::hosts::{CheckStatus, PullRequest, PullRequestState};
use hikari_vcs::{FileStatus, TrustMode};

use crate::controller::{
    ChangesTabState, ChangesViewMode, MergeTabState, MergeViewFilter, PullRequestSection,
    PullRequestsController, SourceControlBanner, SourceControlController, SourceControlGroup,
};

pub const PANEL_SOURCE_CONTROL: &str = "SourceControl";
pub const PANEL_PULL_REQUESTS: &str = "PullRequests";

fn with_i18n<R>(i18n: &Option<Entity<I18nEntity>>, cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match i18n {
        Some(entity) => f(entity.read(cx).runtime()),
        None => f(&I18n::bundled()),
    }
}

fn tr(i18n: &Option<Entity<I18nEntity>>, cx: &App, key: &str) -> SharedString {
    with_i18n(i18n, cx, |r| SharedString::from(r.get(key).into_owned()))
}

fn tr_fmt(i18n: &Option<Entity<I18nEntity>>, cx: &App, key: &str, args: &FluentArgs<'_>) -> String {
    with_i18n(i18n, cx, |r| r.format(key, args))
}

fn direction_of(i18n: &Option<Entity<I18nEntity>>, cx: &App) -> LayoutDirection {
    i18n.as_ref()
        .map(|entity| entity.read(cx).direction())
        .or_else(|| {
            cx.try_global::<I18nHandle>()
                .map(|h| h.0.read(cx).direction())
        })
        .unwrap_or(LayoutDirection::Ltr)
}

fn with_alpha(colour: Rgba, alpha: f32) -> Rgba {
    Rgba {
        r: colour.r,
        g: colour.g,
        b: colour.b,
        a: alpha,
    }
}

fn format_ass_time(us: i64) -> String {
    let cs = (us.max(0) + 5_000) / 10_000;
    let hours = cs / 360_000;
    let mins = (cs / 6_000) % 60;
    let secs = (cs / 100) % 60;
    let rem_cs = cs % 100;
    format!("{hours}:{mins:02}:{secs:02}.{rem_cs:02}")
}

fn status_badge_colour(letter: char, roles: &Roles) -> Rgba {
    match letter {
        'A' | 'U' => colour_to_rgba(roles.success()),
        'D' | 'C' => colour_to_rgba(roles.danger()),
        'R' => colour_to_rgba(roles.accent()),
        _ => colour_to_rgba(roles.warning()),
    }
}

fn split_file_path(path: &str) -> (&str, Option<&str>) {
    match path.rsplit_once('/') {
        Some((dir, file)) => (file, Some(dir)),
        None => (path, None),
    }
}

/// GPUI sidebar panel rendering [`SourceControlController`] (panel 20).
pub struct SourceControlPanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: SourceControlController,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for SourceControlPanelView {}

impl SourceControlPanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, cx: &mut Context<Self>) -> Self {
        let title = tr(&i18n, cx, "source-control-panel-title");
        let cached_i18n_gen = i18n.as_ref().map_or(0, |e| e.read(cx).generation());
        let _i18n_sub = i18n.as_ref().map(|entity| {
            cx.subscribe(entity, |this, _, _: &LocaleChanged, cx| {
                this.refresh_i18n_if_needed(cx);
                cx.notify();
            })
        });
        Self {
            title,
            cached_i18n_gen,
            i18n,
            controller: SourceControlController::new(),
            focus_handle: cx.focus_handle(),
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &SourceControlController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut SourceControlController {
        &mut self.controller
    }

    fn refresh_i18n_if_needed(&mut self, cx: &App) {
        let Some(entity) = &self.i18n else {
            return;
        };
        let r = entity.read(cx);
        if r.generation() != self.cached_i18n_gen {
            self.title = SharedString::from(r.get("source-control-panel-title").into_owned());
            self.cached_i18n_gen = r.generation();
        }
    }

    fn render_banner(
        &self,
        banner: &SourceControlBanner,
        roles: &Roles,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let (accent_col, message, action_label, is_trust) = match banner {
            SourceControlBanner::GitMissingOrOld { installed } => {
                let text = match installed {
                    Some(v) => {
                        let version = v.to_string();
                        let mut args = FluentArgs::new();
                        args.set("version", version.as_str());
                        tr_fmt(&self.i18n, cx, "source-control-git-too-old-banner", &args)
                    }
                    None => tr(&self.i18n, cx, "source-control-git-missing-banner").to_string(),
                };
                (colour_to_rgba(roles.danger()), text, None, false)
            }
            SourceControlBanner::UntrustedFolder => (
                colour_to_rgba(roles.warning()),
                tr(&self.i18n, cx, "source-control-untrusted-banner").to_string(),
                Some(tr(&self.i18n, cx, "source-control-trust-folder").to_string()),
                true,
            ),
            SourceControlBanner::MergeInProgress { conflicts, branch } => {
                let mut args = FluentArgs::new();
                args.set("branch", branch.as_str());
                args.set("conflicts", *conflicts);
                (
                    colour_to_rgba(roles.warning()),
                    tr_fmt(
                        &self.i18n,
                        cx,
                        "source-control-merge-in-progress-banner",
                        &args,
                    ),
                    Some(tr(&self.i18n, cx, "source-control-abort-merge").to_string()),
                    false,
                )
            }
            SourceControlBanner::DriverSetup { .. } => (
                colour_to_rgba(roles.accent()),
                tr(&self.i18n, cx, "source-control-driver-setup-banner").to_string(),
                None,
                false,
            ),
        };

        let mut bar = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .gap(px(ThemeMetrics::SPACING[1]))
            .px(px(ThemeMetrics::SPACING[1]))
            .py(px(ThemeMetrics::SPACING[0]))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(with_alpha(accent_col, 0.14))
            .border_1()
            .border_color(with_alpha(accent_col, 0.35))
            .child(
                div()
                    .text_color(colour_to_rgba(roles.text()))
                    .child(message),
            );

        if let Some(label) = action_label {
            let mut btn = div()
                .id("vcs-banner-action")
                .px(px(ThemeMetrics::SPACING[1]))
                .py(px(2.0))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.control()))
                .text_color(colour_to_rgba(roles.text()))
                .cursor_pointer()
                .child(label);
            if is_trust {
                btn = btn.on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                        this.controller.trust = TrustMode::Trusted;
                        cx.notify();
                    }),
                );
            }
            bar = bar.child(btn);
        }
        bar
    }

    fn render_file_group(
        &self,
        group: SourceControlGroup,
        title: SharedString,
        entries: &[&FileStatus],
        staged: bool,
        roles: &Roles,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let collapsed = self.controller.is_group_collapsed(group);
        let arrow = if collapsed {
            if dir.is_rtl() { "◂" } else { "▸" }
        } else {
            "▾"
        };
        let header_id = format!("vcs-group-{group:?}");
        let count_text = entries.len().to_string();

        let mut section = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .id(SharedString::from(header_id))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .justify_between()
                .px(px(ThemeMetrics::SPACING[0]))
                .py(px(2.0))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.controller.toggle_group(group);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .gap(px(ThemeMetrics::SPACING[0]))
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(arrow)
                        .child(title),
                )
                .child(
                    div()
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(count_text),
                ),
        );

        if !collapsed {
            for entry in entries {
                let letter = SourceControlController::status_letter(entry, staged);
                let badge_col = status_badge_colour(letter, roles);
                let (file, parent_dir) = split_file_path(&entry.path);
                let selected = self
                    .controller
                    .selected_path
                    .as_deref()
                    .is_some_and(|p| p == entry.path);
                let row_path = entry.path.clone();

                let mut label = div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[0]))
                    .child(
                        div()
                            .text_color(colour_to_rgba(roles.text()))
                            .child(file.to_owned()),
                    );
                if let Some(parent) = parent_dir {
                    label = label.child(
                        div()
                            .text_color(colour_to_rgba(roles.muted()))
                            .child(parent.to_owned()),
                    );
                }

                let mut row = div()
                    .id(SharedString::from(format!("vcs-file-{staged}-{row_path}")))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .justify_between()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.controller.selected_path = Some(row_path.clone());
                            cx.notify();
                        }),
                    )
                    .child(label)
                    .child(div().text_color(badge_col).child(letter.to_string()));
                if selected {
                    row = row.bg(colour_to_rgba(roles.select()));
                }
                section = section.child(row);
            }
        }
        section
    }
}

impl Focusable for SourceControlPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for SourceControlPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_SOURCE_CONTROL
    }
}

impl Panel for SourceControlPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.title.clone()
    }
}

impl Render for SourceControlPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let field_bg = colour_to_rgba(roles.field());
        let control_bg = colour_to_rgba(roles.control());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let disabled = colour_to_rgba(roles.disabled());
        let pad = panel_padding_px();

        let Some(repo) = self.controller.active_repository() else {
            let empty_msg = tr(&self.i18n, cx, "source-control-no-repository");
            let start_label = tr(&self.i18n, cx, "source-control-start-repository");
            let mut root = div()
                .id("vcs-panel-empty")
                .size_full()
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[1]))
                .bg(bg)
                .p(pad)
                .track_focus(&self.focus_handle);
            if let Some(banner) = self.controller.active_banner() {
                root = root.child(self.render_banner(&banner, roles, cx));
            }
            return root
                .child(EmptyStateView::new(empty_msg).with_action(start_label, |_| {}))
                .into_any_element();
        };

        let repo_name = repo
            .root
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| repo.root.display().to_string());
        let branch_label = self.controller.branch_display_label();
        let pull_label = tr(&self.i18n, cx, "source-control-pull");
        let push_label = tr(&self.i18n, cx, "source-control-push");
        let placeholder = tr(&self.i18n, cx, "source-control-message-placeholder");
        let commit_state = with_i18n(&self.i18n, cx, |r| self.controller.commit_action_i18n(r));

        let header = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .pb(px(ThemeMetrics::SPACING[1]))
            .border_b_1()
            .border_color(line)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().text_color(text).child(repo_name))
                    .child(div().text_color(muted).child(branch_label)),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[0]))
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control_bg)
                            .text_color(text)
                            .child(pull_label),
                    )
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control_bg)
                            .text_color(text)
                            .child(push_label),
                    ),
            );

        let message_display = if self.controller.commit_message.is_empty() {
            div().text_color(muted).child(placeholder)
        } else {
            div()
                .text_color(text)
                .child(self.controller.commit_message.clone())
        };

        let commit_btn = div()
            .id("vcs-commit-button")
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .px(px(ThemeMetrics::SPACING[2]))
            .rounded(px(ThemeMetrics::RADIUS))
            .flex()
            .items_center()
            .justify_center()
            .bg(if commit_state.enabled {
                accent
            } else {
                control_bg
            })
            .text_color(if commit_state.enabled {
                on_accent
            } else {
                disabled
            })
            .child(commit_state.label);

        let commit_box = div()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .child(
                div()
                    .min_h(px(56.0))
                    .p(px(ThemeMetrics::SPACING[1]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(field_bg)
                    .border_1()
                    .border_color(line)
                    .child(message_display),
            )
            .child(commit_btn);

        let mut root = div()
            .id("vcs-panel-root")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .bg(bg)
            .p(pad)
            .track_focus(&self.focus_handle)
            .child(header);

        if let Some(banner) = self.controller.active_banner() {
            root = root.child(self.render_banner(&banner, roles, cx));
        }
        root = root.child(commit_box);

        let conflicts = self.controller.merge_conflicts();
        if !conflicts.is_empty() {
            let title = tr(&self.i18n, cx, "source-control-merge-conflicts");
            root = root.child(self.render_file_group(
                SourceControlGroup::MergeConflicts,
                title,
                &conflicts,
                false,
                roles,
                cx,
            ));
        }

        let staged = self.controller.staged_changes();
        if !staged.is_empty() {
            let title = tr(&self.i18n, cx, "source-control-staged-changes");
            root = root.child(self.render_file_group(
                SourceControlGroup::StagedChanges,
                title,
                &staged,
                true,
                roles,
                cx,
            ));
        }

        let changes = self.controller.working_changes();
        if !changes.is_empty() {
            let title = tr(&self.i18n, cx, "source-control-changes");
            root = root.child(self.render_file_group(
                SourceControlGroup::Changes,
                title,
                &changes,
                false,
                roles,
                cx,
            ));
        }

        if !self.controller.local_branches.is_empty() {
            let collapsed = self
                .controller
                .is_group_collapsed(SourceControlGroup::Branches);
            let arrow = if collapsed { "▸" } else { "▾" };
            let title = tr(&self.i18n, cx, "source-control-branches");
            let mut branches_sec = div().flex().flex_col().gap(px(2.0)).child(
                div()
                    .id("vcs-group-branches")
                    .flex()
                    .flex_row_for(dir)
                    .justify_between()
                    .text_color(muted)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.controller.toggle_group(SourceControlGroup::Branches);
                            cx.notify();
                        }),
                    )
                    .child(format!("{arrow} {title}"))
                    .child(self.controller.local_branches.len().to_string()),
            );
            if !collapsed {
                for br in &self.controller.local_branches {
                    let prefix = if br.current { "● " } else { "  " };
                    branches_sec = branches_sec.child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .text_color(if br.current { accent } else { text })
                            .child(format!("{prefix}{}", br.name)),
                    );
                }
            }
            root = root.child(branches_sec);
        }

        if !self.controller.stashes.is_empty() {
            let collapsed = self
                .controller
                .is_group_collapsed(SourceControlGroup::Stashes);
            let arrow = if collapsed { "▸" } else { "▾" };
            let title = tr(&self.i18n, cx, "source-control-stashes");
            let mut stashes_sec = div().flex().flex_col().gap(px(2.0)).child(
                div()
                    .id("vcs-group-stashes")
                    .flex()
                    .flex_row_for(dir)
                    .justify_between()
                    .text_color(muted)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.controller.toggle_group(SourceControlGroup::Stashes);
                            cx.notify();
                        }),
                    )
                    .child(format!("{arrow} {title}"))
                    .child(self.controller.stashes.len().to_string()),
            );
            if !collapsed {
                for st in &self.controller.stashes {
                    stashes_sec = stashes_sec.child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .text_color(text)
                            .child(st.message.clone()),
                    );
                }
            }
            root = root.child(stashes_sec);
        }

        root.into_any_element()
    }
}

/// [`PanelRegistration`] for the Source control sidebar (panel 20).
pub struct SourceControlPanelRegistration;

impl PanelRegistration for SourceControlPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_SOURCE_CONTROL, "source-control-panel-title");
        desc.preferred_placement = DockPlacement::Left;
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_SOURCE_CONTROL"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let i18n = i18n.clone();
        let entity = cx.new(|cx| SourceControlPanelView::new(Some(i18n), cx));
        DockPanelEntry::new(meta, entity)
    }
}

/// GPUI sidebar panel rendering [`PullRequestsController`] (panel 21).
pub struct PullRequestsPanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: PullRequestsController,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for PullRequestsPanelView {}

impl PullRequestsPanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, cx: &mut Context<Self>) -> Self {
        let title = tr(&i18n, cx, "source-control-pull-requests-title");
        let cached_i18n_gen = i18n.as_ref().map_or(0, |e| e.read(cx).generation());
        let _i18n_sub = i18n.as_ref().map(|entity| {
            cx.subscribe(entity, |this, _, _: &LocaleChanged, cx| {
                this.refresh_i18n_if_needed(cx);
                cx.notify();
            })
        });
        Self {
            title,
            cached_i18n_gen,
            i18n,
            controller: PullRequestsController::new(),
            focus_handle: cx.focus_handle(),
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &PullRequestsController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut PullRequestsController {
        &mut self.controller
    }

    fn refresh_i18n_if_needed(&mut self, cx: &App) {
        let Some(entity) = &self.i18n else {
            return;
        };
        let r = entity.read(cx);
        if r.generation() != self.cached_i18n_gen {
            self.title =
                SharedString::from(r.get("source-control-pull-requests-title").into_owned());
            self.cached_i18n_gen = r.generation();
        }
    }

    fn render_pr_section(
        &self,
        section: PullRequestSection,
        title: SharedString,
        items: &[&PullRequest],
        roles: &Roles,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let collapsed = self.controller.is_section_collapsed(section);
        let arrow = if collapsed {
            if dir.is_rtl() { "◂" } else { "▸" }
        } else {
            "▾"
        };
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let sel = colour_to_rgba(roles.select());

        let mut container = div().flex().flex_col().gap(px(2.0)).child(
            div()
                .id(SharedString::from(format!("vcs-pr-sec-{section:?}")))
                .flex()
                .flex_row_for(dir)
                .justify_between()
                .text_color(muted)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.controller.toggle_section(section);
                        cx.notify();
                    }),
                )
                .child(format!("{arrow} {title}"))
                .child(items.len().to_string()),
        );

        if !collapsed {
            for pr in items {
                let number = pr.number;
                let selected = self.controller.selected_pr == Some(number);
                let state_key = match pr.state {
                    PullRequestState::Open => "source-control-pr-state-open",
                    PullRequestState::Draft => "source-control-pr-state-draft",
                    PullRequestState::Merged => "source-control-pr-state-merged",
                    PullRequestState::Closed => "source-control-pr-state-closed",
                };
                let state_text = tr(&self.i18n, cx, state_key);
                let (check_glyph, check_col) = match self.controller.checks_by_pr.get(&number) {
                    Some(CheckStatus::Passed) => ("✓", colour_to_rgba(roles.success())),
                    Some(CheckStatus::Failed) => ("✕", colour_to_rgba(roles.danger())),
                    Some(CheckStatus::Running) => ("•", colour_to_rgba(roles.warning())),
                    Some(CheckStatus::Neutral) | None => ("", muted),
                };

                let mut row = div()
                    .id(SharedString::from(format!("vcs-pr-{section:?}-{number}")))
                    .flex()
                    .flex_col()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(ThemeMetrics::SPACING[0]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.controller.selected_pr = Some(number);
                            cx.notify();
                        }),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .justify_between()
                            .child(div().text_color(text).child(pr.title.clone()))
                            .child(div().text_color(muted).child(format!("#{number}"))),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .justify_between()
                            .child(
                                div()
                                    .text_color(muted)
                                    .child(format!("@{} · {state_text}", pr.author)),
                            )
                            .child(div().text_color(check_col).child(check_glyph)),
                    );
                if selected {
                    row = row.bg(sel);
                }
                container = container.child(row);
            }
        }
        container
    }
}

impl Focusable for PullRequestsPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for PullRequestsPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_PULL_REQUESTS
    }
}

impl Panel for PullRequestsPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.title.clone()
    }
}

impl Render for PullRequestsPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let field_bg = colour_to_rgba(roles.field());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let pad = panel_padding_px();

        let Some(account) = &self.controller.account else {
            let action = if self.controller.host_instance.is_some() {
                tr(&self.i18n, cx, "source-control-sign-in")
            } else {
                tr(&self.i18n, cx, "source-control-connect-host")
            };
            return div()
                .id("vcs-pr-empty")
                .size_full()
                .bg(bg)
                .p(pad)
                .track_focus(&self.focus_handle)
                .child(EmptyStateView::new(self.title.clone()).with_action(action, |_| {}))
                .into_any_element();
        };

        let host_label = self
            .controller
            .host_instance
            .as_ref()
            .map_or_else(|| account.host.clone(), |h| h.host.clone());
        let account_label = format!("@{}", account.username);
        let create_label = with_i18n(&self.i18n, cx, |r| {
            self.controller.create_action_label_i18n(r)
        });
        let filter_display = if self.controller.filter_query.is_empty() {
            div().text_color(muted).child(tr(
                &self.i18n,
                cx,
                "source-control-pr-filter-placeholder",
            ))
        } else {
            div()
                .text_color(text)
                .child(self.controller.filter_query.clone())
        };

        let mut root = div()
            .id("vcs-pr-root")
            .size_full()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .bg(bg)
            .p(pad)
            .track_focus(&self.focus_handle)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .justify_between()
                    .pb(px(ThemeMetrics::SPACING[1]))
                    .border_b_1()
                    .border_color(line)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .child(div().text_color(text).child(host_label))
                            .child(div().text_color(muted).child(account_label)),
                    )
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(ThemeMetrics::SPACING[0]))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(accent)
                            .text_color(on_accent)
                            .child(create_label),
                    ),
            )
            .child(
                div()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(ThemeMetrics::SPACING[0]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(field_bg)
                    .border_1()
                    .border_color(line)
                    .child(filter_display),
            );

        if let Some(branch_pr) = self.controller.this_branch_pr() {
            let title = tr(&self.i18n, cx, "source-control-pr-this-branch");
            root = root.child(self.render_pr_section(
                PullRequestSection::ThisBranch,
                title,
                &[branch_pr],
                roles,
                cx,
            ));
        }

        let waiting = self.controller.waiting_for_review();
        if !waiting.is_empty() {
            let title = tr(&self.i18n, cx, "source-control-pr-waiting-review");
            root = root.child(self.render_pr_section(
                PullRequestSection::WaitingForReview,
                title,
                &waiting,
                roles,
                cx,
            ));
        }

        let yours = self.controller.yours();
        if !yours.is_empty() {
            let title = tr(&self.i18n, cx, "source-control-pr-yours");
            root = root.child(self.render_pr_section(
                PullRequestSection::Yours,
                title,
                &yours,
                roles,
                cx,
            ));
        }

        let all_open = self.controller.all_open();
        let all_title = tr(&self.i18n, cx, "source-control-pr-all-open");
        root = root.child(self.render_pr_section(
            PullRequestSection::AllOpen,
            all_title,
            &all_open,
            roles,
            cx,
        ));

        root.into_any_element()
    }
}

/// [`PanelRegistration`] for the Pull requests sidebar (panel 21).
pub struct PullRequestsPanelRegistration;

impl PanelRegistration for PullRequestsPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc =
            PanelDescriptor::new(PANEL_PULL_REQUESTS, "source-control-pull-requests-title");
        desc.preferred_placement = DockPlacement::Left;
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_PULL_REQUESTS"));
        desc
    }

    fn build_entry(
        &self,
        i18n: &Entity<I18nEntity>,
        _window: &mut Window,
        cx: &mut App,
    ) -> DockPanelEntry {
        let meta = self.descriptor().to_dock_meta(i18n.read(cx).runtime());
        let i18n = i18n.clone();
        let entity = cx.new(|cx| PullRequestsPanelView::new(Some(i18n), cx));
        DockPanelEntry::new(meta, entity)
    }
}

/// Non-Document GPUI tab view displaying per-Line ASS diffs (`ep01.ass · Changes`).
pub struct ChangesTabView {
    state: ChangesTabState,
    i18n: Option<Entity<I18nEntity>>,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl ChangesTabView {
    pub fn new(
        state: ChangesTabState,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = i18n
            .as_ref()
            .cloned()
            .or_else(|| cx.try_global::<I18nHandle>().map(|h| h.0.clone()))
            .map(|entity| cx.subscribe(&entity, |_, _, _: &LocaleChanged, cx| cx.notify()));
        Self {
            state,
            i18n,
            focus_handle: cx.focus_handle(),
            _i18n_sub,
        }
    }

    pub fn state(&self) -> &ChangesTabState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut ChangesTabState {
        &mut self.state
    }
}

impl Focusable for ChangesTabView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for ChangesTabView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.background());
        let panel_bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let control_bg = colour_to_rgba(roles.control());
        let success = colour_to_rgba(roles.success());
        let danger = colour_to_rgba(roles.danger());
        let warning = colour_to_rgba(roles.warning());
        let pad = panel_padding_px();

        let lines_label = tr(&self.i18n, cx, "source-control-changes-lines");
        let raw_label = tr(&self.i18n, cx, "source-control-changes-raw");
        let changes_count = self.state.changed_row_indices().len();

        let toolbar = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .px(pad)
            .py(px(ThemeMetrics::SPACING[1]))
            .bg(panel_bg)
            .border_b_1()
            .border_color(line)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[2]))
                    .child(
                        div()
                            .text_color(text)
                            .child(with_i18n(&self.i18n, cx, |r| self.state.tab_title_i18n(r))),
                    )
                    .child(
                        div()
                            .text_color(muted)
                            .child(self.state.comparison_label.clone()),
                    )
                    .child(div().text_color(muted).child(format!(
                        "{changes_count} {}",
                        tr(&self.i18n, cx, "source-control-changes-label")
                    ))),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[0]))
                    .child(
                        div()
                            .id("vcs-changes-mode-lines")
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .cursor_pointer()
                            .bg(if self.state.mode == ChangesViewMode::Lines {
                                accent
                            } else {
                                control_bg
                            })
                            .text_color(if self.state.mode == ChangesViewMode::Lines {
                                on_accent
                            } else {
                                text
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                    this.state.mode = ChangesViewMode::Lines;
                                    cx.notify();
                                }),
                            )
                            .child(lines_label),
                    )
                    .child(
                        div()
                            .id("vcs-changes-mode-raw")
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .cursor_pointer()
                            .bg(if self.state.mode == ChangesViewMode::RawText {
                                accent
                            } else {
                                control_bg
                            })
                            .text_color(if self.state.mode == ChangesViewMode::RawText {
                                on_accent
                            } else {
                                text
                            })
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                    this.state.mode = ChangesViewMode::RawText;
                                    cx.notify();
                                }),
                            )
                            .child(raw_label),
                    ),
            );

        let root = div()
            .id("vcs-changes-tab")
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .track_focus(&self.focus_handle)
            .child(toolbar);

        if let Some(summary) = &self.state.binary_summary {
            return root
                .child(EmptyStateView::new(summary.clone()))
                .into_any_element();
        }

        let mut body = div()
            .id("vcs-changes-body")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[0]))
            .p(pad);

        if self.state.mode == ChangesViewMode::RawText {
            body = body.child(
                div()
                    .p(px(ThemeMetrics::SPACING[1]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(panel_bg)
                    .text_color(muted)
                    .child(self.state.right_text.clone()),
            );
            return root.child(body).into_any_element();
        }

        if !self.state.diff.properties.is_empty() || !self.state.diff.styles.is_empty() {
            let mut hdr = div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .p(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(panel_bg)
                .border_1()
                .border_color(line);
            for prop in &self.state.diff.properties {
                let marker = match prop.kind {
                    ChangeKind::Added => "+",
                    ChangeKind::Removed => "-",
                    ChangeKind::Changed => "~",
                };
                hdr = hdr.child(div().text_color(text).child(format!(
                    "{marker} [{}] {}: {} → {}",
                    prop.section,
                    prop.key,
                    prop.old_value.as_deref().unwrap_or(""),
                    prop.new_value.as_deref().unwrap_or("")
                )));
            }
            let style_label = tr(&self.i18n, cx, "source-control-style-label");
            for st in &self.state.diff.styles {
                hdr = hdr.child(
                    div()
                        .text_color(text)
                        .child(format!("{style_label} {} ({:?})", st.name, st.kind)),
                );
            }
            body = body.child(hdr);
        }

        let mut idx = 0;
        let rows = &self.state.diff.lines;
        while idx < rows.len() {
            if rows[idx].kind == LineDiffKind::Unchanged {
                let start = idx;
                while idx < rows.len() && rows[idx].kind == LineDiffKind::Unchanged {
                    idx += 1;
                }
                let run_len = idx - start;
                if run_len > 3 && !self.state.expanded_unchanged_groups.contains(&start) {
                    body = body.child(
                        div()
                            .id(SharedString::from(format!("vcs-fold-{start}")))
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(panel_bg)
                            .text_color(muted)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                    this.state.expanded_unchanged_groups.insert(start);
                                    cx.notify();
                                }),
                            )
                            .child(format!(
                                "{run_len} {}",
                                tr(&self.i18n, cx, "source-control-unchanged-lines-label")
                            )),
                    );
                    continue;
                }
                for row in &rows[start..idx] {
                    if let Some(snap) = row.new_line.as_ref().or(row.old_line.as_ref()) {
                        body = body.child(
                            div()
                                .flex()
                                .flex_row_for(dir)
                                .gap(px(ThemeMetrics::SPACING[2]))
                                .px(px(ThemeMetrics::SPACING[1]))
                                .py(px(2.0))
                                .child(
                                    div()
                                        .text_color(muted)
                                        .child(format_ass_time(snap.start_us)),
                                )
                                .child(div().text_color(muted).child(snap.style.clone()))
                                .child(div().text_color(text).child(snap.text.clone())),
                        );
                    }
                }
                continue;
            }

            let row = &rows[idx];
            idx += 1;
            let (tint, glyph) = match row.kind {
                LineDiffKind::Added => (with_alpha(success, 0.14), "+"),
                LineDiffKind::Removed => (with_alpha(danger, 0.14), "-"),
                LineDiffKind::Changed => (with_alpha(warning, 0.14), "~"),
                LineDiffKind::Unchanged => (bg, " "),
            };
            let snap = row.new_line.as_ref().or(row.old_line.as_ref());
            let time_str = snap.map_or_else(String::new, |s| {
                format!(
                    "{} → {}",
                    format_ass_time(s.start_us),
                    format_ass_time(s.end_us)
                )
            });
            let style_str = snap.map_or_else(String::new, |s| s.style.clone());

            let mut spans_row = div().flex().flex_row_for(dir).flex_wrap().gap(px(2.0));
            if row.text_spans.is_empty() {
                if let Some(s) = snap {
                    spans_row = spans_row.child(div().text_color(text).child(s.text.clone()));
                }
            } else {
                for span in &row.text_spans {
                    let span_el = match span.kind {
                        TextDiffKind::Equal => div().text_color(text).child(span.text.clone()),
                        TextDiffKind::Removed => div()
                            .px(px(2.0))
                            .rounded(px(2.0))
                            .bg(with_alpha(danger, 0.24))
                            .text_color(text)
                            .child(span.text.clone()),
                        TextDiffKind::Added => div()
                            .px(px(2.0))
                            .rounded(px(2.0))
                            .bg(with_alpha(success, 0.24))
                            .text_color(text)
                            .child(span.text.clone()),
                    };
                    spans_row = spans_row.child(span_el);
                }
            }

            body = body.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(ThemeMetrics::SPACING[2]))
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(ThemeMetrics::SPACING[0]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(tint)
                    .child(div().text_color(muted).child(glyph))
                    .child(div().text_color(muted).child(time_str))
                    .child(div().text_color(muted).child(style_str))
                    .child(spans_row),
            );
        }

        root.child(body).into_any_element()
    }
}

/// Non-Document GPUI tab view displaying per-Line 3-way ASS conflict resolution (`ep01.ass · Merge`).
pub struct MergeTabView {
    state: MergeTabState,
    i18n: Option<Entity<I18nEntity>>,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl MergeTabView {
    pub fn new(
        state: MergeTabState,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = i18n
            .as_ref()
            .cloned()
            .or_else(|| cx.try_global::<I18nHandle>().map(|h| h.0.clone()))
            .map(|entity| cx.subscribe(&entity, |_, _, _: &LocaleChanged, cx| cx.notify()));
        Self {
            state,
            i18n,
            focus_handle: cx.focus_handle(),
            _i18n_sub,
        }
    }

    pub fn state(&self) -> &MergeTabState {
        &self.state
    }

    pub fn state_mut(&mut self) -> &mut MergeTabState {
        &mut self.state
    }
}

impl Focusable for MergeTabView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MergeTabView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.background());
        let panel_bg = colour_to_rgba(roles.panel());
        let raised = colour_to_rgba(roles.raised());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let control_bg = colour_to_rgba(roles.control());
        let disabled = colour_to_rgba(roles.disabled());
        let success = colour_to_rgba(roles.success());
        let warning = colour_to_rgba(roles.warning());
        let pad = panel_padding_px();

        let remaining = self.state.remaining_conflicts();
        let can_finish = self.state.can_finish();
        let finish_label = tr(&self.i18n, cx, "source-control-merge-finish");
        let take_yours_label = tr(&self.i18n, cx, "source-control-merge-take-yours");
        let take_theirs_label = tr(&self.i18n, cx, "source-control-merge-take-theirs");
        let take_both_label = tr(&self.i18n, cx, "source-control-merge-take-both");
        let base_label = tr(&self.i18n, cx, "source-control-merge-base");
        let removed_label = tr(&self.i18n, cx, "source-control-merge-removed");
        let absent_label = tr(&self.i18n, cx, "source-control-merge-absent");
        let merge_title = with_i18n(&self.i18n, cx, |r| self.state.tab_title_i18n(r));
        let conflicts_summary = if remaining == 0 {
            tr(&self.i18n, cx, "source-control-merge-all-resolved").to_string()
        } else {
            let mut args = FluentArgs::new();
            args.set("count", remaining);
            tr_fmt(&self.i18n, cx, "source-control-merge-conflicts-left", &args)
        };

        let toolbar = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .px(pad)
            .py(px(ThemeMetrics::SPACING[1]))
            .bg(panel_bg)
            .border_b_1()
            .border_color(line)
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[2]))
                    .child(div().text_color(text).child(merge_title))
                    .child(
                        div()
                            .text_color(if remaining == 0 { success } else { warning })
                            .child(conflicts_summary),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .child(
                        div()
                            .id("vcs-merge-filter-toggle")
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control_bg)
                            .text_color(text)
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                    this.state.filter = match this.state.filter {
                                        MergeViewFilter::ConflictsOnly => {
                                            MergeViewFilter::AllChanges
                                        }
                                        MergeViewFilter::AllChanges => {
                                            MergeViewFilter::ConflictsOnly
                                        }
                                    };
                                    cx.notify();
                                }),
                            )
                            .child(match self.state.filter {
                                MergeViewFilter::ConflictsOnly => {
                                    tr(&self.i18n, cx, "source-control-merge-conflicts-only")
                                }
                                MergeViewFilter::AllChanges => {
                                    tr(&self.i18n, cx, "source-control-merge-all-changes")
                                }
                            }),
                    )
                    .child(
                        div()
                            .id("vcs-merge-finish-btn")
                            .px(px(ThemeMetrics::SPACING[2]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(if can_finish { accent } else { control_bg })
                            .text_color(if can_finish { on_accent } else { disabled })
                            .child(finish_label),
                    ),
            );

        let mut cards = div()
            .id("vcs-merge-cards")
            .flex_1()
            .overflow_y_scroll()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .p(pad);

        for (idx, hc) in self.state.result.header_conflicts.iter().enumerate() {
            let resolved = self
                .state
                .header_resolutions
                .get(idx)
                .and_then(|r| r.as_ref());
            cards = cards.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .p(px(ThemeMetrics::SPACING[2]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(raised)
                    .border_1()
                    .border_color(if resolved.is_some() { success } else { warning })
                    .child(
                        div()
                            .text_color(text)
                            .child(format!("[{}] {}", hc.section, hc.key)),
                    )
                    .child(div().text_color(muted).child(format!(
                        "{}: {}",
                        self.state.yours_label,
                        hc.ours.as_deref().unwrap_or(removed_label.as_ref())
                    )))
                    .child(div().text_color(muted).child(format!(
                        "{}: {}",
                        self.state.theirs_label,
                        hc.theirs.as_deref().unwrap_or(removed_label.as_ref())
                    )))
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(ThemeMetrics::SPACING[1]))
                            .child(
                                div()
                                    .id(SharedString::from(format!("vcs-merge-hdr-ours-{idx}")))
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(control_bg)
                                    .text_color(text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.state.resolve_header(
                                                    idx,
                                                    HeaderResolution::TakeOurs,
                                                );
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(take_yours_label.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("vcs-merge-hdr-theirs-{idx}")))
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(control_bg)
                                    .text_color(text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.state.resolve_header(
                                                    idx,
                                                    HeaderResolution::TakeTheirs,
                                                );
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(take_theirs_label.clone()),
                            ),
                    ),
            );
        }

        for (idx, lc) in self.state.result.line_conflicts.iter().enumerate() {
            let resolved = self
                .state
                .line_resolutions
                .get(idx)
                .and_then(|r| r.as_ref());
            let base_txt = lc
                .base
                .as_ref()
                .map_or(absent_label.as_ref(), |s| s.text.as_str())
                .to_owned();
            let ours_txt = lc
                .ours
                .as_ref()
                .map_or(removed_label.as_ref(), |s| s.text.as_str())
                .to_owned();
            let theirs_txt = lc
                .theirs
                .as_ref()
                .map_or(removed_label.as_ref(), |s| s.text.as_str())
                .to_owned();
            let status_key = match resolved {
                Some(ConflictResolution::TakeOurs) => "source-control-merge-resolved-yours",
                Some(ConflictResolution::TakeTheirs) => "source-control-merge-resolved-theirs",
                Some(ConflictResolution::TakeBoth) => "source-control-merge-resolved-both",
                Some(ConflictResolution::Custom(_)) => "source-control-merge-resolved-edited",
                None => "source-control-merge-unresolved",
            };
            let status_note = tr(&self.i18n, cx, status_key);

            cards = cards.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .p(px(ThemeMetrics::SPACING[2]))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(raised)
                    .border_1()
                    .border_color(if resolved.is_some() { success } else { warning })
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .justify_between()
                            .child(div().text_color(text).child(format!(
                                "{} #{}",
                                tr(&self.i18n, cx, "source-control-conflict-label"),
                                idx + 1
                            )))
                            .child(
                                div()
                                    .text_color(if resolved.is_some() { success } else { warning })
                                    .child(status_note),
                            ),
                    )
                    .child(
                        div()
                            .text_color(muted)
                            .child(format!("{base_label}: {base_txt}")),
                    )
                    .child(
                        div()
                            .text_color(text)
                            .child(format!("{}: {ours_txt}", self.state.yours_label)),
                    )
                    .child(
                        div()
                            .text_color(text)
                            .child(format!("{}: {theirs_txt}", self.state.theirs_label)),
                    )
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(ThemeMetrics::SPACING[1]))
                            .child(
                                div()
                                    .id(SharedString::from(format!("vcs-merge-ours-{idx}")))
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(control_bg)
                                    .text_color(text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.state.resolve_line(
                                                    idx,
                                                    ConflictResolution::TakeOurs,
                                                );
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(take_yours_label.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("vcs-merge-theirs-{idx}")))
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(control_bg)
                                    .text_color(text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.state.resolve_line(
                                                    idx,
                                                    ConflictResolution::TakeTheirs,
                                                );
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(take_theirs_label.clone()),
                            )
                            .child(
                                div()
                                    .id(SharedString::from(format!("vcs-merge-both-{idx}")))
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(control_bg)
                                    .text_color(text)
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.state.resolve_line(
                                                    idx,
                                                    ConflictResolution::TakeBoth,
                                                );
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(take_both_label.clone()),
                            ),
                    ),
            );
        }

        div()
            .id("vcs-merge-tab")
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .track_focus(&self.focus_handle)
            .child(toolbar)
            .child(cards)
            .into_any_element()
    }
}
