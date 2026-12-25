use hikari_ass::ass_time_text;
use hikari_ass::legacy::{ass_time_milliseconds, is_canonical_ass_time};
use hikari_seams::Timecodes;
use hikari_subtitle::{DocumentTime, FrameRate, Line, SubtitleFormat};

use crate::text_projection::to_utf16;

const CENTISECOND_MARGIN_MS: i32 = 5;

/// Frame-start table in whole milliseconds matching legacy `LegacyTimebase`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LegacyTimebase {
    timecodes: Vec<i32>,
    fps: f32,
}

impl LegacyTimebase {
    pub fn new(timecodes_ms: Vec<i32>, fps: f64) -> Self {
        Self {
            timecodes: timecodes_ms,
            fps: fps as f32,
        }
    }

    /// Adapts `hikari-seams` [`Timecodes`] into a [`LegacyTimebase`].
    pub fn from_timecodes(timecodes: &Timecodes) -> Self {
        match timecodes {
            Timecodes::None => Self::default(),
            Timecodes::Cfr {
                fps_num,
                fps_den,
                frame_count,
            } => {
                let fps = if *fps_den > 0 {
                    *fps_num as f64 / *fps_den as f64
                } else {
                    0.0
                };
                let count = (*frame_count).clamp(0, i64::from(i32::MAX)) as usize;
                let mut pts = Vec::with_capacity(count);
                for f in 0..count {
                    pts.push(
                        timecodes
                            .ms_at_frame(f as i64)
                            .unwrap_or(0)
                            .clamp(0, i64::from(i32::MAX)) as i32,
                    );
                }
                Self::new(pts, fps)
            }
            Timecodes::Vfr {
                pts_ms,
                default_frame_ms,
            } => {
                let fps = if *default_frame_ms > 0.0 {
                    1000.0 / *default_frame_ms
                } else {
                    0.0
                };
                let pts = pts_ms
                    .iter()
                    .map(|&m| m.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32)
                    .collect();
                Self::new(pts, fps)
            }
        }
    }

    pub fn is_empty(&self) -> bool {
        self.timecodes.is_empty() && self.fps <= 0.0
    }

    pub fn exact(&self) -> bool {
        !self.timecodes.is_empty()
    }

    pub fn frame_count(&self) -> i32 {
        self.timecodes.len() as i32
    }

    pub fn frame_duration(&self) -> f32 {
        if self.fps > 0.0 {
            1000.0 / self.fps
        } else {
            0.0
        }
    }

    pub(crate) fn timecodes(&self) -> &[i32] {
        &self.timecodes
    }

    pub(crate) fn fps(&self) -> f32 {
        self.fps
    }

    pub fn ms_at(&self, frame: i32) -> i32 {
        if frame < 0 || self.is_empty() {
            return 0;
        }
        if self.timecodes.is_empty() {
            return saturate_i32(f64::from(frame) * f64::from(self.frame_duration()));
        }
        let last = self.timecodes.len() as i32 - 1;
        if frame <= last {
            return self.timecodes[frame as usize];
        }
        saturate_i32(
            f64::from(self.timecodes[last as usize])
                + f64::from(frame - last) * f64::from(self.frame_duration()),
        )
    }

    /// Returns the first frame whose start timestamp is at or after `ms`.
    pub fn frame_at(&self, ms: i32) -> i32 {
        if ms <= 0 || self.is_empty() {
            return 0;
        }
        let estimate = if !self.timecodes.is_empty() {
            let idx = self.timecodes.partition_point(|&t| t < ms);
            if idx < self.timecodes.len() {
                return idx as i32;
            }
            let last = self.timecodes.len() as i32 - 1;
            f64::from(last)
                + (f64::from(ms - self.timecodes[last as usize]) / f64::from(self.frame_duration()))
                    .ceil()
        } else {
            (f64::from(ms) / f64::from(self.frame_duration())).ceil()
        };
        let mut frame = saturate_i32(estimate);
        while frame < i32::MAX && self.ms_at(frame) < ms {
            frame += 1;
        }
        while frame > 0 && self.ms_at(frame - 1) >= ms {
            frame -= 1;
        }
        frame
    }

