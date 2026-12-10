#![forbid(unsafe_code)]

use std::collections::HashMap;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AudioKey {
    pub path: String,
    pub track: i32,
    pub delay_frames: i64,
    pub ram: bool,
}

impl AudioKey {
    pub fn new(path: &str, track: i32, delay_frames: i64, ram: bool) -> Self {
        Self {
            path: normalize_path(path),
            track,
            delay_frames,
            ram,
        }
    }
}

pub fn normalize_path(path: &str) -> String {
    if !path.contains('\\') {
        return path.to_owned();
    }
    path.replace('\\', "/")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AcquireKind {
    Hit,
    WaitInFlight,
    StartLoad,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AcquireResult {
    pub kind: AcquireKind,
    pub entry_id: u64,
    pub evicted_id: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct LibraryStats {
    pub live_entries: usize,
    pub idle_entries: usize,
    pub idle_ram_bytes: u64,
    pub hits: u64,
    pub misses: u64,
    pub coalesced: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EntryState {
    Loading,
    Ready { approx_bytes: u64, last_used: u64 },
}

#[derive(Debug, Clone)]
struct Entry {
    key: AudioKey,
    leases: usize,
    state: EntryState,
}

impl Entry {
    fn is_idle(&self) -> bool {
        self.leases == 0 && matches!(self.state, EntryState::Ready { .. })
    }

    fn counted_ram_bytes(&self) -> u64 {
        if !self.key.ram {
            return 0;
        }
        match self.state {
            EntryState::Ready { approx_bytes, .. } => approx_bytes,
            EntryState::Loading => 0,
        }
    }
}

#[derive(Debug)]
pub struct AudioLibrary {
    max_idle_entries: usize,
    max_idle_ram_bytes: u64,
    next_id: u64,
    clock: u64,
    entries: HashMap<u64, Entry>,
    by_key: HashMap<AudioKey, u64>,
    stats: LibraryStats,
}

impl AudioLibrary {
    pub fn new(max_idle_entries: usize, max_idle_ram_bytes: u64) -> Self {
        Self {
            max_idle_entries,
            max_idle_ram_bytes,
            next_id: 1,
            clock: 0,
            entries: HashMap::new(),
            by_key: HashMap::new(),
            stats: LibraryStats::default(),
        }
    }

    pub fn stats(&self) -> LibraryStats {
        self.stats
    }

    pub fn max_idle_entries(&self) -> usize {
        self.max_idle_entries
    }

    pub fn max_idle_ram_bytes(&self) -> u64 {
        self.max_idle_ram_bytes
    }

    pub fn acquire(
        &mut self,
        path: &str,
        track: i32,
        delay_frames: i64,
        ram: bool,
        force_fresh: bool,
    ) -> AcquireResult {
        let key = AudioKey::new(path, track, delay_frames, ram);

        if !force_fresh && let Some(&id) = self.by_key.get(&key) {
            self.clock = self.clock.wrapping_add(1);
            let tick = self.clock;
            if let Some(entry) = self.entries.get_mut(&id) {
                match &mut entry.state {
                    EntryState::Ready {
                        approx_bytes,
                        last_used,
                    } => {
                        let was_idle = entry.leases == 0;
                        let ram_bytes = if entry.key.ram { *approx_bytes } else { 0 };
                        entry.leases = entry.leases.saturating_add(1);
                        *last_used = tick;
                        if was_idle {
                            self.stats.idle_entries = self.stats.idle_entries.saturating_sub(1);
                            self.stats.live_entries = self.stats.live_entries.saturating_add(1);
                            self.stats.idle_ram_bytes =
                                self.stats.idle_ram_bytes.saturating_sub(ram_bytes);
                        }
                        self.stats.hits = self.stats.hits.saturating_add(1);
                        return AcquireResult {
                            kind: AcquireKind::Hit,
                            entry_id: id,
                            evicted_id: 0,
                        };
                    }
                    EntryState::Loading => {
                        entry.leases = entry.leases.saturating_add(1);
                        self.stats.coalesced = self.stats.coalesced.saturating_add(1);
                        return AcquireResult {
                            kind: AcquireKind::WaitInFlight,
                            entry_id: id,
                            evicted_id: 0,
                        };
                    }
                }
            }
        }

        let mut evicted_id = 0;
        if let Some(old_id) = self.by_key.remove(&key)
            && self.entries.get(&old_id).is_some_and(Entry::is_idle)
            && let Some(removed) = self.entries.remove(&old_id)
        {
            self.stats.idle_entries = self.stats.idle_entries.saturating_sub(1);
            self.stats.idle_ram_bytes = self
                .stats
                .idle_ram_bytes
                .saturating_sub(removed.counted_ram_bytes());
            evicted_id = old_id;
        }

        let id = self.allocate_id();
        self.entries.insert(
            id,
            Entry {
                key: key.clone(),
                leases: 1,
                state: EntryState::Loading,
            },
        );
        self.by_key.insert(key, id);
        self.stats.live_entries = self.stats.live_entries.saturating_add(1);
        self.stats.misses = self.stats.misses.saturating_add(1);

        AcquireResult {
            kind: AcquireKind::StartLoad,
            entry_id: id,
            evicted_id,
        }
    }

    pub fn mark_ready(&mut self, entry_id: u64, approx_bytes: u64) -> bool {
        let Some(entry) = self.entries.get_mut(&entry_id) else {
            return false;
        };
        if !matches!(entry.state, EntryState::Loading) {
            return false;
        }
        self.clock = self.clock.wrapping_add(1);
        entry.state = EntryState::Ready {
            approx_bytes,
            last_used: self.clock,
        };
        true
    }

    pub fn mark_failed(&mut self, entry_id: u64) -> bool {
        let Some(entry) = self.entries.remove(&entry_id) else {
            return false;
        };
        if self.by_key.get(&entry.key) == Some(&entry_id) {
            self.by_key.remove(&entry.key);
        }
        if entry.is_idle() {
            self.stats.idle_entries = self.stats.idle_entries.saturating_sub(1);
            self.stats.idle_ram_bytes = self
                .stats
                .idle_ram_bytes
                .saturating_sub(entry.counted_ram_bytes());
        } else {
            self.stats.live_entries = self.stats.live_entries.saturating_sub(1);
        }
        true
    }

    pub fn release(&mut self, entry_id: u64) -> Vec<u64> {
        let Some(entry) = self.entries.get_mut(&entry_id) else {
            return Vec::new();
        };
        if entry.leases == 0 {
            return Vec::new();
        }
        entry.leases -= 1;
        if entry.leases > 0 {
            return Vec::new();
        }

        let canonical = self.by_key.get(&entry.key) == Some(&entry_id);
        let ready = matches!(entry.state, EntryState::Ready { .. });
        if !canonical || !ready {
            if let Some(removed) = self.entries.remove(&entry_id)
                && self.by_key.get(&removed.key) == Some(&entry_id)
            {
                self.by_key.remove(&removed.key);
            }
            self.stats.live_entries = self.stats.live_entries.saturating_sub(1);
            return vec![entry_id];
        }

        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let EntryState::Ready { last_used, .. } = &mut entry.state {
            *last_used = tick;
        }
        let ram_bytes = entry.counted_ram_bytes();
        self.stats.live_entries = self.stats.live_entries.saturating_sub(1);
        self.stats.idle_entries = self.stats.idle_entries.saturating_add(1);
        self.stats.idle_ram_bytes = self.stats.idle_ram_bytes.saturating_add(ram_bytes);

        self.evict_over_budget()
    }

    pub fn invalidate_path(&mut self, path: &str) -> Vec<u64> {
        let normalized = normalize_path(path);
        let matching_keys: Vec<AudioKey> = self
            .by_key
            .keys()
            .filter(|k| k.path == normalized)
            .cloned()
            .collect();
        let mut evicted = Vec::new();
        for key in matching_keys {
            if let Some(id) = self.by_key.remove(&key)
                && self.entries.get(&id).is_some_and(Entry::is_idle)
                && let Some(removed) = self.entries.remove(&id)
            {
                self.stats.idle_entries = self.stats.idle_entries.saturating_sub(1);
                self.stats.idle_ram_bytes = self
                    .stats
                    .idle_ram_bytes
                    .saturating_sub(removed.counted_ram_bytes());
                evicted.push(id);
            }
        }
        evicted.sort_unstable();
        evicted
    }

    pub fn clear_idle(&mut self) -> Vec<u64> {
        let idle_ids: Vec<u64> = self
            .entries
            .iter()
            .filter_map(|(&id, e)| e.is_idle().then_some(id))
            .collect();
        let mut evicted = Vec::with_capacity(idle_ids.len());
        for id in idle_ids {
            if let Some(removed) = self.entries.remove(&id) {
                if self.by_key.get(&removed.key) == Some(&id) {
                    self.by_key.remove(&removed.key);
                }
                evicted.push(id);
            }
        }
        self.stats.idle_entries = 0;
        self.stats.idle_ram_bytes = 0;
        evicted.sort_unstable();
        evicted
    }

    fn allocate_id(&mut self) -> u64 {
        loop {
            let id = self.next_id;
            self.next_id = self.next_id.wrapping_add(1);
            if id != 0 && !self.entries.contains_key(&id) {
                return id;
            }
        }
    }

    fn evict_over_budget(&mut self) -> Vec<u64> {
        let mut evicted = Vec::new();
        while self.stats.idle_entries > self.max_idle_entries {
            let Some(victim) = self.oldest_idle(false) else {
                break;
            };
            self.remove_idle(victim, &mut evicted);
        }
        while self.stats.idle_ram_bytes > self.max_idle_ram_bytes {
            let Some(victim) = self.oldest_idle(true) else {
                break;
            };
            self.remove_idle(victim, &mut evicted);
        }
        evicted
    }

    fn oldest_idle(&self, ram_only: bool) -> Option<u64> {
        let mut best: Option<(u64, u64)> = None;
        for (&id, entry) in &self.entries {
            if !entry.is_idle() {
                continue;
            }
            if ram_only && entry.counted_ram_bytes() == 0 {
                continue;
            }
            let EntryState::Ready { last_used, .. } = entry.state else {
                continue;
            };
            match best {
                None => best = Some((last_used, id)),
                Some((best_used, best_id))
                    if last_used < best_used || (last_used == best_used && id < best_id) =>
                {
                    best = Some((last_used, id));
                }
                _ => {}
            }
        }
        best.map(|(_, id)| id)
    }

    fn remove_idle(&mut self, id: u64, evicted: &mut Vec<u64>) {
        if let Some(removed) = self.entries.remove(&id) {
            if self.by_key.get(&removed.key) == Some(&id) {
                self.by_key.remove(&removed.key);
            }
            self.stats.idle_entries = self.stats.idle_entries.saturating_sub(1);
            self.stats.idle_ram_bytes = self
                .stats
                .idle_ram_bytes
                .saturating_sub(removed.counted_ram_bytes());
            evicted.push(id);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coalesces_concurrent_opens_and_serves_ready_hits() {
        let mut lib = AudioLibrary::new(4, 256 * 1024 * 1024);
        let a = lib.acquire("C:\\Media\\ep01.mkv", 0, 0, false, false);
        assert_eq!(a.kind, AcquireKind::StartLoad);
        assert_eq!(a.evicted_id, 0);

        let b = lib.acquire("C:/Media/ep01.mkv", 0, 0, false, false);
        assert_eq!(b.kind, AcquireKind::WaitInFlight);
        assert_eq!(b.entry_id, a.entry_id);

        assert!(lib.mark_ready(a.entry_id, 1024));
        assert!(!lib.mark_ready(a.entry_id, 1024));

        let c = lib.acquire("C:/Media/ep01.mkv", 0, 0, false, false);
        assert_eq!(c.kind, AcquireKind::Hit);
        assert_eq!(c.entry_id, a.entry_id);

        assert!(lib.release(a.entry_id).is_empty());
        assert!(lib.release(b.entry_id).is_empty());
        assert!(lib.release(c.entry_id).is_empty());
        let s = lib.stats();
        assert_eq!(
            (
                s.live_entries,
                s.idle_entries,
                s.hits,
                s.misses,
                s.coalesced
            ),
            (0, 1, 1, 1, 1)
        );
    }

    #[test]
    fn lru_evicts_by_entry_count_and_ram_budget() {
        let mut lib = AudioLibrary::new(2, 1000);
        let a = lib.acquire("/a.mkv", 0, 0, true, false);
        assert!(lib.mark_ready(a.entry_id, 600));
        assert!(lib.release(a.entry_id).is_empty());

        let b = lib.acquire("/b.mkv", 0, 0, true, false);
        assert!(lib.mark_ready(b.entry_id, 600));
        let evicted = lib.release(b.entry_id);
        assert_eq!(evicted, vec![a.entry_id]);
        assert_eq!(lib.stats().idle_ram_bytes, 600);

        let c = lib.acquire("/c.mkv", 0, 0, false, false);
        assert!(lib.mark_ready(c.entry_id, 5_000_000));
        assert!(lib.release(c.entry_id).is_empty());
        assert_eq!(lib.stats().idle_entries, 2);
        assert_eq!(lib.stats().idle_ram_bytes, 600);

        let b_again = lib.acquire("/b.mkv", 0, 0, true, false);
        assert_eq!(b_again.kind, AcquireKind::Hit);
        assert!(lib.release(b_again.entry_id).is_empty());

        let d = lib.acquire("/d.mkv", 0, 0, false, false);
        assert!(lib.mark_ready(d.entry_id, 100));
        let evicted_lru = lib.release(d.entry_id);
        assert_eq!(evicted_lru, vec![c.entry_id]);
    }

    #[test]
    fn zero_limits_evict_immediately_without_panicking() {
        let mut lib = AudioLibrary::new(0, 0);
        let a = lib.acquire("/a.mkv", 0, 0, false, false);
        assert!(lib.mark_ready(a.entry_id, 100));
        assert_eq!(lib.release(a.entry_id), vec![a.entry_id]);
        assert_eq!(lib.stats().idle_entries, 0);
        assert_eq!(lib.stats().live_entries, 0);
    }

    #[test]
    fn force_fresh_evicts_idle_and_detaches_live_entries() {
        let mut lib = AudioLibrary::new(4, 10_000);
        let a = lib.acquire("/a.mkv", 0, 0, true, false);
        assert!(lib.mark_ready(a.entry_id, 500));
        assert!(lib.release(a.entry_id).is_empty());

        let fresh = lib.acquire("/a.mkv", 0, 0, true, true);
        assert_eq!(fresh.kind, AcquireKind::StartLoad);
        assert_eq!(fresh.evicted_id, a.entry_id);
        assert_eq!(lib.stats().idle_entries, 0);
        assert_eq!(lib.stats().idle_ram_bytes, 0);
        assert!(lib.mark_ready(fresh.entry_id, 700));

        let fresh2 = lib.acquire("/a.mkv", 0, 0, true, true);
        assert_eq!(fresh2.kind, AcquireKind::StartLoad);
        assert_eq!(fresh2.evicted_id, 0);
        assert_eq!(lib.release(fresh.entry_id), vec![fresh.entry_id]);
        assert!(lib.mark_ready(fresh2.entry_id, 700));
        assert!(lib.release(fresh2.entry_id).is_empty());
        assert_eq!(lib.stats().idle_entries, 1);
    }

    #[test]
    fn cancel_in_flight_and_invalidate_path_clean_up() {
        let mut lib = AudioLibrary::new(4, 10_000);
        let loading = lib.acquire("/x.mkv", 1, 0, false, false);
        assert_eq!(lib.release(loading.entry_id), vec![loading.entry_id]);
        assert!(!lib.mark_ready(loading.entry_id, 100));
        assert!(!lib.mark_failed(loading.entry_id));

        let t0 = lib.acquire("/show/ep.mkv", 0, 0, false, false);
        let t1 = lib.acquire("/show/ep.mkv", 1, 0, true, false);
        assert!(lib.mark_ready(t0.entry_id, 100));
        assert!(lib.mark_ready(t1.entry_id, 200));
        assert!(lib.release(t0.entry_id).is_empty());
        let invalidated = lib.invalidate_path("\\show\\ep.mkv");
        assert_eq!(invalidated, vec![t0.entry_id]);
        assert_eq!(lib.release(t1.entry_id), vec![t1.entry_id]);
        assert_eq!((lib.stats().live_entries, lib.stats().idle_entries), (0, 0));
    }
}
