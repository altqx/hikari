use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, Context, Corners, IntoElement, PathBuilder, Pixels, Render, RenderImage,
    SharedString, StyleRefinement, Window, canvas, div, fill, point, prelude::*, px, size,
};
use hikari_audio_core::{
    AudioDisplayOptions, AudioShape, AudioShapeAlign, AudioShapeFont, AudioShapeKind,
    AudioVideoFrame, AudioView, KaraokeOverlayFn, WaveformColumns, legacy_ass_time, legacy_dashes,
};
use hikari_theme::Colour;

use crate::paint::{
    AudioTextCache, paint_audio_shapes_cached, paint_spectrum_tiles, paint_text_shape,
};
use crate::spectrum_tiles::bgra_to_render_image;

const PREVIOUS_FRAME_ALPHA: u32 = 55;
const CURRENT_FRAME_ALPHA: u32 = 95;

#[derive(Clone, Debug, Default)]
pub(super) struct BackdropSnapshot {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) timeline_height: i32,
    pub(super) position: i64,
    pub(super) samples: i32,
    pub(super) sample_rate: i32,
    pub(super) background: u32,
    pub(super) timescale_background: u32,
    pub(super) timescale_text: u32,
    pub(super) spectrum_mode: bool,
    pub(super) spectrum_tiles: Vec<(f32, f32, Arc<RenderImage>)>,
    pub(super) scale_factor_bits: u32,
    pub(super) font_family: SharedString,
}

impl PartialEq for BackdropSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.timeline_height == other.timeline_height
            && self.position == other.position
            && self.samples == other.samples
            && self.sample_rate == other.sample_rate
            && self.background == other.background
            && self.timescale_background == other.timescale_background
            && self.timescale_text == other.timescale_text
            && self.spectrum_mode == other.spectrum_mode
            && self.scale_factor_bits == other.scale_factor_bits
            && self.font_family == other.font_family
            && self.spectrum_tiles.len() == other.spectrum_tiles.len()
            && self.spectrum_tiles.iter().zip(&other.spectrum_tiles).all(
                |((ax, aw, ai), (bx, bw, bi))| {
                    ax.to_bits() == bx.to_bits()
                        && aw.to_bits() == bw.to_bits()
                        && Arc::ptr_eq(ai, bi)
                },
            )
    }
}

impl Eq for BackdropSnapshot {}

pub(super) struct AudioBackdropView {
    snapshot: BackdropSnapshot,
    text_cache: Rc<RefCell<AudioTextCache>>,
    render_count: u64,
}

impl AudioBackdropView {
    pub(super) fn new(text_cache: Rc<RefCell<AudioTextCache>>) -> Self {
        Self {
            snapshot: BackdropSnapshot::default(),
            text_cache,
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(gpui::relative(1.0).into());
        style.size.height = Some(gpui::relative(1.0).into());
        style
    }

    pub(super) fn snapshot(&self) -> &BackdropSnapshot {
        &self.snapshot
    }

    pub(super) fn replace_snapshot(&mut self, next: BackdropSnapshot) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        true
    }

    pub(super) fn clear_spectrum_tiles(&mut self) {
        self.snapshot.spectrum_tiles.clear();
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }
}

impl Render for AudioBackdropView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let snap = self.snapshot.clone();
        let text_cache = Rc::clone(&self.text_cache);
        div().size_full().child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, cx| {
                    paint_backdrop(window, cx, bounds, &snap, &mut text_cache.borrow_mut());
                },
            )
            .size_full(),
        )
    }
}

fn paint_backdrop(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    snap: &BackdropSnapshot,
    cache: &mut AudioTextCache,
) {
    let w = snap.width;
    let h = snap.height;
    let display_h = h + snap.timeline_height;
    if w < 1 || display_h < 1 {
        return;
    }
    let origin = bounds.origin;
    let bg_rect = Bounds::new(origin, size(px(w as f32), px(display_h as f32)));
    window.paint_quad(fill(bg_rect, Colour(snap.background).to_gpui_rgba()));

    if snap.spectrum_mode && !snap.spectrum_tiles.is_empty() && h > 0 {
        paint_spectrum_tiles(window, bounds, 0.0, h as f32, &snap.spectrum_tiles);
    }

    paint_timescale(window, cx, bounds, snap, cache);
}

