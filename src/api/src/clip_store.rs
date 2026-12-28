use std::fmt;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

pub const DEFAULT_MAX_TOTAL_BYTES: u64 = 512 * 1024 * 1024;
pub const MAX_SINGLE_CLIP_BYTES: u64 = 128 * 1024 * 1024;
pub const CLIP_URI_PREFIX: &str = "hikari://clips/";
pub const ALLOWED_CLIP_EXTENSIONS: &[&str] = &["mp4", "webm", "wav", "mp3", "opus", "png"];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClipStoreError {
    InvalidClipId(String),
    InvalidExtension(String),
    EscapedRoot(PathBuf),
    NotFound(String),
    TooLarge { bytes: u64, limit: u64 },
    Io(String),
}

impl fmt::Display for ClipStoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidClipId(id) => write!(f, "Invalid clip id \"{id}\"."),
            Self::InvalidExtension(ext) => write!(f, "Unsupported clip extension \"{ext}\"."),
            Self::EscapedRoot(path) => {
                write!(f, "Clip path escapes scratch store: {}", path.display())
            }
            Self::NotFound(id) => write!(f, "Clip \"{id}\" not found."),
            Self::TooLarge { bytes, limit } => {
                write!(
                    f,
                    "Clip size {bytes} bytes exceeds store limit {limit} bytes."
                )
            }
            Self::Io(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for ClipStoreError {}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipMetadata {
    pub clip_id: String,
    pub uri: String,
    pub mime_type: String,
    pub extension: String,
    pub duration_ms: i64,
    pub bytes: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub renderer: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    pub created_at_ms: u64,
    pub last_accessed_ms: u64,
}

#[derive(Debug, Clone)]
pub struct ClipCommit {
    pub extension: String,
    pub mime_type: String,
    pub duration_ms: i64,
    pub renderer: Option<String>,
    pub width: Option<u32>,
    pub height: Option<u32>,
}

/// Validates a clip identifier: 8..=32 ASCII `[a-z0-9_-]` characters, never starting with `-`.
pub fn is_valid_clip_id(id: &str) -> bool {
    (8..=32).contains(&id.len())
        && !id.starts_with('-')
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_' || b == b'-')
}

/// Generates a 24-character lowercase hex clip ID using the OS CSPRNG.
pub fn generate_clip_id() -> Result<String, ClipStoreError> {
    let mut raw = [0u8; 12];
    getrandom::fill(&mut raw).map_err(|e| ClipStoreError::Io(format!("CSPRNG failed: {e}")))?;
    let mut out = String::with_capacity(24);
    for byte in raw {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        out.push(HEX[(byte >> 4) as usize] as char);
        out.push(HEX[(byte & 0x0f) as usize] as char);
    }
    Ok(out)
}

fn validate_extension(ext: &str) -> Result<String, ClipStoreError> {
    let lower = ext.to_ascii_lowercase();
    if ALLOWED_CLIP_EXTENSIONS.contains(&lower.as_str()) {
        Ok(lower)
    } else {
        Err(ClipStoreError::InvalidExtension(ext.to_owned()))
    }
}

fn canonical_mime_for_extension(ext: &str) -> &'static str {
    match ext {
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "wav" => "audio/wav",
        "mp3" => "audio/mpeg",
        "opus" => "audio/opus",
        "png" => "image/png",
        _ => "application/octet-stream",
    }
}

fn normalize_clip_mime_type(raw: &str, ext: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.starts_with("video/")
        || trimmed.starts_with("audio/")
        || trimmed.starts_with("image/")
    {
        trimmed.to_owned()
    } else {
        canonical_mime_for_extension(ext).to_owned()
    }
}

fn now_ms() -> u64 {
    static LAST_TS: AtomicU64 = AtomicU64::new(0);
    let wall = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64);
    let mut prev = LAST_TS.load(Ordering::Relaxed);
    loop {
        let next = wall.max(prev.saturating_add(1));
        match LAST_TS.compare_exchange_weak(prev, next, Ordering::SeqCst, Ordering::Relaxed) {
            Ok(_) => return next,
            Err(actual) => prev = actual,
        }
    }
}

/// Strictly confined scratch clip store under `ai/clips/` with bounded capacity and LRU eviction.
#[derive(Debug, Clone)]
pub struct ClipStore {
    root: PathBuf,
    max_total_bytes: u64,
}

impl ClipStore {
    pub fn new(root: PathBuf) -> Self {
        Self {
            root,
            max_total_bytes: DEFAULT_MAX_TOTAL_BYTES,
        }
    }

