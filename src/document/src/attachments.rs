use crate::session::{Command, DocumentSession, SubtitleDocument};
use hikari_subtitle::{
    AttachmentKind, SubtitleFormat, attachment_bytes, attachment_name, attachments,
    embedding_restricted,
};
use std::collections::BTreeSet;
use std::ffi::OsString;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

/// Single-file attachment size threshold above which callers warn before embedding (10 MiB).
pub const LARGE_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;

/// Combined attachment size threshold above which callers warn before embedding (50 MiB).
pub const LARGE_TOTAL_BYTES: u64 = 50 * 1024 * 1024;

/// Maximum bytes read from a single attachment file on disk.
pub const MAX_ATTACHMENT_BYTES: u64 = 128 * 1024 * 1024;

const MAX_TEMP_ATTEMPTS: u32 = 32;

static EXTRACT_TEMP_SEQ: AtomicU64 = AtomicU64::new(1);

/// In-memory file payload ready to be attached to an ASS document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentFile {
    pub name: String,
    pub bytes: Vec<u8>,
}

/// Summary row for an embedded `[Fonts]` or `[Graphics]` attachment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentRow {
    pub name: String,
    pub font: bool,
    pub size: usize,
}

/// Pre-attach warning returned before embedding large or licence-restricted files.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachmentWarning {
    LargeFile { name: String, bytes: u64 },
    RestrictedLicence { name: String },
    LargeTotal { bytes: u64 },
}

/// Result of extracting an attachment from a document session to disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ExtractOutcome {
    Written,
    Exists,
    Failed,
}

/// View model for the attachments list window, tracking rows, selection, and action availability.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AttachmentWindowModel {
    rows: Vec<AttachmentRow>,
    selected: BTreeSet<usize>,
    can_attach: bool,
}

impl AttachmentWindowModel {
    /// Builds a model synchronized with `session`.
    pub fn from_session(session: &DocumentSession) -> Self {
        Self {
            rows: attachment_rows(session),
            selected: BTreeSet::new(),
            can_attach: can_attach(session),
        }
    }

    /// Refreshes rows and capabilities from `session`, dropping any selection indices that no longer exist.
    pub fn sync(&mut self, session: &DocumentSession) {
        self.rows = attachment_rows(session);
        self.can_attach = can_attach(session);
        let len = self.rows.len();
        self.selected.retain(|&idx| idx < len);
    }

    pub fn rows(&self) -> &[AttachmentRow] {
        &self.rows
    }

    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    pub fn can_attach(&self) -> bool {
        self.can_attach
    }

    pub fn can_remove(&self) -> bool {
        self.can_attach && !self.selected.is_empty()
    }

    pub fn can_extract(&self) -> bool {
        !self.selected.is_empty()
    }

    pub fn selected_rows(&self) -> Vec<usize> {
        self.selected.iter().copied().collect()
    }

    /// Replaces the current selection with the inclusive range `from..=to`, clamped to existing rows.
    pub fn select(&mut self, from: usize, to: usize) {
        self.selected.clear();
        if self.rows.is_empty() {
            return;
        }
        let low = from.min(to);
        let high = from.max(to).min(self.rows.len() - 1);
        for idx in low..=high {
            self.selected.insert(idx);
        }
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
    }

    /// Removes the selected rows from `session` in one undo step and synchronizes the model.
    pub fn remove_selected(&mut self, session: &mut DocumentSession) -> bool {
        let rows = self.selected_rows();
        let removed = remove_attachments(session, &rows);
        self.sync(session);
        removed
    }
}

fn kind_of(fonts: bool) -> AttachmentKind {
    if fonts {
        AttachmentKind::Font
    } else {
        AttachmentKind::Graphic
    }
}

fn read_attachment_file(path: &Path) -> Option<AttachmentFile> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() || meta.len() > MAX_ATTACHMENT_BYTES {
        return None;
    }
    let name = path.file_name()?.to_string_lossy().into_owned();
    if name.is_empty() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut bytes = Vec::new();
    let limit = MAX_ATTACHMENT_BYTES.saturating_add(1);
    file.take(limit).read_to_end(&mut bytes).ok()?;
    if (bytes.len() as u64) > MAX_ATTACHMENT_BYTES {
        return None;
    }
    Some(AttachmentFile { name, bytes })
}

fn remove_named(document: &mut SubtitleDocument, kind: AttachmentKind, name: &[u8]) {
    let listed = attachments(document.parts());
    for (idx, item) in listed.iter().enumerate().rev() {
        if item.kind == kind && item.name.as_slice() == name {
            document.remove_attachment(idx);
        }
    }
}