fn paint_timescale(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    snap: &BackdropSnapshot,
    cache: &mut AudioTextCache,
) {
    let w = snap.width;
    let h = snap.height;
    let timeline_h = snap.timeline_height;
    let origin = bounds.origin;
    let ts_bg = Colour(snap.timescale_background).to_gpui_rgba();
    let ts_ink = Colour(snap.timescale_text).to_gpui_rgba();
    let base_font = window.text_style().font();
    cache.sync_window(window);

    let samples = snap.samples;
    let rate = i64::from(snap.sample_rate);
    if rate <= 0 || samples <= 0 {
        window.paint_layer(|window| {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, origin.y + px(h as f32)),
                    size(px(w as f32), px(timeline_h.max(1) as f32)),
                ),
                ts_bg,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, origin.y + px(h as f32 - 0.5)),
                    size(px(w as f32), px(1.0)),
                ),
                ts_ink,
            ));
        });
        return;
    }

    let start = snap.position * i64::from(samples);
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
                let tw = cache.get_or_measure_width(AudioShapeFont::Scale, sample_text, || {
                    let (font_px, weight) = crate::paint::shape_font_spec(AudioShapeFont::Scale);
                    let mut font = base_font.clone();
                    font.weight = weight;
                    let run = gpui::TextRun {
                        len: sample_text.len(),
                        font,
                        ..Default::default()
                    };
                    let line = window.text_system().shape_line(
                        SharedString::from(sample_text),
                        px(font_px),
                        &[run],
                        None,
                    );
                    f32::from(line.width).round() as i32
                });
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

    let mut pix_bounds = (rate / (samples64 * 10)) as i32;
    if pix_bounds <= 1 {
        pix_bounds = 1;
    } else if pix_bounds > 10 {
        pix_bounds = 10;
    } else {
        pix_bounds = (pix_bounds / 2) * 2;
    }
    let sub_rate = rate / i64::from(pix_bounds);

    let mut labels: Vec<(i32, i64, bool)> = Vec::new();
    window.paint_layer(|window| {
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x, origin.y + px(h as f32)),
                size(px(w as f32), px(timeline_h.max(1) as f32)),
            ),
            ts_bg,
        ));
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x, origin.y + px(h as f32 - 0.5)),
                size(px(w as f32), px(1.0)),
            ),
            ts_ink,
        ));
        for x in 0..w {
            let pos = i64::from(x) * samples64 + start;
            if pos % rate < samples64 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(x as f32 - 0.5), origin.y + px((h + 2) as f32)),
                        size(px(1.0), px(6.0)),
                    ),
                    ts_ink,
                ));
                let s = (pos / rate) as i32;
                if s % lines_modulo == 0 {
                    labels.push((x, pos, false));
                }
            } else if pos % sub_rate < samples64 {
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(x as f32 - 0.5), origin.y + px((h + 2) as f32)),
                        size(px(1.0), px(3.0)),
                    ),
                    ts_ink,
                ));
                let ms = ((pos / sub_rate) % i64::from(pix_bounds)) as i32;
                if other_lines_modulo != 0 && (ms % other_lines_modulo == 0) && pix_bounds == 10 {
                    labels.push((x, pos, true));
                }
            }
        }
    });

    for (x, pos, draw_ms) in labels {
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
        let shape = AudioShape {
            kind: AudioShapeKind::Text,
            colour: snap.timescale_text,
            x1: (x - 50) as f32,
            y1: (h + 8) as f32,
            x2: (x + 50) as f32,
            y2: (h + 48) as f32,
            text: label,
            font: AudioShapeFont::Scale,
            align: AudioShapeAlign::TopCenter,
            outlined: false,
            ..Default::default()
        };
        paint_text_shape(window, cx, origin, &shape, &base_font, cache);
    }
}

#[derive(Clone, Debug, Default)]
pub(super) struct GridlinesSnapshot {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) position: i64,
    pub(super) samples: i32,
    pub(super) sample_rate: i32,
    pub(super) draw_second_boundaries: bool,
    pub(super) second_boundaries: u32,
    pub(super) draw_keyframes: bool,
    pub(super) keyframe_colour: u32,
    pub(super) keyframes_gen: u64,
    pub(super) keyframes_ms: Arc<[i32]>,
}

impl PartialEq for GridlinesSnapshot {
    fn eq(&self, other: &Self) -> bool {
        self.width == other.width
            && self.height == other.height
            && self.position == other.position
            && self.samples == other.samples
            && self.sample_rate == other.sample_rate
            && self.draw_second_boundaries == other.draw_second_boundaries
            && self.second_boundaries == other.second_boundaries
            && self.draw_keyframes == other.draw_keyframes
            && self.keyframe_colour == other.keyframe_colour
            && self.keyframes_gen == other.keyframes_gen
            && Arc::ptr_eq(&self.keyframes_ms, &other.keyframes_ms)
    }
}

