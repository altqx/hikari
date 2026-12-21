use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AbsoluteLength, App, Bounds, Context, DefiniteLength, Entity, FocusHandle, Focusable,
    FontWeight, IntoElement, KeyDownEvent, PathBuilder, Pixels, Render, Rgba, SharedString,
    Subscription, TextAlign, TextRun, TitlebarOptions, WeakEntity, Window, WindowBounds,
    WindowKind, WindowOptions, accesskit, canvas, div, fill, point, prelude::*, px, size,
};
use hikari_audio_core::{
    CALIBRATION_BEATS, CALIBRATION_PRACTICE, TapCalibrationController, calibration_beeps,
};
use hikari_i18n::FluentArgs;
use hikari_settings::{SettingValue, ids};
use hikari_shell::controls::{Button, FooterRole, SpinBox, SpinBoxEvent, footer_order};
use hikari_shell::{I18nEntity, LocaleChanged, SettingsHandle};

use super::tap::{TapPalette, TapState, note_text, render_keycap};
use super::{AudioPanelPlayer, AudioPanelView};

const MIN_TAP_LATENCY_MS: i32 = -200;
const MAX_TAP_LATENCY_MS: i32 = 500;
const CALIBRATION_TICK_INTERVAL: Duration = Duration::from_millis(16);
const WINDOW_WIDTH: f32 = 480.0;
const MIN_WINDOW_WIDTH: f32 = 400.0;
const INITIAL_WINDOW_HEIGHT: f32 = 250.0;
const BEAT_SIZE: f32 = 16.0;
const BEAT_SPACING: f32 = 6.0;
const PLOT_TOTAL_WIDTH: f32 = 320.0;
const PLOT_HEIGHT: f32 = 44.0;
const PLOT_LEFT: f32 = 10.0;
const PLOT_WIDTH: f32 = 300.0;
const PLOT_MAX_MS: f64 = 200.0;
const PLOT_TICKS: [i32; 5] = [0, 50, 100, 150, 200];
const CIRCLE_KAPPA: f32 = 0.552_284_75;
const KEYCAP_SENTINEL: &str = "\u{001f}";

#[derive(Clone)]
struct OpenerText {
    family: SharedString,
    size: AbsoluteLength,
    line_height: DefiniteLength,
}

fn tr(i18n: &Entity<I18nEntity>, id: &str, cx: &App) -> SharedString {
    SharedString::from(i18n.read(cx).get(id).into_owned())
}

fn tr1(i18n: &Entity<I18nEntity>, id: &str, arg1: &str, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    let mut out = String::new();
    if i18n.read(cx).format_into(id, &args, &mut out) {
        SharedString::from(out)
    } else {
        tr(i18n, id, cx)
    }
}

fn tr2(i18n: &Entity<I18nEntity>, id: &str, arg1: &str, arg2: &str, cx: &App) -> SharedString {
    let mut args = FluentArgs::new();
    args.set("arg1", arg1);
    args.set("arg2", arg2);
    let mut out = String::new();
    if i18n.read(cx).format_into(id, &args, &mut out) {
        SharedString::from(out)
    } else {
        tr(i18n, id, cx)
    }
}

fn ms_formatter(i18n: &Entity<I18nEntity>, cx: &App) -> impl Fn(&str) -> String + 'static {
    let formatted = tr1(i18n, "audio-ms", KEYCAP_SENTINEL, cx);
    let (prefix, suffix) = formatted
        .split_once(KEYCAP_SENTINEL)
        .map(|(before, after)| (before.to_owned(), after.to_owned()))
        .unwrap_or_else(|| (String::new(), " ms".to_owned()));
    move |number| format!("{prefix}{number}{suffix}")
}

