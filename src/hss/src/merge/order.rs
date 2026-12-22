use std::collections::{HashMap, HashSet};
use std::hash::Hash;

/// Keys that `side` holds in another order than `base` does.
pub fn moved_keys<K: Clone + Eq + Hash>(base: &[K], side: &[K]) -> HashSet<K> {
    let base_positions: HashMap<&K, usize> =
        base.iter().enumerate().map(|(i, key)| (key, i)).collect();
    let common: Vec<(&K, usize)> = side
        .iter()
        .filter_map(|key| base_positions.get(key).map(|&i| (key, i)))
        .collect();
    let still = longest_increasing(&common);
    common
        .iter()
        .enumerate()
        .filter(|(i, _)| !still.contains(i))
        .map(|(_, (key, _))| (*key).clone())
        .collect()
}

fn longest_increasing<K>(items: &[(&K, usize)]) -> HashSet<usize> {
    let mut tails: Vec<usize> = Vec::new();
    let mut previous: Vec<Option<usize>> = vec![None; items.len()];
    for (i, (_, position)) in items.iter().enumerate() {
        let length = tails.partition_point(|&tail| items[tail].1 < *position);
        previous[i] = length.checked_sub(1).map(|shorter| tails[shorter]);
        if length == tails.len() {
            tails.push(i);
        } else {
            tails[length] = i;
        }
    }
    let mut chain = HashSet::new();
    let mut next = tails.last().copied();
    while let Some(i) = next {
        chain.insert(i);
        next = previous[i];
    }
    chain
}

pub struct Weave<'a, K> {
    pub ours: &'a [K],
    pub theirs: &'a [K],
    pub kept: &'a HashSet<K>,
    pub taken_from_theirs: &'a HashSet<K>,
}

impl<K: Clone + Eq + Hash> Weave<'_, K> {
    /// Ours in its order, with each key only theirs places put after the key it follows there.
    /// `stays_first(a, b)` decides whether a key only ours added stays before `b` at the same place.
    pub fn keys(
        &self,
        added_by_ours: impl Fn(&K) -> bool,
        stays_first: impl Fn(&K, &K) -> bool,
    ) -> Vec<K> {
        let mut woven: Vec<K> = self
            .ours
            .iter()
            .filter(|key| self.kept.contains(*key) && !self.taken_from_theirs.contains(*key))
            .cloned()
            .collect();
        let mut placed: HashSet<K> = woven.iter().cloned().collect();
        let mut previous: Option<&K> = None;
        let mut last_insert = 0;
        for key in self.theirs {
            if self.kept.contains(key) && !placed.contains(key) {
                let mut at = match previous {
                    None => 0,
                    Some(before) => {
                        let near = woven[last_insert..].iter().position(|k| k == before);
                        near.map(|offset| last_insert + offset)
                            .or_else(|| woven.iter().position(|k| k == before))
                            .expect("a placed key is woven")
                            + 1
                    }
                };
                while woven
                    .get(at)
                    .is_some_and(|next| added_by_ours(next) && stays_first(next, key))
                {
                    at += 1;
                }
                woven.insert(at, key.clone());
                placed.insert(key.clone());
                last_insert = at;
            }
            if placed.contains(key) {
                previous = Some(key);
            }
        }
        woven
    }
}
