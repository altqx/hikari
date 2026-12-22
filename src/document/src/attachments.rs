use crate::session::{Command, DocumentSession, SubtitleDocument};
use hikari_subtitle::{
    AttachmentKind, SubtitleFormat, attachment_bytes, attachment_name, attachments,
    embedding_restricted,
};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};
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
    anchor: Option<usize>,
    can_attach: bool,
}

impl AttachmentWindowModel {
    /// Builds a model synchronized with `session`.
    pub fn from_session(session: &DocumentSession) -> Self {
        Self {
            rows: attachment_rows(session),
            selected: BTreeSet::new(),
            anchor: None,
            can_attach: can_attach(session),
        }
    }

    /// Refreshes rows and capabilities from `session`, dropping any selection indices that no longer exist.
    pub fn sync(&mut self, session: &DocumentSession) {
        self.rows = attachment_rows(session);
        self.can_attach = can_attach(session);
        let len = self.rows.len();
        self.selected.retain(|&idx| idx < len);
        self.anchor = self.anchor.filter(|&idx| idx < len);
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

    pub fn is_selected(&self, row: usize) -> bool {
        self.selected.contains(&row)
    }

    /// The row the arrow keys start from and [`Self::choose`] extends from.
    pub fn anchor(&self) -> Option<usize> {
        self.anchor
    }

    /// Selects `row`; `extend` selects from the anchor to `row`, `toggle` adds or removes only `row`.
    pub fn choose(&mut self, row: usize, extend: bool, toggle: bool) {
        if row >= self.rows.len() {
            return;
        }
        if extend && let Some(anchor) = self.anchor {
            self.selected = (anchor.min(row)..=anchor.max(row)).collect();
            return;
        }
        self.anchor = Some(row);
        if !toggle {
            self.selected = BTreeSet::from([row]);
        } else if !self.selected.remove(&row) {
            self.selected.insert(row);
        }
    }

    /// Moves one row up or down from the anchor, as [`Self::choose`].
    pub fn step(&mut self, down: bool, extend: bool, toggle: bool) {
        let row = match (self.anchor, down) {
            (Some(anchor), true) => (anchor + 1).min(self.rows.len().saturating_sub(1)),
            (Some(anchor), false) => anchor.saturating_sub(1),
            (None, _) => 0,
        };
        self.choose(row, extend, toggle);
    }

    pub fn clear_selection(&mut self) {
        self.selected.clear();
        self.anchor = None;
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
    let meta = fs::metadata(path).ok()?;
    if !meta.is_file() || meta.len() > MAX_ATTACHMENT_BYTES {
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

/// Reads every file in `paths`, or returns the name of the first one that can't be read.
pub fn load_attachment_files(paths: &[PathBuf]) -> Result<Vec<AttachmentFile>, String> {
    paths
        .iter()
        .map(|path| {
            read_attachment_file(path).ok_or_else(|| {
                path.file_name()
                    .unwrap_or(path.as_os_str())
                    .to_string_lossy()
                    .into_owned()
            })
        })
        .collect()
}

/// Returns size and licence warnings for attaching `files` to `session`.
pub fn attachment_warnings(
    session: &DocumentSession,
    fonts: bool,
    files: &[AttachmentFile],
) -> Vec<AttachmentWarning> {
    let attached = attachment_rows(session)
        .into_iter()
        .fold(0u64, |acc, row| acc.saturating_add(row.size as u64));
    attachment_warnings_for_files(fonts, attached, files)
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
    load_attachment_files(paths)
        .is_ok_and(|files| attach_loaded_files(session, kind_of(fonts), &files, false))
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

/// The file name an attachment called `raw` is written under, never more than one path component.
/// `for_windows` also takes out what Windows reads as a drive, stream or device.
pub fn safe_attachment_name(raw: &str, for_windows: bool) -> Option<String> {
    let last = raw.rsplit(['/', '\\']).next()?;
    let name = if for_windows {
        windows_file_name(last)
    } else {
        last.to_owned()
    };
    let usable = !matches!(name.as_str(), "" | "." | "..") && !name.contains('\0');
    usable.then_some(name)
}

fn windows_file_name(name: &str) -> String {
    let replaced: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '|' | '?' | '*' | '\0'..='\x1f' => '_',
            other => other,
        })
        .collect();
    let trimmed = replaced.trim_end_matches(['.', ' ']);
    if names_windows_device(trimmed) {
        format!("_{trimmed}")
    } else {
        trimmed.to_owned()
    }
}

fn names_windows_device(name: &str) -> bool {
    let stem = name.split('.').next().unwrap_or(name).trim_end();
    let stem = stem.to_ascii_uppercase();
    if matches!(
        stem.as_str(),
        "CON" | "PRN" | "AUX" | "NUL" | "CONIN$" | "CONOUT$"
    ) {
        return true;
    }
    let port = stem
        .strip_prefix("COM")
        .or_else(|| stem.strip_prefix("LPT"));
    port.is_some_and(|number| {
        let mut digits = number.chars();
        matches!(
            (digits.next(), digits.next()),
            (Some('0'..='9' | '¹' | '²' | '³'), None)
        )
    })
}

/// Resolves a safe output path inside `folder` for the attachment at `row`.
pub fn attachment_file_path(
    folder: &Path,
    session: &DocumentSession,
    row: usize,
) -> Option<PathBuf> {
    let rows = attachment_rows(session);
    let entry = rows.get(row)?;
    let basename = safe_attachment_name(&entry.name, cfg!(windows))?;
    Some(folder.join(basename))
}

fn extract_temp_path(target: &Path) -> PathBuf {
    let seq = EXTRACT_TEMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    target.with_file_name(format!(".hikari-extract-{pid}-{seq}"))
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

fn write_new_file(target: &Path, bytes: &[u8]) -> ExtractOutcome {
    let mut file = match OpenOptions::new().write(true).create_new(true).open(target) {
        Ok(file) => file,
        Err(err) if err.kind() == ErrorKind::AlreadyExists => return ExtractOutcome::Exists,
        Err(_) => return ExtractOutcome::Failed,
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() {
        let _ = fs::remove_file(target);
        return ExtractOutcome::Failed;
    }
    ExtractOutcome::Written
}

fn write_over_file(target: &Path, bytes: &[u8]) -> ExtractOutcome {
    let Some((temp, mut file)) = create_extract_temp(target) else {
        return ExtractOutcome::Failed;
    };
    let written = file.write_all(bytes).and_then(|()| file.sync_all());
    drop(file);
    if written.is_err() || replace_regular_file(&temp, target).is_err() {
        let _ = fs::remove_file(&temp);
        return ExtractOutcome::Failed;
    }
    ExtractOutcome::Written
}

/// Writes the attachment at `row` to `target`. An existing file is kept and reported as
/// [`ExtractOutcome::Exists`] unless `replace`; symlinks and folders are never written to.
pub fn extract_attachment(
    session: &DocumentSession,
    row: usize,
    target: &Path,
    replace: bool,
) -> ExtractOutcome {
    if target.as_os_str().is_empty() || row >= attachments(session.parts()).len() {
        return ExtractOutcome::Failed;
    }
    let exists = match fs::symlink_metadata(target) {
        Ok(meta) if !meta.is_file() => return ExtractOutcome::Failed,
        Ok(_) => true,
        Err(err) if err.kind() == ErrorKind::NotFound => false,
        Err(_) => return ExtractOutcome::Failed,
    };
    if exists && !replace {
        return ExtractOutcome::Exists;
    }
    let bytes = attachment_bytes(session.parts(), row);
    if exists {
        write_over_file(target, &bytes)
    } else {
        write_new_file(target, &bytes)
    }
}
