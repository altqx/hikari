use std::collections::{HashMap, VecDeque};
use std::sync::Arc;

use gpui::{RenderImage, Window};
use hikari_audio_core::{AudioPcmSource, SpectrumCurve, SpectrumTileEngine};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

pub const SPECTRUM_TILE_WIDTH: u32 = 512;
pub const SPECTRUM_TILE_HEIGHT: u32 = 256;
pub const MAX_CACHED_TILES: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SpectrumTileKey {
    pub generation: u64,
    pub samples_per_px: i32,
    pub tile_index: i64,
}

pub fn bgra_to_render_image(bgra: Vec<u8>, width: u32, height: u32) -> Option<Arc<RenderImage>> {
    let img = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(img)])))
}

pub struct SpectrumTileCache {
    engine: SpectrumTileEngine,
    tiles: HashMap<SpectrumTileKey, Arc<RenderImage>>,
    lru: VecDeque<SpectrumTileKey>,
    max_tiles: usize,
    dropped_count: usize,
    computed_count: usize,
}

impl Default for SpectrumTileCache {
    fn default() -> Self {
        Self::new(MAX_CACHED_TILES)
    }
}

impl SpectrumTileCache {
    pub fn new(max_tiles: usize) -> Self {
        Self {
            engine: SpectrumTileEngine::new(),
            tiles: HashMap::new(),
            lru: VecDeque::new(),
            max_tiles: max_tiles.max(1),
            dropped_count: 0,
            computed_count: 0,
        }
    }

    pub fn set_colours(&mut self, background: u32, echo: u32, inner: u32, window: &mut Window) {
        self.engine.set_colours(background, echo, inner);
        self.drop_all(window);
    }

    pub fn set_curve(&mut self, curve: SpectrumCurve, window: &mut Window) {
        self.engine.set_curve(curve);
        self.drop_all(window);
    }

    pub fn set_scaling(&mut self, power_scale: f32, window: &mut Window) {
        self.engine.set_scaling(power_scale);
        self.drop_all(window);
    }

    pub fn len(&self) -> usize {
        self.tiles.len()
    }

    pub fn is_empty(&self) -> bool {
        self.tiles.is_empty()
    }

    pub fn dropped_count(&self) -> usize {
        self.dropped_count
    }

    pub fn computed_count(&self) -> usize {
        self.computed_count
    }

    pub fn get_or_render(
        &mut self,
        key: SpectrumTileKey,
        audio: &dyn AudioPcmSource,
        window: &mut Window,
    ) -> Option<Arc<RenderImage>> {
        if let Some(existing) = self.tiles.get(&key).cloned() {
            self.touch_lru(key);
            return Some(existing);
        }
        let tile_span = i64::from(SPECTRUM_TILE_WIDTH) * i64::from(key.samples_per_px.max(1));
        let range_start = key.tile_index.saturating_mul(tile_span).max(0);
        let range_end = range_start.saturating_add(tile_span);
        let bgra = self.engine.render_tile_bgra(
            audio,
            range_start,
            range_end,
            SPECTRUM_TILE_WIDTH as usize,
            SPECTRUM_TILE_HEIGHT as usize,
        );
        let image = bgra_to_render_image(bgra, SPECTRUM_TILE_WIDTH, SPECTRUM_TILE_HEIGHT)?;
        self.insert(key, Arc::clone(&image), window);
        Some(image)
    }

    pub fn insert(&mut self, key: SpectrumTileKey, image: Arc<RenderImage>, window: &mut Window) {
        if let Some(old) = self.tiles.insert(key, image) {
            let _ = window.drop_image(old);
            self.dropped_count += 1;
        }
        self.computed_count += 1;
        self.touch_lru(key);
        while self.tiles.len() > self.max_tiles {
            let Some(evicted_key) = self.lru.pop_front() else {
                break;
            };
            if let Some(evicted) = self.tiles.remove(&evicted_key) {
                let _ = window.drop_image(evicted);
                self.dropped_count += 1;
            }
        }
    }

    pub fn take_all(&mut self) -> Vec<Arc<RenderImage>> {
        self.lru.clear();
        let drained: Vec<Arc<RenderImage>> = self.tiles.drain().map(|(_, img)| img).collect();
        self.dropped_count += drained.len();
        drained
    }

    pub fn drop_all(&mut self, window: &mut Window) {
        for img in self.take_all() {
            let _ = window.drop_image(img);
        }
    }

    fn touch_lru(&mut self, key: SpectrumTileKey) {
        if let Some(pos) = self.lru.iter().position(|k| *k == key) {
            self.lru.remove(pos);
        }
        self.lru.push_back(key);
    }
}
