use std::path::{Path, PathBuf};

pub const HSS_EXTENSION: &str = "hss";

fn is_hss(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(HSS_EXTENSION))
}

/// The path a `.hss` tab saves to: `.hss` is added when the name has no extension; `None` for any other extension.
pub fn hss_save_as_path(chosen: &Path) -> Option<PathBuf> {
    match chosen.extension() {
        None => Some(chosen.with_extension(HSS_EXTENSION)),
        Some(_) if is_hss(chosen) => Some(chosen.to_path_buf()),
        Some(_) => None,
    }
}
