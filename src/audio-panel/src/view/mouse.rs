use std::time::Instant;

use gpui::{
    AnyElement, App, Context, CursorStyle, DispatchPhase, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, Pixels, Point, SharedString, Window, canvas, prelude::*,
};
use hikari_audio_core::{
    AudioFieldTime, AudioKaraoke, AudioKaraokeMouse, AudioLineSpan, AudioMouse, AudioMouseButton,
    AudioMouseResult, AudioMouseType, AudioSnapContext, AudioTimingSelection, KaraokeMousePort,
    karaoke_label_measure,
};
use hikari_shell::{WorkspaceHandle, focus_stays, set_status_text};

use super::{AudioPanelVideoHandle, AudioPanelView, SCROLLBAR_THICKNESS, TimingCommit};

#[derive(Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct HeldButtons {
    left: bool,
    right: bool,
    middle: bool,
}

impl HeldButtons {
    fn any(self) -> bool {
        self.left || self.right || self.middle
    }

    fn slot(&mut self, button: MouseButton) -> Option<&mut bool> {
        match button {
            MouseButton::Left => Some(&mut self.left),
            MouseButton::Right => Some(&mut self.right),
            MouseButton::Middle => Some(&mut self.middle),
            _ => None,
        }
    }
}

fn audio_button(button: MouseButton) -> AudioMouseButton {
    match button {
        MouseButton::Left => AudioMouseButton::Left,
        MouseButton::Right => AudioMouseButton::Right,
        MouseButton::Middle => AudioMouseButton::Middle,
        _ => AudioMouseButton::None,
    }
}

impl AudioPanelView {
    pub fn handle_canvas_mouse(
        &mut self,
        event: AudioMouse,
        cx: &mut Context<Self>,
    ) -> AudioMouseResult {
        if !self.has_audio() {
            if self.timing.holding() {
                self.timing.reset();
            }
            return AudioMouseResult::default();
        }
        let mut selection = AudioTimingSelection {
            start_ms: self.selection_start_ms,
            end_ms: self.selection_end_ms,
            modified: self.modified,
        };
        let ints = |ms: &[i64]| -> Vec<i32> { ms.iter().map(|&ms| ms as i32).collect() };
        let (keyframes, keyframe_snap) = self
            .shared
            .timeline
            .lock()
            .map(|tl| (ints(tl.keyframes_ms()), ints(&tl.keyframe_snap_ms())))
            .unwrap_or_default();
        let private: (Vec<AudioLineSpan>, i32);
        let (spans, active) = if self.shared.session.is_some() {
            private = self.session_line_spans();
            (private.0.as_slice(), private.1)
        } else {
            (self.live.spans.as_slice(), self.live.active_idx)
        };
        let snap = AudioSnapContext {
            view: Some(&self.view),
            snap_to_keyframes: self.timing_options.snap_to_keyframes,
            snap_to_other_lines: self.timing_options.snap_to_other_lines,
            draw_keyframes: self.display_options.draw_keyframes,
            inactive_lines: self.display_options.inactive_lines,
            keyframes_ms: &keyframes,
            keyframe_snap_ms: &keyframe_snap,
            lines: spans,
            active,
            video_frame: self
                .display_options
                .draw_video_position
                .then(|| self.current_video_frame())
                .flatten(),
        };
        let shown_syllable = |k: &AudioKaraoke| (k.hover(), k.character(), k.current());
        let syllable_before = shown_syllable(&self.karaoke);
        let field = self.field_time(cx);
        let field_time = |ms: i32| field.map_or(ms, |field| field.at(ms));
        let text_width = self.text_width.clone();
        let measure = text_width
            .as_ref()
            .map(|width| move |text: &[u16]| karaoke_label_measure(width.as_ref(), text));
        let karaoke = if self.karaoke_mode {
            AudioKaraokeMouse {
                karaoke: Some(&mut self.karaoke),
                move_on_click: self.audio_settings.karaoke_move_on_click,
                measure: measure.as_ref().map(|m| m as &dyn Fn(&[u16]) -> i32),
                field_time: Some(&field_time),
                onsets_ms: if self.audio_settings.onset_snap {
                    self.onsets.found()
                } else {
                    &[]
                },
            }
        } else {
            AudioKaraokeMouse::default()
        };
        let mut view = self.view.clone();
        let mut result = self.timing.mouse(
            &event,
            &mut view,
            &mut selection,
            &snap,
            &self.timing_options,
            SCROLLBAR_THICKNESS,
            karaoke,
        );
        result.redraw |= shown_syllable(&self.karaoke) != syllable_before;
        self.view = view;
        self.selection_start_ms = selection.start_ms;
        self.selection_end_ms = selection.end_ms;
        self.modified = selection.modified;

        if let Some(ms) = result.seek_video_ms
            && let Some(video) = cx.try_global::<AudioPanelVideoHandle>()
        {
            let video = video.0.clone();
            video.show_ms(ms, cx);
        }
        if let Some(sample) = result.play_end {
            self.move_play_end(sample, cx);
        }
        if result.play_selection {
            let (start, end) = self.times_selection(false);
            self.play_range(start, end, cx);
        }
        if let Some((start, end)) = result.play_ms {
            self.play_range(start, end, cx);
        }
        if let Some(move_to_end) = result.commit {
            self.commit_changes(
                TimingCommit {
                    save: self.timing_options.auto_commit,
                    move_to_end,
                    adjacent: result.adjacent,
                    karaoke: true,
                    keep_view: result.keep_view,
                    ..TimingCommit::default()
                },
                cx,
            );
        } else if result.redraw {
            cx.notify();
        }
        result
    }

