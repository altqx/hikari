use crate::fs_includes::FsIncludeResolver;
use crate::info::{InfoPair, lost_info, reconcile_info};
use crate::media::{LocalPath, Media, unheld_sections};
use crate::project::{
    IncludedContent, Origin, Projection, effective_styles, info_pairs, karaoke_lines, line_data,
    project, projected_line, style_records,
};
use crate::reconcile::{
    Slot, StyleNames, apply_line, arrange_line_blocks, is_line_region, kept_line, new_line_block,
    reconcile_data, same_line, text, unused_id,
};
use crate::rows::LockReason;
use crate::save_as::HSS_EXTENSION;
use crate::styles::{lost_styles, reconcile_styles};
use hikari_document::{ImportHookFn, Loaded, SubtitleDocument};
use hikari_hss::{
    HssBlock, HssDiagnostic, HssDocument, HssId, IdError, IncludeError, IncludeLimits,
    IncludeResolver, ReadOnlyReason, encode_block, encode_hss, parse_hss, resolve_includes,
};
use hikari_subtitle::{
    DocumentParts, Line, LineId, NativeSource, Record, SectionKind, StyleRecord,
};
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

/// Where a `.hss` file's `include:` paths resolve: the file's own path and a reader for its folder.
#[derive(Clone, Copy)]
pub struct IncludeSource<'a> {
    pub root_path: &'a str,
    pub resolver: &'a dyn IncludeResolver,
}

/// Why a file's included Lines aren't in the Document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncludeProblem {
    NoResolver,
    Failed(IncludeError),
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
#[derive(Debug)]
pub struct HssBinding {
    pub(crate) hss: HssDocument,
    pub(crate) included: Option<IncludedContent>,
    pub(crate) origins: HashMap<LineId, Origin>,
    baseline_info: Vec<InfoPair>,
    baseline_styles: Vec<StyleRecord>,
    baseline_media: Media,
    include_problem: Option<IncludeProblem>,
    diagnostics: Vec<HssDiagnostic>,
    ids_of_new_lines: Mutex<HashMap<LineId, HssId>>,
}

/// The bytes to write, and the paths they leave out.
#[derive(Debug, Clone)]
pub struct HssSave {
    pub bytes: Vec<u8>,
    pub local_paths: Vec<LocalPath>,
}

/// Opens `.hss` bytes as a Document that carries its [`HssBinding`]. Errors in the file open it read-only, as the format says, so this never fails.
pub fn open_hss(bytes: &[u8], includes: Option<IncludeSource<'_>>) -> Loaded {
    let parsed = parse_hss(bytes);
    let (included, include_problem) = resolve(&parsed.document, includes);
    let projection = project(&parsed.document, included.as_ref());
    let media = Media::of(&SubtitleDocument::new(projection.parts.clone()));
    let binding = HssBinding::new(
        parsed.document,
        included,
        projection.origins,
        media,
        include_problem,
        parsed.diagnostics,
    );
    Loaded {
        document: DocumentParts {
            native: Some(NativeSource::new(binding)),
            ..projection.parts
        },
        diagnostics: Vec::new(),
    }
}

fn resolve(
    doc: &HssDocument,
    includes: Option<IncludeSource<'_>>,
) -> (Option<IncludedContent>, Option<IncludeProblem>) {
    if doc.header.includes.is_empty() {
        return (None, None);
    }
    let Some(source) = includes else {
        return (None, Some(IncludeProblem::NoResolver));
    };
    let resolved = match resolve_includes(
        doc,
        source.root_path,
        source.resolver,
        IncludeLimits::default(),
    ) {
        Ok(resolved) => resolved,
        Err(error) => return (None, Some(IncludeProblem::Failed(error))),
    };
    let own: HashSet<&HssId> = doc.blocks.iter().filter_map(HssBlock::id).collect();
    let files = resolved.files_by_id;
    let blocks = resolved
        .blocks
        .into_iter()
        .filter(is_line_region)
        .filter_map(|block| {
            let id = block.id()?;
            if own.contains(id) {
                return None;
            }
            let file = files.get(id)?.clone();
            Some((block, file))
        })
        .collect();
    (
        Some(IncludedContent {
            styles: resolved.included_styles,
            blocks,
            diagnostics: resolved.diagnostics,
        }),
        None,
    )
}

