use std::collections::BTreeMap;
use std::path::{Component, Path};
use std::sync::{Arc, Mutex};

use hikari_ass::lyrics_import::{
    LyricsOptions, LyricsProblem, LyricsProblemKind, lyrics_encrypted, lyrics_format_of,
    read_lyrics,
};
use hikari_ass::{
    Loaded, SaveOptions, encode_subtitle, load_ass, load_subtitle, with_generator_comment,
};
use hikari_subtitle::{
    Document, SharedLine, StyleSlot, StyleValues, SubtitleFormat, style_raw_fields,
};

use crate::session::{DEFAULT_ASS_SCRIPT, DocumentSession, SubtitleDocument};
use crate::state::{
    ContentId, DocumentId, PermitId, SaveRefusal, SaveStatus, Selection, WriteOutcome,
};
use crate::store::{ACTIVE_LINE_KEY, GENERATOR_URL};
use crate::write_coordinator::{
    DestinationKey, FilePort, PermitRefusal, WriteCoordinator, WriteResult,
};

pub const HIKARI_LAYOUT_KEY: &[u8] = b"Layout";

const PROJECT_GARBAGE_ORDER: [&[u8]; 14] = [
    b"Automation Scripts",
    b"Export Filters",
    b"Export Encoding",
    b"Last Style Storage",
    b"Audio File",
    b"Video File",
    b"Timecodes File",
    b"Keyframes File",
    b"Video AR Mode",
    b"Video AR Value",
    b"Video Zoom Percent",
    b"Scroll Position",
    b"Active Line",
    b"Video Position",
];

/// Synchronous read failure reported by a [`FileReadPort`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadError {
    NotFound,
    AccessDenied,
    Failed,
}

/// Reads an entire file synchronously for [`DocumentFiles`] staging and external-change checks.
pub trait FileReadPort {
    fn read(&self, destination: &DestinationKey) -> Result<Vec<u8>, ReadError>;
}

/// Failure reason for staging or activating a document open or reload.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    NotFound,
    AccessDenied,
    ReadFailed,
    InvalidFormat,
    MalformedLyrics,
    MalformedSrv3,
    UnknownDocument,
    StaleTarget,
    NotInEncoding,
}

/// Detailed failure produced while staging an open or reload.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageFailure {
    pub reason: OpenError,
    pub lyrics: Option<LyricsProblem>,
    pub detail: Option<String>,
}

impl StageFailure {
    pub const fn new(reason: OpenError) -> Self {
        Self {
            reason,
            lyrics: None,
            detail: None,
        }
    }

    pub fn with_detail(reason: OpenError, detail: impl Into<String>) -> Self {
        Self {
            reason,
            lyrics: None,
            detail: Some(detail.into()),
        }
    }

    pub const fn with_lyrics(problem: LyricsProblem) -> Self {
        Self {
            reason: OpenError::MalformedLyrics,
            lyrics: Some(problem),
            detail: None,
        }
    }
}

/// A prepared open or reload ready to publish once via [`DocumentFiles::activate`].
#[derive(Debug, Clone)]
pub struct DocumentStagedOpen {
    pub destination: DestinationKey,
    pub loaded: Loaded,
    pub replaces: Option<DocumentId>,
    pub expected_generation: u64,
    pub expected_revision: u64,
    pub imported: bool,
    pub file_bytes: Option<Vec<u8>>,
    pub converted: bool,
}

/// How a deferred save encoder produces bytes for a permit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DeferredSave {
    Immediate(Option<Vec<u8>>),
    Pending,
}

/// Prepared save snapshot and encoded bytes bound to one revision and generation.
#[derive(Debug, Clone)]
pub struct DocumentSavePlan {
    pub document: DocumentId,
    pub generation: u64,
    pub revision: u64,
    pub content: ContentId,
    pub destination: DestinationKey,
    pub bytes: Vec<u8>,
    pub save_as: bool,
    pub active_line: Option<Vec<u8>>,
    pub layout: Option<Vec<u8>>,
    pub deferred: Option<DeferredSave>,
}

/// One `[Aegisub Project Garbage]` key update (`None` removes the key).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectGarbageEdit {
    pub key: Vec<u8>,
    pub value: Option<Vec<u8>>,
}

