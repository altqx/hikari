use std::collections::HashSet;
use std::sync::Arc;
use std::time::Instant;

use gpui::{
    Bounds, Context, Corners, GpuSpecs, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, PathBuilder, Pixels, Point, Render, ScrollDelta,
    ScrollEvent, Window, canvas, div, fill, point, prelude::*, px, rgb, rgba, size,
};

use crate::playback::{DeviceTarget, PlaybackEngine, PlaybackStats};
use crate::signal::{ColumnSpan, SyntheticAudio};
use crate::spectrum::{
    SpectrumCache, TILE_HEIGHT, TILE_WIDTH, TileKey, bgra_to_render_image,
    render_spectrum_tile_bgra,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderMode {
    Quads,
    Path,
}

#[derive(Debug, Clone)]
pub struct BenchConfig {
    pub enabled: bool,
    pub frames_per_phase: usize,
    pub device_target: DeviceTarget,
    pub audible: bool,
}

#[derive(Debug, Clone)]
pub struct PhaseMetrics {
    pub name: &'static str,
    pub mode: RenderMode,
    pub spectrum: bool,
    pub width: u32,
    pub height: u32,
    pub samples_per_px: f64,
    pub used_pyramid: bool,
    pub frames: usize,
    pub query_p50_ms: f64,
    pub query_p95_ms: f64,
    pub paint_p50_ms: f64,
    pub paint_p95_ms: f64,
    pub paint_p99_ms: f64,
    pub frame_p50_ms: f64,
    pub frame_p95_ms: f64,
    pub frame_p99_ms: f64,
}

#[derive(Debug, Clone)]
pub struct BenchReport {
    pub gpu_specs: Option<GpuSpecs>,
    pub generate_ms: f64,
    pub pyramid_build_ms: f64,
    pub phases: Vec<PhaseMetrics>,
    pub playback_stats: Option<PlaybackStats>,
    pub cursor_drift_p50_ms: f64,
    pub cursor_drift_p99_ms: f64,
    pub cursor_samples: usize,
    pub spectrum_tiles_computed: usize,
    pub spectrum_tiles_dropped: usize,
    pub spectrum_avg_tile_ms: f64,
}

struct BenchPhaseSpec {
    name: &'static str,
    mode: RenderMode,
    spectrum: bool,
    samples_per_px: f64,
    scroll_step_frames: i64,
    play_audio: bool,
}

const BENCH_PHASES: &[BenchPhaseSpec] = &[
    BenchPhaseSpec {
        name: "quads_wide_scroll",
        mode: RenderMode::Quads,
        spectrum: false,
        samples_per_px: 36_000.0,
        scroll_step_frames: 48_000,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "path_wide_scroll",
        mode: RenderMode::Path,
        spectrum: false,
        samples_per_px: 36_000.0,
        scroll_step_frames: 48_000,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "quads_mid_zoom",
        mode: RenderMode::Quads,
        spectrum: false,
        samples_per_px: 1_536.0,
        scroll_step_frames: 12_000,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "path_mid_zoom",
        mode: RenderMode::Path,
        spectrum: false,
        samples_per_px: 1_536.0,
        scroll_step_frames: 12_000,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "quads_sample_zoom",
        mode: RenderMode::Quads,
        spectrum: false,
        samples_per_px: 16.0,
        scroll_step_frames: 512,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "path_sample_zoom",
        mode: RenderMode::Path,
        spectrum: false,
        samples_per_px: 16.0,
        scroll_step_frames: 512,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "quads_spectrum_scroll_evict",
        mode: RenderMode::Quads,
        spectrum: true,
        samples_per_px: 2_048.0,
        scroll_step_frames: 262_144,
        play_audio: false,
    },
    BenchPhaseSpec {
        name: "quads_spectrum_playback_sync",
        mode: RenderMode::Quads,
        spectrum: true,
        samples_per_px: 2_048.0,
        scroll_step_frames: 4_800,
        play_audio: true,
    },
];

pub struct AudioSpikeView {
    audio: Arc<SyntheticAudio>,
    playback: Option<PlaybackEngine>,
    playback_err: Option<String>,
    mode: RenderMode,
    show_spectrum: bool,
    start_frame: i64,
    samples_per_px: f64,
    v_scale: f32,
    dragging: Option<(f32, i64)>,
    spectrum_cache: SpectrumCache,
    pending_tiles: HashSet<TileKey>,
    bench: BenchConfig,
    bench_phase_idx: usize,
    bench_frame_in_phase: usize,
    last_frame_instant: Option<Instant>,
    phase_query_ms: Vec<f64>,
    phase_paint_ms: Vec<f64>,
    phase_frame_ms: Vec<f64>,
    phase_used_pyramid: bool,
    completed_phases: Vec<PhaseMetrics>,
    cursor_drifts_ms: Vec<f64>,
    play_wall_start: Option<(Instant, f64)>,
    gpu_specs: Option<GpuSpecs>,
    report_slot: Arc<std::sync::Mutex<Option<BenchReport>>>,
    finished: bool,
}

impl AudioSpikeView {
    pub fn new(
        audio: Arc<SyntheticAudio>,
        initial_mode: RenderMode,
        bench: BenchConfig,
        report_slot: Arc<std::sync::Mutex<Option<BenchReport>>>,
    ) -> Self {
        let mut view = Self {
            audio,
            playback: None,
            playback_err: None,
            mode: initial_mode,
            show_spectrum: false,
            start_frame: 0,
            samples_per_px: 36_000.0,
            v_scale: 0.9,
            dragging: None,
            spectrum_cache: SpectrumCache::new(),
            pending_tiles: HashSet::new(),
            bench,
            bench_phase_idx: 0,
            bench_frame_in_phase: 0,
            last_frame_instant: None,
            phase_query_ms: Vec::new(),
            phase_paint_ms: Vec::new(),
            phase_frame_ms: Vec::new(),
            phase_used_pyramid: false,
            completed_phases: Vec::new(),
            cursor_drifts_ms: Vec::new(),
            play_wall_start: None,
            gpu_specs: None,
            report_slot,
            finished: false,
        };
        if view.bench.enabled {
            view.apply_bench_phase(0);
        }
        view
    }

    fn apply_bench_phase(&mut self, idx: usize) {
        if let Some(spec) = BENCH_PHASES.get(idx) {
            self.mode = spec.mode;
            self.show_spectrum = spec.spectrum;
            self.samples_per_px = spec.samples_per_px;
            self.start_frame = 0;
            self.bench_frame_in_phase = 0;
            self.last_frame_instant = None;
            self.phase_query_ms.clear();
            self.phase_paint_ms.clear();
            self.phase_frame_ms.clear();
            if spec.play_audio {
                self.ensure_playback();
                if let Some(p) = &self.playback {
                    p.play(0);
                    self.play_wall_start = Some((Instant::now(), 0.0));
                }
            } else {
                if let Some(p) = &self.playback {
                    p.pause();
                }
                self.play_wall_start = None;
            }
        }
    }

    fn ensure_playback(&mut self) {
        if self.playback.is_some() || self.playback_err.is_some() {
            return;
        }
        match PlaybackEngine::open(
            Arc::clone(&self.audio),
            self.bench.device_target,
            self.bench.audible,
        ) {
            Ok(p) => self.playback = Some(p),
            Err(e) => self.playback_err = Some(format!("{e:#}")),
        }
    }

    fn request_tile(
        &mut self,
        key: TileKey,
        samples_per_px: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.pending_tiles.insert(key) {
            return;
        }
        let audio = Arc::clone(&self.audio);
        let tile_start =
            (key.tile_index as f64 * f64::from(TILE_WIDTH) * samples_per_px).floor() as i64;
        let bg = cx.background_executor().clone();
        cx.spawn_in(window, async move |this, cx| {
            let (bgra, compute_ms) = bg
                .spawn(async move { render_spectrum_tile_bgra(&audio, tile_start, samples_per_px) })
                .await;
            let image = bgra_to_render_image(bgra);
            let _ = this.update_in(cx, |view, window, cx| {
                view.pending_tiles.remove(&key);
                if let Some(img) = image {
                    view.spectrum_cache.insert(key, img, compute_ms, window);
                    cx.notify();
                }
            });
        })
        .detach();
    }

    fn zoom_at(&mut self, factor: f64, pivot_x: f32) {
        let old_spp = self.samples_per_px;
        let new_spp = (old_spp * factor).clamp(1.0, 120_000.0);
        let pivot_frame = self.start_frame as f64 + f64::from(pivot_x) * old_spp;
        self.samples_per_px = new_spp;
        let new_start = (pivot_frame - f64::from(pivot_x) * new_spp).round() as i64;
        self.start_frame = new_start.clamp(0, self.audio.frames as i64);
    }

    fn on_scroll(
        &mut self,
        ev: &ScrollEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(p) => (p.x * 24.0, p.y * 24.0),
            ScrollDelta::Pixels(p) => (f32::from(p.x), f32::from(p.y)),
        };
        if ev.modifiers.shift || dx.abs() > dy.abs() {
            let delta = if dx.abs() > dy.abs() { dx } else { dy };
            let shift = (f64::from(-delta) * self.samples_per_px * 2.0) as i64;
            self.start_frame = self
                .start_frame
                .saturating_add(shift)
                .clamp(0, self.audio.frames as i64);
        } else if dy.abs() > 0.01 {
            let factor = if dy > 0.0 { 0.8 } else { 1.25 };
            self.zoom_at(factor, f32::from(ev.position.x));
        }
        cx.notify();
    }

    fn on_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if ev.button == MouseButton::Left {
            self.dragging = Some((f32::from(ev.position.x), self.start_frame));
            cx.notify();
        }
    }

    fn on_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some((origin_x, origin_frame)) = self.dragging {
            let dx = f32::from(ev.position.x) - origin_x;
            let shift = (f64::from(-dx) * self.samples_per_px) as i64;
            self.start_frame = origin_frame
                .saturating_add(shift)
                .clamp(0, self.audio.frames as i64);
            cx.notify();
        }
    }

    fn on_mouse_up(&mut self, _ev: &MouseUpEvent, _window: &mut Window, _cx: &mut Context<Self>) {
        self.dragging = None;
    }

    fn on_key_down(&mut self, ev: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match ev.keystroke.key.as_str() {
            "space" => {
                self.ensure_playback();
                if let Some(p) = &self.playback {
                    if p.is_playing() {
                        p.pause();
                    } else {
                        p.play(self.start_frame.max(0) as u64);
                    }
                }
                cx.notify();
            }
            "m" => {
                self.mode = match self.mode {
                    RenderMode::Quads => RenderMode::Path,
                    RenderMode::Path => RenderMode::Quads,
                };
                cx.notify();
            }
            "s" => {
                self.show_spectrum = !self.show_spectrum;
                cx.notify();
            }
            "q" => window.remove_window(),
            _ => {}
        }
    }

    fn finish_bench_phase(&mut self, bounds: Bounds<Pixels>, window: &mut Window) {
        let spec = &BENCH_PHASES[self.bench_phase_idx];
        self.completed_phases.push(PhaseMetrics {
            name: spec.name,
            mode: spec.mode,
            spectrum: spec.spectrum,
            width: f32::from(bounds.size.width).round() as u32,
            height: f32::from(bounds.size.height).round() as u32,
            samples_per_px: spec.samples_per_px,
            used_pyramid: self.phase_used_pyramid,
            frames: self.phase_paint_ms.len(),
            query_p50_ms: percentile(&mut self.phase_query_ms, 50.0),
            query_p95_ms: percentile(&mut self.phase_query_ms, 95.0),
            paint_p50_ms: percentile(&mut self.phase_paint_ms, 50.0),
            paint_p95_ms: percentile(&mut self.phase_paint_ms, 95.0),
            paint_p99_ms: percentile(&mut self.phase_paint_ms, 99.0),
            frame_p50_ms: percentile(&mut self.phase_frame_ms, 50.0),
            frame_p95_ms: percentile(&mut self.phase_frame_ms, 95.0),
            frame_p99_ms: percentile(&mut self.phase_frame_ms, 99.0),
        });

        self.bench_phase_idx += 1;
        if self.bench_phase_idx < BENCH_PHASES.len() {
            self.apply_bench_phase(self.bench_phase_idx);
        } else {
            let playback_stats = self.playback.as_ref().map(PlaybackEngine::stats);
            if let Some(p) = &self.playback {
                p.pause();
            }
            let tiles_computed = self.spectrum_cache.tiles_computed;
            let avg_tile_ms = if tiles_computed > 0 {
                self.spectrum_cache.total_tile_ms / (tiles_computed as f64)
            } else {
                0.0
            };
            let dropped_before_teardown = self.spectrum_cache.dropped_count;
            self.spectrum_cache.drop_all(window);

            let drift_p50 = percentile(&mut self.cursor_drifts_ms, 50.0);
            let drift_p99 = percentile(&mut self.cursor_drifts_ms, 99.0);
            let report = BenchReport {
                gpu_specs: self.gpu_specs.clone(),
                generate_ms: self.audio.generate_ms,
                pyramid_build_ms: self.audio.pyramid_build_ms,
                phases: self.completed_phases.clone(),
                playback_stats,
                cursor_drift_p50_ms: drift_p50,
                cursor_drift_p99_ms: drift_p99,
                cursor_samples: self.cursor_drifts_ms.len(),
                spectrum_tiles_computed: tiles_computed,
                spectrum_tiles_dropped: dropped_before_teardown,
                spectrum_avg_tile_ms: avg_tile_ms,
            };
            if let Ok(mut guard) = self.report_slot.lock() {
                *guard = Some(report);
            }
            self.finished = true;
            window.remove_window();
        }
    }
}