    pub(super) fn field_time(&self, cx: &App) -> Option<AudioFieldTime> {
        if let Some(session) = self.shared.session.as_ref() {
            let session = session.lock().ok()?;
            return Some(AudioFieldTime::of(session.document()));
        }
        let session = cx
            .try_global::<WorkspaceHandle>()?
            .0
            .read(cx)
            .active_session(cx)?;
        Some(AudioFieldTime::of(session.document()))
    }

    fn pointer_event(
        &mut self,
        kind: AudioMouseType,
        button: AudioMouseButton,
        position: Point<Pixels>,
        modifiers: gpui::Modifiers,
        cx: &mut Context<Self>,
    ) -> Option<AudioMouseResult> {
        let origin = self.canvas_bounds?.origin;
        let result = self.handle_canvas_mouse(
            AudioMouse {
                kind,
                button,
                x: f32::from(position.x - origin.x).floor() as i32,
                y: f32::from(position.y - origin.y).floor() as i32,
                left_held: self.held.left,
                right_held: self.held.right,
                middle_held: self.held.middle,
                shift: modifiers.shift,
                ctrl: modifiers.control,
                alt: modifiers.alt,
            },
            cx,
        );
        let was_split = std::mem::replace(&mut self.split_hover, result.split_target);
        let cursor = if result.split_target {
            Some(CursorStyle::IBeam)
        } else if result.size_cursor == Some(true) {
            Some(CursorStyle::ResizeLeftRight)
        } else if result.size_cursor.is_some() || was_split {
            None
        } else {
            self.mouse_cursor
        };
        if cursor != self.mouse_cursor {
            self.mouse_cursor = cursor;
            cx.notify();
        }
        if was_split != self.split_hover {
            self.show_split_help(cx);
        }
        Some(result)
    }

    fn show_split_help(&self, cx: &mut Context<Self>) {
        let text = if self.split_hover {
            self.tr("audio-click-to-split-here", cx)
        } else {
            SharedString::default()
        };
        set_status_text(text, cx);
    }

    pub(super) fn on_mouse_down(
        &mut self,
        event: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        window.focus(&self.focus_handle, cx);
        self.refresh_hidden_lines(cx);
        if let Some(held) = self.held.slot(event.button) {
            *held = true;
        }
        let second_of_a_pair = event.click_count > 0 && event.click_count.is_multiple_of(2);
        let kind = if second_of_a_pair {
            AudioMouseType::DoubleClick
        } else {
            AudioMouseType::Press
        };
        self.pointer_event(
            kind,
            audio_button(event.button),
            event.position,
            event.modifiers,
            cx,
        );
        cx.notify();
    }