/// The keys `edits` change.
pub fn edited_keys(edits: &[ProjectGarbageEdit]) -> Vec<Vec<u8>> {
    edits.iter().map(|edit| edit.key.clone()).collect()
}

/// `QDir(folder).relativeFilePath(file)`: `None` when no relative path exists (another drive).
pub fn relative_file_path(folder: &Path, file: &Path) -> Option<String> {
    let folder = clean_components(folder);
    let file = clean_components(file);
    let root_len = |parts: &[Component<'_>]| {
        parts
            .iter()
            .take_while(|c| matches!(c, Component::Prefix(_) | Component::RootDir))
            .count()
    };
    let (folder_root, file_root) = (root_len(&folder), root_len(&file));
    if folder_root == 0
        || folder[..folder_root].len() != file[..file_root].len()
        || !folder[..folder_root]
            .iter()
            .zip(&file[..file_root])
            .all(|(a, b)| same_component(a, b))
    {
        return None;
    }
    let common = folder[folder_root..]
        .iter()
        .zip(&file[file_root..])
        .take_while(|(a, b)| same_component(a, b))
        .count();
    let ups = folder.len() - folder_root - common;
    let mut parts: Vec<String> = vec!["..".to_owned(); ups];
    parts.extend(
        file[file_root + common..]
            .iter()
            .map(|c| c.as_os_str().to_string_lossy().into_owned()),
    );
    Some(parts.join("/"))
}

/// `QDir::cleanPath`'s components: `.` dropped and `..` folded into its parent.
fn clean_components(path: &Path) -> Vec<Component<'_>> {
    let mut parts: Vec<Component<'_>> = Vec::new();
    for part in path.components() {
        match part {
            Component::CurDir => {}
            Component::ParentDir if matches!(parts.last(), Some(Component::Normal(_))) => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    parts
}

fn same_component(a: &Component<'_>, b: &Component<'_>) -> bool {
    if cfg!(windows) {
        a.as_os_str().eq_ignore_ascii_case(b.as_os_str())
    } else {
        a == b
    }
}

/// Styles and catalog name applied when creating a new untitled ASS document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NewFileStyles {
    pub catalog: Vec<u8>,
    pub styles: Vec<StyleValues>,
}

/// Formats a decimal using Aegisub's fixed six-fraction-digit representation.
pub fn aegisub_decimal(value: f64) -> Vec<u8> {
    format!("{value:.6}").into_bytes()
}

/// Applies `edits` to `saved` in Aegisub 3.2's canonical key order; a `None` value removes the key.
pub fn apply_project_garbage_edits(
    saved: &mut SubtitleDocument,
    mut edits: Vec<ProjectGarbageEdit>,
) {
    edits.sort_by_key(|edit| {
        PROJECT_GARBAGE_ORDER
            .iter()
            .position(|&k| k == edit.key.as_slice())
            .unwrap_or(PROJECT_GARBAGE_ORDER.len())
    });
    for edit in edits {
        match edit.value {
            Some(value) => {
                saved.set_project_garbage(&edit.key, value);
            }
            None => {
                saved.remove_project_garbage(&edit.key);
            }
        }
    }
}

/// Returns the `[Aegisub Project Garbage]` aspect-ratio edits for `shown` versus the video's `own` ratio.
pub fn aspect_garbage(shown: f64, own: f64) -> Vec<ProjectGarbageEdit> {
    if !shown.is_finite() || shown <= 0.0 || (shown - own).abs() < 1e-4 {
        vec![
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: None,
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: None,
            },
        ]
    } else {
        vec![
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: Some(b"4".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: Some(aegisub_decimal(shown)),
            },
        ]
    }
}

/// Computes the 0-based active line row to persist for an ASS session.
pub fn active_line_to_save(session: &DocumentSession) -> Option<Vec<u8>> {
    if session.parts().format != SubtitleFormat::Ass {
        return None;
    }
    let row = session
        .selection()
        .active
        .and_then(|id| session.document().row(id))
        .unwrap_or(0);
    Some(row.to_string().into_bytes())
}

/// Sets `Active Line` in `[Script Info]` when `row` is present.
pub fn with_active_line(mut document: SubtitleDocument, row: Option<&[u8]>) -> SubtitleDocument {
    if let Some(row) = row {
        document.set_script_info(ACTIVE_LINE_KEY, row.to_vec());
    }
    document
}

