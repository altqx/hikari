use std::f32::consts::{FRAC_PI_2, TAU};
use std::pin::pin;
use std::sync::{Arc, PoisonError};
use std::time::{Duration, SystemTime};

use futures::channel::mpsc;
use futures::future::{Either, select};
use futures::{FutureExt as _, StreamExt as _};
use gpui::{
    Animation, AnimationExt as _, AnyElement, App, AsyncApp, Context, InteractiveElement as _,
    IntoElement, ParentElement as _, PathBuilder, Pixels, Render, Rgba, SharedString, Styled as _,
    Subscription, Task, TextRun, WeakEntity, Window, canvas, div, point, px,
};
use hikari_ai::features::{AiFeatures, ComponentActivity, ComponentJob, ComponentSnapshot};
use hikari_i18n::FluentArgs;
use hikari_settings::{WindowId, ids as setting_ids};
use hikari_shell::controls::{Button, CheckBox, format_date, short_date_pattern};
use hikari_shell::{
    CalendarDate, I18nHandle, LayoutDirection, LocaleChanged, LocaleDirectionExt as _,
    SettingsChanged, SettingsHandle, active_theme, colour_to_rgba,
};
use hikari_theme::{Colour, IconBridge, IconColours, Roles};

use crate::{tr_cx, tr_fmt_cx};

const WHATS_NEW_URL: &str = "https://github.com/altqx/hikari/releases/tag/ai-channel";
const PROGRESS_POLL_INTERVAL: Duration = Duration::from_millis(250);
const BUSY_ROTATION_DURATION: Duration = Duration::from_millis(1200);
const ICON_SIZE_PX: f32 = 16.0;
const STATUS_DOT_PX: f32 = 8.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ActivityState {
    Idle,
    Checking,
    Downloading { received: u64, total: u64 },
}

struct InstallStatus<'a> {
    active: bool,
    received: u64,
    size: u64,
    error: Option<&'a str>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tone {
    Ok,
    Warn,
    Bad,
    Muted,
}

impl Tone {
    fn colour(self, roles: &Roles) -> Colour {
        match self {
            Self::Ok => roles.success(),
            Self::Warn => roles.warning(),
            Self::Bad => roles.danger(),
            Self::Muted => roles.muted(),
        }
    }
}

/// Body of the "AI components" section on the AI settings page.
pub struct AiComponentSectionView {
    features: AiFeatures,
    activity: Arc<ComponentActivity>,
    snapshot: ComponentSnapshot,
    pending_dismiss_rollback: bool,
    _watch_task: Task<()>,
    _i18n_sub: Option<Subscription>,
    _settings_sub: Option<Subscription>,
}