fn add_circle(builder: &mut PathBuilder, cx: f32, cy: f32, r: f32) {
    let k = r * CIRCLE_KAPPA;
    builder.move_to(point(px(cx + r), px(cy)));
    builder.cubic_bezier_to(
        point(px(cx), px(cy + r)),
        point(px(cx + r), px(cy + k)),
        point(px(cx + k), px(cy + r)),
    );
    builder.cubic_bezier_to(
        point(px(cx - r), px(cy)),
        point(px(cx - k), px(cy + r)),
        point(px(cx - r), px(cy + k)),
    );
    builder.cubic_bezier_to(
        point(px(cx), px(cy - r)),
        point(px(cx - r), px(cy - k)),
        point(px(cx - k), px(cy - r)),
    );
    builder.cubic_bezier_to(
        point(px(cx + r), px(cy)),
        point(px(cx + k), px(cy - r)),
        point(px(cx + r), px(cy - k)),
    );
    builder.close();
}

fn paint_dashed_circle(window: &mut Window, cx: f32, cy: f32, r: f32, line: f32, ink: Rgba) {
    const DASH: f32 = 2.0;
    const GAP: f32 = 2.0;
    let circumference = std::f32::consts::TAU * r;
    let mut builder = PathBuilder::stroke(px(line));
    let mut dist = 0.0_f32;
    while dist < circumference {
        let end = (dist + DASH).min(circumference);
        let a0 = dist / r;
        let a1 = end / r;
        let am = (a0 + a1) * 0.5;
        builder.move_to(point(px(cx + r * a0.cos()), px(cy + r * a0.sin())));
        builder.line_to(point(px(cx + r * am.cos()), px(cy + r * am.sin())));
        builder.line_to(point(px(cx + r * a1.cos()), px(cy + r * a1.sin())));
        dist += DASH + GAP;
    }
    if let Ok(path) = builder.build() {
        window.paint_path(path, ink);
    }
}

fn plot_x(ms: f64) -> f32 {
    PLOT_LEFT + (ms.clamp(0.0, PLOT_MAX_MS) as f32) / (PLOT_MAX_MS as f32) * PLOT_WIDTH
}

fn render_keycap_sentence(
    sentence: &str,
    key_label: SharedString,
    pal: &TapPalette,
    window: &Window,
) -> impl IntoElement {
    let mut row = div().flex().flex_row().items_center().gap(px(5.0));
    let mut parts = sentence.split(KEYCAP_SENTINEL).peekable();
    while let Some(raw) = parts.next() {
        let trimmed = raw.trim();
        if !trimmed.is_empty() {
            row = row.child(
                div()
                    .text_color(pal.text)
                    .child(SharedString::from(trimmed.to_owned())),
            );
        }
        if parts.peek().is_some() {
            row = row.child(render_keycap(
                "tap-calibration-space-key",
                key_label.clone(),
                pal,
                window,
            ));
        }
    }
    row
}

impl AudioPanelView {
    pub fn calibrating(&self) -> bool {
        self.tap.calibration.calibrating()
    }

    pub fn calibration(&self) -> &TapCalibrationController {
        &self.tap.calibration
    }

    fn calibration_playback(&self, cx: &App) -> (f64, bool) {
        let Some(play) = self.tap.calibration_play else {
            return (0.0, false);
        };
        let Some(player) = cx.try_global::<AudioPanelPlayer>() else {
            return (0.0, false);
        };
        let playing = player.0.current_play() == Some(play);
        let pos = if playing {
            player.0.position_ms().unwrap_or(0).max(0) as f64
        } else {
            0.0
        };
        (pos, playing)
    }

