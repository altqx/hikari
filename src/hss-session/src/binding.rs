use crate::attachments::{AddedFile, Attachments, MissingFile, NameOnDisk, lost_files};
use crate::change_follow::LeftOut;
use crate::convert::Converted;
use crate::draft::{Draft, DraftBlock};
use crate::file_data::includes_agree;
use crate::follow::follow;
use crate::fs_includes::FsIncludeResolver;
use crate::generated::is_generator;
use crate::info::{InfoPair, reconcile_info};
use crate::karaoke::KaraokeEdits;
use crate::line_kinds::LineKind;
use crate::media::{LocalPath, Media, unheld_sections};
use crate::moved::Moved;
use crate::project::{
    IncludedContent, Origin, OriginKind, Projection, effective_styles, info_pairs, line_data,
    project, shown_style_name, style_records,
};
use crate::reconcile::{
    Slot, StyleNames, apply_line, arrange_line_blocks, is_line_region, kept_line, new_line_block,
    reconcile_data, same_line, same_locked_line, text, unused_id,
};
use crate::save_as::HSS_EXTENSION;
use crate::styles::{lost_styles, reconcile_styles, write_directions};
use crate::tool_info::{NewNote, ToolInfo, reconcile_notes, reconcile_srv3};
use hikari_document::{Loaded, SubtitleDocument};
use hikari_hss::{
    BlockMeta, GroupBlock, HssBlock, HssDiagnostic, HssDocument, HssId, IdError, IncludeError,
    IncludeLimits, IncludeResolver, ReadOnlyReason, ResolvedDocument, StyleBlock, TextDirection,
    encode_block, parse_hss, resolve_includes,
};
use hikari_subtitle::{
    AttachedFile, DocumentParts, GroupMarker, Line, LineId, LockReason, LockedLine, NativeCopy,
    NativeFormat, NativeSource, Record, SavePlace, SectionKind, SharedLine, StyleRecord,
};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Where a `.hss` file's `include:` paths resolve: the file's own path and a reader for its folder.
#[derive(Clone, Copy)]
pub struct IncludeSource<'a> {
    pub root_path: &'a str,
    pub resolver: &'a dyn IncludeResolver,
    /// The bytes aren't those of a file at `root_path`, so its fonts and graphics may not be on disk.
    pub unsaved: bool,
    /// The file's folder, for a later save into another one.
    pub folder: Option<&'a Path>,
}

/// An `include:` entry whose Lines and styles aren't in the Document, and why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IncludeProblem {
    /// As the header has it.
    pub path: String,
    pub error: IncludeError,
}