    pub(super) fn on_hover_move(
        &mut self,
        event: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.held.any() {
            return;
        }
        let Some(bounds) = self.canvas_bounds else {
            return;
        };
        let x = f32::from(event.position.x - bounds.origin.x).floor();
        let y = f32::from(event.position.y - bounds.origin.y).floor();
        let was_over = self.pointer_over;
        self.pointer_over = self.has_audio()
            && x >= 0.0
            && y >= 0.0
            && x < f32::from(bounds.size.width)
            && y < self.view.height() as f32;
        if self.pointer_over
            && !was_over
            && event.pressed_button.is_none()
            && self.audio_settings.auto_focus
            && !self.tap_on()
            && !self.focus_handle.contains_focused(window, cx)
            && !focus_stays(window, cx)
        {
            window.focus(&self.focus_handle, cx);
        }
        let Some(result) = self.pointer_event(
            AudioMouseType::Move,
            AudioMouseButton::None,
            event.position,
            event.modifiers,
            cx,
        ) else {
            return;
        };
        if result.keep_cursor {
            return;
        }
        let hover_x = (self.pointer_over && !result.hide_cursor).then_some(x);
        if hover_x != self.hover_x {
            self.hover_x = hover_x;
            cx.notify();
        }
    }

    pub(super) fn on_canvas_hover(
        &mut self,
        hovered: &bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        // gpui reports the pointer as gone on every key press
        if !*hovered && !window.last_input_was_keyboard() {
            self.pointer_left(cx);
        }
    }

    fn pointer_left(&mut self, cx: &mut Context<Self>) {
        self.pointer_over = false;
        self.hover_x = None;
        if std::mem::take(&mut self.split_hover) {
            self.mouse_cursor = None;
            self.show_split_help(cx);
        }
        cx.notify();
    }

    pub(super) fn pointer_line_x(&self) -> Option<f32> {
        self.hover_x.filter(|_| !self.held.any())
    }

    pub(super) fn shown_cursor_x(&self) -> Option<f32> {
        let playing_ms = self.shared.clock.lock().ok().and_then(|clock| {
            clock
                .is_playing()
                .then(|| clock.position_ms(Instant::now()))
        });
        playing_ms
            .or_else(|| self.followed_video_ms())
            .map(|ms| self.view.x_at_ms(ms))
            .or_else(|| self.pointer_line_x())
    }

    fn on_drag_move(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        if event.pressed_button.is_none() {
            self.lose_mouse_capture(cx);
            return;
        }
        self.pointer_event(
            AudioMouseType::Move,
            AudioMouseButton::None,
            event.position,
            event.modifiers,
            cx,
        );
    }

    fn on_drag_end(&mut self, event: &MouseUpEvent, window: &mut Window, cx: &mut Context<Self>) {
        let Some(held) = self.held.slot(event.button) else {
            return;
        };
        if !std::mem::take(held) {
            return;
        }
        self.pointer_event(
            AudioMouseType::Release,
            audio_button(event.button),
            event.position,
            event.modifiers,
            cx,
        );
        let hover = MouseMoveEvent {
            position: event.position,
            pressed_button: None,
            modifiers: event.modifiers,
        };
        self.on_hover_move(&hover, window, cx);
        cx.notify();
    }

    fn lose_mouse_capture(&mut self, cx: &mut Context<Self>) {
        self.held = HeldButtons::default();
        let field = self.field_time(cx);
        let field_time = |ms: i32| field.map_or(ms, |field| field.at(ms));
        let mut karaoke = AudioKaraokeMouse::default();
        if self.karaoke_mode {
            karaoke.karaoke = Some(&mut self.karaoke);
            karaoke.field_time = Some(&field_time);
        }
        if self
            .timing
            .lost_capture(self.selection_start_ms, &mut karaoke)
        {
            self.commit_changes(
                TimingCommit {
                    save: self.timing_options.auto_commit,
                    karaoke: true,
                    active_only: true,
                    ..TimingCommit::default()
                },
                cx,
            );
        }
        cx.notify();
    }

    /// Follows a drag that started on the waveform wherever the pointer goes in the window.
    pub(super) fn drag_tracker(&self, cx: &Context<Self>) -> AnyElement {
        let entity = cx.entity().downgrade();
        canvas(
            |_, _, _| {},
            move |_, (), window, _| {
                let on_move = entity.clone();
                window.on_mouse_event(move |event: &MouseMoveEvent, phase, _, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = on_move.update(cx, |panel, cx| {
                            let inside = panel
                                .canvas_bounds
                                .is_some_and(|bounds| bounds.contains(&event.position));
                            if panel.held.any() {
                                panel.on_drag_move(event, cx);
                            } else if panel.pointer_over && !inside {
                                panel.pointer_left(cx);
                            }
                        });
                    }
                });
                window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                    if phase == DispatchPhase::Capture {
                        let _ = entity.update(cx, |panel, cx| panel.on_drag_end(event, window, cx));
                    }
                });
            },
        )
        .absolute()
        .size_0()
        .into_any_element()
    }
}
