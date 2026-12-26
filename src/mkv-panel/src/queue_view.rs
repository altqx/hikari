use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use gpui::{
    AnyElement, App, AppContext as _, ClickEvent, Context, Entity, EventEmitter, FocusHandle,
    Focusable, FontFeatures, FontWeight, Global, Render, ScrollHandle, SharedString, Subscription,
    Window, accesskit, div, prelude::*, px,
};
use hikari_dock::{BasePanel, DockPanelEntry, Panel, PanelEvent};
use hikari_matroska::mux::queue::{MuxJob, MuxJobState, MuxQueue};
use hikari_shell::controls::{
    Button, ProgressBar, ScrollBar, scroll_area, theme_icon, tinted_icon,
};
use hikari_shell::{
    CommandAvailability, CommandRegistry, EmptyStateView, I18nEntity, LocaleChanged,
    LocaleDirectionExt as _, PanelDescriptor, PanelRegistration, active_theme, colour_to_rgba,
    panel_padding_px,
};
use hikari_theme::{Colour, Roles, ThemeMetrics, TypeRole, UiFontStyled};
use serde_json::Value;

pub const PANEL_MUX_QUEUE: &str = "MuxQueue";
pub const MUX_ALL_COMMAND: &str = "GLOBAL_MUX_ALL";
pub const MUX_CHANGED_COMMAND: &str = "GLOBAL_MUX_CHANGED";

const LONGEST_LOG: f32 = 240.0;
const MOST_LOG_LINES: usize = 500;

fn tnum() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".into(), 1)]))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MuxQueueAction {
    Cancel,
    Retry,
    Edit,
    ShowInFolder,
}

/// How the last Mux all or Mux changed went, or how far it is.
#[derive(Default)]
pub struct BatchNews {
    pub text: SharedString,
    pub running: bool,
}

/// The app's Mux queue, which the panels of all windows show.
pub struct MuxQueueHandle {
    pub queue: Entity<MuxQueue>,
    pub act: fn(MuxQueueAction, u64, &mut App),
    /// What mkvmerge and the check said in a job that ended.
    pub log: fn(u64, &App) -> String,
    pub batch: Entity<BatchNews>,
    pub stop_batch: fn(&mut App),
}

impl Global for MuxQueueHandle {}

struct ShownLog {
    job: u64,
    lines: Vec<SharedString>,
}

/// The Mux queue panel (panel 22).
pub struct MuxQueuePanelView {
    queue: Entity<MuxQueue>,
    batch: Entity<BatchNews>,
    i18n: Entity<I18nEntity>,
    log: Option<ShownLog>,
    focus_handle: FocusHandle,
    scroll: ScrollHandle,
    log_scroll: ScrollHandle,
    _subs: [Subscription; 3],
}

impl EventEmitter<PanelEvent> for MuxQueuePanelView {}

impl Focusable for MuxQueuePanelView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

/// The state's name, its colour and its glyph.
fn look_of(state: MuxJobState, roles: &Roles) -> (&'static str, Colour, Option<&'static str>) {
    match state {
        MuxJobState::Pending => ("matroska-mux-state-pending", roles.muted(), None),
        MuxJobState::Running => ("matroska-mux-state-running", roles.accent(), None),
        MuxJobState::Done => (
            "matroska-mux-state-done",
            roles.success(),
            Some("karaoke-check"),
        ),
        MuxJobState::DoneWithWarnings => (
            "matroska-mux-state-done-with-warnings",
            roles.warning(),
            Some("notice-warning"),
        ),
        MuxJobState::Failed => (
            "matroska-mux-state-failed",
            roles.danger(),
            Some("notice-warning"),
        ),
        MuxJobState::Cancelled => ("matroska-mux-state-cancelled", roles.muted(), None),
    }
}