    pub fn with_limit(root: PathBuf, max_total_bytes: u64) -> Self {
        Self {
            root,
            max_total_bytes,
        }
    }

    pub fn root(&self) -> &Path {
        &self.root
    }

    pub fn max_total_bytes(&self) -> u64 {
        self.max_total_bytes
    }

    fn ensure_root(&self) -> Result<PathBuf, ClipStoreError> {
        fs::create_dir_all(&self.root)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", self.root.display())))?;
        fs::canonicalize(&self.root)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", self.root.display())))
    }

    fn check_confined(canon_root: &Path, path: &Path) -> Result<PathBuf, ClipStoreError> {
        let meta = fs::symlink_metadata(path)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", path.display())))?;
        if meta.file_type().is_symlink() {
            return Err(ClipStoreError::EscapedRoot(path.to_path_buf()));
        }
        let canon = fs::canonicalize(path)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", path.display())))?;
        if !canon.starts_with(canon_root) {
            return Err(ClipStoreError::EscapedRoot(path.to_path_buf()));
        }
        Ok(canon)
    }

    /// Allocates a fresh CSPRNG clip ID and destination path inside the confined store root.
    pub fn allocate_target(&self, extension: &str) -> Result<(String, PathBuf), ClipStoreError> {
        let ext = validate_extension(extension)?;
        let root = self.ensure_root()?;
        for _ in 0..32 {
            let clip_id = generate_clip_id()?;
            let path = root.join(format!("{clip_id}.{ext}"));
            let meta = root.join(format!("{clip_id}.meta.json"));
            if !path.exists() && !meta.exists() {
                return Ok((clip_id, path));
            }
        }
        Err(ClipStoreError::Io(
            "Could not allocate unique clip ID.".to_owned(),
        ))
    }

    /// Commits a clip file already written at `path` (from `allocate_target`) and enforces LRU quota.
    pub fn commit_file(
        &self,
        clip_id: &str,
        path: &Path,
        input: ClipCommit,
    ) -> Result<ClipMetadata, ClipStoreError> {
        if !is_valid_clip_id(clip_id) {
            return Err(ClipStoreError::InvalidClipId(clip_id.to_owned()));
        }
        let ext = validate_extension(&input.extension)?;
        let canon_root = self.ensure_root()?;
        let expected = canon_root.join(format!("{clip_id}.{ext}"));
        let canon_file = Self::check_confined(&canon_root, path)?;
        if canon_file != expected {
            return Err(ClipStoreError::EscapedRoot(path.to_path_buf()));
        }
        let bytes = fs::metadata(&canon_file)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", canon_file.display())))?
            .len();
        let cap = self.max_total_bytes.min(MAX_SINGLE_CLIP_BYTES);
        if bytes > cap {
            let _ = fs::remove_file(&canon_file);
            return Err(ClipStoreError::TooLarge { bytes, limit: cap });
        }
        let ts = now_ms();
        let mime_type = normalize_clip_mime_type(&input.mime_type, &ext);
        let meta = ClipMetadata {
            clip_id: clip_id.to_owned(),
            uri: format!("{CLIP_URI_PREFIX}{clip_id}"),
            mime_type,
            extension: ext,
            duration_ms: input.duration_ms,
            bytes,
            renderer: input.renderer,
            width: input.width,
            height: input.height,
            created_at_ms: ts,
            last_accessed_ms: ts,
        };
        write_meta_atomic(&canon_root, &meta)?;
        let _ = self.evict_lru(Some(clip_id));
        Ok(meta)
    }

    /// Writes `bytes` directly as a new clip and enforces LRU quota.
    pub fn put_bytes(
        &self,
        bytes: &[u8],
        input: ClipCommit,
    ) -> Result<ClipMetadata, ClipStoreError> {
        let cap = self.max_total_bytes.min(MAX_SINGLE_CLIP_BYTES);
        if bytes.len() as u64 > cap {
            return Err(ClipStoreError::TooLarge {
                bytes: bytes.len() as u64,
                limit: cap,
            });
        }
        let (clip_id, target) = self.allocate_target(&input.extension)?;
        fs::write(&target, bytes)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", target.display())))?;
        self.commit_file(&clip_id, &target, input)
    }