impl Eq for GridlinesSnapshot {}

pub(super) struct AudioGridlinesView {
    snapshot: GridlinesSnapshot,
    render_count: u64,
}

impl AudioGridlinesView {
    pub(super) fn new() -> Self {
        Self {
            snapshot: GridlinesSnapshot::default(),
            render_count: 0,
        }
    }

    pub(super) fn cached_style() -> StyleRefinement {
        let mut style = StyleRefinement::default();
        style.size.width = Some(gpui::relative(1.0).into());
        style.size.height = Some(gpui::relative(1.0).into());
        style
    }

    pub(super) fn snapshot(&self) -> &GridlinesSnapshot {
        &self.snapshot
    }

    pub(super) fn replace_snapshot(&mut self, next: GridlinesSnapshot) -> bool {
        if self.snapshot == next {
            return false;
        }
        self.snapshot = next;
        true
    }

    #[cfg(test)]
    pub(super) fn render_count(&self) -> u64 {
        self.render_count
    }
}

impl Render for AudioGridlinesView {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        self.render_count += 1;
        let snap = self.snapshot.clone();
        div().size_full().child(
            canvas(
                |_, _, _| {},
                move |bounds, (), window, _| {
                    paint_gridlines(window, bounds, &snap);
                },
            )
            .size_full(),
        )
    }
}

pub(super) fn second_boundary_xs(start: i64, width: i32, samples: i32, rate: i64) -> Vec<i32> {
    if width < 1 || samples <= 0 || rate <= 0 || (rate / i64::from(samples)) < 8 {
        return Vec::new();
    }
    let samples64 = i64::from(samples);
    let mut xs = Vec::new();
    let mut sec = if start <= 0 { 0 } else { start / rate };
    let end_sample = start.saturating_add(i64::from(width).saturating_mul(samples64));
    loop {
        let sample_pos = sec.saturating_mul(rate);
        if sample_pos >= end_sample {
            break;
        }
        let diff = sample_pos - start;
        if diff > -samples64 {
            let x = if diff <= 0 {
                0
            } else {
                ((diff + samples64 - 1) / samples64) as i32
            };
            if x < width {
                xs.push(x);
            }
        }
        sec += 1;
    }
    xs
}

fn paint_gridlines(window: &mut Window, bounds: Bounds<Pixels>, snap: &GridlinesSnapshot) {
    let w = snap.width;
    let h = snap.height;
    if w < 1 || h < 1 {
        return;
    }
    let origin = bounds.origin;
    let samples = snap.samples;
    let rate = i64::from(snap.sample_rate);
    let has_seconds =
        snap.draw_second_boundaries && samples > 0 && rate > 0 && (rate / i64::from(samples)) >= 8;
    let has_keyframes =
        snap.draw_keyframes && !snap.keyframes_ms.is_empty() && samples > 0 && rate > 0;
    if !has_seconds && !has_keyframes {
        return;
    }

    window.paint_layer(|window| {
        if has_seconds {
            let sec_colour = Colour(snap.second_boundaries).to_gpui_rgba();
            let start = snap.position * i64::from(samples);
            let dashes = legacy_dashes(0.0, h as f32, 3);
            for x in second_boundary_xs(start, w, samples, rate) {
                let xf = x as f32 - 0.5;
                for &(from, to) in &dashes {
                    let top = from.min(to);
                    let dh = (to - from).abs().max(1.0);
                    window.paint_quad(fill(
                        Bounds::new(
                            point(origin.x + px(xf), origin.y + px(top)),
                            size(px(1.0), px(dh)),
                        ),
                        sec_colour,
                    ));
                }
            }
        }

        if has_keyframes {
            let kf_colour = Colour(snap.keyframe_colour).to_gpui_rgba();
            let samples64 = i64::from(samples);
            let start = snap.position * samples64;
            let ms_at_x = |x: i64| -> i32 { ((x * samples64 + start) * 1000 / rate) as i32 };
            let x_at_ms = |ms: i64| -> f32 {
                let sample = ms * rate / 1000;
                ((sample - start) as f64 / samples64 as f64) as f32
            };
            let min_time = ms_at_x(0);
            let max_time = ms_at_x(i64::from(w));
            let first_idx = snap.keyframes_ms.partition_point(|&ms| ms < min_time);
            for &raw_cur in &snap.keyframes_ms[first_idx..] {
                let mut cur = raw_cur;
                if cur > max_time {
                    break;
                }
                cur = ((cur - 20) / 10) * 10;
                let x = x_at_ms(i64::from(cur)) as i32;
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(x as f32 - 0.5), origin.y),
                        size(px(1.0), px(h as f32)),
                    ),
                    kf_colour,
                ));
            }
        }
    });
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct WaveformImageKey {
    pub(super) audio_generation: u64,
    pub(super) decoded_samples: i64,
    pub(super) finished: bool,
    pub(super) position_sample: i64,
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) samples_per_px: i32,
    pub(super) scale_bits: u32,
    pub(super) waveform_colour: u32,
    pub(super) selected_colour: u32,
    pub(super) inactive_colour: u32,
}