/// A Document edit that `.hss` can't hold yet; saving refuses rather than dropping it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnsupportedEdit {
    LockedLineEdited { line: LineId, lock: LockReason },
    LockedLineRemoved { line: LineId, lock: LockReason },
    GroupMarkers { line: LineId },
    IncludedLinesMoved,
    IncludedStyleRemoved { name: String },
    LineNotKept { line: LineId },
    StyleNotKept { name: String },
    StyleNamedTwice { name: String },
    StyleOrderNotKept,
    ScriptInfoNotKept { key: String },
    ProjectKeyNotKept { key: String },
    AttachmentsNotKept,
    SectionNotKept { header: String },
    RecordNotKept { text: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HssSaveRefusal {
    ReadOnly(Vec<ReadOnlyReason>),
    Unsupported(Vec<UnsupportedEdit>),
    /// The written file wouldn't open again.
    Unreadable(Vec<HssDiagnostic>),
    IdGeneration(IdError),
}

impl From<IdError> for HssSaveRefusal {
    fn from(error: IdError) -> Self {
        Self::IdGeneration(error)
    }
}

/// A `.hss` file as it was opened, matched to the Document's Lines by [`LineId`].
///
/// It stays as opened for as long as the Document is open, so undo brings back what an edit removed even after a save.
/// Only [`edit_hss`](crate::edit_hss), an edit of karaoke and [`ChangedIncludes`](crate::ChangedIncludes) give the
/// Document a changed one.
#[derive(Debug, Clone)]
pub struct HssBinding {
    pub(crate) hss: Arc<HssDocument>,
    pub(crate) included: Option<Arc<IncludedContent>>,
    opened_origins: Arc<HashMap<LineId, Origin>>,
    pub(crate) karaoke: Arc<KaraokeEdits>,
    pub(crate) left_out: Option<LeftOut>,
    baseline_info: Arc<[InfoPair]>,
    baseline_styles: Arc<[StyleRecord]>,
    baseline_media: Media,
    attachments: Arc<Attachments>,
    include_problems: Vec<IncludeProblem>,
    /// Those of the file itself, then those of its included files.
    diagnostics: Vec<HssDiagnostic>,
    own_diagnostics: usize,
    new_ids: Arc<Mutex<NewIds>>,
    folder: Option<PathBuf>,
    converted: Option<Arc<Converted>>,
    /// The directions chosen since the file was opened, by the shown name of their style.
    pub(crate) directions: HashMap<String, TextDirection>,
}

/// The ids given to what was added since the file was opened, so every save writes the same ones.
#[derive(Debug, Default)]
struct NewIds {
    lines: HashMap<LineId, HssId>,
    notes: HashMap<NewNote, HssId>,
}

/// The bytes to write, the paths they leave out, and the files to write beside them.
#[derive(Debug, Clone)]
pub struct HssSave {
    pub bytes: Vec<u8>,
    pub local_paths: Vec<LocalPath>,
    pub added_files: Vec<AddedFile>,
    pub moved: Option<MovedPaths>,
}

/// What to check after a save into another folder.
#[derive(Debug, Clone)]
pub struct MovedPaths {
    pub includes: Vec<String>,
    /// Paths with no relative way from the new folder, kept as they were.
    pub unreachable: Vec<String>,
}

/// Opens `.hss` bytes as a Document that carries its [`HssBinding`]. Errors in the file open it read-only, as the format says, so this never fails.
pub fn open_hss(bytes: &[u8], includes: Option<IncludeSource<'_>>) -> Loaded {
    let mut parsed = parse_hss(bytes);
    let (included, include_problems) = resolve(&parsed.document, includes.as_ref());
    let projection = project(&parsed.document, included.as_ref());
    let mut document = SubtitleDocument::new(projection.parts);
    let attachments = Attachments::load(
        &mut parsed.document.header,
        includes.as_ref(),
        &mut document,
    );
    let media = Media::of(&document);
    let mut binding = HssBinding::new(
        parsed.document,
        included,
        projection.origins,
        media,
        attachments,
        include_problems,
        parsed.diagnostics,
    );
    binding.folder = includes.and_then(|source| source.folder.map(Path::to_path_buf));
    Loaded {
        document: DocumentParts {
            native: Some(NativeSource::new(binding)),
            ..document.parts().clone()
        },
        diagnostics: Vec::new(),
    }
}

pub(crate) fn resolve(
    doc: &HssDocument,
    includes: Option<&IncludeSource<'_>>,
) -> (Option<IncludedContent>, Vec<IncludeProblem>) {
    if doc.header.includes.is_empty() {
        return (None, Vec::new());
    }
    let resolved = |doc: &HssDocument| match includes {
        Some(source) => resolve_includes(
            doc,
            source.root_path,
            source.resolver,
            IncludeLimits::default(),
        ),
        None => Err(IncludeError::NotFound(String::new())),
    };
    if let Ok(resolved) = resolved(doc) {
        return (Some(IncludedContent::of(doc, resolved)), Vec::new());
    }
    let mut usable = doc.clone();
    usable.header.includes.clear();
    let mut included = None;
    let mut problems = Vec::new();
    for include in &doc.header.includes {
        usable.header.includes.push(include.clone());
        match resolved(&usable) {
            Ok(resolved) => included = Some(IncludedContent::of(doc, resolved)),
            Err(error) => {
                usable.header.includes.pop();
                problems.push(IncludeProblem {
                    path: include.path.clone(),
                    error,
                });
            }
        }
    }
    (included, problems)
}

impl IncludedContent {
    fn of(doc: &HssDocument, resolved: ResolvedDocument) -> Self {
        let own: HashSet<&HssId> = doc.blocks.iter().filter_map(HssBlock::id).collect();
        let files = resolved.files_by_id;
        let blocks = resolved
            .blocks
            .into_iter()
            .filter(|block| {
                is_line_region(block) || is_generator(block) || matches!(block, HssBlock::Group(_))
            })
            .filter_map(|block| {
                let id = block.id()?;
                if own.contains(id) {
                    return None;
                }
                let file = files.get(id)?.clone();
                Some((block, file))
            })
            .collect();
        Self {
            styles: resolved.included_styles,
            style_files: resolved.included_style_files,
            blocks,
            diagnostics: resolved.diagnostics,
        }
    }
}

/// As [`open_hss`], for the bytes of the file at `path`, with includes from inside `project` only.
pub fn open_hss_file(bytes: &[u8], path: &Path, project: Option<&Path>) -> Loaded {
    let root = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    open_hss(
        bytes,
        Some(IncludeSource {
            root_path: &root,
            resolver: &FsIncludeResolver::new(path, project),
            unsaved: false,
            folder: path.parent(),
        }),
    )
}

pub(crate) fn document_info(document: &SubtitleDocument) -> Vec<InfoPair> {
    document
        .parts()
        .sections
        .iter()
        .filter(|section| section.kind == SectionKind::ScriptInfo)
        .flat_map(|section| section.records.iter())
        .filter_map(|record| match record {
            Record::Property(p) => Some((p.key.clone(), p.value.clone())),
            _ => None,
        })
        .collect()
}

pub(crate) fn document_styles(document: &SubtitleDocument) -> Vec<&StyleRecord> {
    document
        .parts()
        .sections
        .iter()
        .filter(|section| matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles))
        .flat_map(|section| section.records.iter())
        .filter_map(|record| match record {
            Record::Style(style) => Some(style.as_ref()),
            _ => None,
        })
        .collect()
}

