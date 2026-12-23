use crate::atomic::{MAX_SUBTITLE_LOAD_BYTES, map_read_error, read_file_cancellable_bounded};
use crate::state::{DocumentId, LoadError, LoadPhase, LoadProgress};
use hikari_ass::lyrics_import::{
    LyricsOptions, LyricsProblem, LyricsProblemKind, lyrics_encrypted, lyrics_format_of,
    read_lyrics,
};
use hikari_ass::{Loaded, load_ass, load_ass_cancellable, load_subtitle};
use hikari_subtitle::{DiagnosticKind, Record, SectionKind, SubtitleFormat};
use hikari_task_pool::TaskPool;
use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// Wake notifier called from worker threads when progress or completion is ready for the UI thread.
pub type WakeFn = Arc<dyn Fn() + Send + Sync>;

/// Optional decoder that turns raw non-UTF-8 lyrics bytes into UTF-8 before parsing.
pub type LyricsDecodeFn = Arc<dyn Fn(&[u8]) -> Option<Vec<u8>> + Send + Sync>;

/// Optional format importer invoked on the worker thread with the bytes, the lowercase extension and the path, for formats handled outside `hikari-ass` (for example SRV3/YTT or `.hss`).
pub type ImportHookFn =
    Arc<dyn Fn(&[u8], &str, &Path) -> Option<Result<Loaded, LoadError>> + Send + Sync>;

const WAKE_INTERVAL: Duration = Duration::from_millis(16);
const WAKE_STRIDE_BYTES: u64 = 256 * 1024;

/// Configuration for [`start_background_load_with_options`].
#[derive(Clone)]
pub struct BackgroundLoadOptions {
    pub max_bytes: u64,
    pub reject_symlinks: bool,
    pub lyrics_decoder: Option<LyricsDecodeFn>,
    pub import_hook: Option<ImportHookFn>,
}

impl Default for BackgroundLoadOptions {
    fn default() -> Self {
        Self {
            max_bytes: MAX_SUBTITLE_LOAD_BYTES,
            reject_symlinks: false,
            lyrics_decoder: None,
            import_hook: None,
        }
    }
}

impl fmt::Debug for BackgroundLoadOptions {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("BackgroundLoadOptions")
            .field("max_bytes", &self.max_bytes)
            .field("reject_symlinks", &self.reject_symlinks)
            .field("has_lyrics_decoder", &self.lyrics_decoder.is_some())
            .field("has_import_hook", &self.import_hook.is_some())
            .finish()
    }
}

/// Target metadata for a reload so activation rejects stale replacements.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ReloadTarget {
    pub document: DocumentId,
    pub expected_generation: u64,
    pub expected_revision: u64,
}

/// A fully parsed document staged off the UI thread and ready for single-owner activation.
#[derive(Debug, Clone)]
pub struct StagedOpen {
    pub path: PathBuf,
    pub loaded: Loaded,
    pub file_bytes: Vec<u8>,
    pub replaces: Option<ReloadTarget>,
}

impl StagedOpen {
    /// Whether the file was read from a format that can't be saved, so it opens as an unsaved document.
    pub fn is_import(&self) -> bool {
        let extension = lowercase_extension(&self.path);
        lyrics_format_of(&extension).is_some() || matches!(extension.as_str(), "ytt" | "srv3")
    }
}

/// Terminal result delivered over a channel by a background load task.
#[derive(Debug)]
pub enum LoadCompletion {
    Loaded(StagedOpen),
    Cancelled { path: PathBuf },
    Failed { path: PathBuf, error: LoadError },
}

fn phase_to_u8(phase: LoadPhase) -> u8 {
    match phase {
        LoadPhase::Idle => 0,
        LoadPhase::Reading => 1,
        LoadPhase::Parsing => 2,
        LoadPhase::Done => 3,
        LoadPhase::Cancelled => 4,
        LoadPhase::Failed => 5,
    }
}

fn phase_from_u8(value: u8) -> LoadPhase {
    match value {
        1 => LoadPhase::Reading,
        2 => LoadPhase::Parsing,
        3 => LoadPhase::Done,
        4 => LoadPhase::Cancelled,
        5 => LoadPhase::Failed,
        _ => LoadPhase::Idle,
    }
}

#[derive(Default)]
struct LoadShared {
    cancel: AtomicBool,
    phase: AtomicU8,
    bytes_processed: AtomicU64,
    total_bytes: AtomicU64,
}

