use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use gpui::{App, Global, Img, Pixels, RenderImage, Styled, Window, img, swap_rgba_pa_to_bgra};
use hikari_icon_cache::{CacheStats, DEFAULT_MAX_BYTES, IconCache, KeyParams, MAX_ICON_SIDE};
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
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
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

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RenderKey {
    generation: u64,
    role: String,
    params: KeyParams,
}

#[derive(Default)]
struct RenderImageCache {
    entries: HashMap<RenderKey, (Arc<RenderImage>, usize)>,
    order: VecDeque<RenderKey>,
    bytes: usize,
}

impl RenderImageCache {
    fn get(&mut self, key: &RenderKey) -> Option<Arc<RenderImage>> {
        let image = self.entries.get(key).map(|(img, _)| Arc::clone(img))?;
        if let Some(pos) = self.order.iter().position(|k| k == key) {
            self.order.remove(pos);
        }
        self.order.push_back(key.clone());
        Some(image)
    }

    fn insert(
        &mut self,
        key: RenderKey,
        image: Arc<RenderImage>,
        byte_len: usize,
        max_bytes: usize,
    ) {
        if byte_len > max_bytes {
            return;
        }
        if let Some((_, old_len)) = self.entries.insert(key.clone(), (image, byte_len)) {
            self.bytes = self.bytes.saturating_sub(old_len);
            if let Some(pos) = self.order.iter().position(|k| k == &key) {
                self.order.remove(pos);
            }
        }
        self.bytes += byte_len;
        self.order.push_back(key);
        while self.bytes > max_bytes {
            let Some(oldest) = self.order.pop_front() else {
                break;
            };
            if let Some((_, evicted_len)) = self.entries.remove(&oldest) {
                self.bytes = self.bytes.saturating_sub(evicted_len);
            }
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.order.clear();
        self.bytes = 0;
    }
}

/// DPR-aware tinted icon bridge over [`hikari_icon_cache::IconCache`] producing GPUI
/// [`RenderImage`] handles.
pub struct IconBridge {
    cache: IconCache,
    render_images: Mutex<RenderImageCache>,
    plugins: RwLock<PluginIconState>,
    generation: AtomicU64,
    max_bytes: usize,
}

impl Global for IconBridge {}

impl IconBridge {
    pub fn new(max_bytes: usize) -> Self {
        Self {
            cache: IconCache::new(max_bytes),
            render_images: Mutex::new(RenderImageCache::default()),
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
        self.cache.clear();
        self.render_images
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }

    pub fn stats(&self) -> CacheStats {
        self.cache.stats()
    }

    pub fn install_plugin_theme(&self, theme: PluginIconTheme) {
        let mut state = self.plugins.write().unwrap_or_else(|e| e.into_inner());
        if let Some(existing) = state.themes.iter_mut().find(|t| t.id == theme.id) {
            if *existing == theme {
                return;
            }
            *existing = theme;
        } else {
            state.themes.push(theme);
        }
        drop(state);
        self.bump();
    }

    pub fn uninstall_plugin_theme(&self, id: &str) {
        let mut state = self.plugins.write().unwrap_or_else(|e| e.into_inner());
        let before = state.themes.len();
        state.themes.retain(|t| t.id != id);
        if state.themes.len() == before {
            return;
        }
        if state.active_theme_id.as_deref() == Some(id) {
            state.active_theme_id = None;
        }
        if state.preview_theme_id.as_deref() == Some(id) {
            state.preview_theme_id = None;
        }
        drop(state);
        self.bump();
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
        bundled_icon_svg(role).map(Cow::Borrowed)
    }

    /// Returns a DPR-scaled, tinted GPUI [`RenderImage`] for `role`, backed by
    /// [`hikari_icon_cache::IconCache`] and an LRU [`RenderImage`] handle cache.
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
        let render_key = RenderKey {
            generation,
            role: role.to_string(),
            params,
        };

        if let Some(cached) = self
            .render_images
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&render_key)
        {
            return Some(cached);
        }

        let mut rgba = vec![0u8; byte_len];
        if !self.cache.lookup_into(role, params, &mut rgba) {
            let svg = self.resolve_svg(role)?;
            if !self
                .cache
                .render_and_insert_into(role, params, &svg, &mut rgba)
            {
                return None;
            }
        }

        for pixel in rgba.as_chunks_mut::<4>().0 {
            swap_rgba_pa_to_bgra(pixel);
        }
        let buffer =
            ImageBuffer::<Rgba<u8>, Vec<u8>>::from_raw(u32::from(width), u32::from(height), rgba)?;
        let image = Arc::new(RenderImage::new(SmallVec::from_elem(Frame::new(buffer), 1)));

        if self.generation() == generation {
            self.render_images
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(render_key, Arc::clone(&image), byte_len, self.max_bytes);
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
