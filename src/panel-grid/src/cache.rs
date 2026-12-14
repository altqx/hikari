use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

use gpui::ShapedLine;
use hikari_grid_core::{GridColumn, GridTagsMode};
use hikari_subtitle::LineId;

pub const DEFAULT_SHAPE_CACHE_CAPACITY: usize = 1024;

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

const NO_SLOT: usize = usize::MAX;

struct CacheEntry<K> {
    key: K,
    line: Arc<ShapedLine>,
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
        if let Some(&slot) = self.index.get(&key) {
            self.hits += 1;
            self.unlink(slot);
            self.link_newest(slot);
            return Arc::clone(&self.entries[slot].line);
        }
        self.misses += 1;
        let line = Arc::new(shape());
        let entry = CacheEntry {
            key,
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
}
