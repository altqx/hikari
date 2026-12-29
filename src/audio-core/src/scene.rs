use std::sync::Arc;

use crate::view::AudioView;

pub const KARAOKE_ROW_HEIGHT: i32 = 26;
pub const READINGS_ROW_HEIGHT: i32 = 16;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioDisplayOptions {
    pub line_boundary_width: i32,
    pub inactive_lines: i32,
    pub draw_video_position: bool,
    pub draw_selection_background: bool,
    pub draw_second_boundaries: bool,
    pub draw_keyframes: bool,
    pub draw_time_cursor: bool,
    pub auto_scroll: bool,

    pub background: u32,
    pub line_start: u32,
    pub line_end: u32,
    pub inactive_boundary: u32,
    pub cursor: u32,
    pub second_boundaries: u32,
    pub keyframe: u32,
    pub selection_background: u32,
    pub selection_modified: u32,
    pub inactive_background: u32,
    pub waveform: u32,
    pub waveform_inactive: u32,
    pub waveform_modified: u32,
    pub waveform_selected: u32,
    pub timescale_background: u32,
    pub timescale_text: u32,
    pub spectrum_background: u32,
    pub spectrum_echo: u32,
    pub spectrum_inner: u32,
    pub line_boundary_mark: u32,
    pub syllable_boundaries: u32,
    pub syllable_text: u32,
    pub syllable_box: u32,
    pub syllable_box_edge: u32,
    pub syllable_label: u32,
    pub syllable_done: u32,
    pub current_syllable: u32,
    pub current_syllable_edge: u32,
}