impl AiComponentSectionView {
    /// Creates the section body and subscribes to sidecar, locale, and settings changes.
    pub fn new(features: AiFeatures, cx: &mut Context<Self>) -> Self {
        let activity = features.component_activity();
        let snapshot = features.component_snapshot().unwrap_or_default();

        let (wake_tx, mut wake_rx) = mpsc::unbounded::<()>();
        let wake_components = wake_tx.clone();
        features.on_components_changed(Arc::new(move || {
            let _ = wake_components.unbounded_send(());
        }));
        features.on_switched(Arc::new(move |_| {
            let _ = wake_tx.unbounded_send(());
        }));

        let poll_activity = Arc::clone(&activity);
        let watch_task = cx.spawn(async move |this: WeakEntity<Self>, cx: &mut AsyncApp| {
            loop {
                let closed = if poll_activity.is_busy() {
                    let timer = pin!(
                        cx.background_executor()
                            .timer(PROGRESS_POLL_INTERVAL)
                            .fuse()
                    );
                    let wake = pin!(wake_rx.next().fuse());
                    matches!(select(timer, wake).await, Either::Right((None, _)))
                } else {
                    wake_rx.next().await.is_none()
                };
                if closed {
                    break;
                }
                while wake_rx.try_recv().is_ok() {}
                let alive = this
                    .update(cx, |this, cx| {
                        this.refresh();
                        cx.notify();
                    })
                    .is_ok();
                if !alive {
                    break;
                }
            }
        });

        let _i18n_sub = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .map(|i18n| cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify()));
        let _settings_sub =
            cx.try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|settings_entity| {
                    cx.subscribe(&settings_entity, |this, _, event: &SettingsChanged, cx| {
                        if event.full_reload
                            || event.changed_ids.iter().any(|id| id.starts_with("ai."))
                        {
                            this.refresh();
                            cx.notify();
                        }
                    })
                });

        Self {
            features,
            activity,
            snapshot,
            pending_dismiss_rollback: false,
            _watch_task: watch_task,
            _i18n_sub,
            _settings_sub,
        }
    }

    /// Reports whether the AI components section should be shown.
    pub fn present(&self, _cx: &App) -> bool {
        self.features.on() && self.snapshot.present
    }

    /// Opens the `ai-channel` release notes page in the system browser.
    pub fn open_whats_new(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        cx.open_url(WHATS_NEW_URL);
    }

    fn refresh(&mut self) {
        if self.pending_dismiss_rollback && self.features.dismiss_rollback() {
            self.pending_dismiss_rollback = false;
        }
        if let Some(snapshot) = self.features.component_snapshot() {
            if snapshot.rollback.is_none() {
                self.pending_dismiss_rollback = false;
            }
            self.snapshot = snapshot;
        }
    }

    fn activity_state(&self) -> ActivityState {
        if !matches!(
            self.activity.job(),
            Some(ComponentJob::Check | ComponentJob::Update)
        ) {
            return ActivityState::Idle;
        }
        let (received, total) = self.activity.progress();
        if total > 0 {
            return ActivityState::Downloading { received, total };
        }
        ActivityState::Checking
    }

    fn policy_off(&self) -> bool {
        self.snapshot.policy_off || self.features.auto_update_off_by_policy()
    }

    fn auto_update_enabled(&self, cx: &App) -> bool {
        if self.policy_off() {
            return false;
        }
        if let Some(settings_entity) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings_entity
                .read(cx)
                .boolean(setting_ids::AI_AUTO_UPDATE, WindowId(0))
        } else {
            self.features.auto_update()
        }
    }

    fn set_auto_update(&mut self, on: bool, cx: &mut Context<Self>) {
        if self.policy_off() {
            return;
        }
        if let Some(settings_entity) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings_entity.update(cx, |s, cx| {
                let _ = s.set(setting_ids::AI_AUTO_UPDATE, on, cx);
            });
        } else {
            let _ = self
                .features
                .settings()
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .set(setting_ids::AI_AUTO_UPDATE, on);
            self.features.sync_setting(setting_ids::AI_AUTO_UPDATE);
        }
        cx.notify();
    }

    fn dismiss_rollback(&mut self, cx: &mut Context<Self>) {
        if self.features.dismiss_rollback() {
            self.pending_dismiss_rollback = false;
            self.refresh();
        } else {
            self.pending_dismiss_rollback = true;
        }
        cx.notify();
    }

    fn request_check(&mut self, cx: &mut Context<Self>) {
        self.features.request_check();
        cx.notify();
    }

    fn request_update(&mut self, cx: &mut Context<Self>) {
        self.features.request_update();
        cx.notify();
    }

    fn request_install(&mut self, cx: &mut Context<Self>) {
        self.features.request_install();
        cx.notify();
    }

    fn cancel_component(&mut self, cx: &mut Context<Self>) {
        self.features.cancel_component();
        cx.notify();
    }
}