fn actions_of(job: &MuxJob) -> &'static [MuxQueueAction] {
    use MuxQueueAction::{Cancel, Edit, Retry, ShowInFolder};
    match job.state {
        MuxJobState::Pending => &[Cancel, Edit],
        MuxJobState::Running => &[Cancel],
        MuxJobState::Done | MuxJobState::DoneWithWarnings => &[ShowInFolder],
        MuxJobState::Failed if job.written.is_some() => &[ShowInFolder, Edit, Retry],
        MuxJobState::Failed | MuxJobState::Cancelled => &[Edit, Retry],
    }
}

fn name_of(path: &Path) -> String {
    let name = path.file_name().unwrap_or_default();
    name.to_string_lossy().into_owned()
}

impl MuxQueuePanelView {
    fn new(
        queue: Entity<MuxQueue>,
        batch: Entity<BatchNews>,
        i18n: Entity<I18nEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let subs = [
            cx.observe(&queue, |this, queue, cx| {
                let is_there = |log: &ShownLog| {
                    let job = queue.read(cx).job(log.job);
                    job.is_some_and(|job| !job.state.is_active())
                };
                this.log = this.log.take().filter(is_there);
                cx.notify();
            }),
            cx.observe(&batch, |_, _, cx| cx.notify()),
            cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()),
        ];
        Self {
            queue,
            batch,
            i18n,
            log: None,
            focus_handle: cx.focus_handle(),
            scroll: ScrollHandle::new(),
            log_scroll: ScrollHandle::new(),
            _subs: subs,
        }
    }

    fn t(&self, id: &str, cx: &App) -> SharedString {
        self.i18n.read(cx).get(id).into_owned().into()
    }

    fn toggle_log(&mut self, job: u64, cx: &mut Context<Self>) {
        let shown = self.log.take().is_some_and(|log| log.job == job);
        if !shown {
            let log = cx.try_global::<MuxQueueHandle>().map(|handle| handle.log);
            let text = log.map(|log| log(job, cx)).unwrap_or_default();
            let lines = text.lines().take(MOST_LOG_LINES);
            self.log = Some(ShownLog {
                job,
                lines: lines.map(|line| line.to_owned().into()).collect(),
            });
        }
        cx.notify();
    }

    fn button(&self, action: MuxQueueAction, job: u64, cx: &App) -> Button {
        let (id, label, icon) = match action {
            MuxQueueAction::Cancel => ("mux-job-cancel", "matroska-cancel", None),
            MuxQueueAction::Retry => ("mux-job-retry", "matroska-mux-retry", Some("refresh")),
            MuxQueueAction::Edit => ("mux-job-edit", "matroska-mux-edit", None),
            MuxQueueAction::ShowInFolder => (
                "mux-job-show",
                "matroska-mux-show-in-folder",
                Some("show-in-folder"),
            ),
        };
        Button::new((id, job), self.t(label, cx))
            .flat()
            .when_some(icon, |button, icon| button.icon(icon))
            .on_click(move |_: &ClickEvent, _, cx| {
                if let Some(act) = cx.try_global::<MuxQueueHandle>().map(|handle| handle.act) {
                    act(action, job, cx);
                }
            })
    }

    fn log_button(&self, job: u64, cx: &mut Context<Self>) -> Button {
        let panel = cx.entity().downgrade();
        let shown = self.log.as_ref().is_some_and(|log| log.job == job);
        Button::new(("mux-job-log", job), self.t("matroska-mux-show-log", cx))
            .flat()
            .checked(shown)
            .on_click(move |_: &ClickEvent, _, cx| {
                let _ = panel.update(cx, |this, cx| this.toggle_log(job, cx));
            })
    }

    fn header(&self, cx: &App) -> impl IntoElement {
        let dir = self.i18n.read(cx).direction();
        let gap = px(ThemeMetrics::SPACING[1]);
        let batch = self.batch.read(cx);
        let command = |id: &'static str, label: &str, icon: &'static str| {
            let availability = cx
                .try_global::<CommandRegistry>()
                .map(|registry| registry.availability(id, cx));
            let why_not = match availability {
                Some(CommandAvailability::Disabled(why)) => why.map(|why| self.t(why, cx)),
                _ => None,
            };
            let enabled = matches!(availability, Some(CommandAvailability::Enabled));
            Button::new(id, self.t(label, cx))
                .icon(icon)
                .disabled(!enabled)
                .when_some(why_not, |button, why| button.tooltip(why))
                .on_click(move |_: &ClickEvent, window, cx| {
                    let _ = CommandRegistry::dispatch_global(id, &Value::Null, Some(window), cx);
                })
        };
        let row = || div().flex().flex_row_for(dir).items_center().gap(gap);
        let stop = batch.running.then(|| {
            Button::new("mux-batch-stop", self.t("matroska-cancel", cx))
                .flat()
                .on_click(|_: &ClickEvent, _, cx| {
                    let stop = cx.try_global::<MuxQueueHandle>();
                    if let Some(stop) = stop.map(|handle| handle.stop_batch) {
                        stop(cx);
                    }
                })
        });
        let muted = colour_to_rgba(active_theme(cx).roles.muted());
        let news = (!batch.text.is_empty()).then(|| {
            let text = div()
                .flex_1()
                .min_w_0()
                .font_features(tnum())
                .text_color(muted);
            row().child(text.child(batch.text.clone())).children(stop)
        });
        div()
            .flex()
            .flex_col()
            .gap(gap)
            .pb(gap)
            .child(
                row()
                    .flex_wrap()
                    .child(command(MUX_ALL_COMMAND, "matroska-mux-all", "mux-all"))
                    .child(command(
                        MUX_CHANGED_COMMAND,
                        "matroska-mux-changed",
                        "mux-changed",
                    )),
            )
            .children(news)
    }

    fn row(&self, job: &MuxJob, window: &Window, cx: &mut Context<Self>) -> AnyElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let muted = colour_to_rgba(roles.muted());
        let line = colour_to_rgba(roles.line());
        let gap = px(ThemeMetrics::SPACING[1]);
        let (state, colour, glyph) = look_of(job.state, &roles);
        let state = self.t(state, cx);
        let state = match job.progress.filter(|_| job.state == MuxJobState::Running) {
            Some(100) => self.t("matroska-mux-checking", cx),
            Some(percent) => format!("{state} · {percent} %").into(),
            None => state,
        };
        let output = &job.plan.output_path;
        let name: SharedString = name_of(output).into();
        let folder = output.parent().map(name_of).unwrap_or_default();
        let source = format!("{} · {folder}{}", job.label, std::path::MAIN_SEPARATOR);
        let row = || div().flex().flex_row_for(dir).items_center().gap(gap);
        let bar = (job.state == MuxJobState::Running).then(|| {
            let fraction = job.progress.filter(|percent| *percent < 100);
            let fraction = fraction.map(|percent| f32::from(percent) / 100.0);
            ProgressBar::new(("mux-job-progress", job.id), fraction)
                .height(2.0)
                .aria_label(name.clone())
        });
        let has_log = !job.state.is_active() && job.state != MuxJobState::Cancelled;
        let log = self.log.as_ref().filter(|log| log.job == job.id);
        div()
            .id(("mux-job", job.id))
            .role(accesskit::Role::ListItem)
            .aria_label(format!("{name}, {state}"))
            .flex()
            .flex_col()
            .flex_none()
            .w_full()
            .gap(px(ThemeMetrics::SPACING[0]))
            .p(gap)
            .border_b_1()
            .border_color(line)
            .child(
                row()
                    .child(theme_icon("mux", 16.0, true, window, cx))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(name),
                    )
                    .children(glyph.map(|role| tinted_icon(role, 14.0, colour, colour, window, cx)))
                    .child(
                        div()
                            .flex_none()
                            .font_features(tnum())
                            .text_color(colour_to_rgba(colour))
                            .child(state),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .min_w_0()
                    .truncate()
                    .text_color(muted)
                    .child(source),
            )
            .children(bar)
            .children(
                job.notes
                    .first()
                    .cloned()
                    .map(|note| div().w_full().min_w_0().child(note)),
            )
            .child(
                row()
                    .flex_wrap()
                    .justify_end()
                    .children(has_log.then(|| self.log_button(job.id, cx)))
                    .children(
                        actions_of(job)
                            .iter()
                            .map(|action| self.button(*action, job.id, cx)),
                    ),
            )
            .children(log.map(|log| self.log_text(log, cx)))
            .into_any_element()
    }

    fn log_text(&self, log: &ShownLog, cx: &App) -> AnyElement {
        let roles = active_theme(cx).roles;
        let lines = div()
            .id("mux-job-log-lines")
            .max_h(px(LONGEST_LOG))
            .overflow_y_scroll()
            .track_scroll(&self.log_scroll)
            .flex()
            .flex_col()
            .p(px(ThemeMetrics::SPACING[1]))
            .text_color(colour_to_rgba(roles.muted()))
            .children(log.lines.iter().cloned().map(|line| div().child(line)));
        scroll_area(
            div()
                .rounded(px(ThemeMetrics::RADIUS))
                .bg(colour_to_rgba(roles.raised())),
            lines,
            ScrollBar::vertical("mux-job-log-scroll-bar", &self.log_scroll),
        )
        .into_any_element()
    }
}

