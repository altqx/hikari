use std::collections::BTreeSet;

use hikari_document::{
    Command, CommandRefusal, DocumentSession, DocumentTime, DraftChange, InvalidCommitPolicy, Line,
    LineId, MARGIN_MAX, SharedLine, SubtitleDocument, SubtitleFormat,
};
use hikari_subtitle::FrameRate;

use crate::scene::KARAOKE_ROW_HEIGHT;
use crate::timebase::AudioVideoFrame;
use crate::view::{AudioLineSpan, AudioView, legacy_key_from_position};
use crate::vocal_onsets::{ONSET_SNAP_WINDOW_MS, snap_to_onset};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioTimingOptions {
    pub auto_commit: bool,
    pub snap_to_keyframes: bool,
    pub snap_to_other_lines: bool,
    pub start_drag_sensitivity: i32,
    pub lead_in: i32,
    pub lead_out: i32,
    pub dont_play_when_line_changes: bool,
}

impl Default for AudioTimingOptions {
    fn default() -> Self {
        Self {
            auto_commit: true,
            snap_to_keyframes: false,
            snap_to_other_lines: false,
            start_drag_sensitivity: 6,
            lead_in: 200,
            lead_out: 300,
            dont_play_when_line_changes: false,
        }
    }
}

pub const fn legacy_zero_it(ms: i32) -> i32 {
    (ms / 10) * 10
}

pub fn legacy_key_from_position_or_none(lines: &[AudioLineSpan], position: i32, delta: i32) -> i32 {
    let count = lines.len() as i32;
    if position > count {
        return -1;
    }
    let mut visible_lines = 0;
    if delta > 0 {
        let mut i = position + 1;
        while i < count {
            if lines[i as usize].visible {
                visible_lines += 1;
            }
            if delta == visible_lines {
                return i;
            }
            i += 1;
        }
        return -1;
    }
    if delta < 0 && position > 0 {
        let mut i = position - 1;
        while i >= 0 {
            if lines[i as usize].visible {
                visible_lines -= 1;
            }
            if delta == visible_lines {
                return i;
            }
            i -= 1;
        }
        return -1;
    }
    position
}

#[derive(Debug, Clone, Copy)]
pub struct AudioSnapContext<'a> {
    pub view: Option<&'a AudioView>,
    pub snap_to_keyframes: bool,
    pub snap_to_other_lines: bool,
    pub draw_keyframes: bool,
    pub inactive_lines: i32,
    pub keyframes_ms: &'a [i32],
    pub keyframe_snap_ms: &'a [i32],
    pub lines: &'a [AudioLineSpan],
    pub active: i32,
    pub video_frame: Option<AudioVideoFrame>,
}

impl Default for AudioSnapContext<'_> {
    fn default() -> Self {
        Self {
            view: None,
            snap_to_keyframes: false,
            snap_to_other_lines: false,
            draw_keyframes: true,
            inactive_lines: 1,
            keyframes_ms: &[],
            keyframe_snap_ms: &[],
            lines: &[],
            active: -1,
            video_frame: None,
        }
    }
}

pub fn legacy_boundary_snap(
    context: &AudioSnapContext<'_>,
    ms: i32,
    range_x: i32,
    shift_held: bool,
    keysnap: bool,
    other_lines: bool,
) -> i32 {
    let Some(view) = context.view else {
        return ms;
    };
    if range_x <= 0 || view.sample_rate() <= 0 {
        return ms;
    }
    let w = view.width();
    let range_ms = (i64::from(range_x) * i64::from(view.samples()) * 1000
        / i64::from(view.sample_rate())) as i32;
    let mut boundaries = Vec::new();

    let mut snap_key = context.snap_to_keyframes;
    if shift_held {
        snap_key = !snap_key;
    }
    if snap_key && let Some(frame) = context.video_frame {
        for snap_ms in [frame.start_snap_ms, frame.end_snap_ms] {
            let x = view.x_at_ms(i64::from(snap_ms)) as i32;
            if x >= 0 && x < w {
                boundaries.push(snap_ms);
            }
        }
    }
    if snap_key && context.draw_keyframes {
        for (i, &key_ms) in context.keyframes_ms.iter().enumerate() {
            let key_x = view.x_at_ms(i64::from(key_ms)) as i32;
            if key_x >= 0 && key_x < w {
                let frame_time = context
                    .keyframe_snap_ms
                    .get(i)
                    .copied()
                    .unwrap_or(key_ms - 21);
                boundaries.push(legacy_zero_it(frame_time));
            }
        }
    }

    let mut snap_lines = context.snap_to_other_lines;
    if shift_held {
        snap_lines = !snap_lines;
    }
    if !other_lines {
        snap_lines = false;
    }
    let count = context.lines.len() as i32;
    if snap_lines
        && (context.inactive_lines == 1 || context.inactive_lines == 2)
        && context.active >= 0
        && context.active < count
    {
        let mut shade_from = 0;
        let mut shade_to = count - 1;
        if context.inactive_lines == 1 {
            shade_from = legacy_key_from_position(context.lines, context.active, -1);
            shade_to = legacy_key_from_position(context.lines, context.active, 1);
        }
        shade_from = shade_from.max(0);
        shade_to = shade_to.min(count - 1);
        for j in shade_from..=shade_to {
            if j == context.active {
                continue;
            }
            let shade = &context.lines[j as usize];
            if !shade.visible {
                continue;
            }
            let shade_x1 = view.x_at_ms(i64::from(shade.start_ms)) as i32;
            let shade_x2 = view.x_at_ms(i64::from(shade.end_ms)) as i32;
            if shade_x1 >= 0 && shade_x1 < w {
                boundaries.push(shade.start_ms);
            }
            if shade_x2 >= 0 && shade_x2 < w {
                boundaries.push(shade.end_ms);
            }
        }
    }

    let mut min_dist = range_ms + 1;
    let mut best_ms = ms;
    for boundary in boundaries {
        let adist = (ms - boundary).abs();
        if adist < min_dist {
            if keysnap && adist < 10 {
                continue;
            }
            best_ms = boundary;
            min_dist = adist;
        }
    }
    legacy_zero_it(best_ms)
}