impl Render for AiComponentSectionView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.read(cx).direction())
            .unwrap_or(LayoutDirection::Ltr);
        let theme = active_theme(cx);
        let roles = &theme.roles;
        let icons = IconColours::from_theme(&theme);

        let activity_state = self.activity_state();
        let error = self.activity.last_error_id();
        let checked_at = self.activity.last_checked();
        let installing = self.features.installing();
        let install_error = self.activity.install_error_id();
        let (install_received, install_total) =
            if self.activity.job() == Some(ComponentJob::Install) {
                self.activity.progress()
            } else {
                (0, 0)
            };
        let install_size = if install_total > 0 {
            install_total
        } else {
            self.activity.install_size()
        };
        let install = InstallStatus {
            active: installing,
            received: install_received,
            size: install_size,
            error: install_error,
        };
        let show_busy =
            (self.snapshot.installed && activity_state != ActivityState::Idle) || installing;
        let (tone, status_text) = component_status(
            &self.snapshot,
            activity_state,
            error,
            checked_at,
            install,
            cx,
        );
        let note_text = component_note(&self.snapshot, activity_state, error, checked_at, cx);
        let libraries_text = format_libraries(&self.snapshot);
        let policy_off = self.policy_off();
        let auto_update = self.auto_update_enabled(cx);

        let mut root = div()
            .id("aiComponentsBody")
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.0))
            .text_color(colour_to_rgba(roles.text()))
            .text_align_for(dir);

        if !self.pending_dismiss_rollback
            && let Some(rollback) = self
                .snapshot
                .rollback
                .as_ref()
                .filter(|r| !r.version.is_empty())
        {
            let mut args = FluentArgs::new();
            args.set("arg1", rollback.version.as_str());
            args.set("arg2", rollback.to.as_str());
            let mut message =
                tr_fmt_cx(cx, "options-ai-component-stopped-working-so", &args).to_string();
            if rollback.report_sent {
                message.push(' ');
                message.push_str(tr_cx(cx, "options-a-crash-report-was-sent").as_ref());
            }

            let mut notice_row = div()
                .flex()
                .flex_row_for(dir)
                .items_start()
                .gap(px(8.0))
                .w_full();
            if let Some(glyph) = IconBridge::try_global(cx).and_then(|bridge| {
                bridge.icon_element(
                    "notice-warning",
                    px(ICON_SIZE_PX),
                    icons.normal,
                    icons.accent,
                    false,
                    window,
                )
            }) {
                notice_row = notice_row.child(div().pt(px(1.0)).flex_shrink_0().child(glyph));
            }
            notice_row = notice_row
                .child(
                    div()
                        .id("aiRollbackText")
                        .flex_1()
                        .min_w_0()
                        .child(SharedString::from(message)),
                )
                .child(div().self_center().flex_shrink_0().child(
                    Button::new("aiRollbackDismiss", tr_cx(cx, "options-dismiss")).on_click(
                        cx.listener(|this, _, _, cx| {
                            this.dismiss_rollback(cx);
                        }),
                    ),
                ));

            root = root.child(
                div()
                    .id("aiRollbackNotice")
                    .w_full()
                    .border_1()
                    .border_color(colour_to_rgba(roles.warning()))
                    .rounded(px(2.0))
                    .p(px(10.0))
                    .child(notice_row),
            );
        }

        let lbl_component = self
            .snapshot
            .installed
            .then(|| tr_cx(cx, "options-ai-component"));
        let lbl_runs_on = (!self.snapshot.runtime.is_empty()).then(|| tr_cx(cx, "options-runs-on"));
        let lbl_libraries =
            (!libraries_text.is_empty()).then(|| tr_cx(cx, "options-provider-libraries"));
        let lbl_status = tr_cx(cx, "options-status");

        let mut visible_labels: Vec<&SharedString> = Vec::with_capacity(4);
        if let Some(ref lbl) = lbl_component {
            visible_labels.push(lbl);
        }
        if let Some(ref lbl) = lbl_runs_on {
            visible_labels.push(lbl);
        }
        if let Some(ref lbl) = lbl_libraries {
            visible_labels.push(lbl);
        }
        visible_labels.push(&lbl_status);
        let label_col_w = measure_label_width(&visible_labels, window);
        let muted = colour_to_rgba(roles.muted());

        let mut grid = div().flex().flex_col().w_full().gap(px(8.0));
        if let Some(lbl) = lbl_component {
            grid = grid.child(grid_row(
                dir,
                label_col_w,
                muted,
                lbl,
                false,
                div()
                    .id("aiComponentVersion")
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(self.snapshot.version.clone()))
                    .into_any_element(),
            ));
        }
        if let Some(lbl) = lbl_runs_on {
            grid = grid.child(grid_row(
                dir,
                label_col_w,
                muted,
                lbl,
                false,
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(format!("Bun {}", self.snapshot.runtime)))
                    .into_any_element(),
            ));
        }
        if let Some(lbl) = lbl_libraries {
            grid = grid.child(grid_row(
                dir,
                label_col_w,
                muted,
                lbl,
                false,
                div()
                    .flex_1()
                    .min_w_0()
                    .child(SharedString::from(libraries_text))
                    .into_any_element(),
            ));
        }

        let tone_colour = tone.colour(roles);
        let status_text_colour = match tone {
            Tone::Ok | Tone::Muted => roles.text(),
            Tone::Warn | Tone::Bad => tone_colour,
        };
        let mut status_row = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .flex_1()
            .min_w_0();
        if show_busy {
            status_row = status_row.child(busy_icon(
                colour_to_rgba(icons.normal),
                colour_to_rgba(icons.accent),
            ));
        } else {
            status_row = status_row.child(
                div()
                    .size(px(STATUS_DOT_PX))
                    .rounded(px(STATUS_DOT_PX / 2.0))
                    .flex_shrink_0()
                    .bg(colour_to_rgba(tone_colour)),
            );
        }
        status_row = status_row.child(
            div()
                .id("aiComponentStatus")
                .flex_1()
                .min_w_0()
                .text_color(colour_to_rgba(status_text_colour))
                .child(status_text),
        );
        if self.snapshot.installed && activity_state == ActivityState::Idle {
            status_row = status_row.child(
                Button::new("aiComponentCheck", tr_cx(cx, "options-check-now"))
                    .icon("refresh")
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.request_check(cx);
                    })),
            );
            if error.is_none()
                && !self.snapshot.available.is_empty()
                && self.snapshot.staged.is_empty()
            {
                status_row = status_row.child(
                    Button::new("aiComponentUpdate", tr_cx(cx, "options-update-now"))
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.request_update(cx);
                        })),
                );
            }
        }
        if !self.snapshot.installed && !installing {
            let label = if install_error.is_some() {
                tr_cx(cx, "options-retry")
            } else {
                tr_cx(cx, "options-install")
            };
            status_row =
                status_row.child(Button::new("aiComponentInstall", label).primary().on_click(
                    cx.listener(|this, _, _, cx| {
                        this.request_install(cx);
                    }),
                ));
        }
        let show_cancel = if self.snapshot.installed {
            matches!(activity_state, ActivityState::Downloading { .. })
        } else {
            installing
        };
        if show_cancel {
            status_row = status_row.child(
                Button::new("aiComponentCancel", tr_cx(cx, "options-cancel")).on_click(
                    cx.listener(|this, _, _, cx| {
                        this.cancel_component(cx);
                    }),
                ),
            );
        }
        grid = grid.child(grid_row(
            dir,
            label_col_w,
            muted,
            lbl_status,
            true,
            status_row.into_any_element(),
        ));

        if let Some(note) = note_text {
            grid = grid.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_start()
                    .gap(px(16.0))
                    .w_full()
                    .child(div().w(label_col_w).flex_shrink_0())
                    .child(
                        div()
                            .id("aiComponentNote")
                            .flex_1()
                            .min_w_0()
                            .text_color(muted)
                            .child(note),
                    ),
            );
        }

        root = root.child(grid);

        let entity = cx.entity();
        let auto_update_check = CheckBox::new(
            "setting_ai.autoUpdate",
            tr_cx(cx, "options-update-ai-components-automatically"),
        )
        .checked(!policy_off && auto_update)
        .disabled(policy_off)
        .on_toggle(move |checked, _, cx| {
            entity.update(cx, |this, cx| this.set_auto_update(checked, cx));
        });

        let auto_update_note_text = if policy_off {
            tr_cx(cx, "options-your-administrator-turned-automatic-upda")
        } else if auto_update {
            tr_cx(cx, "options-hikarisub-checks-every-hour-while")
        } else {
            tr_cx(cx, "options-hikarisub-still-checks-every-hour")
        };
        let mut auto_update_note = div()
            .id("aiAutoUpdateNote")
            .w_full()
            .text_size(px(12.0))
            .text_color(muted)
            .child(auto_update_note_text);
        auto_update_note = match dir {
            LayoutDirection::Ltr => auto_update_note.pl(px(24.0)),
            LayoutDirection::Rtl => auto_update_note.pr(px(24.0)),
        };

        root.child(
            div()
                .flex()
                .flex_col()
                .w_full()
                .gap(px(3.0))
                .child(auto_update_check)
                .child(auto_update_note),
        )
    }
}

