use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyElement, App, AppContext as _, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    IntoElement, KeyDownEvent, PathBuilder, Pixels, Render, Rgba, SharedString, Subscription,
    TextAlign, TextRun, WeakEntity, Window, accesskit, canvas, div, fill, point, prelude::*, px,
    size,
};
use hikari_audio_core::{CALIBRATION_BEATS, CALIBRATION_PRACTICE, calibration_beeps};
use hikari_settings::{SettingValue, ids};
use hikari_shell::controls::{
    Button, ControlColours, FooterRole, SpinBox, SpinBoxEvent, add_circle, focus_outline,
    footer_buttons,
};
use hikari_shell::{
    AppDialog, DialogContent, DialogWindowSpec, I18nEntity, LayoutDirection, LocaleChanged,
    LocaleDirectionExt as _, dialog_window_handle, show_dialog_window, take_playback,
};
use hikari_theme::{TypeRole, UiFont, UiFontStyled};

use super::tap::{TapPalette, TapState, render_keycap};
use super::{AudioPanelView, tr_i18n as tr, tr1_i18n as tr1, tr2_i18n as tr2};

const MIN_TAP_LATENCY_MS: i32 = -200;
const MAX_TAP_LATENCY_MS: i32 = 500;
const CALIBRATION_TICK_INTERVAL: Duration = Duration::from_millis(16);
const DIALOG_ID: &str = "tapCalibration";
const NATURAL_WIDTH: f32 = 432.0;
const BEAT_SIZE: f32 = 16.0;
const BEAT_SPACING: f32 = 6.0;
const PLOT_TOTAL_WIDTH: f32 = 320.0;
const PLOT_HEIGHT: f32 = 44.0;
const PLOT_LEFT: f32 = 10.0;
const PLOT_WIDTH: f32 = 300.0;
const PLOT_MAX_MS: f64 = 200.0;
const PLOT_TICKS: [i32; 5] = [0, 50, 100, 150, 200];
const KEYCAP_SENTINEL: &str = "\u{001f}";

fn ms_formatter(i18n: &Entity<I18nEntity>, cx: &App) -> impl Fn(&str) -> String + 'static {
    let formatted = tr1(i18n, "audio-ms", KEYCAP_SENTINEL, cx);
    let (prefix, suffix) = formatted
        .split_once(KEYCAP_SENTINEL)
        .map(|(before, after)| (before.to_owned(), after.to_owned()))
        .unwrap_or_else(|| (String::new(), " ms".to_owned()));
    move |number| format!("{prefix}{number}{suffix}")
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
    dir: LayoutDirection,
    cx: &App,
) -> impl IntoElement {
    let mut row = div().flex().flex_row_for(dir).items_center().gap(px(5.0));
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
                cx,
            ));
        }
    }
    row
}

impl AudioPanelView {
    fn calibration_playback(&self, cx: &App) -> (f64, bool) {
        let Some(play) = self.tap.calibration_play else {
            return (0.0, false);
        };
        let Some(player) = self.player(cx) else {
            return (0.0, false);
        };
        let playing = player.current_play() == Some(play);
        let pos = if playing {
            player.position_ms().unwrap_or(0).max(0) as f64
        } else {
            0.0
        };
        (pos, playing)
    }

    pub fn start_calibration(&mut self, cx: &mut Context<Self>) {
        let Some(player) = self.player(cx) else {
            return;
        };
        take_playback(self.shell, cx);
        if self.tap.state == TapState::Tapping {
            self.tap_stop(cx);
        }
        if self.is_clock_playing() || self.output_play.is_some() {
            self.stop_playback(cx);
        }
        self.tap.calibration_play = None;
        self.tap.calibration_tick = None;
        self.tap.calibration.start();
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
            && let Some(player) = self.player(cx)
            && player.current_play() == Some(play)
        {
            player.stop();
        }
        self.tap.calibration_tick = None;
        self.tap.calibration.stop();
        cx.notify();
    }

    pub fn set_tap_latency(&mut self, ms: i32, cx: &mut Context<Self>) {
        let clamped = ms.clamp(MIN_TAP_LATENCY_MS, MAX_TAP_LATENCY_MS);
        self.audio_settings.tap_latency_ms = clamped;
        self.store_setting(
            ids::AUDIO_TAP_LATENCY,
            SettingValue::Int(i64::from(clamped)),
            cx,
        );
        cx.notify();
    }

