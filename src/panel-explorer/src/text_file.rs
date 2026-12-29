use std::collections::hash_map::RandomState;
use std::fs::{self, File, OpenOptions, Permissions};
use std::hash::BuildHasher as _;
use std::io::{self, Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::SystemTime;

use crate::explorer::to_native_path;

/// Maximum UTF-8 text file size accepted by the built-in text editor tab (2 MiB).
pub const MAX_TEXT_FILE_BYTES: u64 = 2 * 1024 * 1024;

const KNOWN_BINARY_EXTENSIONS: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "bmp", "ico", "tif", "tiff", "avif", "heic", "heif",
    "psd", "xcf", "dds", "tga", "ttf", "otf", "ttc", "woff", "woff2", "eot", "pfb", "zip", "tar",
    "gz", "bz2", "xz", "zst", "7z", "rar", "pdf", "doc", "docx", "xls", "xlsx", "ppt", "pptx",
    "exe", "dll", "so", "dylib", "o", "a", "obj", "lib", "wasm", "class", "pyc", "pyo", "sqlite",
    "sqlite3", "db", "lwi", "ffindex", "mkv", "mp4", "mov", "avi", "webm", "wmv", "m4v", "ts",
    "m2ts", "flv", "mpg", "mpeg", "ogv", "y4m", "wav", "w64", "flac", "ac3", "eac3", "aac", "ogg",
    "opus", "mp3", "m4a", "mka", "dts",
];

static TEMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// Detected line-ending style of a loaded text file.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum LineEnding {
    #[default]
    Lf,
    Crlf,
}

/// Failure loading or saving a file in the built-in text editor tab.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum TextFileError {
    NotAFile,
    TooLarge { size: u64, limit: u64 },
    BinaryFile,
    InvalidUtf8,
    SymlinkNotAllowed,
    Io(String),
}

/// UTF-8 file contents normalized to `\n` for editing alongside on-disk metadata.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct LoadedTextFile {
    pub content: String,
    pub line_ending: LineEnding,
    pub has_bom: bool,
    pub modified: Option<SystemTime>,
}

/// Returns whether `path` has a known binary extension (media, font, image, archive, executable).
pub fn is_known_binary_file(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    KNOWN_BINARY_EXTENSIONS
        .iter()
        .any(|candidate| ext.eq_ignore_ascii_case(candidate))
}

/// Cleans `.` components from `path` without touching the filesystem.
pub fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        if !matches!(comp, Component::CurDir) {
            out.push(comp);
        }
    }
    out
}

fn parent_dir_of(path: &Path) -> &Path {
    match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    }
}

/// Resolves `path`'s parent directory canonically while preserving the leaf filename without
/// dereferencing a leaf symlink.
pub fn canonical_tab_path(path: &Path) -> PathBuf {
    let cleaned = clean_path(path);
    let Some(name) = cleaned.file_name() else {
        return fs::canonicalize(&cleaned).unwrap_or(cleaned);
    };
    let parent = parent_dir_of(&cleaned);
    match fs::canonicalize(parent) {
        Ok(canon_parent) => canon_parent.join(name),
        Err(_) => cleaned,
    }
}

/// Verifies `path` is an existing regular file (refusing symlinks and non-regular files) before
/// resolving its parent directory canonically for tab deduplication.
pub fn resolve_regular_file_path(path: &Path) -> Result<PathBuf, TextFileError> {
    let meta = fs::symlink_metadata(path).map_err(|err| TextFileError::Io(err.to_string()))?;
    if meta.file_type().is_symlink() {
        return Err(TextFileError::SymlinkNotAllowed);
    }
    if !meta.is_file() {
        return Err(TextFileError::NotAFile);
    }
    Ok(canonical_tab_path(path))
}

/// Returns the deduplication key used by [`hikari_shell::TabView::tab_key`] for a text file.
pub fn text_file_tab_key(path: &Path) -> String {
    format!("text-file:{}", canonical_tab_path(path).to_string_lossy())
}