fn grid_row(
    dir: LayoutDirection,
    label_col_w: Pixels,
    muted: Rgba,
    label: SharedString,
    center: bool,
    value: AnyElement,
) -> AnyElement {
    let mut row = div().flex().flex_row_for(dir).gap(px(16.0)).w_full();
    row = if center {
        row.items_center()
    } else {
        row.items_start()
    };
    row.child(
        div()
            .w(label_col_w)
            .flex_shrink_0()
            .text_color(muted)
            .child(label),
    )
    .child(value)
    .into_any_element()
}

fn measure_label_width(labels: &[&SharedString], window: &Window) -> Pixels {
    let style = window.text_style();
    let font = style.font();
    let font_size = style.font_size.to_pixels(window.rem_size());
    let text_system = window.text_system();
    let mut max_w = 0.0_f32;
    for label in labels {
        let run = [TextRun {
            len: label.len(),
            font: font.clone(),
            color: style.color,
            background_color: None,
            underline: None,
            strikethrough: None,
        }];
        let shaped = text_system.shape_line((*label).clone(), font_size, &run, None);
        max_w = max_w.max(f32::from(shaped.width));
    }
    px(max_w.ceil())
}

fn busy_icon(base: Rgba, accent: Rgba) -> AnyElement {
    div()
        .size(px(ICON_SIZE_PX))
        .flex_shrink_0()
        .with_animation(
            "aiComponentBusy",
            Animation::new(BUSY_ROTATION_DURATION).repeat(),
            move |el, delta| {
                el.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds, _, window, _| {
                            let cx = bounds.origin.x + px(ICON_SIZE_PX / 2.0);
                            let cy = bounds.origin.y + px(ICON_SIZE_PX / 2.0);
                            let r = 6.5_f32;
                            let radii = point(px(r), px(r));
                            let a0 = delta * TAU - FRAC_PI_2;
                            let a1 = a0 + FRAC_PI_2;
                            let p0 = point(cx + px(r * a0.cos()), cy + px(r * a0.sin()));
                            let p1 = point(cx + px(r * a1.cos()), cy + px(r * a1.sin()));

                            let mut rest = PathBuilder::stroke(px(1.0));
                            rest.move_to(p1);
                            rest.arc_to(radii, px(0.0), true, true, p0);
                            if let Ok(path) = rest.build() {
                                window.paint_path(path, base);
                            }

                            let mut arc = PathBuilder::stroke(px(1.0));
                            arc.move_to(p0);
                            arc.arc_to(radii, px(0.0), false, true, p1);
                            if let Ok(path) = arc.build() {
                                window.paint_path(path, accent);
                            }
                        },
                    )
                    .size_full(),
                )
            },
        )
        .into_any_element()
}

