use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Instant;

use hikari_subtitle::{Document, LineFields, LinePayload, Record, SectionKind};

use crate::catalogs::decode_trimmed_utf8;
use crate::service::{
    CollectedFont, FontAttachment, FontCollection, FontError, FontServiceEnvironment,
    FontServicePort, NameMatch, ResolvedFace, SelectionStage, SystemFace,
};
use crate::sfnt::external_faces;

const BYTE_ORDER_MARK: char = '\u{FEFF}';

/// Parsed override tag or plain/drawing text span from [`parse_tags`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Tag {
    pub name: String,
    pub value: String,
}

/// Diagnostic note attached to a family block in [`CollectorReview`] or [`CollectorResult`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NoteKind {
    UnusedStyle,
    MissingNormal,
    MissingBoldItalic,
    MissingBold,
    MissingItalic,
    CannotCheckCharacters,
    MissingCharacters,
    FallbackCharacters,
    CannotGetContents,
    CannotFindInFolder,
    FoundFile,
    RendererFile,
    Copied,
    Linked,
    AddedToArchive,
    Attached,
    CannotCopy,
    CannotLink,
    CannotZip,
    CannotAttach,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Note {
    pub kind: NoteKind,
    pub family: String,
    pub a: String,
    pub b: String,
    pub flag: bool,
}

impl Note {
    pub fn new(kind: NoteKind, family: impl Into<String>) -> Self {
        Self {
            kind,
            family: family.into(),
            a: String::new(),
            b: String::new(),
            flag: false,
        }
    }

    pub fn with_a(mut self, a: impl Into<String>) -> Self {
        self.a = a.into();
        self
    }

    pub fn with_b(mut self, b: impl Into<String>) -> Self {
        self.b = b.into();
        self
    }

    pub fn with_flag(mut self, flag: bool) -> Self {
        self.flag = flag;
        self
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockHeader {
    Found,
    FoundDot,
    NotFound,
}

/// Aggregated styles, lines, infos, and warnings for one font family.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Block {
    pub header: BlockHeader,
    pub family: String,
    pub not_found: bool,
    pub styles: BTreeMap<String, Vec<i32>>,
    pub lines: BTreeMap<i32, Vec<i32>>,
    pub infos: Vec<Note>,
    pub warnings: Vec<Note>,
}

/// Requested family + weight + italic variant discovered during scanning.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Variant {
    pub name: String,
    pub bold: i32,
    pub italic: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum UsedFaceStatus {
    #[default]
    Found,
    Simulated,
    Missing,
}

/// Per-face summary shown in the Font Collector review list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UsedFace {
    pub family: String,
    pub bold: i32,
    pub italic: bool,
    pub status: UsedFaceStatus,
    pub file: String,
    /// The name of the font given to the check that it was found in. Empty for an installed one.
    pub attachment: String,
    pub lines: i32,
    pub first_use: (i32, i32),
    /// Up to 5 sorted 1-based dialogue line numbers where this face is used.
    pub sample_lines: Vec<usize>,
    pub simulated_bold: bool,
    pub simulated_italic: bool,
}

impl Default for UsedFace {
    fn default() -> Self {
        Self {
            family: String::new(),
            bold: 400,
            italic: false,
            status: UsedFaceStatus::default(),
            file: String::new(),
            attachment: String::new(),
            lines: 0,
            first_use: (-1, -1),
            sample_lines: Vec::new(),
            simulated_bold: false,
            simulated_italic: false,
        }
    }
}

/// Result of scanning subtitle styles and dialogue lines for font usage.
#[derive(Clone, Debug, Default)]
pub struct Scan {
    pub families: Vec<String>,
    pub variants: BTreeMap<String, Variant>,
    pub uses: BTreeMap<String, BTreeSet<(i32, i32)>>,
    pub family_uses: BTreeMap<String, BTreeSet<(i32, i32)>>,
    pub chars: BTreeMap<String, BTreeSet<char>>,
    pub found: BTreeMap<String, Block>,
    pub not_found: BTreeMap<String, Block>,
}

/// Input subtitle document and raw ASS script bytes for one tab.
pub struct CollectorDocument<'a, L: LineFields + LinePayload + Clone> {
    pub tab: i32,
    pub ass: bool,
    pub script: Vec<u8>,
    pub document: Option<&'a Document<L>>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CollectorAction {
    #[default]
    Check,
    CopyToFolder,
    LinkToFolder,
    Zip,
    Attach,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectedFile {
    pub family: String,
    pub name: String,
    pub shown: String,
    pub path: String,
    pub sha256: String,
    pub bytes: Option<Arc<[u8]>>,
    pub faces: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RendererFile {
    pub family: String,
    pub shown: String,
    pub sha256: String,
    pub roles: Vec<String>,
    pub faces: Vec<i64>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ReimportStatus {
    pub tab: i32,
    pub frames: usize,
    pub identical: bool,
    pub differing_frames: Vec<usize>,
}

/// Specific reason why collected fonts may render subtitles differently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum FontDiffKind {
    MissingFamily,
    SubstitutedFamily {
        replacement: Option<String>,
    },
    MissingCharacters {
        characters: String,
    },
    FallbackCharacters {
        characters: String,
        fallback_font: String,
    },
    SimulatedStyle {
        faux_bold: bool,
        faux_italic: bool,
    },
    RendererOnlyFile {
        file: String,
        roles: Vec<String>,
    },
    NameClash {
        file_name: String,
    },
    UnrenderedTrack {
        track_index: usize,
    },
    ReimportDiff {
        differing_frames: usize,
        total_frames: usize,
    },
}

/// One actionable font-diff finding tied to a family, styles, and 1-based sample lines.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FontDiffItem {
    pub family: Option<String>,
    pub styles: Vec<String>,
    pub sample_lines: Vec<usize>,
    pub kind: FontDiffKind,
}

/// Complete review produced by [`FontCollector::prepare`].
#[derive(Clone, Debug, Default)]
pub struct CollectorReview {
    pub action: CollectorAction,
    pub provider: String,
    pub retrieve_failed: bool,
    pub retrieved_fonts: usize,
    pub retrieve_ms: i64,
    pub found_count: i32,
    pub not_found_count: i32,
    pub all_glyphs: bool,
    pub found: BTreeMap<String, Block>,
    pub not_found: BTreeMap<String, Block>,
    pub faces: Vec<UsedFace>,
    pub files: Vec<CollectedFile>,
    pub renderer_files: Vec<RendererFile>,
    pub unrendered: Vec<i32>,
    pub missing_families: Vec<String>,
    pub substituted_families: Vec<String>,
    pub missing_glyphs: Vec<u32>,
    pub fallback_glyphs: Vec<u32>,
    pub reimports: Vec<ReimportStatus>,
    pub name_clashes: Vec<String>,
}

impl CollectorReview {
    pub fn renderer_complete(&self) -> bool {
        if !self.unrendered.is_empty()
            || !self.missing_families.is_empty()
            || !self.substituted_families.is_empty()
            || !self.missing_glyphs.is_empty()
            || !self.fallback_glyphs.is_empty()
        {
            return false;
        }
        self.reimports.iter().all(|r| r.identical)
    }