#[derive(Clone)]
pub(super) struct PromotedWaveformImages {
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) normal: Arc<RenderImage>,
    pub(super) selected: Option<Arc<RenderImage>>,
    pub(super) inactive: Option<Arc<RenderImage>>,
}

#[derive(Default)]
pub(super) struct WaveformImageCache {
    key: Option<WaveformImageKey>,
    streak: u32,
    normal: Option<Arc<RenderImage>>,
    selected: Option<Arc<RenderImage>>,
    inactive: Option<Arc<RenderImage>>,
    promotions: u64,
    image_hits: u64,
}

pub(super) fn straight_bgra(argb: u32) -> [u8; 4] {
    let a = ((argb >> 24) & 0xff) as u8;
    if a == 0 {
        return [0, 0, 0, 0];
    }
    let r = ((argb >> 16) & 0xff) as u8;
    let g = ((argb >> 8) & 0xff) as u8;
    let b = (argb & 0xff) as u8;
    [b, g, r, a]
}

const MAX_WAVEFORM_IMAGE_BYTES: usize = 64 * 1024 * 1024;

pub(super) fn rasterize_waveform_image(
    columns: &WaveformColumns,
    width: i32,
    height: i32,
    colour: u32,
    inactive_offset: bool,
) -> Option<Arc<RenderImage>> {
    if width <= 0 || height <= 0 {
        return None;
    }
    let w = width as usize;
    let h = height as usize;
    let byte_len = w.checked_mul(h)?.checked_mul(4)?;
    if byte_len > MAX_WAVEFORM_IMAGE_BYTES {
        return None;
    }
    let drawn = w.min(columns.min.len()).min(columns.peak.len());
    let mut bgra = vec![0u8; byte_len];
    let px_col = straight_bgra(colour);
    for x in 0..drawn {
        let (y_top, y_bot) = if inactive_offset {
            let a = columns.peak[x];
            let b = columns.min[x] - 1;
            let top = a.min(b).clamp(0, height - 1) as usize;
            let bot = (top + (b - a).unsigned_abs().max(1) as usize).min(h);
            (top, bot)
        } else {
            let top_f = (columns.peak[x] as f32 + 0.5).min(columns.min[x] as f32 - 0.5);
            let h_f = ((columns.min[x] as f32 - 0.5) - (columns.peak[x] as f32 + 0.5))
                .abs()
                .max(1.0);
            let top = (top_f.floor() as i32).clamp(0, height - 1) as usize;
            let bot = ((top_f + h_f).ceil() as i32).clamp(top as i32 + 1, height) as usize;
            (top, bot)
        };
        for y in y_top..y_bot {
            let off = (y * w + x) * 4;
            bgra[off..off + 4].copy_from_slice(&px_col);
        }
    }
    bgra_to_render_image(bgra, width as u32, height as u32)
}

impl WaveformImageCache {
    pub(super) fn prepare(
        &mut self,
        key: WaveformImageKey,
        columns: &WaveformColumns,
        need_selected: bool,
        need_inactive: bool,
        window: &mut Window,
    ) -> Option<PromotedWaveformImages> {
        if key.width <= 0 || key.height <= 0 || columns.min.is_empty() {
            self.clear(window);
            return None;
        }
        if self.key != Some(key) {
            self.drop_images(window);
            self.key = Some(key);
            self.streak = 1;
            return None;
        }
        self.streak = self.streak.saturating_add(1);
        if self.streak < 2 {
            return None;
        }
        if self.normal.is_none() {
            self.normal = rasterize_waveform_image(
                columns,
                key.width,
                key.height,
                key.waveform_colour,
                false,
            );
            self.promotions += 1;
        } else {
            self.image_hits += 1;
        }
        let normal = Arc::clone(self.normal.as_ref()?);
        let selected = if need_selected {
            if key.selected_colour == key.waveform_colour {
                Some(Arc::clone(&normal))
            } else {
                if self.selected.is_none() {
                    self.selected = rasterize_waveform_image(
                        columns,
                        key.width,
                        key.height,
                        key.selected_colour,
                        false,
                    );
                }
                self.selected.clone()
            }
        } else {
            None
        };
        let inactive = if need_inactive {
            if self.inactive.is_none() {
                self.inactive = rasterize_waveform_image(
                    columns,
                    key.width,
                    key.height,
                    key.inactive_colour,
                    true,
                );
            }
            self.inactive.clone()
        } else {
            None
        };
        Some(PromotedWaveformImages {
            width: key.width as f32,
            height: key.height as f32,
            normal,
            selected,
            inactive,
        })
    }

