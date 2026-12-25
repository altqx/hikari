use crate::diagnostics::{HssDiagnostic, HssDiagnosticKind, HssPosition, HssSeverity};
use crate::id::HssId;
use crate::model::{
    HssBlock, HssDocument, MuxAttachmentBlock, MuxBlock, MuxTrackBlock, StyleBlock,
};
use crate::parser::{ParseLimits, parse_hss_with_limits};
use hikari_subtitle::DocumentTime;
use std::collections::HashMap;
use std::fmt;

pub const MAX_INCLUDE_DEPTH: usize = 16;
pub const MAX_INCLUDED_FILES: usize = 256;
pub const MAX_TOTAL_INCLUDED_BYTES: usize = 256 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncludeLimits {
    pub max_depth: usize,
    pub max_files: usize,
    pub max_total_bytes: usize,
    pub parse: ParseLimits,
}

impl Default for IncludeLimits {
    fn default() -> Self {
        Self {
            max_depth: MAX_INCLUDE_DEPTH,
            max_files: MAX_INCLUDED_FILES,
            max_total_bytes: MAX_TOTAL_INCLUDED_BYTES,
            parse: ParseLimits::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IncludeError {
    AbsolutePathNotAllowed(String),
    OutsideProject(String),
    InvalidPath(String),
    NotFound(String),
    Io(String),
    Cycle(Vec<String>),
    DepthLimitExceeded {
        limit: usize,
        path: String,
    },
    FileLimitExceeded {
        limit: usize,
    },
    ByteLimitExceeded {
        limit: usize,
    },
    UnreadableInclude {
        path: String,
        /// The file's first error.
        pos: HssPosition,
    },
    DuplicateId {
        id: HssId,
        first_file: String,
        second_file: String,
    },
}

impl fmt::Display for IncludeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::AbsolutePathNotAllowed(p) => write!(f, "absolute include path not allowed: {p}"),
            Self::OutsideProject(p) => write!(f, "included file is outside the project: {p}"),
            Self::InvalidPath(p) => write!(f, "invalid include path: {p}"),
            Self::NotFound(p) => write!(f, "included file not found: {p}"),
            Self::Io(msg) => write!(f, "include I/O error: {msg}"),
            Self::Cycle(chain) => write!(f, "include cycle: {}", chain.join(" -> ")),
            Self::DepthLimitExceeded { limit, path } => {
                write!(f, "include depth limit ({limit}) exceeded at {path}")
            }
            Self::FileLimitExceeded { limit } => {
                write!(f, "included file count limit ({limit}) exceeded")
            }
            Self::ByteLimitExceeded { limit } => {
                write!(f, "total included bytes limit ({limit}) exceeded")
            }
            Self::UnreadableInclude { path, .. } => {
                write!(f, "included file is read-only or invalid: {path}")
            }
            Self::DuplicateId {
                id,
                first_file,
                second_file,
            } => write!(f, "duplicate id {id} across {first_file} and {second_file}"),
        }
    }
}

impl std::error::Error for IncludeError {}

/// Pure L0 loader for `include:` directives.
///
/// Implementations must reject absolute paths and `..` traversals outside the project root.
pub trait IncludeResolver: Send + Sync {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError>;
}

/// Merged view of a root `.hss` file and all transitively included files.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedDocument {
    pub styles: Vec<StyleBlock>,
    /// The included files' styles, before the root file's own override them.
    pub included_styles: Vec<StyleBlock>,
    /// The relative path of the included file that provided each included style, by raw style name.
    pub included_style_files: HashMap<String, String>,
    pub blocks: Vec<HssBlock>,
    pub mux: Option<MuxBlock>,
    pub mux_tracks: Vec<MuxTrackBlock>,
    pub mux_attachments: Vec<MuxAttachmentBlock>,
    pub diagnostics: Vec<HssDiagnostic>,
    /// The file each id-bearing block came from, as a path relative to the root file's folder.
    pub files_by_id: HashMap<HssId, String>,
}

