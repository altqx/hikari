use std::borrow::{Borrow, Cow};
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use gpui::{App, Global, Img, Pixels, RenderImage, Styled, Window, img, swap_rgba_pa_to_bgra};
use hikari_icon_cache::{
    CacheStats, DEFAULT_MAX_BYTES, KeyParams, MAX_ICON_SIDE, rasterize_svg, tint_svg,
};
use image::{Frame, ImageBuffer, Rgba};
use smallvec::SmallVec;

use crate::assets::{IconManifest, bundled_icon_svg};
use crate::colour::Colour;
use crate::tokens::ResolvedTheme;

const OWN_PREFIX: &str = "own:";
const PLUGIN_PREFIX: &str = "plugin:";

/// A plugin-provided icon theme overriding selected icon roles (`<role>.svg`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PluginIconTheme {
    pub id: String,
    pub title: String,
    pub plugin: String,
    pub icons: HashMap<String, Vec<u8>>,
}

/// Icon tint colours derived from a [`ResolvedTheme`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct IconColours {
    pub normal: Colour,
    pub accent: Colour,
    pub disabled: Colour,
}

impl IconColours {
    pub const fn from_theme(resolved: &ResolvedTheme) -> Self {
        Self {
            normal: resolved.roles.text(),
            accent: resolved.roles.accent(),
            disabled: resolved.roles.disabled(),
        }
    }

    /// Draws `currentColor` and the accent layer of `svg` in these colours.
    pub fn tint(&self, svg: &[u8]) -> Vec<u8> {
        tint_svg(svg, self.normal.to_icon_rgb(), self.accent.to_icon_rgb())
    }
}

/// Converts a logical pixel dimension and display scale factor to a clamped device pixel side.
pub fn device_icon_size(logical_px: f32, scale_factor: f32) -> u16 {
    if !logical_px.is_finite() || !scale_factor.is_finite() || logical_px <= 0.0 {
        return 0;
    }
    let dpr = if scale_factor > 0.0 {
        scale_factor
    } else {
        1.0
    };
    let scaled = (logical_px * dpr).round();
    if scaled < 1.0 {
        1
    } else if scaled > f32::from(MAX_ICON_SIDE) {
        MAX_ICON_SIDE
    } else {
        scaled as u16
    }
}

/// Converts a logical `(width, height)` and display scale factor to device pixels.
pub fn device_pixel_size(logical_width: f32, logical_height: f32, scale_factor: f32) -> (u16, u16) {
    (
        device_icon_size(logical_width, scale_factor),
        device_icon_size(logical_height, scale_factor),
    )
}

/// Maps a plugin manifest icon reference (`own:<id>` or built-in role) to an icon role string.
pub fn plugin_icon_role(plugin: &str, icon: &str) -> String {
    if let Some(rest) = icon.strip_prefix(OWN_PREFIX) {
        format!("{PLUGIN_PREFIX}{plugin}:{rest}")
    } else {
        icon.to_string()
    }
}

#[derive(Default)]
struct PluginIconState {
    themes: Vec<PluginIconTheme>,
    own_icons: HashMap<String, Vec<u8>>,
    active_theme_id: Option<String>,
    preview_theme_id: Option<String>,
}

impl PluginIconState {
    fn active_theme(&self) -> Option<&PluginIconTheme> {
        let id = self
            .preview_theme_id
            .as_deref()
            .or(self.active_theme_id.as_deref())?;
        self.themes.iter().find(|t| t.id == id)
    }
}

trait RenderKeyRef {
    fn generation(&self) -> u64;
    fn role(&self) -> &str;
    fn params(&self) -> KeyParams;
}

impl PartialEq for dyn RenderKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.generation() == other.generation()
            && self.params() == other.params()
            && self.role() == other.role()
    }
}

impl Eq for dyn RenderKeyRef + '_ {}

impl Hash for dyn RenderKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.generation().hash(state);
        self.role().hash(state);
        self.params().hash(state);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct OwnedRenderKey {
    generation: u64,
    role: Box<str>,
    params: KeyParams,
}

impl RenderKeyRef for OwnedRenderKey {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn role(&self) -> &str {
        &self.role
    }

