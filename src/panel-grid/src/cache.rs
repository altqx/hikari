use std::borrow::Borrow;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::ShapedLine;
use hikari_grid_core::{GridColumn, GridTagsMode};
use hikari_subtitle::LineId;
use hikari_theme::lru::LruCache;

pub const DEFAULT_SHAPE_CACHE_CAPACITY: usize = 1024;
pub const DEFAULT_TEXT_SHAPE_CACHE_CAPACITY: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShapeKey {
    pub line_id: LineId,
    pub column: GridColumn,
    pub tags_mode: GridTagsMode,
    pub style_bits: u8,
    pub content_gen: u64,
    pub theme_gen: u64,
}

/// A cell's line elided to fit `room_bits` (`f32::to_bits` of the room in pixels).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ElidedKey {
    pub cell: ShapeKey,
    pub room_bits: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct TextShapeKey {
    font_slot: u8,
    ink_bits: u32,
    room_bits: u32,
    theme_gen: u64,
    text: String,
}

trait TextShapeKeyRef {
    fn parts(&self) -> (u8, u32, u32, u64, &str);
}

impl TextShapeKeyRef for TextShapeKey {
    fn parts(&self) -> (u8, u32, u32, u64, &str) {
        (
            self.font_slot,
            self.ink_bits,
            self.room_bits,
            self.theme_gen,
            &self.text,
        )
    }
}

impl TextShapeKeyRef for (u8, u32, u32, u64, &str) {
    fn parts(&self) -> (u8, u32, u32, u64, &str) {
        *self
    }
}

impl Hash for TextShapeKey {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl PartialEq for dyn TextShapeKeyRef + '_ {
    fn eq(&self, other: &Self) -> bool {
        self.parts() == other.parts()
    }
}

impl Eq for dyn TextShapeKeyRef + '_ {}

impl Hash for dyn TextShapeKeyRef + '_ {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.parts().hash(state);
    }
}

impl<'a> Borrow<dyn TextShapeKeyRef + 'a> for TextShapeKey {
    fn borrow(&self) -> &(dyn TextShapeKeyRef + 'a) {
        self
    }
}

const MIN_CAPACITY: usize = 16;

/// Hard-capped LRU cache keyed by rendered cell text and style so repeated metadata
/// values (`"Default"`, `"0"`, timestamps, CPS) shape once across all rows.
pub struct TextShapeCache {
    lines: LruCache<TextShapeKey, Arc<ShapedLine>>,
    pub hits: u64,
    pub misses: u64,
}

