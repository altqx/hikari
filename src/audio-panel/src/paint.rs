use std::borrow::Borrow;
use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::rc::{Rc, Weak};
use std::sync::Arc;

use gpui::{
    App, Bounds, Corners, Font, FontWeight, Hsla, PathBuilder, Pixels, Point, RenderImage,
    ShapedLine, SharedString, TextAlign, TextRun, Window, WindowTextSystem, fill, point, px, size,
};
use hikari_audio_core::{
    AudioDisplayOptions, AudioShape, AudioShapeAlign, AudioShapeFont, AudioShapeKind,
};
use hikari_theme::{Colour, ResolvedTheme, ThemeRole};

pub fn apply_theme_audio_colours(theme: &ResolvedTheme, out: &mut AudioDisplayOptions) {
    let audio = &theme.content.audio;
    out.background = audio.background.0;
    out.line_start = audio.line_start.0;
    out.line_end = audio.line_end.0;
    out.inactive_boundary = audio.inactive_boundary.0;
    out.cursor = audio.cursor.0;
    out.second_boundaries = audio.second_boundaries.0;
    out.keyframe = audio.keyframe.0;
    if let Some(sel) = audio.selection_background {
        out.selection_background = sel.0;
    }
    if let Some(sel_mod) = audio.selection_modified {
        out.selection_modified = sel_mod.0;
    }
    out.inactive_background = audio.inactive_background.0;
    out.waveform = audio.waveform.0;
    out.waveform_inactive = audio.waveform_inactive.0;
    out.waveform_modified = audio.waveform_modified.0;
    if let Some(sel_wave) = audio.waveform_selected {
        out.waveform_selected = sel_wave.0;
    }
    out.timescale_background = audio.timescale_background.0;
    out.timescale_text = audio.timescale_text.0;
    out.spectrum_background = audio.spectrum_background.0;
    out.spectrum_echo = audio.spectrum_echo.0;
    out.spectrum_inner = audio.spectrum_inner.0;
    out.line_boundary_mark = audio.line_boundary_mark.0;
    out.syllable_boundaries = audio.syllable_boundaries.0;
    out.syllable_text = audio.syllable_text.0;
    out.syllable_box = theme.roles.get(ThemeRole::Panel).0;
    out.syllable_label = theme.roles.get(ThemeRole::Text).0;
    out.syllable_done = theme.roles.get(ThemeRole::Muted).0;
    out.current_syllable = theme.roles.get(ThemeRole::Select).0;
    out.current_syllable_edge = theme.roles.get(ThemeRole::Accent).0;
}

pub fn paint_spectrum_tiles(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    top_offset: f32,
    band_height: f32,
    tiles: &[(f32, f32, Arc<RenderImage>)],
) {
    if !band_height.is_finite() || band_height <= 0.0 || !top_offset.is_finite() || tiles.is_empty()
    {
        return;
    }
    let origin = bounds.origin;
    let clip = Bounds::new(
        point(origin.x, origin.y + px(top_offset)),
        size(bounds.size.width, px(band_height)),
    );
    for (rel_x, tile_w, img) in tiles {
        let tile_bounds = Bounds::new(
            point(origin.x + px(*rel_x), origin.y + px(top_offset)),
            size(px(*tile_w), px(band_height)),
        );
        let _ = window.paint_image(
            clip,
            tile_bounds,
            Corners::all(px(0.0)),
            Arc::clone(img),
            0,
            false,
        );
    }
}

const BASE_FONT_PT: f32 = 9.0;
const LINE_HEIGHT_FACTOR: f32 = 1.25;
pub const DEFAULT_TEXT_CACHE_CAPACITY: usize = 512;

fn points_to_px(points: f32) -> f32 {
    points * 4.0 / 3.0
}

pub(crate) fn shape_font_spec(font: AudioShapeFont) -> (f32, FontWeight) {
    shape_font(font)
}