impl BasePanel for MuxQueuePanelView {
    fn panel_name(&self) -> &'static str {
        PANEL_MUX_QUEUE
    }
}

impl Panel for MuxQueuePanelView {
    fn title(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        self.t("matroska-mux-queue-title", cx)
    }
}

impl Render for MuxQueuePanelView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let dir = self.i18n.read(cx).direction();
        let jobs = self.queue.read(cx).jobs.clone();
        let body = if jobs.is_empty() {
            let empty = EmptyStateView::new(self.t("matroska-mux-queue-empty", cx));
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .items_center()
                .justify_center()
                .child(empty.with_icon("mux-queue"))
                .into_any_element()
        } else {
            let rows: Vec<_> = jobs.iter().map(|job| self.row(job, window, cx)).collect();
            let list = div()
                .id("mux-queue-list")
                .role(accesskit::Role::List)
                .aria_label(self.t("matroska-mux-queue-title", cx))
                .size_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .flex()
                .flex_col()
                .children(rows);
            scroll_area(
                div().flex_1().min_h_0(),
                list,
                ScrollBar::vertical("mux-queue-scroll-bar", &self.scroll),
            )
            .into_any_element()
        };
        div()
            .id("mux-queue-panel")
            .key_context("MuxQueuePanel")
            .track_focus(&self.focus_handle)
            .size_full()
            .p(panel_padding_px())
            .text_align_for(dir)
            .type_role(TypeRole::BODY, cx)
            .text_color(colour_to_rgba(roles.text()))
            .flex()
            .flex_col()
            .child(self.header(cx))
            .child(body)
    }
}

/// Registers the Mux queue panel. It shows the queue in [`MuxQueueHandle`].
pub struct MuxQueuePanelRegistration;

impl PanelRegistration for MuxQueuePanelRegistration {
    fn descriptor(&self) -> PanelDescriptor {
        let mut desc = PanelDescriptor::new(PANEL_MUX_QUEUE, "matroska-mux-queue-title");
        desc.icon = Some(Cow::Borrowed("mux-queue"));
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
        let handle = cx.global::<MuxQueueHandle>();
        let (queue, batch) = (handle.queue.clone(), handle.batch.clone());
        let i18n = i18n.clone();
        let entity = cx.new(|cx| MuxQueuePanelView::new(queue, batch, i18n, cx));
        DockPanelEntry::new(meta, entity)
    }
}