/// Detects whether `raw` predominantly uses CRLF (`\r\n`) or LF (`\n`) line endings.
pub fn detect_line_ending(raw: &str) -> LineEnding {
    let bytes = raw.as_bytes();
    let mut crlf = 0usize;
    let mut lf_only = 0usize;
    for (idx, &b) in bytes.iter().enumerate() {
        if b == b'\n' {
            if idx > 0 && bytes[idx - 1] == b'\r' {
                crlf += 1;
            } else {
                lf_only += 1;
            }
        }
    }
    if crlf > 0 && crlf >= lf_only {
        LineEnding::Crlf
    } else {
        LineEnding::Lf
    }
}

/// Strips an optional UTF-8 BOM, detects line endings, and normalizes `\r\n` to `\n` for editing.
pub fn normalize_for_editor(raw: &str) -> (String, LineEnding, bool) {
    let (body, has_bom) = match raw.strip_prefix('\u{FEFF}') {
        Some(rest) => (rest, true),
        None => (raw, false),
    };
    let line_ending = detect_line_ending(body);
    let content = if body.contains("\r\n") {
        body.replace("\r\n", "\n")
    } else {
        body.to_owned()
    };
    (content, line_ending, has_bom)
}

/// Serializes normalized editor text back to UTF-8 bytes preserving `line_ending` and `has_bom`.
pub fn format_for_disk(content: &str, line_ending: LineEnding, has_bom: bool) -> Vec<u8> {
    let normalized = if content.contains("\r\n") {
        std::borrow::Cow::Owned(content.replace("\r\n", "\n"))
    } else {
        std::borrow::Cow::Borrowed(content)
    };
    let extra = if has_bom { 3 } else { 0 }
        + if line_ending == LineEnding::Crlf {
            normalized.bytes().filter(|&b| b == b'\n').count()
        } else {
            0
        };
    let mut out = Vec::with_capacity(normalized.len() + extra);
    if has_bom {
        out.extend_from_slice(&[0xEF, 0xBB, 0xBF]);
    }
    match line_ending {
        LineEnding::Lf => out.extend_from_slice(normalized.as_bytes()),
        LineEnding::Crlf => {
            for (idx, part) in normalized.split('\n').enumerate() {
                if idx > 0 {
                    out.extend_from_slice(b"\r\n");
                }
                out.extend_from_slice(part.as_bytes());
            }
        }
    }
    out
}

fn open_regular_file_for_read(path: &Path) -> Result<File, TextFileError> {
    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // O_NOFOLLOW closes symlink swap TOCTOU; O_NONBLOCK prevents hanging on a swapped FIFO.
        opts.custom_flags(libc::O_NOFOLLOW | libc::O_NONBLOCK);
    }
    opts.open(path).map_err(|err| {
        #[cfg(unix)]
        if err.raw_os_error() == Some(libc::ELOOP) {
            return TextFileError::SymlinkNotAllowed;
        }
        TextFileError::Io(err.to_string())
    })
}

