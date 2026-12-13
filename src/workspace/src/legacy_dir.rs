use std::ops::BitOr;
use std::path::{Path, PathBuf};

/// Filter flags for listing a folder with legacy `wxDir` semantics.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct LegacyDirFlags(u8);

impl LegacyDirFlags {
    pub const FILES: Self = Self(1);
    pub const DIRS: Self = Self(2);
    pub const HIDDEN: Self = Self(4);

    /// Returns whether all bits in `other` are set.
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }
}

impl BitOr for LegacyDirFlags {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}

fn match_wild_chars(pat: &[char], text: &[char], dot_special: bool) -> bool {
    if text.is_empty() {
        return pat.is_empty();
    }
    if dot_special && text[0] == '.' {
        return false;
    }
    let at = |slice: &[char], index: usize| slice.get(index).copied().unwrap_or('\0');
    let mut m = 0usize;
    let mut n = 0usize;
    let mut ma = 0usize;
    let mut na = 0usize;
    let mut have_ma = false;
    let mut just = false;
    loop {
        if at(pat, m) == '*' {
            m += 1;
            ma = m;
            have_ma = true;
            na = n;
            just = true;
        } else if at(pat, m) == '?' {
            m += 1;
            if at(text, n) == '\0' {
                return false;
            }
            n += 1;
        } else {
            let mut not_matched = false;
            if at(pat, m) == '\\' {
                m += 1;
                if at(pat, m) == '\0' {
                    return false;
                }
            }
            if at(pat, m) == '\0' {
                if at(text, n) == '\0' {
                    return true;
                }
                if just {
                    return true;
                }
                just = false;
                not_matched = true;
            }
            if !not_matched {
                just = false;
                if at(pat, m) == at(text, n) {
                    m += 1;
                    n += 1;
                    continue;
                }
            }
            if at(text, n) == '\0' {
                return false;
            }
            if !have_ma {
                return false;
            }
            m = ma;
            na += 1;
            n = na;
        }
    }
}

/// Matches a filename against a `wxMatchWild` pattern (`*`, `?`, `\` escape, case sensitive).
pub fn match_wild(pattern: &str, text: &str, dot_special: bool) -> bool {
    let pat: Vec<char> = pattern.chars().collect();
    let txt: Vec<char> = text.chars().collect();
    match_wild_chars(&pat, &txt, dot_special)
}

#[cfg(unix)]
fn decode_name(bytes: &[u8]) -> Vec<char> {
    match std::str::from_utf8(bytes) {
        Ok(valid) => valid.chars().collect(),
        Err(_) => bytes.iter().map(|&b| char::from(b)).collect(),
    }
}

#[cfg(unix)]
fn is_folder(path: &Path) -> bool {
    std::fs::metadata(path).is_ok_and(|meta| meta.is_dir())
}

#[cfg(windows)]
fn matches_windows_spec_part(pattern: &[char], text: &[char]) -> bool {
    if pattern == ['*', '.', '*'] {
        return true;
    }
    let mut pi = 0usize;
    let mut ti = 0usize;
    let mut star_p = None;
    let mut star_t = 0usize;
    while ti < text.len() {
        if pi < pattern.len() && (pattern[pi] == '?' || pattern[pi] == text[ti]) {
            pi += 1;
            ti += 1;
        } else if pi < pattern.len() && pattern[pi] == '*' {
            star_p = Some(pi);
            pi += 1;
            star_t = ti;
        } else if let Some(sp) = star_p {
            pi = sp + 1;
            star_t += 1;
            ti = star_t;
        } else {
            return false;
        }
    }
    while pi < pattern.len() && pattern[pi] == '*' {
        pi += 1;
    }
    pi == pattern.len()
}

#[cfg(windows)]
fn matches_windows_spec(filespec: &str, name: &str) -> bool {
    if filespec.is_empty() {
        return true;
    }
    let lowered_name: Vec<char> = name.to_lowercase().chars().collect();
    filespec.split(';').any(|part| {
        let trimmed = part.trim_start();
        let lowered_pat: Vec<char> = trimmed.to_lowercase().chars().collect();
        matches_windows_spec_part(&lowered_pat, &lowered_name)
    })
}

/// Lists entries in `folder` in native OS directory order without sorting.
///
/// Returns `None` when `folder` does not exist, is not a directory, or cannot be opened.
pub fn entries(folder: &Path, filespec: &str, flags: LegacyDirFlags) -> Option<Vec<PathBuf>> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;

        if !is_folder(folder) {
            return None;
        }
        let read_dir = std::fs::read_dir(folder).ok()?;
        let pattern: Vec<char> = filespec.chars().collect();
        let mut out = Vec::new();
        for entry in read_dir {
            let Ok(entry) = entry else {
                continue;
            };
            let raw_name = entry.file_name();
            let bytes = raw_name.as_bytes();
            let path = folder.join(&raw_name);
            let is_dir = is_folder(&path);
            if !flags.contains(LegacyDirFlags::FILES) && !is_dir {
                continue;
            }
            if !flags.contains(LegacyDirFlags::DIRS) && is_dir {
                continue;
            }
            let matches = if pattern.is_empty() {
                flags.contains(LegacyDirFlags::HIDDEN) || !bytes.starts_with(b".")
            } else {
                match_wild_chars(
                    &pattern,
                    &decode_name(bytes),
                    !flags.contains(LegacyDirFlags::HIDDEN),
                )
            };
            if matches {
                out.push(path);
            }
        }
        Some(out)
    }

    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;

        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        const FILE_ATTRIBUTE_SYSTEM: u32 = 0x4;
        const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x10;

        let folder_meta = std::fs::metadata(folder).ok()?;
        if !folder_meta.is_dir() {
            return None;
        }
        let read_dir = std::fs::read_dir(folder).ok()?;
        let mut out = Vec::new();
        for entry in read_dir {
            let Ok(entry) = entry else {
                continue;
            };
            let raw_name = entry.file_name();
            let name = raw_name.to_string_lossy();
            if !matches_windows_spec(filespec, &name) {
                continue;
            }
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            let attrs = meta.file_attributes();
            let is_dir = (attrs & FILE_ATTRIBUTE_DIRECTORY) != 0;
            if !flags.contains(LegacyDirFlags::FILES) && !is_dir {
                continue;
            }
            if !flags.contains(LegacyDirFlags::DIRS) && is_dir {
                continue;
            }
            if !flags.contains(LegacyDirFlags::HIDDEN)
                && (attrs & (FILE_ATTRIBUTE_HIDDEN | FILE_ATTRIBUTE_SYSTEM)) != 0
            {
                continue;
            }
            out.push(folder.join(&raw_name));
        }
        Some(out)
    }
}