    pub fn frame_shown_at(&self, ms: i32) -> i32 {
        if ms < 0 {
            return 0;
        }
        let next = if ms < i32::MAX { ms + 1 } else { ms };
        (self.frame_at(next) - 1).max(0)
    }

    pub fn clamp_frame(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        if self.frame_count() > 0 && frame >= self.frame_count() {
            return self.frame_count() - 1;
        }
        frame
    }

    pub fn start_time_for(&self, frame: i32) -> i32 {
        if frame <= 0 {
            return 0;
        }
        let frame_time = self.ms_at(frame);
        let prev_time = self.ms_at(frame - 1);
        (prev_time + (frame_time - prev_time) / 2 + CENTISECOND_MARGIN_MS).min(frame_time)
    }

    pub fn end_time_for(&self, frame: i32) -> i32 {
        if frame < 0 {
            return 0;
        }
        let frame_time = self.ms_at(frame);
        let next_time = self.ms_at(frame + 1);
        (frame_time + (next_time - frame_time) / 2 + CENTISECOND_MARGIN_MS).min(next_time)
    }
}

fn saturate_i32(v: f64) -> i32 {
    if v >= f64::from(i32::MAX) {
        i32::MAX
    } else if v <= f64::from(i32::MIN) {
        i32::MIN
    } else {
        v as i32
    }
}

/// Which of the three time inputs (start, end, duration) is being parsed or edited.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeFieldRole {
    Duration = 0,
    Start = 1,
    End = 2,
}

/// Formatted text for the editor's start, end, and duration fields.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct EditorTimeTexts {
    pub start: String,
    pub end: String,
    pub duration: String,
}

/// Parsed user input from a time field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TypedTime {
    pub ms: i64,
    pub frame: Option<i64>,
    pub time_resolved: bool,
}

/// MicroDVD frame and resolved start timestamp in milliseconds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MicroDvdTime {
    pub frame: i64,
    pub ms: i64,
}

/// Masked input grammar for a time field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeFieldForm {
    Ass = 0,
    Srt = 1,
    TmPlayer = 2,
    Number = 3,
}

/// Maximum digits accepted in a numeric time/frame field.
pub const TIME_FIELD_DIGITS: usize = 9;

/// Upper display/edit cap `99:59:59.999` in milliseconds.
pub const TIME_FIELD_MAX_MS: i64 = 359_999_999;

const MAX_FIELD_NUMBER: i64 = 999_999_999;

/// Text and selection (UTF-16 offsets) of a masked time field.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TimeFieldState {
    pub text: Vec<u16>,
    pub selection_start: usize,
    pub selection_end: usize,
}

impl TimeFieldState {
    pub fn from_str(text: &str, selection_start: usize, selection_end: usize) -> Self {
        Self {
            text: to_utf16(text),
            selection_start,
            selection_end,
        }
    }
}

/// Result of a key or paste edit into a time field.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TimeFieldEdit {
    pub state: TimeFieldState,
    pub changed: bool,
    pub bell: bool,
}

/// Subtitle format variant used for mouse wheel/drag stepping on a time control.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TimeCtrlForm {
    Ass = 0,
    Srt = 1,
    TmPlayer = 2,
    MicroDvd = 3,
    Mpl2 = 4,
}

/// Format and frame-mode flag for mouse stepping on a time field.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TimeFieldMouse {
    pub form: TimeCtrlForm,
    pub frames: bool,
}

/// Active right-button drag state on a time field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeFieldDrag {
    pub value: i64,
    pub step: i64,
    pub x: i32,
    pub y: i32,
}

/// Inclusive range for numeric spin/drag fields (layer and margins).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct NumberFieldRange {
    pub from: i64,
    pub to: i64,
}

pub const LAYER_RANGE: NumberFieldRange = NumberFieldRange {
    from: -10_000_000,
    to: 10_000_000,
};

pub const MARGIN_RANGE: NumberFieldRange = NumberFieldRange { from: 0, to: 9999 };

/// Active right-button drag state on a numeric field.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct NumberFieldDrag {
    pub value: i64,
    pub x: i32,
    pub y: i32,
}

fn ms_of(t: DocumentTime) -> i64 {
    t.microseconds() / 1000
}

fn zero_it(ms: i64) -> i64 {
    (ms / 10) * 10
}