pub fn legacy_add_lead(
    mut start_ms: i32,
    mut end_ms: i32,
    lead_in_enabled: bool,
    lead_out_enabled: bool,
    lead_in: i32,
    lead_out: i32,
) -> (i32, i32) {
    if lead_in_enabled {
        start_ms = (start_ms - lead_in).max(0);
    }
    if lead_out_enabled {
        end_ms += lead_out;
    }
    (start_ms, end_ms)
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioMouseType {
    #[default]
    Move,
    Press,
    Release,
    DoubleClick,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioMouseButton {
    #[default]
    None,
    Left,
    Right,
    Middle,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioMouse {
    pub kind: AudioMouseType,
    pub button: AudioMouseButton,
    pub x: i32,
    pub y: i32,
    pub left_held: bool,
    pub right_held: bool,
    pub middle_held: bool,
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum AudioAdjacent {
    #[default]
    None,
    Previous,
    Next,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioMouseResult {
    pub redraw: bool,
    pub focus: bool,
    pub size_cursor: Option<bool>,
    pub seek_video_ms: Option<i32>,
    pub commit: Option<bool>,
    pub adjacent: AudioAdjacent,
    pub mark_added: bool,
    pub play_end: Option<i64>,
    pub play_selection: bool,
    pub play_ms: Option<(i32, i32)>,
    pub keep_cursor: bool,
    pub hide_cursor: bool,
    pub keep_view: bool,
    pub split_target: bool,
}

pub type KaraokeMeasureFn<'a> = &'a dyn Fn(&[u16]) -> i32;

pub trait KaraokeMousePort {
    fn count(&self) -> i32;
    fn times(&self) -> &[i32];
    fn times_mut(&mut self) -> &mut [i32];
    fn current(&self) -> i32;
    fn set_current(&mut self, current: i32);
    fn set_hover(&mut self, hover: i32);
    fn hover(&self) -> i32;
    fn character(&self) -> i32;
    fn set_character(&mut self, character: i32);
    fn boundary_at(&self, x: i32, view: &AudioView) -> i32;
    fn syllable_at(&self, x: i32, view: &AudioView, start_ms: i32) -> i32;
    fn syllable_times(&self, syllable: i32, start_ms: i32) -> (i32, i32);
    fn join(&mut self, boundary: i32) -> bool;
    fn split_point_at(
        &self,
        x: i32,
        view: &AudioView,
        start_ms: i32,
        measure: Option<KaraokeMeasureFn<'_>>,
    ) -> Option<(i32, i32)>;
    fn split_syllable(&mut self, syllable: i32, character: i32, start_ms: i32) -> bool;
    fn move_start(&mut self, from_ms: i32, to_ms: i32);
}

#[derive(Default)]
pub struct AudioKaraokeMouse<'a> {
    pub karaoke: Option<&'a mut dyn KaraokeMousePort>,
    pub move_on_click: bool,
    pub measure: Option<KaraokeMeasureFn<'a>>,
    pub field_time: Option<&'a dyn Fn(i32) -> i32>,
    pub onsets_ms: &'a [i32],
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioTimingSelection {
    pub start_ms: i32,
    pub end_ms: i32,
    pub modified: bool,
}

#[derive(Debug, Clone)]
pub struct AudioTiming {
    hold: i32,
    holding: bool,
    dragging_scale: bool,
    inside: bool,
    def_cursor: bool,
    has_mark: bool,
    mark_ms: i32,
    sel_start: i64,
    sel_end: i64,
    sel_mark: i64,
    last_x: i64,
    last_drag_x: i64,
    grabbed: i32,
    start_origin: i32,
    start_carries: bool,
    press_x: i64,
    dragged: bool,
}

impl Default for AudioTiming {
    fn default() -> Self {
        Self::new()
    }
}

impl AudioTiming {
    pub fn new() -> Self {
        Self {
            hold: 0,
            holding: false,
            dragging_scale: false,
            inside: false,
            def_cursor: true,
            has_mark: false,
            mark_ms: 0,
            sel_start: 0,
            sel_end: 0,
            sel_mark: 0,
            last_x: 0,
            last_drag_x: 0,
            grabbed: -1,
            start_origin: 0,
            start_carries: false,
            press_x: 0,
            dragged: false,
        }
    }

    pub fn drawn(&mut self, view: &AudioView, selection: &AudioTimingSelection) {
        self.sel_start = view.x_at_ms(i64::from(selection.start_ms)) as i64;
        self.sel_end = view.x_at_ms(i64::from(selection.end_ms)) as i64;
        if self.has_mark {
            self.sel_mark = view.x_at_ms(i64::from(self.mark_ms)) as i64;
        }
    }

    pub fn set_mark(&mut self, ms: i32) -> bool {
        self.mark_ms = ms;
        let was = self.has_mark;
        self.has_mark = true;
        !was
    }

    pub fn lost_capture(&mut self, start_ms: i32, kara: &mut AudioKaraokeMouse<'_>) -> bool {
        let carried = self.hold == 1 && kara.karaoke.is_some() && self.start_carries;
        if self.hold == 1 && !self.start_carries {
            let from = apply_field_time(kara.field_time, self.start_origin);
            let to = apply_field_time(kara.field_time, start_ms);
            if let Some(karaoke) = kara.karaoke.as_deref_mut() {
                karaoke.move_start(from, to);
            }
        }
        self.hold = 0;
        self.holding = false;
        carried
    }

    pub fn reset(&mut self) {
        *self = Self::new();
    }

    pub fn has_mark(&self) -> bool {
        self.has_mark
    }

    pub fn mark_ms(&self) -> i32 {
        self.mark_ms
    }

    // MUST KILL: hold() is a raw int: 0 none, 1 start, 2 end, 3 from nothing, 4 mark, 5 syllable
    pub fn hold(&self) -> i32 {
        self.hold
    }

    pub fn holding(&self) -> bool {
        self.holding
    }

    pub fn grabbed(&self) -> i32 {
        self.grabbed
    }

    #[allow(clippy::too_many_arguments)]
    pub fn mouse(
        &mut self,
        event: &AudioMouse,
        view: &mut AudioView,
        selection: &mut AudioTimingSelection,
        snap: &AudioSnapContext<'_>,
        options: &AudioTimingOptions,
        scrollbar_thickness: i32,
        mut kara: AudioKaraokeMouse<'_>,
    ) -> AudioMouseResult {
        let mut result = AudioMouseResult::default();
        let x = i64::from(event.x);
        let y = i64::from(event.y);
        let w = i64::from(view.width());
        let h = i64::from(view.height());
        let has_kara = kara.karaoke.is_some();

        let mut on_scale = false;
        if x >= 0 && y >= 0 && x < w {
            if y < h {
                self.inside = true;
            } else if y < h + i64::from(view.timeline_height()) {
                on_scale = true;
            }
            if self.inside && on_scale {
                result.redraw = true;
                self.inside = false;
            }
        } else {
            self.inside = false;
        }

        let press = event.kind == AudioMouseType::Press;
        let left_down = press && event.button == AudioMouseButton::Left;
        let right_down = press && event.button == AudioMouseButton::Right;
        let middle_down = press && event.button == AudioMouseButton::Middle;
        let button_down = left_down || right_down;
        let button_up = event.kind == AudioMouseType::Release
            && matches!(
                event.button,
                AudioMouseButton::Left | AudioMouseButton::Right
            );
        let control_only = event.ctrl && !event.alt && !event.shift;
        if button_down || middle_down {
            result.focus = true;
        }
        if let Some(karaoke) = kara.karaoke.as_deref_mut() {
            karaoke.set_hover(-1);
        }

        if button_up && self.holding {
            self.holding = false;
        }
        if ((left_down && control_only) || middle_down) && !on_scale {
            result.seek_video_ms = Some(view.ms_at_x(x));
            result.redraw = true;
        }
        if button_down && !self.holding {
            self.holding = true;
        }
        if button_down {
            self.press_x = x;
            self.dragged = false;
        } else if x != self.press_x {
            self.dragged = true;
        }

        if (self.hold == 0 && on_scale) || self.dragging_scale {
            result.size_cursor = Some(false);
            if right_down {
                result.mark_added = self.set_mark(view.ms_at_x(x));
                result.redraw = true;
                return result;
            }
            if left_down {
                self.last_drag_x = x;
                self.dragging_scale = true;
            } else if self.holding {
                let delta = self.last_drag_x - x;
                self.last_drag_x = x;
                view.update_position(view.position() + delta, false, scrollbar_thickness);
                result.redraw = true;
                return result;
            } else {
                self.dragging_scale = false;
            }
        }

        if !self.inside && self.hold == 0 {
            return result;
        }

        if !(event.ctrl && !event.alt && self.hold == 0) {
            let mut updated = false;
            if let Some(karaoke) = kara.karaoke.as_deref_mut() {
                karaoke.set_character(-1);
            }
            if self.hold == 0 {
                self.grabbed = -1;
                if self.has_mark && (x - self.sel_mark).abs() < 6 {
                    result.size_cursor = Some(true);
                    self.def_cursor = false;
                    if button_down {
                        self.hold = 4;
                    }
                } else if (x - self.sel_start).abs() < 6 {
                    result.size_cursor = Some(true);
                    self.def_cursor = false;
                    if button_down {
                        self.hold = 1;
                        self.start_origin = selection.start_ms;
                        self.start_carries = right_down;
                    }
                } else if has_kara && y > i64::from(KARAOKE_ROW_HEIGHT) {
                    let karaoke = kara.karaoke.as_deref_mut().expect("checked");
                    self.grabbed = karaoke.boundary_at(x as i32, view);
                    if self.grabbed < 0 {
                        let tmpsyl = karaoke.syllable_at(x as i32, view, selection.start_ms);
                        let has_syl = tmpsyl >= 0;
                        let current = karaoke.current();
                        if kara.move_on_click
                            && has_syl
                            && !(tmpsyl < current - 1 || tmpsyl > current + 1)
                            && (left_down || right_down)
                        {
                            self.grabbed = if tmpsyl < current {
                                current - 1
                            } else {
                                current
                            };
                            self.hold = 5;
                        } else if left_down && tmpsyl >= 0 {
                            karaoke.set_current(tmpsyl);
                            updated = true;
                        } else if (x - self.sel_end).abs() < 6 {
                            result.size_cursor = Some(true);
                            self.def_cursor = false;
                            if left_down {
                                self.hold = 2;
                            } else if right_down {
                                let last = karaoke.times().len() as i32 - 1;
                                karaoke.set_current(last);
                                self.grabbed = last;
                                self.hold = 5;
                            }
                            result.keep_cursor = true;
                            return result;
                        }
                        if !self.def_cursor {
                            result.size_cursor = Some(false);
                            self.def_cursor = true;
                        }
                    } else {
                        result.size_cursor = Some(true);
                        self.def_cursor = false;
                        if middle_down || (event.shift && left_down) {
                            if karaoke.join(self.grabbed) {
                                result.commit = Some(false);
                            }
                            result.redraw = true;
                            result.keep_cursor = true;
                            return result;
                        }
                        if button_down {
                            self.hold = 5;
                        }
                    }
                } else if has_kara {
                    let karaoke = kara.karaoke.as_deref_mut().expect("checked");
                    if let Some((hover, ch)) =
                        karaoke.split_point_at(x as i32, view, selection.start_ms, kara.measure)
                    {
                        karaoke.set_hover(hover);
                        karaoke.set_character(ch);
                        result.split_target = true;
                        let start_ft = apply_field_time(kara.field_time, selection.start_ms);
                        if left_down && karaoke.split_syllable(hover, ch, start_ft) {
                            karaoke.set_current(hover);
                            result.commit = Some(false);
                            result.keep_view = true;
                        }
                        if !self.def_cursor {
                            result.size_cursor = Some(false);
                            self.def_cursor = true;
                        }
                    } else if (x - self.sel_end).abs() < 6 {
                        karaoke.set_hover(-1);
                        result.size_cursor = Some(true);
                        self.def_cursor = false;
                        if button_down {
                            self.hold = 2;
                        }
                    } else {
                        karaoke.set_hover(-1);
                        let bx = karaoke.syllable_at(x as i32, view, selection.start_ms);
                        if left_down && bx >= 0 {
                            karaoke.set_current(bx);
                            updated = true;
                        }
                        if !self.def_cursor {
                            result.size_cursor = Some(false);
                            self.def_cursor = true;
                        }
                    }
                } else if (x - self.sel_end).abs() < 6 {
                    result.size_cursor = Some(true);
                    self.def_cursor = false;
                    if button_down {
                        self.hold = 2;
                    }
                } else if button_down {
                    self.hold = if left_down { 3 } else { 2 };
                    self.last_x = x;
                } else if !self.def_cursor {
                    result.size_cursor = Some(false);
                    self.def_cursor = true;
                }
            }

            let valid_grab = |k: &Option<&mut dyn KaraokeMousePort>, grabbed: i32| -> bool {
                k.as_deref()
                    .is_some_and(|k| grabbed >= 0 && grabbed < k.count())
            };

            if self.hold != 0 {
                if button_up {
                    if self.grabbed == -1 {
                        selection.start_ms = legacy_zero_it(selection.start_ms.max(0));
                        selection.end_ms = legacy_zero_it(selection.end_ms.max(0));
                        self.sel_start = self.sel_start.max(0);
                        self.sel_end = self.sel_end.max(0);
                        if self.hold == 2 && event.alt {
                            result.adjacent = AudioAdjacent::Next;
                        } else if (self.hold == 1 || self.hold == 3) && event.alt {
                            result.adjacent = AudioAdjacent::Previous;
                        }
                    }
                    if valid_grab(&kara.karaoke, self.grabbed) {
                        let karaoke = kara.karaoke.as_deref_mut().expect("checked");
                        let last = karaoke.count() - 1;
                        let g = self.grabbed as usize;
                        let prev = if self.grabbed == 0 {
                            selection.start_ms
                        } else {
                            karaoke.times()[g - 1]
                        };
                        let next = if self.grabbed == last {
                            selection.end_ms
                        } else {
                            karaoke.times()[g + 1]
                        };
                        let newpos = onset_snap_if_dragging(
                            kara.onsets_ms,
                            self.dragged,
                            self.hold,
                            view,
                            x,
                            legacy_zero_it(view.ms_at_x(x)),
                            prev,
                            next,
                        );
                        karaoke.times_mut()[g] = newpos.min(next).max(prev);
                        karaoke.set_current(self.grabbed);
                    }
                    if self.hold == 1 && has_kara && !self.start_carries {
                        let from = apply_field_time(kara.field_time, self.start_origin);
                        let to = apply_field_time(kara.field_time, selection.start_ms);
                        kara.karaoke
                            .as_deref_mut()
                            .expect("checked")
                            .move_start(from, to);
                    }
                    if self.hold != 4 {
                        result.commit = Some(self.hold == 2);
                    }
                    self.hold = 0;
                    return result;
                }
                if self.hold == 4 {
                    self.mark_ms = view.ms_at_x(x);
                    updated = true;
                }
                if self.hold == 3 {
                    if left_down {
                        selection.start_ms = legacy_boundary_snap(
                            snap,
                            view.ms_at_x(x),
                            16,
                            event.shift,
                            false,
                            !event.alt,
                        );
                    } else if right_down {
                        selection.end_ms = view.ms_at_x(x);
                    }
                    updated = true;
                    selection.modified = true;
                    if event.left_held
                        && (x - self.last_x).abs() > i64::from(options.start_drag_sensitivity)
                    {
                        self.sel_start = self.last_x;
                        self.sel_end = x;
                        selection.start_ms = legacy_boundary_snap(
                            snap,
                            view.ms_at_x(self.last_x),
                            16,
                            event.shift,
                            false,
                            !event.alt,
                        );
                        selection.end_ms = view.ms_at_x(x);
                        self.hold = 2;
                    }
                }
                if self.hold == 1 && x != self.sel_start {
                    let snapped = legacy_boundary_snap(
                        snap,
                        view.ms_at_x(x),
                        16,
                        event.shift,
                        false,
                        !event.alt,
                    );
                    self.sel_start = view.x_at_ms(i64::from(snapped)) as i64;
                    if has_kara && (event.right_held || right_down) {
                        let addtime = apply_field_time(kara.field_time, snapped)
                            - apply_field_time(kara.field_time, selection.start_ms);
                        let karaoke = kara.karaoke.as_deref_mut().expect("checked");
                        let sizes = (karaoke.count() - 1).max(0) as usize;
                        let times = karaoke.times_mut();
                        for i in 0..sizes {
                            times[i] += addtime;
                            if times[i] > times[i + 1] {
                                times[i] = times[i + 1];
                            }
                        }
                    }
                    selection.start_ms = snapped;
                    updated = true;
                    selection.modified = true;
                }
                if self.hold == 2 && x != self.sel_end {
                    let snapped = legacy_boundary_snap(
                        snap,
                        view.ms_at_x(x),
                        16,
                        event.shift,
                        false,
                        !event.alt,
                    );
                    self.sel_end = view.x_at_ms(i64::from(snapped)) as i64;
                    selection.end_ms = snapped;
                    updated = true;
                    selection.modified = true;
                }
                if self.hold == 5 && valid_grab(&kara.karaoke, self.grabbed) {
                    let karaoke = kara.karaoke.as_deref_mut().expect("checked");
                    let count = karaoke.count();
                    let sizes = (count - 1) as usize;
                    let g = self.grabbed as usize;
                    let prev = if self.grabbed == 0 {
                        selection.start_ms
                    } else {
                        karaoke.times()[g - 1]
                    };
                    let next = if g == sizes {
                        2_147_483_646
                    } else {
                        karaoke.times()[g + 1]
                    };
                    let newpos = onset_snap_if_dragging(
                        kara.onsets_ms,
                        self.dragged,
                        self.hold,
                        view,
                        x,
                        legacy_zero_it(view.ms_at_x(x)),
                        prev,
                        next,
                    );
                    let times = karaoke.times_mut();
                    let prevpos = times[g];
                    times[g] = newpos.min(next).max(prev);
                    if g == sizes && (left_down || event.left_held) {
                        selection.end_ms = times[g];
                    } else if (right_down || event.right_held) && g != sizes {
                        let addtime = times[g] - prevpos;
                        for i in (g + 1)..sizes {
                            times[i] = legacy_zero_it(times[i] + addtime);
                            if times[i] > times[i + 1] {
                                times[i] = times[i + 1];
                            }
                        }
                        selection.end_ms = times[sizes];
                    }
                    updated = true;
                }
            }
            if updated {
                result.play_end = if valid_grab(&kara.karaoke, self.grabbed) {
                    let t =
                        kara.karaoke.as_deref().expect("checked").times()[self.grabbed as usize];
                    Some(view.sample_at_ms(i64::from(t)))
                } else {
                    Some(view.sample_at_x(self.sel_end as i32))
                };
                result.redraw = true;
                return result;
            }
        } else {
            self.hold = 0;
        }

        if right_down && let Some(karaoke) = kara.karaoke.as_deref_mut() {
            result.focus = true;
            let syl = karaoke.syllable_at(x as i32, view, selection.start_ms);
            if syl >= 0 {
                result.play_ms = Some(karaoke.syllable_times(syl, selection.start_ms));
                karaoke.set_current(syl);
                result.redraw = true;
            }
        }

        if event.kind == AudioMouseType::DoubleClick && event.button == AudioMouseButton::Middle {
            result.focus = true;
            result.play_selection = true;
        }
        if kara.karaoke.as_deref().is_some_and(|k| k.character() != -1) {
            result.hide_cursor = true;
        }
        result
    }
}

fn apply_field_time(field_time: Option<&dyn Fn(i32) -> i32>, ms: i32) -> i32 {
    match field_time {
        Some(f) => f(ms),
        None => ms,
    }
}

#[allow(clippy::too_many_arguments)]
fn onset_snap_if_dragging(
    onsets_ms: &[i32],
    dragged: bool,
    hold: i32,
    view: &AudioView,
    x: i64,
    ms: i32,
    low: i32,
    high: i32,
) -> i32 {
    if onsets_ms.is_empty() || !dragged || hold != 5 {
        return ms;
    }
    let columns = (view.ms_at_x(x + 16) - view.ms_at_x(x)).abs();
    snap_to_onset(onsets_ms, ms, ONSET_SNAP_WINDOW_MS.min(columns), low, high)
}

pub fn field_precision_time(format: SubtitleFormat, ms: i64) -> i64 {
    let ms = ms.max(0);
    match format {
        SubtitleFormat::Ass | SubtitleFormat::PlainText => (ms / 10) * 10,
        SubtitleFormat::TmPlayer => (ms / 1000) * 1000,
        SubtitleFormat::Mpl2 => ((ms as f32) * (10.0f32 / 1000.0f32)).ceil() as i64 * 100,
        _ => ms,
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MicroDvdTime {
    pub frame: i64,
    pub ms: i64,
}

fn mul_div_ceil(a: i64, b: i64, c: i64, d: i64) -> Option<i64> {
    if c <= 0 || d <= 0 {
        return None;
    }
    let num = i128::from(a).checked_mul(i128::from(b))?;
    let den = i128::from(c).checked_mul(i128::from(d))?;
    let q = if num >= 0 {
        num.checked_add(den - 1)? / den
    } else {
        num / den
    };
    i64::try_from(q).ok()
}

pub fn micro_dvd_frame_time(frame: i64, rate: Option<FrameRate>) -> Option<DocumentTime> {
    let rate = rate?;
    if rate.numerator <= 0 || rate.denominator <= 0 {
        return None;
    }
    let frame_den = i128::from(frame).checked_mul(i128::from(rate.denominator))?;
    let us_num = frame_den.checked_mul(1_000_000)?;
    let den = i128::from(rate.numerator);
    let doubled = us_num.checked_mul(2)?;
    let us = if doubled >= 0 {
        doubled.checked_add(den)? / (den * 2)
    } else {
        doubled.checked_sub(den)? / (den * 2)
    };
    Some(DocumentTime::from_microseconds(i64::try_from(us).ok()?))
}

pub fn micro_dvd_field_time(ms: i64, rate: Option<FrameRate>) -> Option<MicroDvdTime> {
    let rate = rate?;
    if rate.numerator <= 0 || rate.denominator <= 0 {
        return None;
    }
    let ms = ms.max(0);
    let frame = mul_div_ceil(
        ms.checked_mul(1000)?,
        rate.numerator,
        rate.denominator,
        1_000_000,
    )?;
    let time = micro_dvd_frame_time(frame, Some(rate))?;
    Some(MicroDvdTime {
        frame,
        ms: time.microseconds() / 1000,
    })
}

pub fn legacy_field_time(format: SubtitleFormat, ms: i32) -> i32 {
    field_precision_time(format, i64::from(ms)) as i32
}

/// What a time becomes once a document's own time format has stored it.
#[derive(Debug, Clone, Copy)]
pub struct AudioFieldTime {
    format: SubtitleFormat,
    frame_rate: Option<FrameRate>,
}

impl AudioFieldTime {
    pub fn of(document: &SubtitleDocument) -> Self {
        let parts = document.parts();
        Self {
            format: parts.format,
            frame_rate: parts.frame_rate,
        }
    }

    pub fn at(&self, ms: i32) -> i32 {
        if self.format == SubtitleFormat::MicroDvd
            && let Some(frame) = micro_dvd_field_time(i64::from(ms), self.frame_rate)
        {
            return frame.ms as i32;
        }
        legacy_field_time(self.format, ms)
    }
}

pub fn committed_audio_time(document: &SubtitleDocument, ms: i32) -> i32 {
    AudioFieldTime::of(document).at(ms)
}

pub type KeepSyllablesFn<'a> = &'a dyn Fn(&[u8], i32, i32, i32) -> Option<Vec<u8>>;

pub struct AudioCommitRequest<'a> {
    pub start_ms: i32,
    pub end_ms: i32,
    pub save: bool,
    pub next_line: bool,
    pub holding: bool,
    pub adjacent: AudioAdjacent,
    pub karaoke_text: Option<Vec<u8>>,
    pub duration: bool,
    pub step_name: Option<&'a str>,
    pub active_only: bool,
    pub append_duration_ms: i32,
    pub keep_syllables: Option<KeepSyllablesFn<'a>>,
}

impl Default for AudioCommitRequest<'_> {
    fn default() -> Self {
        Self {
            start_ms: 0,
            end_ms: 0,
            save: true,
            next_line: false,
            holding: false,
            adjacent: AudioAdjacent::None,
            karaoke_text: None,
            duration: true,
            step_name: None,
            active_only: false,
            append_duration_ms: 5000,
            keep_syllables: None,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AudioCommitOutcome {
    pub stepped: bool,
    pub next: Option<LineId>,
}

fn ms_time(ms: i64) -> DocumentTime {
    DocumentTime::from_microseconds(ms * 1000)
}

fn time_ms(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

pub fn commit_audio_times(
    session: &mut DocumentSession,
    request: &AudioCommitRequest<'_>,
    shown: Option<&dyn Fn(LineId) -> bool>,
) -> Result<AudioCommitOutcome, CommandRefusal> {
    let mut outcome = AudioCommitOutcome::default();
    let Some(active) = session.selection().active else {
        return Ok(outcome);
    };

    let lines: Vec<SharedLine> = session.document().lines().cloned().collect();
    let Some(active_key) = lines.iter().position(|l| l.id == active) else {
        return Ok(outcome);
    };

    let mut spans = Vec::with_capacity(lines.len());
    for line in &lines {
        spans.push(AudioLineSpan {
            start_ms: time_ms(line.start.value) as i32,
            end_ms: time_ms(line.end.value) as i32,
            visible: shown.is_none_or(|f| f(line.id)),
        });
    }

    let format = session.document().parts().format;
    let frame_rate = session.document().parts().frame_rate;
    let mut start = ms_time(i64::from(legacy_field_time(format, request.start_ms)));
    let mut end = ms_time(i64::from(legacy_field_time(format, request.end_ms)));
    let current: Line = if session.draft_line() == Some(active) {
        session
            .draft_record()
            .unwrap_or_else(|| (*lines[active_key]).clone())
    } else {
        (*lines[active_key]).clone()
    };

    let mut fields = DraftChange::default();
    let mut start_frame = current.start_frame();
    let mut end_frame = current.end_frame();
    if format == SubtitleFormat::MicroDvd {
        if let Some(s) = micro_dvd_field_time(i64::from(request.start_ms), frame_rate) {
            start_frame = Some(s.frame);
            start = ms_time(s.ms);
        }
        if let Some(e) = micro_dvd_field_time(i64::from(request.end_ms), frame_rate) {
            end_frame = Some(e.frame);
            end = ms_time(e.ms);
        }
    }
    if current.start.value != start {
        fields.start = Some(start);
    }
    if current.end.value != end {
        fields.end = Some(end);
    }
    if start_frame != current.start_frame() {
        fields.start_frame = Some(start_frame);
    }
    if end_frame != current.end_frame() {
        fields.end_frame = Some(end_frame);
    }
    let tl_mode = session.document().script_info(b"TLMode") == Some(b"Yes");
    if let Some(ref kara_text) = request.karaoke_text {
        if tl_mode {
            fields.translation = Some(kara_text.clone());
        } else {
            fields.text = Some(kara_text.clone());
        }
    } else if fields.start.is_some() && session.selection().selected.len() < 2 {
        let from = time_ms(current.start.value) as i32;
        let to = time_ms(start) as i32;
        let end_ms = time_ms(current.end.value) as i32;
        let keep = |bytes: &[u8]| -> Option<Vec<u8>> {
            if let Some(keep_fn) = request.keep_syllables {
                keep_fn(bytes, from, to, end_ms)
            } else {
                crate::audio_karaoke::karaoke_keep_syllables_utf8(bytes, from, to, end_ms)
            }
        };
        if let Some(kept) = keep(&current.text) {
            fields.text = Some(kept);
        }
        if let Some(kept) = keep(current.translation()) {
            fields.translation = Some(kept);
        }
    }

    let has_field_edit = fields.start.is_some()
        || fields.end.is_some()
        || fields.start_frame.is_some()
        || fields.end_frame.is_some()
        || fields.text.is_some()
        || fields.translation.is_some();
    if has_field_edit && !session.edit_draft(active, &fields) {
        return Err(if session.is_read_only() {
            CommandRefusal::ReadOnly
        } else if session.edit_lock(active).is_some() {
            CommandRefusal::LockedLines
        } else {
            CommandRefusal::Protected
        });
    }
    if request.active_only && session.draft_line() == Some(active) {
        session.keep_draft_fields_to_its_line(&fields);
    }

    let adjacent = if request.adjacent != AudioAdjacent::None {
        let delta = if request.adjacent == AudioAdjacent::Next {
            1
        } else {
            -1
        };
        let key = legacy_key_from_position_or_none(&spans, active_key as i32, delta);
        if key >= 0 {
            Some(lines[key as usize].id)
        } else {
            None
        }
    } else {
        None
    };

    let version = session.next_change_version();
    let move_adjacent = |d: &mut SubtitleDocument| {
        let Some(adj_id) = adjacent else {
            return;
        };
        let Some(existing) = d.line(adj_id) else {
            return;
        };
        let mut l = (**existing).clone();
        if request.adjacent == AudioAdjacent::Next {
            l.start.value = ms_time(i64::from(request.end_ms.max(0)));
            if l.end.value < l.start.value {
                l.end.value = ms_time(i64::from((request.end_ms + 5000).max(0)));
            }
        } else {
            l.end.value = ms_time(i64::from(request.start_ms.max(0)));
            if l.end.value < l.start.value {
                l.start.value = ms_time(i64::from((request.start_ms - 5000).max(0)));
            }
        }
        l.edited = true;
        l.change_version = version;
        d.replace_line(SharedLine::new(l));
    };

    if !request.save {
        if let Some(adj_id) = adjacent {
            let mut touches = BTreeSet::new();
            touches.insert(adj_id);
            let cmd = Command::new(
                b"Changing time on audio spectrum".to_vec(),
                session.revision(),
                touches,
                false,
                |d| {
                    move_adjacent(d);
                    true
                },
            );
            session.run(cmd)?;
            outcome.stepped = true;
        }
        return Ok(outcome);
    }

    let draft = session.draft_change().map(|(id, c)| (id, c.clone()));
    let mut record = None;
    if let Some((draft_id, _)) = draft
        && draft_id == active
    {
        if session.draft_problem().is_some()
            && session.invalid_commit_policy() == InvalidCommitPolicy::Block
        {
            return Err(CommandRefusal::InvalidDraft);
        }
        record = session.draft_record();
    }

    let line = &*lines[active_key];
    let text_changed = record
        .as_ref()
        .is_some_and(|r| r.text != line.text || (request.karaoke_text.is_some() && !tl_mode));
    let translation_changed = record.as_ref().is_some_and(|r| {
        r.translation() != line.translation() || (request.karaoke_text.is_some() && tl_mode)
    });
    let start_changed = record
        .as_ref()
        .is_some_and(|r| r.start.value != line.start.value);
    let end_changed = record
        .as_ref()
        .is_some_and(|r| r.end.value != line.end.value);
    let margin_l_changed = record
        .as_ref()
        .is_some_and(|r| r.margin_left.value != line.margin_left.value);
    let margin_r_changed = record
        .as_ref()
        .is_some_and(|r| r.margin_right.value != line.margin_right.value);
    let margin_v_changed = record
        .as_ref()
        .is_some_and(|r| r.margin_vertical.value != line.margin_vertical.value);
    let comment_changed = record.as_ref().is_some_and(|r| r.comment != line.comment);
    let layer_changed = record
        .as_ref()
        .is_some_and(|r| r.layer.value != line.layer.value);
    let style_changed = record.as_ref().is_some_and(|r| r.style != line.style);
    let actor_changed = record.as_ref().is_some_and(|r| r.actor != line.actor);
    let effect_changed = record.as_ref().is_some_and(|r| r.effect != line.effect);
    let frames_changed = record.as_ref().is_some_and(|r| {
        r.start_frame() != line.start_frame() || r.end_frame() != line.end_frame()
    });
    let cells = text_changed
        || translation_changed
        || start_changed
        || end_changed
        || margin_l_changed
        || margin_r_changed
        || margin_v_changed
        || comment_changed
        || layer_changed
        || style_changed
        || actor_changed
        || effect_changed
        || frames_changed;

    let mut targets = Vec::new();
    let selected = &session.selection().selected;
    if selected.len() < 2 {
        targets.push(active);
    } else {
        for l in &lines {
            if selected.contains(&l.id) {
                targets.push(l.id);
            }
        }
    }

    let mut append = false;
    let mut next = None;
    if request.next_line && !request.holding {
        let key = legacy_key_from_position_or_none(&spans, active_key as i32, 1);
        if key >= 0 {
            next = Some(lines[key as usize].id);
        } else {
            append = true;
        }
    }

    if !cells && adjacent.is_none() && !append {
        outcome.next = next;
        return Ok(outcome);
    }

    let mut touches: BTreeSet<LineId> = targets.iter().copied().collect();
    if let Some(adj_id) = adjacent {
        touches.insert(adj_id);
    }
    if append && let Some(last) = lines.last() {
        touches.insert(last.id);
    }
    let saved = draft.clone();
    let own = if record.is_some() {
        session.draft_own_fields().cloned().unwrap_or_default()
    } else {
        DraftChange::default()
    };
    if draft.as_ref().is_some_and(|(id, _)| *id == active) {
        session.discard_draft();
    }

    let mut added: Option<LineId> = None;
    let step_name = if append {
        "Adding a new line"
    } else {
        request
            .step_name
            .unwrap_or("Changing time on audio spectrum")
    };
    let append_duration_ms = request.append_duration_ms;

    let ran = session.run(Command::new(
        step_name.as_bytes().to_vec(),
        session.revision(),
        touches,
        false,
        |d| {
            move_adjacent(d);
            if let Some(ref rec) = record {
                for &target in &targets {
                    let Some(existing) = d.line(target) else {
                        continue;
                    };
                    let mut l = (**existing).clone();
                    let other = target != active;
                    if text_changed && !(other && own.text.is_some()) {
                        l.text = rec.text.clone();
                    }
                    if translation_changed && !(other && own.translation.is_some()) {
                        l.set_translation(rec.translation().to_vec());
                    }
                    if start_changed && !(other && own.start.is_some()) {
                        l.start.value = rec.start.value;
                    }
                    if end_changed && !(other && own.end.is_some()) {
                        l.end.value = rec.end.value;
                    }
                    if margin_l_changed && !(other && own.margin_left.is_some()) {
                        l.margin_left.value = rec.margin_left.value.clamp(0, MARGIN_MAX);
                    }
                    if margin_r_changed && !(other && own.margin_right.is_some()) {
                        l.margin_right.value = rec.margin_right.value.clamp(0, MARGIN_MAX);
                    }
                    if margin_v_changed && !(other && own.margin_vertical.is_some()) {
                        l.margin_vertical.value = rec.margin_vertical.value.clamp(0, MARGIN_MAX);
                    }
                    if comment_changed && !(other && own.comment.is_some()) {
                        l.comment = rec.comment;
                    }
                    if layer_changed && !(other && own.layer.is_some()) {
                        l.layer.value = rec.layer.value;
                    }
                    if style_changed && !(other && own.style.is_some()) {
                        l.style = rec.style.clone();
                    }
                    if actor_changed && !(other && own.actor.is_some()) {
                        l.actor = rec.actor.clone();
                    }
                    if effect_changed && !(other && own.effect.is_some()) {
                        l.effect = rec.effect.clone();
                    }
                    if frames_changed {
                        if !(other && own.start_frame.is_some()) {
                            l.set_start_frame(rec.start_frame());
                        }
                        if !(other && own.end_frame.is_some()) {
                            l.set_end_frame(rec.end_frame());
                        }
                    }
                    l.edited = true;
                    l.change_version = version;
                    d.replace_line(SharedLine::new(l));
                }
            }
            if append {
                let now: Vec<SharedLine> = d.lines().cloned().collect();
                let mut shown_before = 0usize;
                for span in spans.iter().take(spans.len().saturating_sub(1)) {
                    if span.visible {
                        shown_before += 1;
                    }
                }
                // MUST KILL: NextLine copies the Line at index shown_before, not the last shown Line
                let mut copy = (*now[shown_before]).clone();
                let eend = copy.end.value;
                copy.start.value = eend;
                copy.end.value = DocumentTime::from_microseconds(
                    eend.microseconds() + i64::from(append_duration_ms) * 1000,
                );
                copy.text.clear();
                copy.clear_translation();
                copy.change_version = version;
                if d.parts().format == SubtitleFormat::MicroDvd {
                    let prev_end = copy.end_frame();
                    copy.set_start_frame(prev_end);
                    copy.set_end_frame(None);
                    if let Some(rate) = d.parts().frame_rate
                        && let Some(frame) = mul_div_ceil(
                            copy.end.value.microseconds(),
                            rate.numerator,
                            rate.denominator,
                            1_000_000,
                        )
                    {
                        copy.set_end_frame(Some(frame));
                    }
                }
                if let Some(last) = now.last() {
                    added = d.insert_line_after(last.id, &SharedLine::new(copy));
                }
                return added.is_some();
            }
            true
        },
    ));

    if let Err(err) = ran {
        if let Some((draft_id, draft_change)) = saved
            && draft_id == active
        {
            session.edit_draft(draft_id, &draft_change);
        }
        return Err(err);
    }

    outcome.stepped = true;
    outcome.next = if append { added } else { next };
    Ok(outcome)
}

#[cfg(test)]
mod tests {

    use std::sync::Arc;

    use hikari_ass::load_ass;
    use hikari_document::{
        DocumentParts, DocumentSession, Line, LineId, SharedLine, SubtitleDocument, SubtitleFormat,
    };
    use hikari_subtitle::{
        FrameRate, Provenance, Record, Section, SectionKind, Sections, TextEncoding, TimeField,
    };

    use super::*;

    use crate::audio_karaoke::{AudioKaraoke, KaraokeLine};
    use crate::karaoke_split::to_u16;
    use crate::timebase::{LegacyTimebase, audio_video_frame};

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 16);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    fn load_doc(text: &str) -> SubtitleDocument {
        let loaded = load_ass(text.as_bytes());
        DocumentSession::from_loaded(loaded).document().clone()
    }

    fn load_microdvd_25(entries: &[(i64, i64, &str)]) -> SubtitleDocument {
        let rate = FrameRate {
            numerator: 25,
            denominator: 1,
            provenance: Provenance::Exact,
        };
        let mut records = Vec::new();
        for (idx, &(sf, ef, text)) in entries.iter().enumerate() {
            let start_t = micro_dvd_frame_time(sf, Some(rate)).unwrap();
            let end_t = micro_dvd_frame_time(ef, Some(rate)).unwrap();
            let line = Line {
                id: LineId((idx + 1) as u64),
                start: TimeField::empty(start_t),
                end: TimeField::empty(end_t),
                text: text.as_bytes().to_vec(),
                ..Line::default()
            }
            .with_frames(Some(sf), Some(ef));
            records.push(Record::Line(SharedLine::new(line)));
        }
        let section = Section {
            kind: SectionKind::Events,
            header: b"[Events]".to_vec(),
            header_span: Default::default(),
            records: hikari_subtitle::Chunked::from(records),
        };
        SubtitleDocument::new(DocumentParts {
            source: Arc::from([]),
            encoding: TextEncoding::Utf8,
            format: SubtitleFormat::MicroDvd,
            sections: Sections::from(vec![section]),
            extradata: Vec::new(),
            next_line_id: (entries.len() + 1) as u64,
            frame_rate: Some(rate),
            native: None,
        })
    }

    struct TimingFixture {
        view: AudioView,
        lines: Vec<AudioLineSpan>,
        snap_to_keyframes: bool,
        snap_to_other_lines: bool,
        draw_keyframes: bool,
        inactive_lines: i32,
        keyframes_ms: Vec<i32>,
        keyframe_snap_ms: Vec<i32>,
        active: i32,
        video_frame: Option<AudioVideoFrame>,
    }

    impl TimingFixture {
        fn new() -> Self {
            let view = minute_view();
            Self {
                view,
                lines: vec![
                    AudioLineSpan::new(1000, 2000, true),
                    AudioLineSpan::new(3000, 6000, true),
                    AudioLineSpan::new(6500, 8000, true),
                ],
                snap_to_keyframes: false,
                snap_to_other_lines: false,
                draw_keyframes: true,
                inactive_lines: 1,
                keyframes_ms: Vec::new(),
                keyframe_snap_ms: Vec::new(),
                active: 1,
                video_frame: None,
            }
        }

        fn snap_ctx(&self) -> AudioSnapContext<'_> {
            AudioSnapContext {
                view: Some(&self.view),
                snap_to_keyframes: self.snap_to_keyframes,
                snap_to_other_lines: self.snap_to_other_lines,
                draw_keyframes: self.draw_keyframes,
                inactive_lines: self.inactive_lines,
                keyframes_ms: &self.keyframes_ms,
                keyframe_snap_ms: &self.keyframe_snap_ms,
                lines: &self.lines,
                active: self.active,
                video_frame: self.video_frame,
            }
        }
    }

    #[test]
    fn a_line_start_drag_leaves_the_syllable_hovered_before_it() {
        let mut view = minute_view();
        let mut karaoke = AudioKaraoke::new();
        karaoke.split_tags(
            &KaraokeLine {
                text: to_u16("{\\k100}ka{\\k100}ze{\\k100}no"),
                start_ms: 3000,
                end_ms: 6000,
            },
            None,
        );
        let before = karaoke.times().to_vec();
        let mut selection = AudioTimingSelection {
            start_ms: 3000,
            end_ms: 6000,
            modified: false,
        };
        let mut timing = AudioTiming::new();
        timing.drawn(&view, &selection);
        let boundary = view.x_at_ms(i64::from(before[0])) as i32;
        let start = view.x_at_ms(3000) as i32;
        let below_row = KARAOKE_ROW_HEIGHT + 30;
        let mut send = |kind, button, x, y| {
            timing.mouse(
                &AudioMouse {
                    kind,
                    button,
                    x,
                    y,
                    alt: true,
                    ..AudioMouse::default()
                },
                &mut view,
                &mut selection,
                &AudioSnapContext::default(),
                &AudioTimingOptions::default(),
                16,
                AudioKaraokeMouse {
                    karaoke: Some(&mut karaoke),
                    ..AudioKaraokeMouse::default()
                },
            )
        };
        let hovered = send(
            AudioMouseType::Move,
            AudioMouseButton::None,
            boundary,
            below_row,
        );
        assert_eq!(hovered.size_cursor, Some(true));
        send(AudioMouseType::Move, AudioMouseButton::None, boundary, 10);
        send(AudioMouseType::Press, AudioMouseButton::Left, start, 10);
        let released = send(AudioMouseType::Release, AudioMouseButton::Left, start, 10);
        assert_eq!(released.commit, Some(false));
        assert_eq!(released.adjacent, AudioAdjacent::Previous);
        assert_eq!(karaoke.times(), before);
    }

    #[test]
    fn key_from_position_without_the_safe_fallbacks() {
        let lines = [
            AudioLineSpan::new(0, 1, true),
            AudioLineSpan::new(0, 1, false),
            AudioLineSpan::new(0, 1, true),
            AudioLineSpan::new(0, 1, false),
        ];
        assert_eq!(legacy_key_from_position_or_none(&lines, 0, 1), 2);
        assert_eq!(legacy_key_from_position_or_none(&lines, 2, 1), -1);
        assert_eq!(legacy_key_from_position_or_none(&lines, 2, -1), 0);
        assert_eq!(legacy_key_from_position_or_none(&lines, 0, -1), 0);
        assert_eq!(legacy_key_from_position_or_none(&lines, 1, -1), 0);
        let hidden = [
            AudioLineSpan::new(0, 1, false),
            AudioLineSpan::new(0, 1, true),
        ];
        assert_eq!(legacy_key_from_position_or_none(&hidden, 1, -1), -1);
        assert_eq!(legacy_key_from_position(&lines, 2, 1), 2);
    }

    #[test]
    fn lead_in_stops_at_zero_lead_out_does_not() {
        assert_eq!(
            legacy_add_lead(1000, 2000, true, false, 200, 300),
            (800, 2000)
        );
        assert_eq!(legacy_add_lead(150, 2000, true, false, 200, 300), (0, 2000));
        assert_eq!(
            legacy_add_lead(1000, 2000, false, true, 200, 300),
            (1000, 2300)
        );
        assert_eq!(legacy_add_lead(1000, 2000, true, true, 15, 7), (985, 2007));
    }

    #[test]
    fn field_times_keep_the_formats_precision() {
        assert_eq!(legacy_field_time(SubtitleFormat::Ass, 1239), 1230);
        assert_eq!(legacy_field_time(SubtitleFormat::TmPlayer, 1999), 1000);
        assert_eq!(legacy_field_time(SubtitleFormat::Srt, 1239), 1239);
        assert_eq!(legacy_field_time(SubtitleFormat::Ass, -50), 0);
        assert_eq!(legacy_zero_it(-15), -10);
    }

    #[test]
    fn the_committed_time_is_the_one_the_field_keeps() {
        assert_eq!(committed_audio_time(&load_doc("[Events]\n"), 999), 990);
        let document = load_microdvd_25(&[(25, 50, "text")]);
        assert_eq!(document.parts().format, SubtitleFormat::MicroDvd);
        assert_eq!(committed_audio_time(&document, 1001), 1040);
        assert_eq!(committed_audio_time(&document, 1000), 1000);
    }

    #[test]
    fn snap_is_off_by_default_and_still_drops_the_milliseconds() {
        let f = TimingFixture::new();
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 1234, 16, false, false, true),
            1230
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 1234, 0, false, false, true),
            1234
        );
    }

    #[test]
    fn snaps_to_keyframes_in_view_within_sixteen_columns() {
        let mut f = TimingFixture::new();
        f.keyframes_ms = vec![3000, 40_000];
        f.keyframe_snap_ms = vec![2985, 39_990];
        f.snap_to_keyframes = true;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, false, false, true),
            2980
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3460, 16, false, false, true),
            2980
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3461, 16, false, false, true),
            3460
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 39_900, 16, false, false, true),
            39_900
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 2975, 16, false, true, true),
            2970
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, true, false, true),
            3300
        );
        f.snap_to_keyframes = false;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, true, false, true),
            2980
        );
        f.draw_keyframes = false;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, true, false, true),
            3300
        );
        f.draw_keyframes = true;
        f.keyframe_snap_ms.clear();
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, true, false, true),
            2970
        );
    }

    #[test]
    fn snaps_to_the_video_frame_middles_with_the_keyframes() {
        let mut f = TimingFixture::new();
        f.video_frame = Some(audio_video_frame(
            &LegacyTimebase::new(Vec::new(), 25.0),
            75,
        ));
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, false, false, true),
            3300
        );
        f.snap_to_keyframes = true;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 2800, 16, false, false, true),
            2980
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, false, false, true),
            3020
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, true, false, true),
            3300
        );
        f.draw_keyframes = false;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, false, false, true),
            3020
        );
        f.video_frame = None;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3300, 16, false, false, true),
            3300
        );
    }

    #[test]
    fn snaps_to_the_shaded_lines_boundaries() {
        let mut f = TimingFixture::new();
        f.lines = vec![
            AudioLineSpan::new(100, 1005, true),
            AudioLineSpan::new(1300, 2000, false),
            AudioLineSpan::new(3000, 6000, true),
            AudioLineSpan::new(6505, 8000, true),
            AudioLineSpan::new(9000, 9500, true),
        ];
        f.active = 2;
        f.snap_to_other_lines = true;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 1300, 16, false, false, true),
            1000
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 6200, 16, false, false, true),
            6500
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 9100, 16, false, false, true),
            9100
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 3100, 16, false, false, true),
            3100
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 7800, 16, false, false, true),
            8000
        );
        f.inactive_lines = 2;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 9100, 16, false, false, true),
            9000
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 1800, 16, false, false, true),
            1800
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 9100, 16, false, false, false),
            9100
        );
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 9100, 16, true, false, true),
            9100
        );
        f.inactive_lines = 0;
        assert_eq!(
            legacy_boundary_snap(&f.snap_ctx(), 9100, 16, false, false, true),
            9100
        );
    }
}
