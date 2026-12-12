#![deny(unsafe_op_in_unsafe_fn)]

//! Thin L1 boundary isolating `wasmtime::component::bindgen!` and the verified
//! `.cwasm` AOT cache loader so `hikari-plugin-host` remains `#![forbid(unsafe_code)]`.

pub mod wit {
    #![allow(clippy::all)]
    wasmtime::component::bindgen!({
        world: "plugin",
        path: "../plugin-protocol/wit/hikari-plugin.wit",
    });
}

use sha2::{Digest, Sha256};
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::path::{Path, PathBuf};
use wasmtime::Engine;
use wasmtime::component::Component;

const MAX_META_BYTES: usize = 4 * 1024;
const MAX_WASM_BYTES: usize = 64 * 1024 * 1024;
const MAX_CWASM_BYTES: usize = 128 * 1024 * 1024;

struct Sha256Hasher(Sha256);

impl Hasher for Sha256Hasher {
    fn finish(&self) -> u64 {
        0
    }

    fn write(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }
}

fn hex_encode(bytes: &[u8]) -> String {
    const HEX: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bytes.len() * 2);
    for &b in bytes {
        out.push(HEX[(b >> 4) as usize] as char);
        out.push(HEX[(b & 0x0f) as usize] as char);
    }
    out
}

fn sha256_hex(bytes: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(bytes);
    hex_encode(&hasher.finalize())
}

fn engine_compat_hex(engine: &Engine) -> String {
    let mut hasher = Sha256Hasher(Sha256::new());
    engine.precompile_compatibility_hash().hash(&mut hasher);
    hex_encode(&hasher.0.finalize())
}

fn ensure_private_cache_dir(dir: &Path) -> Result<(), String> {
    if let Ok(meta) = fs::symlink_metadata(dir) {
        if meta.file_type().is_symlink() {
            return Err(format!("refusing symlinked cache dir {}", dir.display()));
        }
        if !meta.is_dir() {
            return Err(format!("cache path is not a directory: {}", dir.display()));
        }
    } else {
        fs::create_dir_all(dir).map_err(|e| format!("create cache dir {}: {e}", dir.display()))?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let perms = fs::Permissions::from_mode(0o700);
        fs::set_permissions(dir, perms)
            .map_err(|e| format!("chmod 0700 {}: {e}", dir.display()))?;
    }
    Ok(())
}

#[cfg(unix)]
fn current_euid() -> u32 {
    unsafe extern "C" {
        fn geteuid() -> u32;
    }
    // SAFETY: POSIX geteuid(2) takes no arguments, has no preconditions, and always succeeds.
    unsafe { geteuid() }
}

fn verify_private_dir(dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    let is_regular_dir = !meta.file_type().is_symlink() && meta.is_dir();
    #[cfg(unix)]
    {
        use std::os::unix::fs::{MetadataExt, PermissionsExt};
        is_regular_dir && (meta.permissions().mode() & 0o077) == 0 && meta.uid() == current_euid()
    }
    #[cfg(not(unix))]
    {
        is_regular_dir
    }
}

fn read_regular_file_bounded(path: &Path, max_bytes: usize) -> Result<Vec<u8>, String> {
    let meta = fs::symlink_metadata(path).map_err(|e| format!("stat {}: {e}", path.display()))?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(format!("refusing non-regular file {}", path.display()));
    }
    let file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    file.take((max_bytes as u64).saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|e| format!("read {}: {e}", path.display()))?;
    if bytes.len() > max_bytes {
        return Err(format!("{} exceeds {max_bytes}-byte limit", path.display()));
    }
    Ok(bytes)
}

fn meta_path_for(cwasm_path: &Path) -> PathBuf {
    let mut os = cwasm_path.as_os_str().to_os_string();
    os.push(".meta");
    PathBuf::from(os)
}

struct TempCleanup(Option<PathBuf>);

impl TempCleanup {
    fn new(path: PathBuf) -> Self {
        Self(Some(path))
    }

