use std::borrow::Cow;

use gpui::{
    App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, MouseButton,
    MouseDownEvent, Render, Rgba, SharedString, Subscription, Window, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, DockPlacement, Panel, PanelEvent};
use hikari_i18n::I18n;
use hikari_matroska::mux::runner::MuxJobState;
use hikari_matroska::mux::{ChapterSourceChoice, TrackType};
use hikari_shell::{
    EmptyStateView, I18nEntity, I18nHandle, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Roles, ThemeMetrics};

use crate::controller::{
    AdvancedTab, ChaptersController, MuxQueueController, MuxStepSeverity, MuxViewMode,
    MuxWindowController, SimpleStep,
};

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

fn with_alpha(colour: Rgba, alpha: f32) -> Rgba {
    Rgba {
        r: colour.r,
        g: colour.g,
        b: colour.b,
        a: alpha,
    }
}

fn track_type_badge(kind: TrackType) -> &'static str {
    match kind {
        TrackType::Video => "VID",
        TrackType::Audio => "AUD",
        TrackType::Subtitles => "SUB",
        TrackType::Buttons => "BTN",
    }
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
            .flex_1()
            .overflow_y_scroll()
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

        root.child(jobs_list).into_any_element()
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
            .flex_1()
            .overflow_y_scroll()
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

        root.child(chapters_list).into_any_element()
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

/// GPUI Mux window view supporting Simple (4-card stepper) and Advanced (MKVToolNix) modes.
pub struct MuxWindowView {
    i18n: Option<Entity<I18nEntity>>,
    controller: MuxWindowController,
    focus_handle: FocusHandle,
    _i18n_sub: Option<Subscription>,
}

impl MuxWindowView {
    pub fn new(
        controller: MuxWindowController,
        i18n: Option<Entity<I18nEntity>>,
        cx: &mut Context<Self>,
    ) -> Self {
        let _i18n_sub = i18n
            .as_ref()
            .cloned()
            .or_else(|| cx.try_global::<I18nHandle>().map(|h| h.0.clone()))
            .map(|entity| cx.subscribe(&entity, |_, _, _: &LocaleChanged, cx| cx.notify()));
        Self {
            i18n,
            controller,
            focus_handle: cx.focus_handle(),
            _i18n_sub,
        }
    }

    pub fn controller(&self) -> &MuxWindowController {
        &self.controller
    }

    pub fn controller_mut(&mut self) -> &mut MuxWindowController {
        &mut self.controller
    }

