use std::sync::Arc;
use std::time::Duration;

use gpui::{
    App, AppContext as _, Bounds, Context, FocusHandle, Focusable, IntoElement, KeyDownEvent,
    Render, SharedString, Task, TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions,
    canvas, div, fill, point, prelude::*, px, size,
};
use hikari_audio_core::{
    AudioBoxPlayer, CALIBRATION_BEEP_RATE, DisplayAudio, TapCalibrationController,
    calibration_beeps,
};
use hikari_audio_output::CpalOutput;
use hikari_i18n::FluentValue;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{IntMargins, IntRect, IntSize, SettingsHandle, centred_dialog_rect};
use hikari_theme::ThemeMetrics;

use super::kit::{Palette, push_button, tr, tr_args};

const LATENCY_RANGE: (i32, i32) = (-200, 500);
const PLOT_LEFT: f32 = 10.0;
const PLOT_WIDTH: f32 = 300.0;

fn saved_latency(cx: &App) -> i32 {
    cx.try_global::<SettingsHandle>()
        .map(|s| s.0.read(cx).integer(ids::AUDIO_TAP_LATENCY, WindowId(0)))
        .and_then(|v| i32::try_from(v).ok())
        .unwrap_or(0)
}

fn plot_x(ms: f64) -> f32 {
    PLOT_LEFT + (ms.clamp(0.0, 200.0) / 200.0) as f32 * PLOT_WIDTH
}

pub(crate) struct TapCalibrationWindow {
    focus: FocusHandle,
    ctrl: TapCalibrationController,
    player: AudioBoxPlayer,
    beeps: Arc<DisplayAudio>,
    latency: i32,
    latency_text: Option<String>,
    edited: bool,
    _ticker: Option<Task<()>>,
}