    pub fn start_calibration(&mut self, cx: &mut Context<Self>) {
        let Some(player) = cx
            .try_global::<AudioPanelPlayer>()
            .map(|p| Arc::clone(&p.0))
        else {
            return;
        };
        if self.tap.state == TapState::Tapping {
            self.tap_stop(cx);
        }
        if self.is_clock_playing() || self.output_play.is_some() {
            self.stop_playback(cx);
        }
        self.tap.calibration_play = None;
        self.tap.calibration_tick = None;
        self.tap.calibration.start(self.tap_latency_ms());
        let play = player.play_clip(calibration_beeps(), self.playback_volume);
        self.tap.calibration_play = Some(play);
        self.tap.calibration_tick = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(CALIBRATION_TICK_INTERVAL)
                    .await;
                let keep_going = this
                    .update(cx, |panel, cx| {
                        panel.calibration_tick(cx);
                        panel.tap.calibration.calibrating()
                    })
                    .unwrap_or(false);
                if !keep_going {
                    break;
                }
            }
        }));
        cx.notify();
    }

    pub fn calibration_tick(&mut self, cx: &mut Context<Self>) {
        if !self.tap.calibration.calibrating() {
            self.tap.calibration_tick = None;
            return;
        }
        let (pos, playing) = self.calibration_playback(cx);
        let changed = self.tap.calibration.tick(pos, playing);
        if !self.tap.calibration.calibrating() {
            self.stop_calibration(cx);
        } else if changed {
            cx.notify();
        }
    }

    pub fn calibration_press(&mut self, cx: &mut Context<Self>) {
        if !self.tap.calibration.calibrating() {
            return;
        }
        let (pos, playing) = self.calibration_playback(cx);
        if !playing {
            return;
        }
        if self.tap.calibration.press(pos) {
            cx.notify();
        }
    }

    pub fn stop_calibration(&mut self, cx: &mut Context<Self>) {
        if let Some(play) = self.tap.calibration_play.take()
            && let Some(player) = cx.try_global::<AudioPanelPlayer>()
            && player.0.current_play() == Some(play)
        {
            player.0.stop();
        }
        self.tap.calibration_tick = None;
        self.tap.calibration.stop();
        cx.notify();
    }

    pub fn set_tap_latency(&mut self, ms: i32, cx: &mut Context<Self>) {
        let clamped = ms.clamp(MIN_TAP_LATENCY_MS, MAX_TAP_LATENCY_MS);
        self.audio_settings.tap_latency_ms = clamped;
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
            settings.update(cx, |settings, cx| {
                let _ = settings.set(
                    ids::AUDIO_TAP_LATENCY,
                    SettingValue::Int(i64::from(clamped)),
                    cx,
                );
            });
        }
        cx.notify();
    }

    pub fn open_tap_calibration(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let current_latency = self.tap_latency_ms();
        if let Some(handle) = self.tap.calibration_window {
            if handle
                .update(cx, |view, win, cx| {
                    view.reset_for_open(current_latency, win, cx);
                    win.activate_window();
                })
                .is_ok()
            {
                self.start_calibration(cx);
                return;
            }
            self.tap.calibration_window = None;
        }
        if self.tap.calibration_opening {
            return;
        }
        self.tap.calibration_opening = true;

        let opener = window.bounds();
        let win_size = size(px(WINDOW_WIDTH), px(INITIAL_WINDOW_HEIGHT));
        let origin = point(
            opener.origin.x + (opener.size.width - win_size.width) * 0.5,
            opener.origin.y + (opener.size.height - win_size.height) * 0.5,
        );
        let title = tr(&self.i18n, "audio-calibrate-tap-latency", cx);
        let style = window.text_style();
        let opener_text = OpenerText {
            family: style.font_family,
            size: style.font_size,
            line_height: style.line_height,
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::new(origin, win_size))),
            titlebar: Some(TitlebarOptions {
                title: Some(title),
                ..Default::default()
            }),
            focus: true,
            show: true,
            kind: WindowKind::Dialog,
            is_movable: true,
            is_resizable: true,
            is_minimizable: false,
            window_min_size: Some(size(px(MIN_WINDOW_WIDTH), px(120.0))),
            ..Default::default()
        };

        let panel_entity = cx.entity();
        let panel_weak = panel_entity.downgrade();
        let i18n = self.i18n.clone();
        let opening = cx.open_window(options, move |win, cx| {
            let panel_should_close = panel_weak.clone();
            win.on_window_should_close(cx, move |_win, cx| {
                let _ = panel_should_close.update(cx, |panel, cx| {
                    panel.tap.calibration_window = None;
                    panel.stop_calibration(cx);
                });
                true
            });
            let target_window_id = win.window_handle().window_id();
            let panel_closed = panel_weak.clone();
            let closed_sub = cx.on_window_closed(move |cx, closed_id| {
                if closed_id == target_window_id {
                    let _ = panel_closed.update(cx, |panel, cx| {
                        panel.tap.calibration_window = None;
                        panel.stop_calibration(cx);
                    });
                }
            });
            let view = cx.new(|cx| {
                TapCalibrationWindow::new(
                    panel_entity,
                    i18n,
                    current_latency,
                    opener_text,
                    closed_sub,
                    win,
                    cx,
                )
            });
            let focus = view.read(cx).focus_handle(cx);
            win.focus(&focus, cx);
            view
        });

        cx.spawn(async move |panel, cx| {
            let opened = opening.await.ok();
            cx.update(|cx| {
                if let Some(handle) = opened {
                    let _ = handle.update(cx, |view, win, cx| {
                        win.activate_window();
                        let focus = view.focus_handle(cx);
                        win.focus(&focus, cx);
                    });
                }
                let _ = panel.update(cx, |panel, cx| {
                    panel.tap.calibration_opening = false;
                    if let Some(handle) = opened {
                        panel.tap.calibration_window = Some(handle);
                        panel.start_calibration(cx);
                    }
                });
            });
        })
        .detach();
    }
}

