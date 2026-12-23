use std::path::{Path, PathBuf};

use crate::saved_path::native_path;

pub const PROJECT_FOLDER: &str = ".hikari";

/// Finds the nearest ancestor folder containing a `.hikari/` directory, starting from `file`'s parent.
pub fn nearest_project_root(file: &Path) -> Option<PathBuf> {
    let abs = if file.is_absolute() {
        file.to_path_buf()
    } else {
        std::env::current_dir().ok()?.join(file)
    };
    let mut folder = abs.parent()?;
    loop {
        if folder.join(PROJECT_FOLDER).is_dir() {
            return Some(folder.to_path_buf());
        }
        let parent = folder.parent()?;
        if parent == folder {
            return None;
        }
        folder = parent;
    }
}

/// Returns the folder's own name, or the whole path for a filesystem/drive root.
pub fn project_name(root: &Path) -> String {
    match root.file_name().and_then(|n| n.to_str()) {
        Some(name) if !name.is_empty() => name.to_owned(),
        _ => root.to_string_lossy().into_owned(),
    }
}

fn normalize_path(path: &str, windows: bool) -> String {
    let mut s = if windows {
        native_path(path, true)
            .replace('/', "\\")
            .to_ascii_lowercase()
    } else {
        path.to_owned()
    };
    let sep = if windows { '\\' } else { '/' };
    while s.len() > 1 && s.ends_with(sep) {
        s.pop();
    }
    s
}

/// Returns true when `root` is inside or equal to any folder in `trusted_folders`.
pub fn folder_trusted(root: &str, trusted_folders: &[String], windows: bool) -> bool {
    let sep = if windows { '\\' } else { '/' };
    let norm_root = normalize_path(root, windows);
    trusted_folders.iter().any(|folder| {
        if folder.is_empty() {
            return false;
        }
        let norm_folder = normalize_path(folder, windows);
        if norm_root == norm_folder {
            return true;
        }
        norm_root.starts_with(&norm_folder) && norm_root[norm_folder.len()..].starts_with(sep)
    })
}

/// Stable 16-hex-character FNV-1a key identifying a canonical project root path.
pub fn project_key(canonical_root: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in canonical_root.as_bytes() {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{hash:016x}")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WindowRequest {
    Default,
    New,
    Reuse,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FolderPlace {
    Focus,
    Current,
    NewWindow,
}

/// Decides whether opening a folder focuses an existing window, reuses the current one, or opens a new window.
pub fn place_folder(
    open_in_a_window: bool,
    current_empty: bool,
    request: WindowRequest,
) -> FolderPlace {
    if open_in_a_window {
        return FolderPlace::Focus;
    }
    if request == WindowRequest::Reuse || (request == WindowRequest::Default && current_empty) {
        return FolderPlace::Current;
    }
    FolderPlace::NewWindow
}
