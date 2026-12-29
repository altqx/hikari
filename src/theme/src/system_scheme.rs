use std::fs::{self, File};
use std::io::Read as _;
use std::path::Path;

const MAX_CACHE_BYTES: usize = 64;

/// Operating system light/dark colour-scheme preference.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum SystemColorScheme {
    #[default]
    Unknown,
    Dark,
    Light,
}

/// Reads the cached colour scheme (`light` or `dark`) from `path`, refusing symlinks and oversized files.
pub fn read_cached_scheme(path: &Path) -> SystemColorScheme {
    let Ok(meta) = fs::symlink_metadata(path) else {
        return SystemColorScheme::Unknown;
    };
    if !meta.file_type().is_file() {
        return SystemColorScheme::Unknown;
    }
    let Ok(file) = File::open(path) else {
        return SystemColorScheme::Unknown;
    };
    let mut buf = Vec::new();
    if file
        .take((MAX_CACHE_BYTES as u64) + 1)
        .read_to_end(&mut buf)
        .is_err()
        || buf.len() > MAX_CACHE_BYTES
    {
        return SystemColorScheme::Unknown;
    }
    match std::str::from_utf8(&buf).ok().map(str::trim) {
        Some("light") => SystemColorScheme::Light,
        Some("dark") => SystemColorScheme::Dark,
        _ => SystemColorScheme::Unknown,
    }
}