    pub fn open_tap_calibration(&mut self, cx: &mut Context<Self>) {
        if let Some(open) = dialog_window_handle(DIALOG_ID, cx) {
            open.raise(cx);
            return;
        }
        self.start_calibration(cx);
        let mut spec = DialogWindowSpec::titled(DIALOG_ID, "audio-calibrate-tap-latency");
        let closed = cx.weak_entity();
        spec.on_reject = Some(Rc::new(move |_, cx| {
            let _ = closed.update(cx, |panel, cx| panel.stop_calibration(cx));
        }));
        let (panel, i18n) = (cx.weak_entity(), self.i18n.clone());
        let latency = self.tap_latency_ms();
        show_dialog_window(
            spec,
            move |window, cx| {
                let (panel, i18n) = (panel.clone(), i18n.clone());
                cx.new(|cx| TapCalibrationWindow::new(panel, i18n, latency, window, cx))
            },
            cx,
        );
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
    _subs: Vec<Subscription>,
}

impl Focusable for TapCalibrationWindow {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl TapCalibrationWindow {
    fn new(
        panel: WeakEntity<AudioPanelView>,
        i18n: Entity<I18nEntity>,
        initial_latency: i32,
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
        let mut subs = vec![cx.subscribe(&latency, |this, _, _: &SpinBoxEvent, _| {
            this.edited = true;
        })];
        if let Some(panel) = panel.upgrade() {
            subs.push(cx.observe(&panel, |_, _, cx| cx.notify()));
            subs.push(cx.observe_release(&panel, |_, _, cx| close_dialog(cx)));
        }
        subs.push(
            cx.subscribe_in(&i18n, window, |this, _, _: &LocaleChanged, win, cx| {
                let label = tr(&this.i18n, "audio-latency", cx);
                let formatter = ms_formatter(&this.i18n, cx);
                this.latency.update(cx, |spin, cx| {
                    spin.set_aria_label(label, cx);
                    spin.set_format(formatter, win, cx);
                });
                cx.notify();
            }),
        );
        Self {
            panel,
            i18n,
            latency,
            edited: false,
            last_disabled: None,
            last_synced_latency: None,
            focus: cx.focus_handle().tab_stop(true),
            _subs: subs,
        }
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.edited = false;
        self.last_synced_latency = None;
        window.focus(&self.focus, cx);
        let _ = self.panel.update(cx, |panel, cx| {
            panel.start_calibration(cx);
        });
    }

    fn apply(&mut self, cx: &mut Context<Self>) {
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
        if let Some(open) = dialog_window_handle(DIALOG_ID, cx) {
            open.accept(cx);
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

        let dir = self.i18n.read(cx).direction();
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
            .flex_row_for(dir)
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

                let tick_font_px = f32::from(
                    UiFont::current(cx).role_size(TypeRole::pixel_factor(0.75, FontWeight::NORMAL)),
                );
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

        let shows_focus = self.focus.is_focused(window) && window.last_input_was_keyboard();
        let outline = shows_focus.then(|| focus_outline(0.0, 0.0, &ControlColours::active(cx)));
        let tap_area = div()
            .id("tap-calibration-tap-area")
            .role(accesskit::Role::Group)
            .aria_label(sentence.replace(KEYCAP_SENTINEL, &space_label))
            .track_focus(&self.focus)
            .on_key_down(cx.listener(Self::on_key_down))
            .relative()
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(render_keycap_sentence(
                        &sentence,
                        space_label,
                        &pal,
                        dir,
                        cx,
                    ))
                    .child(div().w_full().text_color(pal.text).child(beeps_desc)),
            )
            .child(div().flex().flex_row_for(dir).child(beat_row))
            .children(outline);

        div()
            .id("tap-calibration")
            .min_w(px(NATURAL_WIDTH))
            .ui_font(cx)
            .text_color(pal.text)
            .text_align_for(dir)
            .flex()
            .flex_col()
            .gap(px(10.0))
            .child(tap_area)
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .child(
                        div()
                            .type_role(TypeRole::NOTE, cx)
                            .text_color(pal.muted)
                            .child(plot_caption),
                    )
                    .child(
                        div().flex().flex_row_for(dir).child(
                            div()
                                .id("tap-calibration-plot")
                                .flex_shrink_0()
                                .w(px(PLOT_TOTAL_WIDTH))
                                .h(px(PLOT_HEIGHT))
                                .child(plot_canvas),
                        ),
                    ),
            )
            .child(
                div()
                    .w_full()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::BOLD)
                            .child(latency_label),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .w(px(92.0))
                            .child(self.latency.clone()),
                    )
                    .child(
                        div()
                            .id("tap-calibration-result")
                            .flex_1()
                            .min_w_0()
                            .type_role(TypeRole::NOTE, cx)
                            .text_color(pal.muted)
                            .child(result_text),
                    ),
            )
    }
}

impl AppDialog for TapCalibrationWindow {
    fn enter(&mut self, _: &mut Window, cx: &mut Context<Self>) {
        self.apply(cx);
    }
}

impl DialogContent for TapCalibrationWindow {
    fn leading_actions(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let again = Button::new(
            "tap-calibration-again",
            tr(&self.i18n, "audio-start-again", cx),
        );
        vec![
            again
                .icon("refresh")
                .on_click(cx.listener(|this, _, window, cx| this.start(window, cx)))
                .into_any_element(),
        ]
    }

    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let apply = Button::new("tap-calibration-apply", tr(&self.i18n, "audio-apply", cx))
            .primary()
            .on_click(cx.listener(|this, _, _, cx| this.apply(cx)));
        let cancel = Button::new("tap-calibration-cancel", tr(&self.i18n, "audio-cancel", cx))
            .on_click(|_, _, cx| close_dialog(cx));
        footer_buttons(vec![
            (FooterRole::Accept, apply.into_any_element()),
            (FooterRole::Reject, cancel.into_any_element()),
        ])
    }
}

fn close_dialog(cx: &mut App) {
    if let Some(open) = dialog_window_handle(DIALOG_ID, cx) {
        open.reject(cx);
    }
}