/// Amends `Active Line` in both `[Script Info]` and `[Aegisub Project Garbage]` without dirtying history.
pub fn amend_active_line(session: &mut DocumentSession, row: &[u8]) {
    session.amend_script_info(ACTIVE_LINE_KEY, row.to_vec());
    session.amend_project_garbage(ACTIVE_LINE_KEY, row.to_vec());
}

/// Selects the row an ASS file's saved `Active Line` names (Project Garbage first, then Script Info), else the first
/// line.
pub fn select_saved_active_line(session: &mut DocumentSession) {
    let document = session.document();
    let saved = (document.parts().format == SubtitleFormat::Ass)
        .then(|| {
            document
                .project_garbage(ACTIVE_LINE_KEY)
                .or_else(|| document.script_info(ACTIVE_LINE_KEY).map(<[u8]>::to_vec))
        })
        .flatten()
        .and_then(|value| usize::try_from(leading_int(&value)).ok())
        .filter(|&row| row > 0);
    let line = saved
        .and_then(|row| document.lines().nth(row))
        .or_else(|| document.lines().next())
        .map(|line| line.id);
    if let Some(line) = line {
        session.set_selection(Selection::single(line));
    }
}

// MUST KILL: C atoi, as qt-final read saved view values.
fn leading_int(value: &[u8]) -> i64 {
    let value = value.trim_ascii_start();
    let (sign, digits) = match value.first() {
        Some(b'-') => (-1, &value[1..]),
        Some(b'+') => (1, &value[1..]),
        _ => (1, value),
    };
    digits
        .iter()
        .take_while(|c| c.is_ascii_digit())
        .fold(0i64, |n, &c| {
            n.saturating_mul(10).saturating_add(i64::from(c - b'0'))
        })
        * sign
}

type ToUtf8<'a> = &'a dyn Fn(&[u8]) -> Option<Vec<u8>>;
type SavedOverCallback = Box<dyn FnMut(&DestinationKey, Vec<u8>)>;
type NewFileStylesSource = Box<dyn FnMut() -> Option<NewFileStyles>>;
type LayoutSource = Box<dyn FnMut(DocumentId) -> Option<Vec<u8>>>;
type ProjectGarbageSource = Box<dyn FnMut(DocumentId, &DestinationKey) -> Vec<ProjectGarbageEdit>>;
type BeforeSaveCallback = Box<dyn FnMut(DocumentId)>;
type DeferredEncoder = Box<dyn FnMut(DocumentId, &DestinationKey) -> Option<DeferredSave>>;
type WriteObserver = Box<dyn FnMut(&WriteResult)>;
type LyricsDecoder = Box<dyn Fn(&[u8]) -> Option<Vec<u8>>>;
type ImportHook = Box<dyn Fn(&[u8], &str) -> Option<Result<Loaded, StageFailure>>>;

struct Entry {
    session: DocumentSession,
    destination: DestinationKey,
    known_bytes: Vec<u8>,
    generation: u64,
    last_save: Option<SaveStatus>,
}

struct Pending {
    document: DocumentId,
    generation: u64,
    content: ContentId,
    destination: DestinationKey,
    bytes: Vec<u8>,
    save_as: bool,
    active_line: Option<Vec<u8>>,
    layout: Option<Vec<u8>>,
    previous: Option<Vec<u8>>,
}

/// Coordinates staged opens, reloads, external-change checks, deferred plugin saves, and ASS metadata writes.
pub struct DocumentFiles<R: FileReadPort, P: FilePort> {
    reader: R,
    writes: WriteCoordinator<P, Box<dyn FnMut(WriteResult)>>,
    pending_results: Arc<Mutex<Vec<WriteResult>>>,
    documents: BTreeMap<DocumentId, Entry>,
    pending: BTreeMap<PermitId, Pending>,
    next_document: u64,
    save_options: SaveOptions,
    generator_version: Vec<u8>,
    saved_over: Option<SavedOverCallback>,
    new_file_styles: Option<NewFileStylesSource>,
    layout_source: Option<LayoutSource>,
    project_garbage_source: Option<ProjectGarbageSource>,
    before_save: Option<BeforeSaveCallback>,
    deferred_encoder: Option<DeferredEncoder>,
    write_observer: Option<WriteObserver>,
    lyrics_decoder: Option<LyricsDecoder>,
    import_hook: Option<ImportHook>,
}

