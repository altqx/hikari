#[cfg(feature = "vcpkg")]
use std::ffi::CString;
use std::path::{Component, Path, PathBuf};

/// Converts an absolute normalized Windows path into Hunspell's `\\?\` UTF-8 long-path form.
pub fn windows_long_path(path: &str) -> String {
    const PREFIXED: &str = r"\\?\";
    const DEVICE: &str = r"\\.\";
    const UNC: &str = r"\\";
    if path.starts_with(PREFIXED) || path.starts_with(DEVICE) {
        return path.to_owned();
    }
    if let Some(rest) = path.strip_prefix(UNC) {
        return format!(r"\\?\UNC\{rest}");
    }
    format!(r"\\?\{path}")
}

/// Lexically resolves `.` and `..` without touching the filesystem (required before `\\?\` prefixing).
pub fn normalize_lexical(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(component.as_os_str());
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

/// Encodes `path` into the NUL-terminated narrow path Hunspell's `Hunspell_create` expects.
#[cfg(feature = "vcpkg")]
pub fn hunspell_path_cstr(path: &Path) -> Option<CString> {
    #[cfg(windows)]
    {
        let full = if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir()
                .map(|cwd| cwd.join(path))
                .unwrap_or_else(|_| path.to_path_buf())
        };
        let normalized = normalize_lexical(&full);
        let text = normalized.to_string_lossy().replace('/', r"\");
        let long = windows_long_path(&text);
        CString::new(long.into_bytes()).ok()
    }
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        CString::new(path.as_os_str().as_bytes()).ok()
    }
    #[cfg(not(any(unix, windows)))]
    {
        CString::new(path.to_string_lossy().as_bytes()).ok()
    }
}