/// Loads `path` into memory after verifying it is a regular, non-symlink, non-binary UTF-8 file
/// within [`MAX_TEXT_FILE_BYTES`].
pub fn load_text_file(path: &Path) -> Result<LoadedTextFile, TextFileError> {
    let pre = fs::symlink_metadata(path).map_err(|err| TextFileError::Io(err.to_string()))?;
    if pre.file_type().is_symlink() {
        return Err(TextFileError::SymlinkNotAllowed);
    }
    if !pre.is_file() {
        return Err(TextFileError::NotAFile);
    }
    let file = open_regular_file_for_read(path)?;
    let meta = file
        .metadata()
        .map_err(|err| TextFileError::Io(err.to_string()))?;
    if !meta.is_file() {
        return Err(TextFileError::NotAFile);
    }
    if meta.len() > MAX_TEXT_FILE_BYTES {
        return Err(TextFileError::TooLarge {
            size: meta.len(),
            limit: MAX_TEXT_FILE_BYTES,
        });
    }
    let mut bytes = Vec::with_capacity((meta.len() as usize).min(MAX_TEXT_FILE_BYTES as usize));
    file.take(MAX_TEXT_FILE_BYTES.saturating_add(1))
        .read_to_end(&mut bytes)
        .map_err(|err| TextFileError::Io(err.to_string()))?;
    if bytes.len() as u64 > MAX_TEXT_FILE_BYTES {
        return Err(TextFileError::TooLarge {
            size: bytes.len() as u64,
            limit: MAX_TEXT_FILE_BYTES,
        });
    }
    if bytes.contains(&0) {
        return Err(TextFileError::BinaryFile);
    }
    let raw = String::from_utf8(bytes).map_err(|_| TextFileError::InvalidUtf8)?;
    let (content, line_ending, has_bom) = normalize_for_editor(&raw);
    Ok(LoadedTextFile {
        content,
        line_ending,
        has_bom,
        modified: meta.modified().ok(),
    })
}

pub fn changed_on_disk(path: &Path, content: &str, line_ending: LineEnding, has_bom: bool) -> bool {
    let expected = format_for_disk(content, line_ending, has_bom);
    match load_text_file(path) {
        Ok(found) => format_for_disk(&found.content, found.line_ending, found.has_bom) != expected,
        Err(TextFileError::NotAFile | TextFileError::SymlinkNotAllowed) => false,
        Err(_) => match fs::metadata(path) {
            Ok(meta) => {
                meta.len() != expected.len() as u64
                    || !fs::read(path).is_ok_and(|found| found == expected)
            }
            Err(err) => err.kind() != io::ErrorKind::NotFound,
        },
    }
}

/// Atomically writes `content` to `path` via a sibling temporary file and rename, refusing symlinks and directories.
pub fn save_text_file(
    path: &Path,
    content: &str,
    line_ending: LineEnding,
    has_bom: bool,
) -> Result<Option<SystemTime>, TextFileError> {
    let existing_perms = match fs::symlink_metadata(path) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return Err(TextFileError::SymlinkNotAllowed);
            }
            if !meta.is_file() {
                return Err(TextFileError::NotAFile);
            }
            Some(meta.permissions())
        }
        Err(err) if err.kind() == io::ErrorKind::NotFound => None,
        Err(err) => return Err(TextFileError::Io(err.to_string())),
    };
    if path.file_name().is_none() {
        return Err(TextFileError::NotAFile);
    }
    let parent = parent_dir_of(path);
    if !parent.is_dir() {
        return Err(TextFileError::NotAFile);
    }

    let bytes = format_for_disk(content, line_ending, has_bom);
    let (tmp_path, mut tmp_file) = create_sibling_temp_file(parent, existing_perms)?;
    let write_result = (|| -> io::Result<()> {
        tmp_file.write_all(&bytes)?;
        if let Err(err) = tmp_file.sync_all()
            && !matches!(
                err.kind(),
                io::ErrorKind::Unsupported | io::ErrorKind::InvalidInput
            )
        {
            return Err(err);
        }
        drop(tmp_file);
        fs::rename(&tmp_path, path)
    })();

    if let Err(err) = write_result {
        let _ = fs::remove_file(&tmp_path);
        return Err(TextFileError::Io(err.to_string()));
    }
    Ok(fs::metadata(path).ok().and_then(|m| m.modified().ok()))
}