impl NativeFormat for HssBinding {
    fn extension(&self) -> &'static str {
        HSS_EXTENSION
    }

    fn copy_of(
        &self,
        parts: &DocumentParts<SharedLine>,
        place: SavePlace<'_>,
    ) -> Option<NativeCopy> {
        let document = SubtitleDocument::new(parts.clone());
        let folder = place.file.parent().unwrap_or(Path::new(""));
        let on_disk = |path: &str, bytes: &[u8]| match NameOnDisk::find(&folder.join(path), bytes) {
            NameOnDisk::SameBytes => NameOnDisk::SameBytes,
            _ => NameOnDisk::Free,
        };
        let save = self.encode_at(&document, place, &on_disk).ok()?;
        let files = save.added_files.into_iter();
        Some(NativeCopy {
            bytes: save.bytes,
            files: files.map(|file| (file.path, file.bytes)).collect(),
        })
    }

    fn is_read_only(&self) -> bool {
        self.hss.is_read_only()
    }

    fn lock_of(&self, line: LineId) -> Option<LockReason> {
        self.origin(line).and_then(Self::lock_of_origin)
    }

    fn takes_edits(&self, line: LineId) -> bool {
        self.is_own_karaoke(line)
    }

    fn take_edits(&self, document: &mut SubtitleDocument) {
        self.take_karaoke_edits(document);
    }

    fn kanji_tag_spans(&self, kanji: LineId) -> Vec<usize> {
        self.kanji_spans(kanji)
    }

    fn join_kanji(&self, document: &mut SubtitleDocument, karaoke: LineId, kanji: LineId) -> bool {
        self.take_kanji_line(document, karaoke, kanji)
    }

    fn locked_changes(
        &self,
        before: &SubtitleDocument,
        after: &SubtitleDocument,
    ) -> Vec<LockedLine> {
        let new_includes = HssBinding::of(after).is_some_and(|now| {
            now.hss.header.includes != self.hss.header.includes
                || now.included != self.included
                || now.include_problems != self.include_problems
        });
        let edited = Self::of(after).unwrap_or(self);
        let mut locked: Vec<LockedLine> = after
            .touched()
            .iter()
            .filter_map(|&line| {
                let lock = NativeFormat::lock_of(self, line)?;
                if new_includes && lock == LockReason::Included && includes_agree(after, line) {
                    return None;
                }
                if self.is_own_karaoke(line) {
                    let kept = match (edited.origin(line), after.line(line)) {
                        (Some(origin), Some(now)) => same_locked_line(&origin.shown, now),
                        (origin, now) => origin.is_none() && now.is_none(),
                    };
                    return (!kept).then_some(LockedLine { line, lock });
                }
                let was = before.line(line)?;
                let kept = after.line(line).is_some_and(|now| {
                    let included = lock == LockReason::Included;
                    same_locked_line(was, now)
                        && !(included && was.group_depth() != now.group_depth())
                });
                (!kept).then_some(LockedLine { line, lock })
            })
            .collect();
        if locked.is_empty() && after.reordered() && !new_includes {
            let included = |document: &SubtitleDocument| -> Vec<LineId> {
                let lines = document.lines().map(|line| line.id);
                lines
                    .filter(|&line| NativeFormat::lock_of(self, line) == Some(LockReason::Included))
                    .collect()
            };
            let order = included(before).into_iter().zip(included(after));
            locked.extend(
                order
                    .filter(|(was, now)| was != now)
                    .map(|(_, line)| LockedLine {
                        line,
                        lock: LockReason::Included,
                    }),
            );
        }
        locked
    }

    fn follow(&self, before: &SubtitleDocument, after: &mut SubtitleDocument) -> bool {
        follow(before, after)
    }
}

impl HssBinding {
    fn new(
        hss: HssDocument,
        included: Option<IncludedContent>,
        origins: HashMap<LineId, Origin>,
        baseline_media: Media,
        attachments: Attachments,
        include_problems: Vec<IncludeProblem>,
        mut diagnostics: Vec<HssDiagnostic>,
    ) -> Self {
        let own_diagnostics = diagnostics.len();
        if let Some(included) = &included {
            diagnostics.extend(included.diagnostics.iter().cloned());
        }
        let styles = effective_styles(&hss, included.as_ref());
        Self {
            baseline_info: info_pairs(&hss, &styles).into(),
            baseline_styles: style_records(&styles).into(),
            baseline_media,
            attachments: Arc::new(attachments),
            hss: Arc::new(hss),
            included: included.map(Arc::new),
            opened_origins: Arc::new(origins),
            karaoke: Arc::default(),
            left_out: None,
            include_problems,
            diagnostics,
            own_diagnostics,
            new_ids: Arc::default(),
            folder: None,
            converted: None,
            directions: HashMap::new(),
        }
    }

    /// For the `.ass` at `file`, as `converted` found it.
    pub(crate) fn converted_from(self, file: &Path, converted: Converted) -> Self {
        Self {
            folder: file.parent().map(Path::to_path_buf),
            converted: Some(Arc::new(converted)),
            ..self
        }
    }

    fn unheld(&self, document: &SubtitleDocument) -> Vec<UnsupportedEdit> {
        let mut unheld = unheld_sections(document);
        if let Some(converted) = &self.converted {
            unheld.retain(|problem| !converted.agreed.contains(problem));
        }
        unheld
    }

