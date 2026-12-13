use std::collections::HashSet;
use std::sync::Arc;

const MAX_CHUNK: usize = 256;
const NON_UNIFORM_BIT: usize = 1usize << (usize::BITS - 1);
const LEN_MASK: usize = !NON_UNIFORM_BIT;

/// The chunks a set of vectors hold, for [`Chunked::items_outside`].
pub struct ChunkSet(HashSet<usize>);

impl ChunkSet {
    pub fn of<'a, T: 'a>(vectors: impl IntoIterator<Item = &'a Chunked<T>>) -> Self {
        Self(
            vectors
                .into_iter()
                .flat_map(|vector| vector.chunks.iter().map(|chunk| Arc::as_ptr(chunk).addr()))
                .collect(),
        )
    }
}

/// A vector whose clones share their chunks. A change copies only the chunk it touches, so undo steps that differ by
/// a few records share the rest.
#[derive(Clone)]
pub struct Chunked<T> {
    chunks: Vec<Arc<Vec<T>>>,
    len: usize,
}

impl<T> Default for Chunked<T> {
    fn default() -> Self {
        Self {
            chunks: Vec::new(),
            len: 0,
        }
    }
}

impl<T: std::fmt::Debug> std::fmt::Debug for Chunked<T> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}

impl<T: PartialEq> PartialEq for Chunked<T> {
    fn eq(&self, other: &Self) -> bool {
        self.len() == other.len() && self.iter().eq(other.iter())
    }
}

impl<T: Eq> Eq for Chunked<T> {}

impl<T> From<Vec<T>> for Chunked<T> {
    fn from(items: Vec<T>) -> Self {
        let len = items.len();
        let mut chunks = Vec::with_capacity(len.div_ceil(MAX_CHUNK));
        let mut items = items.into_iter();
        loop {
            let chunk: Vec<T> = items.by_ref().take(MAX_CHUNK).collect();
            if chunk.is_empty() {
                break;
            }
            chunks.push(Arc::new(chunk));
        }
        Self { chunks, len }
    }
}

impl<T> FromIterator<T> for Chunked<T> {
    fn from_iter<I: IntoIterator<Item = T>>(iter: I) -> Self {
        Self::from(iter.into_iter().collect::<Vec<T>>())
    }
}

impl<T> Chunked<T> {
    pub fn len(&self) -> usize {
        self.len & LEN_MASK
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    #[inline]
    fn is_uniform(&self) -> bool {
        (self.len & NON_UNIFORM_BIT) == 0
    }

    #[inline]
    fn set_non_uniform(&mut self) {
        self.len |= NON_UNIFORM_BIT;
    }

    fn locate(&self, mut index: usize) -> Option<(usize, usize)> {
        if index >= self.len() {
            return None;
        }
        if self.is_uniform() {
            return Some((index / MAX_CHUNK, index % MAX_CHUNK));
        }
        for (c, chunk) in self.chunks.iter().enumerate() {
            if index < chunk.len() {
                return Some((c, index));
            }
            index -= chunk.len();
        }
        None
    }

    pub fn get(&self, index: usize) -> Option<&T> {
        self.locate(index).map(|(c, i)| &self.chunks[c][i])
    }

    pub fn chunks(&self) -> &[Arc<Vec<T>>] {
        &self.chunks
    }

    pub fn iter(&self) -> impl DoubleEndedIterator<Item = &T> + Clone {
        self.chunks.iter().flat_map(|chunk| chunk.iter())
    }

    pub fn last(&self) -> Option<&T> {
        self.chunks.last().and_then(|chunk| chunk.last())
    }

    /// How many of this vector's chunks `other` shares, as an undo step's copy does until either changes.
    pub fn shares_chunks_with(&self, other: &Self) -> usize {
        self.chunks
            .iter()
            .filter(|a| other.chunks.iter().any(|b| Arc::ptr_eq(a, b)))
            .count()
    }

    /// Items in chunks that `shared` doesn't hold.
    pub fn items_outside(&self, shared: &ChunkSet) -> usize {
        self.chunks
            .iter()
            .filter(|chunk| !shared.0.contains(&Arc::as_ptr(chunk).addr()))
            .map(|chunk| chunk.len())
            .sum()
    }

    /// Items in chunks whose pointer differs at the same index in `other`.
    pub fn items_differing_pairwise(&self, other: &Self) -> Option<usize> {
        if self.chunks.len() != other.chunks.len() {
            return None;
        }
        Some(
            self.chunks
                .iter()
                .zip(other.chunks.iter())
                .filter(|(a, b)| !Arc::ptr_eq(a, b))
                .map(|(a, _)| a.len())
                .sum(),
        )
    }

    /// Returns `(start_index, new_slice)` for each chunk whose `Arc` pointer differs pairwise against `other`.
    pub fn differing_chunks_pairwise<'a>(
        &'a self,
        other: &'a Self,
    ) -> Option<Vec<(usize, &'a [T])>> {
        if self.len() != other.len() || self.chunks.len() != other.chunks.len() {
            return None;
        }
        let mut out = Vec::new();
        let mut offset = 0usize;
        for (old_chunk, new_chunk) in self.chunks.iter().zip(other.chunks.iter()) {
            if old_chunk.len() != new_chunk.len() {
                return None;
            }
            if !Arc::ptr_eq(old_chunk, new_chunk) {
                out.push((offset, new_chunk.as_slice()));
            }
            offset += new_chunk.len();
        }
        Some(out)
    }