impl<R: FileReadPort, P: FilePort> DocumentFiles<R, P> {
    pub fn new(reader: R, port: P) -> Self {
        let pending_results = Arc::new(Mutex::new(Vec::new()));
        let queue = Arc::clone(&pending_results);
        let writes = WriteCoordinator::new(
            port,
            Box::new(move |result: WriteResult| {
                if let Ok(mut results) = queue.lock() {
                    results.push(result);
                }
            }) as Box<dyn FnMut(WriteResult)>,
        );
        Self {
            reader,
            writes,
            pending_results,
            documents: BTreeMap::new(),
            pending: BTreeMap::new(),
            next_document: 1,
            save_options: SaveOptions::default(),
            generator_version: Vec::new(),
            saved_over: None,
            new_file_styles: None,
            layout_source: None,
            project_garbage_source: None,
            before_save: None,
            deferred_encoder: None,
            write_observer: None,
            lyrics_decoder: None,
            import_hook: None,
        }
    }

    pub fn reader(&self) -> &R {
        &self.reader
    }

    pub fn reader_mut(&mut self) -> &mut R {
        &mut self.reader
    }

    pub fn port(&self) -> &P {
        self.writes.port()
    }

    pub fn port_mut(&mut self) -> &mut P {
        self.writes.port_mut()
    }

    pub fn association(&self, document: DocumentId) -> Option<&DestinationKey> {
        self.writes.association(document)
    }

    pub fn set_save_options(&mut self, options: SaveOptions) {
        self.save_options = options;
    }

    pub fn save_options(&self) -> SaveOptions {
        self.save_options
    }

    pub fn set_generator_version(&mut self, version: impl Into<Vec<u8>>) {
        self.generator_version = version.into();
    }

    pub fn set_saved_over(&mut self, callback: impl FnMut(&DestinationKey, Vec<u8>) + 'static) {
        self.saved_over = Some(Box::new(callback));
    }

    pub fn set_new_file_styles(&mut self, source: impl FnMut() -> Option<NewFileStyles> + 'static) {
        self.new_file_styles = Some(Box::new(source));
    }

    pub fn set_layout_source(
        &mut self,
        source: impl FnMut(DocumentId) -> Option<Vec<u8>> + 'static,
    ) {
        self.layout_source = Some(Box::new(source));
    }

    /// Returns the `[Hikari]` layout value to embed when saving `saved`, or `None` for non-ASS documents.
    pub fn layout_to_save(
        &mut self,
        document: DocumentId,
        saved: &SubtitleDocument,
    ) -> Option<Vec<u8>> {
        if saved.parts().format != SubtitleFormat::Ass {
            return None;
        }
        self.layout_source
            .as_mut()
            .and_then(|source| source(document))
            .filter(|bytes| !bytes.is_empty())
    }

    pub fn set_project_garbage_source(
        &mut self,
        source: impl FnMut(DocumentId, &DestinationKey) -> Vec<ProjectGarbageEdit> + 'static,
    ) {
        self.project_garbage_source = Some(Box::new(source));
    }

    pub fn set_before_save(&mut self, callback: impl FnMut(DocumentId) + 'static) {
        self.before_save = Some(Box::new(callback));
    }

    pub fn set_deferred_encoder(
        &mut self,
        encoder: impl FnMut(DocumentId, &DestinationKey) -> Option<DeferredSave> + 'static,
    ) {
        self.deferred_encoder = Some(Box::new(encoder));
    }

    pub fn set_write_observer(&mut self, observer: impl FnMut(&WriteResult) + 'static) {
        self.write_observer = Some(Box::new(observer));
    }

    /// Registers a decoder that converts raw lyrics bytes to UTF-8 before parsing.
    pub fn set_lyrics_decoder(&mut self, decoder: impl Fn(&[u8]) -> Option<Vec<u8>> + 'static) {
        self.lyrics_decoder = Some(Box::new(decoder));
    }

    /// Registers an optional importer (such as SRV3) invoked during staging for matching extensions.
    pub fn set_import_hook(
        &mut self,
        hook: impl Fn(&[u8], &str) -> Option<Result<Loaded, StageFailure>> + 'static,
    ) {
        self.import_hook = Some(Box::new(hook));
    }