fn format_libraries(snapshot: &ComponentSnapshot) -> String {
    let entries = [
        ("Anthropic", snapshot.anthropic.as_str()),
        ("OpenAI", snapshot.openai.as_str()),
        ("Google Gen AI", snapshot.google.as_str()),
    ];
    let mut out = String::new();
    for (name, version) in entries {
        if version.is_empty() {
            continue;
        }
        if !out.is_empty() {
            out.push_str(" · ");
        }
        out.push_str(name);
        out.push(' ');
        out.push_str(version);
    }
    out
}

fn format_tenths_mb(bytes: u64) -> String {
    format!("{:.1}", bytes as f64 / 1_000_000.0)
}

fn failure_text(error: &str, cx: &App) -> SharedString {
    match error {
        "downloadManifest" | "downloadNetwork" => tr_cx(cx, "options-can-t-download-the-ai"),
        "downloadSignature" => tr_cx(cx, "options-couldn-t-check-bad-signature"),
        "downloadDamaged" => tr_cx(cx, "options-downloaded-ai-component-is-damaged"),
        "downloadDisk" => tr_cx(cx, "options-can-t-save-the-ai"),
        _ => tr_cx(cx, "options-test-failed"),
    }
}

fn checked_text(checked_at: SystemTime, cx: &App) -> SharedString {
    let elapsed = SystemTime::now()
        .duration_since(checked_at)
        .unwrap_or_default();
    let minutes = elapsed.as_secs() / 60;
    if minutes < 1 {
        return tr_cx(cx, "options-up-to-date-checked-just");
    }
    if minutes < 60 {
        let mut args = FluentArgs::new();
        args.set("count", minutes as i64);
        return tr_fmt_cx(cx, "options-up-to-date-checked-minute", &args);
    }
    let hours = minutes / 60;
    if hours < 24 {
        let mut args = FluentArgs::new();
        args.set("count", hours as i64);
        return tr_fmt_cx(cx, "options-up-to-date-checked-hour", &args);
    }
    let formatted = format_short_timestamp(checked_at, cx);
    let mut args = FluentArgs::new();
    args.set("arg1", formatted);
    tr_fmt_cx(cx, "options-up-to-date-checked", &args)
}