    pub fn complete(&self) -> bool {
        !self.retrieve_failed
            && self.not_found_count == 0
            && self.all_glyphs
            && self.renderer_complete()
            && self.renderer_files.is_empty()
            && self.name_clashes.is_empty()
    }

    pub fn looks_the_same(&self) -> bool {
        self.unrendered.is_empty() && self.reimports.iter().all(|drawn| drawn.identical)
    }

    /// Actionable reasons why rendering with only collected fonts differs or is incomplete.
    pub fn font_diff_items(&self) -> Vec<FontDiffItem> {
        let context_for = |family: &str| -> (Vec<String>, Vec<usize>) {
            let mut styles = BTreeSet::new();
            let mut lines = BTreeSet::new();
            for block in self.found.values().chain(self.not_found.values()) {
                if block.family.eq_ignore_ascii_case(family) {
                    styles.extend(block.styles.keys().cloned());
                    lines.extend(
                        block
                            .lines
                            .keys()
                            .filter_map(|&line| usize::try_from(line).ok().map(|i| i + 1)),
                    );
                }
            }
            for face in &self.faces {
                if face.family.eq_ignore_ascii_case(family) {
                    if face.sample_lines.is_empty() {
                        if let Ok(line) = usize::try_from(face.first_use.1) {
                            lines.insert(line + 1);
                        }
                    } else {
                        lines.extend(face.sample_lines.iter().copied());
                    }
                }
            }
            (
                styles.into_iter().collect(),
                lines.into_iter().take(5).collect(),
            )
        };

        let mut items = Vec::new();
        let mut missing_seen: BTreeSet<String> = BTreeSet::new();
        for family in self
            .faces
            .iter()
            .filter(|face| face.status == UsedFaceStatus::Missing)
            .map(|face| face.family.as_str())
            .chain(self.missing_families.iter().map(String::as_str))
        {
            if !missing_seen.insert(family.to_ascii_lowercase()) {
                continue;
            }
            let (styles, sample_lines) = context_for(family);
            items.push(FontDiffItem {
                family: Some(family.to_owned()),
                styles,
                sample_lines,
                kind: FontDiffKind::MissingFamily,
            });
        }

        let mut explained_renderer_shas: BTreeSet<String> = BTreeSet::new();
        let mut substituted_seen: BTreeSet<String> = BTreeSet::new();
        for family in &self.substituted_families {
            let lower = family.to_ascii_lowercase();
            if missing_seen.contains(&lower) || !substituted_seen.insert(lower) {
                continue;
            }
            let role_needle = format!("substitute for {family}");
            let replacement = self.renderer_files.iter().find_map(|rfile| {
                let matches = rfile
                    .roles
                    .iter()
                    .any(|role| role.eq_ignore_ascii_case(&role_needle));
                matches.then(|| {
                    explained_renderer_shas.insert(rfile.sha256.clone());
                    file_basename(&rfile.shown)
                })
            });
            let (styles, sample_lines) = context_for(family);
            items.push(FontDiffItem {
                family: Some(family.clone()),
                styles,
                sample_lines,
                kind: FontDiffKind::SubstitutedFamily { replacement },
            });
        }

        let mut saw_missing_chars = false;
        let mut saw_fallback_chars = false;
        let mut fallback_files: BTreeSet<String> = BTreeSet::new();
        for block in self.found.values() {
            for note in &block.warnings {
                match note.kind {
                    NoteKind::MissingCharacters => {
                        saw_missing_chars = true;
                        let (styles, sample_lines) = context_for(&note.family);
                        items.push(FontDiffItem {
                            family: Some(note.family.clone()),
                            styles,
                            sample_lines,
                            kind: FontDiffKind::MissingCharacters {
                                characters: note.a.clone(),
                            },
                        });
                    }
                    NoteKind::FallbackCharacters => {
                        saw_fallback_chars = true;
                        let fallback_font = file_basename(&note.b);
                        if !fallback_font.is_empty() {
                            fallback_files.insert(fallback_font.to_ascii_lowercase());
                        }
                        let (styles, sample_lines) = context_for(&note.family);
                        items.push(FontDiffItem {
                            family: Some(note.family.clone()),
                            styles,
                            sample_lines,
                            kind: FontDiffKind::FallbackCharacters {
                                characters: note.a.clone(),
                                fallback_font,
                            },
                        });
                    }
                    _ => {}
                }
            }
        }
        if !saw_missing_chars && !self.missing_glyphs.is_empty() {
            let characters = self
                .missing_glyphs
                .iter()
                .take(12)
                .map(|&cp| code_name(cp))
                .collect::<Vec<_>>()
                .join(", ");
            items.push(FontDiffItem {
                family: None,
                styles: Vec::new(),
                sample_lines: Vec::new(),
                kind: FontDiffKind::MissingCharacters { characters },
            });
        }
        if !saw_fallback_chars && !self.fallback_glyphs.is_empty() {
            let characters = self
                .fallback_glyphs
                .iter()
                .take(12)
                .map(|&cp| code_name(cp))
                .collect::<Vec<_>>()
                .join(", ");
            items.push(FontDiffItem {
                family: None,
                styles: Vec::new(),
                sample_lines: Vec::new(),
                kind: FontDiffKind::FallbackCharacters {
                    characters,
                    fallback_font: String::new(),
                },
            });
        }

        if !self.looks_the_same() {
            let mut simulated_seen: BTreeSet<(String, bool, bool)> = BTreeSet::new();
            for face in &self.faces {
                if face.status == UsedFaceStatus::Simulated
                    && (face.simulated_bold || face.simulated_italic)
                    && simulated_seen.insert((
                        face.family.to_ascii_lowercase(),
                        face.simulated_bold,
                        face.simulated_italic,
                    ))
                {
                    let (styles, mut sample_lines) = context_for(&face.family);
                    if !face.sample_lines.is_empty() {
                        sample_lines = face.sample_lines.clone();
                    }
                    items.push(FontDiffItem {
                        family: Some(face.family.clone()),
                        styles,
                        sample_lines,
                        kind: FontDiffKind::SimulatedStyle {
                            faux_bold: face.simulated_bold,
                            faux_italic: face.simulated_italic,
                        },
                    });
                }
            }
        }

        for rfile in &self.renderer_files {
            let base = file_basename(&rfile.shown);
            if explained_renderer_shas.contains(&rfile.sha256)
                || fallback_files.contains(&base.to_ascii_lowercase())
            {
                continue;
            }
            let family = (!rfile.family.is_empty()).then(|| rfile.family.clone());
            let (styles, sample_lines) = family.as_deref().map(context_for).unwrap_or_default();
            items.push(FontDiffItem {
                family,
                styles,
                sample_lines,
                kind: FontDiffKind::RendererOnlyFile {
                    file: base,
                    roles: rfile.roles.clone(),
                },
            });
        }

        for name in &self.name_clashes {
            items.push(FontDiffItem {
                family: None,
                styles: Vec::new(),
                sample_lines: Vec::new(),
                kind: FontDiffKind::NameClash {
                    file_name: name.clone(),
                },
            });
        }

        for &tab in &self.unrendered {
            items.push(FontDiffItem {
                family: None,
                styles: Vec::new(),
                sample_lines: Vec::new(),
                kind: FontDiffKind::UnrenderedTrack {
                    track_index: usize::try_from(tab).unwrap_or(0),
                },
            });
        }

        for reimport in &self.reimports {
            if !reimport.identical {
                items.push(FontDiffItem {
                    family: None,
                    styles: Vec::new(),
                    sample_lines: Vec::new(),
                    kind: FontDiffKind::ReimportDiff {
                        differing_frames: reimport.differing_frames.len(),
                        total_frames: reimport.frames,
                    },
                });
            }
        }

        items
    }
}

