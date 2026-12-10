#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    let split = data
        .first()
        .map(|&b| (usize::from(b) * data.len()) / 256)
        .unwrap_or(0);
    let rest = data.get(1..).unwrap_or(&[]);
    let at = split.min(rest.len());
    let (snapshot, journal) = rest.split_at(at);
    let _ = hikari_thread_store::recover_thread_bytes(snapshot, journal);
});