impl Focusable for TapCalibrationWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TapCalibrationWindow {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let beeps = calibration_beeps();
        let source = Arc::clone(&beeps);
        let player = AudioBoxPlayer::new(CpalOutput::default(), move || Some(Arc::clone(&source)));
        let entity = cx.entity().downgrade();
        window.on_window_should_close(cx, move |_, cx| {
            if let Some(this) = entity.upgrade() {
                this.update(cx, |this, _| this.stop());
            }
            true
        });
        let mut this = Self {
            focus: cx.focus_handle(),
            ctrl: TapCalibrationController::new(),
            player,
            beeps,
            latency: saved_latency(cx),
            latency_text: None,
            edited: false,
            _ticker: None,
        };
        this.start(cx);
        this
    }

    fn position_ms(&self) -> f64 {
        self.player.position() as f64 * 1000.0 / f64::from(CALIBRATION_BEEP_RATE)
    }

    fn start(&mut self, cx: &mut Context<Self>) {
        self.edited = false;
        self.latency_text = None;
        self.ctrl.start(self.latency);
        self.player.play_clip(Some(Arc::clone(&self.beeps)));
        self._ticker = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
                let going = this.update(cx, |this, cx| this.tick(cx)).unwrap_or(false);
                if !going {
                    break;
                }
            }
        }));
        cx.notify();
    }

    fn tick(&mut self, cx: &mut Context<Self>) -> bool {
        let changed = self.ctrl.tick(self.position_ms(), self.player.playing());
        if changed {
            if !self.ctrl.calibrating() {
                self.player.stop();
            }
            cx.notify();
        }
        self.ctrl.calibrating()
    }

    fn stop(&mut self) {
        self.ctrl.stop();
        self.player.stop();
        self._ticker = None;
    }

    fn press(&mut self, cx: &mut Context<Self>) {
        if self.ctrl.press(self.position_ms()) {
            let calibration = self.ctrl.calibration();
            if calibration.enough && !self.edited {
                self.latency = calibration.latency_ms;
            }
            cx.notify();
        }
    }

    fn typed_latency(&self) -> i32 {
        let text = self.latency_text.as_deref();
        let value = text.map_or(self.latency, |t| {
            let digits: String = t
                .trim()
                .chars()
                .enumerate()
                .take_while(|(ix, c)| c.is_ascii_digit() || (*ix == 0 && *c == '-'))
                .map(|(_, c)| c)
                .collect();
            digits.parse().unwrap_or(0)
        });
        value.clamp(LATENCY_RANGE.0, LATENCY_RANGE.1)
    }

    fn apply(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop();
        let latency = self.typed_latency();
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(
                    ids::AUDIO_TAP_LATENCY,
                    SettingValue::Int(i64::from(latency)),
                    cx,
                );
            });
        }
        window.remove_window();
    }

    fn close(&mut self, window: &mut Window) {
        self.stop();
        window.remove_window();
    }

    fn step(&mut self, dir: i32, cx: &mut Context<Self>) {
        if self.ctrl.calibrating() {
            return;
        }
        self.latency = (self.typed_latency() + dir).clamp(LATENCY_RANGE.0, LATENCY_RANGE.1);
        self.latency_text = None;
        self.edited = true;
        self.ctrl.set_manual_latency(self.latency);
        cx.notify();
    }

    fn on_key(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        match key {
            "space" => {
                if !ev.is_held {
                    self.press(cx);
                }
            }
            "escape" => self.close(window),
            "enter" => self.apply(window, cx),
            "up" => self.step(1, cx),
            "down" => self.step(-1, cx),
            "backspace" if !self.ctrl.calibrating() => {
                let mut text = self
                    .latency_text
                    .clone()
                    .unwrap_or_else(|| self.latency.to_string());
                text.pop();
                self.latency_text = Some(text);
                self.edited = true;
                cx.notify();
            }
            _ => {
                if !self.ctrl.calibrating()
                    && let Some(ch) = ev.keystroke.key_char.as_deref()
                    && ch.chars().all(|c| c.is_ascii_digit() || c == '-')
                    && !ch.is_empty()
                {
                    let mut text = self.latency_text.clone().unwrap_or_default();
                    text.push_str(ch);
                    self.latency_text = Some(text);
                    self.edited = true;
                    cx.notify();
                }
            }
        }
    }

    fn beats(&self, p: &Palette) -> gpui::Div {
        let beat = self.ctrl.beat();
        let calibrating = self.ctrl.calibrating();
        let mut row = div().flex().flex_row().gap(px(6.0));
        for ix in 0..16 {
            let heard = ix < beat;
            let coming = calibrating && ix == beat;
            let ink = if heard || coming { p.accent } else { p.control };
            let mut dot = div().w(px(16.0)).h(px(16.0)).rounded(px(8.0));
            dot = if heard {
                dot.bg(ink)
            } else if coming {
                dot.border_2().border_color(ink)
            } else {
                let ring = dot.border_1().border_color(ink);
                if ix < 4 { ring.border_dashed() } else { ring }
            };
            row = row.child(dot);
        }
        row
    }

    fn plot(&self, p: &Palette) -> gpui::Div {
        let delays = self.ctrl.delays_ms();
        let calibration = self.ctrl.calibration();
        let median = calibration.counted > 0;
        let latency = f64::from(self.latency);
        let (line, muted, accent, text) = (p.line, p.muted, p.accent, p.text);
        let mut plot = div().relative().w(px(320.0)).h(px(44.0)).child(
            canvas(
                |_, _, _| {},
                move |bounds: Bounds<gpui::Pixels>, _, window, _| {
                    let o = bounds.origin;
                    window.paint_quad(fill(
                        Bounds::new(
                            point(o.x + px(PLOT_LEFT), o.y + px(30.0)),
                            size(px(PLOT_WIDTH), px(1.0)),
                        ),
                        line,
                    ));
                    for v in [0.0, 50.0, 100.0, 150.0, 200.0] {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(o.x + px(plot_x(v).round()), o.y + px(30.0)),
                                size(px(1.0), px(4.0)),
                            ),
                            muted,
                        ));
                    }
                    for (ix, d) in delays.iter().enumerate() {
                        let cy = 12.0 + (ix % 3) as f32 * 5.0;
                        window.paint_quad(
                            fill(
                                Bounds::new(
                                    point(o.x + px(plot_x(*d) - 3.0), o.y + px(cy - 3.0)),
                                    size(px(6.0), px(6.0)),
                                ),
                                accent,
                            )
                            .corner_radii(gpui::Corners::all(px(3.0))),
                        );
                    }
                    if median {
                        window.paint_quad(fill(
                            Bounds::new(
                                point(o.x + px(plot_x(latency) - 0.75), o.y + px(4.0)),
                                size(px(1.5), px(26.0)),
                            ),
                            text,
                        ));
                    }
                },
            )
            .absolute()
            .size_full(),
        );
        for v in [0, 50, 100, 150, 200] {
            plot = plot.child(
                div()
                    .absolute()
                    .top(px(34.0))
                    .left(px(plot_x(f64::from(v)) - 15.0))
                    .w(px(30.0))
                    .flex()
                    .justify_center()
                    .text_size(px(9.0))
                    .text_color(p.muted)
                    .child(SharedString::from(v.to_string())),
            );
        }
        plot
    }
}