    fn render_simple_view(&self, roles: &Roles, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let raised = colour_to_rgba(roles.raised());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let warning = colour_to_rgba(roles.warning());
        let danger = colour_to_rgba(roles.danger());
        let control = colour_to_rgba(roles.control());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let steps = with_i18n(&self.i18n, cx, |i18n| {
            [
                (
                    SimpleStep::Video,
                    format!("1. {}", i18n.get("matroska-mux-step-video")),
                    self.controller.video_summary_with(i18n),
                    self.controller.video_step_notice_with(i18n),
                ),
                (
                    SimpleStep::Subtitles,
                    format!("2. {}", i18n.get("matroska-mux-step-subtitles")),
                    self.controller.subtitles_summary_with(i18n),
                    self.controller.subtitles_step_notice_with(i18n),
                ),
                (
                    SimpleStep::Chapters,
                    format!("3. {}", i18n.get("matroska-mux-step-chapters")),
                    self.controller.chapters_summary_with(i18n),
                    None,
                ),
                (
                    SimpleStep::Output,
                    format!("4. {}", i18n.get("matroska-mux-step-output")),
                    self.controller.output_summary_with(i18n),
                    self.controller.output_step_notice_with(i18n),
                ),
            ]
        });

        let mut column = div()
            .flex()
            .flex_col()
            .gap(px(ThemeMetrics::SPACING[2]))
            .p(panel_padding_px());

        for (step, heading, summary, notice) in steps {
            let open = self.controller.simple_step == step;
            let mut hdr_right = div()
                .flex()
                .flex_row_for(dir)
                .gap(px(ThemeMetrics::SPACING[1]))
                .child(div().text_color(muted).child(summary));
            if let Some(n) = notice {
                let col = match n.severity {
                    MuxStepSeverity::Warning => warning,
                    MuxStepSeverity::Error => danger,
                };
                hdr_right = hdr_right.child(div().text_color(col).child(n.message));
            }

            let mut card = div()
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[1]))
                .p(px(ThemeMetrics::SPACING[2]))
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(raised)
                .border_1()
                .border_color(if open { accent } else { line })
                .child(
                    div()
                        .id(SharedString::from(format!("mkv-step-{step:?}")))
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .justify_between()
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                                this.controller.simple_step = step;
                                cx.notify();
                            }),
                        )
                        .child(div().text_color(text).child(heading))
                        .child(hdr_right),
                );

            if open {
                match step {
                    SimpleStep::Video => {
                        for (idx, trk) in self.controller.plan.tracks.iter().enumerate() {
                            if !matches!(trk.track_type, TrackType::Video | TrackType::Audio) {
                                continue;
                            }
                            let tick = if trk.keep { "☑" } else { "☐" };
                            let name = trk.name.as_deref().unwrap_or(&trk.codec).to_owned();
                            let lang = trk.language.as_deref().unwrap_or("und").to_owned();
                            card = card.child(
                                div()
                                    .id(SharedString::from(format!("mkv-simple-trk-{idx}")))
                                    .flex()
                                    .flex_row_for(dir)
                                    .justify_between()
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.controller.toggle_track_keep(idx);
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(div().text_color(text).child(format!(
                                        "{tick} {} · {name}",
                                        track_type_badge(trk.track_type)
                                    )))
                                    .child(div().text_color(muted).child(lang)),
                            );
                        }
                    }
                    SimpleStep::Subtitles => {
                        for (idx, trk) in self.controller.plan.tracks.iter().enumerate() {
                            if trk.track_type != TrackType::Subtitles {
                                continue;
                            }
                            let tick = if trk.keep { "☑" } else { "☐" };
                            let name = trk.name.as_deref().unwrap_or(&trk.codec).to_owned();
                            let lang = trk.language.as_deref().unwrap_or("und").to_owned();
                            card = card.child(
                                div()
                                    .id(SharedString::from(format!("mkv-simple-sub-{idx}")))
                                    .flex()
                                    .flex_row_for(dir)
                                    .justify_between()
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.controller.toggle_track_keep(idx);
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(div().text_color(text).child(format!("{tick} {name}")))
                                    .child(div().text_color(muted).child(lang)),
                            );
                        }
                        card = card.child(div().text_color(muted).child(with_i18n(
                            &self.i18n,
                            cx,
                            |rt| self.controller.font_summary.summary_line_with(rt),
                        )));
                    }
                    SimpleStep::Chapters => {
                        let choices = [
                            (
                                ChapterSourceChoice::Hss,
                                tr(&self.i18n, cx, "matroska-mux-chapters-hss"),
                            ),
                            (
                                ChapterSourceChoice::Video,
                                tr(&self.i18n, cx, "matroska-mux-chapters-video"),
                            ),
                            (
                                ChapterSourceChoice::None,
                                tr(&self.i18n, cx, "matroska-mux-chapters-none"),
                            ),
                        ];
                        let mut picker = div()
                            .flex()
                            .flex_row_for(dir)
                            .gap(px(ThemeMetrics::SPACING[1]));
                        for (choice, label) in choices {
                            let active = self.controller.plan.chapters_choice == choice;
                            picker = picker.child(
                                div()
                                    .id(SharedString::from(format!("mkv-ch-{choice:?}")))
                                    .px(px(ThemeMetrics::SPACING[1]))
                                    .py(px(2.0))
                                    .rounded(px(ThemeMetrics::RADIUS))
                                    .bg(if active { accent } else { control })
                                    .text_color(if active { on_accent } else { text })
                                    .cursor_pointer()
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, _: &MouseDownEvent, _window, cx| {
                                                this.controller.plan.chapters_choice = choice;
                                                cx.notify();
                                            },
                                        ),
                                    )
                                    .child(label),
                            );
                        }
                        card = card.child(picker);
                    }
                    SimpleStep::Output => {
                        let no_title = tr(&self.i18n, cx, "matroska-mux-no-title");
                        card = card
                            .child(
                                div()
                                    .text_color(text)
                                    .child(self.controller.plan.output_path.display().to_string()),
                            )
                            .child(
                                div().text_color(muted).child(
                                    self.controller
                                        .plan
                                        .title
                                        .as_deref()
                                        .map(str::to_owned)
                                        .unwrap_or_else(|| no_title.to_string()),
                                ),
                            );
                    }
                }
            }

            column = column.child(card);
        }

        column
    }

    fn render_advanced_view(&self, roles: &Roles, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let panel_bg = colour_to_rgba(roles.panel());
        let raised = colour_to_rgba(roles.raised());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let sel = colour_to_rgba(roles.select());
        let control = colour_to_rgba(roles.control());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());

        let mut tree =
            div()
                .w(px(320.0))
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[0]))
                .p(px(ThemeMetrics::SPACING[1]))
                .bg(panel_bg)
                .border_r_1()
                .border_color(line)
                .child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .justify_between()
                        .pb(px(ThemeMetrics::SPACING[1]))
                        .border_b_1()
                        .border_color(line)
                        .child(div().text_color(text).child(tr(
                            &self.i18n,
                            cx,
                            "matroska-mux-add-files",
                        )))
                        .child(div().text_color(muted).child(
                            if self.controller.can_edit_in_place() {
                                tr(&self.i18n, cx, "matroska-mux-edit-in-place")
                            } else {
                                tr(&self.i18n, cx, "matroska-mux-full")
                            },
                        )),
                );

        for (idx, trk) in self.controller.plan.tracks.iter().enumerate() {
            let selected = self.controller.selected_track_index == Some(idx);
            let tick = if trk.keep { "☑" } else { "☐" };
            let name = trk.name.as_deref().unwrap_or(&trk.codec).to_owned();
            let lang = trk.language.as_deref().unwrap_or("und").to_owned();
            tree = tree.child(
                div()
                    .id(SharedString::from(format!("mkv-adv-trk-{idx}")))
                    .flex()
                    .flex_row_for(dir)
                    .justify_between()
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(if selected {
                        sel
                    } else {
                        with_alpha(panel_bg, 0.0)
                    })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.controller.selected_track_index = Some(idx);
                            cx.notify();
                        }),
                    )
                    .child(div().text_color(text).child(format!(
                        "{tick} {} · {name}",
                        track_type_badge(trk.track_type)
                    )))
                    .child(div().text_color(muted).child(lang)),
            );
        }

        let selected_track = self
            .controller
            .selected_track_index
            .and_then(|i| self.controller.plan.tracks.get(i))
            .or_else(|| self.controller.plan.tracks.first());

        let none_label = tr(&self.i18n, cx, "matroska-mux-none-value");
        let name_label = tr(&self.i18n, cx, "matroska-mux-field-name");
        let lang_label = tr(&self.i18n, cx, "matroska-mux-field-language");
        let flags_label = tr(&self.i18n, cx, "matroska-mux-field-flags");
        let default_label = tr(&self.i18n, cx, "matroska-mux-flag-default");
        let forced_label = tr(&self.i18n, cx, "matroska-mux-flag-forced");
        let commentary_label = tr(&self.i18n, cx, "matroska-mux-flag-commentary");
        let select_track_label = tr(&self.i18n, cx, "matroska-mux-select-track");

        let props = match selected_track {
            Some(trk) => div()
                .flex_1()
                .flex()
                .flex_col()
                .gap(px(ThemeMetrics::SPACING[1]))
                .p(px(ThemeMetrics::SPACING[2]))
                .child(div().text_color(text).child(format!(
                    "{} · {}",
                    track_type_badge(trk.track_type),
                    trk.codec
                )))
                .child(div().text_color(muted).child(format!(
                    "{name_label}: {}",
                    trk.name.as_deref().unwrap_or(none_label.as_ref())
                )))
                .child(div().text_color(muted).child(format!(
                    "{lang_label}: {}",
                    trk.language.as_deref().unwrap_or("und")
                )))
                .child(div().text_color(muted).child(format!(
                    "{flags_label}: {default_label}={:?} {forced_label}={:?} {commentary_label}={:?}",
                    trk.flags.default, trk.flags.forced, trk.flags.commentary
                ))),
            None => div()
                .flex_1()
                .p(px(ThemeMetrics::SPACING[2]))
                .text_color(muted)
                .child(select_track_label),
        };

        let tabs = [
            (
                AdvancedTab::Output,
                tr(&self.i18n, cx, "matroska-mux-tab-output"),
            ),
            (
                AdvancedTab::Attachments,
                tr(&self.i18n, cx, "matroska-mux-tab-attachments"),
            ),
            (
                AdvancedTab::Chapters,
                tr(&self.i18n, cx, "matroska-mux-tab-chapters"),
            ),
        ];
        let mut tab_bar = div()
            .flex()
            .flex_row_for(dir)
            .gap(px(ThemeMetrics::SPACING[1]))
            .px(px(ThemeMetrics::SPACING[2]))
            .py(px(ThemeMetrics::SPACING[1]))
            .border_t_1()
            .border_color(line);
        for (tab, label) in tabs {
            let active = self.controller.advanced_tab == tab;
            tab_bar = tab_bar.child(
                div()
                    .id(SharedString::from(format!("mkv-adv-tab-{tab:?}")))
                    .px(px(ThemeMetrics::SPACING[1]))
                    .py(px(2.0))
                    .rounded(px(ThemeMetrics::RADIUS))
                    .bg(if active { accent } else { control })
                    .text_color(if active { on_accent } else { text })
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, _: &MouseDownEvent, _window, cx| {
                            this.controller.advanced_tab = tab;
                            cx.notify();
                        }),
                    )
                    .child(label),
            );
        }

        let tab_body = match self.controller.advanced_tab {
            AdvancedTab::Output => div()
                .p(px(ThemeMetrics::SPACING[2]))
                .bg(raised)
                .text_color(muted)
                .child(with_i18n(&self.i18n, cx, |rt| {
                    self.controller.output_summary_with(rt)
                })),
            AdvancedTab::Attachments => div()
                .p(px(ThemeMetrics::SPACING[2]))
                .bg(raised)
                .text_color(muted)
                .child(format!(
                    "{}: {} · {}",
                    tr(&self.i18n, cx, "matroska-mux-attachments-count"),
                    self.controller.plan.attachments.len(),
                    with_i18n(&self.i18n, cx, |rt| {
                        self.controller.font_summary.summary_line_with(rt)
                    })
                )),
            AdvancedTab::Chapters => div()
                .p(px(ThemeMetrics::SPACING[2]))
                .bg(raised)
                .text_color(muted)
                .child(with_i18n(&self.i18n, cx, |rt| {
                    self.controller.chapters_summary_with(rt)
                })),
        };

        div()
            .flex_1()
            .flex()
            .flex_col()
            .child(
                div()
                    .flex_1()
                    .flex()
                    .flex_row_for(dir)
                    .child(tree)
                    .child(props),
            )
            .child(tab_bar)
            .child(tab_body)
    }
}

