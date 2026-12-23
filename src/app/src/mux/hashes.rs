use std::path::PathBuf;
use std::sync::atomic::AtomicBool;

use hikari_matroska::mux::{MuxError, MuxPlan, VideoHashCache, compute_mux_input_hash};
use hikari_settings::{UserFolder, write_file_atomically};

const LEAST_KEPT_BYTES: u64 = 1 << 20;

fn cache_file() -> PathBuf {
    UserFolder::current().cache().join("mux-hashes.json")
}

/// The hash of the recipe and its inputs. Reading a video takes long, so its hash is cached.
pub(super) fn input_hash(plan: &MuxPlan, cancel: &AtomicBool) -> Result<String, MuxError> {
    let file = cache_file();
    let mut cache: VideoHashCache = std::fs::read(&file)
        .ok()
        .and_then(|json| serde_json::from_slice(&json).ok())
        .unwrap_or_default();
    let before = cache.clone();
    let hash = compute_mux_input_hash(plan, &mut cache, Some(cancel))?;
    cache
        .entries
        .retain(|_, cached| cached.size >= LEAST_KEPT_BYTES);
    if cache != before
        && let Ok(json) = serde_json::to_vec(&cache)
    {
        let _ = std::fs::create_dir_all(UserFolder::current().cache());
        let _ = write_file_atomically(&file, &json, None);
    }
    Ok(hash)
}