/// Lock-free handle for observing progress and cancelling an in-flight background document load.
#[derive(Clone)]
pub struct LoadHandle {
    shared: Arc<LoadShared>,
}

impl LoadHandle {
    pub fn cancel(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }

    pub fn is_cancelled(&self) -> bool {
        self.shared.cancel.load(Ordering::Relaxed)
    }

    pub fn progress(&self) -> LoadProgress {
        LoadProgress {
            phase: phase_from_u8(self.shared.phase.load(Ordering::Acquire)),
            bytes_processed: self.shared.bytes_processed.load(Ordering::Relaxed),
            total_bytes: self.shared.total_bytes.load(Ordering::Relaxed),
        }
    }
}

fn notify(wake: &Option<WakeFn>) {
    if let Some(wake) = wake {
        wake();
    }
}

/// Synchronously reads and parses an ASS file into a `StagedOpen`.
pub fn load_ass_file_sync(
    path: &Path,
    replaces: Option<ReloadTarget>,
) -> Result<StagedOpen, LoadError> {
    let bytes = fs::read(path).map_err(map_read_error)?;
    let loaded = load_ass(&bytes);
    Ok(StagedOpen {
        path: path.to_path_buf(),
        loaded,
        file_bytes: bytes,
        replaces,
    })
}

/// Synchronously reads a subtitle file in the format it has, like a background load.
pub fn load_subtitle_file_sync(
    path: &Path,
    replaces: Option<ReloadTarget>,
    options: &BackgroundLoadOptions,
) -> Result<StagedOpen, LoadError> {
    let file_bytes = fs::read(path).map_err(map_read_error)?;
    Ok(StagedOpen {
        path: path.to_path_buf(),
        loaded: parse_subtitle_file(&file_bytes, path, options)?,
        file_bytes,
        replaces,
    })
}

/// Parses `bytes` as the content of the subtitle file `path`.
pub fn parse_subtitle_file(
    bytes: &[u8],
    path: &Path,
    options: &BackgroundLoadOptions,
) -> Result<Loaded, LoadError> {
    parse_loaded_bytes(
        bytes,
        &lowercase_extension(path),
        path,
        options,
        &LoadShared::default(),
    )
}

fn lowercase_extension(path: &Path) -> String {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .unwrap_or_default()
}

fn is_blank(bytes: &[u8]) -> bool {
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    text.trim_ascii().is_empty()
}

fn has_ass_section(loaded: &Loaded) -> bool {
    loaded
        .document
        .sections
        .iter()
        .any(|section| !matches!(section.kind, SectionKind::Preamble | SectionKind::Unknown))
}

fn has_line(loaded: &Loaded) -> bool {
    loaded
        .document
        .sections
        .iter()
        .flat_map(|section| section.records.iter())
        .any(|record| matches!(record, Record::Line(_)))
}

fn has_unreadable_bytes(loaded: &Loaded) -> bool {
    loaded.diagnostics.iter().any(|diagnostic| {
        matches!(
            diagnostic.kind,
            DiagnosticKind::InvalidUtf8 | DiagnosticKind::UnsupportedEncoding
        )
    })
}

fn parse_loaded_bytes(
    bytes: &[u8],
    ext: &str,
    path: &Path,
    options: &BackgroundLoadOptions,
    shared: &LoadShared,
) -> Result<Loaded, LoadError> {
    if shared.cancel.load(Ordering::Relaxed) {
        return Err(LoadError::Cancelled);
    }
    if let Some(format) = lyrics_format_of(ext) {
        if lyrics_encrypted(bytes, format) {
            return Err(LoadError::MalformedLyrics(Box::new(LyricsProblem::new(
                LyricsProblemKind::Encrypted,
                0,
                [],
            ))));
        }
        let decoded = match &options.lyrics_decoder {
            Some(decode) => Some(decode(bytes).ok_or_else(|| {
                LoadError::MalformedLyrics(Box::new(LyricsProblem::new(
                    LyricsProblemKind::NotUtf8,
                    0,
                    [],
                )))
            })?),
            None => None,
        };
        let input = decoded.as_deref().unwrap_or(bytes);
        return read_lyrics(input, format, LyricsOptions::default())
            .map(|imported| imported.load)
            .map_err(|problem| LoadError::MalformedLyrics(Box::new(problem)));
    }
    if let Some(hook) = &options.import_hook
        && let Some(result) = hook(bytes, ext, path)
    {
        return result;
    }
    if ext.is_empty() || ext == "ass" || ext == "ssa" {
        let loaded = load_ass_cancellable(bytes, &shared.cancel, &shared.bytes_processed)
            .ok_or(LoadError::Cancelled)?;
        if has_line(&loaded) {
            return Ok(loaded);
        }
        let other = load_subtitle(bytes, "ass");
        if has_unreadable_bytes(&loaded) {
            return Ok(other.unwrap_or(loaded));
        }
        return match other {
            Some(other) if other.document.format != SubtitleFormat::PlainText => Ok(other),
            _ if is_blank(bytes) || has_ass_section(&loaded) => Ok(loaded),
            _ => Err(LoadError::InvalidFormat),
        };
    }
    load_subtitle(bytes, ext).ok_or(LoadError::InvalidFormat)
}