/// Final outcome produced by [`FontCollector::apply`].
#[derive(Clone, Debug, Default)]
pub struct CollectorResult {
    pub found: BTreeMap<String, Block>,
    pub not_found: BTreeMap<String, Block>,
    pub found_count: i32,
    pub not_found_count: i32,
    pub not_copied_count: i32,
    pub linked_count: i32,
    pub all_glyphs: bool,
    pub complete: bool,
    pub refused: bool,
    pub path_not_available: bool,
    pub cannot_create_folder: bool,
    pub cancelled: bool,
    pub written: bool,
    pub labelled: bool,
}

/// Output sink used by [`FontCollector::apply`] and [`crate::matroska::save_matroska_fonts`].
pub trait CollectorOutput {
    fn open(&mut self) -> bool;
    fn folder_failed(&self) -> bool {
        false
    }
    fn put(&mut self, name: &str, bytes: &[u8]) -> bool;
    fn link(&mut self, name: &str, target: &str) -> bool;
    fn label(&mut self, utf8_text: &str) -> bool;
    fn unlabel(&mut self) -> bool;
    fn commit(&mut self) -> bool;
    fn discard(&mut self);
}

/// Optional callback used to read local files (DirectWrite path verification and Type 1 `.pfb`/`.pfm` pairs).
pub type FileReader = Arc<dyn Fn(&str) -> Option<Arc<[u8]>> + Send + Sync>;

/// Optional per-face progress callback invoked during [`FontCollector::prepare`].
pub type FaceDoneCallback<'a> = &'a mut dyn FnMut(&UsedFace, usize, usize);

/// Builds the canonical variant lookup key `lower(family) + bold + italic`.
pub fn variant_key(family: &str, bold: i32, italic: i32) -> String {
    format!("{}{bold}{italic}", family.to_lowercase())
}

fn is_c_double(s: &str) -> bool {
    if s.is_empty() || !s.is_ascii() {
        return false;
    }
    let trimmed = s.trim_start();
    if trimmed.is_empty() {
        return false;
    }
    trimmed.parse::<f64>().is_ok()
}

fn legacy_atoi(s: &str) -> i32 {
    let trimmed = s.trim_start();
    let mut chars = trimmed.chars().peekable();
    let mut sign = 1i64;
    if let Some(&c) = chars.peek() {
        if c == '-' {
            sign = -1;
            chars.next();
        } else if c == '+' {
            chars.next();
        }
    }
    let mut val = 0i64;
    for c in chars {
        if let Some(d) = c.to_digit(10) {
            val = val.saturating_mul(10).saturating_add(d as i64);
        } else {
            break;
        }
    }
    (sign * val) as i32
}

/// Parses `\fn`, `\b`, `\i`, `\p` tags and plain/drawing spans using legacy collector order and values.
pub fn parse_tags(text: &str) -> Vec<Tag> {
    parse_tags_named(text, &["fn", "b", "i", "p"])
}

/// Parses the requested override tag names plus `plain` and `pvector` spans.
pub fn parse_tags_named(text: &str, names: &[&str]) -> Vec<Tag> {
    let chars: Vec<char> = text.chars().collect();
    let len = chars.len();
    if len == 0 {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    let mut plain_start = 0usize;
    let mut has_drawing = false;
    let mut tags_block = false;

    let slice_str = |start: usize, end: usize| -> String { chars[start..end].iter().collect() };

    while pos < len {
        let ch = chars[pos];
        if ch == '}' {
            tags_block = false;
            plain_start = pos + 1;
        } else if ch == '{' || pos >= len - 1 {
            tags_block = true;
            if pos >= len - 1 {
                pos += 1;
            }
            if plain_start < pos {
                out.push(Tag {
                    name: if has_drawing { "pvector" } else { "plain" }.to_owned(),
                    value: slice_str(plain_start, pos),
                });
            }
        } else if tags_block && ch == '\\' {
            pos += 1;
            let slash = chars[pos..]
                .iter()
                .position(|&c| c == '\\')
                .map(|r| pos + r);
            let bracket = chars[pos..].iter().position(|&c| c == '}').map(|r| pos + r);
            let tag_end = match (slash, bracket) {
                (None, None) => len,
                (None, Some(b)) => b,
                (Some(s), None) => s,
                (Some(s), Some(b)) => s.min(b),
            };
            let mut tag = if tag_end > pos {
                slice_str(pos, tag_end)
            } else {
                String::new()
            };
            if tag.ends_with(')') {
                tag.pop();
            }
            for &name in names {
                let Some(rest) = tag.strip_prefix(name) else {
                    continue;
                };
                if rest.is_empty() && name != "r" {
                    continue;
                }
                let first = rest.chars().next().unwrap_or_default();
                let takes_text = matches!(name, "fn" | "r");
                if !(first == '('
                    || first.is_ascii_digit()
                    || takes_text
                    || first == '.'
                    || first == '-'
                    || first == '+')
                {
                    continue;
                }
                let mut value = rest.to_owned();
                if name == "p" {
                    value = value.trim().to_owned();
                    has_drawing = value != "0";
                } else if first == '(' {
                    if let Some(open) = value.find('(') {
                        let after = &value[open + 1..];
                        value = match after.find(')') {
                            Some(close) => after[..close].to_owned(),
                            None => after.to_owned(),
                        };
                    }
                } else if !takes_text && !is_c_double(&value) {
                    let digits: String = value
                        .chars()
                        .take_while(|&c| c.is_ascii_digit() || c == '.' || c == '-' || c == '+')
                        .collect();
                    value = digits;
                }
                out.push(Tag {
                    name: name.to_owned(),
                    value,
                });
                pos = tag_end - 1;
                break;
            }
        }
        pos += 1;
    }
    out
}

fn block_for<'a>(
    map: &'a mut BTreeMap<String, Block>,
    family: &str,
    header: BlockHeader,
) -> &'a mut Block {
    map.entry(family.to_owned()).or_insert_with(|| Block {
        header,
        family: family.to_owned(),
        not_found: header == BlockHeader::NotFound,
        styles: BTreeMap::new(),
        lines: BTreeMap::new(),
        infos: Vec::new(),
        warnings: Vec::new(),
    })
}

#[derive(Clone, Debug)]
struct DecodedStyle {
    name: String,
    fontname: String,
    bold: bool,
    italic: bool,
}