/// Returns whether `session` can accept ASS attachments in its current state.
pub fn can_attach(session: &DocumentSession) -> bool {
    session.parts().format == SubtitleFormat::Ass
        && !session.is_read_only()
        && !session.is_protected()
}

/// Lists embedded font and graphic attachments in file order.
pub fn attachment_rows(session: &DocumentSession) -> Vec<AttachmentRow> {
    attachments(session.parts())
        .into_iter()
        .map(|entry| AttachmentRow {
            name: String::from_utf8_lossy(&entry.name).into_owned(),
            font: entry.kind == AttachmentKind::Font,
            size: entry.decoded_size,
        })
        .collect()
}

/// Evaluates size and font-licence warnings for `files` given `attached_bytes` already in the script.
pub fn attachment_warnings_for_files(
    fonts: bool,
    attached_bytes: u64,
    files: &[AttachmentFile],
) -> Vec<AttachmentWarning> {
    let mut warnings = Vec::new();
    let mut total = attached_bytes;
    for file in files {
        let size = file.bytes.len() as u64;
        total = total.saturating_add(size);
        if size > LARGE_ATTACHMENT_BYTES {
            warnings.push(AttachmentWarning::LargeFile {
                name: file.name.clone(),
                bytes: size,
            });
        }
        if fonts && embedding_restricted(&file.bytes) {
            warnings.push(AttachmentWarning::RestrictedLicence {
                name: file.name.clone(),
            });
        }
    }
    if total > LARGE_TOTAL_BYTES {
        warnings.push(AttachmentWarning::LargeTotal { bytes: total });
    }
    warnings
}

/// Reads candidate regular files and returns size and licence warnings for attaching them to `session`.
pub fn attachment_warnings(
    session: &DocumentSession,
    fonts: bool,
    paths: &[PathBuf],
) -> Vec<AttachmentWarning> {
    let attached = attachment_rows(session)
        .into_iter()
        .fold(0u64, |acc, row| acc.saturating_add(row.size as u64));
    let files: Vec<AttachmentFile> = paths
        .iter()
        .filter_map(|path| read_attachment_file(path))
        .collect();
    attachment_warnings_for_files(fonts, attached, &files)
}

/// Attaches preloaded files to `session` in a single undo step.
pub fn attach_loaded_files(
    session: &mut DocumentSession,
    kind: AttachmentKind,
    files: &[AttachmentFile],
    replace_same_name: bool,
) -> bool {
    if files.is_empty() || !can_attach(session) {
        return false;
    }
    let step_name: &[u8] = if kind == AttachmentKind::Font {
        b"Attach fonts"
    } else {
        b"Attach graphics"
    };
    let command = Command::new(
        step_name,
        session.revision(),
        BTreeSet::new(),
        false,
        |doc| {
            for file in files {
                let name = attachment_name(kind, file.name.as_bytes());
                if replace_same_name {
                    remove_named(doc, kind, &name);
                }
                if !doc.add_attachment(kind, &name, &file.bytes) {
                    return false;
                }
            }
            true
        },
    );
    session.run(command).is_ok()
}

/// Reads all `paths` and attaches them in a single undo step, failing without changes if any file is unreadable.
pub fn attach_files(session: &mut DocumentSession, fonts: bool, paths: &[PathBuf]) -> bool {
    if paths.is_empty() || !can_attach(session) {
        return false;
    }
    let mut loaded = Vec::with_capacity(paths.len());
    for path in paths {
        let Some(file) = read_attachment_file(path) else {
            return false;
        };
        loaded.push(file);
    }
    attach_loaded_files(session, kind_of(fonts), &loaded, false)
}

/// Removes attachments at `rows` (deduplicated, in descending order) in a single undo step.
pub fn remove_attachments(session: &mut DocumentSession, rows: &[usize]) -> bool {
    if rows.is_empty() || !can_attach(session) {
        return false;
    }
    let mut unique: Vec<usize> = rows.to_vec();
    unique.sort_unstable_by(|a, b| b.cmp(a));
    unique.dedup();
    let command = Command::new(
        b"Remove attachment",
        session.revision(),
        BTreeSet::new(),
        false,
        |doc| unique.iter().all(|&row| doc.remove_attachment(row)),
    );
    session.run(command).is_ok()
}

fn safe_attachment_basename(raw: &str) -> Option<String> {
    let normalized = raw.replace('\\', "/");
    let segment = normalized.rsplit('/').next()?;
    if segment.is_empty() || segment == "." || segment == ".." {
        return None;
    }
    let mut components = Path::new(segment).components();
    match (components.next(), components.next()) {
        (Some(Component::Normal(_)), None) => Some(segment.to_owned()),
        _ => None,
    }
}