    fn lookup(&self, clip_id: &str) -> Result<(PathBuf, ClipMetadata, PathBuf), ClipStoreError> {
        if !is_valid_clip_id(clip_id) {
            return Err(ClipStoreError::InvalidClipId(clip_id.to_owned()));
        }
        if !self.root.exists() {
            return Err(ClipStoreError::NotFound(clip_id.to_owned()));
        }
        let canon_root = fs::canonicalize(&self.root)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", self.root.display())))?;
        let meta_path = canon_root.join(format!("{clip_id}.meta.json"));
        if fs::symlink_metadata(&meta_path).is_err() {
            return Err(ClipStoreError::NotFound(clip_id.to_owned()));
        }
        let canon_meta = Self::check_confined(&canon_root, &meta_path)?;
        let raw = fs::read(&canon_meta)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", canon_meta.display())))?;
        let mut meta: ClipMetadata = serde_json::from_slice(&raw)
            .map_err(|e| ClipStoreError::Io(format!("corrupt clip metadata: {e}")))?;
        if meta.clip_id != clip_id {
            return Err(ClipStoreError::InvalidClipId(meta.clip_id));
        }
        let ext = validate_extension(&meta.extension)?;
        meta.mime_type = normalize_clip_mime_type(&meta.mime_type, &ext);
        let data_path = canon_root.join(format!("{clip_id}.{ext}"));
        if fs::symlink_metadata(&data_path).is_err() {
            return Err(ClipStoreError::NotFound(clip_id.to_owned()));
        }
        let canon_data = Self::check_confined(&canon_root, &data_path)?;
        Ok((canon_root, meta, canon_data))
    }

    /// Read-only clip lookup verifying confinement without touching `.meta.json` on disk.
    pub fn peek(&self, clip_id: &str) -> Result<(ClipMetadata, PathBuf), ClipStoreError> {
        let (_, meta, canon_data) = self.lookup(clip_id)?;
        Ok((meta, canon_data))
    }

    /// Looks up a clip by ID, verifies confinement (rejecting traversal/symlinks), and touches LRU.
    pub fn get(&self, clip_id: &str) -> Result<(ClipMetadata, PathBuf), ClipStoreError> {
        let (canon_root, mut meta, canon_data) = self.lookup(clip_id)?;
        meta.last_accessed_ms = now_ms();
        let _ = write_meta_atomic(&canon_root, &meta);
        Ok((meta, canon_data))
    }

    /// Reads a clip's bytes up to `max_bytes`.
    pub fn read_bytes(
        &self,
        clip_id: &str,
        max_bytes: usize,
    ) -> Result<(ClipMetadata, Vec<u8>), ClipStoreError> {
        let (meta, path) = self.get(clip_id)?;
        if meta.bytes > max_bytes as u64 {
            return Err(ClipStoreError::TooLarge {
                bytes: meta.bytes,
                limit: max_bytes as u64,
            });
        }
        let file = fs::File::open(&path)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", path.display())))?;
        let mut buf = Vec::with_capacity(meta.bytes as usize);
        file.take(max_bytes as u64 + 1)
            .read_to_end(&mut buf)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", path.display())))?;
        if buf.len() > max_bytes {
            return Err(ClipStoreError::TooLarge {
                bytes: buf.len() as u64,
                limit: max_bytes as u64,
            });
        }
        Ok((meta, buf))
    }

