use std::collections::BTreeSet;
use std::time::Instant;

use gpui::{
    App, Bounds, ClickEvent, ContentMask, Context, Div, FontWeight, IntoElement, KeyDownEvent,
    KeyUpEvent, PathBuilder, Pixels, Rgba, SharedString, Stateful, Subscription, Task, Window,
    WindowHandle, canvas, div, point, prelude::*, px, rgba, size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_audio_core::{
    AudioCommitRequest, KaraokeTap, KaraokeTapMode, ONSET_SNAP_WINDOW_MS, TapCalibrationController,
    TapEvent, TapSyllableState, commit_audio_times, legacy_key_from_position, legacy_play_range,
    snap_to_onset, tap_song_ms,
};
use hikari_document::{LineId, Selection};
use hikari_i18n::FluentArgs;
use hikari_settings::ids;
use hikari_shell::{TapTimingOn, active_theme, shown_session};
use hikari_theme::{Colour, ThemeRole, TypeRole, UiFont, UiFontStyled};

use super::tap_calibration::TapCalibrationWindow;
use super::{AudioPanelView, PlayedBy, TIMELINE_HEIGHT, karaoke_source};
use crate::buttons;

const TAP_BAR_HEIGHT: f32 = 30.0;
const TAP_LANE_HEIGHT: f32 = 22.0;
const TAP_SPACE_KEY: i32 = 32;
const GAP_HATCH_MIN_WIDTH: f32 = 2.0;
const GAP_HATCH_STEP: f32 = 6.0;
const GAP_HATCH_STROKE: f32 = 1.5;

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TapState {
    #[default]
    Off,
    Ready,
    Tapping,
    Stopped,
}

#[derive(Default)]
pub(crate) struct TapUi {
    pub(super) state: TapState,
    message: SharedString,
    // MUST KILL: tap_playing is a hidden argument to play_range letting tap plays through while tapping
    tap_playing: bool,
    // MUST KILL: tap_advancing is a hidden argument telling begin_tap_line its own commit moved to the next Line
    tap_advancing: bool,
    focus_requested: bool,
    focus_out_sub: Option<Subscription>,
    was_playing: bool,
    play_end_ms: Option<i32>,
    pub(super) calibration: TapCalibrationController,
    pub(super) calibration_play: Option<u64>,
    pub(super) calibration_tick: Option<Task<()>>,
    pub(super) calibration_window: Option<WindowHandle<TapCalibrationWindow>>,
    pub(super) calibration_opening: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TapLaneSpan {
    pub x1: f32,
    pub x2: f32,
    pub text: String,
    pub held: bool,
}

#[derive(Clone, Copy)]
pub(super) struct TapPalette {
    pub(super) panel: Rgba,
    pub(super) line: Rgba,
    pub(super) text: Rgba,
    pub(super) muted: Rgba,
    pub(super) raised: Rgba,
    pub(super) field: Rgba,
    pub(super) control: Rgba,
    pub(super) select: Rgba,
    pub(super) accent: Rgba,
    pub(super) on_accent: Rgba,
    pub(super) danger: Rgba,
    pub(super) text_colour: Colour,
    pub(super) accent_colour: Colour,
    pub(super) on_accent_colour: Colour,
    pub(super) dark: bool,
    pub(super) high_contrast: bool,
}

impl TapPalette {
    pub(super) fn from_app(cx: &App) -> Self {
        let theme = active_theme(cx);
        let roles = theme.roles;
        Self {
            panel: roles.get(ThemeRole::Panel).to_gpui_rgba(),
            line: roles.get(ThemeRole::Line).to_gpui_rgba(),
            text: roles.get(ThemeRole::Text).to_gpui_rgba(),
            muted: roles.get(ThemeRole::Muted).to_gpui_rgba(),
            raised: roles.get(ThemeRole::Raised).to_gpui_rgba(),
            field: roles.get(ThemeRole::Field).to_gpui_rgba(),
            control: roles.get(ThemeRole::Control).to_gpui_rgba(),
            select: roles.get(ThemeRole::Select).to_gpui_rgba(),
            accent: roles.get(ThemeRole::Accent).to_gpui_rgba(),
            on_accent: roles.get(ThemeRole::OnAccent).to_gpui_rgba(),
            danger: roles.get(ThemeRole::Danger).to_gpui_rgba(),
            text_colour: roles.get(ThemeRole::Text),
            accent_colour: roles.get(ThemeRole::Accent),
            on_accent_colour: roles.get(ThemeRole::OnAccent),
            dark: theme.theme_type.is_dark(),
            high_contrast: theme.theme_type.is_high_contrast(),
        }
    }
}

const KEY_TEXT: TypeRole = TypeRole::pixel_factor(0.8, FontWeight::NORMAL);

fn darker(colour: Colour, factor: f32) -> Rgba {
    let scale = 1.0 / factor;
    Colour::from_rgba(
        (f32::from(colour.r()) * scale).round().clamp(0.0, 255.0) as u8,
        (f32::from(colour.g()) * scale).round().clamp(0.0, 255.0) as u8,
        (f32::from(colour.b()) * scale).round().clamp(0.0, 255.0) as u8,
        colour.a(),
    )
    .to_gpui_rgba()
}

fn visible_text_str(text: &str) -> String {
    let mut stripped = String::with_capacity(text.len());
    let mut in_block = false;
    let last_close = text.rfind('}');
    for (at, ch) in text.char_indices() {
        if ch == '{' && last_close.is_some_and(|close| at < close) {
            in_block = true;
        } else if ch == '}' && in_block {
            in_block = false;
        } else if !in_block {
            stripped.push(ch);
        }
    }
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn visible_text(text: &[u16]) -> String {
    visible_text_str(&String::from_utf16_lossy(text))
}

fn visible_text_utf8(bytes: &[u8]) -> String {
    visible_text_str(&String::from_utf8_lossy(bytes))
}

pub(super) fn render_keycap(
    id: &'static str,
    key: SharedString,
    pal: &TapPalette,
    cx: &App,
) -> Div {
    let min_size = f32::from(
        UiFont::current(cx).role_line_height(TypeRole::pixel_factor(0.8, FontWeight::BOLD)),
    ) + 3.0;
    div()
        .relative()
        .flex_shrink_0()
        .min_w(px(min_size))
        .px(px(4.0))
        .pt(px(1.0))
        .pb(px(3.0))
        .rounded(px(3.0))
        .bg(pal.raised)
        .border_1()
        .border_color(pal.control)
        .overflow_hidden()
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .absolute()
                .left_0()
                .right_0()
                .bottom_0()
                .h(px(2.0))
                .rounded(px(1.0))
                .bg(pal.control),
        )
        .child(
            div()
                .id(id)
                .type_role(KEY_TEXT, cx)
                .font_weight(FontWeight::BOLD)
                .text_color(pal.text)
                .whitespace_nowrap()
                .a11y_static_text(key.clone())
                .child(key),
        )
}

fn render_key_hint(
    id: &'static str,
    key: SharedString,
    label: SharedString,
    pal: &TapPalette,
    cx: &App,
) -> Div {
    div()
        .flex_shrink_0()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(4.0))
        .child(render_keycap(id, key, pal, cx))
        .child(
            div()
                .type_role(TypeRole::NOTE, cx)
                .text_color(pal.muted)
                .whitespace_nowrap()
                .child(label),
        )
}

struct BarButton<'a> {
    id: &'static str,
    label: SharedString,
    key: Option<SharedString>,
    icon_role: Option<&'a str>,
    primary: bool,
}

