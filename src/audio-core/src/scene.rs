use std::sync::Arc;

use crate::display_audio::WaveformColumns;
use crate::timebase::AudioVideoFrame;
use crate::view::AudioView;

pub const KARAOKE_ROW_HEIGHT: i32 = 26;
const PREVIOUS_FRAME_ALPHA: u32 = 55;
const CURRENT_FRAME_ALPHA: u32 = 95;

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
    pub grab_times_on_select: bool,
    pub horizontal_zoom: i32,
    pub vertical_zoom: i32,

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
            grab_times_on_select: true,
            horizontal_zoom: 50,
            vertical_zoom: 50,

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

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioImage {
    pub width: i32,
    pub height: i32,
    pub bgra: Vec<u8>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioShapeKind {
    #[default]
    Fill,
    Line,
    Triangle,
    Text,
    Image,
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
    pub x3: f32,
    pub y3: f32,
    pub width: f32,
    pub smooth: bool,
    pub text: String,
    pub font: AudioShapeFont,
    pub align: AudioShapeAlign,
    pub outlined: bool,
    pub image: Option<Arc<AudioImage>>,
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
            x3: 0.0,
            y3: 0.0,
            width: 1.0,
            smooth: false,
            text: String::new(),
            font: AudioShapeFont::Scale,
            align: AudioShapeAlign::TopLeft,
            outlined: false,
            image: None,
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

#[derive(Clone, Default)]
pub struct AudioMarks {
    pub start_ms: i32,
    pub end_ms: i32,
    pub modified: bool,
    pub inactive: Vec<(i32, i32)>,
    pub keyframes_ms: Vec<i32>,
    pub video_frame: Option<AudioVideoFrame>,
    pub focused: bool,
    pub mark_ms: Option<i32>,
    pub mark_text_height: i32,
    pub karaoke_overlay: Option<KaraokeOverlayFn>,
}

fn fill(x1: f32, y1: f32, x2: f32, y2: f32, colour: u32) -> AudioShape {
    AudioShape {
        kind: AudioShapeKind::Fill,
        colour,
        x1,
        y1,
        x2,
        y2,
        ..Default::default()
    }
}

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

fn triangle(x1: f32, y1: f32, x2: f32, y2: f32, x3: f32, y3: f32, colour: u32) -> AudioShape {
    AudioShape {
        kind: AudioShapeKind::Triangle,
        colour,
        x1,
        y1,
        x2,
        y2,
        x3,
        y3,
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

fn dashed_vertical(
    out: &mut Vec<AudioShape>,
    x: f32,
    top: f32,
    bottom: f32,
    colour: u32,
    width: f32,
) {
    for (from, to) in legacy_dashes(top, bottom, 3) {
        out.push(line(x, from, x, to, colour, width));
    }
}

fn timescale(
    out: &mut Vec<AudioShape>,
    view: &AudioView,
    options: &AudioDisplayOptions,
    text_width: &dyn Fn(AudioShapeFont, &str) -> i32,
) {
    let w = view.width();
    let h = view.height();
    let timeline_h = view.timeline_height();
    let samples = view.samples();
    out.push(fill(
        0.0,
        h as f32,
        w as f32,
        (h + timeline_h) as f32,
        options.timescale_background,
    ));
    out.push(line(
        0.0,
        h as f32,
        w as f32,
        h as f32,
        options.timescale_text,
        1.0,
    ));

    let start = view.position() * i64::from(samples);
    let rate = i64::from(view.sample_rate());
    if rate <= 0 || samples <= 0 {
        return;
    }
    let samples64 = i64::from(samples);
    let mut line_start = 0i32;
    let mut other_lines_modulo = 0i32;
    let mut lines_modulo = 1i32;
    let mut x = 0i32;
    loop {
        let pos = i64::from(x) * samples64 + start;
        if pos % rate < samples64 {
            if line_start != 0 {
                let line_dist = x - line_start;
                let s = (pos / rate) as i32;
                let hr = s / 3600;
                let m = s / 60;
                let sample_text = if hr != 0 {
                    "X0:00:00X"
                } else if m != 0 {
                    "X00:00X"
                } else {
                    "X00X"
                };
                let tw = text_width(AudioShapeFont::Scale, sample_text);
                let num_text_placed = line_dist as f32 / tw as f32;
                if num_text_placed > 9.0 {
                    other_lines_modulo = 1;
                } else if num_text_placed > 4.5 {
                    other_lines_modulo = 2;
                } else if num_text_placed > 2.5 {
                    other_lines_modulo = 5;
                } else if num_text_placed < 1.2 {
                    lines_modulo = ((tw + 10) as f32 / line_dist as f32) as i32;
                }
                if lines_modulo == 0 {
                    lines_modulo = 10;
                }
                break;
            }
            line_start = x;
        }
        x += 1;
    }

    let draw_time = |out: &mut Vec<AudioShape>, x: i32, pos: i64, draw_ms: bool| {
        let mut s = (pos / rate) as i32;
        let hr = s / 3600;
        let mut m = s / 60;
        m %= 60;
        s %= 60;
        let mut label = if hr != 0 {
            format!("{hr}:{m:02}:{s:02}")
        } else if m != 0 {
            format!("{m}:{s:02}")
        } else {
            format!("{s}")
        };
        if draw_ms {
            let ms = ((pos / (rate / 10)) % 10) as i32;
            if ms != 0 {
                label.push_str(&format!(".{ms}"));
            }
        }
        out.push(text_shape(
            label,
            (x - 50) as f32,
            (h + 8) as f32,
            (x + 50) as f32,
            (h + 48) as f32,
            AudioShapeFont::Scale,
            AudioShapeAlign::TopCenter,
            options.timescale_text,
            false,
        ));
    };

    let mut pix_bounds = (rate / (samples64 * 10)) as i32;
    if pix_bounds <= 1 {
        pix_bounds = 1;
    } else if pix_bounds > 10 {
        pix_bounds = 10;
    } else {
        pix_bounds = (pix_bounds / 2) * 2;
    }

    for x in 0..w {
        let pos = i64::from(x) * samples64 + start;
        if pos % rate < samples64 {
            out.push(line(
                x as f32,
                (h + 2) as f32,
                x as f32,
                (h + 8) as f32,
                options.timescale_text,
                1.0,
            ));
            let s = (pos / rate) as i32;
            if s % lines_modulo == 0 {
                draw_time(out, x, pos, false);
            }
        } else if pos % (rate / i64::from(pix_bounds)) < samples64 {
            out.push(line(
                x as f32,
                (h + 2) as f32,
                x as f32,
                (h + 5) as f32,
                options.timescale_text,
                1.0,
            ));
            let ms = ((pos / (rate / i64::from(pix_bounds))) % i64::from(pix_bounds)) as i32;
            if other_lines_modulo != 0 && (ms % other_lines_modulo == 0) && pix_bounds == 10 {
                draw_time(out, x, pos, true);
            }
        }
    }
}

fn dialogue_pos(view: &AudioView, marks: &AudioMarks, cap: bool) -> (i64, i64) {
    let mut sel_start = view.x_at_ms(i64::from(marks.start_ms)) as i64;
    let mut sel_end = view.x_at_ms(i64::from(marks.end_ms)) as i64;
    if cap {
        let w = i64::from(view.width());
        sel_start = sel_start.clamp(0, (w - 1).max(0));
        sel_end = sel_end.clamp(0, (w - 1).max(0));
    }
    (sel_start, sel_end)
}

pub fn audio_scene(
    view: &AudioView,
    columns: &WaveformColumns,
    marks: &AudioMarks,
    options: &AudioDisplayOptions,
    text_width: &dyn Fn(AudioShapeFont, &str) -> i32,
    spectrum: Option<Arc<AudioImage>>,
) -> Vec<AudioShape> {
    let mut out = Vec::new();
    let w = view.width();
    let h = view.height();
    let display_h = h + view.timeline_height();
    if w < 1 || display_h < 1 {
        return out;
    }
    out.push(fill(
        0.0,
        0.0,
        w as f32,
        display_h as f32,
        options.background,
    ));

    let (line_start, line_end) = dialogue_pos(view, marks, false);
    let (sel_start_cap, sel_end_cap) = dialogue_pos(view, marks, true);
    let (sel_start, sel_end) = (line_start, line_end);

    let has_spectrum = if let Some(picture) = spectrum {
        let shape = AudioShape {
            kind: AudioShapeKind::Image,
            x2: picture.width as f32,
            y2: picture.height as f32,
            image: Some(picture),
            ..Default::default()
        };
        out.push(shape);
        true
    } else {
        false
    };

    if line_start < line_end && options.draw_selection_background {
        out.push(fill(
            line_start as f32,
            0.0,
            (line_end + 1) as f32,
            h as f32,
            if marks.modified {
                options.selection_modified
            } else {
                options.selection_background
            },
        ));
    }

    let waveform_sel = if options.draw_selection_background {
        if marks.modified {
            options.waveform_modified
        } else {
            options.waveform_selected
        }
    } else {
        options.waveform
    };
    let drawn = if !has_spectrum {
        w.min(columns.min.len() as i32)
    } else {
        0
    };
    for i in 0..drawn {
        let selected = i64::from(i) >= sel_start_cap && i64::from(i) < sel_end_cap;
        let x = i as f32 + 0.5;
        out.push(line(
            x,
            columns.peak[i as usize] as f32 + 0.5,
            x,
            columns.min[i as usize] as f32 - 0.5,
            if selected {
                waveform_sel
            } else {
                options.waveform
            },
            1.0,
        ));
    }

    if options.inactive_lines != 0 {
        for &(start_ms, end_ms) in &marks.inactive {
            let shade_x1 = view.x_at_ms(i64::from(start_ms)) as i32;
            let shade_x2 = view.x_at_ms(i64::from(end_ms)) as i32;
            if shade_x2 < 0 || shade_x1 > w {
                continue;
            }
            let sel_x1 = view.x_at_ms(i64::from(marks.start_ms)).max(0.0) as i32;
            let sel_x2 = view.x_at_ms(i64::from(marks.end_ms)).min(w as f32) as i32;
            let mut x1 = shade_x1.max(0);
            let mut x2 = shade_x2.min(w);
            let x3 = x1.max(sel_x2);
            let x4 = x2.max(sel_x2);
            x1 = x1.min(sel_x1);
            x2 = x2.min(sel_x1);
            out.push(fill(
                x1 as f32,
                0.0,
                (x2 + 1) as f32,
                h as f32,
                options.inactive_background,
            ));
            out.push(fill(
                x3 as f32,
                0.0,
                (x4 + 1) as f32,
                h as f32,
                options.inactive_background,
            ));
            for i in x1..x2 {
                if i >= 0 && i < drawn {
                    out.push(line(
                        i as f32,
                        columns.peak[i as usize] as f32,
                        i as f32,
                        (columns.min[i as usize] - 1) as f32,
                        options.waveform_inactive,
                        1.0,
                    ));
                }
            }
            for i in x3..x4 {
                if i >= 0 && i < drawn {
                    out.push(line(
                        i as f32,
                        columns.peak[i as usize] as f32,
                        i as f32,
                        (columns.min[i as usize] - 1) as f32,
                        options.waveform_inactive,
                        1.0,
                    ));
                }
            }
            let half = (options.line_boundary_width / 2) as f32;
            out.push(line(
                shade_x1 as f32 + half,
                0.0,
                shade_x1 as f32 + half,
                h as f32,
                options.inactive_boundary,
                options.line_boundary_width as f32,
            ));
            out.push(line(
                shade_x2 as f32 + half,
                0.0,
                shade_x2 as f32 + half,
                h as f32,
                options.inactive_boundary,
                options.line_boundary_width as f32,
            ));
        }
    }

    let samples = view.samples();
    if options.draw_second_boundaries && samples > 0 && view.sample_rate() > 0 {
        let start = view.position() * i64::from(samples);
        let rate = i64::from(view.sample_rate());
        let samples64 = i64::from(samples);
        let pix_bounds = rate / samples64;
        if pix_bounds >= 8 {
            for x in 0..w {
                if (i64::from(x) * samples64 + start) % rate < samples64 {
                    dashed_vertical(
                        &mut out,
                        x as f32,
                        0.0,
                        h as f32,
                        options.second_boundaries,
                        1.0,
                    );
                }
            }
        }
    }

    let boundary = options.line_boundary_width as f32;
    let start_draw = (line_start + i64::from(options.line_boundary_width / 2)) as i32;
    let flag_colour = options.line_start;
    out.push(line(
        start_draw as f32,
        0.0,
        start_draw as f32,
        h as f32,
        options.line_start,
        boundary,
    ));
    let emit_flags = |out: &mut Vec<AudioShape>, x: f32, dx: f32| {
        out.push(triangle(x, 0.0, x + dx, 0.0, x, 10.0, flag_colour));
        out.push(triangle(
            x,
            (h - 10) as f32,
            x + dx,
            h as f32,
            x,
            h as f32,
            flag_colour,
        ));
        out.push(line(x, 0.0, x + dx, 0.0, flag_colour, 1.0));
        out.push(line(x, (h - 10) as f32, x + dx, h as f32, flag_colour, 1.0));
    };
    emit_flags(&mut out, start_draw as f32, 10.0);
    let end_draw = (line_end + i64::from(options.line_boundary_width / 2)) as i32;
    out.push(line(
        end_draw as f32,
        0.0,
        end_draw as f32,
        h as f32,
        options.line_end,
        boundary,
    ));
    emit_flags(&mut out, end_draw as f32, -10.0);

    if let Some(ref overlay) = marks.karaoke_overlay {
        overlay(&mut out, view, line_start, text_width, options);
    }

    if options.draw_video_position
        && let Some(frame) = marks.video_frame
    {
        let rgb = options.cursor & 0x00FF_FFFF;
        let mut shade = |from_ms: i32, to_ms: i32, alpha: u32| {
            if to_ms <= from_ms {
                return;
            }
            let x1 = (view.x_at_ms(i64::from(from_ms + 1)) as i64).max(0);
            let x2 = (view.x_at_ms(i64::from(to_ms)) as i64 + 1).min(i64::from(w));
            if x1 < x2 {
                out.push(fill(
                    x1 as f32,
                    0.0,
                    x2 as f32,
                    h as f32,
                    (alpha << 24) | rgb,
                ));
            }
        };
        shade(frame.previous_ms, frame.start_ms, PREVIOUS_FRAME_ALPHA);
        shade(frame.start_ms, frame.next_ms, CURRENT_FRAME_ALPHA);
        dashed_vertical(
            &mut out,
            view.x_at_ms(i64::from(frame.start_ms)),
            0.0,
            h as f32,
            options.cursor,
            2.0,
        );
    }

    if options.draw_keyframes && !marks.keyframes_ms.is_empty() {
        let min_time = view.ms_at_x(0);
        let max_time = view.ms_at_x(i64::from(w));
        for &raw_cur in &marks.keyframes_ms {
            let mut cur = raw_cur;
            if cur >= min_time && cur <= max_time {
                cur = ((cur - 20) / 10) * 10;
                let x = view.x_at_ms(i64::from(cur)) as i32;
                out.push(line(
                    x as f32,
                    0.0,
                    x as f32,
                    h as f32,
                    options.keyframe,
                    1.0,
                ));
            }
            if cur > max_time {
                break;
            }
        }
    }

    if marks.modified || sel_start > sel_end {
        out.push(text_shape(
            if sel_start <= sel_end {
                "Modified".to_owned()
            } else {
                "Negative time".to_owned()
            },
            4.0,
            4.0,
            304.0,
            104.0,
            AudioShapeFont::Label,
            AudioShapeAlign::TopLeft,
            0xFFFF_0000,
            true,
        ));
    }

    timescale(&mut out, view, options, text_width);

    if let Some(mark_ms) = marks.mark_ms {
        let sel_mark = view.x_at_ms(i64::from(mark_ms)) as i64;
        if sel_mark >= 0 && sel_mark < i64::from(w) {
            out.push(line(
                (sel_mark + 1) as f32,
                0.0,
                (sel_mark + 1) as f32,
                h as f32,
                options.line_boundary_mark,
                2.0,
            ));
            let top = (h - marks.mark_text_height - 2) as f32;
            let left = (sel_mark - 150) as f32;
            out.push(text_shape(
                legacy_ass_time(mark_ms),
                left,
                top,
                left + 300.0,
                top + 100.0,
                AudioShapeFont::Label,
                AudioShapeAlign::TopCenter,
                0xFFFF_FFFF,
                true,
            ));
        }
    }

    if marks.focused {
        let r = (w - 1) as f32;
        let b = (h - 1) as f32;
        out.push(line(0.0, 0.0, r, 0.0, options.waveform, 1.0));
        out.push(line(r, 0.0, r, b, options.waveform, 1.0));
        out.push(line(r, b, 0.0, b, options.waveform, 1.0));
        out.push(line(0.0, b, 0.0, 0.0, options.waveform, 1.0));
    }
    out
}

pub fn audio_progress_scene(
    view: &AudioView,
    progress: f32,
    options: &AudioDisplayOptions,
) -> Vec<AudioShape> {
    let mut out = Vec::new();
    let w = view.width();
    let h = view.height();
    let display_h = h + view.timeline_height();
    if w < 1 || display_h < 1 {
        return out;
    }
    out.push(fill(
        0.0,
        0.0,
        w as f32,
        display_h as f32,
        options.background,
    ));
    let half_y = ((h + 20) / 2) as f32;
    let outer = [20.0, half_y - 20.0, (w - 20) as f32, half_y + 20.0];
    let inner = [21.0, half_y - 19.0, (w - 21) as f32, half_y + 19.0];
    for (f, colour) in [(outer, 0xFF00_FFFF), (inner, 0xFFFF_FFFF)] {
        out.push(line(f[0], f[1], f[2], f[1], colour, 1.0));
        out.push(line(f[2], f[1], f[2], f[3], colour, 1.0));
        out.push(line(f[2], f[3], f[0], f[3], colour, 1.0));
        out.push(line(f[0], f[3], f[0], f[1], colour, 1.0));
    }
    let rw = 22.0;
    out.push(line(
        rw,
        half_y,
        progress * (w - 44) as f32 + rw,
        half_y,
        0xFFFF_FFFF,
        37.0,
    ));
    out.push(text_shape(
        format!("{}%", (progress * 100.0) as i32),
        20.0,
        half_y - 20.0,
        (w - 20) as f32,
        half_y + 20.0,
        AudioShapeFont::Cursor,
        AudioShapeAlign::Center,
        0xFFFF_FFFF,
        true,
    ));
    out
}

pub fn audio_cursor(
    view: &AudioView,
    x: f32,
    playing: bool,
    options: &AudioDisplayOptions,
    karaoke: bool,
) -> Vec<AudioShape> {
    let mut out = Vec::new();
    let mut cursor = line(x, 0.0, x, view.height() as f32, options.cursor, 2.0);
    cursor.smooth = true;
    out.push(cursor);
    if !playing && options.draw_time_cursor {
        let ms = view.ms_at_x(x as i64);
        let top = if karaoke {
            (KARAOKE_ROW_HEIGHT + 2) as f32
        } else {
            5.0
        };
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
    use crate::timebase::{LegacyTimebase, audio_video_frame};

    fn width30(_: AudioShapeFont, _: &str) -> i32 {
        30
    }

    fn minute_view() -> AudioView {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 60);
        view.resize(1000, 150, 22, 16);
        view
    }

    fn shapes_of(all: &[AudioShape], kind: AudioShapeKind, colour: u32) -> Vec<&AudioShape> {
        all.iter()
            .filter(|s| s.kind == kind && s.colour == colour)
            .collect()
    }

    fn texts_of(all: &[AudioShape]) -> Vec<&str> {
        all.iter()
            .filter(|s| s.kind == AudioShapeKind::Text)
            .map(|s| s.text.as_str())
            .collect()
    }

    // parity: AudioScene.LegacyDashes
    #[test]
    fn legacy_dashes_match() {
        let dashes = legacy_dashes(0.0, 128.0, 3);
        assert_eq!(dashes.len(), 22);
        assert_eq!(dashes[0], (0.0, 3.0));
        assert_eq!(dashes[20], (120.0, 123.0));
        assert_eq!(dashes[21], (126.0, 128.0));
    }

    // parity: AudioScene.LineMarksAtLegacyPositions
    #[test]
    fn line_marks_at_legacy_positions() {
        let view = minute_view();
        let marks = AudioMarks {
            start_ms: 1000,
            end_ms: 2000,
            ..Default::default()
        };
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let scene = audio_scene(&view, &columns, &marks, &o, &width30, None);
        assert!(!scene.is_empty());
        assert_eq!(scene[0].kind, AudioShapeKind::Fill);
        assert_eq!(scene[0].colour, o.background);
        assert_eq!(scene[0].y2, 150.0);
        let selection = shapes_of(&scene, AudioShapeKind::Fill, o.selection_background);
        assert_eq!(selection.len(), 1);
        assert_eq!(selection[0].x1, 33.0);
        assert_eq!(selection[0].x2, 67.0);
        assert_eq!(selection[0].y2, 128.0);
        let selected = shapes_of(&scene, AudioShapeKind::Line, o.waveform_selected);
        assert_eq!(selected.len(), 33);
        assert_eq!(selected[0].x1, 33.5);
        assert_eq!(selected.last().unwrap().x1, 65.5);
        assert_eq!(selected[0].y1, 70.5);
        assert_eq!(selected[0].y2, 59.5);
        assert_eq!(
            shapes_of(&scene, AudioShapeKind::Line, o.waveform).len(),
            1000 - 33
        );
        let starts = shapes_of(&scene, AudioShapeKind::Line, o.line_start);
        assert!(starts.len() >= 2);
        assert_eq!(starts[0].x1, 34.0);
        assert_eq!(starts[0].y2, 128.0);
        assert_eq!(starts[0].width, 2.0);
        let flags = shapes_of(&scene, AudioShapeKind::Triangle, o.line_start);
        assert_eq!(flags.len(), 4);
        assert_eq!(flags[0].x2, 44.0);
        assert_eq!(flags[1].y1, 118.0);
        assert_eq!(flags[2].x1, 67.0);
        assert_eq!(flags[2].x2, 57.0);
        for t in texts_of(&scene) {
            assert!(t != "Modified" && t != "Negative time");
        }
    }

    // parity: AudioScene.NegativeAndModifiedLines
    #[test]
    fn negative_and_modified_lines() {
        let view = minute_view();
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let negative = AudioMarks {
            start_ms: 2000,
            end_ms: 1000,
            ..Default::default()
        };
        let scene = audio_scene(&view, &columns, &negative, &o, &width30, None);
        assert!(shapes_of(&scene, AudioShapeKind::Fill, o.selection_background).is_empty());
        assert!(shapes_of(&scene, AudioShapeKind::Line, o.waveform_selected).is_empty());
        assert_eq!(texts_of(&scene)[0], "Negative time");

        let modified = AudioMarks {
            start_ms: 1000,
            end_ms: 2000,
            modified: true,
            ..Default::default()
        };
        let scene = audio_scene(&view, &columns, &modified, &o, &width30, None);
        assert_eq!(texts_of(&scene)[0], "Modified");
        assert_eq!(
            shapes_of(&scene, AudioShapeKind::Line, o.waveform_modified).len(),
            33
        );
        for s in &scene {
            if s.kind == AudioShapeKind::Text && s.text == "Modified" {
                assert_eq!(s.x1, 4.0);
                assert_eq!(s.y1, 4.0);
                assert_eq!(s.colour, 0xFFFF_0000);
                assert!(s.outlined);
                assert_eq!(s.font, AudioShapeFont::Label);
            }
        }
    }

    // parity: AudioScene.InactiveLinesAndTheirOneColumnShades
    #[test]
    fn inactive_lines_and_their_one_column_shades() {
        let view = minute_view();
        let marks = AudioMarks {
            start_ms: 1000,
            end_ms: 2000,
            inactive: vec![(0, 900), (2500, 3000)],
            ..Default::default()
        };
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let scene = audio_scene(&view, &columns, &marks, &o, &width30, None);
        let shades = shapes_of(&scene, AudioShapeKind::Fill, o.inactive_background);
        assert_eq!(shades.len(), 4);
        assert_eq!((shades[0].x1, shades[0].x2), (0.0, 31.0));
        assert_eq!((shades[1].x1, shades[1].x2), (66.0, 67.0));
        assert_eq!((shades[2].x1, shades[2].x2), (33.0, 34.0));
        assert_eq!((shades[3].x1, shades[3].x2), (83.0, 101.0));
        let inactive = shapes_of(&scene, AudioShapeKind::Line, o.waveform_inactive);
        assert_eq!(inactive.len(), 30 + 17);
        assert_eq!(inactive[0].x1, 0.0);
        assert_eq!(inactive[0].y1, 70.0);
        assert_eq!(inactive[0].y2, 59.0);
        assert_eq!(inactive[30].x1, 83.0);
        let boundaries = shapes_of(&scene, AudioShapeKind::Line, o.inactive_boundary);
        assert_eq!(boundaries.len(), 4);
        assert_eq!(boundaries[0].x1, 1.0);
        assert_eq!(boundaries[1].x1, 31.0);
        assert_eq!(boundaries[2].x1, 84.0);
        assert_eq!(boundaries[3].x1, 101.0);

        let none = AudioDisplayOptions {
            inactive_lines: 0,
            ..Default::default()
        };
        assert!(
            shapes_of(
                &audio_scene(&view, &columns, &marks, &none, &width30, None),
                AudioShapeKind::Fill,
                o.inactive_background
            )
            .is_empty()
        );
    }

    // parity: AudioScene.VideoFrameShadesThePreviousAndCurrentFramesUnderTheKeyframes
    #[test]
    fn video_frame_shades_the_previous_and_current_frames_under_the_keyframes() {
        let view = minute_view();
        let mut marks = AudioMarks {
            start_ms: 1000,
            end_ms: 2000,
            keyframes_ms: vec![1000],
            video_frame: Some(audio_video_frame(&LegacyTimebase::new(vec![], 25.0), 25)),
            ..Default::default()
        };
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let rgb = o.cursor & 0x00FF_FFFF;
        let scene = audio_scene(&view, &columns, &marks, &o, &width30, None);
        let previous = shapes_of(&scene, AudioShapeKind::Fill, (55 << 24) | rgb);
        let current = shapes_of(&scene, AudioShapeKind::Fill, (95 << 24) | rgb);
        assert_eq!(previous.len(), 1);
        assert_eq!(current.len(), 1);
        assert_eq!(previous[0].x1, (view.x_at_ms(961) as i32) as f32);
        assert_eq!(previous[0].x2, (view.x_at_ms(1000) as i32 + 1) as f32);
        assert_eq!(current[0].x1, (view.x_at_ms(1001) as i32) as f32);
        assert_eq!(current[0].x2, (view.x_at_ms(1040) as i32 + 1) as f32);
        assert_eq!(current[0].y1, 0.0);
        assert_eq!(current[0].y2, view.height() as f32);
        let cursor_pos = scene
            .iter()
            .position(|s| s.kind == AudioShapeKind::Line && s.colour == o.cursor)
            .unwrap();
        let kf_pos = scene
            .iter()
            .position(|s| s.kind == AudioShapeKind::Line && s.colour == o.keyframe)
            .unwrap();
        assert!(cursor_pos < kf_pos);
        assert_eq!(
            shapes_of(&scene, AudioShapeKind::Line, o.cursor)[0].x1,
            view.x_at_ms(1000)
        );

        marks.video_frame = Some(audio_video_frame(&LegacyTimebase::new(vec![], 25.0), 0));
        let first = audio_scene(&view, &columns, &marks, &o, &width30, None);
        assert!(shapes_of(&first, AudioShapeKind::Fill, (55 << 24) | rgb).is_empty());
        assert_eq!(
            shapes_of(&first, AudioShapeKind::Fill, (95 << 24) | rgb).len(),
            1
        );

        let hidden = AudioDisplayOptions {
            draw_video_position: false,
            ..Default::default()
        };
        let none = audio_scene(&view, &columns, &marks, &hidden, &width30, None);
        assert!(shapes_of(&none, AudioShapeKind::Fill, (95 << 24) | rgb).is_empty());
        assert!(shapes_of(&none, AudioShapeKind::Line, hidden.cursor).is_empty());
    }

    // parity: AudioScene.KeyframeVideoAndRulerMarks
    #[test]
    fn keyframe_video_and_ruler_marks() {
        let view = minute_view();
        let marks = AudioMarks {
            start_ms: 1000,
            end_ms: 2000,
            keyframes_ms: vec![0, 1001, 2002, 70_000, 1500],
            video_frame: Some(AudioVideoFrame {
                previous_ms: 960,
                start_ms: 1001,
                next_ms: 1042,
                start_snap_ms: 980,
                end_snap_ms: 1020,
            }),
            ..Default::default()
        };
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let scene = audio_scene(&view, &columns, &marks, &o, &width30, None);
        let keyframes = shapes_of(&scene, AudioShapeKind::Line, o.keyframe);
        assert_eq!(keyframes.len(), 3);
        assert_eq!(keyframes[0].x1, 0.0);
        assert_eq!(keyframes[1].x1, 32.0);
        assert_eq!(keyframes[2].x1, 66.0);
        let video = shapes_of(&scene, AudioShapeKind::Line, o.cursor);
        assert_eq!(video.len(), 22);
        assert_eq!(video[0].x1, 1001.0 * 48.0 / 1440.0);
        assert_eq!(video[0].width, 2.0);
        assert_eq!(video[21].y2, 128.0);
        let seconds = shapes_of(&scene, AudioShapeKind::Line, o.second_boundaries);
        assert_eq!(seconds.len(), 30 * 22);
        assert_eq!(seconds[22].x1, 34.0);
        assert_eq!(seconds[44].x1, 67.0);
        let ruler = shapes_of(&scene, AudioShapeKind::Line, o.timescale_text);
        assert!(ruler.len() >= 3);
        assert_eq!(ruler[0].y1, 128.0);
        assert_eq!(ruler[1].x1, 0.0);
        assert_eq!(ruler[1].y2, 136.0);
        assert_eq!(ruler[2].x1, 17.0);
        assert_eq!(ruler[2].y2, 133.0);
        let labels: Vec<&str> = scene
            .iter()
            .filter(|s| s.kind == AudioShapeKind::Text && s.colour == o.timescale_text)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(labels.len(), 30);
        assert_eq!(labels[0], "0");
        assert_eq!(labels[1], "1");
        for s in &scene {
            if s.kind == AudioShapeKind::Text && s.text == "1" {
                assert_eq!(s.x1, (34 - 50) as f32);
                assert_eq!(s.y1, 136.0);
                assert_eq!(s.align, AudioShapeAlign::TopCenter);
            }
        }
    }

    // parity: AudioScene.RulerLabelsSkipWhenCrowdedAndFillWhenSparse
    #[test]
    fn ruler_labels_skip_when_crowded_and_fill_when_sparse() {
        let mut far = AudioView::new();
        far.set_samples_percent(100, false, 0.5, 0);
        far.set_source(48_000, 48_000 * 600);
        far.resize(1000, 150, 22, 16);
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let marks = AudioMarks::default();
        let labels = |view: &AudioView| -> Vec<String> {
            audio_scene(view, &columns, &marks, &o, &width30, None)
                .into_iter()
                .filter(|s| s.kind == AudioShapeKind::Text && s.colour == o.timescale_text)
                .map(|s| s.text)
                .collect()
        };
        let sparse = labels(&far);
        assert!(!sparse.is_empty());
        assert_eq!(sparse[0], "0");
        assert_eq!(sparse[1], "10");
        assert_eq!(sparse[6], "1:00");

        let mut close = AudioView::new();
        close.set_samples_percent(30, false, 0.5, 0);
        close.set_source(48_000, 48_000 * 600);
        close.resize(1000, 150, 22, 16);
        let dense = labels(&close);
        assert!(dense.len() >= 3);
        assert_eq!(dense[0], "0");
        assert_eq!(dense[1], "0.2");
        assert_eq!(dense[2], "0.4");
    }

    // parity: AudioScene.FocusBorderProgressAndCursor
    #[test]
    fn focus_border_progress_and_cursor() {
        let view = minute_view();
        let columns = WaveformColumns {
            min: vec![60; 1000],
            peak: vec![70; 1000],
        };
        let o = AudioDisplayOptions::default();
        let marks = AudioMarks {
            focused: true,
            ..Default::default()
        };
        let scene = audio_scene(&view, &columns, &marks, &o, &width30, None);
        let last = scene.last().unwrap();
        assert_eq!(last.kind, AudioShapeKind::Line);
        assert_eq!(last.colour, o.waveform);
        assert_eq!(last.y1, 127.0);
        let right = &scene[scene.len() - 3];
        assert_eq!(right.x1, 999.0);

        let progress = audio_progress_scene(&view, 0.5, &o);
        assert_eq!(progress.len(), 1 + 8 + 2);
        assert_eq!(progress[1].colour, 0xFF00_FFFF);
        assert_eq!(progress[1].y1, 54.0);
        assert_eq!(progress[9].width, 37.0);
        assert_eq!(progress[9].x2, 500.0);
        assert_eq!(progress[10].text, "50%");

        let cursor = audio_cursor(&view, 100.0, false, &o, false);
        assert_eq!(cursor.len(), 2);
        assert!(cursor[0].smooth);
        assert_eq!(cursor[0].width, 2.0);
        assert_eq!(cursor[1].text, "0:00:03.00");
        assert_eq!(cursor[1].x1, -50.0);
        assert_eq!(cursor[1].x2, 250.0);
        assert_eq!(cursor[1].y1, 5.0);
        assert_eq!(audio_cursor(&view, 100.0, true, &o, false).len(), 1);
    }

    // parity: AudioScene.LegacyAssTime
    #[test]
    fn legacy_ass_time_formats() {
        assert_eq!(legacy_ass_time(3_723_456), "1:02:03.45");
        assert_eq!(legacy_ass_time(-5), "0:00:00.00");
    }

    // parity: AudioScene.SpectrumReplacesTheWaveform
    #[test]
    fn spectrum_replaces_the_waveform() {
        let mut view = AudioView::new();
        view.set_samples_percent(50, false, 0.5, 0);
        view.set_source(48_000, 48_000 * 60);
        view.resize(200, 100, 22, 16);
        let columns = WaveformColumns {
            min: vec![60; 200],
            peak: vec![40; 200],
        };
        let marks = AudioMarks {
            start_ms: 1000,
            end_ms: 2000,
            inactive: vec![(2500, 3000)],
            ..Default::default()
        };
        let options = AudioDisplayOptions::default();
        let picture = Arc::new(AudioImage {
            width: 200,
            height: 100,
            bgra: vec![0xFF; 200 * 100 * 4],
        });
        let scene = audio_scene(
            &view,
            &columns,
            &marks,
            &options,
            &width30,
            Some(Arc::clone(&picture)),
        );
        assert!(scene.len() >= 2);
        assert_eq!(scene[0].kind, AudioShapeKind::Fill);
        assert_eq!(scene[1].kind, AudioShapeKind::Image);
        assert_eq!(
            scene[1].image.as_ref().map(Arc::as_ptr),
            Some(Arc::as_ptr(&picture))
        );
        assert_eq!(scene[1].x2, 200.0);
        for s in &scene {
            assert!(
                !(s.kind == AudioShapeKind::Line
                    && (s.colour == options.waveform_inactive
                        || s.colour == options.waveform_selected))
            );
        }
        let shades = shapes_of(&scene, AudioShapeKind::Fill, options.inactive_background).len();
        assert_eq!(shades, 2);
        let waveform = audio_scene(&view, &columns, &marks, &options, &width30, None);
        let lines = shapes_of(&waveform, AudioShapeKind::Line, options.waveform).len();
        assert!(lines >= 150);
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