    fn params(&self) -> KeyParams {
        self.params
    }
}

impl Hash for OwnedRenderKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.generation.hash(state);
        self.role.as_ref().hash(state);
        self.params.hash(state);
    }
}

impl<'a> Borrow<dyn RenderKeyRef + 'a> for OwnedRenderKey {
    fn borrow(&self) -> &(dyn RenderKeyRef + 'a) {
        self
    }
}

struct BorrowedRenderKey<'a> {
    generation: u64,
    role: &'a str,
    params: KeyParams,
}

impl RenderKeyRef for BorrowedRenderKey<'_> {
    fn generation(&self) -> u64 {
        self.generation
    }

    fn role(&self) -> &str {
        self.role
    }

    fn params(&self) -> KeyParams {
        self.params
    }
}

struct Entry {
    key: OwnedRenderKey,
    image: Arc<RenderImage>,
    byte_len: usize,
    prev: Option<usize>,
    next: Option<usize>,
}

#[derive(Default)]
struct RenderLru {
    map: HashMap<OwnedRenderKey, usize>,
    slots: Vec<Option<Entry>>,
    free: Vec<usize>,
    head: Option<usize>,
    tail: Option<usize>,
    bytes: usize,
    hits: u64,
    misses: u64,
    renders: u64,
    evictions: u64,
}

impl RenderLru {
    fn detach(&mut self, idx: usize) {
        let (prev, next) = {
            let e = self.slots[idx].as_ref().expect("live slot");
            (e.prev, e.next)
        };
        match prev {
            Some(p) => self.slots[p].as_mut().expect("prev slot").next = next,
            None => self.head = next,
        }
        match next {
            Some(n) => self.slots[n].as_mut().expect("next slot").prev = prev,
            None => self.tail = prev,
        }
        let e = self.slots[idx].as_mut().expect("live slot");
        e.prev = None;
        e.next = None;
    }

    fn push_front(&mut self, idx: usize) {
        let old_head = self.head;
        {
            let e = self.slots[idx].as_mut().expect("live slot");
            e.prev = None;
            e.next = old_head;
        }
        if let Some(h) = old_head {
            self.slots[h].as_mut().expect("head slot").prev = Some(idx);
        } else {
            self.tail = Some(idx);
        }
        self.head = Some(idx);
    }

    fn touch(&mut self, idx: usize) {
        if self.head == Some(idx) {
            return;
        }
        self.detach(idx);
        self.push_front(idx);
    }

    fn evict_tail(&mut self) -> bool {
        let Some(idx) = self.tail else {
            return false;
        };
        self.detach(idx);
        let entry = self.slots[idx].take().expect("tail slot");
        self.map.remove(&entry.key);
        self.bytes -= entry.byte_len;
        self.free.push(idx);
        self.evictions += 1;
        true
    }

    fn lookup(
        &mut self,
        generation: u64,
        role: &str,
        params: KeyParams,
    ) -> Option<Arc<RenderImage>> {
        let lookup = BorrowedRenderKey {
            generation,
            role,
            params,
        };
        let key_ref: &dyn RenderKeyRef = &lookup;
        if let Some(&idx) = self.map.get(key_ref) {
            self.touch(idx);
            self.hits += 1;
            return Some(Arc::clone(
                &self.slots[idx].as_ref().expect("live slot").image,
            ));
        }
        self.misses += 1;
        None
    }

    fn insert(
        &mut self,
        key: OwnedRenderKey,
        image: Arc<RenderImage>,
        byte_len: usize,
        max_bytes: usize,
    ) {
        if byte_len > max_bytes {
            return;
        }
        if let Some(&idx) = self.map.get(&key) {
            let entry = self.slots[idx].as_mut().expect("live slot");
            let old_len = entry.byte_len;
            entry.image = image;
            entry.byte_len = byte_len;
            self.bytes = self.bytes - old_len + byte_len;
            self.touch(idx);
        } else {
            let entry = Entry {
                key: key.clone(),
                image,
                byte_len,
                prev: None,
                next: None,
            };
            let idx = if let Some(slot) = self.free.pop() {
                self.slots[slot] = Some(entry);
                slot
            } else {
                self.slots.push(Some(entry));
                self.slots.len() - 1
            };
            self.map.insert(key, idx);
            self.bytes += byte_len;
            self.push_front(idx);
        }
        while self.bytes > max_bytes {
            if !self.evict_tail() {
                break;
            }
        }
    }