fn srt_time_text(ms: i64) -> String {
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

fn tmp_time_text(ms: i64) -> String {
    format!(
        "{:02}:{:02}:{:02}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60
    )
}

fn raw_time_text(format: SubtitleFormat, ms: i64, frame: i64) -> String {
    let shown = ms.min(TIME_FIELD_MAX_MS);
    match format {
        SubtitleFormat::Srt => srt_time_text(shown),
        SubtitleFormat::TmPlayer => tmp_time_text(shown),
        SubtitleFormat::MicroDvd => frame.to_string(),
        SubtitleFormat::Mpl2 => (((ms as f32) * (10.0_f32 / 1000.0_f32)).ceil() as i64).to_string(),
        SubtitleFormat::Ass | SubtitleFormat::PlainText => ass_time_text(shown),
    }
}

fn is_exact(frames: Option<&LegacyTimebase>) -> bool {
    frames.is_some_and(LegacyTimebase::exact)
}

fn clamp_i32(v: i64) -> i32 {
    v.clamp(i64::from(i32::MIN), i64::from(i32::MAX)) as i32
}

fn parse_digits(text: &str) -> Option<i64> {
    if text.is_empty() || text.len() > 18 {
        return None;
    }
    let mut value: i64 = 0;
    for b in text.bytes() {
        if !b.is_ascii_digit() {
            return None;
        }
        value = value * 10 + i64::from(b - b'0');
    }
    Some(value)
}

fn parse_sexagesimal(two: &str) -> Option<i64> {
    let first = two.as_bytes().first().copied()?;
    if (b'0'..=b'5').contains(&first) {
        parse_digits(two)
    } else {
        None
    }
}

fn clock_time(text: &str, separator: u8, tail: usize, scale: i64) -> Option<i64> {
    if !text.is_ascii() {
        return None;
    }
    let colon = text.find(':')?;
    let fraction = if tail > 0 { tail + 1 } else { 0 };
    if !(2..=9).contains(&colon)
        || text.len() != colon + 6 + fraction
        || text.as_bytes()[colon + 3] != b':'
    {
        return None;
    }
    let hours = parse_digits(&text[..colon])?;
    let minutes = parse_sexagesimal(&text[colon + 1..colon + 3])?;
    let seconds = parse_sexagesimal(&text[colon + 4..colon + 6])?;
    let rest = if tail == 0 {
        0
    } else if text.as_bytes()[colon + 6] == separator {
        parse_digits(&text[colon + 7..])?
    } else {
        return None;
    };
    Some(hours * 3_600_000 + minutes * 60_000 + seconds * 1000 + rest * scale)
}

/// Converts a MicroDVD frame number to a [`DocumentTime`] using `rate` (round-half-away-from-zero).
pub fn micro_dvd_frame_time(frame: i64, rate: Option<FrameRate>) -> Option<DocumentTime> {
    let rate = rate?;
    if rate.numerator <= 0 || rate.denominator <= 0 {
        return None;
    }
    let num = i128::from(frame)
        .checked_mul(i128::from(rate.denominator))?
        .checked_mul(1_000_000)?;
    let den = i128::from(rate.numerator);
    let q = num / den;
    let r = num % den;
    let rounded = if r.abs() * 2 >= den {
        if num >= 0 { q + 1 } else { q - 1 }
    } else {
        q
    };
    let us = i64::try_from(rounded).ok()?;
    Some(DocumentTime::from_microseconds(us))
}

/// Rounds `ms` up to the next MicroDVD frame and returns both the frame and its start timestamp.
pub fn micro_dvd_field_time(ms: i64, rate: Option<FrameRate>) -> Option<MicroDvdTime> {
    let rate = rate?;
    if rate.numerator <= 0 || rate.denominator <= 0 {
        return None;
    }
    let ms = ms.max(0);
    let num = i128::from(ms)
        .checked_mul(1000)?
        .checked_mul(i128::from(rate.numerator))?;
    let den = i128::from(rate.denominator).checked_mul(1_000_000)?;
    let frame = i64::try_from((num + den - 1) / den).ok()?;
    let time = micro_dvd_frame_time(frame, Some(rate))?;
    Some(MicroDvdTime {
        frame,
        ms: ms_of(time),
    })
}

/// Formats a line's start, end, and duration for the editor's time controls.
pub fn editor_time_texts(
    line: &Line,
    format: SubtitleFormat,
    frames: Option<&LegacyTimebase>,
) -> EditorTimeTexts {
    let start_ms = ms_of(line.start.value);
    let end_ms = ms_of(line.end.value);
    if let Some(tb) = frames.filter(|tb| tb.exact()) {
        let start_frame = i64::from(tb.frame_at(clamp_i32(start_ms)));
        let end_frame = i64::from(tb.frame_at(clamp_i32(end_ms))) - 1;
        return EditorTimeTexts {
            start: start_frame.to_string(),
            end: end_frame.to_string(),
            duration: ((end_frame - start_frame).max(0) + 1).to_string(),
        };
    }
    let start_frame = line.start_frame().unwrap_or(0);
    let end_frame = line.end_frame().unwrap_or(0);
    EditorTimeTexts {
        start: raw_time_text(format, start_ms, start_frame),
        end: raw_time_text(format, end_ms, end_frame),
        duration: raw_time_text(
            format,
            (end_ms - start_ms).max(0),
            (end_frame - start_frame).max(0),
        ),
    }
}

/// Formats the duration field while it is being edited (in frame mode: frame at `end - start` ms).
pub fn edited_duration_text(
    line: &Line,
    format: SubtitleFormat,
    frames: Option<&LegacyTimebase>,
) -> String {
    let ms = (ms_of(line.end.value) - ms_of(line.start.value)).max(0);
    if let Some(tb) = frames.filter(|tb| tb.exact()) {
        return tb.frame_at(clamp_i32(ms)).to_string();
    }
    let frame = (line.end_frame().unwrap_or(0) - line.start_frame().unwrap_or(0)).max(0);
    raw_time_text(format, ms, frame)
}

/// Parses typed text in the start, end, or duration field according to `format` and optional exact `frames`.
pub fn typed_time(
    mut text: &str,
    role: TimeFieldRole,
    format: SubtitleFormat,
    micro_dvd_rate: Option<FrameRate>,
    frames: Option<&LegacyTimebase>,
) -> Option<TypedTime> {
    if text.is_empty() && time_field_form(format, frames) == TimeFieldForm::Number {
        text = "0";
    }
    if let Some(tb) = frames.filter(|tb| tb.exact()) {
        let frame = parse_digits(text)?;
        if frame > i64::from(i32::MAX) {
            return None;
        }
        let f = frame as i32;
        let ms = match role {
            TimeFieldRole::Start => tb.start_time_for(f),
            TimeFieldRole::End => tb.end_time_for(f),
            TimeFieldRole::Duration => tb.ms_at(f),
        };
        return Some(TypedTime {
            ms: zero_it(i64::from(ms)),
            frame: (format == SubtitleFormat::MicroDvd).then_some(frame),
            time_resolved: true,
        });
    }
    match format {
        SubtitleFormat::Srt => {
            let ms = clock_time(text, b',', 3, 1)?;
            Some(TypedTime {
                ms: ms.min(TIME_FIELD_MAX_MS),
                frame: None,
                time_resolved: true,
            })
        }
        SubtitleFormat::TmPlayer => {
            let ms = clock_time(text, 0, 0, 0)?;
            Some(TypedTime {
                ms: ms.min(TIME_FIELD_MAX_MS),
                frame: None,
                time_resolved: true,
            })
        }
        SubtitleFormat::MicroDvd => {
            let frame = parse_digits(text)?;
            let time = micro_dvd_frame_time(frame, micro_dvd_rate);
            Some(TypedTime {
                ms: time.map_or(0, ms_of),
                frame: Some(frame),
                time_resolved: time.is_some(),
            })
        }
        SubtitleFormat::Mpl2 => {
            let tenths = parse_digits(text)?;
            Some(TypedTime {
                ms: tenths * 100,
                frame: None,
                time_resolved: true,
            })
        }
        SubtitleFormat::Ass | SubtitleFormat::PlainText => {
            if !is_canonical_ass_time(text.as_bytes()) {
                return None;
            }
            Some(TypedTime {
                ms: ass_time_milliseconds(text.as_bytes()).min(TIME_FIELD_MAX_MS / 10 * 10),
                frame: None,
                time_resolved: true,
            })
        }
    }
}

/// Snaps `ms` to the display precision of `format`, clamping below 0 to 0.
pub fn field_precision_time(format: SubtitleFormat, ms: i64) -> i64 {
    let ms = ms.max(0);
    match format {
        SubtitleFormat::Ass | SubtitleFormat::PlainText => (ms / 10) * 10,
        SubtitleFormat::TmPlayer => (ms / 1000) * 1000,
        SubtitleFormat::Mpl2 => (((ms as f32) * (10.0_f32 / 1000.0_f32)).ceil() as i64) * 100,
        SubtitleFormat::Srt | SubtitleFormat::MicroDvd => ms,
    }
}

/// Selects the masked time-field grammar for `format` and optional exact `frames`.
pub fn time_field_form(format: SubtitleFormat, frames: Option<&LegacyTimebase>) -> TimeFieldForm {
    if is_exact(frames) {
        return TimeFieldForm::Number;
    }
    match format {
        SubtitleFormat::Srt => TimeFieldForm::Srt,
        SubtitleFormat::TmPlayer => TimeFieldForm::TmPlayer,
        SubtitleFormat::MicroDvd | SubtitleFormat::Mpl2 => TimeFieldForm::Number,
        SubtitleFormat::Ass | SubtitleFormat::PlainText => TimeFieldForm::Ass,
    }
}

fn is_digit(c: u16) -> bool {
    (u16::from(b'0')..=u16::from(b'9')).contains(&c)
}

fn is_separator(c: u16) -> bool {
    c == u16::from(b':') || c == u16::from(b'.') || c == u16::from(b',')
}

fn refused(field: &TimeFieldState) -> TimeFieldEdit {
    TimeFieldEdit {
        state: field.clone(),
        changed: false,
        bell: true,
    }
}

fn edited(text: Vec<u16>, start: usize, end: usize) -> TimeFieldEdit {
    TimeFieldEdit {
        state: TimeFieldState {
            text,
            selection_start: start,
            selection_end: end,
        },
        changed: true,
        bell: false,
    }
}

fn span(field: &TimeFieldState) -> (usize, usize) {
    let n = field.text.len();
    let a = field.selection_start.min(n);
    let b = field.selection_end.min(n);
    (a.min(b), a.max(b))
}

fn replace_in_number(field: &TimeFieldState, mut digits: &[u16], cut: bool) -> TimeFieldEdit {
    let (from, to) = span(field);
    let kept = field.text.len() - (to - from);
    if kept >= TIME_FIELD_DIGITS || (!cut && kept + digits.len() > TIME_FIELD_DIGITS) {
        return refused(field);
    }
    let take = (TIME_FIELD_DIGITS - kept).min(digits.len());
    digits = &digits[..take];
    let mut text = Vec::with_capacity(kept + digits.len());
    text.extend_from_slice(&field.text[..from]);
    text.extend_from_slice(digits);
    text.extend_from_slice(&field.text[to..]);
    let caret = from + digits.len();
    edited(text, caret, caret)
}

/// Applies one typed UTF-16 character to a masked time field.
pub fn type_into_time_field(form: TimeFieldForm, field: &TimeFieldState, c: u16) -> TimeFieldEdit {
    if !is_digit(c) {
        return refused(field);
    }
    if form == TimeFieldForm::Number {
        return replace_in_number(field, &[c], false);
    }
    let (from, to) = span(field);
    let mut txt = field.text.clone();
    if from != to {
        for ch in &mut txt[from..to] {
            if is_digit(*ch) {
                *ch = u16::from(b'0');
            }
        }
    }
    if from >= txt.len() {
        return refused(field);
    }
    let mut caret = from + 1;
    if is_separator(txt[from]) {
        if from + 1 >= txt.len() {
            return refused(field);
        }
        txt[from + 1] = c;
        caret += 1;
    } else {
        txt[from] = c;
    }
    if caret > 1 && txt[caret - 2] == u16::from(b':') && txt[caret - 1] > u16::from(b'5') {
        txt[caret - 1] = u16::from(b'5');
    }
    edited(txt, caret, caret)
}

/// Zeroes selected digits (or the digit before the caret) in a clock-form time field.
pub fn backspace_time_field(field: &TimeFieldState) -> TimeFieldEdit {
    let (mut from, to) = span(field);
    if from == to {
        if from == 0 {
            return TimeFieldEdit {
                state: field.clone(),
                changed: false,
                bell: false,
            };
        }
        from -= 1;
    }
    let mut txt = field.text.clone();
    for ch in &mut txt[from..to] {
        if !is_separator(*ch) {
            *ch = u16::from(b'0');
        }
    }
    if from > 0 && is_separator(txt[from - 1]) {
        from -= 1;
    }
    let changed = txt != field.text;
    TimeFieldEdit {
        state: TimeFieldState {
            text: txt,
            selection_start: from,
            selection_end: from,
        },
        changed,
        bell: false,
    }
}

/// Validates and applies a clipboard paste into a masked time field.
pub fn paste_into_time_field(
    form: TimeFieldForm,
    field: &TimeFieldState,
    pasted: &[u16],
) -> TimeFieldEdit {
    if form == TimeFieldForm::Number {
        if pasted.is_empty() || !pasted.iter().all(|&c| is_digit(c)) {
            return refused(field);
        }
        return replace_in_number(field, pasted, true);
    }
    let two_hours =
        form == TimeFieldForm::Ass && pasted.iter().position(|&c| c == u16::from(b':')) == Some(2);
    let mask = match form {
        TimeFieldForm::Ass if two_hours => "00:50:50.00",
        TimeFieldForm::Ass => "0:50:50.00",
        TimeFieldForm::Srt => "00:50:50,000",
        TimeFieldForm::TmPlayer => "00:50:50",
        TimeFieldForm::Number => unreachable!(),
    };
    if pasted.len() != mask.len() {
        return refused(field);
    }
    for (&p, m) in pasted.iter().zip(mask.bytes()) {
        let is_digit_slot = m == b'0' || m == b'5';
        let ok = if is_digit_slot {
            is_digit(p) && (m != b'5' || p <= u16::from(b'5'))
        } else {
            p == u16::from(m)
        };
        if !ok {
            return refused(field);
        }
    }
    edited(pasted.to_vec(), 0, pasted.len())
}

fn clock_ms(form: TimeFieldForm, text: &[u16]) -> i64 {
    let Some(colon) = text.iter().position(|&c| c == u16::from(b':')) else {
        return 0;
    };
    let at = |from: usize, count: usize| -> i64 {
        let mut v: i64 = 0;
        let end = (from + count).min(text.len());
        if from >= end {
            return 0;
        }
        for &c in &text[from..end] {
            if !is_digit(c) {
                break;
            }
            v = v * 10 + i64::from(c - u16::from(b'0'));
        }
        v
    };
    let mut ms = at(0, colon) * 3_600_000 + at(colon + 1, 2) * 60_000 + at(colon + 4, 2) * 1000;
    if form == TimeFieldForm::Ass {
        ms += at(colon + 7, 2) * 10;
    } else if form == TimeFieldForm::Srt {
        ms += at(colon + 7, 3);
    }
    ms
}

fn clock_text(form: TimeFieldForm, ms: i64) -> Vec<u16> {
    let t = match form {
        TimeFieldForm::Srt => srt_time_text(ms),
        TimeFieldForm::TmPlayer => tmp_time_text(ms),
        TimeFieldForm::Ass | TimeFieldForm::Number => ass_time_text(ms),
    };
    to_utf16(&t)
}

/// Returns the millisecond (or 1-unit) mouse step for `column` in `text`.
pub fn time_field_step(form: TimeFieldForm, column: usize, text: &[u16]) -> i64 {
    if form == TimeFieldForm::Number {
        return 1;
    }
    let start = text
        .iter()
        .position(|&c| c == u16::from(b':'))
        .map_or(if form == TimeFieldForm::Ass { 2 } else { 3 }, |c| c + 1);
    if column < start {
        3_600_000
    } else if column < start + 3 {
        60_000
    } else if column < start + 6 {
        1000
    } else {
        10
    }
}

/// Maps a document's [`SubtitleFormat`] to [`TimeCtrlForm`].
pub fn time_ctrl_form(format: SubtitleFormat) -> TimeCtrlForm {
    match format {
        SubtitleFormat::Srt => TimeCtrlForm::Srt,
        SubtitleFormat::TmPlayer => TimeCtrlForm::TmPlayer,
        SubtitleFormat::MicroDvd => TimeCtrlForm::MicroDvd,
        SubtitleFormat::Mpl2 => TimeCtrlForm::Mpl2,
        SubtitleFormat::Ass | SubtitleFormat::PlainText => TimeCtrlForm::Ass,
    }
}

fn clock_form(form: TimeCtrlForm) -> TimeFieldForm {
    match form {
        TimeCtrlForm::Srt => TimeFieldForm::Srt,
        TimeCtrlForm::TmPlayer => TimeFieldForm::TmPlayer,
        TimeCtrlForm::Ass | TimeCtrlForm::MicroDvd | TimeCtrlForm::Mpl2 => TimeFieldForm::Ass,
    }
}

fn shown_as_number(mouse: TimeFieldMouse) -> bool {
    mouse.frames || matches!(mouse.form, TimeCtrlForm::MicroDvd | TimeCtrlForm::Mpl2)
}

fn is_blank(text: &[u16]) -> bool {
    text.iter()
        .all(|&c| c == u16::from(b' ') || c == u16::from(b'\t'))
}

fn field_number(text: &[u16]) -> i64 {
    let mut n: i64 = 0;
    for &c in text {
        if is_digit(c) {
            n = n * 10 + i64::from(c - u16::from(b'0'));
        }
    }
    n
}

fn number_text(n: i64) -> Vec<u16> {
    to_utf16(&n.to_string())
}

fn mouse_max(mouse: TimeFieldMouse) -> i64 {
    if !shown_as_number(mouse) {
        return TIME_FIELD_MAX_MS;
    }
    if !mouse.frames && mouse.form == TimeCtrlForm::Mpl2 {
        TIME_FIELD_MAX_MS / 100
    } else {
        MAX_FIELD_NUMBER
    }
}

fn mouse_value(mouse: TimeFieldMouse, text: &[u16]) -> i64 {
    if shown_as_number(mouse) {
        field_number(text)
    } else if is_blank(text) {
        0
    } else {
        clock_ms(clock_form(mouse.form), text)
    }
}

fn mouse_text(mouse: TimeFieldMouse, value: i64) -> Vec<u16> {
    if shown_as_number(mouse) {
        number_text(value)
    } else {
        clock_text(clock_form(mouse.form), value)
    }
}

/// Returns the step unit for a mouse wheel/drag gesture at `column`.
pub fn time_field_mouse_step(mouse: TimeFieldMouse, column: usize, text: &[u16]) -> i64 {
    if shown_as_number(mouse) {
        1
    } else {
        time_field_step(clock_form(mouse.form), column, text)
    }
}

/// Steps a time field by `notches` wheel ticks; returns `None` when out of bounds or zero notches.
pub fn wheel_time_field(
    mouse: TimeFieldMouse,
    text: &[u16],
    column: usize,
    notches: i32,
) -> Option<Vec<u16>> {
    if notches == 0 {
        return None;
    }
    let value =
        mouse_value(mouse, text) + i64::from(notches) * time_field_mouse_step(mouse, column, text);
    if value < 0 || value > mouse_max(mouse) {
        return None;
    }
    Some(mouse_text(mouse, value))
}

/// Begins a right-button drag gesture on a time field.
pub fn begin_time_field_drag(
    mouse: TimeFieldMouse,
    text: &[u16],
    column: usize,
    x: i32,
    y: i32,
) -> TimeFieldDrag {
    TimeFieldDrag {
        value: mouse_value(mouse, text),
        step: time_field_mouse_step(mouse, column, text),
        x,
        y,
    }
}

/// Advances a right-button drag on a time field (8 px vertical = ±1 step, 10 px horizontal = ±10 steps).
pub fn drag_time_field(
    mouse: TimeFieldMouse,
    drag: &mut TimeFieldDrag,
    x: i32,
    y: i32,
) -> Option<Vec<u16>> {
    if drag.step == 0 {
        return None;
    }
    let abs_y = (y - drag.y).abs();
    let abs_x = (x - drag.x).abs();
    let from = drag.value;
    let mut changed = false;
    if abs_y >= abs_x {
        if abs_y >= 8 {
            drag.value = if drag.y < y {
                drag.value - drag.step
            } else {
                drag.value + drag.step
            };
            drag.y = y;
            drag.x = x;
            changed = true;
        }
    } else if abs_x >= 10 {
        let step = drag.step * 10;
        drag.value = if drag.x > x {
            drag.value - step
        } else {
            drag.value + step
        };
        drag.x = x;
        drag.y = y;
        changed = true;
    }
    drag.value = drag.value.clamp(0, mouse_max(mouse));
    if !changed || (shown_as_number(mouse) && drag.value == from) {
        return None;
    }
    Some(mouse_text(mouse, drag.value))
}

/// Parses an integer value from a numeric field, accepting comma decimal separators as truncation.
pub fn number_field_value(text: &[u16]) -> Option<i64> {
    let mut t = String::with_capacity(text.len());
    for &c in text {
        t.push(if c == u16::from(b',') {
            '.'
        } else if c < 0x80 {
            c as u8 as char
        } else {
            '?'
        });
    }
    if t.is_empty() || t == "-" {
        return None;
    }
    let value: f64 = t.parse().ok()?;
    if !value.is_finite() || value >= 9.2e18 || value <= -9.2e18 {
        return None;
    }
    Some(value as i64)
}

fn step_number(value: &mut i64, delta: i64, range: NumberFieldRange) -> Option<Vec<u16>> {
    let next = (*value + delta).clamp(range.from, range.to);
    if next == *value {
        return None;
    }
    *value = next;
    Some(number_text(next))
}

/// Steps a numeric field by `notches` within `range`, returning `None` if unchanged.
pub fn wheel_number_field(
    value: &mut i64,
    notches: i32,
    range: NumberFieldRange,
) -> Option<Vec<u16>> {
    if notches == 0 {
        return None;
    }
    step_number(value, i64::from(notches), range)
}

/// Advances a right-button drag on a numeric field within `range`.
pub fn drag_number_field(
    drag: &mut NumberFieldDrag,
    x: i32,
    y: i32,
    range: NumberFieldRange,
) -> Option<Vec<u16>> {
    let abs_y = (y - drag.y).abs();
    let abs_x = (x - drag.x).abs();
    let delta = if abs_y >= abs_x {
        if abs_y < 8 {
            return None;
        }
        if drag.y < y { -1 } else { 1 }
    } else {
        if abs_x < 10 {
            return None;
        }
        if drag.x > x { -10 } else { 10 }
    };
    let text = step_number(&mut drag.value, delta, range);
    if text.is_some() {
        drag.x = x;
        drag.y = y;
    }
    text
}

/// Parses and clamps a layer field value to [`LAYER_RANGE`], matching legacy `NumCtrl`.
pub fn layer_value(text: &str) -> Option<i64> {
    let mut t = text.replace(',', ".");
    if t.is_empty() || t == "-" {
        return None;
    }
    if t.starts_with('.') {
        t.insert(0, '0');
    }
    if t.ends_with('.') {
        t.push('0');
    }
    if t.bytes().any(|b| b.is_ascii_whitespace()) {
        return None;
    }
    let parsed: f64 = t.parse().ok()?;
    let value = if parsed.is_infinite() {
        if t.starts_with('-') {
            LAYER_RANGE.from as f64
        } else {
            LAYER_RANGE.to as f64
        }
    } else if parsed.is_nan() {
        return None;
    } else {
        parsed
    };
    Some(value.clamp(LAYER_RANGE.from as f64, LAYER_RANGE.to as f64) as i64)
}

/// Extracts the first `\an<digits>` alignment from `line`'s translation (or text), falling back to `style_alignment`.
pub fn legacy_alignment(line: &Line, style_alignment: i32) -> i32 {
    let bytes = if !line.translation().is_empty() {
        line.translation()
    } else {
        &line.text
    };
    let needle = b"\\an";
    let mut offset = 0;
    while offset + needle.len() <= bytes.len() {
        let Some(rel) = bytes[offset..]
            .windows(needle.len())
            .position(|w| w == needle)
        else {
            break;
        };
        let at = offset + rel;
        let rest = &bytes[at + 3..];
        let len = rest.iter().take_while(|b| b.is_ascii_digit()).count();
        if len > 9 {
            return i32::MAX;
        }
        if len > 0
            && let Ok(s) = std::str::from_utf8(&rest[..len])
            && let Some(v) = parse_digits(s)
        {
            return v as i32;
        }
        offset = at + 1;
    }
    style_alignment
}
