#![no_main]

use std::collections::HashSet;

use hikari_audio_library::{AcquireKind, AudioLibrary};
use libfuzzer_sys::fuzz_target;

const PATHS: [&str; 4] = [
    "/media/a.mkv",
    "C:\\media\\a.mkv",
    "/media/b.mkv",
    "/media/c.mkv",
];

fuzz_target!(|input: &[u8]| {
    if input.len() < 3 {
        return;
    }
    let max_idle_entries = usize::from(input[0] % 5);
    let max_idle_ram_bytes = u64::from(input[1]) * 16;
    let mut lib = AudioLibrary::new(max_idle_entries, max_idle_ram_bytes);
    let mut active_ids: HashSet<u64> = HashSet::new();
    let mut known_ids: Vec<u64> = Vec::new();

    for cmd in input[2..].chunks(4) {
        let op = cmd[0] % 6;
        let a = cmd.get(1).copied().unwrap_or(0);
        let b = cmd.get(2).copied().unwrap_or(0);
        let c = cmd.get(3).copied().unwrap_or(0);
        match op {
            0 => {
                let path = PATHS[usize::from(a) % PATHS.len()];
                let track = i32::from(b % 3);
                let delay = i64::from(c % 2) * 4800;
                let ram = (b & 4) != 0;
                let force_fresh = (c & 2) != 0;
                let res = lib.acquire(path, track, delay, ram, force_fresh);
                if res.evicted_id != 0 {
                    assert!(active_ids.remove(&res.evicted_id));
                }
                if res.kind == AcquireKind::StartLoad {
                    assert!(active_ids.insert(res.entry_id));
                    known_ids.push(res.entry_id);
                } else {
                    assert!(active_ids.contains(&res.entry_id));
                }
            }
            1 => {
                let id = pick_id(&known_ids, a);
                let bytes = u64::from(b) * 32;
                let _ = lib.mark_ready(id, bytes);
            }
            2 => {
                let id = pick_id(&known_ids, a);
                if lib.mark_failed(id) {
                    assert!(active_ids.remove(&id));
                }
            }
            3 => {
                let id = pick_id(&known_ids, a);
                for evicted in lib.release(id) {
                    assert!(active_ids.remove(&evicted));
                }
            }
            4 => {
                let path = PATHS[usize::from(a) % PATHS.len()];
                for evicted in lib.invalidate_path(path) {
                    assert!(active_ids.remove(&evicted));
                }
            }
            _ => {
                for evicted in lib.clear_idle() {
                    assert!(active_ids.remove(&evicted));
                }
                assert_eq!(lib.stats().idle_entries, 0);
                assert_eq!(lib.stats().idle_ram_bytes, 0);
            }
        }
        let stats = lib.stats();
        assert_eq!(stats.live_entries + stats.idle_entries, active_ids.len());
        assert!(stats.idle_entries <= max_idle_entries);
        assert!(stats.idle_ram_bytes <= max_idle_ram_bytes);
    }
});

fn pick_id(known_ids: &[u64], selector: u8) -> u64 {
    if known_ids.is_empty() || selector == 255 {
        return u64::from(selector);
    }
    known_ids[usize::from(selector) % known_ids.len()]
}