    fn styles_of<'a>(&self, document: &'a SubtitleDocument) -> Vec<&'a StyleRecord> {
        let styles = document_styles(document);
        match &self.converted {
            Some(converted) => converted.without_hidden(styles),
            None => styles,
        }
    }

    fn leaves_out(&self, file: &AttachedFile) -> bool {
        let unreadable = |converted: &Arc<Converted>| converted.unreadable.contains(file);
        self.converted.as_ref().is_some_and(unreadable)
    }

    /// The script properties and the media as they were when the paths in them started from [`Self::folder`].
    fn as_opened(&self) -> (&[InfoPair], &Media) {
        match &self.converted {
            Some(converted) => (&converted.info, &converted.media),
            None => (&self.baseline_info, &self.baseline_media),
        }
    }

    /// The `.hss` file behind `document`, or `None` for every other format.
    pub fn of(document: &SubtitleDocument) -> Option<&Self> {
        document.parts().native.as_ref()?.get()
    }

    pub fn hss(&self) -> &HssDocument {
        &self.hss
    }

    /// The changes of generated Lines that the last edit which had to leave some out left out.
    pub fn left_out(&self) -> Option<LeftOut> {
        self.left_out
    }

    /// The relative path of the included file `line` came from, or `None` for this file's own Lines.
    pub fn included_file(&self, line: LineId) -> Option<&str> {
        match &self.origin(line)?.kind {
            OriginKind::Included { file, .. } => Some(file.as_str()),
            _ => None,
        }
    }

    pub(crate) fn origin(&self, line: LineId) -> Option<&Origin> {
        match self.karaoke.origins.get(&line) {
            Some(edited) => edited.as_ref(),
            None => self.opened_origins.get(&line),
        }
    }

    pub(crate) fn origins(&self) -> impl Iterator<Item = (LineId, &Origin)> {
        let edits = &self.karaoke.origins;
        let opened = self.opened_origins.iter();
        opened
            .filter(|(line, _)| !edits.contains_key(line))
            .chain(
                edits
                    .iter()
                    .filter_map(|(line, o)| Some((line, o.as_ref()?))),
            )
            .map(|(line, origin)| (*line, origin))
    }

    pub(crate) fn opened_origins_mut(&mut self) -> impl Iterator<Item = &mut Origin> {
        let edited = Arc::make_mut(&mut self.karaoke).origins.values_mut();
        let opened = Arc::make_mut(&mut self.opened_origins).values_mut();
        opened.chain(edited.flatten())
    }

    /// The Lines as the file was opened, before edits of karaoke.
    pub(crate) fn opened_origins(&self) -> &HashMap<LineId, Origin> {
        &self.opened_origins
    }

    pub(crate) fn opened_as(&self, line: LineId) -> Option<&Line> {
        self.opened_origins.get(&line).map(|origin| &*origin.shown)
    }

    pub fn diagnostics(&self) -> &[HssDiagnostic] {
        &self.diagnostics
    }

    /// The included files that couldn't be used. The others' Lines and styles are in the Document.
    pub fn include_problems(&self) -> &[IncludeProblem] {
        &self.include_problems
    }

    /// Itself after a change to its `include:` entries.
    pub(crate) fn with_includes(
        self,
        hss: HssDocument,
        included: Option<IncludedContent>,
        origins: HashMap<LineId, Origin>,
        include_problems: Vec<IncludeProblem>,
    ) -> Self {
        let styles = effective_styles(&hss, included.as_ref());
        let mut diagnostics = self.diagnostics[..self.own_diagnostics].to_vec();
        if let Some(included) = &included {
            diagnostics.extend(included.diagnostics.iter().cloned());
        }
        Self {
            diagnostics,
            baseline_info: info_pairs(&hss, &styles).into(),
            baseline_styles: style_records(&styles).into(),
            hss: Arc::new(hss),
            included: included.map(Arc::new),
            opened_origins: Arc::new(origins),
            include_problems,
            ..self
        }
    }

    /// The fonts and graphics the file names that couldn't be read.
    pub fn missing_files(&self) -> &[MissingFile] {
        &self.attachments.missing
    }

    /// Whether only an included file has the style shown as `name`.
    pub fn is_included_style(&self, name: &[u8]) -> bool {
        let has = |style: &StyleBlock| shown_style_name(&style.name).as_bytes() == name;
        let own = |block: &HssBlock| matches!(block, HssBlock::Style(style) if has(style));
        let included = self.included.as_ref();
        included.is_some_and(|included| included.styles.iter().any(has))
            && !self.hss.blocks.iter().any(own)
    }

    /// The relative path of the included file that provides the style shown as `name`, when it is not overridden in
    /// this file (either as opened or by an unsaved edit in `document`).
    pub fn included_style_file(&self, document: &SubtitleDocument, name: &[u8]) -> Option<&str> {
        let included = self.included.as_ref()?;
        let has = |style: &StyleBlock| shown_style_name(&style.name).as_bytes() == name;
        if self
            .hss
            .blocks
            .iter()
            .any(|block| matches!(block, HssBlock::Style(style) if has(style)))
        {
            return None;
        }
        let block = included.styles.iter().find(|style| has(style))?;
        let file = included.style_files.get(&block.name)?;
        let shown = document_styles(document)
            .into_iter()
            .find(|record| record.name == name)?;
        let baseline = self
            .baseline_styles
            .iter()
            .find(|record| record.name == name)?;
        let shown_name = shown_style_name(&block.name);
        if shown.fields != baseline.fields || self.directions.contains_key(&shown_name) {
            return None;
        }
        Some(file.as_str())
    }

    pub fn read_only(&self) -> &[ReadOnlyReason] {
        &self.hss.read_only
    }

    /// The persistent id of the block `line` shows; karaoke parts share their block's id.
    ///
    /// A Line added since the file was opened gets its id at the first save.
    pub fn hss_id(&self, line: LineId) -> Option<HssId> {
        match self.origin(line) {
            Some(origin) => Some(origin.id.clone()),
            None => self.new_ids().lines.get(&line).cloned(),
        }
    }

    /// As [`hss_id`](Self::hss_id), giving a Line added since the file was opened the id its first save writes.
    pub fn id_for(&self, line: LineId) -> Result<HssId, IdError> {
        if let Some(id) = self.hss_id(line) {
            return Ok(id);
        }
        let mut ids = self.new_ids();
        let id = unused_id(&mut self.ids_in_use(&ids))?;
        ids.lines.insert(line, id.clone());
        Ok(id)
    }

    /// As [`id_for`](Self::id_for) for each of `lines`, and `blocks` more ids that nothing in the file has.
    pub(crate) fn ids_for(
        &self,
        lines: &[LineId],
        blocks: usize,
    ) -> Result<(Vec<HssId>, Vec<HssId>), IdError> {
        let mut ids = self.new_ids();
        let mut used = self.ids_in_use(&ids);
        let mut line_ids = Vec::with_capacity(lines.len());
        for line in lines {
            let known = self.origin(*line).map(|origin| &origin.id);
            let id = match known.or_else(|| ids.lines.get(line)) {
                Some(id) => id.clone(),
                None => {
                    let id = unused_id(&mut used)?;
                    ids.lines.insert(*line, id.clone());
                    id
                }
            };
            line_ids.push(id);
        }
        let blocks = (0..blocks).map(|_| unused_id(&mut used));
        Ok((line_ids, blocks.collect::<Result<_, _>>()?))
    }

    /// Ids for `count` new blocks, which nothing in the file has.
    pub fn ids_for_blocks(&self, count: usize) -> Result<Vec<HssId>, IdError> {
        Ok(self.ids_for(&[], count)?.1)
    }

    /// An id for a new block, which nothing in the file has.
    pub fn id_for_block(&self) -> Result<HssId, IdError> {
        unused_id(&mut self.ids_in_use(&self.new_ids()))
    }

    fn new_ids(&self) -> MutexGuard<'_, NewIds> {
        self.new_ids.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The Lines the blocks with these ids show in, the first one of each block.
    pub(crate) fn lines_of<'a>(&self, ids: HashSet<&'a HssId>) -> HashMap<LineId, &'a HssId> {
        let mut first: HashMap<&'a HssId, LineId> = HashMap::with_capacity(ids.len());
        if !ids.is_empty() {
            for (line, origin) in self.origins() {
                if let Some(&id) = ids.get(&origin.id)
                    && !matches!(origin.kind, OriginKind::KaraokePart(_))
                {
                    let known = first.entry(id).or_insert(line);
                    *known = (*known).min(line);
                }
            }
        }
        let mut lines: HashMap<_, _> = first.into_iter().map(|(id, line)| (line, id)).collect();
        let new = self.new_ids();
        let is_new = |line: &LineId| self.origin(*line).is_none();
        let new = new.lines.iter().filter(|(line, _)| is_new(line));
        lines.extend(new.filter_map(|(line, id)| Some((*line, *ids.get(id)?))));
        lines
    }

    /// The Line of each block in `ids` that has one. Goes over the file once, however many there are.
    pub fn lines_with_ids<'a>(
        &self,
        ids: impl IntoIterator<Item = &'a HssId>,
    ) -> HashMap<&'a HssId, LineId> {
        let lines = self.lines_of(ids.into_iter().collect());
        lines.into_iter().map(|(line, id)| (id, line)).collect()
    }

    /// The Line whose block has `id`.
    pub fn line_with_id(&self, id: &HssId) -> Option<LineId> {
        let held = self.lines_of(HashSet::from([id])).into_keys().next();
        held.or_else(|| self.new_line(id))
    }

    pub(crate) fn lock_of_origin(origin: &Origin) -> Option<LockReason> {
        match origin.kind {
            OriginKind::Own { .. } | OriginKind::Group { .. } => None,
            OriginKind::Karaoke { .. } => Some(LockReason::Karaoke),
            OriginKind::KaraokePart(_) => Some(LockReason::KaraokePart),
            OriginKind::Included { .. } => Some(LockReason::Included),
        }
    }

    /// The file's name of the style that the Document shows as `shown`.
    pub fn stored_style(&self, shown: &str) -> String {
        self.style_names().stored(shown.as_bytes())
    }

    pub(crate) fn style_names(&self) -> StyleNames {
        let included = self.included.iter().flat_map(|included| &included.styles);
        let own = self.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Style(style) => Some(style),
            _ => None,
        });
        StyleNames::of(included.chain(own))
    }

    fn ids_in_use(&self, new: &NewIds) -> HashSet<HssId> {
        let read = self.hss.blocks.iter().filter_map(HssBlock::id);
        let included = self
            .included
            .iter()
            .flat_map(|included| &included.blocks)
            .filter_map(|(block, _)| block.id());
        let shown = self.opened_origins.values().map(|origin| &origin.id);
        let new = new.lines.values().chain(new.notes.values());
        read.chain(included)
            .chain(shown)
            .chain(new)
            .cloned()
            .collect()
    }

    fn ids_of_new_lines(
        &self,
        document: &SubtitleDocument,
    ) -> Result<HashMap<LineId, HssId>, IdError> {
        let lines = document.lines().map(|line| line.id);
        self.new_line_ids(lines.filter(|&line| self.origin(line).is_none()).collect())
    }

    pub(crate) fn new_line_ids(&self, new: Vec<LineId>) -> Result<HashMap<LineId, HssId>, IdError> {
        let mut ids = self.new_ids();
        let mut used = None;
        let mut out = HashMap::with_capacity(new.len());
        for line in new {
            let id = match ids.lines.get(&line) {
                Some(id) => id.clone(),
                None => {
                    let used = used.get_or_insert_with(|| self.ids_in_use(&ids));
                    let id = unused_id(used)?;
                    ids.lines.insert(line, id.clone());
                    id
                }
            };
            out.insert(line, id);
        }
        Ok(out)
    }

    fn id_of_new_note(&self, note: NewNote) -> Result<HssId, IdError> {
        let mut ids = self.new_ids();
        if let Some(id) = ids.notes.get(&note) {
            return Ok(id.clone());
        }
        let id = unused_id(&mut self.ids_in_use(&ids))?;
        ids.notes.insert(note, id.clone());
        Ok(id)
    }

    /// The Line added since the file was opened that got `id`.
    pub(crate) fn new_line(&self, id: &HssId) -> Option<LineId> {
        let ids = self.new_ids();
        let mut lines = ids.lines.iter();
        lines.find(|(_, held)| *held == id).map(|(line, _)| *line)
    }

    fn removed_lines(&self, document: &SubtitleDocument) -> Vec<(LineId, &Origin)> {
        let kept: HashSet<LineId> = document.lines().map(|line| line.id).collect();
        let mut removed: Vec<_> = self
            .origins()
            .filter(|(line, _)| !kept.contains(line))
            .collect();
        removed.sort_by_key(|(line, _)| *line);
        removed
    }

    /// Lays out again only the blocks `document` changed; an unchanged Document gives the bytes that were read.
    pub fn encode(&self, document: &SubtitleDocument) -> Result<HssSave, HssSaveRefusal> {
        self.encode_at(document, SavePlace::default(), &|_, _| NameOnDisk::Free)
    }

    /// As [`encode`](Self::encode), with paths that lead on from `place`, and added files named apart from what
    /// `on_disk` finds at a path. The last name tried is given even when it is taken too, so check again before writing.
    pub fn encode_at(
        &self,
        document: &SubtitleDocument,
        place: SavePlace<'_>,
        on_disk: &dyn Fn(&str, &[u8]) -> NameOnDisk,
    ) -> Result<HssSave, HssSaveRefusal> {
        if self.hss.is_read_only() {
            return Err(HssSaveRefusal::ReadOnly(self.hss.read_only.clone()));
        }
        let mut hss = Draft::of(&self.hss);
        let new_line_ids = self.ids_of_new_lines(document)?;
        let mut problems = Vec::new();
        let mut order = Vec::new();
        let mut unread = UnreadLines::default();
        let included_styles = self.included.as_ref().map_or(&[][..], |i| &i.styles);
        let names = self.style_names();
        let mut moved_lines = HashMap::new();
        let data_before = line_data(self.hss.blocks.iter());
        let mut data = data_before.clone();
        let mut known_lines = 0;
        let mut open_groups: Vec<Option<HssId>> = Vec::new();
        let mut named_groups = Vec::new();
        let mut new_groups = Vec::new();
        let mut karaoke_group = None;

        for shared in document.lines() {
            let line: &Line = shared;
            let origin = self.origin(line.id);
            let names_group = line.group == GroupMarker::Description;
            open_groups.resize(line.group_depth(), None);
            let group = open_groups.last().cloned().flatten();
            let orphan = group.is_none() && !open_groups.is_empty();
            let was_group = |origin: &Origin| {
                matches!(
                    origin.kind,
                    OriginKind::Group { .. }
                        | OriginKind::Included {
                            shows: LineKind::Group,
                            ..
                        }
                )
            };
            if orphan || origin.is_some_and(|origin| was_group(origin) != names_group) {
                problems.push(UnsupportedEdit::GroupMarkers { line: line.id });
            }
            let Some(origin) = origin else {
                let id = new_line_ids[&line.id].clone();
                unread.changed.insert(id.clone(), line.id);
                if names_group {
                    let block = GroupBlock {
                        id: id.clone(),
                        name: group_name(line),
                        parent: group,
                        meta: BlockMeta::edited_default(),
                    };
                    unread.groups.push((line.id, block.clone()));
                    new_groups.push(HssBlock::Group(block).into());
                    named_groups.push(id.clone());
                    open_groups.push(Some(id));
                } else {
                    unread.own.push((line, group.clone()));
                    let block = new_line_block(id, group, line, &names, &mut data);
                    order.push(Slot::New(block.into()));
                }
                continue;
            };
            known_lines += 1;
            let shown = &*origin.shown;
            let locked = Self::lock_of_origin(origin).is_some();
            let same = if locked { same_locked_line } else { same_line };
            let unchanged = Arc::ptr_eq(shared.as_arc(), &origin.shown) || same(shown, line);
            let line = if locked && unchanged { shown } else { line };
            let regrouped = group != origin.group;
            match origin.kind {
                OriginKind::Group { block: at } => {
                    if (regrouped || line.text != shown.text)
                        && let HssBlock::Group(read) = &self.hss.blocks[at]
                    {
                        let mut block = read.clone();
                        block.name = group_name(line);
                        block.parent = group;
                        block.meta.edited = true;
                        unread.groups.push((line.id, block.clone()));
                        unread.changed.insert(origin.id.clone(), line.id);
                        hss.blocks[at] = HssBlock::Group(block).into();
                    }
                    named_groups.push(origin.id.clone());
                    open_groups.push(Some(origin.id.clone()));
                    continue;
                }
                OriginKind::Own { block: at } => {
                    if (regrouped || !unchanged)
                        && let HssBlock::Line(read) = &self.hss.blocks[at]
                    {
                        if shown.style != line.style {
                            moved_lines.insert(text(&line.style), text(&shown.style));
                        }
                        let mut block = read.clone();
                        apply_line(&mut block, shown, line, &names, &mut data);
                        if regrouped {
                            block.group.clone_from(&group);
                        }
                        hss.blocks[at] = block.into();
                        unread.own.push((line, group));
                        unread.changed.insert(origin.id.clone(), line.id);
                    }
                    order.push(Slot::Existing(at));
                }
                OriginKind::Karaoke { block: at } => {
                    let edited = self.karaoke.blocks.get(&origin.id);
                    if (regrouped || edited.is_some())
                        && let Some(read) = self.karaoke_block(line.id)
                    {
                        if let Some(opened) = self.opened_as(line.id)
                            && opened.style != line.style
                        {
                            moved_lines.insert(text(&line.style), text(&opened.style));
                        }
                        let mut block = read.clone();
                        block.group.clone_from(&group);
                        block.meta.edited = true;
                        let block = HssBlock::Karaoke(block).into();
                        match at {
                            Some(at) => hss.blocks[at] = block,
                            None => order.push(Slot::New(block)),
                        }
                        unread.changed.insert(origin.id.clone(), line.id);
                    }
                    order.extend(at.map(Slot::Existing));
                    karaoke_group.clone_from(&group);
                    unread.own.push((line, group));
                }
                OriginKind::KaraokePart(_) => {
                    if group != karaoke_group {
                        problems.push(UnsupportedEdit::GroupMarkers { line: line.id });
                    }
                    unread.own.push((line, group));
                }
                OriginKind::Included { shows, .. } => {
                    if regrouped {
                        problems.push(UnsupportedEdit::GroupMarkers { line: line.id });
                    }
                    if shows == LineKind::Group {
                        open_groups.push(Some(origin.id.clone()));
                    } else {
                        unread.included.push((line, group));
                    }
                }
            }
            if !unchanged && let Some(lock) = Self::lock_of_origin(origin) {
                problems.push(UnsupportedEdit::LockedLineEdited {
                    line: line.id,
                    lock,
                });
            }
        }
        for line in self.karaoke.origins.keys() {
            if let Some(opened) = self.opened_origins.get(line)
                && matches!(opened.kind, OriginKind::Own { .. })
            {
                data.insert(opened.id.clone(), Vec::new());
            }
        }
        let mut removed_groups = Vec::new();
        if known_lines < self.origins().count() {
            for (line, origin) in self.removed_lines(document) {
                match (Self::lock_of_origin(origin), &origin.kind) {
                    (Some(lock), _) => {
                        problems.push(UnsupportedEdit::LockedLineRemoved { line, lock });
                    }
                    (None, OriginKind::Group { .. }) => {
                        if !named_groups.contains(&origin.id) {
                            removed_groups.push(&origin.id);
                        }
                    }
                    (None, _) => {
                        data.insert(origin.id.clone(), Vec::new());
                    }
                }
            }
        }

        hss.blocks = arrange_line_blocks(hss.blocks, order);
        if !removed_groups.is_empty() {
            hss.blocks.retain(
                |block| !matches!(&**block, HssBlock::Group(g) if removed_groups.contains(&&g.id)),
            );
        }
        hss.insert_in_order(new_groups);
        let styles = self.styles_of(document);
        let renames = reconcile_styles(
            &mut hss,
            &styles,
            &self.baseline_styles,
            included_styles,
            &moved_lines,
            &mut problems,
        );
        write_directions(
            &mut hss,
            &styles,
            &self.directions,
            &renames,
            included_styles,
        );
        reconcile_data(&mut hss, &data_before, data);
        let target = place.file.parent();
        let mut moved = self
            .folder
            .as_deref()
            .zip(target)
            .and_then(|(opened, target)| Moved::between(opened, target));
        let mut info = document_info(document);
        if let Some(moved) = &mut moved {
            moved.fix_info(&mut info, self.as_opened().0);
        }
        let tools = ToolInfo::of(
            &info,
            styles.iter().copied(),
            &self.baseline_styles,
            &renames,
        );
        if *info != *self.baseline_info {
            reconcile_info(&mut hss, &tools.other);
            reconcile_notes(&mut hss, tools.notes.clone(), |note| {
                self.id_of_new_note(note)
            })?;
        }
        reconcile_srv3(&mut hss, &tools.srv3);
        let mut media = Media::of(document);
        if let Some(moved) = &mut moved {
            moved.fix_media(&mut media, self.as_opened().1, place.placed_media);
            moved.fix_file(&mut hss, |path| self.attachments.holds(path));
        }
        let (media, local_paths) = media.split_local();
        media.apply(&self.baseline_media, &mut hss.header);
        let added_files = self.attachments.reconcile(
            &mut hss,
            document,
            &|file| self.leaves_out(file),
            moved.is_some(),
            on_disk,
        );
        problems.extend(self.unheld(document));
        if !problems.is_empty() {
            return Err(HssSaveRefusal::Unsupported(problems));
        }

        let read = parse_hss(&hss.encode_unread());
        if read.document.is_read_only() {
            let unreadable = unreadable_edits(&hss, &unread.changed);
            return Err(if unreadable.is_empty() {
                HssSaveRefusal::Unreadable(read.diagnostics)
            } else {
                HssSaveRefusal::Unsupported(unreadable)
            });
        }
        let Projection { parts, origins } = project(&read.document, self.included.as_deref());
        problems.extend(lost_files(&hss.header, &read.document.header));
        let read_blocks = read.document.blocks;
        let read = SubtitleDocument::new(parts);
        let read_media = Media::of(&read);
        let read_styles: Vec<StyleRecord> = document_styles(&read).into_iter().cloned().collect();
        problems.extend(unread.lost(&read, &origins, &read_blocks));
        problems.extend(lost_styles(&styles, &read_styles));
        let read_tools = ToolInfo::of(
            &document_info(&read),
            read_styles.iter(),
            &[],
            &HashMap::new(),
        );
        problems.extend(tools.lost(&read_tools));
        problems.extend(media.lost(&read_media));
        if !problems.is_empty() {
            return Err(HssSaveRefusal::Unsupported(problems));
        }

        Ok(HssSave {
            bytes: hss.encode(),
            local_paths,
            added_files,
            moved: moved.map(|moved| MovedPaths {
                includes: hss.header.includes.iter().map(|i| i.path.clone()).collect(),
                unreachable: moved.unreachable(),
            }),
        })
    }
}