fn shape_font(font: AudioShapeFont) -> (f32, FontWeight) {
    match font {
        AudioShapeFont::Scale => (points_to_px(BASE_FONT_PT - 1.0), FontWeight::NORMAL),
        AudioShapeFont::Cursor => (points_to_px(BASE_FONT_PT + 3.0), FontWeight::BOLD),
        AudioShapeFont::Label => (points_to_px(BASE_FONT_PT + 1.0), FontWeight::BOLD),
        AudioShapeFont::Syllable => (12.0, FontWeight::NORMAL),
        AudioShapeFont::CurrentSyllable => (12.0, FontWeight::SEMIBOLD),
    }
}

const fn font_role_id(font: AudioShapeFont) -> u8 {
    match font {
        AudioShapeFont::Scale => 0,
        AudioShapeFont::Cursor => 1,
        AudioShapeFont::Label => 2,
        AudioShapeFont::Syllable => 3,
        AudioShapeFont::CurrentSyllable => 4,
    }
}

fn canonical_scale_bits(scale_factor: f32) -> u32 {
    if scale_factor.is_nan() {
        f32::NAN.to_bits()
    } else if scale_factor == 0.0 {
        0.0_f32.to_bits()
    } else {
        scale_factor.to_bits()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TextColourKey {
    Rgba(u32),
    BlackOutline,
}

#[derive(Clone)]
struct TextEnv {
    base_font: Font,
    scale_factor_bits: u32,
    text_system_ptr: usize,
    text_system: Option<Weak<WindowTextSystem>>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShapedKey {
    role: u8,
    colour: TextColourKey,
    text: String,
}

trait ShapedKeyRef {
    fn parts(&self) -> (u8, TextColourKey, &str);
}

impl ShapedKeyRef for ShapedKey {
    fn parts(&self) -> (u8, TextColourKey, &str) {
        (self.role, self.colour, &self.text)
    }
}

impl ShapedKeyRef for (u8, TextColourKey, &str) {
    fn parts(&self) -> (u8, TextColourKey, &str) {
        *self
    }
}

impl Hash for ShapedKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl PartialEq for dyn ShapedKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn ShapedKeyRef + '_ {}

impl Hash for dyn ShapedKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl<'a> Borrow<dyn ShapedKeyRef + 'a> for ShapedKey {
    fn borrow(&self) -> &(dyn ShapedKeyRef + 'a) {
        self
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct WidthKey {
    role: u8,
    text: String,
}

trait WidthKeyRef {
    fn parts(&self) -> (u8, &str);
}

impl WidthKeyRef for WidthKey {
    fn parts(&self) -> (u8, &str) {
        (self.role, &self.text)
    }
}

impl WidthKeyRef for (u8, &str) {
    fn parts(&self) -> (u8, &str) {
        *self
    }
}

impl Hash for WidthKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl PartialEq for dyn WidthKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn WidthKeyRef + '_ {}

impl Hash for dyn WidthKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl<'a> Borrow<dyn WidthKeyRef + 'a> for WidthKey {
    fn borrow(&self) -> &(dyn WidthKeyRef + 'a) {
        self
    }
}

const NO_SLOT: usize = usize::MAX;

struct LruEntry<K, V> {
    key: K,
    value: V,
    newer: usize,
    older: usize,
}

struct LruCache<K, V> {
    capacity: usize,
    entries: Vec<LruEntry<K, V>>,
    index: HashMap<K, usize>,
    newest: usize,
    oldest: usize,
}

impl<K: Clone + Eq + Hash, V> LruCache<K, V> {
    fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            entries: Vec::with_capacity(capacity.min(64)),
            index: HashMap::with_capacity(capacity.min(64)),
            newest: NO_SLOT,
            oldest: NO_SLOT,
        }
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.newest = NO_SLOT;
        self.oldest = NO_SLOT;
    }

    fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let &slot = self.index.get(key)?;
        if slot != self.newest {
            self.unlink(slot);
            self.link_newest(slot);
        }
        Some(&self.entries[slot].value)
    }

    fn insert(&mut self, key: K, value: V) -> &V {
        if let Some(&slot) = self.index.get(&key) {
            self.entries[slot].value = value;
            if slot != self.newest {
                self.unlink(slot);
                self.link_newest(slot);
            }
            return &self.entries[slot].value;
        }
        let entry = LruEntry {
            key: key.clone(),
            value,
            newer: NO_SLOT,
            older: NO_SLOT,
        };
        let slot = if self.entries.len() < self.capacity {
            self.entries.push(entry);
            self.entries.len() - 1
        } else {
            let victim = self.oldest;
            self.unlink(victim);
            self.index.remove(&self.entries[victim].key);
            self.entries[victim] = entry;
            victim
        };
        self.index.insert(key, slot);
        self.link_newest(slot);
        &self.entries[slot].value
    }

    fn unlink(&mut self, slot: usize) {
        let LruEntry { newer, older, .. } = self.entries[slot];
        match newer {
            NO_SLOT => self.newest = older,
            newer => self.entries[newer].older = older,
        }
        match older {
            NO_SLOT => self.oldest = newer,
            older => self.entries[older].newer = newer,
        }
    }

    fn link_newest(&mut self, slot: usize) {
        self.entries[slot].newer = NO_SLOT;
        self.entries[slot].older = self.newest;
        match self.newest {
            NO_SLOT => self.oldest = slot,
            newest => self.entries[newest].newer = slot,
        }
        self.newest = slot;
    }
}

/// Bounded LRU cache of shaped audio timescale, cursor, and syllable lines and label widths.
pub struct AudioTextCache {
    env: Option<TextEnv>,
    lines: LruCache<ShapedKey, Arc<ShapedLine>>,
    widths: LruCache<WidthKey, i32>,
    line_hits: u64,
    line_misses: u64,
    width_hits: u64,
    width_misses: u64,
}

impl Default for AudioTextCache {
    fn default() -> Self {
        Self::new(DEFAULT_TEXT_CACHE_CAPACITY)
    }
}

impl AudioTextCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            env: None,
            lines: LruCache::new(capacity),
            widths: LruCache::new(capacity),
            line_hits: 0,
            line_misses: 0,
            width_hits: 0,
            width_misses: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn width_len(&self) -> usize {
        self.widths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty() && self.widths.is_empty()
    }

    pub fn clear(&mut self) {
        self.env = None;
        self.lines.clear();
        self.widths.clear();
    }

    pub fn line_hits(&self) -> u64 {
        self.line_hits
    }

    pub fn line_misses(&self) -> u64 {
        self.line_misses
    }

    pub fn width_hits(&self) -> u64 {
        self.width_hits
    }

    pub fn width_misses(&self) -> u64 {
        self.width_misses
    }

    pub fn sync_env(&mut self, base_font: &Font, scale_factor: f32, text_system_ptr: usize) {
        self.sync_env_with_system(base_font, scale_factor, text_system_ptr, None);
    }

    pub fn sync_window(&mut self, window: &Window) {
        let base_font = window.text_style().font();
        self.sync_text_system(&base_font, window.scale_factor(), window.text_system());
    }

    fn sync_text_system(
        &mut self,
        base_font: &Font,
        scale_factor: f32,
        text_system: &Rc<WindowTextSystem>,
    ) {
        self.sync_env_with_system(
            base_font,
            scale_factor,
            Rc::as_ptr(text_system) as usize,
            Some(text_system),
        );
    }

    fn sync_env_with_system(
        &mut self,
        base_font: &Font,
        scale_factor: f32,
        text_system_ptr: usize,
        text_system: Option<&Rc<WindowTextSystem>>,
    ) {
        let scale_factor_bits = canonical_scale_bits(scale_factor);
        let unchanged = self.env.as_ref().is_some_and(|env| {
            let same_system = match (text_system, env.text_system.as_ref()) {
                (Some(current), Some(prev)) => {
                    prev.strong_count() > 0 && std::ptr::eq(prev.as_ptr(), Rc::as_ptr(current))
                }
                (None, None) => env.text_system_ptr == text_system_ptr,
                _ => false,
            };
            same_system && env.scale_factor_bits == scale_factor_bits && env.base_font == *base_font
        });
        if !unchanged {
            self.clear();
            self.env = Some(TextEnv {
                base_font: base_font.clone(),
                scale_factor_bits,
                text_system_ptr,
                text_system: text_system.map(Rc::downgrade),
            });
        }
    }

    pub fn get_or_shape_line(
        &mut self,
        role: AudioShapeFont,
        colour: TextColourKey,
        text: &str,
        shape: impl FnOnce() -> ShapedLine,
    ) -> Arc<ShapedLine> {
        let role_id = font_role_id(role);
        let lookup = (role_id, colour, text);
        if let Some(existing) = self.lines.get(&lookup as &dyn ShapedKeyRef) {
            self.line_hits += 1;
            return Arc::clone(existing);
        }
        self.line_misses += 1;
        let line = Arc::new(shape());
        let key = ShapedKey {
            role: role_id,
            colour,
            text: text.to_owned(),
        };
        Arc::clone(self.lines.insert(key, line))
    }

    pub fn get_or_measure_width(
        &mut self,
        role: AudioShapeFont,
        text: &str,
        measure: impl FnOnce() -> i32,
    ) -> i32 {
        let role_id = font_role_id(role);
        let lookup = (role_id, text);
        if let Some(&width) = self.widths.get(&lookup as &dyn WidthKeyRef) {
            self.width_hits += 1;
            return width;
        }
        self.width_misses += 1;
        let width = measure();
        let key = WidthKey {
            role: role_id,
            text: text.to_owned(),
        };
        *self.widths.insert(key, width)
    }
}

pub(crate) type TextWidth = Rc<dyn Fn(AudioShapeFont, &str) -> i32>;

pub(crate) fn audio_text_width_cached(
    window: &Window,
    cache: Rc<RefCell<AudioTextCache>>,
) -> TextWidth {
    let text_system = Rc::clone(window.text_system());
    let base = window.text_style().font();
    let scale_factor = window.scale_factor();
    cache
        .borrow_mut()
        .sync_text_system(&base, scale_factor, &text_system);
    Rc::new(move |role, text| {
        let mut cache = cache.borrow_mut();
        cache.sync_text_system(&base, scale_factor, &text_system);
        cache.get_or_measure_width(role, text, || {
            let (size, weight) = shape_font(role);
            let mut font = base.clone();
            font.weight = weight;
            let run = TextRun {
                len: text.len(),
                font,
                ..TextRun::default()
            };
            let line =
                text_system.shape_line(SharedString::from(text.to_owned()), px(size), &[run], None);
            f32::from(line.width).round() as i32
        })
    })
}

fn shape_audio_line(
    window: &Window,
    base_font: &Font,
    role: AudioShapeFont,
    text: &str,
    color: Hsla,
) -> ShapedLine {
    let (font_px, weight) = shape_font(role);
    let mut font = base_font.clone();
    font.weight = weight;
    let text = SharedString::from(text.to_owned());
    window.text_system().shape_line(
        text.clone(),
        px(font_px),
        &[TextRun {
            len: text.len(),
            font,
            color,
            ..Default::default()
        }],
        None,
    )
}

pub(crate) fn paint_text_shape(
    window: &mut Window,
    cx: &mut App,
    origin: Point<Pixels>,
    shape: &AudioShape,
    base_font: &Font,
    cache: &mut AudioTextCache,
) {
    paint_text(window, cx, origin, shape, base_font, Some(cache));
}

fn paint_text(
    window: &mut Window,
    cx: &mut App,
    origin: Point<Pixels>,
    shape: &AudioShape,
    base_font: &Font,
    mut cache: Option<&mut AudioTextCache>,
) {
    if shape.text.is_empty() {
        return;
    }
    let (font_px, _) = shape_font(shape.font);
    let primary_colour: Hsla = Colour(shape.colour).to_gpui_rgba().into();
    let line = match cache.as_deref_mut() {
        Some(cache) => cache.get_or_shape_line(
            shape.font,
            TextColourKey::Rgba(shape.colour),
            &shape.text,
            || shape_audio_line(window, base_font, shape.font, &shape.text, primary_colour),
        ),
        None => Arc::new(shape_audio_line(
            window,
            base_font,
            shape.font,
            &shape.text,
            primary_colour,
        )),
    };
    let width = f32::from(line.width);
    let height = font_px * LINE_HEIGHT_FACTOR;
    let mut x = shape.x1;
    let mut y = shape.y1;
    if shape.align != AudioShapeAlign::TopLeft {
        x = shape.x1 + (shape.x2 - shape.x1 - width) / 2.0;
    }
    if shape.font == AudioShapeFont::Scale && shape.align == AudioShapeAlign::TopCenter {
        x = x.max(0.0);
    }
    if shape.align == AudioShapeAlign::Center {
        y = shape.y1 + (shape.y2 - shape.y1 - height) / 2.0;
    }
    let at = point(origin.x + px(x.round()), origin.y + px(y.round()));
    if shape.outlined {
        let outline = match cache {
            Some(cache) => cache.get_or_shape_line(
                shape.font,
                TextColourKey::BlackOutline,
                &shape.text,
                || shape_audio_line(window, base_font, shape.font, &shape.text, gpui::black()),
            ),
            None => Arc::new(shape_audio_line(
                window,
                base_font,
                shape.font,
                &shape.text,
                gpui::black(),
            )),
        };
        for dy in -1..=1 {
            for dx in -1..=1 {
                if dx != 0 || dy != 0 {
                    let offset = point(at.x + px(dx as f32), at.y + px(dy as f32));
                    let _ = outline.paint(offset, px(height), TextAlign::Left, None, window, cx);
                }
            }
        }
    }
    let _ = line.paint(at, px(height), TextAlign::Left, None, window, cx);
}

fn paint_audio_shapes_inner(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    shapes: &[AudioShape],
    mut cache: Option<&mut AudioTextCache>,
) {
    let origin = bounds.origin;
    let mut base_font: Option<Font> = None;
    for shape in shapes {
        if !shape.x1.is_finite()
            || !shape.y1.is_finite()
            || !shape.x2.is_finite()
            || !shape.y2.is_finite()
        {
            continue;
        }
        let colour = Colour(shape.colour).to_gpui_rgba();
        match shape.kind {
            AudioShapeKind::Fill => {
                let left = shape.x1.min(shape.x2);
                let top = shape.y1.min(shape.y2);
                let w = (shape.x2 - shape.x1).abs().max(1.0);
                let h = (shape.y2 - shape.y1).abs().max(1.0);
                let rect = Bounds::new(
                    point(origin.x + px(left), origin.y + px(top)),
                    size(px(w), px(h)),
                );
                window.paint_quad(fill(rect, colour));
            }
            AudioShapeKind::Line => {
                let stroke = shape.width.max(1.0);
                if (shape.x1 - shape.x2).abs() < 0.01 {
                    let top = shape.y1.min(shape.y2);
                    let h = (shape.y2 - shape.y1).abs().max(1.0);
                    let rect = Bounds::new(
                        point(origin.x + px(shape.x1 - stroke * 0.5), origin.y + px(top)),
                        size(px(stroke), px(h)),
                    );
                    window.paint_quad(fill(rect, colour));
                } else if (shape.y1 - shape.y2).abs() < 0.01 {
                    let left = shape.x1.min(shape.x2);
                    let w = (shape.x2 - shape.x1).abs().max(1.0);
                    let rect = Bounds::new(
                        point(origin.x + px(left), origin.y + px(shape.y1 - stroke * 0.5)),
                        size(px(w), px(stroke)),
                    );
                    window.paint_quad(fill(rect, colour));
                } else {
                    let mut builder = PathBuilder::stroke(px(stroke));
                    builder.move_to(point(origin.x + px(shape.x1), origin.y + px(shape.y1)));
                    builder.line_to(point(origin.x + px(shape.x2), origin.y + px(shape.y2)));
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, colour);
                    }
                }
            }
            AudioShapeKind::Triangle => {
                if !shape.x3.is_finite() || !shape.y3.is_finite() {
                    continue;
                }
                let mut builder = PathBuilder::fill();
                builder.add_polygon(
                    &[
                        point(origin.x + px(shape.x1), origin.y + px(shape.y1)),
                        point(origin.x + px(shape.x2), origin.y + px(shape.y2)),
                        point(origin.x + px(shape.x3), origin.y + px(shape.y3)),
                    ],
                    true,
                );
                if let Ok(path) = builder.build() {
                    window.paint_path(path, colour);
                }
            }
            AudioShapeKind::Text => {
                let font = match &base_font {
                    Some(font) => font,
                    None => {
                        let font = window.text_style().font();
                        if let Some(cache) = cache.as_deref_mut() {
                            cache.sync_text_system(
                                &font,
                                window.scale_factor(),
                                window.text_system(),
                            );
                        }
                        base_font.insert(font)
                    }
                };
                paint_text(window, cx, origin, shape, font, cache.as_deref_mut());
            }
            AudioShapeKind::Image => {}
        }
    }
}