fn render_bar_button(
    spec: BarButton<'_>,
    pal: &TapPalette,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let (ink_colour, ink_rgba) = if spec.primary {
        (pal.on_accent_colour, pal.on_accent)
    } else {
        (pal.text_colour, pal.text)
    };
    let mut btn = div()
        .id(spec.id)
        .flex_shrink_0()
        .h(px(22.0))
        .px(px(8.0))
        .rounded(px(3.0))
        .border_1()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0));
    btn = if spec.primary {
        let hover_bg = darker(pal.accent_colour, if pal.dark { 1.1 } else { 1.15 });
        let down_bg = darker(pal.accent_colour, if pal.dark { 1.25 } else { 1.35 });
        btn.bg(pal.accent)
            .border_color(pal.accent)
            .hover(move |s| s.bg(hover_bg))
            .active(move |s| s.bg(down_bg))
    } else {
        let hover_bg = pal.field;
        let hover_border = pal.text;
        let down_bg = pal.select;
        btn.bg(pal.raised)
            .border_color(pal.control)
            .hover(move |s| s.bg(hover_bg).border_color(hover_border))
            .active(move |s| s.bg(down_bg))
    };
    if let Some(role) = spec.icon_role {
        btn = btn.children(buttons::icon(role, ink_colour, ink_colour, window, cx));
    }
    let mut text_el = div().text_color(ink_rgba).whitespace_nowrap();
    if spec.primary {
        text_el = text_el.font_weight(FontWeight::BOLD);
    }
    btn = btn.child(text_el.child(spec.label.clone()));
    if let Some(key) = spec.key {
        btn = btn.child(
            div()
                .type_role(KEY_TEXT, cx)
                .text_color(ink_rgba)
                .opacity(0.85)
                .whitespace_nowrap()
                .child(key),
        );
    }
    btn.a11y_button(spec.label)
}

impl AudioPanelView {
    pub(crate) fn tap_on(&self) -> bool {
        self.tap.state != TapState::Off
    }

    pub fn tap_latency_ms(&self) -> i32 {
        self.audio_settings.tap_latency_ms
    }