/// The changed Lines and styles that don't read back as one block of their own.
fn unreadable_edits(hss: &Draft, changed: &HashMap<HssId, LineId>) -> Vec<UnsupportedEdit> {
    let reads_back = |block: &HssBlock| {
        let mut file = b"HikariSub Source 1\n\n".to_vec();
        file.extend(encode_block(block));
        let read = parse_hss(&file).document;
        !read.is_read_only() && read.blocks.len() == 1
    };
    hss.blocks
        .iter()
        .filter(|block| matches!(block, DraftBlock::Changed(_)) && !reads_back(block))
        .filter_map(|block| match &**block {
            HssBlock::Line(line) => changed
                .get(&line.id)
                .map(|line| UnsupportedEdit::LineNotKept { line: *line }),
            HssBlock::Karaoke(karaoke) => changed
                .get(&karaoke.id)
                .map(|line| UnsupportedEdit::LineNotKept { line: *line }),
            HssBlock::Group(group) => changed
                .get(&group.id)
                .map(|line| UnsupportedEdit::LineNotKept { line: *line }),
            HssBlock::Style(style) => Some(UnsupportedEdit::StyleNotKept {
                name: style.name.clone(),
            }),
            _ => None,
        })
        .collect()
}

fn group_name(line: &Line) -> String {
    text(&line.text).trim().to_owned()
}

