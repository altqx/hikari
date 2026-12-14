use std::path::{Path, PathBuf};

pub const HSS_EXTENSION: &str = "hss";

/// What Save as… offers for the file a tab has open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SaveAsOffer {
    /// Only `.hss`; other formats go through Export.
    HssOnly,
    SubtitleFormats,
}

/// A Save as… target a `.hss` tab can't write.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveAsRefusal {
    UseExport { extension: String },
}

fn is_hss(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case(HSS_EXTENSION))
}

pub fn save_as_offer(current: &Path) -> SaveAsOffer {
    if is_hss(current) {
        SaveAsOffer::HssOnly
    } else {
        SaveAsOffer::SubtitleFormats
    }
}

/// The path a `.hss` tab saves to: `.hss` is added when the name has no extension.
pub fn hss_save_as_path(chosen: &Path) -> Result<PathBuf, SaveAsRefusal> {
    match chosen.extension() {
        None => Ok(chosen.with_extension(HSS_EXTENSION)),
        Some(_) if is_hss(chosen) => Ok(chosen.to_path_buf()),
        Some(ext) => Err(SaveAsRefusal::UseExport {
            extension: ext.to_string_lossy().into_owned(),
        }),
    }
}