    pub(super) fn tr1(&self, id: &str, arg1: &str, cx: &App) -> SharedString {
        let mut args = FluentArgs::new();
        args.set("arg1", arg1);
        let mut out = String::new();
        if self.i18n.read(cx).format_into(id, &args, &mut out) {
            SharedString::from(out)
        } else {
            self.tr(id, cx)
        }
    }

    pub(super) fn has_audio(&self) -> bool {
        self.shared.audio.lock().ok().is_some_and(|g| g.is_some())
    }

    pub(super) fn is_clock_playing(&self) -> bool {
        self.shared
            .clock
            .lock()
            .is_ok_and(|clock| clock.is_playing())
    }

    fn tap_song_now(&self) -> i32 {
        let (position_ms, speed) = self
            .shared
            .clock
            .lock()
            .map(|clock| {
                let now = Instant::now();
                (clock.position_ms(now) as f64, clock.rate())
            })
            .unwrap_or((0.0, f64::from(self.audio_settings.speed_percent) / 100.0));
        tap_song_ms(position_ms, self.tap_latency_ms(), speed)
    }

    fn set_tap_state(&mut self, state: TapState, cx: &mut Context<Self>) {
        self.tap.state = state;
        cx.set_global(TapTimingOn(state != TapState::Off));
        cx.notify();
    }

    pub(crate) fn leave_tap_mode(&mut self, cx: &mut Context<Self>) {
        if self.tap.state == TapState::Off {
            return;
        }
        self.karaoke_tap.revert();
        if self.is_clock_playing() {
            self.stop_playback(cx);
        }
        self.tap.message = SharedString::default();
        self.tap.was_playing = false;
        self.tap.play_end_ms = None;
        self.set_tap_state(TapState::Off, cx);
    }

    fn begin_tap_line(&mut self, cx: &mut Context<Self>) {
        self.karaoke_tap
            .begin(KaraokeTap::targets(&self.karaoke), self.selection_start_ms);
        self.tap.message = SharedString::default();
        if self.tap.state == TapState::Tapping && self.karaoke_tap.needs_split() {
            if self.is_clock_playing() {
                self.stop_playback(cx);
            }
            self.tap.was_playing = false;
            self.tap.play_end_ms = None;
            self.tap.state = TapState::Ready;
        } else if self.tap.state == TapState::Tapping && !self.tap.tap_advancing {
            let from = self.karaoke_tap.resume_ms();
            self.play_for_tap(from, cx);
            self.tap.focus_requested = true;
        }
        cx.notify();
    }

    fn play_for_tap(&mut self, from_ms: i32, cx: &mut Context<Self>) {
        self.tap.tap_playing = true;
        let audio = self
            .shared
            .audio
            .lock()
            .ok()
            .and_then(|guard| guard.clone());
        if let Some(audio) = audio {
            let range = legacy_play_range(audio.sample_rate(), audio.sample_count(), from_ms, -1);
            self.last_play_range = Some(range);
            self.play_through_output(PlayedBy::User, range, cx);
            let start = i64::from(from_ms.max(0));
            let now = Instant::now();
            if let Ok(mut clock) = self.shared.clock.lock() {
                clock.set_loop_range_ms(None);
                clock.play_ms(start, now);
            }
            self.tap.was_playing = true;
            self.tap.play_end_ms = (audio.sample_rate() > 0).then(|| {
                ((range.start + range.count).saturating_mul(1000) / i64::from(audio.sample_rate()))
                    as i32
            });
        }
        self.tap.tap_playing = false;
        cx.notify();
    }

    pub fn toggle_tap(&mut self, cx: &mut Context<Self>) {
        self.tap.focus_requested = true;
        if self.tap.state != TapState::Off {
            self.karaoke_tap.revert();
            if self.is_clock_playing() {
                self.stop_playback(cx);
            }
            self.tap.message = SharedString::default();
            self.tap.was_playing = false;
            self.tap.play_end_ms = None;
            self.set_tap_state(TapState::Off, cx);
            return;
        }
        if !self.karaoke_mode || !self.has_audio() {
            cx.notify();
            return;
        }
        self.begin_tap_line(cx);
        if self.karaoke_tap.needs_split() {
            self.set_tap_state(TapState::Ready, cx);
            return;
        }
        self.set_tap_state(TapState::Tapping, cx);
        let from = self.karaoke_tap.resume_ms();
        self.play_for_tap(from, cx);
    }

    pub fn set_tap_hold(&mut self, hold: bool, cx: &mut Context<Self>) {
        self.audio_settings.tap_hold = hold;
        self.karaoke_tap.set_mode(if hold {
            KaraokeTapMode::Hold
        } else {
            KaraokeTapMode::Press
        });
        self.set_bool_setting(ids::AUDIO_TAP_HOLD, hold, cx);
        cx.notify();
    }