pub fn paint_audio_shapes(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    shapes: &[AudioShape],
) {
    paint_audio_shapes_inner(window, cx, bounds, shapes, None);
}

pub fn paint_audio_shapes_cached(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    shapes: &[AudioShape],
    cache: &mut AudioTextCache,
) {
    paint_audio_shapes_inner(window, cx, bounds, shapes, Some(cache));
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    fn test_font(family: &'static str) -> Font {
        Font {
            family: SharedString::from(family),
            ..Font::default()
        }
    }

    #[test]
    fn audio_text_cache_reuses_entries_evicts_lru_and_invalidates_on_env_change() {
        let mut cache = AudioTextCache::new(3);
        let font_a = test_font("Inter");
        cache.sync_env(&font_a, 1.0, 1);

        let shaped_calls = Cell::new(0u64);
        let shape = || {
            shaped_calls.set(shaped_calls.get() + 1);
            ShapedLine::default()
        };

        let first = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFFFF_FFFF),
            "0:01",
            shape,
        );
        let second = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFFFF_FFFF),
            "0:01",
            shape,
        );
        assert!(Arc::ptr_eq(&first, &second));
        assert_eq!(
            (shaped_calls.get(), cache.line_hits(), cache.line_misses()),
            (1, 1, 1)
        );

        let _ = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFF00_FF00),
            "0:01",
            shape,
        );
        let _ = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::BlackOutline,
            "0:01",
            shape,
        );
        assert_eq!((shaped_calls.get(), cache.len()), (3, 3));

        let _ = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFFFF_FFFF),
            "0:01",
            shape,
        );
        assert_eq!(shaped_calls.get(), 3);

        let _ = cache.get_or_shape_line(
            AudioShapeFont::Cursor,
            TextColourKey::Rgba(0xFFFF_FFFF),
            "0:01.25",
            shape,
        );
        assert_eq!((shaped_calls.get(), cache.len()), (4, 3));

        let _ = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFFFF_FFFF),
            "0:01",
            shape,
        );
        assert_eq!(shaped_calls.get(), 4);
        let _ = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFF00_FF00),
            "0:01",
            shape,
        );
        assert_eq!(shaped_calls.get(), 5);

        let mut measure_calls = 0u64;
        let w1 = cache.get_or_measure_width(AudioShapeFont::Scale, "X0:00X", || {
            measure_calls += 1;
            42
        });
        let w2 = cache.get_or_measure_width(AudioShapeFont::Scale, "X0:00X", || {
            measure_calls += 1;
            99
        });
        assert_eq!((w1, w2, measure_calls, cache.width_hits()), (42, 42, 1, 1));

        cache.sync_env(&font_a, 2.0, 1);
        assert!(cache.is_empty());
        let _ = cache.get_or_shape_line(
            AudioShapeFont::Scale,
            TextColourKey::Rgba(0xFFFF_FFFF),
            "0:01",
            shape,
        );
        assert_eq!(shaped_calls.get(), 6);

        let font_b = test_font("Noto Sans");
        cache.sync_env(&font_b, 2.0, 1);
        assert!(cache.is_empty());
        let _ = cache.get_or_measure_width(AudioShapeFont::Scale, "X0:00X", || {
            measure_calls += 1;
            48
        });
        assert_eq!((measure_calls, cache.width_len()), (2, 1));

        cache.sync_env(&font_b, 2.0, 2);
        assert!(cache.is_empty());

        assert_eq!(
            canonical_scale_bits(f32::from_bits(0x7fc0_0001)),
            canonical_scale_bits(f32::from_bits(0xffc0_0002))
        );
        assert_eq!(canonical_scale_bits(-0.0), canonical_scale_bits(0.0));
    }
}