/// Runs a cancellable subtitle file read and parse on `pool` with default options.
pub fn start_background_load(
    pool: &TaskPool,
    path: PathBuf,
    replaces: Option<ReloadTarget>,
    wake: Option<WakeFn>,
) -> (LoadHandle, mpsc::Receiver<LoadCompletion>) {
    start_background_load_with_options(pool, path, replaces, BackgroundLoadOptions::default(), wake)
}

/// Runs a cancellable subtitle file read and format-dispatched parse on `pool`, publishing progress atomically and waking via `wake`.
pub fn start_background_load_with_options(
    pool: &TaskPool,
    path: PathBuf,
    replaces: Option<ReloadTarget>,
    options: BackgroundLoadOptions,
    wake: Option<WakeFn>,
) -> (LoadHandle, mpsc::Receiver<LoadCompletion>) {
    let shared = Arc::new(LoadShared {
        cancel: AtomicBool::new(false),
        phase: AtomicU8::new(phase_to_u8(LoadPhase::Reading)),
        bytes_processed: AtomicU64::new(0),
        total_bytes: AtomicU64::new(0),
    });
    let handle = LoadHandle {
        shared: Arc::clone(&shared),
    };
    let (tx, rx) = mpsc::channel();

    pool.submit(move || {
        let mut last_wake = Instant::now();
        let mut last_bytes = 0u64;
        let bytes = match read_file_cancellable_bounded(
            &path,
            options.max_bytes,
            options.reject_symlinks,
            &shared.cancel,
            &shared.bytes_processed,
            &shared.total_bytes,
            |done, _| {
                if done.saturating_sub(last_bytes) >= WAKE_STRIDE_BYTES
                    && last_wake.elapsed() >= WAKE_INTERVAL
                {
                    last_bytes = done;
                    last_wake = Instant::now();
                    notify(&wake);
                }
            },
        ) {
            Ok(bytes) => bytes,
            Err(LoadError::Cancelled) => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Cancelled), Ordering::Release);
                let _ = tx.send(LoadCompletion::Cancelled { path });
                notify(&wake);
                return;
            }
            Err(error) => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Failed), Ordering::Release);
                let _ = tx.send(LoadCompletion::Failed { path, error });
                notify(&wake);
                return;
            }
        };

        shared
            .total_bytes
            .store(bytes.len() as u64, Ordering::Relaxed);
        shared.bytes_processed.store(0, Ordering::Relaxed);
        shared
            .phase
            .store(phase_to_u8(LoadPhase::Parsing), Ordering::Release);
        notify(&wake);

        let ext = lowercase_extension(&path);
        let parsed = parse_loaded_bytes(&bytes, &ext, &path, &options, &shared);
        if shared.cancel.load(Ordering::Relaxed) {
            shared
                .phase
                .store(phase_to_u8(LoadPhase::Cancelled), Ordering::Release);
            let _ = tx.send(LoadCompletion::Cancelled { path });
            notify(&wake);
            return;
        }

        match parsed {
            Ok(loaded) => {
                shared
                    .bytes_processed
                    .store(bytes.len() as u64, Ordering::Relaxed);
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Done), Ordering::Release);
                let _ = tx.send(LoadCompletion::Loaded(StagedOpen {
                    path,
                    loaded,
                    file_bytes: bytes,
                    replaces,
                }));
            }
            Err(LoadError::Cancelled) => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Cancelled), Ordering::Release);
                let _ = tx.send(LoadCompletion::Cancelled { path });
            }
            Err(error) => {
                shared
                    .phase
                    .store(phase_to_u8(LoadPhase::Failed), Ordering::Release);
                let _ = tx.send(LoadCompletion::Failed { path, error });
            }
        }
        notify(&wake);
    });

    (handle, rx)
}