impl Default for AudioDisplayOptions {
    fn default() -> Self {
        Self {
            line_boundary_width: 2,
            inactive_lines: 1,
            draw_video_position: true,
            draw_selection_background: true,
            draw_second_boundaries: true,
            draw_keyframes: true,
            draw_time_cursor: true,
            auto_scroll: true,

            background: 0xFF36_393E,
            line_start: 0xFF94_0000,
            line_end: 0xFF94_0000,
            inactive_boundary: 0xFF00_D77D,
            cursor: 0xFF87_91FD,
            second_boundaries: 0x37F4_F4F4,
            keyframe: 0xFFF4_F4F4,
            selection_background: 0x37FF_FFFF,
            selection_modified: 0x37FF_FFFF,
            inactive_background: 0x5500_0000,
            waveform: 0xFF20_2225,
            waveform_inactive: 0xFF2F_3136,
            waveform_modified: 0xFFFF_6968,
            waveform_selected: 0xFFDC_DAFF,
            timescale_background: 0xFF20_2225,
            timescale_text: 0xFFAE_AFB2,
            spectrum_background: 0xFF00_0000,
            spectrum_echo: 0xFF67_4FD7,
            spectrum_inner: 0xFFF4_F4F4,
            line_boundary_mark: 0xFFFF_FFFF,
            syllable_boundaries: 0xFF20_2225,
            syllable_text: 0xFF87_91FD,
            syllable_box: 0xFF2F_3136,
            syllable_box_edge: 0,
            syllable_label: 0xFFF4_F4F4,
            syllable_done: 0xFFAE_AFB2,
            current_syllable: 0xFF4F_545C,
            current_syllable_edge: 0xFF87_91FD,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioShapeKind {
    #[default]
    Fill,
    Line,
    Text,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioShapeFont {
    #[default]
    Scale,
    Cursor,
    Label,
    Syllable,
    CurrentSyllable,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioShapeAlign {
    #[default]
    TopLeft,
    TopCenter,
    Center,
}

#[derive(Debug, Clone)]
pub struct AudioShape {
    pub kind: AudioShapeKind,
    pub colour: u32,
    pub x1: f32,
    pub y1: f32,
    pub x2: f32,
    pub y2: f32,
    pub width: f32,
    pub smooth: bool,
    pub text: String,
    pub font: AudioShapeFont,
    pub align: AudioShapeAlign,
    pub outlined: bool,
}

impl Default for AudioShape {
    fn default() -> Self {
        Self {
            kind: AudioShapeKind::Fill,
            colour: 0,
            x1: 0.0,
            y1: 0.0,
            x2: 0.0,
            y2: 0.0,
            width: 1.0,
            smooth: false,
            text: String::new(),
            font: AudioShapeFont::Scale,
            align: AudioShapeAlign::TopLeft,
            outlined: false,
        }
    }
}

pub type KaraokeOverlayFn = Arc<
    dyn Fn(
            &mut Vec<AudioShape>,
            &AudioView,
            i64,
            &dyn Fn(AudioShapeFont, &str) -> i32,
            &AudioDisplayOptions,
        ) + Send
        + Sync,
>;

fn line(x1: f32, y1: f32, x2: f32, y2: f32, colour: u32, width: f32) -> AudioShape {
    AudioShape {
        kind: AudioShapeKind::Line,
        colour,
        x1,
        y1,
        x2,
        y2,
        width,
        ..Default::default()
    }
}

#[allow(clippy::too_many_arguments)]
fn text_shape(
    value: String,
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    font: AudioShapeFont,
    align: AudioShapeAlign,
    colour: u32,
    outlined: bool,
) -> AudioShape {
    AudioShape {
        kind: AudioShapeKind::Text,
        colour,
        x1: left,
        y1: top,
        x2: right,
        y2: bottom,
        text: value,
        font,
        align,
        outlined,
        ..Default::default()
    }
}

const MAX_DASH_SEGMENTS: usize = 4096;

pub fn legacy_dashes(from: f32, to: f32, dash: i32) -> Vec<(f32, f32)> {
    let mut out = Vec::new();
    if !from.is_finite() || !to.is_finite() || dash <= 0 {
        return out;
    }
    let diff = from - to;
    let len = diff.abs();
    if !len.is_finite() || len == 0.0 {
        return out;
    }
    let double_dash = (dash as f32) * 2.0;
    let single_movement = 1.0 / (len / double_dash);
    if !single_movement.is_finite()
        || single_movement <= 0.0
        || (len / double_dash) > MAX_DASH_SEGMENTS as f32
    {
        return vec![(from, to)];
    }
    let unit = diff / len;
    let mut p0 = from;
    let mut p1 = p0;
    let mut j = 0.0f32;
    while j <= 1.0 && out.len() < MAX_DASH_SEGMENTS {
        p1 -= unit * dash as f32;
        if j + single_movement >= 1.0 {
            p1 = to;
        }
        out.push((p0, p1));
        p1 -= unit * dash as f32;
        p0 -= (unit * dash as f32) * 2.0;
        let next_j = j + single_movement;
        if next_j <= j {
            break;
        }
        j = next_j;
    }
    out
}

pub fn legacy_ass_time(mut ms: i32) -> String {
    if ms < 0 {
        ms = 0;
    }
    format!(
        "{}:{:02}:{:02}.{:02}",
        ms / 3_600_000,
        (ms / 60_000) % 60,
        (ms / 1000) % 60,
        (ms / 10) % 100
    )
}

pub fn audio_cursor(
    view: &AudioView,
    x: f32,
    playing: bool,
    options: &AudioDisplayOptions,
    karaoke_rows: Option<i32>,
) -> Vec<AudioShape> {
    let mut out = Vec::new();
    let mut cursor = line(x, 0.0, x, view.height() as f32, options.cursor, 2.0);
    cursor.smooth = true;
    out.push(cursor);
    if !playing && options.draw_time_cursor {
        let ms = view.ms_at_x(x as i64);
        let top = karaoke_rows.map_or(5.0, |height| (height + 2) as f32);
        let left = ((x - 150.0) as i64) as f32;
        out.push(text_shape(
            legacy_ass_time(ms),
            left,
            top,
            left + 300.0,
            top + 100.0,
            AudioShapeFont::Cursor,
            AudioShapeAlign::TopCenter,
            0xFFFF_FFFF,
            true,
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    #[test]
    fn legacy_dashes_match() {
        let dashes = legacy_dashes(0.0, 128.0, 3);
        assert_eq!(dashes.len(), 22);
        assert_eq!(dashes[0], (0.0, 3.0));
        assert_eq!(dashes[20], (120.0, 123.0));
        assert_eq!(dashes[21], (126.0, 128.0));
    }

    #[test]
    fn cursor_line_and_time() {
        let view = minute_view();
        let o = AudioDisplayOptions::default();
        let cursor = audio_cursor(&view, 100.0, false, &o, None);
        assert_eq!(cursor.len(), 2);
        assert!(cursor[0].smooth);
        assert_eq!(cursor[0].width, 2.0);
        assert_eq!(cursor[1].text, "0:00:03.00");
        assert_eq!(cursor[1].x1, -50.0);
        assert_eq!(cursor[1].x2, 250.0);
        assert_eq!(cursor[1].y1, 5.0);
        assert_eq!(audio_cursor(&view, 100.0, true, &o, None).len(), 1);
    }

    #[test]
    fn legacy_ass_time_formats() {
        assert_eq!(legacy_ass_time(3_723_456), "1:02:03.45");
        assert_eq!(legacy_ass_time(-5), "0:00:00.00");
    }

    #[test]
    fn legacy_dashes_guards_non_finite_non_positive_and_extreme_spans() {
        assert!(legacy_dashes(f32::NAN, 100.0, 3).is_empty());
        assert!(legacy_dashes(0.0, f32::INFINITY, 3).is_empty());
        assert!(legacy_dashes(-f32::MAX, f32::MAX, 3).is_empty());
        assert!(legacy_dashes(0.0, 100.0, 0).is_empty());
        assert!(legacy_dashes(0.0, 100.0, -3).is_empty());
        assert_eq!(legacy_dashes(0.0, 1e9, 1), vec![(0.0, 1e9)]);
        assert_eq!(legacy_dashes(0.0, 100.0, i32::MAX), vec![(0.0, 100.0)]);
    }
}