    pub(super) fn clear(&mut self, window: &mut Window) {
        self.drop_images(window);
        self.key = None;
        self.streak = 0;
    }

    pub(super) fn take_images(&mut self) -> Vec<Arc<RenderImage>> {
        self.key = None;
        self.streak = 0;
        let mut out = Vec::with_capacity(3);
        if let Some(img) = self.normal.take() {
            out.push(img);
        }
        if let Some(img) = self.selected.take() {
            out.push(img);
        }
        if let Some(img) = self.inactive.take() {
            out.push(img);
        }
        out
    }

    #[cfg(test)]
    pub(super) fn has_images(&self) -> bool {
        self.normal.is_some() || self.selected.is_some() || self.inactive.is_some()
    }

    fn drop_images(&mut self, window: &mut Window) {
        if let Some(img) = self.normal.take() {
            let _ = window.drop_image(img);
        }
        if let Some(img) = self.selected.take() {
            let _ = window.drop_image(img);
        }
        if let Some(img) = self.inactive.take() {
            let _ = window.drop_image(img);
        }
    }

    #[cfg(test)]
    pub(super) fn promotions(&self) -> u64 {
        self.promotions
    }

    #[cfg(test)]
    pub(super) fn image_hits(&self) -> u64 {
        self.image_hits
    }
}

pub(super) struct WaveformLayerData {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) spectrum_mode: bool,
    pub(super) line_start: i64,
    pub(super) line_end: i64,
    pub(super) sel_start_cap: i64,
    pub(super) sel_end_cap: i64,
    pub(super) draw_selection_background: bool,
    pub(super) selection_bg_colour: u32,
    pub(super) waveform_colour: u32,
    pub(super) waveform_sel_colour: u32,
    pub(super) inactive_bg_colour: u32,
    pub(super) inactive_waveform_colour: u32,
    pub(super) inactive_boundary_colour: u32,
    pub(super) line_boundary_width: f32,
    pub(super) inactive_ranges: Vec<(i32, i32, i32, i32, i32, i32)>,
    pub(super) promoted: Option<PromotedWaveformImages>,
    pub(super) columns: Option<Arc<WaveformColumns>>,
}

fn paint_clipped_waveform_image(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    x0: f32,
    x1: f32,
    img_w: f32,
    img_h: f32,
    img: &Arc<RenderImage>,
) {
    let left = x0.max(0.0).min(img_w);
    let right = x1.max(0.0).min(img_w);
    if right <= left {
        return;
    }
    let origin = bounds.origin;
    let clip = Bounds::new(
        point(origin.x + px(left), origin.y),
        size(px(right - left), px(img_h)),
    );
    let image_bounds = Bounds::new(origin, size(px(img_w), px(img_h)));
    let _ = window.paint_image(
        clip,
        image_bounds,
        Corners::all(px(0.0)),
        Arc::clone(img),
        0,
        false,
    );
}