impl TextShapeCache {
    pub fn new(capacity: usize) -> Self {
        Self {
            lines: LruCache::new(capacity.max(MIN_CAPACITY)),
            hits: 0,
            misses: 0,
        }
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn get_or_shape(
        &mut self,
        font_slot: u8,
        ink_bits: u32,
        room_bits: u32,
        theme_gen: u64,
        text: &str,
        shape: impl FnOnce() -> ShapedLine,
    ) -> Arc<ShapedLine> {
        let lookup = (font_slot, ink_bits, room_bits, theme_gen, text);
        if let Some(line) = self.lines.get(&lookup as &dyn TextShapeKeyRef) {
            self.hits += 1;
            return Arc::clone(line);
        }
        self.misses += 1;
        let key = TextShapeKey {
            font_slot,
            ink_bits,
            room_bits,
            theme_gen,
            text: text.to_owned(),
        };
        Arc::clone(self.lines.insert(key, Arc::new(shape())))
    }
}

struct CachedLine {
    line: Arc<ShapedLine>,
    truncated: bool,
}

/// Hard-capped LRU cache of GPUI [`ShapedLine`]s keeping shaping memory O(viewport).
pub struct ShapeCache<K = ShapeKey> {
    lines: LruCache<K, CachedLine>,
    pub hits: u64,
    pub misses: u64,
}

impl<K: Copy + Eq + Hash> ShapeCache<K> {
    pub fn new(capacity: usize) -> Self {
        Self {
            lines: LruCache::new(capacity.max(MIN_CAPACITY)),
            hits: 0,
            misses: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    pub fn clear(&mut self) {
        self.lines.clear();
    }

    pub fn get_or_shape(&mut self, key: K, shape: impl FnOnce() -> ShapedLine) -> Arc<ShapedLine> {
        self.get_or_shape_for_width(key, f32::INFINITY, || (shape(), false))
    }

    /// Returns the cached line when it is complete or wider than `min_width`;
    /// otherwise shapes a wider prefix (or full line) and updates the entry.
    pub fn get_or_shape_for_width(
        &mut self,
        key: K,
        min_width: f32,
        shape: impl FnOnce() -> (ShapedLine, bool),
    ) -> Arc<ShapedLine> {
        if let Some(cached) = self.lines.get(&key)
            && (!cached.truncated || f32::from(cached.line.width) > min_width)
        {
            self.hits += 1;
            return Arc::clone(&cached.line);
        }
        self.misses += 1;
        let (shaped, truncated) = shape();
        let line = Arc::new(shaped);
        let cached = CachedLine { line, truncated };
        Arc::clone(&self.lines.insert(key, cached).line)
    }

    #[cfg(test)]
    pub(crate) fn peek(&self, key: &K) -> Option<(&Arc<ShapedLine>, bool)> {
        let cached = self.lines.peek(key)?;
        Some((&cached.line, cached.truncated))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn key(id: u64) -> ShapeKey {
        ShapeKey {
            line_id: LineId(id),
            column: GridColumn::Text,
            tags_mode: GridTagsMode::Show,
            style_bits: 0,
            content_gen: 0,
            theme_gen: 0,
        }
    }

    #[test]
    fn full_cache_evicts_the_least_recently_used_line() {
        let mut cache = ShapeCache::new(16);
        for id in 0..16 {
            cache.get_or_shape(key(id), ShapedLine::default);
        }
        cache.get_or_shape(key(0), || panic!("line 0 is cached"));
        cache.get_or_shape(key(16), ShapedLine::default);
        cache.get_or_shape(key(17), ShapedLine::default);

        assert_eq!(cache.len(), 16);
        for id in [0, 3, 15, 16, 17] {
            cache.get_or_shape(key(id), || panic!("line {id} was evicted"));
        }
        let mut reshaped = false;
        cache.get_or_shape(key(1), || {
            reshaped = true;
            ShapedLine::default()
        });
        assert!(
            reshaped,
            "line 1 was the least recently used and must be evicted"
        );
    }

    #[test]
    fn truncated_entry_hits_within_width_and_upgrades_in_place_when_widened() {
        let platform = gpui_platform::current_platform(true);
        let text_system =
            gpui::WindowTextSystem::new(Arc::new(gpui::TextSystem::new(platform.text_system())));
        let font = gpui::Font {
            family: "Sans".into(),
            ..Default::default()
        };
        let shape_n = |n: usize| {
            let text = "a".repeat(n);
            let run = gpui::TextRun {
                len: text.len(),
                font: font.clone(),
                color: gpui::white(),
                ..Default::default()
            };
            text_system.shape_line(text.into(), gpui::px(13.0), &[run], None)
        };

        let mut cache = ShapeCache::new(16);
        let k = key(7);

        let short_line = shape_n(40);
        let short_w = f32::from(short_line.width);
        let mid_line = shape_n(80);
        let mid_w = f32::from(mid_line.width);
        let full_line = shape_n(60);
        let full_w = f32::from(full_line.width);
        assert!(short_w < mid_w);

        let first = cache.get_or_shape_for_width(k, short_w - 10.0, || (short_line.clone(), true));
        assert_eq!(f32::from(first.width), short_w);
        assert_eq!(cache.peek(&k).map(|(_, t)| t), Some(true));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.misses, 1);

        let hit =
            cache.get_or_shape_for_width(k, short_w - 10.0, || panic!("wider entry must hit"));
        assert!(Arc::ptr_eq(&first, &hit));
        assert_eq!(cache.hits, 1);

        let wider = cache.get_or_shape_for_width(k, short_w, || (mid_line.clone(), true));
        assert_eq!(f32::from(wider.width), mid_w);
        assert_eq!(cache.peek(&k).map(|(_, t)| t), Some(true));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.misses, 2);

        let full = cache.get_or_shape_for_width(k, mid_w + 20.0, || (full_line.clone(), false));
        assert_eq!(f32::from(full.width), full_w);
        assert_eq!(cache.peek(&k).map(|(_, t)| t), Some(false));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.misses, 3);

        let still_hit = cache.get_or_shape_for_width(k, 20_000.0, || {
            panic!("complete entry must hit for any column width")
        });
        assert!(Arc::ptr_eq(&full, &still_hit));
        assert_eq!(cache.hits, 2);

        let k2 = key(8);
        cache.get_or_shape_for_width(k2, short_w - 10.0, || (short_line.clone(), true));
        let upgraded = cache.get_or_shape(k2, || full_line.clone());
        assert_eq!(f32::from(upgraded.width), full_w);
        assert_eq!(cache.peek(&k2).map(|(_, t)| t), Some(false));
    }
}