    pub fn tap_key_event(
        &mut self,
        key: &str,
        pressed: bool,
        auto_repeat: bool,
        shift: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.tap.state == TapState::Off {
            return false;
        }
        match key.to_ascii_lowercase().as_str() {
            "backspace" => {
                if pressed && !auto_repeat {
                    self.tap_undo(shift, cx);
                }
                true
            }
            "escape" => {
                if pressed && !auto_repeat {
                    if self.tap.state == TapState::Tapping {
                        self.tap_stop(cx);
                    } else {
                        self.toggle_tap(cx);
                    }
                }
                true
            }
            "space" | " " => {
                if auto_repeat {
                    return true;
                }
                if self.tap.state != TapState::Tapping {
                    if pressed {
                        self.tap_resume(cx);
                    }
                    return true;
                }
                let mut song_ms = self.tap_song_now();
                if pressed && self.karaoke_mode && self.audio_settings.onset_snap {
                    let low = self.karaoke_tap.last_boundary();
                    song_ms = snap_to_onset(
                        self.onsets.found(),
                        song_ms,
                        ONSET_SNAP_WINDOW_MS,
                        low,
                        i32::MAX,
                    );
                }
                let event = if pressed {
                    self.karaoke_tap.press(TAP_SPACE_KEY, song_ms)
                } else {
                    self.karaoke_tap.release(TAP_SPACE_KEY, song_ms)
                };
                if event == TapEvent::LineDone {
                    self.finish_tap_line(pressed.then_some(TAP_SPACE_KEY), song_ms, cx);
                }
                cx.notify();
                true
            }
            _ => false,
        }
    }

    pub(crate) fn tap_key_down(&mut self, event: &KeyDownEvent, cx: &mut Context<Self>) -> bool {
        let handled = self.tap_key_event(
            &event.keystroke.key,
            true,
            event.is_held,
            event.keystroke.modifiers.shift,
            cx,
        );
        if handled {
            cx.stop_propagation();
        }
        handled
    }

    pub(crate) fn tap_key_up(
        &mut self,
        event: &KeyUpEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.is_typing_in_a_field() {
            return;
        }
        if self.tap_key_event(
            &event.keystroke.key,
            false,
            false,
            event.keystroke.modifiers.shift,
            cx,
        ) {
            cx.stop_propagation();
        }
    }

    pub fn tap_focus_lost(&mut self, cx: &mut Context<Self>) {
        if self.tap.state == TapState::Tapping {
            self.tap_key_event("space", false, false, false, cx);
        }
    }

    fn finish_tap_line(&mut self, carry_key: Option<i32>, carry_ms: i32, cx: &mut Context<Self>) {
        let result = self.karaoke_tap.result();
        let mut syllables = Vec::with_capacity(result.syllables.len());
        let mut tags = Vec::with_capacity(result.syllables.len());
        let mut times = Vec::with_capacity(result.syllables.len());
        for s in result.syllables {
            syllables.push(s.text);
            tags.push(s.tag);
            times.push(s.end_ms);
        }
        self.karaoke.assign(syllables, tags, times);
        self.selection_start_ms = result.start_ms;
        self.selection_end_ms = result.end_ms;

        self.refresh_hidden_lines(cx);
        let hidden = self.hidden_lines.clone();
        let (spans, before) = self.session_line_spans();
        let has_next = before >= 0 && legacy_key_from_position(&spans, before, 1) != before;
        let text_u16 = self.karaoke.text(self.selection_start_ms);
        let karaoke_text = Some(String::from_utf16_lossy(&text_u16).into_bytes());
        let (start_ms, end_ms, append_ms) = (
            self.selection_start_ms,
            self.selection_end_ms,
            self.audio_settings.default_duration_ms,
        );

        self.tap.tap_advancing = true;
        let outcome = self.write_session(cx, move |session| {
            let req = AudioCommitRequest {
                start_ms,
                end_ms,
                save: true,
                next_line: has_next,
                karaoke_text: karaoke_text.clone(),
                step_name: Some("Tap timing"),
                active_only: true,
                append_duration_ms: append_ms,
                ..AudioCommitRequest::default()
            };
            let shown = |id: LineId| !hidden.contains(&id);
            match commit_audio_times(session, &req, Some(&shown)) {
                Ok(out) => {
                    if let Some(next_id) = out.next {
                        session.set_selection(Selection {
                            active: Some(next_id),
                            anchor: Some(next_id),
                            extent: Some(next_id),
                            selected: BTreeSet::from([next_id]),
                        });
                    }
                    Some(out)
                }
                Err(_) => None,
            }
        });

        let Some(Some(outcome)) = outcome else {
            self.tap.tap_advancing = false;
            if self.is_clock_playing() {
                self.stop_playback(cx);
            }
            self.tap.was_playing = false;
            self.tap.play_end_ms = None;
            self.karaoke_tap
                .begin(KaraokeTap::targets(&self.karaoke), self.selection_start_ms);
            self.tap.message = self.tr("audio-not-applied-the-line-cannot", cx);
            self.set_tap_state(TapState::Ready, cx);
            return;
        };

        self.refresh_live_session(cx);
        self.modified = false;
        if outcome.next.is_some() {
            self.load_active_line_timing();
            self.on_active_line_changed(cx);
        }
        self.tap.tap_advancing = false;

        let (_, after) = self.session_line_spans();
        if !has_next || after == before {
            if self.is_clock_playing() {
                self.stop_playback(cx);
            }
            self.tap.was_playing = false;
            self.tap.play_end_ms = None;
            self.karaoke_tap
                .begin(KaraokeTap::targets(&self.karaoke), self.selection_start_ms);
            self.tap.message = self.tr("audio-every-line-is-tapped", cx);
            self.set_tap_state(TapState::Ready, cx);
            return;
        }
        if let Some(key) = carry_key
            && self.tap.state == TapState::Tapping
        {
            self.karaoke_tap.press(key, carry_ms);
        }
        cx.notify();
    }