    fn clear(&mut self) {
        self.map.clear();
        self.slots.clear();
        self.free.clear();
        self.head = None;
        self.tail = None;
        self.bytes = 0;
    }
}

/// DPR-aware tinted icon bridge rasterizing via `hikari-icon-cache` into a single bounded LRU
/// cache of GPUI [`RenderImage`] handles.
pub struct IconBridge {
    cache: Mutex<RenderLru>,
    plugins: RwLock<PluginIconState>,
    generation: AtomicU64,
    max_bytes: usize,
}

impl Global for IconBridge {}

impl IconBridge {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            cache: Mutex::new(RenderLru::default()),
            plugins: RwLock::new(PluginIconState::default()),
            generation: AtomicU64::new(0),
            max_bytes,
        }
    }

    pub fn with_default_budget() -> Self {
        Self::new(DEFAULT_MAX_BYTES)
    }

    pub fn global(cx: &App) -> &Self {
        cx.global::<Self>()
    }

    pub fn try_global(cx: &App) -> Option<&Self> {
        cx.try_global::<Self>()
    }

    pub fn generation(&self) -> u64 {
        self.generation.load(Ordering::Acquire)
    }

    fn bump(&self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.clear_cache();
    }

    pub fn clear_cache(&self) {
        self.cache.lock().unwrap_or_else(|e| e.into_inner()).clear();
    }

    pub fn stats(&self) -> CacheStats {
        let state = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        CacheStats {
            hits: state.hits,
            misses: state.misses,
            renders: state.renders,
            evictions: state.evictions,
            entries: state.map.len(),
            bytes: state.bytes,
        }
    }

    /// Makes `themes` choosable and every other one go, except those whose id `stays`.
    pub fn set_plugin_themes(
        &self,
        mut themes: Vec<PluginIconTheme>,
        stays: impl Fn(&str) -> bool,
    ) {
        let mut state = self.plugins.write().unwrap_or_else(|e| e.into_inner());
        let staying = state.themes.iter().filter(|theme| stays(&theme.id));
        themes.extend(staying.cloned());
        if state.themes == themes {
            return;
        }
        state.themes = themes;
        drop(state);
        self.bump();
    }

    /// `(id, title, plugin)` of every icon theme a plugin installed.
    pub fn plugin_themes(&self) -> Vec<(String, String, String)> {
        self.plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .themes
            .iter()
            .map(|t| (t.id.clone(), t.title.clone(), t.plugin.clone()))
            .collect()
    }

    pub fn active_icon_theme(&self) -> Option<String> {
        self.plugins
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .active_theme_id
            .clone()
    }

    pub fn set_active_icon_theme(&self, id: Option<&str>) {
        let mut state = self.plugins.write().unwrap_or_else(|e| e.into_inner());
        let next = id.filter(|s| !s.is_empty() && *s != "hikarisub");
        if state.active_theme_id.as_deref() == next {
            return;
        }
        state.active_theme_id = next.map(str::to_string);
        drop(state);
        self.bump();
    }

    pub fn set_preview_icon_theme(&self, id: Option<&str>) {
        let mut state = self.plugins.write().unwrap_or_else(|e| e.into_inner());
        let next = id.filter(|s| !s.is_empty());
        if state.preview_theme_id.as_deref() == next {
            return;
        }
        state.preview_theme_id = next.map(str::to_string);
        drop(state);
        self.bump();
    }

    pub fn set_own_icons(&self, icons: HashMap<String, Vec<u8>>) {
        let mut state = self.plugins.write().unwrap_or_else(|e| e.into_inner());
        if state.own_icons == icons {
            return;
        }
        state.own_icons = icons;
        drop(state);
        self.bump();
    }

    /// Resolves raw SVG bytes for `role` across active plugin themes, plugin own icons, and
    /// built-in `assets/icons/*.svg`.
    pub fn resolve_svg(&self, role: &str) -> Option<Cow<'static, [u8]>> {
        self.resolve_drawing(role, role)
    }

    /// [`Self::resolve_svg`] in the drawing HikariSub has for `logical_size` px.
    pub fn resolve_svg_at(&self, role: &str, logical_size: f32) -> Option<Cow<'static, [u8]>> {
        self.resolve_drawing(role, IconManifest::global().drawing(role, logical_size))
    }

    fn resolve_drawing(&self, role: &str, drawing: &str) -> Option<Cow<'static, [u8]>> {
        let state = self.plugins.read().unwrap_or_else(|e| e.into_inner());
        if role.starts_with(PLUGIN_PREFIX) {
            return state.own_icons.get(role).cloned().map(Cow::Owned);
        }
        if let Some(theme) = state.active_theme()
            && let Some(bytes) = theme.icons.get(role)
        {
            return Some(Cow::Owned(bytes.clone()));
        }
        drop(state);
        bundled_icon_svg(drawing).map(Cow::Borrowed)
    }

    /// Returns a DPR-scaled, tinted GPUI [`RenderImage`] for `role` from a single bounded LRU
    /// cache. Cache hits perform zero heap allocations and O(1) LRU promotion.
    #[allow(clippy::too_many_arguments)]
    pub fn render_image(
        &self,
        role: &str,
        logical_width: f32,
        logical_height: f32,
        scale_factor: f32,
        colour: Colour,
        accent: Colour,
        mirrored: bool,
    ) -> Option<Arc<RenderImage>> {
        let (width, height) = device_pixel_size(logical_width, logical_height, scale_factor);
        let params = KeyParams {
            colour: colour.to_icon_rgb(),
            accent: accent.to_icon_rgb(),
            width,
            height,
            mirrored,
        };
        let byte_len = params.expected_len()?;
        let generation = self.generation();
        let drawing = IconManifest::global().drawing(role, logical_width.min(logical_height));

        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .lookup(generation, drawing, params)
        {
            return Some(cached);
        }

        let svg = self.resolve_drawing(role, drawing)?;
        let mut rgba = rasterize_svg(
            &svg,
            params.colour,
            params.accent,
            params.width,
            params.height,
            params.mirrored,
        )
        .ok()?;
        if rgba.len() != byte_len {
            return None;
        }
        for pixel in rgba.as_chunks_mut::<4>().0 {
            swap_rgba_pa_to_bgra(pixel);
        }
        let buffer =
            ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(u32::from(width), u32::from(height), rgba)?;
        let image = Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(buffer), 1)));

        let mut state = self.cache.lock().unwrap_or_else(|e| e.into_inner());
        state.renders += 1;
        if self.generation() == generation {
            let key = OwnedRenderKey {
                generation,
                role: drawing.into(),
                params,
            };
            state.insert(key, Arc::clone(&image), byte_len, self.max_bytes);
        }
        Some(image)
    }

    /// Renders `role` at `logical_size` using `window.scale_factor()` and automatic RTL mirroring
    /// from [`IconManifest`].
    pub fn render_image_for_window(
        &self,
        role: &str,
        logical_size: Pixels,
        colour: Colour,
        accent: Colour,
        rtl: bool,
        window: &Window,
    ) -> Option<Arc<RenderImage>> {
        let logical_px = f32::from(logical_size);
        let mirrored = rtl && IconManifest::global().mirrors(role);
        self.render_image(
            role,
            logical_px,
            logical_px,
            window.scale_factor(),
            colour,
            accent,
            mirrored,
        )
    }

    /// Builds a GPUI [`Img`] element for `role` sized to `logical_size` and rasterized at
    /// `window.scale_factor()`.
    pub fn icon_element(
        &self,
        role: &str,
        logical_size: Pixels,
        colour: Colour,
        accent: Colour,
        rtl: bool,
        window: &Window,
    ) -> Option<Img> {
        let image =
            self.render_image_for_window(role, logical_size, colour, accent, rtl, window)?;
        Some(img(image).w(logical_size).h(logical_size).flex_shrink_0())
    }
}