    /// Lists valid clips currently stored, most recently accessed first.
    pub fn list(&self) -> Result<Vec<ClipMetadata>, ClipStoreError> {
        if !self.root.exists() {
            return Ok(Vec::new());
        }
        let canon_root = fs::canonicalize(&self.root)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", self.root.display())))?;
        let entries = fs::read_dir(&canon_root)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", canon_root.display())))?;
        let mut out = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            let Some(clip_id) = name.strip_suffix(".meta.json") else {
                continue;
            };
            if !is_valid_clip_id(clip_id) {
                continue;
            }
            if Self::check_confined(&canon_root, &path).is_err() {
                continue;
            }
            let Ok(raw) = fs::read(&path) else {
                continue;
            };
            let Ok(mut meta) = serde_json::from_slice::<ClipMetadata>(&raw) else {
                continue;
            };
            if meta.clip_id != clip_id {
                continue;
            }
            let Ok(ext) = validate_extension(&meta.extension) else {
                continue;
            };
            meta.mime_type = normalize_clip_mime_type(&meta.mime_type, &ext);
            let data_path = canon_root.join(format!("{clip_id}.{ext}"));
            if Self::check_confined(&canon_root, &data_path).is_ok() {
                out.push(meta);
            }
        }
        out.sort_by(|a, b| {
            b.last_accessed_ms
                .cmp(&a.last_accessed_ms)
                .then_with(|| a.clip_id.cmp(&b.clip_id))
        });
        Ok(out)
    }

    pub fn delete(&self, clip_id: &str) -> Result<(), ClipStoreError> {
        if !is_valid_clip_id(clip_id) {
            return Err(ClipStoreError::InvalidClipId(clip_id.to_owned()));
        }
        if !self.root.exists() {
            return Ok(());
        }
        let canon_root = fs::canonicalize(&self.root)
            .map_err(|e| ClipStoreError::Io(format!("{}: {e}", self.root.display())))?;
        let meta_path = canon_root.join(format!("{clip_id}.meta.json"));
        if fs::symlink_metadata(&meta_path).is_ok() {
            let canon_meta = Self::check_confined(&canon_root, &meta_path)?;
            if let Ok(raw) = fs::read(&canon_meta)
                && let Ok(meta) = serde_json::from_slice::<ClipMetadata>(&raw)
                && meta.clip_id == clip_id
                && let Ok(ext) = validate_extension(&meta.extension)
            {
                let data_path = canon_root.join(format!("{clip_id}.{ext}"));
                if fs::symlink_metadata(&data_path).is_ok() {
                    let canon_data = Self::check_confined(&canon_root, &data_path)?;
                    let _ = fs::remove_file(canon_data);
                }
            }
            let _ = fs::remove_file(canon_meta);
        }
        Ok(())
    }

    /// Evicts least-recently-accessed clips until total bytes are within `max_total_bytes`.
    pub fn evict_lru(&self, protect_id: Option<&str>) -> Result<usize, ClipStoreError> {
        let mut clips = self.list()?;
        let mut total: u64 = clips.iter().map(|c| c.bytes).sum();
        if total <= self.max_total_bytes {
            return Ok(0);
        }
        clips.sort_by(|a, b| {
            a.last_accessed_ms
                .cmp(&b.last_accessed_ms)
                .then_with(|| a.clip_id.cmp(&b.clip_id))
        });
        let mut evicted = 0;
        for clip in clips {
            if total <= self.max_total_bytes {
                break;
            }
            if protect_id == Some(clip.clip_id.as_str()) {
                continue;
            }
            let _ = self.delete(&clip.clip_id);
            total = total.saturating_sub(clip.bytes);
            evicted += 1;
        }
        Ok(evicted)
    }
}