    fn tap_playing_ended(&mut self, at_end: bool, cx: &mut Context<Self>) {
        if at_end
            && let Some(end_ms) = self.tap.play_end_ms
            && self.karaoke_tap.finish(end_ms) == TapEvent::LineDone
        {
            self.finish_tap_line(None, end_ms, cx);
        }
        if self.tap.state != TapState::Tapping {
            return;
        }
        self.karaoke_tap.stop();
        self.tap.was_playing = false;
        self.tap.play_end_ms = None;
        self.tap.message = self.tr2(
            "audio-of-tapped",
            &self.karaoke_tap.tapped().to_string(),
            &self.karaoke_tap.count().to_string(),
            cx,
        );
        self.set_tap_state(TapState::Stopped, cx);
    }

    pub fn tap_stop(&mut self, cx: &mut Context<Self>) {
        if self.tap.state != TapState::Tapping {
            return;
        }
        self.karaoke_tap.stop();
        if self.is_clock_playing() {
            self.stop_playback(cx);
        }
        self.tap.was_playing = false;
        self.tap.play_end_ms = None;
        self.tap.message = self.tr2(
            "audio-of-tapped",
            &self.karaoke_tap.tapped().to_string(),
            &self.karaoke_tap.count().to_string(),
            cx,
        );
        self.set_tap_state(TapState::Stopped, cx);
    }

    pub fn tap_resume(&mut self, cx: &mut Context<Self>) {
        if self.tap.state == TapState::Off || self.karaoke_tap.needs_split() {
            return;
        }
        self.tap.message = SharedString::default();
        self.set_tap_state(TapState::Tapping, cx);
        let from = self.karaoke_tap.resume_ms();
        self.play_for_tap(from, cx);
    }

    pub fn tap_revert(&mut self, cx: &mut Context<Self>) {
        if self.tap.state == TapState::Off {
            return;
        }
        self.karaoke_tap.revert();
        if self.is_clock_playing() {
            self.stop_playback(cx);
        }
        self.tap.was_playing = false;
        self.tap.play_end_ms = None;
        self.tap.message = SharedString::default();
        self.set_tap_state(TapState::Ready, cx);
    }

    pub fn tap_undo(&mut self, line: bool, cx: &mut Context<Self>) {
        if self.tap.state == TapState::Off {
            return;
        }
        let earliest = if self.karaoke_tap.tapped() > 0 {
            Some((self.karaoke_tap.tapped() - 1) as usize)
        } else if self.karaoke_tap.holding() {
            Some(0)
        } else {
            None
        };
        let name = earliest
            .and_then(|idx| self.karaoke_tap.syllables().get(idx))
            .map(|syl| visible_text(&syl.text))
            .unwrap_or_default();
        let from = if line {
            self.karaoke_tap.undo_line()
        } else {
            self.karaoke_tap.undo()
        };
        self.tap.message = if line {
            self.tr("audio-undid-the-line", cx)
        } else if name.is_empty() {
            SharedString::default()
        } else {
            self.tr1("audio-undid", &name, cx)
        };
        if self.tap.state == TapState::Tapping {
            self.play_for_tap(from, cx);
        }
        cx.notify();
    }

    pub fn tap_auto_split(&mut self, cx: &mut Context<Self>) {
        if self.tap.state == TapState::Off {
            return;
        }
        if !self.audio_settings.karaoke_split_mode {
            self.tap.focus_requested = true;
            self.audio_settings.karaoke_split_mode = true;
            self.set_bool_setting(ids::AUDIO_KARAOKE_SPLIT_MODE, true, cx);
        }
        self.reload_karaoke_from_active_line();
        self.begin_tap_line(cx);
        cx.notify();
    }