/// Resolves all `include:` directives in `doc` according to `docs/formats/hss.md#includes`.
pub fn resolve_includes(
    doc: &HssDocument,
    root_path: &str,
    resolver: &dyn IncludeResolver,
    limits: IncludeLimits,
) -> Result<ResolvedDocument, IncludeError> {
    let mut state = ResolverState {
        root_playres: doc.header.playres,
        limits,
        files_loaded: 0,
        bytes_loaded: 0,
        seen_ids: HashMap::new(),
        styles: Vec::new(),
        style_positions: HashMap::new(),
        style_files: HashMap::new(),
        blocks: Vec::new(),
        mux: None,
        mux_tracks: Vec::new(),
        mux_attachments: Vec::new(),
        mux_track_positions: HashMap::new(),
        diagnostics: Vec::new(),
    };

    let mut stack = vec![root_path.to_owned()];
    state.process_includes(
        doc,
        root_path,
        DocumentTime::from_microseconds(0),
        resolver,
        &mut stack,
    )?;
    let included_styles = state.styles.clone();
    let included_style_files = state.style_files.clone();
    state.merge_document_blocks(doc, root_path, DocumentTime::from_microseconds(0), false)?;

    Ok(ResolvedDocument {
        styles: state.styles,
        included_styles,
        included_style_files,
        blocks: state.blocks,
        mux: state.mux,
        mux_tracks: state.mux_tracks,
        mux_attachments: state.mux_attachments,
        diagnostics: state.diagnostics,
        files_by_id: state.seen_ids,
    })
}

struct ResolverState {
    root_playres: Option<(u32, u32)>,
    limits: IncludeLimits,
    files_loaded: usize,
    bytes_loaded: usize,
    seen_ids: HashMap<HssId, String>,
    styles: Vec<StyleBlock>,
    style_positions: HashMap<String, usize>,
    style_files: HashMap<String, String>,
    blocks: Vec<HssBlock>,
    mux: Option<MuxBlock>,
    mux_tracks: Vec<MuxTrackBlock>,
    mux_attachments: Vec<MuxAttachmentBlock>,
    mux_track_positions: HashMap<String, usize>,
    diagnostics: Vec<HssDiagnostic>,
}

impl ResolverState {
    fn process_includes(
        &mut self,
        doc: &HssDocument,
        current_path: &str,
        base_offset: DocumentTime,
        resolver: &dyn IncludeResolver,
        stack: &mut Vec<String>,
    ) -> Result<(), IncludeError> {
        for inc in &doc.header.includes {
            if inc.path.contains('\0') {
                return Err(IncludeError::InvalidPath(inc.path.clone()));
            }
            if is_absolute_path(&inc.path) {
                return Err(IncludeError::AbsolutePathNotAllowed(inc.path.clone()));
            }
            let target = resolve_relative(current_path, &inc.path);
            if stack.contains(&target) {
                let mut chain = stack.clone();
                chain.push(target);
                return Err(IncludeError::Cycle(chain));
            }
            if stack.len() > self.limits.max_depth {
                return Err(IncludeError::DepthLimitExceeded {
                    limit: self.limits.max_depth,
                    path: target,
                });
            }
            if self.files_loaded >= self.limits.max_files {
                return Err(IncludeError::FileLimitExceeded {
                    limit: self.limits.max_files,
                });
            }

            let bytes = resolver.load(&target)?;
            self.files_loaded += 1;
            self.bytes_loaded = self.bytes_loaded.saturating_add(bytes.len());
            if self.bytes_loaded > self.limits.max_total_bytes {
                return Err(IncludeError::ByteLimitExceeded {
                    limit: self.limits.max_total_bytes,
                });
            }

            let parsed = parse_hss_with_limits(&bytes, self.limits.parse);
            if parsed.document.is_read_only() {
                let pos = parsed
                    .diagnostics
                    .iter()
                    .find(|d| d.severity == HssSeverity::Error)
                    .map_or_else(HssPosition::default, |d| d.pos);
                return Err(IncludeError::UnreadableInclude { path: target, pos });
            }

            if let (Some(root_pr), Some(inc_pr)) =
                (self.root_playres, parsed.document.header.playres)
                && root_pr != inc_pr
            {
                self.diagnostics.push(HssDiagnostic {
                    severity: HssSeverity::Warning,
                    kind: HssDiagnosticKind::IncludePlayResMismatch {
                        file: target.clone(),
                    },
                    pos: HssPosition::default(),
                    excerpt: target.clone(),
                });
            }

            let combined_offset = DocumentTime::from_microseconds(
                base_offset
                    .microseconds()
                    .saturating_add(inc.offset.microseconds()),
            );

            stack.push(target.clone());
            self.process_includes(&parsed.document, &target, combined_offset, resolver, stack)?;
            self.merge_document_blocks(&parsed.document, &target, combined_offset, true)?;
            stack.pop();
        }
        Ok(())
    }