pub(super) fn paint_waveform_layer(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    data: &WaveformLayerData,
) {
    let w = data.width;
    let h = data.height;
    if w < 1 || h < 1 {
        return;
    }
    let origin = bounds.origin;
    let hf = h as f32;

    if data.line_start < data.line_end && data.draw_selection_background {
        let left = data.line_start as f32;
        let right = (data.line_end + 1) as f32;
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(left), origin.y),
                size(px((right - left).max(1.0)), px(hf)),
            ),
            Colour(data.selection_bg_colour).to_gpui_rgba(),
        ));
    }

    if !data.spectrum_mode {
        if let Some(promoted) = &data.promoted {
            let s0 = data.sel_start_cap as f32;
            let s1 = data.sel_end_cap as f32;
            if let Some(selected) = &promoted.selected {
                paint_clipped_waveform_image(
                    window,
                    bounds,
                    0.0,
                    s0,
                    promoted.width,
                    promoted.height,
                    &promoted.normal,
                );
                paint_clipped_waveform_image(
                    window,
                    bounds,
                    s0,
                    s1,
                    promoted.width,
                    promoted.height,
                    selected,
                );
                paint_clipped_waveform_image(
                    window,
                    bounds,
                    s1,
                    promoted.width,
                    promoted.width,
                    promoted.height,
                    &promoted.normal,
                );
            } else {
                paint_clipped_waveform_image(
                    window,
                    bounds,
                    0.0,
                    promoted.width,
                    promoted.width,
                    promoted.height,
                    &promoted.normal,
                );
            }
        } else if let Some(columns) = &data.columns {
            let drawn = w
                .min(columns.min.len() as i32)
                .min(columns.peak.len() as i32);
            if drawn > 0 {
                let normal_c = Colour(data.waveform_colour).to_gpui_rgba();
                let sel_c = Colour(data.waveform_sel_colour).to_gpui_rgba();
                window.paint_layer(|window| {
                    for i in 0..drawn {
                        let selected =
                            i64::from(i) >= data.sel_start_cap && i64::from(i) < data.sel_end_cap;
                        let peak = columns.peak[i as usize] as f32 + 0.5;
                        let min = columns.min[i as usize] as f32 - 0.5;
                        let top = peak.min(min);
                        let ch = (min - peak).abs().max(1.0);
                        window.paint_quad(fill(
                            Bounds::new(
                                point(origin.x + px(i as f32), origin.y + px(top)),
                                size(px(1.0), px(ch)),
                            ),
                            if selected { sel_c } else { normal_c },
                        ));
                    }
                });
            }
        }
    }

    if !data.inactive_ranges.is_empty() {
        let inactive_bg = Colour(data.inactive_bg_colour).to_gpui_rgba();
        let inactive_wave = Colour(data.inactive_waveform_colour).to_gpui_rgba();
        let inactive_border = Colour(data.inactive_boundary_colour).to_gpui_rgba();
        let half = (data.line_boundary_width as i32 / 2) as f32;
        let stroke = data.line_boundary_width.max(1.0);
        for &(shade_x1, shade_x2, x1, x2, x3, x4) in &data.inactive_ranges {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + px(x1 as f32), origin.y),
                    size(px(((x2 + 1) - x1).max(1) as f32), px(hf)),
                ),
                inactive_bg,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + px(x3 as f32), origin.y),
                    size(px(((x4 + 1) - x3).max(1) as f32), px(hf)),
                ),
                inactive_bg,
            ));
            if !data.spectrum_mode {
                if let Some(inactive_img) = data.promoted.as_ref().and_then(|p| p.inactive.as_ref())
                {
                    let promoted = data.promoted.as_ref().unwrap();
                    paint_clipped_waveform_image(
                        window,
                        bounds,
                        x1 as f32,
                        x2 as f32,
                        promoted.width,
                        promoted.height,
                        inactive_img,
                    );
                    paint_clipped_waveform_image(
                        window,
                        bounds,
                        x3 as f32,
                        x4 as f32,
                        promoted.width,
                        promoted.height,
                        inactive_img,
                    );
                } else if let Some(columns) = &data.columns {
                    let drawn = w
                        .min(columns.min.len() as i32)
                        .min(columns.peak.len() as i32);
                    window.paint_layer(|window| {
                        for (a, b) in [(x1, x2), (x3, x4)] {
                            for i in a..b {
                                if i >= 0 && i < drawn {
                                    let peak = columns.peak[i as usize] as f32;
                                    let min = (columns.min[i as usize] - 1) as f32;
                                    let top = peak.min(min);
                                    let ch = (min - peak).abs().max(1.0);
                                    window.paint_quad(fill(
                                        Bounds::new(
                                            point(
                                                origin.x + px(i as f32 - 0.5),
                                                origin.y + px(top),
                                            ),
                                            size(px(1.0), px(ch)),
                                        ),
                                        inactive_wave,
                                    ));
                                }
                            }
                        }
                    });
                }
            }
            window.paint_quad(fill(
                Bounds::new(
                    point(
                        origin.x + px(shade_x1 as f32 + half - stroke * 0.5),
                        origin.y,
                    ),
                    size(px(stroke), px(hf)),
                ),
                inactive_border,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(
                        origin.x + px(shade_x2 as f32 + half - stroke * 0.5),
                        origin.y,
                    ),
                    size(px(stroke), px(hf)),
                ),
                inactive_border,
            ));
        }
    }
}

#[derive(Clone, Copy)]
pub(super) struct VideoFrameOverlay {
    prev: Option<(i64, i64)>,
    curr: Option<(i64, i64)>,
    line_x: f32,
}