pub(crate) struct TapCalibrationWindow {
    panel: WeakEntity<AudioPanelView>,
    i18n: Entity<I18nEntity>,
    latency: Entity<SpinBox>,
    edited: bool,
    last_disabled: Option<bool>,
    last_synced_latency: Option<i32>,
    focus: FocusHandle,
    opener_text: OpenerText,
    _subs: Vec<Subscription>,
}

impl Focusable for TapCalibrationWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TapCalibrationWindow {
    fn new(
        panel: Entity<AudioPanelView>,
        i18n: Entity<I18nEntity>,
        initial_latency: i32,
        opener_text: OpenerText,
        closed_sub: Subscription,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let latency_label = tr(&i18n, "audio-latency", cx);
        let formatter = ms_formatter(&i18n, cx);
        let latency = cx.new(|cx| {
            let mut spin = SpinBox::new(
                i64::from(initial_latency),
                i64::from(MIN_TAP_LATENCY_MS),
                i64::from(MAX_TAP_LATENCY_MS),
                window,
                cx,
            );
            spin.set_format(formatter, window, cx);
            spin.set_aria_label(latency_label, cx);
            spin
        });
        let panel_obs = cx.observe(&panel, |_this, _panel, cx| cx.notify());
        let spin_sub = cx.subscribe(&latency, |this, _, _: &SpinBoxEvent, _cx| {
            this.edited = true;
        });
        let i18n_sub = cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, win, cx| {
            let title = tr(&this.i18n, "audio-calibrate-tap-latency", cx);
            win.set_window_title(&title);
            let label = tr(&this.i18n, "audio-latency", cx);
            let formatter = ms_formatter(&this.i18n, cx);
            this.latency.update(cx, |spin, cx| {
                spin.set_aria_label(label, cx);
                spin.set_format(formatter, win, cx);
            });
            cx.notify();
        });
        Self {
            panel: panel.downgrade(),
            i18n,
            latency,
            edited: false,
            last_disabled: None,
            last_synced_latency: None,
            focus: cx.focus_handle(),
            opener_text,
            _subs: vec![closed_sub, panel_obs, spin_sub, i18n_sub],
        }
    }

    fn reset_for_open(
        &mut self,
        current_latency_ms: i32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.edited = false;
        self.last_synced_latency = None;
        self.latency.update(cx, |spin, cx| {
            spin.set_value_quiet(i64::from(current_latency_ms), window, cx);
        });
        window.focus(&self.focus, cx);
        cx.notify();
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edited = false;
        self.last_synced_latency = None;
        window.focus(&self.focus, cx);
        let _ = self.panel.update(cx, |panel, cx| {
            panel.start_calibration(cx);
        });
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let typed = self
            .latency
            .read(cx)
            .typed_value(cx)
            .unwrap_or(0)
            .clamp(i64::from(MIN_TAP_LATENCY_MS), i64::from(MAX_TAP_LATENCY_MS))
            as i32;
        let _ = self.panel.update(cx, |panel, cx| {
            panel.stop_calibration(cx);
            panel.set_tap_latency(typed, cx);
        });
        self.close(window, cx);
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let _ = self.panel.update(cx, |panel, cx| {
            panel.tap.calibration_window = None;
            panel.stop_calibration(cx);
        });
        window.remove_window();
    }

    fn on_capture_key_down(
        &mut self,
        event: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if event.keystroke.modifiers.modified() {
            return;
        }
        match event.keystroke.key.to_ascii_lowercase().as_str() {
            "escape" => {
                self.close(window, cx);
                cx.stop_propagation();
            }
            "enter" | "return" => {
                self.apply(window, cx);
                cx.stop_propagation();
            }
            _ => {}
        }
    }

    fn on_key_down(&mut self, event: &KeyDownEvent, _window: &mut Window, cx: &mut Context<Self>) {
        let m = event.keystroke.modifiers;
        if m.control || m.alt || m.platform {
            return;
        }
        if matches!(
            event.keystroke.key.to_ascii_lowercase().as_str(),
            "space" | " "
        ) {
            if !event.is_held {
                let _ = self.panel.update(cx, |panel, cx| {
                    panel.calibration_press(cx);
                });
            }
            cx.stop_propagation();
        }
    }
}

