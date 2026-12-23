use std::borrow::Cow;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    MouseDownEvent, Render, Rgba, ScrollHandle, SharedString, Subscription, Window, div,
    prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_matroska::mux::runner::MuxJobState;
use hikari_shell::controls::{ScrollBar, scroll_area};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Roles, ThemeMetrics};

use crate::controller::{ChaptersController, MuxQueueController};

pub const PANEL_MUX_QUEUE: &str = "MuxQueue";
pub const PANEL_CHAPTERS: &str = "Chapters";

fn tr(i18n: &Option<Entity<I18nEntity>>, cx: &App, key: &str) -> SharedString {
    with_i18n(i18n, cx, |rt| SharedString::from(rt.get(key).into_owned()))
}

fn with_i18n<R>(i18n: &Option<Entity<I18nEntity>>, cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match i18n {
        Some(entity) => f(entity.read(cx).runtime()),
        None => f(&I18n::bundled()),
    }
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

fn job_state_badge(
    state: MuxJobState,
    i18n: &Option<Entity<I18nEntity>>,
    cx: &App,
    roles: &Roles,
) -> (SharedString, Rgba) {
    match state {
        MuxJobState::Pending => (
            tr(i18n, cx, "matroska-mux-state-pending"),
            colour_to_rgba(roles.muted()),
        ),
        MuxJobState::Running => (
            tr(i18n, cx, "matroska-mux-state-running"),
            colour_to_rgba(roles.accent()),
        ),
        MuxJobState::Done => (
            tr(i18n, cx, "matroska-mux-state-done"),
            colour_to_rgba(roles.success()),
        ),
        MuxJobState::DoneWithWarnings => (
            tr(i18n, cx, "matroska-mux-state-done-with-warnings"),
            colour_to_rgba(roles.warning()),
        ),
        MuxJobState::Failed => (
            tr(i18n, cx, "matroska-mux-state-failed"),
            colour_to_rgba(roles.danger()),
        ),
        MuxJobState::Cancelled => (
            tr(i18n, cx, "matroska-mux-state-cancelled"),
            colour_to_rgba(roles.muted()),
        ),
    }
}

/// GPUI sidebar panel rendering [`MuxQueueController`] (panel 22).
pub struct MuxQueuePanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: MuxQueueController,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for MuxQueuePanelView {}

impl MuxQueuePanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, cx: &mut Context<Self>) -> Self {
        let title = tr(&i18n, cx, "matroska-mux-queue-title");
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
            controller: MuxQueueController::new(),
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &MuxQueueController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut MuxQueueController {
        &mut self.controller
    }

    fn refresh_i18n_if_needed(&mut self, cx: &App) {
        let Some(entity) = &self.i18n else {
            return;
        };
        let r = entity.read(cx);
        if r.generation() != self.cached_i18n_gen {
            self.title = SharedString::from(r.get("matroska-mux-queue-title").into_owned());
            self.cached_i18n_gen = r.generation();
        }
    }
}

impl Focusable for MuxQueuePanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for MuxQueuePanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_MUX_QUEUE
    }
}

impl Panel for MuxQueuePanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.title.clone()
    }
}