fn component_status(
    snapshot: &ComponentSnapshot,
    state: ActivityState,
    error: Option<&str>,
    checked_at: Option<SystemTime>,
    install: InstallStatus<'_>,
    cx: &App,
) -> (Tone, SharedString) {
    if !snapshot.installed {
        if install.active {
            let received_mb = format_tenths_mb(install.received);
            let total_mb = format_tenths_mb(install.size);
            let mut args = FluentArgs::new();
            args.set("arg1", received_mb);
            args.set("arg2", total_mb);
            return (
                Tone::Muted,
                tr_fmt_cx(cx, "options-downloading-the-ai-component-of", &args),
            );
        }
        if let Some(code) = install.error {
            return (Tone::Bad, failure_text(code, cx));
        }
        return (Tone::Muted, tr_cx(cx, "options-not-installed"));
    }
    match state {
        ActivityState::Checking => return (Tone::Muted, tr_cx(cx, "options-checking-91c1f303")),
        ActivityState::Downloading { received, total } => {
            let received_mb = format_tenths_mb(received);
            let total_mb = format_tenths_mb(total);
            let mut args = FluentArgs::new();
            args.set("arg1", snapshot.available.as_str());
            args.set("arg2", received_mb);
            args.set("arg3", total_mb);
            return (
                Tone::Muted,
                tr_fmt_cx(cx, "options-downloading-of-mb", &args),
            );
        }
        ActivityState::Idle => {}
    }
    if let Some(code) = error {
        if matches!(code, "downloadNetwork" | "downloadManifest") {
            return (Tone::Bad, tr_cx(cx, "options-couldn-t-check-no-connection"));
        }
        return (Tone::Bad, failure_text(code, cx));
    }
    if !snapshot.staged.is_empty() {
        let mut args = FluentArgs::new();
        args.set("arg1", snapshot.staged.as_str());
        return (
            Tone::Ok,
            tr_fmt_cx(cx, "options-is-ready-starts-once-ai", &args),
        );
    }
    if !snapshot.available.is_empty() {
        let size_mb = format_tenths_mb(snapshot.available_bytes);
        let mut args = FluentArgs::new();
        args.set("arg1", snapshot.available.as_str());
        args.set("arg2", size_mb);
        return (Tone::Warn, tr_fmt_cx(cx, "options-is-available-mb", &args));
    }
    if snapshot.newer_needs_app {
        return (Tone::Ok, tr_cx(cx, "options-newest-this-hikarisub-runs"));
    }
    match checked_at {
        Some(ts) => (Tone::Ok, checked_text(ts, cx)),
        None => (Tone::Ok, tr_cx(cx, "options-installed")),
    }
}

fn component_note(
    snapshot: &ComponentSnapshot,
    state: ActivityState,
    error: Option<&str>,
    checked_at: Option<SystemTime>,
    cx: &App,
) -> Option<SharedString> {
    if !snapshot.installed || state != ActivityState::Idle {
        return None;
    }
    if let Some(code) = error {
        if matches!(code, "downloadNetwork" | "downloadManifest") {
            return Some(match checked_at {
                Some(ts) => {
                    let formatted = format_short_timestamp(ts, cx);
                    let mut args = FluentArgs::new();
                    args.set("arg1", formatted);
                    tr_fmt_cx(cx, "options-last-checked-hikarisub-tries-again", &args)
                }
                None => tr_cx(cx, "options-hikarisub-tries-again-in-an"),
            });
        }
        if code == "downloadSignature" {
            let mut args = FluentArgs::new();
            args.set("arg1", snapshot.version.as_str());
            return Some(tr_fmt_cx(
                cx,
                "options-hikarisub-keeps-and-installs-nothing",
                &args,
            ));
        }
        return None;
    }
    if snapshot.staged.is_empty() && snapshot.available.is_empty() && snapshot.newer_needs_app {
        return Some(tr_cx(cx, "options-update-hikarisub-to-get-newer"));
    }
    None
}

// MUST KILL: the time of day is Qt's ShortFormat only for English (h:mm AP) and 24-hour elsewhere; a shared locale time helper belongs in hikari-shell.
fn format_short_timestamp(time: SystemTime, cx: &App) -> String {
    let locale = cx
        .try_global::<I18nHandle>()
        .map(|h| h.0.read(cx).locale().to_owned())
        .unwrap_or_else(|| "en".to_owned());
    let Ok(local) = jiff::ZonedDateTime::try_from(time) else {
        return String::new();
    };
    let date = local.date();
    let date_part = CalendarDate::new(i32::from(date.year()), date.month() as u8, date.day() as u8)
        .map_or_else(String::new, |date| {
            format_date(date, short_date_pattern(&locale))
        });
    let (hour, minute) = (local.hour(), local.minute());
    let time_part = if locale.starts_with("en") {
        let (h12, suffix) = match hour {
            0 => (12, "AM"),
            1..=11 => (hour, "AM"),
            12 => (12, "PM"),
            _ => (hour - 12, "PM"),
        };
        format!("{h12}:{minute:02}\u{202f}{suffix}")
    } else {
        format!("{hour:02}:{minute:02}")
    };
    format!("{date_part} {time_part}")
}