/// Resolves a safe output path inside `folder` for the attachment at `row`.
pub fn attachment_file_path(
    folder: &Path,
    session: &DocumentSession,
    row: usize,
) -> Option<PathBuf> {
    let rows = attachment_rows(session);
    let entry = rows.get(row)?;
    let basename = safe_attachment_basename(&entry.name)?;
    Some(folder.join(basename))
}

fn extract_temp_path(target: &Path) -> PathBuf {
    let seq = EXTRACT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let mut name = OsString::from(".");
    if let Some(file_name) = target.file_name() {
        name.push(file_name);
    } else {
        name.push("attachment");
    }
    name.push(format!(".hikari-extract-{pid}-{seq}"));
    target.with_file_name(name)
}

fn create_extract_temp(target: &Path) -> Option<(PathBuf, File)> {
    for _ in 0..MAX_TEMP_ATTEMPTS {
        let candidate = extract_temp_path(target);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&candidate)
        {
            Ok(file) => return Some((candidate, file)),
            Err(err) if err.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return None,
        }
    }
    None
}

fn replace_regular_file(temp: &Path, target: &Path) -> Result<(), std::io::Error> {
    match fs::rename(temp, target) {
        Ok(()) => Ok(()),
        #[cfg(windows)]
        Err(_) => {
            if let Ok(meta) = fs::symlink_metadata(target) {
                if meta.file_type().is_symlink() || meta.is_dir() {
                    return Err(std::io::Error::new(
                        ErrorKind::PermissionDenied,
                        "refusing to overwrite non-regular file",
                    ));
                }
                fs::remove_file(target)?;
            }
            fs::rename(temp, target)
        }
        #[cfg(not(windows))]
        Err(err) => Err(err),
    }
}

/// Extracts the attachment at `row` into `target`, refusing symlinks and directories and writing atomically.
pub fn extract_attachment(
    session: &DocumentSession,
    row: usize,
    target: &Path,
    replace: bool,
) -> ExtractOutcome {
    if target.as_os_str().is_empty() || row >= attachments(session.parts()).len() {
        return ExtractOutcome::Failed;
    }

    match fs::symlink_metadata(target) {
        Ok(meta) => {
            if meta.file_type().is_symlink() || meta.is_dir() {
                return ExtractOutcome::Failed;
            }
            if !replace {
                return ExtractOutcome::Exists;
            }
        }
        Err(err) if err.kind() == ErrorKind::NotFound => {}
        Err(_) => return ExtractOutcome::Failed,
    }

    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
        && fs::create_dir_all(parent).is_err()
    {
        return ExtractOutcome::Failed;
    }

    let bytes = attachment_bytes(session.parts(), row);
    let Some((temp_path, mut file)) = create_extract_temp(target) else {
        return ExtractOutcome::Failed;
    };

    let written = file.write_all(&bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(&temp_path);
        return ExtractOutcome::Failed;
    }

    if !replace {
        match fs::hard_link(&temp_path, target) {
            Ok(()) => {
                let _ = fs::remove_file(&temp_path);
                return ExtractOutcome::Written;
            }
            Err(err) if err.kind() == ErrorKind::AlreadyExists => {
                let _ = fs::remove_file(&temp_path);
                return ExtractOutcome::Exists;
            }
            Err(err) if err.kind() == ErrorKind::Unsupported => {
                match fs::symlink_metadata(target) {
                    Ok(meta) => {
                        let _ = fs::remove_file(&temp_path);
                        return if meta.file_type().is_symlink() || meta.is_dir() {
                            ExtractOutcome::Failed
                        } else {
                            ExtractOutcome::Exists
                        };
                    }
                    Err(meta_err) if meta_err.kind() == ErrorKind::NotFound => {}
                    Err(_) => {
                        let _ = fs::remove_file(&temp_path);
                        return ExtractOutcome::Failed;
                    }
                }
                if fs::rename(&temp_path, target).is_err() {
                    let _ = fs::remove_file(&temp_path);
                    return ExtractOutcome::Failed;
                }
                return ExtractOutcome::Written;
            }
            Err(_) => {
                let _ = fs::remove_file(&temp_path);
                return ExtractOutcome::Failed;
            }
        }
    }

    if let Ok(meta) = fs::symlink_metadata(target)
        && (meta.file_type().is_symlink() || meta.is_dir())
    {
        let _ = fs::remove_file(&temp_path);
        return ExtractOutcome::Failed;
    }

    if replace_regular_file(&temp_path, target).is_err() {
        let _ = fs::remove_file(&temp_path);
        return ExtractOutcome::Failed;
    }
    ExtractOutcome::Written
}