fn decode_document_styles<L: LineFields + LinePayload + Clone>(
    doc: &Document<L>,
) -> Vec<DecodedStyle> {
    let mut out = Vec::new();
    for section in &doc.parts().sections {
        if !matches!(section.kind, SectionKind::Styles | SectionKind::SsaStyles) {
            continue;
        }
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                let name = style
                    .fields
                    .first()
                    .map(|b| decode_trimmed_utf8(b))
                    .unwrap_or_default();
                let fontname = style
                    .fields
                    .get(1)
                    .map(|b| decode_trimmed_utf8(b))
                    .unwrap_or_default();
                let bold = style
                    .fields
                    .get(7)
                    .is_some_and(|b| legacy_atoi(&decode_trimmed_utf8(b)) != 0);
                let italic = style
                    .fields
                    .get(8)
                    .is_some_and(|b| legacy_atoi(&decode_trimmed_utf8(b)) != 0);
                out.push(DecodedStyle {
                    name,
                    fontname,
                    bold,
                    italic,
                });
            }
        }
    }
    out
}

/// Scans `documents` for used font families, bold/italic variants, line references, and characters.
pub fn scan<L: LineFields + LinePayload + Clone>(
    documents: &[CollectorDocument<'_, L>],
    found: &dyn Fn(&str) -> bool,
) -> Scan {
    let mut s = Scan::default();

    let add_named = |families: &mut Vec<String>, family: &str| {
        if !families.iter().any(|f| f == family) {
            families.push(family.to_owned());
        }
    };
    let add_variant =
        |variants: &mut BTreeMap<String, Variant>, fn_name: &str, bold: i32, italic: i32| {
            let key = variant_key(fn_name, bold, italic);
            variants.entry(key).or_insert_with(|| Variant {
                name: fn_name.to_owned(),
                bold: match bold {
                    1 => 700,
                    0 => 400,
                    other => other,
                },
                italic: italic != 0,
            });
        };

    for doc in documents {
        let Some(document) = doc.document else {
            continue;
        };
        let tab = doc.tab;
        let mut styles: BTreeMap<String, DecodedStyle> = BTreeMap::new();
        for style in decode_document_styles(document) {
            add_named(&mut s.families, &style.fontname);
            if !found(&style.fontname) {
                block_for(&mut s.not_found, &style.fontname, BlockHeader::NotFound)
                    .styles
                    .entry(style.name.clone())
                    .or_default()
                    .push(tab);
            } else {
                add_variant(
                    &mut s.variants,
                    &style.fontname,
                    i32::from(style.bold),
                    i32::from(style.italic),
                );
                block_for(&mut s.found, &style.fontname, BlockHeader::Found)
                    .styles
                    .entry(style.name.clone())
                    .or_default()
                    .push(tab);
            }
            styles.insert(style.name.clone(), style);
        }

        for (i, line) in document.lines().enumerate() {
            let view = line.view();
            if view.comment {
                continue;
            }
            let raw = if view.translation.is_empty() {
                view.text
            } else {
                view.translation
            };
            let text = String::from_utf8_lossy(raw);
            let tags = parse_tags_named(&text, &["fn", "b", "i", "p", "r"]);
            let style_name = String::from_utf8_lossy(view.style);
            let lstyle = styles.get(style_name.as_ref());
            let mut ifont = lstyle.map_or_else(String::new, |st| st.fontname.clone());
            let mut bold = lstyle.map_or(0, |st| i32::from(st.bold));
            let mut italic = lstyle.map_or(0, |st| i32::from(st.italic));
            let mut new_font = false;

            for tag in &tags {
                if tag.name == "p" || tag.name == "pvector" {
                    continue;
                }
                if tag.name == "plain" {
                    if ifont.is_empty() {
                        continue;
                    }
                    s.uses
                        .entry(variant_key(&ifont, bold, italic))
                        .or_default()
                        .insert((tab, i as i32));
                    s.family_uses
                        .entry(ifont.clone())
                        .or_default()
                        .insert((tab, i as i32));
                    if !found(&ifont) {
                        let nflc = block_for(&mut s.not_found, &ifont, BlockHeader::NotFound);
                        if new_font {
                            nflc.lines.entry(i as i32).or_default().push(tab);
                        }
                    } else {
                        add_variant(&mut s.variants, &ifont, bold, italic);
                        if new_font {
                            block_for(&mut s.found, &ifont, BlockHeader::Found)
                                .lines
                                .entry(i as i32)
                                .or_default()
                                .push(tab);
                        }
                    }
                    new_font = false;
                    let cleaned = tag
                        .value
                        .replace("\\N", "")
                        .replace("\\n", "")
                        .replace("\\h", " ");
                    let chars = s.chars.entry(ifont.clone()).or_default();
                    for c in cleaned.chars() {
                        chars.insert(c);
                    }
                } else {
                    match tag.name.as_str() {
                        "fn" => {
                            ifont = tag.value.clone();
                            add_named(&mut s.families, &ifont);
                            new_font = true;
                        }
                        "b" => bold = legacy_atoi(&tag.value),
                        "i" => italic = legacy_atoi(&tag.value),
                        "r" => {
                            let reset = styles.get(tag.value.trim()).or(lstyle);
                            ifont = reset.map_or_else(String::new, |st| st.fontname.clone());
                            bold = reset.map_or(0, |st| i32::from(st.bold));
                            italic = reset.map_or(0, |st| i32::from(st.italic));
                            new_font = false;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    s
}

fn probe_script(family: &str, bold: bool, italic: bool, chars: &BTreeSet<char>) -> Vec<u8> {
    let mut text = String::new();
    for &c in chars {
        if !matches!(c, BYTE_ORDER_MARK | '{' | '}' | '\\' | '\n' | '\r') {
            text.push(c);
        }
    }
    if text.is_empty() {
        text.push('a');
    }
    // An ASS Style line cannot carry a family with a comma: ask for it via \fn instead.
    let in_style = !family.contains([',', '\r', '\n']);
    let fn_clean: String = family.chars().filter(|&c| c != '\r' && c != '\n').collect();
    let style_font = if in_style { fn_clean.as_str() } else { "" };
    let fn_override = if in_style {
        String::new()
    } else {
        format!("{{\\fn{fn_clean}}}")
    };
    let s = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, \
BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, \
Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: P,{style_font},40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,{},{},0,0,100,100,0,0,1,0,0,7,10,10,10,1\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:00.00,0:00:01.00,P,,0,0,0,,{fn_override}{text}\n",
        if bold { "-1" } else { "0" },
        if italic { "-1" } else { "0" },
    );
    s.into_bytes()
}

fn base_face(c: &FontCollection) -> Option<&ResolvedFace> {
    c.selections.iter().find(|f| {
        f.stage == SelectionStage::Requested && f.code == 0 && f.name_match != NameMatch::None
    })
}

fn code_name(code: u32) -> String {
    format!("U+{code:04X}")
}

fn add_unique<T: PartialEq>(list: &mut Vec<T>, value: T) {
    if !list.contains(&value) {
        list.push(value);
    }
}

fn file_basename(path: &str) -> String {
    match path.rfind(['/', '\\']) {
        Some(idx) => path[idx + 1..].to_owned(),
        None => path.to_owned(),
    }
}

struct FakeFlags {
    normal: bool,
    bold_italic: bool,
    bold: bool,
    italic: bool,
}

fn fake_flags<'a>(v: &Variant, faces: impl Iterator<Item = &'a SystemFace>) -> FakeFlags {
    let mut has_bold_italic = false;
    let mut has_bold = false;
    let mut has_italic = false;
    let mut has_normal = false;
    let want = v.name.to_lowercase();
    for f in faces {
        if !f.families.iter().any(|n| n.to_lowercase() == want) {
            continue;
        }
        if f.weight >= 700 && f.italic {
            has_bold_italic = true;
        } else if f.weight >= 700 {
            has_bold = true;
        } else if f.italic {
            has_italic = true;
        } else {
            has_normal = true;
        }
    }
    FakeFlags {
        bold_italic: (v.bold >= 700 && v.italic) && !has_bold_italic,
        bold: if v.bold >= 700 && v.italic {
            !has_bold_italic
        } else if v.bold >= 700 {
            !has_bold
        } else {
            false
        },
        italic: (v.italic && v.bold < 700) && !has_italic,
        normal: (!v.italic && v.bold < 700) && !has_normal,
    }
}

fn name_file(
    file: &mut CollectedFile,
    font: &CollectedFont,
    from: &FontCollection,
    faces: &[SystemFace],
    read: Option<&FileReader>,
    need_path: bool,
) {
    if !font.path.is_empty() {
        file.path = font.path.clone();
        file.shown = font.path.clone();
        file.name = file_basename(&file.shown);
        return;
    }
    file.shown = font.name.clone();
    file.name = file_basename(&font.name);
    let mut candidates = Vec::new();
    for sel in &from.selections {
        if sel.sha256 != font.sha256 || sel.postscript_name.is_empty() {
            continue;
        }
        for f in faces {
            if f.postscript_name == sel.postscript_name
                && !f.path.is_empty()
                && !candidates.contains(&f.path)
            {
                candidates.push(f.path.clone());
            }
        }
    }
    if candidates.is_empty() {
        return;
    }
    let mut chosen = candidates[0].clone();
    let mut holds_bytes = false;
    if (candidates.len() > 1 || need_path)
        && let (Some(reader), Some(font_bytes)) = (read, &font.bytes)
    {
        for path in &candidates {
            if let Some(bytes) = reader(path)
                && bytes.as_ref() == font_bytes.as_ref()
            {
                chosen = path.clone();
                holds_bytes = true;
                break;
            }
        }
    }
    file.shown = chosen;
    file.name = file_basename(&file.shown);
    if holds_bytes {
        file.path = file.shown.clone();
    }
}

/// Renderer-verified subtitle font collector supporting Check, Copy, Link, ZIP, and Attach modes.
pub struct FontCollector<'a> {
    fonts: &'a dyn FontServicePort,
    read: Option<FileReader>,
    retrieved: bool,
}

impl<'a> FontCollector<'a> {
    pub fn new(fonts: &'a dyn FontServicePort, read: Option<FileReader>) -> Self {
        Self {
            fonts,
            read,
            retrieved: false,
        }
    }

    pub fn prepare<L: LineFields + LinePayload + Clone>(
        &mut self,
        documents: &[CollectorDocument<'_, L>],
        action: CollectorAction,
        cancel: Option<&AtomicBool>,
        folder_fonts: Vec<FontAttachment>,
        mut face_done: Option<FaceDoneCallback<'_>>,
    ) -> Result<CollectorReview, FontError> {
        let is_cancelled = || cancel.is_some_and(|flag| flag.load(Ordering::Relaxed));
        let started = Instant::now();
        let copy_fonts = action != CollectorAction::Check;
        let mut review = CollectorReview {
            action,
            all_glyphs: true,
            ..CollectorReview::default()
        };
        let env = FontServiceEnvironment {
            generation: 0,
            system_fonts: true,
            default_family: String::new(),
            attachments: Vec::new(),
            external_fonts: folder_fonts,
        };
        let is_given = |path: &str| env.external_fonts.iter().any(|font| font.name == path);
        let faces = self.fonts.system_faces();
        let given_faces: Vec<SystemFace> =
            env.external_fonts.iter().flat_map(external_faces).collect();

        if copy_fonts && !self.retrieved {
            let files: BTreeSet<&str> = faces
                .iter()
                .filter(|f| !f.path.is_empty())
                .map(|f| f.path.as_str())
                .collect();
            if files.is_empty() {
                review.retrieve_failed = true;
                return Ok(review);
            }
            review.retrieved_fonts = files.len();
            review.retrieve_ms = started.elapsed().as_millis() as i64;
            self.retrieved = true;
        }

        let names = scan(documents, &|_| true);
        let mut family_probe: BTreeMap<String, Result<FontCollection, FontError>> = BTreeMap::new();
        for family in &names.families {
            if is_cancelled() {
                return Err(FontError::Cancelled);
            }
            let key = family.to_lowercase();
            if family_probe.contains_key(&key) {
                continue;
            }
            let empty_chars = BTreeSet::new();
            let chars = names.chars.get(family).unwrap_or(&empty_chars);
            let res = self
                .fonts
                .collect(&probe_script(family, false, false, chars), &env, cancel);
            if let Err(err) = &res
                && matches!(err, FontError::Cancelled | FontError::RendererUnavailable)
            {
                return Err(err.clone());
            }
            family_probe.insert(key, res);
        }

        let is_found = |family: &str| {
            family_probe
                .get(&family.to_lowercase())
                .is_some_and(|res| res.as_ref().is_ok_and(|c| base_face(c).is_some()))
        };
        let s = scan(documents, &is_found);
        review.found = s.found;
        review.not_found = s.not_found;

        let mut rendered: Vec<(i32, FontCollection, usize)> = Vec::new();
        for (doc_idx, doc) in documents.iter().enumerate() {
            if !doc.ass || doc.script.is_empty() {
                continue;
            }
            if is_cancelled() {
                return Err(FontError::Cancelled);
            }
            match self.fonts.collect(&doc.script, &env, cancel) {
                Err(err)
                    if matches!(err, FontError::Cancelled | FontError::RendererUnavailable) =>
                {
                    return Err(err);
                }
                Err(_) => {
                    review.unrendered.push(doc.tab);
                }
                Ok(c) => {
                    if review.provider.is_empty() {
                        review.provider = c.provider.clone();
                    }
                    for f in &c.missing_families {
                        add_unique(&mut review.missing_families, f.clone());
                    }
                    for f in &c.substituted_families {
                        add_unique(&mut review.substituted_families, f.clone());
                    }
                    for &g in &c.missing_glyphs {
                        add_unique(&mut review.missing_glyphs, g);
                    }
                    for &g in &c.fallback_glyphs {
                        add_unique(&mut review.fallback_glyphs, g);
                    }
                    rendered.push((doc.tab, c, doc_idx));
                }
            }
        }

        let mut union_indices: Vec<(usize, usize)> = Vec::new();
        for (r_idx, (_, c, _)) in rendered.iter().enumerate() {
            for (f_idx, f) in c.fonts.iter().enumerate() {
                if !union_indices
                    .iter()
                    .any(|&(ri, fi)| rendered[ri].1.fonts[fi].sha256 == f.sha256)
                {
                    union_indices.push((r_idx, f_idx));
                }
            }
        }

        let mut fontnames: BTreeSet<String> = BTreeSet::new();
        let mut last_fn = String::new();
        let used_faces_total = s
            .variants
            .keys()
            .filter(|k| s.uses.get(*k).is_some_and(|u| !u.is_empty()))
            .count();

        for (key, v) in &s.variants {
            if is_cancelled() {
                return Err(FontError::Cancelled);
            }
            let fn_name = &v.name;
            let is_new_font = last_fn != *fn_name;
            last_fn = fn_name.clone();
            let Some(chars) = s.chars.get(fn_name).filter(|c| !c.is_empty()) else {
                if is_new_font {
                    let flc = block_for(&mut review.found, fn_name, BlockHeader::FoundDot);
                    flc.warnings
                        .push(Note::new(NoteKind::UnusedStyle, fn_name).with_flag(copy_fonts));
                }
                continue;
            };

            let fake = fake_flags(v, faces.iter().chain(&given_faces));
            {
                let flc = block_for(&mut review.found, fn_name, BlockHeader::FoundDot);
                if fake.normal {
                    flc.warnings
                        .push(Note::new(NoteKind::MissingNormal, fn_name));
                } else if fake.bold_italic {
                    flc.warnings
                        .push(Note::new(NoteKind::MissingBoldItalic, fn_name));
                } else if fake.bold {
                    flc.warnings.push(Note::new(NoteKind::MissingBold, fn_name));
                } else if fake.italic {
                    flc.warnings
                        .push(Note::new(NoteKind::MissingItalic, fn_name));
                }
            }

            let probe = self.fonts.collect(
                &probe_script(fn_name, v.bold >= 700, v.italic, chars),
                &env,
                cancel,
            );
            if let Err(FontError::Cancelled) = probe {
                return Err(FontError::Cancelled);
            }

            if is_new_font {
                let flc = block_for(&mut review.found, fn_name, BlockHeader::FoundDot);
                match &probe {
                    Err(_) => flc
                        .warnings
                        .push(Note::new(NoteKind::CannotCheckCharacters, fn_name)),
                    Ok(c) => {
                        let mut missing: BTreeSet<u32> = c.missing_glyphs.iter().copied().collect();
                        let mut fallback_files: BTreeMap<String, BTreeSet<u32>> = BTreeMap::new();
                        for sel in &c.selections {
                            if sel.code != 0
                                && (sel.stage != SelectionStage::Requested
                                    || sel.name_match == NameMatch::None)
                            {
                                missing.insert(sel.code);
                                let file = if !sel.path.is_empty() {
                                    sel.path.clone()
                                } else {
                                    sel.postscript_name.clone()
                                };
                                fallback_files.entry(file).or_default().insert(sel.code);
                            }
                        }
                        let text: String = chars
                            .iter()
                            .copied()
                            .filter(|&ch| ch != BYTE_ORDER_MARK && missing.contains(&(ch as u32)))
                            .collect();
                        if !text.is_empty() {
                            review.all_glyphs = false;
                            flc.warnings
                                .push(Note::new(NoteKind::MissingCharacters, fn_name).with_a(text));
                        }
                        for (file, codes) in fallback_files {
                            let drawn: String =
                                codes.into_iter().filter_map(char::from_u32).collect();
                            flc.warnings.push(
                                Note::new(NoteKind::FallbackCharacters, fn_name)
                                    .with_a(drawn)
                                    .with_b(file),
                            );
                        }
                    }
                }
            }

            let base = probe.as_ref().ok().and_then(base_face);
            if let Some(uses) = s.uses.get(key).filter(|u| !u.is_empty()) {
                let sample_lines = uses
                    .iter()
                    .filter_map(|&(_, line)| usize::try_from(line).ok().map(|i| i + 1))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .take(5)
                    .collect();
                let mut face = UsedFace {
                    family: fn_name.clone(),
                    bold: v.bold,
                    italic: v.italic,
                    status: UsedFaceStatus::Found,
                    file: String::new(),
                    attachment: String::new(),
                    lines: uses.len() as i32,
                    first_use: *uses.iter().next().unwrap_or(&(0, 0)),
                    sample_lines,
                    simulated_bold: false,
                    simulated_italic: false,
                };
                match base {
                    None => face.status = UsedFaceStatus::Missing,
                    Some(b) => {
                        face.attachment.clone_from(match is_given(&b.path) {
                            true => &b.path,
                            false => &b.attachment,
                        });
                        face.file = file_basename(&b.path);
                        if face.file.is_empty() {
                            face.file = file_basename(&b.attachment);
                        }
                        if face.file.is_empty() {
                            face.file = b.postscript_name.clone();
                        }
                        face.simulated_bold = fake.bold || fake.bold_italic;
                        face.simulated_italic = fake.italic || fake.bold_italic;
                        if face.simulated_bold || face.simulated_italic {
                            face.status = UsedFaceStatus::Simulated;
                        }
                    }
                }
                review.faces.push(face);
                if let Some(cb) = face_done.as_deref_mut()
                    && let Some(last) = review.faces.last()
                {
                    cb(last, review.faces.len(), used_faces_total);
                }
            }

            if !copy_fonts {
                if is_new_font {
                    review.found_count += 1;
                }
                continue;
            }
            let Ok(probe_ok) = &probe else {
                block_for(&mut review.found, fn_name, BlockHeader::FoundDot)
                    .warnings
                    .push(Note::new(NoteKind::CannotGetContents, fn_name));
                if is_new_font {
                    review.not_found_count += 1;
                }
                continue;
            };
            let Some(base) = base else {
                block_for(&mut review.found, fn_name, BlockHeader::FoundDot)
                    .warnings
                    .push(Note::new(NoteKind::CannotFindInFolder, fn_name));
                review.not_found_count += 1;
                continue;
            };
            let font = probe_ok.fonts.iter().find(|f| f.sha256 == base.sha256);
            let Some(font) = font.filter(|f| f.bytes.as_ref().is_some_and(|b| !b.is_empty()))
            else {
                block_for(&mut review.found, fn_name, BlockHeader::FoundDot)
                    .warnings
                    .push(Note::new(NoteKind::CannotGetContents, fn_name));
                if is_new_font {
                    review.not_found_count += 1;
                }
                continue;
            };
            if fontnames.insert(font.sha256.clone()) {
                let mut file = CollectedFile {
                    family: fn_name.clone(),
                    bytes: font.bytes.clone(),
                    sha256: font.sha256.clone(),
                    faces: font.faces.clone(),
                    ..CollectedFile::default()
                };
                name_file(
                    &mut file,
                    font,
                    probe_ok,
                    &faces,
                    self.read.as_ref(),
                    action == CollectorAction::LinkToFolder,
                );
                if is_given(&file.path) && !Path::new(&file.path).is_file() {
                    file.path.clear();
                }
                let flc = block_for(&mut review.found, fn_name, BlockHeader::FoundDot);
                flc.infos
                    .push(Note::new(NoteKind::FoundFile, fn_name).with_a(file.shown.clone()));
                let shown_clone = file.shown.clone();
                let path_nonempty = !file.path.is_empty();
                review.files.push(file);

                if let Some(ext_bytes) = shown_clone.as_bytes().last_chunk::<3>()
                    && shown_clone.len() > 3
                    && (ext_bytes.eq_ignore_ascii_case(b"pfm")
                        || ext_bytes.eq_ignore_ascii_case(b"pfb"))
                {
                    let is_pfm = ext_bytes.eq_ignore_ascii_case(b"pfm");
                    let repl = match (is_pfm, ext_bytes[2].is_ascii_uppercase()) {
                        (true, true) => "PFB",
                        (true, false) => "pfb",
                        (false, true) => "PFM",
                        (false, false) => "pfm",
                    };
                    let partner = format!("{}{repl}", &shown_clone[..shown_clone.len() - 3]);
                    flc.infos
                        .push(Note::new(NoteKind::FoundFile, fn_name).with_a(partner.clone()));
                    let bytes = self.read.as_ref().and_then(|r| r(&partner));
                    let pair_path = if path_nonempty && bytes.is_some() {
                        partner.clone()
                    } else {
                        String::new()
                    };
                    review.files.push(CollectedFile {
                        family: fn_name.clone(),
                        name: file_basename(&partner),
                        shown: partner.clone(),
                        path: pair_path,
                        sha256: format!("type1:{partner}"),
                        bytes,
                        faces: Vec::new(),
                    });
                }
            }
        }

        if copy_fonts {
            for &(ri, fi) in &union_indices {
                let from_col = &rendered[ri].1;
                let font = &from_col.fonts[fi];
                if !fontnames.insert(font.sha256.clone()) {
                    continue;
                }
                let mut rfile = RendererFile {
                    sha256: font.sha256.clone(),
                    faces: font.faces.clone(),
                    ..RendererFile::default()
                };
                for sel in &from_col.selections {
                    if sel.sha256 != font.sha256 {
                        continue;
                    }
                    if rfile.family.is_empty() {
                        rfile.family = sel.requested_family.clone();
                    }
                    if sel.stage == SelectionStage::Requested
                        && sel.code == 0
                        && sel.name_match == NameMatch::None
                    {
                        add_unique(
                            &mut rfile.roles,
                            format!("substitute for {}", sel.requested_family),
                        );
                    }
                }
                for r in &font.roles {
                    if let Some(rest) = r.strip_prefix("requested ")
                        && rfile
                            .roles
                            .iter()
                            .any(|existing| existing == &format!("substitute for {rest}"))
                    {
                        continue;
                    }
                    add_unique(&mut rfile.roles, r.clone());
                }
                let mut named = CollectedFile::default();
                name_file(
                    &mut named,
                    font,
                    from_col,
                    &faces,
                    self.read.as_ref(),
                    false,
                );
                rfile.shown = named.shown;
                if rfile.family.is_empty() {
                    rfile.family = named.name;
                }
                let role_str = rfile.roles.join(", ");
                let b = if let Some(nf) = review.not_found.get_mut(&rfile.family) {
                    nf
                } else {
                    block_for(&mut review.found, &rfile.family, BlockHeader::FoundDot)
                };
                b.infos.push(
                    Note::new(NoteKind::RendererFile, &rfile.family)
                        .with_a(rfile.shown.clone())
                        .with_b(role_str),
                );
                review.renderer_files.push(rfile);
            }
        }

        {
            let mut seen: BTreeMap<String, String> = BTreeMap::new();
            for file in &review.files {
                if file.bytes.as_ref().is_none_or(|b| b.is_empty()) {
                    continue;
                }
                let key = file.name.to_lowercase();
                if let Some(prev_sha) = seen.get(&key) {
                    if prev_sha != &file.sha256 && !review.name_clashes.contains(&file.name) {
                        review.name_clashes.push(file.name.clone());
                    }
                } else {
                    seen.insert(key, file.sha256.clone());
                }
            }
        }

        for file in &mut review.files {
            for &(ri, fi) in &union_indices {
                let f = &rendered[ri].1.fonts[fi];
                if f.sha256 == file.sha256 {
                    for &face in &f.faces {
                        add_unique(&mut file.faces, face);
                    }
                }
            }
        }

        if copy_fonts {
            for (tab, col, doc_idx) in &rendered {
                if is_cancelled() {
                    return Err(FontError::Cancelled);
                }
                let mut collected = col.clone();
                collected.fonts.clear();
                for file in &review.files {
                    if file.bytes.as_ref().is_none_or(|b| b.is_empty()) {
                        continue;
                    }
                    collected.fonts.push(CollectedFont {
                        sha256: file.sha256.clone(),
                        bytes: file.bytes.clone(),
                        name: file.name.clone(),
                        path: String::new(),
                        attachment: String::new(),
                        roles: Vec::new(),
                        faces: file.faces.clone(),
                    });
                }
                let check = self
                    .fonts
                    .verify_reimport(&documents[*doc_idx].script, &collected, "");
                let mut status = ReimportStatus {
                    tab: *tab,
                    frames: collected.frame_hashes.len(),
                    identical: false,
                    differing_frames: Vec::new(),
                };
                if let Ok(ok) = check {
                    status.identical = ok.identical;
                    status.differing_frames = ok.differing_frames;
                }
                review.reimports.push(status);
            }
        }

        review.not_found_count += review.not_found.len() as i32;
        for (family, block) in &mut review.not_found {
            if s.chars.get(family).is_none_or(BTreeSet::is_empty) {
                block
                    .warnings
                    .push(Note::new(NoteKind::UnusedStyle, family).with_flag(false));
                review.not_found_count -= 1;
                continue;
            }
            let mut face = UsedFace {
                family: family.clone(),
                status: UsedFaceStatus::Missing,
                ..UsedFace::default()
            };
            if let Some(uses) = s.family_uses.get(family).filter(|u| !u.is_empty()) {
                face.lines = uses.len() as i32;
                face.first_use = *uses.iter().next().unwrap_or(&(0, 0));
                face.sample_lines = uses
                    .iter()
                    .filter_map(|&(_, line)| usize::try_from(line).ok().map(|i| i + 1))
                    .collect::<BTreeSet<_>>()
                    .into_iter()
                    .take(5)
                    .collect();
            }
            review.faces.push(face);
        }

        Ok(review)
    }

    pub fn result(&self, review: &CollectorReview) -> CollectorResult {
        CollectorResult {
            found: review.found.clone(),
            not_found: review.not_found.clone(),
            found_count: review.found_count,
            not_found_count: review.not_found_count,
            all_glyphs: review.all_glyphs,
            complete: review.complete(),
            ..CollectorResult::default()
        }
    }

    pub fn apply(
        &self,
        review: &CollectorReview,
        output: &mut dyn CollectorOutput,
        acknowledged_incomplete: bool,
        cancel: Option<&AtomicBool>,
    ) -> CollectorResult {
        let mut r = self.result(review);
        if review.action == CollectorAction::Check || review.retrieve_failed {
            return r;
        }
        if !review.complete() && !acknowledged_incomplete {
            r.refused = true;
            r.complete = false;
            return r;
        }
        if review.files.is_empty() {
            return r;
        }
        if !output.open() {
            r.path_not_available = true;
            r.cannot_create_folder = output.folder_failed();
            r.complete = false;
            return r;
        }
        let zip = review.action == CollectorAction::Zip;
        let attach = review.action == CollectorAction::Attach;
        // MUST KILL: a folder is labelled incomplete before writing and unlabelled only once complete.
        if !zip && !attach {
            let text = format!(
                "{}Writing was not finished.\n",
                Self::label_text(review, None)
            );
            r.labelled = output.label(&text);
        }
        for file in &review.files {
            if cancel.is_some_and(|flag| flag.load(Ordering::Relaxed)) {
                r.cancelled = true;
                break;
            }
            let linking = review.action == CollectorAction::LinkToFolder && !file.path.is_empty();
            let ok = if linking {
                output.link(&file.name, &file.path)
            } else {
                file.bytes
                    .as_ref()
                    .is_some_and(|b| output.put(&file.name, b))
            };
            let block = if let Some(found) = r.found.get_mut(&file.family) {
                found
            } else {
                block_for(&mut r.not_found, &file.family, BlockHeader::NotFound)
            };
            if ok {
                let kind = if linking {
                    NoteKind::Linked
                } else if zip {
                    NoteKind::AddedToArchive
                } else if attach {
                    NoteKind::Attached
                } else {
                    NoteKind::Copied
                };
                block
                    .infos
                    .push(Note::new(kind, &file.family).with_a(file.name.clone()));
                r.found_count += 1;
                if linking {
                    r.linked_count += 1;
                }
            } else {
                let kind = if linking {
                    NoteKind::CannotLink
                } else if zip {
                    NoteKind::CannotZip
                } else if attach {
                    NoteKind::CannotAttach
                } else {
                    NoteKind::CannotCopy
                };
                block
                    .warnings
                    .push(Note::new(kind, &file.family).with_a(file.name.clone()));
                r.not_copied_count += 1;
            }
        }
        r.complete = !r.cancelled && review.complete() && r.not_copied_count == 0;
        if attach {
            if r.cancelled {
                output.discard();
                return r;
            }
            r.written = output.commit();
            if !r.written {
                refuse_all(&mut r, NoteKind::Attached, NoteKind::CannotAttach);
            }
        } else if zip {
            if r.cancelled {
                output.discard();
                return r;
            }
            if !r.complete {
                r.labelled = output.label(&Self::label_text(review, Some(&r)));
            }
            r.written = output.commit();
            if !r.written {
                r.labelled = false;
                refuse_all(&mut r, NoteKind::AddedToArchive, NoteKind::CannotZip);
            }
        } else {
            r.written = true;
            if r.complete {
                r.labelled = !output.unlabel();
            } else {
                r.labelled = output.label(&Self::label_text(review, Some(&r)));
            }
        }
        r
    }

    pub fn label_text(review: &CollectorReview, result: Option<&CollectorResult>) -> String {
        let mut s = String::from("HikariSub font collection: INCOMPLETE\n\n");
        if !review.complete() {
            s.push_str(
                "These fonts do not reproduce the subtitles on their own. Do not treat this collection as complete.\n\n",
            );
        }
        let push_list = |s: &mut String, title: &str, items: &[String]| {
            if items.is_empty() {
                return;
            }
            s.push_str(title);
            for item in items {
                s.push_str("  ");
                s.push_str(item);
                s.push('\n');
            }
        };
        let not_found: Vec<String> = review.not_found.keys().cloned().collect();
        push_list(&mut s, "Fonts not found:\n", &not_found);
        let tabs: Vec<String> = review
            .unrendered
            .iter()
            .map(|t| format!("tab {}", t + 1))
            .collect();
        push_list(&mut s, "Documents the renderer could not read:\n", &tabs);
        push_list(
            &mut s,
            "Families the renderer did not find:\n",
            &review.missing_families,
        );
        push_list(
            &mut s,
            "Families answered by a font of another name:\n",
            &review.substituted_families,
        );
        let missing_codes: Vec<String> = review
            .missing_glyphs
            .iter()
            .copied()
            .map(code_name)
            .collect();
        push_list(&mut s, "Characters no font has:\n", &missing_codes);
        let fallback_codes: Vec<String> = review
            .fallback_glyphs
            .iter()
            .copied()
            .map(code_name)
            .collect();
        push_list(
            &mut s,
            "Characters drawn by a fallback font of this computer:\n",
            &fallback_codes,
        );
        let roles: Vec<String> = review
            .renderer_files
            .iter()
            .map(|f| format!("{} ({}), not collected", f.shown, f.roles.join(", ")))
            .collect();
        push_list(&mut s, "Files the renderer used in another role:\n", &roles);
        let frames: Vec<String> = review
            .reimports
            .iter()
            .filter(|r| !r.identical)
            .map(|r| {
                format!(
                    "tab {}: {} of {} frames differ",
                    r.tab + 1,
                    r.differing_frames.len(),
                    r.frames
                )
            })
            .collect();
        push_list(
            &mut s,
            "Rendering with the collected fonts alone:\n",
            &frames,
        );
        push_list(
            &mut s,
            "Different fonts with the same file name (only one is kept in a folder):\n",
            &review.name_clashes,
        );
        if !review.all_glyphs {
            s.push_str("Some fonts do not contain all glyphs used in the text.\n");
        }
        if let Some(res) = result {
            let mut failed = Vec::new();
            for map in [&res.found, &res.not_found] {
                for block in map.values() {
                    for w in &block.warnings {
                        if matches!(
                            w.kind,
                            NoteKind::CannotCopy | NoteKind::CannotZip | NoteKind::CannotLink
                        ) {
                            failed.push(w.a.clone());
                        }
                    }
                }
            }
            push_list(&mut s, "Fonts that could not be written:\n", &failed);
            if res.cancelled {
                s.push_str("Writing was cancelled.\n");
            }
        }
        s
    }
}

fn refuse_all(r: &mut CollectorResult, done: NoteKind, failed: NoteKind) {
    for blocks in [&mut r.found, &mut r.not_found] {
        for block in blocks.values_mut() {
            let mut remaining = Vec::with_capacity(block.infos.len());
            for info in block.infos.drain(..) {
                if info.kind == done {
                    block
                        .warnings
                        .push(Note::new(failed, info.family).with_a(info.a));
                    r.found_count -= 1;
                    r.not_copied_count += 1;
                } else {
                    remaining.push(info);
                }
            }
            block.infos = remaining;
        }
    }
    r.complete = false;
}