fn create_sibling_temp_file(
    parent: &Path,
    permissions: Option<Permissions>,
) -> Result<(PathBuf, File), TextFileError> {
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if let Some(permissions) = &permissions {
        use std::os::unix::fs::{OpenOptionsExt as _, PermissionsExt as _};
        options.mode(permissions.mode());
    }
    let pid = std::process::id();
    for _ in 0..64 {
        let seq = TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
        let nonce = RandomState::new().hash_one((pid, seq));
        let candidate = parent.join(format!(".hikari-text-save-{pid}-{seq}-{nonce:016x}.tmp"));
        match options.open(&candidate) {
            Ok(file) => {
                if let Some(permissions) = permissions {
                    let _ = file.set_permissions(permissions);
                }
                return Ok((candidate, file));
            }
            Err(err) if err.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(err) => return Err(TextFileError::Io(err.to_string())),
        }
    }
    Err(TextFileError::Io(
        "could not allocate temporary save file".to_owned(),
    ))
}

/// Counts editor lines (`\n` count + 1, minimum 1).
pub fn line_count(text: &str) -> usize {
    text.bytes().filter(|&b| b == b'\n').count() + 1
}

/// Formats `path` relative to `project_root` when inside it, otherwise as a native full path.
pub fn display_path(path: &Path, project_root: Option<&Path>) -> String {
    if let Some(root) = project_root {
        if let Ok(rel) = path.strip_prefix(root) {
            return to_native_path(rel);
        }
        let canon_root = fs::canonicalize(root).unwrap_or_else(|_| clean_path(root));
        let canon_path = canonical_tab_path(path);
        if let Ok(rel) = canon_path.strip_prefix(&canon_root) {
            return to_native_path(rel);
        }
    }
    to_native_path(path)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::{
        LineEnding, MAX_TEXT_FILE_BYTES, TextFileError, display_path, format_for_disk,
        is_known_binary_file, line_count, load_text_file, parent_dir_of, resolve_regular_file_path,
        save_text_file, text_file_tab_key,
    };

    static DIR_SEQ: AtomicU64 = AtomicU64::new(0);

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hikari-text-file-{tag}-{}-{}",
            std::process::id(),
            DIR_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn utf8_crlf_lf_bom_roundtrip_and_atomic_save() {
        let dir = temp_dir("roundtrip");

        let crlf_path = dir.join("config.toml");
        fs::write(&crlf_path, b"\xEF\xBB\xBFalpha = 1\r\nbeta = 2\r\n").unwrap();
        let loaded = load_text_file(&crlf_path).unwrap();
        assert_eq!(loaded.line_ending, LineEnding::Crlf);
        assert!(loaded.has_bom);
        assert_eq!(loaded.content, "alpha = 1\nbeta = 2\n");
        assert_eq!(line_count(&loaded.content), 3);

        save_text_file(
            &crlf_path,
            "alpha = 1\nbeta = 3\ngamma = 4\n",
            loaded.line_ending,
            loaded.has_bom,
        )
        .unwrap();
        assert_eq!(
            fs::read(&crlf_path).unwrap(),
            b"\xEF\xBB\xBFalpha = 1\r\nbeta = 3\r\ngamma = 4\r\n"
        );

        let lf_path = dir.join(".gitignore");
        fs::write(&lf_path, b"*.lwi\nbuild/\n").unwrap();
        let lf = load_text_file(&lf_path).unwrap();
        assert_eq!(lf.line_ending, LineEnding::Lf);
        assert!(!lf.has_bom);
        save_text_file(
            &lf_path,
            "*.lwi\nbuild/\n*.tmp\n",
            lf.line_ending,
            lf.has_bom,
        )
        .unwrap();
        assert_eq!(fs::read(&lf_path).unwrap(), b"*.lwi\nbuild/\n*.tmp\n");

        let leftovers: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .filter_map(Result::ok)
            .filter(|e| {
                e.file_name()
                    .to_string_lossy()
                    .starts_with(".hikari-text-save-")
            })
            .collect();
        assert!(leftovers.is_empty());

        assert_eq!(
            format_for_disk("a\r\nb", LineEnding::Crlf, false),
            b"a\r\nb"
        );
        assert_eq!(parent_dir_of(Path::new("notes.txt")), Path::new("."));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn refuses_binary_invalid_utf8_oversized_directories_symlinks_and_fifos() {
        let dir = temp_dir("guards");

        let nul_path = dir.join("blob.dat");
        fs::write(&nul_path, b"hello\0world").unwrap();
        assert_eq!(load_text_file(&nul_path), Err(TextFileError::BinaryFile));

        let bad_utf8 = dir.join("latin1.txt");
        fs::write(&bad_utf8, [0xFF, 0xFE, 0x80]).unwrap();
        assert_eq!(load_text_file(&bad_utf8), Err(TextFileError::InvalidUtf8));

        let oversized = dir.join("huge.log");
        fs::write(&oversized, vec![b'a'; (MAX_TEXT_FILE_BYTES + 1) as usize]).unwrap();
        assert_eq!(
            load_text_file(&oversized),
            Err(TextFileError::TooLarge {
                size: MAX_TEXT_FILE_BYTES + 1,
                limit: MAX_TEXT_FILE_BYTES,
            })
        );

        assert_eq!(load_text_file(&dir), Err(TextFileError::NotAFile));
        assert_eq!(
            resolve_regular_file_path(&dir),
            Err(TextFileError::NotAFile)
        );
        assert_eq!(
            save_text_file(&dir, "x", LineEnding::Lf, false),
            Err(TextFileError::NotAFile)
        );

        assert!(is_known_binary_file(Path::new("video.MKV")));
        assert!(is_known_binary_file(Path::new("font.otf")));
        assert!(is_known_binary_file(Path::new("poster.png")));
        assert!(!is_known_binary_file(Path::new(".gitignore")));
        assert!(!is_known_binary_file(Path::new("script.lua")));
        assert!(!is_known_binary_file(Path::new("ep01.hss")));
        assert!(!is_known_binary_file(Path::new("icon.svg")));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;

            let private = fs::Permissions::from_mode(0o600);
            let (_, unwritten) = super::create_sibling_temp_file(&dir, Some(private)).unwrap();
            let mode = unwritten.metadata().unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);

            let odd_name = dir.join("a\\b.ass");
            assert_eq!(display_path(&odd_name, Some(&dir)), "a\\b.ass");

            let target = dir.join("real.txt");
            let link = dir.join("link.txt");
            fs::write(&target, b"real").unwrap();
            std::os::unix::fs::symlink(&target, &link).unwrap();
            assert_eq!(
                resolve_regular_file_path(&link),
                Err(TextFileError::SymlinkNotAllowed)
            );
            assert_eq!(load_text_file(&link), Err(TextFileError::SymlinkNotAllowed));
            assert_eq!(
                save_text_file(&link, "escape", LineEnding::Lf, false),
                Err(TextFileError::SymlinkNotAllowed)
            );
            assert_eq!(fs::read(&target).unwrap(), b"real");

            let fifo = dir.join("pipe.fifo");
            if std::process::Command::new("mkfifo")
                .arg(&fifo)
                .status()
                .is_ok_and(|s| s.success())
            {
                assert_eq!(
                    resolve_regular_file_path(&fifo),
                    Err(TextFileError::NotAFile)
                );
                assert_eq!(load_text_file(&fifo), Err(TextFileError::NotAFile));
            }
        }

        let sub = dir.join("sub");
        fs::create_dir_all(&sub).unwrap();
        let nested = sub.join("notes.md");
        fs::write(&nested, b"# Hi\n").unwrap();
        assert_eq!(
            text_file_tab_key(&nested),
            text_file_tab_key(&dir.join("./sub/notes.md"))
        );
        assert_eq!(
            display_path(&nested, Some(&dir)),
            if cfg!(windows) {
                "sub\\notes.md"
            } else {
                "sub/notes.md"
            }
        );

        let _ = fs::remove_dir_all(&dir);
    }
}