impl Render for AudioSpikeView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.gpu_specs.is_none() {
            self.gpu_specs = window.gpu_specs();
        }

        let is_playing = self.playback.as_ref().is_some_and(PlaybackEngine::is_playing);
        let cursor_frame = self
            .playback
            .as_ref()
            .map(PlaybackEngine::current_frame)
            .unwrap_or(0.0);

        if is_playing
            && let Some((wall_t0, start_f)) = self.play_wall_start
            && let Some(p) = &self.playback
        {
            let (snap, now_ns) = p.clock_snapshot();
            if snap.valid {
                let expected =
                    start_f + wall_t0.elapsed().as_secs_f64() * f64::from(self.audio.sample_rate);
                let heard = snap.interpolated_frame(now_ns, f64::from(self.audio.sample_rate));
                let drift_ms = ((heard - expected) / f64::from(self.audio.sample_rate)) * 1_000.0;
                self.cursor_drifts_ms.push(drift_ms.abs());
            }
        }

        let view_bounds = window.viewport_size();
        let canvas_w = f32::from(view_bounds.width).max(1.0);
        let zoom_bucket = (self.samples_per_px * 100.0).round() as u64;
        let tile_span_frames = f64::from(TILE_WIDTH) * self.samples_per_px;
        let mut visible_tiles: Vec<(f32, f32, Arc<gpui::RenderImage>)> = Vec::new();

        if self.show_spectrum && tile_span_frames > 0.0 {
            let first_tile = (self.start_frame as f64 / tile_span_frames).floor() as i64;
            let last_tile =
                ((self.start_frame as f64 + f64::from(canvas_w) * self.samples_per_px)
                    / tile_span_frames)
                    .floor() as i64;
            for ti in first_tile..=last_tile {
                if ti < 0 {
                    continue;
                }
                let key = TileKey {
                    zoom_bucket,
                    tile_index: ti,
                };
                if let Some(img) = self.spectrum_cache.get(key) {
                    let tile_start_frame = (ti as f64) * tile_span_frames;
                    let x = ((tile_start_frame - self.start_frame as f64) / self.samples_per_px)
                        as f32;
                    visible_tiles.push((x, TILE_WIDTH as f32, img));
                } else {
                    self.request_tile(key, self.samples_per_px, window, cx);
                }
            }
        }

        let audio = Arc::clone(&self.audio);
        let mode = self.mode;
        let start_frame = self.start_frame;
        let spp = self.samples_per_px;
        let v_scale = self.v_scale;
        let entity = cx.entity().clone();
        let bench_enabled = self.bench.enabled;
        let finished = self.finished;

        if (bench_enabled && !finished) || is_playing {
            window.request_animation_frame();
        }

        let status = format!(
            "mode={:?} spectrum={} tiles={} spp={:.1} start={}s {}",
            self.mode,
            self.show_spectrum,
            self.spectrum_cache.len(),
            self.samples_per_px,
            self.start_frame / i64::from(self.audio.sample_rate),
            self.playback_err.as_deref().unwrap_or("audio=ok"),
        );

        div()
            .size_full()
            .flex()
            .flex_col()
            .bg(rgb(0x16181d))
            .text_color(rgb(0xd8dee9))
            .on_scroll(cx.listener(Self::on_scroll))
            .on_mouse_down(MouseButton::Left, cx.listener(Self::on_mouse_down))
            .on_mouse_move(cx.listener(Self::on_mouse_move))
            .on_mouse_up(MouseButton::Left, cx.listener(Self::on_mouse_up))
            .on_key_down(cx.listener(Self::on_key_down))
            .child(div().h(px(22.0)).px(px(8.0)).text_xs().child(status))
            .child(
                canvas(
                    move |bounds, _window, _cx| {
                        let w = (f32::from(bounds.size.width).round().max(1.0)) as usize;
                        let h = f32::from(bounds.size.height).max(1.0);
                        let q0 = Instant::now();
                        let mut cols = Vec::with_capacity(w);
                        let used_pyr =
                            audio.waveform_columns(start_frame, spp, w, h, v_scale, &mut cols);
                        let query_ms = q0.elapsed().as_secs_f64() * 1_000.0;
                        (cols, used_pyr, query_ms)
                    },
                    move |bounds, (cols, used_pyr, query_ms), window, cx| {
                        let p0 = Instant::now();
                        paint_timeline(
                            window,
                            bounds,
                            &cols,
                            mode,
                            &visible_tiles,
                            start_frame,
                            spp,
                            cursor_frame,
                            is_playing,
                        );
                        let paint_ms = p0.elapsed().as_secs_f64() * 1_000.0;

                        if bench_enabled && !finished {
                            entity.update(cx, |view, _| {
                                let now = Instant::now();
                                if let Some(prev) = view.last_frame_instant {
                                    view.phase_frame_ms
                                        .push(now.duration_since(prev).as_secs_f64() * 1_000.0);
                                }
                                view.last_frame_instant = Some(now);
                                view.phase_used_pyramid = used_pyr;
                                view.phase_query_ms.push(query_ms);
                                view.phase_paint_ms.push(paint_ms);

                                let spec = &BENCH_PHASES[view.bench_phase_idx];
                                view.start_frame = (view.start_frame + spec.scroll_step_frames)
                                    % (view.audio.frames as i64).max(1);
                                view.bench_frame_in_phase += 1;

                                if view.bench_frame_in_phase >= view.bench.frames_per_phase {
                                    view.finish_bench_phase(bounds, window);
                                }
                            });
                        }
                    },
                )
                .size_full(),
            )
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_timeline(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    cols: &[ColumnSpan],
    mode: RenderMode,
    tiles: &[(f32, f32, Arc<gpui::RenderImage>)],
    start_frame: i64,
    spp: f64,
    cursor_frame: f64,
    is_playing: bool,
) {
    let origin = bounds.origin;
    let height = bounds.size.height;
    let width = bounds.size.width;

    window.paint_quad(fill(bounds, rgb(0x111318)));

    for (rel_x, tile_w, img) in tiles {
        let tile_bounds = Bounds::new(
            point(origin.x + px(*rel_x), origin.y),
            size(px(*tile_w), height),
        );
        let _ = window.paint_image(
            bounds,
            tile_bounds,
            Corners::all(px(0.0)),
            Arc::clone(img),
            0,
            false,
        );
    }

    let mid_y = origin.y + px(f32::from(height) * 0.5);
    window.paint_quad(fill(
        Bounds::new(point(origin.x, mid_y), size(width, px(1.0))),
        rgba(0x4c566a88),
    ));

    let wave_color = rgba(0x88c0d0dd);
    match mode {
        RenderMode::Quads => {
            for (i, col) in cols.iter().enumerate() {
                let h = (col.y_bottom - col.y_top).max(1.0);
                let rect = Bounds::new(
                    point(origin.x + px(i as f32), origin.y + px(col.y_top)),
                    size(px(1.0), px(h)),
                );
                window.paint_quad(fill(rect, wave_color));
            }
        }
        RenderMode::Path => {
            if cols.len() >= 2 {
                let mut builder = PathBuilder::fill();
                let mut pts: Vec<Point<Pixels>> = Vec::with_capacity(cols.len() * 2);
                for (i, col) in cols.iter().enumerate() {
                    pts.push(point(origin.x + px(i as f32), origin.y + px(col.y_top)));
                }
                for (i, col) in cols.iter().enumerate().rev() {
                    pts.push(point(origin.x + px(i as f32), origin.y + px(col.y_bottom)));
                }
                builder.add_polygon(&pts, true);
                if let Ok(path) = builder.build() {
                    window.paint_path(path, wave_color);
                }
            }
        }
    }

    if is_playing || cursor_frame > 0.0 {
        let rel_x = ((cursor_frame - start_frame as f64) / spp) as f32;
        if rel_x >= 0.0 && rel_x <= f32::from(width) {
            let cursor_rect = Bounds::new(
                point(origin.x + px(rel_x), origin.y),
                size(px(2.0), height),
            );
            window.paint_quad(fill(cursor_rect, rgb(0xbf616a)));
        }
    }

    let _ = TILE_HEIGHT;
}

pub fn percentile(values: &mut [f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    values.sort_by(f64::total_cmp);
    let idx = ((p / 100.0) * ((values.len() - 1) as f64)).round() as usize;
    values[idx.min(values.len() - 1)]
}
