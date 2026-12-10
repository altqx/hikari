use crate::tags::GridTagsMode;
use gpui::ShapedLine;
use hikari_subtitle::LineId;
use std::collections::HashMap;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ShapeKey {
    pub line_id: LineId,
    pub column: u8,
    pub tags_mode: GridTagsMode,
    pub width_bucket: u16,
    pub style_bits: u8,
}

struct Entry {
    key: ShapeKey,
    line: Arc<ShapedLine>,
    stamp: u64,
}

/// Bounded cache of GPUI `ShapedLine`s so memory stays O(viewport) at 100,000+ rows.
pub struct ShapeCache {
    capacity: usize,
    entries: Vec<Entry>,
    index: HashMap<ShapeKey, usize>,
    clock: u64,
    pub hits: u64,
    pub misses: u64,
}

impl ShapeCache {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(16);
        Self {
            capacity,
            entries: Vec::with_capacity(capacity),
            index: HashMap::with_capacity(capacity),
            clock: 0,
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

    pub fn clear(&mut self) {
        self.entries.clear();
        self.index.clear();
        self.clock = 0;
    }

    pub fn get_or_shape(
        &mut self,
        key: ShapeKey,
        shape: impl FnOnce() -> ShapedLine,
    ) -> Arc<ShapedLine> {
        self.clock = self.clock.wrapping_add(1);
        if let Some(&slot) = self.index.get(&key) {
            self.hits += 1;
            let entry = &mut self.entries[slot];
            entry.stamp = self.clock;
            return Arc::clone(&entry.line);
        }
        self.misses += 1;
        let line = Arc::new(shape());
        if self.entries.len() < self.capacity {
            let slot = self.entries.len();
            self.entries.push(Entry {
                key,
                line: Arc::clone(&line),
                stamp: self.clock,
            });
            self.index.insert(key, slot);
        } else {
            let victim = self
                .entries
                .iter()
                .enumerate()
                .min_by_key(|(_, e)| e.stamp)
                .map_or(0, |(i, _)| i);
            let old_key = self.entries[victim].key;
            self.index.remove(&old_key);
            self.entries[victim] = Entry {
                key,
                line: Arc::clone(&line),
                stamp: self.clock,
            };
            self.index.insert(key, victim);
        }
        line
    }
}