    pub fn tap_next_text(&self, cx: &App) -> String {
        let (spans, active) = self.session_line_spans();
        if active < 0 {
            return String::new();
        }
        let next = legacy_key_from_position(&spans, active, 1);
        if next == active || next < 0 {
            return String::new();
        }
        let next_idx = next as usize;
        if let Some(session) = self.shared.session.as_ref() {
            let Ok(session) = session.lock() else {
                return String::new();
            };
            return session
                .document()
                .lines()
                .nth(next_idx)
                .map(|line| visible_text_utf8(karaoke_source(line)))
                .unwrap_or_default();
        }
        let Some(entity) = shown_session(self.shell, cx) else {
            return String::new();
        };
        entity
            .read(cx)
            .session()
            .document()
            .lines()
            .nth(next_idx)
            .map(|line| visible_text_utf8(karaoke_source(line)))
            .unwrap_or_default()
    }

    pub(crate) fn tap_spans(&self) -> Vec<TapLaneSpan> {
        if self.tap.state == TapState::Off || !self.view.has_source() {
            return Vec::new();
        }
        let now_ms = if self.tap.state == TapState::Tapping {
            self.tap_song_now()
        } else {
            0
        };
        let spans = self.karaoke_tap.spans(now_ms);
        let syllables = self.karaoke_tap.syllables();
        let holding = self.karaoke_tap.holding();
        let last = spans.len().saturating_sub(1);
        spans
            .into_iter()
            .enumerate()
            .map(|(i, span)| TapLaneSpan {
                x1: self.view.x_at_ms(i64::from(span.start_ms)),
                x2: self.view.x_at_ms(i64::from(span.end_ms)),
                text: syllables
                    .get(i)
                    .map(|s| visible_text(&s.text))
                    .unwrap_or_default(),
                held: holding && i == last,
            })
            .collect()
    }

    pub(crate) fn tap_frame(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.tap.focus_out_sub.is_none() {
            self.tap.focus_out_sub =
                Some(
                    cx.on_focus_out(&self.focus_handle, window, |this, _ev, _window, cx| {
                        this.tap_focus_lost(cx);
                    }),
                );
        }
        if std::mem::take(&mut self.tap.focus_requested) {
            window.focus(&self.focus_handle, cx);
        }
        let (playing, pos_ms) = self
            .shared
            .clock
            .lock()
            .map(|clock| {
                let now = Instant::now();
                (clock.is_playing(), clock.position_ms(now))
            })
            .unwrap_or((false, 0));
        if self.tap.state == TapState::Tapping {
            if !playing {
                let at_end = self.tap.was_playing
                    && self
                        .tap
                        .play_end_ms
                        .is_some_and(|end| pos_ms >= i64::from(end));
                self.tap_playing_ended(at_end, cx);
            } else {
                self.tap.was_playing = true;
            }
            if self.tap.state == TapState::Tapping {
                window.request_animation_frame();
            }
        } else {
            self.tap.was_playing = playing;
        }
    }

    pub(crate) fn tap_intercept(&mut self, action: &str, cx: &mut Context<Self>) -> Option<bool> {
        if action == "AUDIO_TAP" {
            self.toggle_tap(cx);
            return Some(true);
        }
        if self.tap.state != TapState::Tapping {
            return None;
        }
        if action == "AUDIO_STOP" {
            self.tap_stop(cx);
            return Some(true);
        }
        if action.starts_with("AUDIO_SPEED_") {
            return None;
        }
        Some(true)
    }

    pub(crate) fn is_tapping(&self) -> bool {
        self.tap.state == TapState::Tapping
    }

    pub(crate) fn tap_blocks_play(&self) -> bool {
        self.is_tapping() && !self.tap.tap_playing
    }

    pub(crate) fn tap_line_changed(&mut self, cx: &mut Context<Self>) {
        if self.tap.state != TapState::Off {
            self.begin_tap_line(cx);
        }
    }

    pub(crate) fn render_tap_bar(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.has_audio() || !self.tap_on() {
            return None;
        }
        let pal = TapPalette::from_app(cx);
        let state = self.tap.state;
        let tapping = state == TapState::Tapping;
        let stopped = state == TapState::Stopped;
        let needs_split = state == TapState::Ready && self.karaoke_tap.needs_split();

        let state_dot = if tapping {
            div()
                .flex_shrink_0()
                .size(px(9.0))
                .rounded(px(4.5))
                .bg(pal.danger)
        } else if stopped {
            div().flex_shrink_0().size(px(9.0)).bg(pal.text)
        } else {
            div()
                .flex_shrink_0()
                .size(px(9.0))
                .rounded(px(4.5))
                .border(px(1.5))
                .border_color(pal.text)
        };
        let state_label = if tapping {
            self.tr("audio-tapping", cx)
        } else if stopped {
            self.tr("audio-stopped", cx)
        } else {
            self.tr("audio-ready", cx)
        };
        let state_box = div()
            .flex_shrink_0()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .child(state_dot)
            .child(
                div()
                    .id("audio-tap-state")
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.text)
                    .whitespace_nowrap()
                    .a11y_static_text(state_label.clone())
                    .child(state_label),
            );