    pub fn chunk_count(&self) -> usize {
        self.chunks.len()
    }
}

impl<T: Clone> Chunked<T> {
    pub fn get_mut(&mut self, index: usize) -> Option<&mut T> {
        let (c, i) = self.locate(index)?;
        Some(&mut Arc::make_mut(&mut self.chunks[c])[i])
    }

    pub fn set(&mut self, index: usize, value: T) -> bool {
        match self.get_mut(index) {
            Some(slot) => {
                *slot = value;
                true
            }
            None => false,
        }
    }

    pub fn push(&mut self, value: T) {
        match self.chunks.last_mut() {
            Some(last) if last.len() < MAX_CHUNK => Arc::make_mut(last).push(value),
            _ => self.chunks.push(Arc::new(vec![value])),
        }
        self.len += 1;
    }

    pub fn iter_mut(&mut self) -> impl Iterator<Item = &mut T> {
        self.chunks
            .iter_mut()
            .flat_map(|chunk| Arc::make_mut(chunk).iter_mut())
    }

    pub fn map_into<U>(self, mut f: impl FnMut(T) -> U) -> Chunked<U>
    where
        T: Clone,
    {
        let len = self.len;
        let chunks = self
            .chunks
            .into_iter()
            .map(|chunk| {
                Arc::new(
                    Arc::unwrap_or_clone(chunk)
                        .into_iter()
                        .map(&mut f)
                        .collect(),
                )
            })
            .collect();
        Chunked { chunks, len }
    }

    /// Panics when `index > len`, as `Vec::insert` does.
    pub fn insert(&mut self, index: usize, value: T) {
        assert!(
            index <= self.len(),
            "insert at {index} past the end ({})",
            self.len()
        );
        let (c, i) = match self.locate(index) {
            Some(at) => at,
            None if self.chunks.is_empty() => {
                self.chunks.push(Arc::new(Vec::new()));
                (0, 0)
            }
            None => (
                self.chunks.len() - 1,
                self.chunks.last().map_or(0, |chunk| chunk.len()),
            ),
        };
        let chunk = Arc::make_mut(&mut self.chunks[c]);
        chunk.insert(i, value);
        if chunk.len() > MAX_CHUNK {
            let tail = chunk.split_off(chunk.len() / 2);
            self.chunks.insert(c + 1, Arc::new(tail));
        }
        self.len += 1;
        self.set_non_uniform();
    }

    pub fn remove(&mut self, index: usize) -> Option<T> {
        let (c, i) = self.locate(index)?;
        let chunk = Arc::make_mut(&mut self.chunks[c]);
        let value = chunk.remove(i);
        if chunk.is_empty() {
            self.chunks.remove(c);
        }
        self.len -= 1;
        self.set_non_uniform();
        Some(value)
    }

    /// Keeps the items `keep` accepts. A chunk where every item stays is kept shared.
    pub fn retain(&mut self, mut keep: impl FnMut(&T) -> bool) -> usize {
        let mut removed = 0;
        for chunk in &mut self.chunks {
            let verdicts: Vec<bool> = chunk.iter().map(&mut keep).collect();
            if verdicts.iter().all(|&kept| kept) {
                continue;
            }
            let mut verdicts = verdicts.into_iter();
            let items = Arc::make_mut(chunk);
            let before = items.len();
            items.retain(|_| verdicts.next().unwrap_or(true));
            removed += before - items.len();
        }
        if removed > 0 {
            self.chunks.retain(|chunk| !chunk.is_empty());
            self.len -= removed;
            self.set_non_uniform();
        }
        removed
    }

    /// Calls `change` on each item; a chunk is copied only when `change` reports a change in it.
    pub fn update(&mut self, mut change: impl FnMut(&T) -> Option<T>) -> usize {
        let mut changed = 0;
        for chunk in &mut self.chunks {
            let updates: Vec<(usize, T)> = chunk
                .iter()
                .enumerate()
                .filter_map(|(i, item)| change(item).map(|new| (i, new)))
                .collect();
            if updates.is_empty() {
                continue;
            }
            changed += updates.len();
            let items = Arc::make_mut(chunk);
            for (i, new) in updates {
                items[i] = new;
            }
        }
        changed
    }

