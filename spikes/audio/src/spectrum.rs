use std::collections::{HashMap, VecDeque};
use std::sync::Arc;
use std::time::Instant;

use gpui::{RenderImage, Window};
use image::{Frame, RgbaImage};
use rustfft::{FftPlanner, num_complex::Complex};
use smallvec::smallvec;

use crate::signal::SyntheticAudio;

pub const TILE_WIDTH: u32 = 512;
pub const TILE_HEIGHT: u32 = 256;
pub const FFT_SIZE: usize = 512;
pub const MAX_CACHED_TILES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TileKey {
    pub zoom_bucket: u64,
    pub tile_index: i64,
}

pub struct SpectrumTile {
    pub image: Arc<RenderImage>,
}

pub fn render_spectrum_tile_bgra(
    audio: &SyntheticAudio,
    start_frame: i64,
    samples_per_px: f64,
) -> (Vec<u8>, f64) {
    let t0 = Instant::now();
    let mut planner = FftPlanner::<f32>::new();
    let fft = planner.plan_fft_forward(FFT_SIZE);

    let mut hann = [0.0f32; FFT_SIZE];
    let denom = (FFT_SIZE - 1) as f32;
    for (i, w) in hann.iter_mut().enumerate() {
        let phase = std::f32::consts::TAU * (i as f32) / denom;
        *w = 0.5 * (1.0 - phase.cos());
    }

    let mut buf = vec![Complex::new(0.0f32, 0.0f32); FFT_SIZE];
    let mut bgra = vec![0u8; (TILE_WIDTH as usize) * (TILE_HEIGHT as usize) * 4];
    let bins = FFT_SIZE / 2;
    let spp = samples_per_px.max(1.0);
    let total = audio.frames as i64;

    for x in 0..(TILE_WIDTH as usize) {
        let center = start_frame.saturating_add((x as f64 * spp).floor() as i64);
        let win_start = center - (FFT_SIZE as i64 / 2);

        for (k, slot) in buf.iter_mut().enumerate() {
            let f = win_start + k as i64;
            let s = if f >= 0 && f < total {
                f32::from(audio.mono_sample(f as usize)) / 32_768.0
            } else {
                0.0
            };
            *slot = Complex::new(s * hann[k], 0.0);
        }
        fft.process(&mut buf);

        for y in 0..(TILE_HEIGHT as usize) {
            let bin = ((TILE_HEIGHT as usize - 1 - y) * bins) / (TILE_HEIGHT as usize);
            let mag = buf[bin.min(bins - 1)].norm() / (FFT_SIZE as f32 * 0.25);
            let db = 20.0 * mag.max(1e-5).log10();
            let norm = ((db + 72.0) / 72.0).clamp(0.0, 1.0);
            let (b, g, r) = palette_bgr(norm);
            let off = (y * (TILE_WIDTH as usize) + x) * 4;
            bgra[off] = b;
            bgra[off + 1] = g;
            bgra[off + 2] = r;
            bgra[off + 3] = 255;
        }
    }

    let compute_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    (bgra, compute_ms)
}

pub fn bgra_to_render_image(bgra: Vec<u8>) -> Option<Arc<RenderImage>> {
    // GPUI RenderImage stores BGRA pixels inside image::RgbaImage.
    let img = RgbaImage::from_raw(TILE_WIDTH, TILE_HEIGHT, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(img)])))
}

fn palette_bgr(norm: f32) -> (u8, u8, u8) {
    let t = norm.clamp(0.0, 1.0);
    let r = (255.0 * (t * 1.6 - 0.3).clamp(0.0, 1.0)) as u8;
    let g = (255.0 * (t * 1.4 - 0.1).clamp(0.0, 1.0)) as u8;
    let b = (255.0 * (0.2 + 0.8 * (1.0 - (t - 0.35).abs() * 2.0).clamp(0.0, 1.0))) as u8;
    (b, g, r)
}

pub struct SpectrumCache {
    tiles: HashMap<TileKey, SpectrumTile>,
    lru: VecDeque<TileKey>,
    pub dropped_count: usize,
    pub total_tile_ms: f64,
    pub tiles_computed: usize,
}

impl Default for SpectrumCache {
    fn default() -> Self {
        Self::new()
    }
}

impl SpectrumCache {
    pub fn new() -> Self {
        Self {
            tiles: HashMap::new(),
            lru: VecDeque::new(),
            dropped_count: 0,
            total_tile_ms: 0.0,
            tiles_computed: 0,
        }
    }

    pub fn get(&mut self, key: TileKey) -> Option<Arc<RenderImage>> {
        let img = self.tiles.get(&key)?.image.clone();
        if let Some(pos) = self.lru.iter().position(|k| *k == key) {
            self.lru.remove(pos);
        }
        self.lru.push_back(key);
        Some(img)
    }

    pub fn insert(
        &mut self,
        key: TileKey,
        image: Arc<RenderImage>,
        compute_ms: f64,
        window: &mut Window,
    ) {
        if let Some(old) = self.tiles.insert(key, SpectrumTile { image }) {
            let _ = window.drop_image(old.image);
            self.dropped_count += 1;
        }
        self.total_tile_ms += compute_ms;
        self.tiles_computed += 1;

        if let Some(pos) = self.lru.iter().position(|k| *k == key) {
            self.lru.remove(pos);
        }
        self.lru.push_back(key);

        while self.tiles.len() > MAX_CACHED_TILES {
            if let Some(evicted_key) = self.lru.pop_front()
                && let Some(evicted) = self.tiles.remove(&evicted_key)
            {
                let _ = window.drop_image(evicted.image);
                self.dropped_count += 1;
            }
        }
    }

    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    pub fn drop_all(&mut self, window: &mut Window) {
        for (_, tile) in self.tiles.drain() {
            let _ = window.drop_image(tile.image);
            self.dropped_count += 1;
        }
        self.lru.clear();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::DEFAULT_SAMPLE_RATE;

    #[test]
    fn spectrum_tile_has_expected_bgra_dimensions_and_energy() {
        let audio = SyntheticAudio::generate(2, DEFAULT_SAMPLE_RATE);
        let (bgra, ms) = render_spectrum_tile_bgra(&audio, 0, 128.0);
        assert_eq!(bgra.len(), (TILE_WIDTH * TILE_HEIGHT * 4) as usize);
        assert!(ms >= 0.0);
        assert!(bgra.iter().skip(3).step_by(4).all(|&a| a == 255));
        assert!(bgra.iter().step_by(4).any(|&b| b > 80));
        let img = bgra_to_render_image(bgra).expect("valid BGRA RenderImage");
        let sz = img.size(0);
        assert_eq!(sz.width.0, TILE_WIDTH as i32);
        assert_eq!(sz.height.0, TILE_HEIGHT as i32);
    }
}