impl Render for TapCalibrationWindow {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let small = px(11.0);
        let marker = "\u{1}";
        let sentence = tr_args(
            cx,
            "audio-press-on-each-beep",
            &[("arg1", FluentValue::from(marker))],
        );
        let (before, after) = sentence
            .split_once(marker)
            .unwrap_or((sentence.as_str(), ""));
        let keycap = div()
            .px(px(5.0))
            .rounded(px(3.0))
            .border_1()
            .border_color(p.control)
            .bg(p.raised)
            .text_size(small)
            .child(tr(cx, "audio-space"));
        let instructions = div()
            .flex()
            .flex_col()
            .gap(px(2.0))
            .child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(5.0))
                    .child(SharedString::from(before.trim_end().to_owned()))
                    .child(keycap)
                    .child(SharedString::from(after.trim_start().to_owned())),
            )
            .child(tr(cx, "audio-16-beeps-at-100-bpm"));
        let calibration = self.ctrl.calibration();
        let result_id = if self.ctrl.calibrating() {
            "audio-spread-ms-of-12-counted-5f97acab"
        } else {
            "audio-spread-ms-of-12-counted-6232e590"
        };
        let result = tr_args(
            cx,
            result_id,
            &[
                ("arg1", FluentValue::from(calibration.spread_ms)),
                ("arg2", FluentValue::from(calibration.counted)),
            ],
        );
        let enabled = !self.ctrl.calibrating();
        let latency_text = match &self.latency_text {
            Some(t) => t.clone(),
            None => tr_args(cx, "audio-ms", &[("arg1", FluentValue::from(self.latency))]),
        };
        let arrow_colour = if enabled { p.text } else { p.disabled };
        let step = |dir: i32, ix: usize, cx: &mut Context<Self>| {
            div()
                .id(("tap-latency-step", ix))
                .w_full()
                .flex_1()
                .flex()
                .items_center()
                .justify_center()
                .when(enabled, |d| d.cursor_pointer())
                .child(super::kit::chevron_pointing(arrow_colour, dir > 0))
                .on_click(cx.listener(move |this, _, _, cx| this.step(dir, cx)))
        };
        let spin = div()
            .h(px(24.0))
            .w(px(104.0))
            .flex()
            .flex_row()
            .items_center()
            .rounded(px(ThemeMetrics::RADIUS))
            .border_1()
            .border_color(if enabled { p.control } else { p.line })
            .bg(p.field)
            .text_color(if enabled { p.text } else { p.disabled })
            .child(
                div()
                    .flex_1()
                    .px(px(6.0))
                    .flex()
                    .justify_center()
                    .child(SharedString::from(latency_text)),
            )
            .child(
                div()
                    .w(px(16.0))
                    .h_full()
                    .flex()
                    .flex_col()
                    .child(step(1, 1, cx))
                    .child(step(-1, 0, cx)),
            );
        let latency_row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(
                div()
                    .font_weight(gpui::FontWeight::BOLD)
                    .child(tr(cx, "audio-latency")),
            )
            .child(spin)
            .child(
                div()
                    .flex_1()
                    .text_color(p.muted)
                    .text_size(small)
                    .child(SharedString::from(result)),
            );
        let again = div()
            .id("tap-calibration-again")
            .h(px(28.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .gap(px(6.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .cursor_pointer()
            .hover(|s| s.bg(p.hover))
            .child(div().text_color(p.muted).child("↻"))
            .child(tr(cx, "audio-start-again"))
            .on_click(cx.listener(|this, _, _, cx| this.start(cx)));
        let cancel = push_button(
            "tap-calibration-cancel",
            tr(cx, "audio-cancel"),
            false,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, window, _| this.close(window)));
        let apply = push_button(
            "tap-calibration-apply",
            tr(cx, "audio-apply"),
            true,
            true,
            &p,
        )
        .on_click(cx.listener(|this, _, window, cx| this.apply(window, cx)));
        div()
            .size_full()
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key))
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(13.0))
            .p(px(18.0))
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(instructions)
            .child(self.beats(&p))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .text_color(p.muted)
                            .text_size(small)
                            .child(tr(cx, "audio-your-presses-in-ms-after")),
                    )
                    .child(self.plot(&p)),
            )
            .child(latency_row)
            .child(
                div()
                    .mt(px(6.0))
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(8.0))
                    .child(again)
                    .child(div().flex_1())
                    .child(cancel)
                    .child(apply),
            )
    }
}

fn int_rect(bounds: Bounds<gpui::Pixels>) -> IntRect {
    IntRect::new(
        f32::from(bounds.origin.x).round() as i32,
        f32::from(bounds.origin.y).round() as i32,
        f32::from(bounds.size.width).round() as i32,
        f32::from(bounds.size.height).round() as i32,
    )
}

pub(crate) fn open_tap_calibration(window: &mut Window, cx: &mut App) -> bool {
    let title = tr(cx, "audio-calibrate-tap-latency");
    let opener = int_rect(window.bounds());
    let area = window
        .display(cx)
        .map_or(opener, |display| int_rect(display.visible_bounds()));
    let rect = centred_dialog_rect(opener, IntSize::new(480, 290), area, IntMargins::default());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::new(
            point(px(rect.x as f32), px(rect.y as f32)),
            size(px(rect.width as f32), px(rect.height as f32)),
        ))),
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
        window_min_size: Some(size(px(400.0), px(290.0))),
        ..Default::default()
    };
    cx.open_window(options, |window, cx| {
        let view = cx.new(|cx| TapCalibrationWindow::new(window, cx));
        let focus = view.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        view
    })
    .detach();
    true
}