    pub fn into_vec(self) -> Vec<T> {
        self.iter().cloned().collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn numbers(n: usize) -> Chunked<usize> {
        (0..n).collect()
    }

    #[test]
    fn inserts_and_removes_keep_the_order() {
        let mut v = numbers(1000);
        v.insert(0, 9999);
        v.insert(500, 7777);
        v.insert(v.len(), 5555);
        assert_eq!(v.len(), 1003);
        assert_eq!(v.get(0), Some(&9999));
        assert_eq!(v.get(500), Some(&7777));
        assert_eq!(v.last(), Some(&5555));
        assert_eq!(v.remove(500), Some(7777));
        assert_eq!(v.remove(0), Some(9999));
        v.remove(v.len() - 1);
        assert!(v.iter().copied().eq(0..1000));
    }

    #[test]
    fn a_full_chunk_splits() {
        let mut v = Chunked::default();
        for i in 0..2000 {
            v.insert(i / 2, i);
        }
        assert_eq!(v.len(), 2000);
        assert!(v.chunk_count() >= 2000 / MAX_CHUNK);
        let mut expected: Vec<usize> = Vec::new();
        for i in 0..2000 {
            expected.insert(i / 2, i);
        }
        assert!(v.iter().copied().eq(expected));
    }

    #[test]
    fn a_change_copies_only_its_chunk() {
        let original = numbers(10 * MAX_CHUNK);
        let mut edited = original.clone();
        edited.set(3, 42);
        assert_eq!(original.get(3), Some(&3));
        assert_eq!(edited.get(3), Some(&42));
        assert_eq!(
            edited.shares_chunks_with(&original),
            original.chunk_count() - 1
        );
    }

    #[test]
    fn retain_and_update_keep_untouched_chunks_shared() {
        let original = numbers(4 * MAX_CHUNK);
        let mut v = original.clone();
        assert_eq!(v.retain(|&n| n != 5 && n != 6), 2);
        assert_eq!(v.len(), 4 * MAX_CHUNK - 2);
        assert_eq!(v.shares_chunks_with(&original), 3);
        let mut w = original.clone();
        assert_eq!(w.update(|&n| (n == MAX_CHUNK + 1).then_some(0)), 1);
        assert_eq!(w.get(MAX_CHUNK + 1), Some(&0));
        assert_eq!(w.shares_chunks_with(&original), 3);
    }

    #[test]
    fn map_into_preserves_order_and_chunks() {
        let before = numbers(1_000);
        let chunks = before.chunk_count();
        let after = before.map_into(|n| n * 2);
        assert_eq!(after.len(), 1_000);
        assert_eq!(after.chunk_count(), chunks);
        assert!(after.iter().copied().eq((0..1_000).map(|n| n * 2)));
    }

    #[test]
    fn items_differing_pairwise_matches_chunk_set_on_in_place_edits() {
        let base = numbers(1_000);
        let mut edited = base.clone();
        edited.set(300, 9_999);
        let set = ChunkSet::of([&base]);
        assert_eq!(
            edited.items_differing_pairwise(&base),
            Some(edited.items_outside(&set))
        );
        let mut shorter = base.clone();
        for _ in 0..300 {
            shorter.remove(0);
        }
        assert!(shorter.items_differing_pairwise(&base).is_none());
    }

    #[test]
    fn uniform_and_non_uniform_chunked_compare_equal() {
        let uniform = numbers(3 * MAX_CHUNK);
        let mut split = numbers(3 * MAX_CHUNK);
        split.insert(0, 999);
        split.remove(0);
        assert_eq!(split.len(), 3 * MAX_CHUNK);
        assert!(!split.is_empty());
        assert_eq!(split, uniform);
        assert_eq!(uniform, split);
        for idx in [
            0,
            1,
            MAX_CHUNK - 1,
            MAX_CHUNK,
            2 * MAX_CHUNK,
            3 * MAX_CHUNK - 1,
        ] {
            assert_eq!(split.get(idx), Some(&idx));
        }

        let uniform_same = numbers(2 * MAX_CHUNK + 1);
        let mut non_uniform_same = numbers(2 * MAX_CHUNK + 1);
        non_uniform_same.insert(2 * MAX_CHUNK, 999);
        non_uniform_same.remove(2 * MAX_CHUNK);
        assert_eq!(uniform_same, non_uniform_same);
        assert_eq!(uniform_same.chunk_count(), non_uniform_same.chunk_count());
        let diff = uniform_same
            .differing_chunks_pairwise(&non_uniform_same)
            .expect("equal chunk layout must compare pairwise even when NON_UNIFORM_BIT differs");
        assert_eq!(diff.len(), uniform_same.chunk_count());
    }
}