/// A loader hook that opens `path` as `.hss`, with includes from inside `project` only.
pub fn hss_import_hook(path: &Path, project: Option<&Path>) -> ImportHookFn {
    let resolver = FsIncludeResolver::new(path, project);
    let root = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    Arc::new(move |bytes: &[u8], ext: &str| {
        if !ext.eq_ignore_ascii_case(HSS_EXTENSION) {
            return None;
        }
        Some(Ok(open_hss(
            bytes,
            Some(IncludeSource {
                root_path: &root,
                resolver: &resolver,
            }),
        )))
    })
}

fn document_info(document: &SubtitleDocument) -> Vec<InfoPair> {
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

fn document_styles(document: &SubtitleDocument) -> Vec<&StyleRecord> {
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

impl HssBinding {
    fn new(
        hss: HssDocument,
        included: Option<IncludedContent>,
        origins: HashMap<LineId, Origin>,
        baseline_media: Media,
        include_problem: Option<IncludeProblem>,
        mut diagnostics: Vec<HssDiagnostic>,
    ) -> Self {
        if let Some(included) = &included {
            diagnostics.extend(included.diagnostics.iter().cloned());
        }
        Self {
            baseline_info: info_pairs(&hss),
            baseline_styles: style_records(&effective_styles(&hss, included.as_ref())),
            baseline_media,
            hss,
            included,
            origins,
            include_problem,
            diagnostics,
            ids_of_new_lines: Mutex::default(),
        }
    }

    /// The `.hss` file behind `document`, or `None` for every other format.
    pub fn of(document: &SubtitleDocument) -> Option<&Self> {
        document.parts().native.as_ref()?.get()
    }

    pub fn hss(&self) -> &HssDocument {
        &self.hss
    }

    pub fn diagnostics(&self) -> &[HssDiagnostic] {
        &self.diagnostics
    }

    pub fn include_problem(&self) -> Option<&IncludeProblem> {
        self.include_problem.as_ref()
    }

    pub fn read_only(&self) -> &[ReadOnlyReason] {
        &self.hss.read_only
    }

    /// The persistent id of the block `line` shows; karaoke parts share their block's id.
    ///
    /// A Line added since the file was opened gets its id at the first save.
    pub fn hss_id(&self, line: LineId) -> Option<HssId> {
        match self.origins.get(&line) {
            Some(origin) => Some(origin.id().clone()),
            None => self.new_line_ids().get(&line).cloned(),
        }
    }

    fn new_line_ids(&self) -> MutexGuard<'_, HashMap<LineId, HssId>> {
        self.ids_of_new_lines
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn line_of(&self, id: &HssId) -> Option<LineId> {
        self.origins
            .iter()
            .filter(|(_, origin)| {
                matches!(origin, Origin::Own(o) | Origin::Karaoke(o) if o == id)
                    || matches!(origin, Origin::Included { id: o, .. } if o == id)
            })
            .map(|(line, _)| *line)
            .min()
    }

    pub(crate) fn lock_of(origin: &Origin) -> Option<LockReason> {
        match origin {
            Origin::Own(_) => None,
            Origin::Karaoke(_) => Some(LockReason::Karaoke),
            Origin::KaraokePart(..) => Some(LockReason::KaraokePart),
            Origin::Included { .. } => Some(LockReason::Included),
        }
    }

    fn locked_line_unchanged(
        &self,
        index: &HashMap<HssId, usize>,
        origin: &Origin,
        line: &Line,
    ) -> bool {
        let karaoke = |id: &HssId| {
            index.get(id).and_then(|&b| match &self.hss.blocks[b] {
                HssBlock::Karaoke(kara) => Some(karaoke_lines(kara)),
                _ => None,
            })
        };
        match origin {
            Origin::Own(_) => true,
            Origin::Karaoke(id) => karaoke(id)
                .and_then(|lines| lines.into_iter().find(|(_, part)| part.is_none()))
                .is_some_and(|(expected, _)| same_line(&expected, line)),
            Origin::KaraokePart(id, wanted) => karaoke(id)
                .and_then(|lines| lines.into_iter().find(|(_, part)| *part == Some(*wanted)))
                .is_some_and(|(expected, _)| same_line(&expected, line)),
            Origin::Included { baseline, .. } => same_line(baseline, line),
        }
    }

    /// Lays out again only the blocks `document` changed; an unchanged Document gives the bytes that were read.
    pub fn encode(&self, document: &SubtitleDocument) -> Result<HssSave, HssSaveRefusal> {
        if self.hss.is_read_only() {
            return Err(HssSaveRefusal::ReadOnly(self.hss.read_only.clone()));
        }
        let mut hss = self.hss.clone();
        let index = hss.id_index();
        let mut used: HashSet<HssId> = index.keys().cloned().collect();
        used.extend(self.origins.values().map(|o| o.id().clone()));
        let mut new_line_ids = self.new_line_ids();
        used.extend(new_line_ids.values().cloned());
        let mut problems = Vec::new();
        let mut order = Vec::new();
        let mut origins = HashMap::with_capacity(self.origins.len());
        let included_styles = self.included.as_ref().map_or(&[][..], |i| &i.styles);
        let names = StyleNames::of(included_styles.iter().chain(
            self.hss.blocks.iter().filter_map(|b| match b {
                HssBlock::Style(style) => Some(style),
                _ => None,
            }),
        ));
        let mut moved_lines = HashMap::new();
        let data_before = line_data(&self.hss);
        let mut data = data_before.clone();

        for line in document.lines() {
            let line: &Line = line;
            match self.origins.get(&line.id) {
                Some(Origin::Own(id)) => {
                    let Some(&at) = index.get(id) else { continue };
                    if let HssBlock::Line(block) = &mut hss.blocks[at] {
                        let shown = projected_line(block, &data);
                        if !same_line(&shown, line) {
                            if shown.style != line.style {
                                moved_lines.insert(text(&line.style), text(&shown.style));
                            }
                            apply_line(block, line, &names, &mut data, &mut problems);
                        }
                    }
                    order.push(Slot::Existing(at));
                    origins.insert(line.id, Origin::Own(id.clone()));
                }
                Some(origin) => {
                    if !self.locked_line_unchanged(&index, origin, line)
                        && let Some(lock) = Self::lock_of(origin)
                    {
                        problems.push(UnsupportedEdit::LockedLineEdited {
                            line: line.id,
                            lock,
                        });
                    }
                    if let Origin::Karaoke(id) = origin
                        && let Some(&at) = index.get(id)
                    {
                        order.push(Slot::Existing(at));
                    }
                    origins.insert(line.id, origin.clone());
                }
                None => {
                    let id = match new_line_ids.entry(line.id) {
                        Entry::Occupied(known) => known.get().clone(),
                        Entry::Vacant(new) => new.insert(unused_id(&mut used)?).clone(),
                    };
                    order.push(Slot::New(Box::new(new_line_block(
                        id.clone(),
                        line,
                        &names,
                        &mut data,
                        &mut problems,
                    ))));
                    origins.insert(line.id, Origin::Own(id));
                }
            }
        }
        let mut removed_locked: Vec<UnsupportedEdit> = self
            .origins
            .iter()
            .filter(|(line, _)| !origins.contains_key(line))
            .filter_map(|(line, origin)| {
                Self::lock_of(origin)
                    .map(|lock| UnsupportedEdit::LockedLineRemoved { line: *line, lock })
            })
            .collect();
        removed_locked.sort_by_key(|edit| match edit {
            UnsupportedEdit::LockedLineRemoved { line, .. } => *line,
            _ => LineId(0),
        });
        problems.extend(removed_locked);

        hss.blocks = arrange_line_blocks(hss.blocks, order);
        let styles = document_styles(document);
        reconcile_styles(
            &mut hss,
            &styles,
            &self.baseline_styles,
            included_styles,
            &moved_lines,
            &mut problems,
        );
        for (line, origin) in &self.origins {
            if matches!(origin, Origin::Own(_)) && !origins.contains_key(line) {
                data.insert(origin.id().clone(), Vec::new());
            }
        }
        reconcile_data(&mut hss, &data_before, data);
        let info = document_info(document);
        if info != self.baseline_info {
            reconcile_info(&mut hss, &info);
        }
        let (media, local_paths) = Media::of(document).split_local();
        media.apply(&self.baseline_media, &mut hss.header);
        problems.extend(unheld_sections(document));
        if !problems.is_empty() {
            return Err(HssSaveRefusal::Unsupported(problems));
        }

        let bytes = encode_hss(&hss);
        let reparsed = parse_hss(&bytes);
        if reparsed.document.is_read_only() {
            let unreadable = unreadable_edits(&hss, &origins);
            return Err(if unreadable.is_empty() {
                HssSaveRefusal::Unreadable(reparsed.diagnostics)
            } else {
                HssSaveRefusal::Unsupported(unreadable)
            });
        }
        let Projection {
            parts,
            origins: read_origins,
        } = project(&reparsed.document, self.included.as_ref());
        let read = SubtitleDocument::new(parts);
        let read_media = Media::of(&read);
        let read_styles: Vec<StyleRecord> = document_styles(&read).into_iter().cloned().collect();
        problems.extend(lost_lines(document, &origins, &read, &read_origins));
        problems.extend(lost_styles(&styles, &read_styles));
        problems.extend(lost_info(&info, &document_info(&read)));
        problems.extend(media.lost(&read_media));
        if !problems.is_empty() {
            return Err(HssSaveRefusal::Unsupported(problems));
        }

        Ok(HssSave { bytes, local_paths })
    }
}

/// The changed Lines and styles that don't read back as one block of their own.
fn unreadable_edits(hss: &HssDocument, origins: &HashMap<LineId, Origin>) -> Vec<UnsupportedEdit> {
    let reads_back = |block: &HssBlock| {
        let mut file = b"HikariSub Source 1\n\n".to_vec();
        file.extend(encode_block(block));
        let read = parse_hss(&file).document;
        !read.is_read_only() && read.blocks.len() == 1
    };
    hss.blocks
        .iter()
        .filter(|block| block.meta().is_some_and(|m| m.edited) && !reads_back(block))
        .filter_map(|block| match block {
            HssBlock::Line(line) => origins
                .iter()
                .find(|(_, origin)| origin.id() == &line.id)
                .map(|(id, _)| UnsupportedEdit::LineNotKept { line: *id }),
            HssBlock::Style(style) => Some(UnsupportedEdit::StyleNotKept {
                name: style.name.clone(),
            }),
            _ => None,
        })
        .collect()
}

/// The Lines of `document` that a file read back as `read` doesn't show the same way, in the same order.
fn lost_lines(
    document: &SubtitleDocument,
    origins: &HashMap<LineId, Origin>,
    read: &SubtitleDocument,
    read_origins: &HashMap<LineId, Origin>,
) -> Vec<UnsupportedEdit> {
    fn split<'a>(
        document: &'a SubtitleDocument,
        origins: &HashMap<LineId, Origin>,
    ) -> (Vec<&'a Line>, Vec<&'a Line>) {
        document
            .lines()
            .map(|line| -> &Line { line })
            .partition(|line| matches!(origins.get(&line.id), Some(Origin::Included { .. })))
    }
    let (included, own) = split(document, origins);
    let (read_included, read_own) = split(read, read_origins);
    let mut lost: Vec<UnsupportedEdit> = own
        .iter()
        .enumerate()
        .filter(|(i, line)| !read_own.get(*i).is_some_and(|r| kept_line(line, r)))
        .map(|(_, line)| UnsupportedEdit::LineNotKept { line: line.id })
        .collect();
    let in_place = included.len() == read_included.len()
        && included
            .iter()
            .zip(&read_included)
            .all(|(a, b)| kept_line(a, b));
    if !in_place {
        lost.push(UnsupportedEdit::IncludedLinesMoved);
    }
    lost
}
