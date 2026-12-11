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
use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use wasmtime::Engine;
use wasmtime::component::Component;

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

fn verify_private_dir(dir: &Path) -> bool {
    let Ok(meta) = fs::symlink_metadata(dir) else {
        return false;
    };
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if (meta.permissions().mode() & 0o077) != 0 {
            return false;
        }
    }
    true
}

fn meta_path_for(cwasm_path: &Path) -> PathBuf {
    let mut os = cwasm_path.as_os_str().to_os_string();
    os.push(".meta");
    PathBuf::from(os)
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
    if fs::symlink_metadata(cwasm_path)
        .ok()?
        .file_type()
        .is_symlink()
    {
        return None;
    }
    let meta = fs::read_to_string(meta_path_for(cwasm_path)).ok()?;
    let mut lines = meta.lines();
    let stored_compat = lines.next()?;
    let stored_wasm_sha = lines.next()?;
    let stored_cwasm_sha = lines.next()?;
    if stored_compat != expected_compat || stored_wasm_sha != expected_wasm_sha {
        return None;
    }
    let cwasm_bytes = fs::read(cwasm_path).ok()?;
    if sha256_hex(&cwasm_bytes) != stored_cwasm_sha {
        return None;
    }
    // SAFETY: `cwasm_path` lives in a verified private (0700 on Unix) non-symlink cache directory,
    // was serialized by a matching Wasmtime engine config (`expected_compat`), and both the source
    // `.wasm` SHA-256 and the `.cwasm` SHA-256 match the sidecar metadata written atomically by the host.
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

    let mut tmp_cwasm = cwasm_path.as_os_str().to_os_string();
    tmp_cwasm.push(format!(".tmp.{pid}"));
    let tmp_cwasm = PathBuf::from(tmp_cwasm);

    let meta_path = meta_path_for(cwasm_path);
    let mut tmp_meta = meta_path.as_os_str().to_os_string();
    tmp_meta.push(format!(".tmp.{pid}"));
    let tmp_meta = PathBuf::from(tmp_meta);

    fs::write(&tmp_cwasm, &bytes).map_err(|e| format!("write {}: {e}", tmp_cwasm.display()))?;
    let meta_text = format!("{compat}\n{wasm_sha}\n{cwasm_sha}\n");
    fs::write(&tmp_meta, meta_text).map_err(|e| format!("write {}: {e}", tmp_meta.display()))?;

    fs::rename(&tmp_cwasm, cwasm_path)
        .map_err(|e| format!("rename {}: {e}", cwasm_path.display()))?;
    fs::rename(&tmp_meta, &meta_path)
        .map_err(|e| format!("rename {}: {e}", meta_path.display()))?;
    Ok(())
}

/// Loads a WASM component from a verified `.cwasm` AOT cache entry in a private host-owned
/// directory, or compiles `wasm_path` and populates the cache atomically.
pub fn load_or_compile_component(
    engine: &Engine,
    wasm_path: &Path,
    cache_dir: Option<&Path>,
) -> Result<Component, String> {
    let wasm_bytes =
        fs::read(wasm_path).map_err(|e| format!("read {}: {e}", wasm_path.display()))?;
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
    let wasm_bytes =
        fs::read(wasm_path).map_err(|e| format!("read {}: {e}", wasm_path.display()))?;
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

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&cache, fs::Permissions::from_mode(0o755)).unwrap();
            assert!(!verify_private_dir(&cache));

            let link = root.join("link");
            std::os::unix::fs::symlink(&cache, &link).unwrap();
            assert!(ensure_private_cache_dir(&link).is_err());
        }

        let _ = fs::remove_dir_all(&root);
    }
}