    /// Stages opening `destination` without touching existing open documents.
    pub fn stage_open(
        &self,
        destination: &DestinationKey,
    ) -> Result<DocumentStagedOpen, StageFailure> {
        self.stage(destination, None)
    }

    /// Stages reloading `document` from its associated destination, optionally converting bytes to UTF-8 first.
    pub fn stage_reload(
        &self,
        document: DocumentId,
        to_utf8: Option<ToUtf8<'_>>,
    ) -> Result<DocumentStagedOpen, StageFailure> {
        let entry = self
            .documents
            .get(&document)
            .ok_or_else(|| StageFailure::new(OpenError::UnknownDocument))?;
        let mut staged = self.stage(&entry.destination, to_utf8)?;
        staged.replaces = Some(document);
        staged.expected_generation = entry.generation;
        staged.expected_revision = entry.session.revision();
        Ok(staged)
    }

    /// Publishes a staged open as a new document or as a replacement if the target is still unchanged.
    pub fn activate(&mut self, staged: DocumentStagedOpen) -> Result<DocumentId, OpenError> {
        let bytes = staged
            .file_bytes
            .unwrap_or_else(|| staged.loaded.document.source.to_vec());
        if let Some(target_id) = staged.replaces {
            let entry = self
                .documents
                .get_mut(&target_id)
                .ok_or(OpenError::UnknownDocument)?;
            if entry.generation != staged.expected_generation
                || entry.session.revision() != staged.expected_revision
            {
                return Err(OpenError::StaleTarget);
            }
            let mut session = DocumentSession::from_loaded(staged.loaded);
            if staged.converted {
                session.mark_unsaved();
            } else {
                let content = session.content_id();
                session.mark_saved(content);
            }
            entry.session = session;
            entry.known_bytes = bytes;
            entry.generation += 1;
            entry.last_save = None;
            return Ok(target_id);
        }
        if staged.imported {
            return Ok(self.create_unsaved(Document::new(staged.loaded.document)));
        }
        let id = self.take_document_id();
        let mut session = DocumentSession::from_loaded(staged.loaded);
        let content = session.content_id();
        session.mark_saved(content);
        let destination = staged.destination.clone();
        self.documents.insert(
            id,
            Entry {
                session,
                destination: destination.clone(),
                known_bytes: bytes,
                generation: 1,
                last_save: None,
            },
        );
        self.writes.associate(id, destination);
        Ok(id)
    }

    /// Creates a new untitled ASS document using configured new-file styles, marked saved and new.
    pub fn create_new(&mut self) -> DocumentId {
        let id = self.take_document_id();
        let mut document = Document::new(load_ass(DEFAULT_ASS_SCRIPT).document);
        if let Some(ref mut source) = self.new_file_styles
            && let Some(styles) = source()
            && !styles.styles.is_empty()
        {
            apply_new_file_styles(&mut document, &styles);
        }
        let mut session = DocumentSession::new(document, false);
        let content = session.content_id();
        session.mark_saved(content);
        session.mark_new_document();
        let first = session.document().lines().next().map(|l| l.id);
        if let Some(first) = first {
            session.set_selection(Selection::single(first));
        }
        self.documents.insert(
            id,
            Entry {
                session,
                destination: DestinationKey::default(),
                known_bytes: Vec::new(),
                generation: 1,
                last_save: None,
            },
        );
        id
    }

    /// Creates a new untitled document holding `document` marked with unsaved work.
    pub fn create_unsaved(&mut self, document: SubtitleDocument) -> DocumentId {
        let id = self.take_document_id();
        let mut session = DocumentSession::new(document, false);
        session.mark_unsaved();
        self.documents.insert(
            id,
            Entry {
                session,
                destination: DestinationKey::default(),
                known_bytes: Vec::new(),
                generation: 1,
                last_save: None,
            },
        );
        id
    }