pub(super) struct ForegroundOverlayData {
    pub(super) width: i32,
    pub(super) height: i32,
    pub(super) line_start: i64,
    pub(super) line_end: i64,
    pub(super) line_boundary_width: i32,
    pub(super) line_start_colour: u32,
    pub(super) line_end_colour: u32,
    pub(super) cursor_colour: u32,
    pub(super) waveform_colour: u32,
    pub(super) line_boundary_mark: u32,
    pub(super) modified: bool,
    pub(super) focused: bool,
    pub(super) mark: Option<(i64, i32)>,
    pub(super) video_frame: Option<VideoFrameOverlay>,
    pub(super) karaoke_shapes: Vec<AudioShape>,
    pub(super) cursor_shapes: Vec<AudioShape>,
}

pub(super) fn compute_video_frame_overlay(
    view: &AudioView,
    options: &AudioDisplayOptions,
    frame: Option<AudioVideoFrame>,
) -> Option<VideoFrameOverlay> {
    if !options.draw_video_position {
        return None;
    }
    let frame = frame?;
    let w = i64::from(view.width());
    let span = |from_ms: i32, to_ms: i32| -> Option<(i64, i64)> {
        if to_ms <= from_ms {
            return None;
        }
        let x1 = (view.x_at_ms(i64::from(from_ms + 1)) as i64).max(0);
        let x2 = (view.x_at_ms(i64::from(to_ms)) as i64 + 1).min(w);
        (x1 < x2).then_some((x1, x2))
    };
    Some(VideoFrameOverlay {
        prev: span(frame.previous_ms, frame.start_ms),
        curr: span(frame.start_ms, frame.next_ms),
        line_x: view.x_at_ms(i64::from(frame.start_ms)),
    })
}

pub(super) fn build_karaoke_shapes(
    overlay: Option<&KaraokeOverlayFn>,
    view: &AudioView,
    line_start: i64,
    text_width: &dyn Fn(AudioShapeFont, &str) -> i32,
    options: &AudioDisplayOptions,
) -> Vec<AudioShape> {
    let mut out = Vec::new();
    if let Some(overlay) = overlay {
        overlay(&mut out, view, line_start, text_width, options);
    }
    out
}