        let (_, active_idx) = self.session_line_spans();
        let line_label = self.tr1("audio-line-da3c10a5", &(active_idx + 1).to_string(), cx);
        let mut lyrics = div()
            .flex_1()
            .min_w_0()
            .h_full()
            .overflow_hidden()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(3.0))
            .child(
                div()
                    .flex_shrink_0()
                    .pr(px(4.0))
                    .text_color(pal.muted)
                    .whitespace_nowrap()
                    .child(line_label),
            );

        let states = self.karaoke_tap.states();
        let syllables = self.karaoke_tap.syllables();
        for (i, syl_state) in states.into_iter().enumerate() {
            let text = syllables
                .get(i)
                .map(|s| visible_text(&s.text))
                .unwrap_or_default();
            let tapped = syl_state == TapSyllableState::Tapped;
            let held = syl_state == TapSyllableState::Held;
            let is_next = syl_state == TapSyllableState::Next;
            let mut chip = div()
                .flex_shrink_0()
                .px(px(5.0))
                .py(px(1.0))
                .rounded(px(3.0))
                .border_1()
                .border_color(if is_next || held {
                    pal.accent
                } else {
                    rgba(0x0000_0000)
                })
                .font_weight(FontWeight::BOLD)
                .whitespace_nowrap()
                .text_color(if held {
                    pal.on_accent
                } else if tapped {
                    pal.muted
                } else {
                    pal.text
                });
            if held {
                chip = chip.bg(pal.accent);
            }
            if tapped && pal.high_contrast {
                chip = chip.underline();
            }
            lyrics = lyrics.child(chip.child(SharedString::from(text)));
        }

        let next_text = self.tap_next_text(cx);
        if !next_text.is_empty() && !stopped && !needs_split {
            lyrics = lyrics.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .whitespace_nowrap()
                    .pl(px(6.0))
                    .text_color(pal.muted)
                    .child(SharedString::from(format!("\u{203a} {next_text}"))),
            );
        }

        let message = if needs_split {
            self.tr("audio-this-line-is-one-syllable", cx)
        } else {
            self.tap.message.clone()
        };
        if !message.is_empty() {
            lyrics = lyrics.child(
                div()
                    .id("audio-tap-message")
                    .flex_shrink_0()
                    .pl(px(6.0))
                    .font_weight(FontWeight::BOLD)
                    .text_color(pal.text)
                    .whitespace_nowrap()
                    .a11y_static_text(message.clone())
                    .child(message),
            );
        }

        let mut row = div()
            .size_full()
            .px(px(8.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(10.0))
            .child(state_box)
            .child(lyrics);

        if tapping {
            row = row
                .child(render_key_hint(
                    "audio-tap-hint-undo",
                    SharedString::from("\u{232b}"),
                    self.tr("audio-undo", cx),
                    &pal,
                    cx,
                ))
                .child(render_key_hint(
                    "audio-tap-hint-stop",
                    self.tr("audio-esc", cx),
                    self.tr("audio-stop", cx),
                    &pal,
                    cx,
                ));
        }
        if stopped {
            row = row
                .child(
                    render_bar_button(
                        BarButton {
                            id: "audio-tap-resume",
                            label: self.tr("audio-resume", cx),
                            key: Some(self.tr("audio-space", cx)),
                            icon_role: None,
                            primary: true,
                        },
                        &pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            this.tap_resume(cx);
                        },
                    )),
                )
                .child(
                    render_bar_button(
                        BarButton {
                            id: "audio-tap-revert",
                            label: self.tr("audio-revert-line", cx),
                            key: None,
                            icon_role: None,
                            primary: false,
                        },
                        &pal,
                        window,
                        cx,
                    )
                    .on_click(cx.listener(
                        |this, _: &ClickEvent, _window, cx| {
                            cx.stop_propagation();
                            this.tap_revert(cx);
                        },
                    )),
                );
        }
        if needs_split {
            row = row.child(
                render_bar_button(
                    BarButton {
                        id: "audio-tap-auto-split",
                        label: self.tr("audio-auto-split", cx),
                        key: None,
                        icon_role: Some("karaoke-split"),
                        primary: true,
                    },
                    &pal,
                    window,
                    cx,
                )
                .on_click(cx.listener(|this, _: &ClickEvent, _window, cx| {
                    cx.stop_propagation();
                    this.tap_auto_split(cx);
                })),
            );
        } else if state == TapState::Ready {
            row = row.child(render_key_hint(
                "audio-tap-hint-start",
                self.tr("audio-space", cx),
                self.tr("audio-start", cx),
                &pal,
                cx,
            ));
        }

        Some(
            div()
                .id("audio-tap-bar")
                .flex_shrink_0()
                .w_full()
                .h(px(TAP_BAR_HEIGHT))
                .bg(pal.panel)
                .border_b_1()
                .border_color(pal.line)
                .overflow_hidden()
                .child(row),
        )
    }

    pub(crate) fn render_tap_lane(
        &mut self,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if !self.has_audio() || !self.tap_on() {
            return None;
        }
        let theme = active_theme(cx);
        let roles = theme.roles;
        let high_contrast = theme.theme_type.is_high_contrast();
        let accent_colour = roles.get(ThemeRole::Accent);
        let accent_rgba = accent_colour.to_gpui_rgba();
        let field_rgba = roles.get(ThemeRole::Field).to_gpui_rgba();
        let text_rgba = roles.get(ThemeRole::Text).to_gpui_rgba();
        let on_accent_rgba = roles.get(ThemeRole::OnAccent).to_gpui_rgba();
        let gap_ink = if high_contrast {
            text_rgba
        } else {
            roles.get(ThemeRole::Muted).to_gpui_rgba()
        };

        let spans = self.tap_spans();
        let mut gaps = Vec::new();
        for pair in spans.windows(2) {
            let start = pair[0].x2;
            let end = pair[1].x1;
            if end - start > GAP_HATCH_MIN_WIDTH {
                gaps.push((start, end));
            }
        }

        let mut lane = div()
            .id("audio-tap-lane")
            .absolute()
            .left_0()
            .right_0()
            .top(px(TIMELINE_HEIGHT as f32))
            .h(px(TAP_LANE_HEIGHT))
            .overflow_hidden();

        if !gaps.is_empty() {
            lane = lane.child(
                canvas(
                    |_, _, _| {},
                    move |bounds: Bounds<Pixels>, (), window, _cx| {
                        let lane_w = f32::from(bounds.size.width);
                        let height = f32::from(bounds.size.height);
                        if lane_w <= 0.0 || height <= 0.0 {
                            return;
                        }
                        let origin = bounds.origin;
                        for &(gap_start, gap_end) in &gaps {
                            let vis_left = gap_start.max(0.0);
                            let vis_right = gap_end.min(lane_w);
                            if vis_right <= vis_left {
                                continue;
                            }
                            let mask_bounds = Bounds::new(
                                point(origin.x + px(vis_left), origin.y),
                                size(px(vis_right - vis_left), px(height)),
                            );
                            window.with_content_mask(
                                Some(ContentMask {
                                    bounds: mask_bounds,
                                }),
                                |window| {
                                    let k_start =
                                        ((vis_left - gap_start) / GAP_HATCH_STEP).floor().max(0.0)
                                            as i32;
                                    let mut d = -height + GAP_HATCH_STEP * k_start as f32;
                                    let last_d = vis_right - gap_start;
                                    let mut builder = PathBuilder::stroke(px(GAP_HATCH_STROKE));
                                    while d < last_d {
                                        let x0 = origin.x + px(gap_start + d);
                                        let x1 = origin.x + px(gap_start + d + height);
                                        builder.move_to(point(x0, origin.y + px(height)));
                                        builder.line_to(point(x1, origin.y));
                                        d += GAP_HATCH_STEP;
                                    }
                                    if let Ok(path) = builder.build() {
                                        window.paint_path(path, gap_ink);
                                    }
                                },
                            );
                        }
                    },
                )
                .absolute()
                .size_full(),
            );
        }

        for span in spans {
            let width = (span.x2 - span.x1).max(1.0);
            let fill = if high_contrast && !span.held {
                field_rgba
            } else {
                let alpha = if span.held || high_contrast { 230 } else { 128 };
                accent_colour.with_alpha(alpha).to_gpui_rgba()
            };
            let mut item = div()
                .absolute()
                .top_0()
                .left(px(span.x1))
                .w(px(width))
                .h_full()
                .bg(fill)
                .px(px(1.0))
                .flex()
                .items_center()
                .justify_center()
                .overflow_hidden();
            if high_contrast {
                item = item.border_1().border_color(accent_rgba);
            }
            lane = lane.child(
                item.child(
                    div()
                        .min_w_0()
                        .max_w_full()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .text_center()
                        .font_weight(FontWeight::BOLD)
                        .text_color(if span.held { on_accent_rgba } else { text_rgba })
                        .child(SharedString::from(span.text)),
                ),
            );
        }

        Some(lane)
    }
}

#[cfg(test)]
mod tests {
    use super::visible_text;

    #[test]
    fn visible_text_strips_override_blocks_and_simplifies_whitespace() {
        let cases = [
            ("", ""),
            ("plain text", "plain text"),
            ("{\\k20}ki", "ki"),
            ("{\\k10}  ki\t{\\kf30}mi\n  no  ", "ki mi no"),
            ("{\\k5}", ""),
            ("a{outer{inner}kept", "akept"),
            ("unmatched } stays", "unmatched } stays"),
            ("unclosed {hidden", "unclosed {hidden"),
            ("{\\k25}\u{3000}君\u{3000}の{\\pos(1,2)}名 ", "君 の名"),
        ];
        for (input, expected) in cases {
            let utf16: Vec<u16> = input.encode_utf16().collect();
            assert_eq!(visible_text(&utf16), expected, "input={input:?}");
        }
    }
}