fn write_meta_atomic(canon_root: &Path, meta: &ClipMetadata) -> Result<(), ClipStoreError> {
    static NEXT_TMP: AtomicU64 = AtomicU64::new(0);
    let seq = NEXT_TMP.fetch_add(1, Ordering::Relaxed);
    let encoded = serde_json::to_vec_pretty(meta)
        .map_err(|e| ClipStoreError::Io(format!("encode metadata: {e}")))?;
    let tmp = canon_root.join(format!(
        ".{}.{}.{seq}.meta.tmp",
        meta.clip_id,
        std::process::id()
    ));
    let dest = canon_root.join(format!("{}.meta.json", meta.clip_id));
    fs::write(&tmp, &encoded).map_err(|e| ClipStoreError::Io(format!("{}: {e}", tmp.display())))?;
    if let Err(e) = fs::rename(&tmp, &dest) {
        let _ = fs::remove_file(&tmp);
        return Err(ClipStoreError::Io(format!("{}: {e}", dest.display())));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-clip-store-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn clip_id_validation_rejects_traversal_injection_and_bad_lengths() {
        let generated = generate_clip_id().unwrap();
        assert!(is_valid_clip_id(&generated));
        assert!(is_valid_clip_id("abc12345"));
        assert!(is_valid_clip_id("clip_01-ab_cd_ef"));

        for bad in [
            "",
            "short",
            "-leadingdash",
            "../etc/passwd",
            "clip/sub/12345",
            "clip\\sub\\12345",
            "UPPERCASE123",
            "clip.with.dot",
            "clip with space",
            "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
        ] {
            assert!(!is_valid_clip_id(bad), "should reject {bad:?}");
        }
    }

    #[test]
    fn lru_eviction_keeps_recently_accessed_clips_under_quota() {
        let dir = temp_store_dir("lru");
        let store = ClipStore::with_limit(dir.clone(), 100);
        let commit = || ClipCommit {
            extension: "wav".to_owned(),
            mime_type: "audio/wav".to_owned(),
            duration_ms: 1000,
            renderer: None,
            width: None,
            height: None,
        };
        let a = store.put_bytes(&[1u8; 40], commit()).unwrap();
        let b = store.put_bytes(&[2u8; 40], commit()).unwrap();
        let _ = store.get(&a.clip_id).unwrap();
        let c = store.put_bytes(&[3u8; 40], commit()).unwrap();

        assert!(store.get(&a.clip_id).is_ok());
        assert!(matches!(
            store.get(&b.clip_id),
            Err(ClipStoreError::NotFound(_))
        ));
        assert!(store.get(&c.clip_id).is_ok());
        let listed = store.list().unwrap();
        assert_eq!(listed.len(), 2);
        assert!(listed.iter().map(|m| m.bytes).sum::<u64>() <= 100);

        assert!(matches!(
            store.put_bytes(&[9u8; 101], commit()),
            Err(ClipStoreError::TooLarge { .. })
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn rejects_symlink_escaping_clip_store_root() {
        use std::os::unix::fs::symlink;

        let dir = temp_store_dir("symlink");
        let outside = temp_store_dir("outside");
        let secret = outside.join("secret.wav");
        fs::write(&secret, b"secret-data").unwrap();

        let store = ClipStore::with_limit(dir.clone(), 4096);
        let fake_id = "deadbeef12345678";
        let meta = ClipMetadata {
            clip_id: fake_id.to_owned(),
            uri: format!("{CLIP_URI_PREFIX}{fake_id}"),
            mime_type: "audio/wav".to_owned(),
            extension: "wav".to_owned(),
            duration_ms: 500,
            bytes: 11,
            renderer: None,
            width: None,
            height: None,
            created_at_ms: 1,
            last_accessed_ms: 1,
        };
        fs::write(
            dir.join(format!("{fake_id}.meta.json")),
            serde_json::to_vec(&meta).unwrap(),
        )
        .unwrap();
        symlink(&secret, dir.join(format!("{fake_id}.wav"))).unwrap();

        assert!(matches!(
            store.get(fake_id),
            Err(ClipStoreError::EscapedRoot(_))
        ));
        assert!(matches!(
            store.delete(fake_id),
            Err(ClipStoreError::EscapedRoot(_))
        ));
        assert!(secret.exists());
        assert!(store.list().unwrap().is_empty());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn clip_store_peek_reads_without_mutating_metadata_on_disk() {
        let dir = temp_store_dir("peek-readonly");
        let store = ClipStore::with_limit(dir.clone(), 4096);
        let commit = ClipCommit {
            extension: "mp4".to_owned(),
            mime_type: "video/mp4".to_owned(),
            duration_ms: 1800,
            renderer: Some("libass".to_owned()),
            width: Some(1280),
            height: Some(720),
        };
        let created = store.put_bytes(b"mp4-demo", commit).expect("put clip");
        let meta_path = dir.join(format!("{}.meta.json", created.clip_id));
        let raw_before = fs::read(&meta_path).expect("read meta before peek");

        let (peeked1, path1) = store.peek(&created.clip_id).expect("peek 1");
        let (peeked2, path2) = store.peek(&created.clip_id).expect("peek 2");
        assert_eq!(peeked1, created);
        assert_eq!(peeked2, created);
        assert_eq!(path1, path2);
        let raw_after = fs::read(&meta_path).expect("read meta after peek");
        assert_eq!(
            raw_before, raw_after,
            "ClipStore::peek must not rewrite .meta.json on disk"
        );
        assert!(matches!(
            store.peek("../../etc/passwd"),
            Err(ClipStoreError::InvalidClipId(_))
        ));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn clip_store_normalizes_text_plain_mime_types_from_extension() {
        let dir = temp_store_dir("mime-norm");
        let store = ClipStore::with_limit(dir.clone(), 4096);
        let mp4 = store
            .put_bytes(
                b"\x00\x00\x00\x18ftypmp42",
                ClipCommit {
                    extension: "mp4".to_owned(),
                    mime_type: "text/plain".to_owned(),
                    duration_ms: 1000,
                    renderer: None,
                    width: None,
                    height: None,
                },
            )
            .expect("put mp4");
        assert_eq!(mp4.mime_type, "video/mp4");

        let wav = store
            .put_bytes(
                b"RIFF\x24\x00\x00\x00WAVE",
                ClipCommit {
                    extension: "wav".to_owned(),
                    mime_type: String::new(),
                    duration_ms: 500,
                    renderer: None,
                    width: None,
                    height: None,
                },
            )
            .expect("put wav");
        assert_eq!(wav.mime_type, "audio/wav");

        let mut bad_meta = mp4.clone();
        bad_meta.mime_type = "text/plain".to_owned();
        fs::write(
            dir.join(format!("{}.meta.json", mp4.clip_id)),
            serde_json::to_vec(&bad_meta).unwrap(),
        )
        .unwrap();
        let (peeked, _) = store.peek(&mp4.clip_id).expect("peek normalized");
        assert_eq!(peeked.mime_type, "video/mp4");
        let listed = store.list().expect("list normalized");
        assert!(listed.iter().all(|c| c.mime_type != "text/plain"));

        let _ = fs::remove_dir_all(&dir);
    }
}