impl Render for MuxQueuePanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let raised = colour_to_rgba(roles.raised());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let control = colour_to_rgba(roles.control());
        let accent = colour_to_rgba(roles.accent());
        let sel = colour_to_rgba(roles.select());
        let pad = panel_padding_px();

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
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control)
                            .text_color(text)
                            .child(tr(&self.i18n, cx, "matroska-mux-all")),
                    )
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control)
                            .text_color(text)
                            .child(tr(&self.i18n, cx, "matroska-mux-changed")),
                    ),
            )
            .child(
                div()
                    .id("mkv-queue-clear-finished")
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(muted)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                            this.controller.clear_finished();
                            cx.notify();
                        }),
                    )
                    .child(tr(&self.i18n, cx, "matroska-mux-clear-finished")),
            );

        let mut root = div()
            .id("mkv-queue-panel")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .p(pad)
            .track_focus(&self.focus_handle)
            .child(header);

        if let Some(summary) = &self.controller.last_batch_summary {
            root = root.child(div().text_color(muted).child(summary.clone()));
        }

        if self.controller.queue.jobs.is_empty() {
            return root
                .child(EmptyStateView::new(tr(
                    &self.i18n,
                    cx,
                    "matroska-mux-queue-empty",
                )))
                .into_any_element();
        }

        let cancel_label = tr(&self.i18n, cx, "matroska-cancel");
        let retry_label = tr(&self.i18n, cx, "matroska-mux-retry");
        let log_label = tr(&self.i18n, cx, "matroska-mux-show-log");

        let mut jobs_list = div()
            .id("mkv-queue-jobs-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]));

        for job in &self.controller.queue.jobs {
            let job_id = job.id;
            let (state_text, state_col) = job_state_badge(job.state, &self.i18n, cx, roles);
            let selected = self.controller.selected_job_id == Some(job_id);
            let out_name = job
                .plan
                .output_path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| job.label.clone());

            let mut row = div()
                .id(SharedString::from(format!("mkv-job-{job_id}")))
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[0]))
                .p(px(ThemeMetrics::SPACING[1]))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(if selected { sel } else { raised })
                .border_1()
                .border_color(line)
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.controller.selected_job_id = Some(job_id);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .justify_between()
                        .child(div().text_color(text).child(out_name))
                        .child(div().text_color(state_col).child(state_text)),
                )
                .child(div().text_color(muted).child(job.label.clone()));

            if job.state == MuxJobState::Running {
                let fill_w = (f32::from(job.progress.min(100)) / 100.0) * 180.0;
                row = row.child(
                    div()
                        .w(px(180.0))
                        .h(px(4.0))
                        .rounded(px(2.0))
                        .bg(control)
                        .child(div().w(px(fill_w)).h(px(4.0)).rounded(px(2.0)).bg(accent)),
                );
            }

            let mut actions = div()
                .flex()
                .flex_row_for(dir)
                .gap(px(ThemeMetrics::SPACING[1]));
            if matches!(job.state, MuxJobState::Pending | MuxJobState::Running) {
                actions = actions.child(
                    div()
                        .id(SharedString::from(format!("mkv-job-cancel-{job_id}")))
                        .px(px(ThemeMetrics::SPACING[1]))
                        .py(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(control)
                        .text_color(text)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.cancel_job(job_id);
                                cx.notify();
                            }),
                        )
                        .child(cancel_label.clone()),
                );
            }
            if matches!(job.state, MuxJobState::Failed | MuxJobState::Cancelled) {
                actions = actions.child(
                    div()
                        .id(SharedString::from(format!("mkv-job-retry-{job_id}")))
                        .px(px(ThemeMetrics::SPACING[1]))
                        .py(px(2.0))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(control)
                        .text_color(text)
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.retry_job(job_id);
                                cx.notify();
                            }),
                        )
                        .child(retry_label.clone()),
                );
            }
            actions = actions.child(
                div()
                    .id(SharedString::from(format!("mkv-job-log-{job_id}")))
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(muted)
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.controller.showing_log_job_id =
                                if this.controller.showing_log_job_id == Some(job_id) {
                                    None
                                } else {
                                    Some(job_id)
                                };
                            cx.notify();
                        }),
                    )
                    .child(log_label.clone()),
            );
            row = row.child(actions);

            if self.controller.showing_log_job_id == Some(job_id) && !job.log.is_empty() {
                row = row.child(
                    div()
                        .p(px(ThemeMetrics::SPACING[1]))
                        .rounded(px(ThemeMetrics::RADIUS))
                        .bg(bg)
                        .text_color(muted)
                        .child(job.log.join("\n")),
                );
            }

            jobs_list = jobs_list.child(row);
        }

        root.child(scroll_area(
            div().flex_1().min_h_0(),
            jobs_list,
            ScrollBar::vertical("mkv-queue-jobs-scroll-bar", &self.scroll),
        ))
        .into_any_element()
    }
}

/// [`PanelRegistration`] for the Mux queue sidebar (panel 22).
pub struct MuxQueuePanelRegistration;

impl PanelRegistration for MuxQueuePanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_MUX_QUEUE, "matroska-mux-queue-title");
        desc.preferred_placement = DockPlacement::Left;
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_MUX_QUEUE"));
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
        let entity = cx.new(|cx| MuxQueuePanelView::new(Some(i18n), cx));
        DockPanelEntry::new(meta, entity)
    }
}