    fn merge_document_blocks(
        &mut self,
        doc: &HssDocument,
        file_path: &str,
        offset: DocumentTime,
        is_included: bool,
    ) -> Result<(), IncludeError> {
        let mut dropped_chapters = false;
        for block in &doc.blocks {
            if let Some(id) = block.id() {
                if let Some(prev) = self.seen_ids.get(id)
                    && prev != file_path
                {
                    return Err(IncludeError::DuplicateId {
                        id: id.clone(),
                        first_file: prev.clone(),
                        second_file: file_path.to_owned(),
                    });
                }
                self.seen_ids.insert(id.clone(), file_path.to_owned());
            }

            match block {
                HssBlock::Style(s) => {
                    if let Some(&pos) = self.style_positions.get(&s.name) {
                        self.styles[pos] = s.clone();
                    } else {
                        let pos = self.styles.len();
                        self.style_positions.insert(s.name.clone(), pos);
                        self.styles.push(s.clone());
                    }
                    if is_included {
                        self.style_files
                            .insert(s.name.clone(), file_path.to_owned());
                    }
                }
                HssBlock::Chapter(_) | HssBlock::Edition(_) if is_included => {
                    dropped_chapters = true;
                }
                HssBlock::Mux(m) => {
                    let mut m = m.clone();
                    if is_included {
                        let paths = [&mut m.source, &mut m.global_tags, &mut m.segment_info];
                        make_relative_to_root(paths, file_path);
                        for file in m.append.iter_mut().filter(|file| !file.is_empty()) {
                            if !is_absolute_path(file) {
                                *file = resolve_relative(file_path, file);
                            }
                        }
                    }
                    self.mux = Some(match self.mux.take() {
                        Some(base) => merge_mux(base, &m),
                        None => m,
                    });
                }
                HssBlock::MuxTrack(t) => {
                    let mut t = t.clone();
                    if is_included {
                        make_relative_to_root([&mut t.timestamps, &mut t.tags], file_path);
                        if t.names_a_file() {
                            t.key = resolve_relative(file_path, &t.key);
                        }
                    }
                    if let Some(&pos) = self.mux_track_positions.get(&t.key) {
                        let merged = merge_mux_track(&self.mux_tracks[pos], &t);
                        self.mux_tracks[pos] = merged;
                    } else {
                        let pos = self.mux_tracks.len();
                        self.mux_track_positions.insert(t.key.clone(), pos);
                        self.mux_tracks.push(t);
                    }
                }
                HssBlock::MuxAttachment(attachment) => {
                    let mut attachment = attachment.clone();
                    if let Some(file) = attachment.file.as_mut().filter(|_| is_included)
                        && !is_absolute_path(&file.path)
                    {
                        file.path = resolve_relative(file_path, &file.path);
                    }
                    let mut before = self.mux_attachments.iter_mut();
                    match before.find(|before| before.name == attachment.name) {
                        Some(before) => *before = attachment,
                        None => self.mux_attachments.push(attachment),
                    }
                }
                HssBlock::Line(l) => {
                    let mut shifted = l.clone();
                    if offset.microseconds() != 0 {
                        shifted.start = shift_time(shifted.start, offset);
                        shifted.end = shift_time(shifted.end, offset);
                        shifted.meta.edited = true;
                    }
                    self.blocks.push(HssBlock::Line(shifted));
                }
                HssBlock::Karaoke(k) => {
                    let mut shifted = k.clone();
                    if offset.microseconds() != 0 {
                        shifted.start = shift_time(shifted.start, offset);
                        shifted.end = shift_time(shifted.end, offset);
                        shifted.meta.edited = true;
                    }
                    self.blocks.push(HssBlock::Karaoke(shifted));
                }
                HssBlock::Motion(motion) => {
                    let mut moved = motion.clone();
                    moved.include_offset = offset;
                    self.blocks.push(HssBlock::Motion(moved));
                }
                HssBlock::Change(change) => {
                    let mut shifted = change.clone();
                    if let Some(times) = &mut shifted.place.source_times {
                        times.start = shift_time(times.start, offset);
                        times.end = shift_time(times.end, offset);
                    }
                    self.blocks.push(HssBlock::Change(shifted));
                }
                HssBlock::Graph(graph) => {
                    let mut graph = graph.clone();
                    if is_included
                        && let Some(updated) =
                            crate::graph_scope::rewrite_graph_image_paths(&graph.body, |path| {
                                if !is_absolute_path(path) {
                                    *path = resolve_relative(file_path, path);
                                }
                            })
                    {
                        graph.body = updated;
                        graph.meta.edited = true;
                    }
                    self.blocks.push(HssBlock::Graph(graph));
                }
                HssBlock::Comment(_) => {}
                other => {
                    self.blocks.push(other.clone());
                }
            }
        }
        if dropped_chapters {
            self.diagnostics.push(HssDiagnostic {
                severity: HssSeverity::Info,
                kind: HssDiagnosticKind::IncludeChaptersDropped {
                    file: file_path.to_owned(),
                },
                pos: HssPosition::default(),
                excerpt: file_path.to_owned(),
            });
        }
        Ok(())
    }
}