    pub fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.documents.get(&document).map(|e| &e.session)
    }

    pub fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.documents.get_mut(&document).map(|e| &mut e.session)
    }

    pub fn destination(&self, document: DocumentId) -> Option<&DestinationKey> {
        self.documents.get(&document).map(|e| &e.destination)
    }

    pub fn generation(&self, document: DocumentId) -> u64 {
        self.documents.get(&document).map_or(0, |e| e.generation)
    }

    pub fn last_save(&self, document: DocumentId) -> Option<SaveStatus> {
        self.documents.get(&document).and_then(|e| e.last_save)
    }

    pub fn close(&mut self, document: DocumentId) -> bool {
        if self.documents.remove(&document).is_none() {
            return false;
        }
        self.writes.dissociate(document);
        true
    }

    /// Commits pending draft edits and encodes a save plan bound to the current generation and revision.
    pub fn prepare_save(
        &mut self,
        document: DocumentId,
        save_as: Option<DestinationKey>,
    ) -> Result<DocumentSavePlan, SaveRefusal> {
        if let Some(ref mut before) = self.before_save {
            before(document);
        }
        let (generation, destination, is_save_as, snapshot, active_line) = {
            let entry = self
                .documents
                .get_mut(&document)
                .ok_or(SaveRefusal::UnknownDocument)?;
            let is_save_as = save_as.as_ref().is_some_and(|d| d != &entry.destination);
            let destination = save_as.unwrap_or_else(|| entry.destination.clone());
            if destination.0.is_empty() {
                return Err(SaveRefusal::NoDestination);
            }
            let snapshot = entry
                .session
                .prepare_save()
                .map_err(|_| SaveRefusal::InvalidDraft)?;
            let active_line = active_line_to_save(&entry.session);
            (
                entry.generation,
                destination,
                is_save_as,
                snapshot,
                active_line,
            )
        };

        let mut saved = with_active_line(Document::new(snapshot.parts), active_line.as_deref());
        let layout = self.layout_to_save(document, &saved);
        if let Some(ref layout_bytes) = layout {
            saved.set_hikari_property(HIKARI_LAYOUT_KEY, layout_bytes.clone());
        }
        self.apply_project_garbage(document, &destination, &mut saved, active_line.as_deref());

        let deferred = self
            .deferred_encoder
            .as_mut()
            .and_then(|encoder| encoder(document, &destination));
        let mut bytes = Vec::new();
        if deferred.is_none() {
            bytes = encode_subtitle(saved.parts(), self.save_options);
            if !self.generator_version.is_empty() && saved.parts().format == SubtitleFormat::Ass {
                let mut generator = Vec::with_capacity(
                    b"Script generated by HikariSub v".len() + self.generator_version.len(),
                );
                generator.extend_from_slice(b"Script generated by HikariSub v");
                generator.extend_from_slice(&self.generator_version);
                bytes = with_generator_comment(bytes, &generator, GENERATOR_URL);
            }
        }
        let has_deferred = deferred.is_some();
        Ok(DocumentSavePlan {
            document,
            generation,
            revision: snapshot.revision,
            content: snapshot.content,
            destination,
            bytes,
            save_as: is_save_as,
            active_line: (!has_deferred).then_some(active_line).flatten(),
            layout: (!has_deferred).then_some(layout).flatten(),
            deferred,
        })
    }

    /// Starts writing a prepared plan after checking staleness, external changes, and destination permits.
    pub fn start_save(
        &mut self,
        plan: DocumentSavePlan,
        overwrite_external_change: bool,
    ) -> Result<PermitId, SaveRefusal> {
        let known_bytes = {
            let entry = self
                .documents
                .get(&plan.document)
                .ok_or(SaveRefusal::UnknownDocument)?;
            if entry.generation != plan.generation || entry.session.revision() != plan.revision {
                return Err(SaveRefusal::StalePlan);
            }
            entry.known_bytes.clone()
        };
        let current = self.reader.read(&plan.destination).ok();
        if !plan.save_as
            && !overwrite_external_change
            && current.as_deref() != Some(known_bytes.as_slice())
        {
            return Err(SaveRefusal::ExternalChange);
        }
        let permit = self
            .writes
            .request_permit(plan.document, plan.destination.clone(), plan.revision)
            .map_err(|err| match err {
                PermitRefusal::DestinationOwnedByOtherDocument => {
                    SaveRefusal::DestinationOwnedByOtherDocument
                }
                PermitRefusal::WriteInProgress => SaveRefusal::WriteInProgress,
            })?;
        self.pending.insert(
            permit,
            Pending {
                document: plan.document,
                generation: plan.generation,
                content: plan.content,
                destination: plan.destination,
                bytes: plan.bytes.clone(),
                save_as: plan.save_as,
                active_line: plan.active_line,
                layout: plan.layout,
                previous: current,
            },
        );
        if let Some(entry) = self.documents.get_mut(&plan.document) {
            entry.last_save = Some(SaveStatus {
                permit,
                outcome: None,
            });
        }
        if let Some(deferred) = plan.deferred {
            if let DeferredSave::Immediate(bytes) = deferred {
                self.deliver_deferred_bytes(permit, bytes);
            }
            return Ok(permit);
        }
        if self.writes.write(permit, plan.bytes).is_err() {
            self.writes.revoke(permit);
            self.pending.remove(&permit);
            if let Some(entry) = self.documents.get_mut(&plan.document) {
                entry.last_save = None;
            }
            return Err(SaveRefusal::WriteInProgress);
        }
        Ok(permit)
    }

    /// Delivers deferred plugin bytes for `permit`, or abandons the permit as failed when `bytes` is `None`.
    pub fn deliver_deferred_bytes(&mut self, permit: PermitId, bytes: Option<Vec<u8>>) {
        let Some(pending) = self.pending.get_mut(&permit) else {
            return;
        };
        if let Some(data) = bytes {
            pending.bytes = data.clone();
            if self.writes.write(permit, data).is_ok() {
                return;
            }
        }
        self.writes.abandon(permit);
        self.drain_write_results();
    }

    /// Reports terminal write completion for `permit` and updates document state.
    pub fn complete_write(&mut self, permit: PermitId, outcome: WriteOutcome) {
        self.writes.complete(permit, outcome);
        self.drain_write_results();
    }

    /// Accepts the current on-disk bytes as the baseline for `document`.
    pub fn accept_external_change(&mut self, document: DocumentId) -> bool {
        let Some(destination) = self
            .documents
            .get(&document)
            .filter(|e| !e.destination.0.is_empty())
            .map(|e| e.destination.clone())
        else {
            return false;
        };
        let Ok(current) = self.reader.read(&destination) else {
            return false;
        };
        if let Some(entry) = self.documents.get_mut(&document) {
            entry.known_bytes = current;
            true
        } else {
            false
        }
    }

    /// Applies project garbage edits and `active_line` to an ASS document in Aegisub 3.2's canonical key order.
    pub fn apply_project_garbage(
        &mut self,
        document: DocumentId,
        destination: &DestinationKey,
        saved: &mut SubtitleDocument,
        active_line: Option<&[u8]>,
    ) {
        if saved.parts().format != SubtitleFormat::Ass {
            return;
        }
        let mut edits = self
            .project_garbage_source
            .as_mut()
            .map(|source| source(document, destination))
            .unwrap_or_default();
        if let Some(row) = active_line {
            edits.push(ProjectGarbageEdit {
                key: ACTIVE_LINE_KEY.to_vec(),
                value: Some(row.to_vec()),
            });
        }
        apply_project_garbage_edits(saved, edits);
    }

    fn stage(
        &self,
        destination: &DestinationKey,
        to_utf8: Option<ToUtf8<'_>>,
    ) -> Result<DocumentStagedOpen, StageFailure> {
        let bytes = self
            .reader
            .read(destination)
            .map_err(|err| StageFailure::new(open_error(err)))?;
        let extension = extension_of(&destination.0);
        if let Some(convert) = to_utf8 {
            let text =
                convert(&bytes).ok_or_else(|| StageFailure::new(OpenError::NotInEncoding))?;
            let loaded = load_subtitle(&text, &extension)
                .ok_or_else(|| StageFailure::new(OpenError::InvalidFormat))?;
            return Ok(DocumentStagedOpen {
                destination: destination.clone(),
                loaded,
                replaces: None,
                expected_generation: 0,
                expected_revision: 0,
                imported: false,
                file_bytes: Some(bytes),
                converted: true,
            });
        }
        if let Some(format) = lyrics_format_of(&extension) {
            if lyrics_encrypted(&bytes, format) {
                return Err(StageFailure::with_lyrics(LyricsProblem::new(
                    LyricsProblemKind::Encrypted,
                    0,
                    [],
                )));
            }
            let text = if let Some(ref decoder) = self.lyrics_decoder {
                decoder(&bytes).ok_or_else(|| {
                    StageFailure::with_lyrics(LyricsProblem::new(LyricsProblemKind::NotUtf8, 0, []))
                })?
            } else {
                bytes
            };
            let imported = read_lyrics(&text, format, LyricsOptions::default())
                .map_err(StageFailure::with_lyrics)?;
            return Ok(DocumentStagedOpen {
                destination: destination.clone(),
                loaded: imported.load,
                replaces: None,
                expected_generation: 0,
                expected_revision: 0,
                imported: true,
                file_bytes: None,
                converted: false,
            });
        }
        if let Some(ref hook) = self.import_hook
            && let Some(outcome) = hook(&bytes, &extension)
        {
            let loaded = outcome?;
            return Ok(DocumentStagedOpen {
                destination: destination.clone(),
                loaded,
                replaces: None,
                expected_generation: 0,
                expected_revision: 0,
                imported: true,
                file_bytes: None,
                converted: false,
            });
        }
        let loaded = load_subtitle(&bytes, &extension)
            .ok_or_else(|| StageFailure::new(OpenError::InvalidFormat))?;
        Ok(DocumentStagedOpen {
            destination: destination.clone(),
            loaded,
            replaces: None,
            expected_generation: 0,
            expected_revision: 0,
            imported: false,
            file_bytes: None,
            converted: false,
        })
    }

    fn drain_write_results(&mut self) {
        let drained: Vec<WriteResult> = match self.pending_results.lock() {
            Ok(mut results) => std::mem::take(&mut *results),
            Err(_) => return,
        };
        for result in drained {
            if let Some(ref mut observer) = self.write_observer {
                observer(&result);
            }
            self.on_write_result(result);
        }
    }

    fn on_write_result(&mut self, result: WriteResult) {
        let Some(pending) = self.pending.remove(&result.permit) else {
            return;
        };
        let published = result.outcome.published();
        if published
            && let Some(ref mut saved_over) = self.saved_over
            && let Some(previous) = pending.previous
            && previous != pending.bytes
        {
            saved_over(&pending.destination, previous);
        }
        let Some(entry) = self.documents.get_mut(&pending.document) else {
            return;
        };
        if entry.generation != pending.generation {
            return;
        }
        if let Some(ref mut last_save) = entry.last_save
            && last_save.permit == result.permit
        {
            last_save.outcome = Some(result.outcome);
        }
        if !published {
            return;
        }
        entry.session.mark_saved(pending.content);
        if let Some(row) = pending.active_line {
            amend_active_line(&mut entry.session, &row);
        }
        if let Some(layout) = pending.layout {
            entry
                .session
                .amend_hikari_property(HIKARI_LAYOUT_KEY, layout);
        }
        entry.known_bytes = pending.bytes;
        if pending.save_as {
            entry.destination = pending.destination.clone();
            self.writes.associate(pending.document, pending.destination);
        }
    }

    fn take_document_id(&mut self) -> DocumentId {
        let id = DocumentId(self.next_document);
        self.next_document += 1;
        id
    }
}

fn extension_of(path: &str) -> String {
    let slash = path.rfind('/');
    let Some(dot) = path.rfind('.') else {
        return String::new();
    };
    if slash.is_some_and(|s| dot < s) {
        return String::new();
    }
    path[dot + 1..].to_ascii_lowercase()
}

const fn open_error(err: ReadError) -> OpenError {
    match err {
        ReadError::NotFound => OpenError::NotFound,
        ReadError::AccessDenied => OpenError::AccessDenied,
        ReadError::Failed => OpenError::ReadFailed,
    }
}

fn apply_new_file_styles(document: &mut SubtitleDocument, styles: &NewFileStyles) {
    let slots: Vec<StyleSlot> = styles
        .styles
        .iter()
        .map(|style| StyleSlot {
            from: None,
            fields: Some(style_raw_fields(style)),
        })
        .collect();
    document.rearrange_styles(&slots);
    document.set_script_info(b"Last Style Storage", styles.catalog.clone());
    if !styles.styles.iter().any(|s| s.name == b"Default") {
        let first_name = styles.styles[0].name.clone();
        document.update_lines(|line| {
            let mut next = (**line).clone();
            next.style = first_name.clone();
            Some(SharedLine::new(next))
        });
    }
}