    fn path(&self) -> &Path {
        self.0.as_deref().expect("temp path active")
    }

    fn disarm(&mut self) {
        self.0 = None;
    }
}

impl Drop for TempCleanup {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = fs::remove_file(path);
        }
    }
}

fn replace_file(src: &Path, dst: &Path) -> Result<(), String> {
    match fs::rename(src, dst) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) => {
            if let Ok(meta) = fs::symlink_metadata(dst)
                && !meta.file_type().is_symlink()
                && meta.is_file()
            {
                let _ = fs::remove_file(dst);
                fs::rename(src, dst).map_err(|e| format!("rename {}: {e}", dst.display()))
            } else {
                Err(format!("rename {} failed", dst.display()))
            }
        }
        #[cfg(not(windows))]
        Err(e) => Err(format!("rename {}: {e}", dst.display())),
    }
}

fn try_load_verified_cwasm(
    engine: &Engine,
    cwasm_path: &Path,
    expected_wasm_sha: &str,
    expected_compat: &str,
) -> Option<Component> {
    let parent = cwasm_path.parent()?;
    if !verify_private_dir(parent) {
        return None;
    }
    let meta_bytes = read_regular_file_bounded(&meta_path_for(cwasm_path), MAX_META_BYTES).ok()?;
    let meta = String::from_utf8(meta_bytes).ok()?;
    let mut lines = meta.lines();
    let stored_compat = lines.next()?;
    let stored_wasm_sha = lines.next()?;
    let stored_cwasm_sha = lines.next()?;
    if stored_compat != expected_compat || stored_wasm_sha != expected_wasm_sha {
        return None;
    }
    let cwasm_bytes = read_regular_file_bounded(cwasm_path, MAX_CWASM_BYTES).ok()?;
    if sha256_hex(&cwasm_bytes) != stored_cwasm_sha {
        return None;
    }
    // SAFETY: `cwasm_path` and its `.meta` live in a verified private (0700, owner-UID on Unix)
    // non-symlink cache directory, neither is a symlink, both reads are size-bounded, the engine
    // compatibility key matches, and both source `.wasm` and `.cwasm` SHA-256 digests match.
    unsafe { Component::deserialize(engine, &cwasm_bytes).ok() }
}

fn write_verified_cwasm(
    component: &Component,
    cwasm_path: &Path,
    wasm_sha: &str,
    compat: &str,
) -> Result<(), String> {
    let parent = cwasm_path
        .parent()
        .ok_or_else(|| "cwasm path has no parent directory".to_owned())?;
    ensure_private_cache_dir(parent)?;
    let bytes = component
        .serialize()
        .map_err(|e| format!("serialize component: {e}"))?;
    let cwasm_sha = sha256_hex(&bytes);
    let pid = std::process::id();

    let mut tmp_cwasm_os = cwasm_path.as_os_str().to_os_string();
    tmp_cwasm_os.push(format!(".tmp.{pid}"));
    let mut tmp_cwasm = TempCleanup::new(PathBuf::from(tmp_cwasm_os));

    let meta_path = meta_path_for(cwasm_path);
    let mut tmp_meta_os = meta_path.as_os_str().to_os_string();
    tmp_meta_os.push(format!(".tmp.{pid}"));
    let mut tmp_meta = TempCleanup::new(PathBuf::from(tmp_meta_os));

    fs::write(tmp_cwasm.path(), &bytes)
        .map_err(|e| format!("write {}: {e}", tmp_cwasm.path().display()))?;
    let meta_text = format!("{compat}\n{wasm_sha}\n{cwasm_sha}\n");
    fs::write(tmp_meta.path(), meta_text)
        .map_err(|e| format!("write {}: {e}", tmp_meta.path().display()))?;

    replace_file(tmp_cwasm.path(), cwasm_path)?;
    tmp_cwasm.disarm();
    replace_file(tmp_meta.path(), &meta_path)?;
    tmp_meta.disarm();
    Ok(())
}