impl Focusable for MuxWindowView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl Render for MuxWindowView {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = direction_of(&self.i18n, cx);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let bg = colour_to_rgba(roles.background());
        let panel_bg = colour_to_rgba(roles.panel());
        let text = colour_to_rgba(roles.text());
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let control = colour_to_rgba(roles.control());
        let accent = colour_to_rgba(roles.accent());
        let on_accent = colour_to_rgba(roles.on_accent());
        let disabled = colour_to_rgba(roles.disabled());
        let pad = panel_padding_px();

        let can_mux = self.controller.can_mux();

        let header = div()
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
                    .text_color(text)
                    .child(tr(&self.i18n, cx, "matroska-mux-window-title")),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .gap(px(ThemeMetrics::SPACING[0]))
                    .child(
                        div()
                            .id("mkv-mode-simple")
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(if self.controller.view_mode == MuxViewMode::Simple {
                                accent
                            } else {
                                control
                            })
                            .text_color(if self.controller.view_mode == MuxViewMode::Simple {
                                on_accent
                            } else {
                                text
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                    this.controller.set_view_mode(MuxViewMode::Simple);
                                    cx.notify();
                                }),
                            )
                            .child(tr(&self.i18n, cx, "matroska-mux-view-simple")),
                    )
                    .child(
                        div()
                            .id("mkv-mode-advanced")
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(if self.controller.view_mode == MuxViewMode::Advanced {
                                accent
                            } else {
                                control
                            })
                            .text_color(if self.controller.view_mode == MuxViewMode::Advanced {
                                on_accent
                            } else {
                                text
                            })
                            .cursor_pointer()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                                    this.controller.set_view_mode(MuxViewMode::Advanced);
                                    cx.notify();
                                }),
                            )
                            .child(tr(&self.i18n, cx, "matroska-mux-view-advanced")),
                    ),
            );

        let footer = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .justify_between()
            .px(pad)
            .py(px(ThemeMetrics::SPACING[1]))
            .bg(panel_bg)
            .border_t_1()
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
                            .child(tr(&self.i18n, cx, "matroska-mux-export-recipe")),
                    )
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control)
                            .text_color(text)
                            .child(tr(&self.i18n, cx, "matroska-mux-save-template")),
                    ),
            )
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(ThemeMetrics::SPACING[1]))
                    .child(
                        div()
                            .text_color(muted)
                            .child(self.controller.active_preset_name.clone()),
                    )
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[1]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(control)
                            .text_color(if can_mux { text } else { disabled })
                            .child(tr(&self.i18n, cx, "matroska-mux-add-to-queue")),
                    )
                    .child(
                        div()
                            .px(px(ThemeMetrics::SPACING[2]))
                            .py(px(2.0))
                            .rounded(px(ThemeMetrics::RADIUS))
                            .bg(if can_mux { accent } else { control })
                            .text_color(if can_mux { on_accent } else { disabled })
                            .child(tr(&self.i18n, cx, "matroska-mux-start")),
                    ),
            );

        let body = match self.controller.view_mode {
            MuxViewMode::Simple => self.render_simple_view(roles, cx).into_any_element(),
            MuxViewMode::Advanced => self.render_advanced_view(roles, cx).into_any_element(),
        };

        div()
            .id("mkv-mux-window")
            .size_full()
            .flex()
            .flex_col()
            .bg(bg)
            .track_focus(&self.focus_handle)
            .child(header)
            .child(
                div()
                    .id("mkv-mux-body")
                    .flex_1()
                    .overflow_y_scroll()
                    .child(body),
            )
            .child(footer)
            .into_any_element()
    }
}
