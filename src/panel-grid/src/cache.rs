use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::sync::Arc;

use gpui::ShapedLine;
use hikari_grid_core::{GridColumn, GridTagsMode};
use hikari_subtitle::LineId;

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

const NO_SLOT: usize = usize::MAX;

struct TextCacheEntry {
    key: TextShapeKey,
    line: Arc<ShapedLine>,
    newer: usize,
    older: usize,
}

/// Hard-capped LRU cache keyed by rendered cell text and style so repeated metadata
/// values (`"Default"`, `"0"`, timestamps, CPS) shape once across all rows.
pub struct TextShapeCache {
    capacity: usize,
    entries: Vec<TextCacheEntry>,
    index: HashMap<TextShapeKey, usize>,
    newest: usize,
    oldest: usize,
    pub hits: u64,
    pub misses: u64,
}

impl TextShapeCache {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(16);
        Self {
            capacity,
            entries: Vec::with_capacity(capacity.min(64)),
            index: HashMap::with_capacity(capacity.min(64)),
            newest: NO_SLOT,
            oldest: NO_SLOT,
            hits: 0,
            misses: 0,
        }
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.newest = NO_SLOT;
        self.oldest = NO_SLOT;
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
        if let Some(&slot) = self.index.get(&lookup as &dyn TextShapeKeyRef) {
            self.hits += 1;
            let line = Arc::clone(&self.entries[slot].line);
            if slot != self.newest {
                self.unlink(slot);
                self.link_newest(slot);
            }
            return line;
        }
        self.misses += 1;
        let line = Arc::new(shape());
        let key = TextShapeKey {
            font_slot,
            ink_bits,
            room_bits,
            theme_gen,
            text: text.to_owned(),
        };
        let entry = TextCacheEntry {
            key: key.clone(),
            line: Arc::clone(&line),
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
        line
    }

    fn unlink(&mut self, slot: usize) {
        let TextCacheEntry { newer, older, .. } = self.entries[slot];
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

struct CacheEntry<K> {
    key: K,
    line: Arc<ShapedLine>,
    truncated: bool,
    newer: usize,
    older: usize,
}

/// Hard-capped LRU cache of GPUI [`ShapedLine`]s keeping shaping memory O(viewport).
pub struct ShapeCache<K = ShapeKey> {
    capacity: usize,
    entries: Vec<CacheEntry<K>>,
    index: HashMap<K, usize>,
    newest: usize,
    oldest: usize,
    pub hits: u64,
    pub misses: u64,
}

impl<K: Copy + Eq + Hash> ShapeCache<K> {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(16);
        Self {
            capacity,
            entries: Vec::with_capacity(capacity),
            index: HashMap::with_capacity(capacity),
            newest: NO_SLOT,
            oldest: NO_SLOT,
            hits: 0,
            misses: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.newest = NO_SLOT;
        self.oldest = NO_SLOT;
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
        if let Some(&slot) = self.index.get(&key) {
            let entry = &self.entries[slot];
            if !entry.truncated || f32::from(entry.line.width) > min_width {
                self.hits += 1;
                let line = Arc::clone(&entry.line);
                self.unlink(slot);
                self.link_newest(slot);
                return line;
            }
            self.misses += 1;
            let (shaped, truncated) = shape();
            let line = Arc::new(shaped);
            self.entries[slot].line = Arc::clone(&line);
            self.entries[slot].truncated = truncated;
            self.unlink(slot);
            self.link_newest(slot);
            return line;
        }
        self.misses += 1;
        let (shaped, truncated) = shape();
        self.insert_new(key, Arc::new(shaped), truncated)
    }

    pub fn is_truncated(&self, key: &K) -> Option<bool> {
        self.index
            .get(key)
            .map(|&slot| self.entries[slot].truncated)
    }

    #[cfg(test)]
    pub(crate) fn peek(&self, key: &K) -> Option<(&Arc<ShapedLine>, bool)> {
        self.index
            .get(key)
            .map(|&slot| (&self.entries[slot].line, self.entries[slot].truncated))
    }

    fn insert_new(&mut self, key: K, line: Arc<ShapedLine>, truncated: bool) -> Arc<ShapedLine> {
        let entry = CacheEntry {
            key,
            line: Arc::clone(&line),
            truncated,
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
        line
    }

    fn unlink(&mut self, slot: usize) {
        let CacheEntry { newer, older, .. } = self.entries[slot];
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
        assert_eq!(cache.is_truncated(&k), Some(true));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.misses, 1);

        let hit =
            cache.get_or_shape_for_width(k, short_w - 10.0, || panic!("wider entry must hit"));
        assert!(Arc::ptr_eq(&first, &hit));
        assert_eq!(cache.hits, 1);

        let wider = cache.get_or_shape_for_width(k, short_w, || (mid_line.clone(), true));
        assert_eq!(f32::from(wider.width), mid_w);
        assert_eq!(cache.is_truncated(&k), Some(true));
        assert_eq!(cache.len(), 1);
        assert_eq!(cache.misses, 2);

        let full = cache.get_or_shape_for_width(k, mid_w + 20.0, || (full_line.clone(), false));
        assert_eq!(f32::from(full.width), full_w);
        assert_eq!(cache.is_truncated(&k), Some(false));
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
        assert_eq!(cache.is_truncated(&k2), Some(false));
    }
}