pub(super) fn paint_foreground_overlay(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    data: &ForegroundOverlayData,
    cache: &mut AudioTextCache,
) {
    let w = data.width;
    let h = data.height;
    if w < 1 || h < 1 {
        return;
    }
    let origin = bounds.origin;
    let hf = h as f32;
    let boundary = (data.line_boundary_width as f32).max(1.0);
    let half = i64::from(data.line_boundary_width / 2);
    let start_x = (data.line_start + half) as i32 as f32;
    let end_x = (data.line_end + half) as i32 as f32;
    let start_colour = Colour(data.line_start_colour).to_gpui_rgba();
    let end_colour = Colour(data.line_end_colour).to_gpui_rgba();

    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(start_x - boundary * 0.5), origin.y),
            size(px(boundary), px(hf)),
        ),
        start_colour,
    ));
    paint_flags(window, origin, start_x, 10.0, hf, start_colour);

    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(end_x - boundary * 0.5), origin.y),
            size(px(boundary), px(hf)),
        ),
        end_colour,
    ));
    paint_flags(window, origin, end_x, -10.0, hf, start_colour);

    if !data.karaoke_shapes.is_empty() {
        paint_audio_shapes_cached(window, cx, bounds, &data.karaoke_shapes, cache);
    }

    if let Some(vf) = data.video_frame {
        let rgb = data.cursor_colour & 0x00FF_FFFF;
        if let Some((x1, x2)) = vf.prev {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + px(x1 as f32), origin.y),
                    size(px((x2 - x1).max(1) as f32), px(hf)),
                ),
                Colour((PREVIOUS_FRAME_ALPHA << 24) | rgb).to_gpui_rgba(),
            ));
        }
        if let Some((x1, x2)) = vf.curr {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + px(x1 as f32), origin.y),
                    size(px((x2 - x1).max(1) as f32), px(hf)),
                ),
                Colour((CURRENT_FRAME_ALPHA << 24) | rgb).to_gpui_rgba(),
            ));
        }
        let cursor_rgba = Colour(data.cursor_colour).to_gpui_rgba();
        window.paint_layer(|window| {
            for (from, to) in legacy_dashes(0.0, hf, 3) {
                let top = from.min(to);
                let dh = (to - from).abs().max(1.0);
                window.paint_quad(fill(
                    Bounds::new(
                        point(origin.x + px(vf.line_x - 1.0), origin.y + px(top)),
                        size(px(2.0), px(dh)),
                    ),
                    cursor_rgba,
                ));
            }
        });
    }

    let mut base_font = None;
    let ensure_font = |base_font: &mut Option<gpui::Font>,
                       window: &Window,
                       cache: &mut AudioTextCache|
     -> gpui::Font {
        if let Some(font) = base_font.as_ref() {
            return font.clone();
        }
        let font = window.text_style().font();
        cache.sync_window(window);
        *base_font = Some(font.clone());
        font
    };

    if data.modified || data.line_start > data.line_end {
        let font = ensure_font(&mut base_font, window, cache);
        let shape = AudioShape {
            kind: AudioShapeKind::Text,
            colour: 0xFFFF_0000,
            x1: 4.0,
            y1: 4.0,
            x2: 304.0,
            y2: 104.0,
            text: if data.line_start <= data.line_end {
                "Modified".to_owned()
            } else {
                "Negative time".to_owned()
            },
            font: AudioShapeFont::Label,
            align: AudioShapeAlign::TopLeft,
            outlined: true,
            ..Default::default()
        };
        paint_text_shape(window, cx, origin, &shape, &font, cache);
    }

    if let Some((sel_mark, mark_ms)) = data.mark
        && sel_mark >= 0
        && sel_mark < i64::from(w)
    {
        window.paint_quad(fill(
            Bounds::new(
                point(origin.x + px(sel_mark as f32), origin.y),
                size(px(2.0), px(hf)),
            ),
            Colour(data.line_boundary_mark).to_gpui_rgba(),
        ));
        let font = ensure_font(&mut base_font, window, cache);
        let top = (h - 14 - 2) as f32;
        let left = (sel_mark - 150) as f32;
        let shape = AudioShape {
            kind: AudioShapeKind::Text,
            colour: 0xFFFF_FFFF,
            x1: left,
            y1: top,
            x2: left + 300.0,
            y2: top + 100.0,
            text: legacy_ass_time(mark_ms),
            font: AudioShapeFont::Label,
            align: AudioShapeAlign::TopCenter,
            outlined: true,
            ..Default::default()
        };
        paint_text_shape(window, cx, origin, &shape, &font, cache);
    }

    if data.focused {
        let border_c = Colour(data.waveform_colour).to_gpui_rgba();
        let r = (w - 1) as f32;
        let b = (h - 1) as f32;
        window.paint_layer(|window| {
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, origin.y - px(0.5)),
                    size(px(r.max(1.0)), px(1.0)),
                ),
                border_c,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x + px(r - 0.5), origin.y),
                    size(px(1.0), px(b.max(1.0))),
                ),
                border_c,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x, origin.y + px(b - 0.5)),
                    size(px(r.max(1.0)), px(1.0)),
                ),
                border_c,
            ));
            window.paint_quad(fill(
                Bounds::new(
                    point(origin.x - px(0.5), origin.y),
                    size(px(1.0), px(b.max(1.0))),
                ),
                border_c,
            ));
        });
    }

    if !data.cursor_shapes.is_empty() {
        paint_audio_shapes_cached(window, cx, bounds, &data.cursor_shapes, cache);
    }
}

fn paint_flags(
    window: &mut Window,
    origin: gpui::Point<Pixels>,
    x: f32,
    dx: f32,
    h: f32,
    colour: gpui::Rgba,
) {
    let mut top_tri = PathBuilder::fill();
    top_tri.add_polygon(
        &[
            point(origin.x + px(x), origin.y),
            point(origin.x + px(x + dx), origin.y),
            point(origin.x + px(x), origin.y + px(10.0)),
        ],
        true,
    );
    if let Ok(path) = top_tri.build() {
        window.paint_path(path, colour);
    }

    let mut bot_tri = PathBuilder::fill();
    bot_tri.add_polygon(
        &[
            point(origin.x + px(x), origin.y + px(h - 10.0)),
            point(origin.x + px(x + dx), origin.y + px(h)),
            point(origin.x + px(x), origin.y + px(h)),
        ],
        true,
    );
    if let Ok(path) = bot_tri.build() {
        window.paint_path(path, colour);
    }

    let left = x.min(x + dx);
    let w = dx.abs().max(1.0);
    window.paint_quad(fill(
        Bounds::new(
            point(origin.x + px(left), origin.y - px(0.5)),
            size(px(w), px(1.0)),
        ),
        colour,
    ));
    let mut slanted_edge = PathBuilder::stroke(px(1.0));
    slanted_edge.move_to(point(origin.x + px(x), origin.y + px(h - 10.0)));
    slanted_edge.line_to(point(origin.x + px(x + dx), origin.y + px(h)));
    if let Ok(path) = slanted_edge.build() {
        window.paint_path(path, colour);
    }
}