/// GPUI sidebar panel rendering [`ChaptersController`] (panel 23).
pub struct ChaptersPanelView {
    title: SharedString,
    cached_i18n_gen: u64,
    i18n: Option<Entity<I18nEntity>>,
    controller: ChaptersController,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    _i18n_sub: Option<Subscription>,
}

impl EventEmitter<PanelEvent> for ChaptersPanelView {}

impl ChaptersPanelView {
    pub fn new(i18n: Option<Entity<I18nEntity>>, cx: &mut Context<Self>) -> Self {
        let title = tr(&i18n, cx, "matroska-mux-chapters-title");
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
            controller: ChaptersController::new(),
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &ChaptersController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut ChaptersController {
        &mut self.controller
    }

    fn refresh_i18n_if_needed(&mut self, cx: &App) {
        let Some(entity) = &self.i18n else {
            return;
        };
        let r = entity.read(cx);
        if r.generation() != self.cached_i18n_gen {
            self.title = SharedString::from(r.get("matroska-mux-chapters-title").into_owned());
            self.cached_i18n_gen = r.generation();
        }
    }
}

impl Focusable for ChaptersPanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl BasePanel for ChaptersPanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_CHAPTERS
    }
}

impl Panel for ChaptersPanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        self.title.clone()
    }
}

impl Render for ChaptersPanelView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.refresh_i18n_if_needed(cx);
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let control = colour_to_rgba(roles.control());
        let sel = colour_to_rgba(roles.select());
        let pad = panel_padding_px();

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
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(text)
                    .child(tr(&self.i18n, cx, "matroska-mux-add-chapter-here")),
            )
            .child(
                div()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(control)
                    .text_color(muted)
                    .child(tr(&self.i18n, cx, "matroska-mux-edit-chapters")),
            );

        let root = div()
            .id("mkv-chapters-panel")
            .size_full()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[1]))
            .bg(bg)
            .p(pad)
            .track_focus(&self.focus_handle)
            .child(header);

        let rows = with_i18n(&self.i18n, cx, |rt| self.controller.rows_with(rt));
        if rows.is_empty() {
            return root
                .child(EmptyStateView::new(tr(
                    &self.i18n,
                    cx,
                    "matroska-mux-chapters-empty",
                )))
                .into_any_element();
        }

        let hidden_label = tr(&self.i18n, cx, "matroska-mux-chapter-hidden");
        let mut chapters_list = div()
            .id("mkv-chapters-list")
            .size_full()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[0]));

        for row in rows {
            let idx = row.index;
            let selected = self.controller.selected_chapter == Some(idx);
            let mut item = div()
                .id(SharedString::from(format!("mkv-chapter-row-{idx}")))
                .flex()
                .flex_row_for(dir)
                .items_center()
                .justify_between()
                .px(px(ThemeMetrics::SPACING[1]))
                .py(px(ThemeMetrics::SPACING[0]))
                .rounded(px(ThemeMetrics::RADIUS))
                .cursor_pointer()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                        this.controller.selected_chapter = Some(idx);
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .gap(px(ThemeMetrics::SPACING[2]))
                        .child(div().text_color(muted).child(row.time_label))
                        .child(div().text_color(text).child(row.title)),
                );
            if row.hidden {
                item = item.child(div().text_color(muted).child(hidden_label.clone()));
            }
            if selected {
                item = item.bg(sel);
            }
            chapters_list = chapters_list.child(item);
        }

        root.child(scroll_area(
            div().flex_1().min_h_0(),
            chapters_list,
            ScrollBar::vertical("mkv-chapters-scroll-bar", &self.scroll),
        ))
        .into_any_element()
    }
}

/// [`PanelRegistration`] for the Chapters sidebar (panel 23).
pub struct ChaptersPanelRegistration;

impl PanelRegistration for ChaptersPanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_CHAPTERS, "matroska-mux-chapters-title");
        desc.preferred_placement = DockPlacement::Right;
        desc.toggle_command = Some(Cow::Borrowed("GLOBAL_SHOW_CHAPTERS"));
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
        let entity = cx.new(|cx| ChaptersPanelView::new(Some(i18n), cx));
        DockPanelEntry::new(meta, entity)
    }
}
