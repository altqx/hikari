use std::borrow::Cow;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    MouseDownEvent, Render, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Roles, ThemeMetrics};
use hikari_vcs::hosts::{CheckStatus, PullRequest, PullRequestState};

use crate::controller::{PullRequestSection, PullRequestsController};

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

fn direction_of(i18n: &Option<Entity<I18nEntity>>, cx: &App) -> LayoutDirection {
    i18n.as_ref()
        .map(|entity| entity.read(cx).direction())
        .or_else(|| {
            cx.try_global::<I18nHandle>()
                .map(|h| h.0.read(cx).direction())
        })
        .unwrap_or(LayoutDirection::Ltr)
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