fn shift_time(t: DocumentTime, offset: DocumentTime) -> DocumentTime {
    DocumentTime::from_microseconds(
        t.microseconds()
            .saturating_add(offset.microseconds())
            .max(0),
    )
}

pub fn is_absolute_path(path: &str) -> bool {
    path.starts_with('/')
        || path.starts_with('\\')
        || (path.len() >= 2
            && path.as_bytes()[0].is_ascii_alphabetic()
            && path.as_bytes()[1] == b':')
}

/// `path`, relative to `folder`, as a path relative to what `folder` is relative to. A dummy video or audio isn't a path.
pub(crate) fn path_from(folder: &str, path: &str) -> String {
    let is_dummy = path.starts_with('?') || path.starts_with("dummy-audio:");
    if folder.is_empty() || is_dummy || is_absolute_path(path) {
        return path.to_owned();
    }
    let inner = folder.trim_start_matches('/');
    let root = &folder[..folder.len() - inner.len()];
    let path = resolve_relative(&format!("{inner}/"), path);
    if root.is_empty() && path.is_empty() {
        ".".to_owned()
    } else {
        format!("{root}{path}")
    }
}

fn resolve_relative(base_file: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = match base_file.rsplit_once(['/', '\\']) {
        Some((dir, _)) if !dir.is_empty() => dir.split(['/', '\\']).collect(),
        _ => Vec::new(),
    };
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn make_relative_to_root<const N: usize>(paths: [&mut Option<String>; N], file_path: &str) {
    for path in paths.into_iter().flatten() {
        if !is_absolute_path(path) {
            *path = resolve_relative(file_path, path);
        }
    }
}

fn merge_mux(base: MuxBlock, over: &MuxBlock) -> MuxBlock {
    MuxBlock {
        source: over.source.clone().or(base.source),
        append: match over.append.is_empty() {
            true => base.append,
            false => over.append.clone(),
        },
        output: over.output.clone().or(base.output),
        title: over.title.clone().or(base.title),
        chapters: over.chapters.or(base.chapters),
        legacy_font_types: over.legacy_font_types || base.legacy_font_types,
        subset_fonts: over.subset_fonts || base.subset_fonts,
        global_tags: over.global_tags.clone().or(base.global_tags),
        segment_info: over.segment_info.clone().or(base.segment_info),
        split: over.split.clone().or(base.split),
        options: over.options.clone().or(base.options),
        meta: over.meta.clone(),
    }
}

fn merge_mux_track(base: &MuxTrackBlock, over: &MuxTrackBlock) -> MuxTrackBlock {
    let mut extra = base.extra_properties.clone();
    for item in &over.extra_properties {
        if let Some(pos) = extra.iter().position(|e| e.key() == item.key()) {
            extra[pos] = item.clone();
        } else {
            extra.push(item.clone());
        }
    }
    MuxTrackBlock {
        key: over.key.clone(),
        drop: over.drop || base.drop,
        name: over.name.clone().or_else(|| base.name.clone()),
        language: over.language.clone().or_else(|| base.language.clone()),
        default: over.default.or(base.default),
        forced: over.forced.or(base.forced),
        enabled: over.enabled.or(base.enabled),
        hearing_impaired: over.hearing_impaired.or(base.hearing_impaired),
        visual_impaired: over.visual_impaired.or(base.visual_impaired),
        text_descriptions: over.text_descriptions.or(base.text_descriptions),
        original: over.original.or(base.original),
        commentary: over.commentary.or(base.commentary),
        delay: over.delay.or(base.delay),
        stretch: over.stretch.clone().or_else(|| base.stretch.clone()),
        default_duration: over
            .default_duration
            .clone()
            .or_else(|| base.default_duration.clone()),
        timestamps: over.timestamps.clone().or_else(|| base.timestamps.clone()),
        character_set: over
            .character_set
            .clone()
            .or_else(|| base.character_set.clone()),
        cues: over.cues.clone().or_else(|| base.cues.clone()),
        compression: over
            .compression
            .clone()
            .or_else(|| base.compression.clone()),
        tags: over.tags.clone().or_else(|| base.tags.clone()),
        options: over.options.clone().or_else(|| base.options.clone()),
        extra_properties: extra,
        meta: over.meta.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parser::parse_hss;

    struct MemResolver(HashMap<String, Vec<u8>>);

    impl IncludeResolver for MemResolver {
        fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
            self.0
                .get(rel_path)
                .cloned()
                .ok_or_else(|| IncludeError::NotFound(rel_path.to_owned()))
        }
    }

    #[test]
    fn included_graph_rebases_textures_image_relative_paths_preserving_hash() {
        let sha = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        let root = "HikariSub Source 1\nseed: a2b3c4d5\ninclude: songs/op.hss\n";
        let included = format!(
            "\
HikariSub Source 1
seed: b2c3d4e5

[graph h3m6k2qa] OpLogo
body:
  {{
    \"format\": 1,
    \"nodes\": [
      {{\"id\": \"img\", \"type\": \"textures.image\", \"fields\": {{\"file\": \"art/logo.png {sha}\"}}}}
    ],
    \"wires\": []
  }}
"
        );
        let resolver = MemResolver(HashMap::from([(
            "songs/op.hss".to_owned(),
            included.into_bytes(),
        )]));
        let doc = parse_hss(root.as_bytes()).document;
        let resolved = resolve_includes(&doc, "ep01.hss", &resolver, IncludeLimits::default())
            .expect("includes resolve");
        let graph = resolved
            .blocks
            .iter()
            .find_map(|b| match b {
                HssBlock::Graph(g) => Some(g),
                _ => None,
            })
            .expect("included graph");
        let body = graph.body.join("\n");
        assert!(
            body.contains(&format!("songs/art/logo.png {sha}")),
            "expected rebased image path with hash, got:\n{body}"
        );
    }
}