impl Render for TapCalibrationWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (calibrating, beat, cal, delays) = self
            .panel
            .upgrade()
            .map(|p| {
                let p = p.read(cx);
                (
                    p.tap.calibration.calibrating(),
                    p.tap.calibration.beat(),
                    p.tap.calibration.calibration(),
                    p.tap.calibration.delays_ms(),
                )
            })
            .unwrap_or_default();

        if self.last_disabled != Some(calibrating) {
            self.last_disabled = Some(calibrating);
            self.latency
                .update(cx, |spin, cx| spin.set_disabled(calibrating, cx));
        }
        if cal.enough && !self.edited && self.last_synced_latency != Some(cal.latency_ms) {
            self.last_synced_latency = Some(cal.latency_ms);
            self.latency.update(cx, |spin, cx| {
                spin.set_value_quiet(i64::from(cal.latency_ms), window, cx);
            });
        }

        let pal = TapPalette::from_app(cx);
        let sentence = tr1(&self.i18n, "audio-press-on-each-beep", KEYCAP_SENTINEL, cx);
        let space_label = tr(&self.i18n, "audio-space", cx);
        let beeps_desc = tr(&self.i18n, "audio-16-beeps-at-100-bpm", cx);
        let beats_a11y = tr1(&self.i18n, "audio-of-16-beeps", &beat.to_string(), cx);
        let plot_caption = tr(&self.i18n, "audio-your-presses-in-ms-after", cx);
        let latency_label = tr(&self.i18n, "audio-latency", cx);
        let result_ftl = if calibrating {
            "audio-spread-ms-of-12-counted-5f97acab"
        } else {
            "audio-spread-ms-of-12-counted-6232e590"
        };
        let result_text = tr2(
            &self.i18n,
            result_ftl,
            &cal.spread_ms.to_string(),
            &cal.counted.to_string(),
            cx,
        );

        let mut beat_row = div()
            .id("tap-calibration-beats")
            .role(accesskit::Role::ProgressIndicator)
            .aria_label(beats_a11y)
            .flex()
            .flex_row()
            .items_center()
            .gap(px(BEAT_SPACING));

        for index in 0..CALIBRATION_BEATS {
            let heard = index < beat;
            let coming = calibrating && index == beat;
            let ink = if heard || coming {
                pal.accent
            } else {
                pal.control
            };
            let dashed = index < CALIBRATION_PRACTICE && !coming && !heard;
            let line = if coming { 3.0_f32 } else { 1.0_f32 };
            let radius = BEAT_SIZE * 0.5 - line * 0.5;
            let beat_canvas = canvas(
                |_, _, _| {},
                move |bounds: Bounds<Pixels>, (), window, _cx| {
                    let cx_px = f32::from(bounds.origin.x) + BEAT_SIZE * 0.5;
                    let cy_px = f32::from(bounds.origin.y) + BEAT_SIZE * 0.5;
                    if heard {
                        let mut builder = PathBuilder::fill();
                        add_circle(&mut builder, cx_px, cy_px, radius);
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, ink);
                        }
                    } else if dashed {
                        paint_dashed_circle(window, cx_px, cy_px, radius, line, ink);
                    } else {
                        let mut builder = PathBuilder::stroke(px(line));
                        add_circle(&mut builder, cx_px, cy_px, radius);
                        if let Ok(path) = builder.build() {
                            window.paint_path(path, ink);
                        }
                    }
                },
            )
            .size_full();

            beat_row = beat_row.child(
                div()
                    .id(("tap-calibration-beat", index as usize))
                    .flex_shrink_0()
                    .w(px(BEAT_SIZE))
                    .h(px(BEAT_SIZE))
                    .child(beat_canvas),
            );
        }

        let plot_line_colour = pal.line;
        let plot_muted_colour = pal.muted;
        let plot_accent_colour = pal.accent;
        let plot_text_colour = pal.text;
        let plot_median = cal.latency_ms;
        let plot_counted = cal.counted > 0;
        let plot_canvas = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, (), window, cx| {
                let origin = bounds.origin;
                let ox = f32::from(origin.x);
                let oy = f32::from(origin.y);

                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(PLOT_LEFT), origin.y + px(30.0)),
                        size(px(PLOT_WIDTH), px(1.0)),
                    ),
                    plot_line_colour,
                ));

                let tick_font_px = (f32::from(window.rem_size()) * 0.75).round();
                let font = window.text_style().font();
                let resolved = window.text_system().resolve_font(&font);
                let ascent = f32::from(window.text_system().ascent(resolved, px(tick_font_px)));
                let descent =
                    f32::from(window.text_system().descent(resolved, px(tick_font_px))).abs();
                let line_height = px((ascent + descent).max(tick_font_px));

                for v in PLOT_TICKS {
                    let x = plot_x(f64::from(v));
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x + px(x.round()), origin.y + px(30.0)),
                            size(px(1.0), px(4.0)),
                        ),
                        plot_muted_colour,
                    ));
                    let label = SharedString::from(v.to_string());
                    let shaped = window.text_system().shape_line(
                        label.clone(),
                        px(tick_font_px),
                        &[TextRun {
                            len: label.len(),
                            font: font.clone(),
                            color: plot_muted_colour.into(),
                            ..Default::default()
                        }],
                        None,
                    );
                    let at = point(
                        origin.x + px(x) - shaped.width * 0.5,
                        origin.y + px(43.0 - ascent),
                    );
                    let _ = shaped.paint(at, line_height, TextAlign::Left, None, window, cx);
                }

                if !delays.is_empty() {
                    let mut dots = PathBuilder::fill();
                    for (i, &delay) in delays.iter().enumerate() {
                        add_circle(
                            &mut dots,
                            ox + plot_x(delay),
                            oy + 12.0 + (i % 3) as f32 * 5.0,
                            3.0,
                        );
                    }
                    if let Ok(path) = dots.build() {
                        window.paint_path(path, plot_accent_colour);
                    }
                }

                if plot_counted {
                    let mx = plot_x(f64::from(plot_median));
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x + px(mx - 0.75), origin.y + px(4.0)),
                            size(px(1.5), px(26.0)),
                        ),
                        plot_text_colour,
                    ));
                }
            },
        )
        .size_full();

        let again_btn = Button::new(
            "tap-calibration-again",
            tr(&self.i18n, "audio-start-again", cx),
        )
        .icon("refresh")
        .no_focus()
        .on_click(cx.listener(|this, _, window, cx| {
            this.start(window, cx);
        }));

        let cancel_btn = Button::new("tap-calibration-cancel", tr(&self.i18n, "audio-cancel", cx))
            .no_focus()
            .on_click(cx.listener(|this, _, window, cx| {
                this.close(window, cx);
            }))
            .into_any_element();
        let apply_btn = Button::new("tap-calibration-apply", tr(&self.i18n, "audio-apply", cx))
            .primary()
            .no_focus()
            .on_click(cx.listener(|this, _, window, cx| {
                this.apply(window, cx);
            }))
            .into_any_element();
        let mut footer_slots = [Some(cancel_btn), Some(apply_btn)];
        let roles = [FooterRole::Reject, FooterRole::Accept];
        let mut footer = div().flex().flex_row().items_center().gap(px(8.0));
        for idx in footer_order(&roles) {
            if let Some(btn) = footer_slots[idx].take() {
                footer = footer.child(btn);
            }
        }

        let fit = canvas(
            move |bounds, window, _| {
                let viewport = window.viewport_size();
                if bounds.size.height > px(0.0)
                    && (bounds.size.height - viewport.height).abs() >= px(1.0)
                {
                    window.resize(size(viewport.width, bounds.size.height));
                }
            },
            |_, _, _, _| {},
        )
        .absolute()
        .inset_0();

        div()
            .id("tap-calibration-window")
            .track_focus(&self.focus)
            .size_full()
            .bg(pal.panel)
            .font_family(self.opener_text.family.clone())
            .text_size(self.opener_text.size)
            .line_height(self.opener_text.line_height)
            .text_color(pal.text)
            .capture_key_down(cx.listener(Self::on_capture_key_down))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(
                div()
                    .relative()
                    .w_full()
                    .flex_none()
                    .p(px(18.0))
                    .flex()
                    .flex_col()
                    .gap(px(10.0))
                    .child(fit)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(render_keycap_sentence(&sentence, space_label, &pal, window))
                            .child(div().w_full().text_color(pal.text).child(beeps_desc)),
                    )
                    .child(beat_row)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.0))
                            .child(
                                note_text(div().text_color(pal.muted), window).child(plot_caption),
                            )
                            .child(
                                div()
                                    .id("tap-calibration-plot")
                                    .flex_shrink_0()
                                    .w(px(PLOT_TOTAL_WIDTH))
                                    .h(px(PLOT_HEIGHT))
                                    .child(plot_canvas),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .font_weight(FontWeight::BOLD)
                                    .text_color(pal.text)
                                    .child(latency_label),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .w(px(92.0))
                                    .child(self.latency.clone()),
                            )
                            .child(
                                note_text(
                                    div()
                                        .id("tap-calibration-result")
                                        .flex_1()
                                        .min_w_0()
                                        .text_color(pal.muted),
                                    window,
                                )
                                .child(result_text),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .mt(px(6.0))
                            .flex()
                            .flex_row()
                            .items_center()
                            .gap(px(8.0))
                            .child(again_btn)
                            .child(div().flex_1())
                            .child(footer),
                    ),
            )
    }
}
