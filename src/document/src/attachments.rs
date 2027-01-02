use crate::atomic::atomic_write;
use crate::session::{Command, DocumentSession};
use hikari_subtitle::{
    AttachedFontSections, AttachmentKind, SharedLine, SubtitleFormat, attachment_bytes,
    attachment_name, attachments, embedding_restricted, names_windows_device,
};
use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{ErrorKind, Read, Write};
use std::path::{Path, PathBuf};

/// Single-file attachment size threshold above which callers warn before embedding (10 MiB).
pub const LARGE_ATTACHMENT_BYTES: u64 = 10 * 1024 * 1024;

/// Combined attachment size threshold above which callers warn before embedding (50 MiB).
pub const LARGE_TOTAL_BYTES: u64 = 50 * 1024 * 1024;

/// Maximum bytes read from a single attachment file on disk.
pub const MAX_ATTACHMENT_BYTES: u64 = 128 * 1024 * 1024;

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

/// The attachments listed in a panel: rows, selection, and action availability.
#[derive(Debug, Clone)]
pub struct AttachmentList {
    sections: Option<AttachedFontSections<SharedLine>>,
    rows: Vec<AttachmentRow>,
    selected: BTreeSet<usize>,
    anchor: Option<usize>,
    can_attach: bool,
}

impl AttachmentList {
    /// Builds a model synchronized with `session`.
    pub fn from_session(session: &DocumentSession) -> Self {
        Self {
            sections: AttachedFontSections::with_graphics(session.parts()),
            rows: attachment_rows(session),
            selected: BTreeSet::new(),
            anchor: None,
            can_attach: can_attach(session),
        }
    }

    /// Refreshes rows and capabilities from `session`. The selection stays on the attachments it was on.
    pub fn sync(&mut self, session: &DocumentSession) {
        self.can_attach = can_attach(session);
        let sections = AttachedFontSections::with_graphics(session.parts());
        if sections == self.sections {
            return;
        }
        self.sections = sections;
        let before = std::mem::replace(&mut self.rows, attachment_rows(session));
        let mut unclaimed: Vec<Option<&AttachmentRow>> = self.rows.iter().map(Some).collect();
        let moved: Vec<Option<usize>> = before
            .iter()
            .map(|row| {
                let now = unclaimed.iter().position(|other| *other == Some(row))?;
                unclaimed[now] = None;
                Some(now)
            })
            .collect();
        self.selected = self.selected.iter().filter_map(|&row| moved[row]).collect();
        self.anchor = self.anchor.and_then(|row| moved[row]);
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

    pub fn select_all(&mut self) {
        self.selected = (0..self.rows.len()).collect();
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

/// Returns size and licence warnings for attaching `fonts` and `graphics` to `session`.
pub fn attachment_warnings(
    session: &DocumentSession,
    fonts: &[AttachmentFile],
    graphics: &[AttachmentFile],
) -> Vec<AttachmentWarning> {
    let attached = attachment_rows(session)
        .into_iter()
        .map(|row| row.size as u64);
    let attached: u64 = attached.sum();
    let font_bytes: u64 = fonts.iter().map(|file| file.bytes.len() as u64).sum();
    let mut warnings = attachment_warnings_for_files(true, attached, fonts);
    warnings.retain(|warning| !matches!(warning, AttachmentWarning::LargeTotal { .. }));
    warnings.extend(attachment_warnings_for_files(
        false,
        attached + font_bytes,
        graphics,
    ));
    warnings
}

/// Attaches `fonts` and `graphics` to `session` in a single undo step.
pub fn attach_loaded_files(
    session: &mut DocumentSession,
    fonts: &[AttachmentFile],
    graphics: &[AttachmentFile],
) -> bool {
    let step_name: &[u8] = match (fonts.is_empty(), graphics.is_empty()) {
        (true, true) => return false,
        (false, true) => b"Attach fonts",
        (true, false) => b"Attach graphics",
        (false, false) => b"Attach files",
    };
    if !can_attach(session) {
        return false;
    }
    let fonts = fonts.iter().map(|file| (AttachmentKind::Font, file));
    let graphics = graphics.iter().map(|file| (AttachmentKind::Graphic, file));
    let mut files = fonts.chain(graphics);
    let command = Command::new(
        step_name,
        session.revision(),
        BTreeSet::new(),
        false,
        |doc| {
            files.all(|(kind, file)| {
                let name = attachment_name(kind, file.name.as_bytes());
                doc.add_attachment(kind, &name, &file.bytes)
            })
        },
    );
    session.run(command).is_ok()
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
    match atomic_write(target, bytes, None) {
        Ok(outcome) if outcome.published() => ExtractOutcome::Written,
        _ => ExtractOutcome::Failed,
    }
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