/// Loads a WASM component from a verified `.cwasm` AOT cache entry in a private host-owned
/// directory, or compiles `wasm_path` and populates the cache atomically.
pub fn load_or_compile_component(
    engine: &Engine,
    wasm_path: &Path,
    cache_dir: Option<&Path>,
) -> Result<Component, String> {
    let wasm_bytes = read_regular_file_bounded(wasm_path, MAX_WASM_BYTES)?;
    let wasm_sha = sha256_hex(&wasm_bytes);
    let compat = engine_compat_hex(engine);

    if let Some(dir) = cache_dir {
        let cwasm_path = dir.join(format!("{wasm_sha}.cwasm"));
        if let Some(comp) = try_load_verified_cwasm(engine, &cwasm_path, &wasm_sha, &compat) {
            return Ok(comp);
        }
        let comp = Component::new(engine, &wasm_bytes)
            .map_err(|e| format!("compile {}: {e}", wasm_path.display()))?;
        let _ = write_verified_cwasm(&comp, &cwasm_path, &wasm_sha, &compat);
        return Ok(comp);
    }

    Component::new(engine, &wasm_bytes).map_err(|e| format!("compile {}: {e}", wasm_path.display()))
}

/// Loads a component using an explicit `.cwasm` path inside a private cache directory, compiling
/// `wasm_path` and refreshing the verified `.cwasm` + `.meta` pair on any mismatch.
pub fn load_or_compile_at(
    engine: &Engine,
    wasm_path: &Path,
    cwasm_path: &Path,
) -> Result<Component, String> {
    let wasm_bytes = read_regular_file_bounded(wasm_path, MAX_WASM_BYTES)?;
    let wasm_sha = sha256_hex(&wasm_bytes);
    let compat = engine_compat_hex(engine);

    if let Some(comp) = try_load_verified_cwasm(engine, cwasm_path, &wasm_sha, &compat) {
        return Ok(comp);
    }
    let comp = Component::new(engine, &wasm_bytes)
        .map_err(|e| format!("compile {}: {e}", wasm_path.display()))?;
    let _ = write_verified_cwasm(&comp, cwasm_path, &wasm_sha, &compat);
    Ok(comp)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_cache_dir_rejects_symlinks_and_tampered_cwasm() {
        let root =
            std::env::temp_dir().join(format!("hikari-host-sys-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let cache = root.join("cache");
        ensure_private_cache_dir(&cache).unwrap();
        assert!(verify_private_dir(&cache));

        let engine = Engine::default();
        let compat = engine_compat_hex(&engine);
        let cwasm = cache.join("sample.cwasm");
        fs::write(&cwasm, b"not-real-cwasm").unwrap();
        let bad_meta = format!("{compat}\nwasmsha\nwrong-cwasm-sha\n");
        fs::write(meta_path_for(&cwasm), bad_meta).unwrap();
        assert!(try_load_verified_cwasm(&engine, &cwasm, "wasmsha", &compat).is_none());

        let huge_meta = vec![b'x'; MAX_META_BYTES + 1];
        fs::write(meta_path_for(&cwasm), huge_meta).unwrap();
        assert!(try_load_verified_cwasm(&engine, &cwasm, "wasmsha", &compat).is_none());

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let meta_link = meta_path_for(&cwasm);
            let _ = fs::remove_file(&meta_link);
            let external = root.join("outside.meta");
            fs::write(
                &external,
                format!("{compat}\nwasmsha\n{}\n", sha256_hex(b"not-real-cwasm")),
            )
            .unwrap();
            std::os::unix::fs::symlink(&external, &meta_link).unwrap();
            assert!(try_load_verified_cwasm(&engine, &cwasm, "wasmsha", &compat).is_none());
            let _ = fs::remove_file(&meta_link);

            fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(!verify_private_dir(&cache));

            let link = root.join("link");
            std::os::unix::fs::symlink(&cache, &link).unwrap();
            assert!(ensure_private_cache_dir(&link).is_err());
        }

        let _ = fs::remove_dir_all(&root);
    }
}
