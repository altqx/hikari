use std::borrow::Borrow;
use std::collections::HashMap;
use std::hash::Hash;

const NO_SLOT: usize = usize::MAX;

struct LruEntry<K, V> {
    key: K,
    value: V,
    newer: usize,
    older: usize,
}

pub struct LruCache<K, V> {
    capacity: usize,
    entries: Vec<LruEntry<K, V>>,
    index: HashMap<K, usize>,
    newest: usize,
    oldest: usize,
}

impl<K: Clone + Eq + Hash, V> LruCache<K, V> {
    pub fn new(capacity: usize) -> Self {
        let capacity = capacity.max(1);
        Self {
            capacity,
            entries: Vec::with_capacity(capacity.min(64)),
            index: HashMap::with_capacity(capacity.min(64)),
            newest: NO_SLOT,
            oldest: NO_SLOT,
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
        self.newest = NO_SLOT;
        self.oldest = NO_SLOT;
    }

    pub fn peek(&self, key: &K) -> Option<&V> {
        let &slot = self.index.get(key)?;
        Some(&self.entries[slot].value)
    }

    pub fn get<Q>(&mut self, key: &Q) -> Option<&V>
    where
        K: Borrow<Q>,
        Q: Hash + Eq + ?Sized,
    {
        let &slot = self.index.get(key)?;
        self.touch(slot);
        Some(&self.entries[slot].value)
    }

    pub fn insert(&mut self, key: K, value: V) -> &V {
        if let Some(&slot) = self.index.get(&key) {
            self.entries[slot].value = value;
            self.touch(slot);
            return &self.entries[slot].value;
        }
        if self.entries.len() >= self.capacity {
            self.pop_oldest();
        }
        let slot = self.entries.len();
        self.entries.push(LruEntry {
            key: key.clone(),
            value,
            newer: NO_SLOT,
            older: NO_SLOT,
        });
        self.index.insert(key, slot);
        self.link_newest(slot);
        &self.entries[slot].value
    }

    pub fn pop_oldest(&mut self) -> Option<V> {
        if self.is_empty() {
            return None;
        }
        let slot = self.oldest;
        self.unlink(slot);
        let popped = self.entries.swap_remove(slot);
        self.index.remove(&popped.key);
        if let Some(moved) = self.entries.get(slot) {
            let (newer, older) = (moved.newer, moved.older);
            if let Some(index) = self.index.get_mut(&moved.key) {
                *index = slot;
            }
            self.set_older(newer, slot);
            self.set_newer(older, slot);
        }
        Some(popped.value)
    }

    fn touch(&mut self, slot: usize) {
        if slot != self.newest {
            self.unlink(slot);
            self.link_newest(slot);
        }
    }

    fn unlink(&mut self, slot: usize) {
        let LruEntry { newer, older, .. } = self.entries[slot];
        self.set_older(newer, older);
        self.set_newer(older, newer);
    }

    fn link_newest(&mut self, slot: usize) {
        let previous = self.newest;
        self.entries[slot].newer = NO_SLOT;
        self.entries[slot].older = previous;
        self.set_newer(previous, slot);
        self.newest = slot;
    }

    fn set_older(&mut self, slot: usize, older: usize) {
        match slot {
            NO_SLOT => self.newest = older,
            slot => self.entries[slot].older = older,
        }
    }

    fn set_newer(&mut self, slot: usize, newer: usize) {
        match slot {
            NO_SLOT => self.oldest = newer,
            slot => self.entries[slot].newer = newer,
        }
    }
}