/// The Lines of a Document that don't simply keep the bytes they were read from, in Document order.
#[derive(Default)]
struct UnreadLines<'a> {
    /// With the innermost group each is in.
    own: Vec<(&'a Line, Option<HssId>)>,
    included: Vec<(&'a Line, Option<HssId>)>,
    /// The new and changed groups, with the Line that names each.
    groups: Vec<(LineId, GroupBlock)>,
    changed: HashMap<HssId, LineId>,
}

impl UnreadLines<'_> {
    /// Those that `read` doesn't show the same way, in the same order.
    fn lost(
        &self,
        read: &SubtitleDocument,
        origins: &HashMap<LineId, Origin>,
        read_blocks: &[HssBlock],
    ) -> Vec<UnsupportedEdit> {
        let mut included = Vec::new();
        let mut own = Vec::new();
        for line in read.lines() {
            let line: &Line = line;
            match origins.get(&line.id) {
                Some(origin)
                    if matches!(
                        origin.kind,
                        OriginKind::Group { .. }
                            | OriginKind::Included {
                                shows: LineKind::Group,
                                ..
                            }
                    ) => {}
                Some(origin) if matches!(origin.kind, OriginKind::Included { .. }) => {
                    included.push((line, origin.group.as_ref()));
                }
                origin => own.push((line, origin.and_then(|origin| origin.group.as_ref()))),
            }
        }
        let mut lost: Vec<UnsupportedEdit> = self
            .own
            .iter()
            .enumerate()
            .filter(|(i, (line, group))| {
                !own.get(*i)
                    .is_some_and(|(read, held)| kept_line(line, read) && group.as_ref() == *held)
            })
            .map(|(_, (line, _))| UnsupportedEdit::LineNotKept { line: line.id })
            .collect();
        let held = |group: &GroupBlock| {
            read_blocks.iter().any(|block| {
                matches!(block, HssBlock::Group(read)
                    if read.id == group.id && read.name == group.name && read.parent == group.parent)
            })
        };
        lost.extend(
            self.groups
                .iter()
                .filter(|(_, group)| !held(group))
                .map(|(line, _)| UnsupportedEdit::LineNotKept { line: *line }),
        );
        let in_place = self.included.len() == included.len()
            && self
                .included
                .iter()
                .zip(&included)
                .all(|((line, group), (read, held))| {
                    kept_line(line, read) && group.as_ref() == *held
                });
        if !in_place {
            lost.push(UnsupportedEdit::IncludedLinesMoved);
        }
        lost
    }
}
