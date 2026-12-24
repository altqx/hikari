use crate::compile::{SOURCE_STAMP_KEY, ass_uu_decode, hex_lower, is_generated_link};
use crate::diagnostics::{HssDiagnostic, HssDiagnosticKind, HssPosition, HssSeverity};
use crate::id::{HssId, IdError};
use crate::model::{
    AssBlock, AssExtraDataEntry, BlockMeta, CURRENT_VERSION, Collisions, GraphBlock, GroupBlock,
    HashedFile, HssBlock, HssDocument, HssHeader, KaraokeBlock, KaraokeTag, LineBlock, NoteBlock,
    RUN_ORDER_VERSION, StyleBlock, TemplateBlock, TemplateClass, TemplateKind, TemplateLoop,
    TemplaterKind,
};
use crate::script_paths::{script_paths_of, unmarked_script_paths};
use crate::time::{canonical_ass_colour, extract_episode_from_filename, parse_hss_number};
use crate::tool_info::{qc_note_of, srv3_of};
use hikari_ass::{KARA_FROM_KEY, load_ass};
use hikari_subtitle::{
    AttachmentKind, Extradata, GroupMarker, Line, LineFields, LineView, Record, Section,
    SectionKind, StyleRecord, TextEncoding, names_windows_device,
};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::sync::Arc;

/// Options for importing an `.ass` file into a `.hss` document.
#[derive(Debug, Clone, Default)]
pub struct ImportOptions<'a> {
    pub source_filename: Option<&'a str>,
    pub seed: Option<HssId>,
    /// Keeps karaoke, template, code and graph Lines as Lines instead of making blocks of them.
    pub generators_as_lines: bool,
}

/// Decoded `[Fonts]` or `[Graphics]` attachment returned to the caller to persist outside L0.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ImportedAttachment {
    pub kind: AttachmentKind,
    pub name: String,
    pub rel_path: String,
    pub sha256_hex: String,
    pub bytes: Vec<u8>,
}

/// Error returned when importing an `.ass` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportError {
    IdGeneration(IdError),
}

impl fmt::Display for ImportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::IdGeneration(err) => write!(f, "failed to generate block id: {err}"),
        }
    }
}

impl std::error::Error for ImportError {}

impl From<IdError> for ImportError {
    fn from(value: IdError) -> Self {
        Self::IdGeneration(value)
    }
}

/// Result of importing an `.ass` byte slice into a `.hss` document.
#[derive(Debug, Clone)]
pub struct ImportedHss {
    pub document: HssDocument,
    pub attachments: Vec<ImportedAttachment>,
    pub diagnostics: Vec<HssDiagnostic>,
}

const VIEW_STATE_KEYS: [&str; 6] = [
    "Last Style Storage",
    "Export Encoding",
    "Video Zoom Percent",
    "Scroll Position",
    "Active Line",
    "Video Position",
];

/// Whether an ASS key holds view state, which `.hss` never stores.
pub fn is_view_state_key(key: &str) -> bool {
    VIEW_STATE_KEYS.iter().any(|k| key.eq_ignore_ascii_case(k))
}

/// Imports an `.ass` file according to `docs/formats/hss.md#ass-import`.
///
/// Performs no filesystem I/O; decoded `[Fonts]` and `[Graphics]` payloads are returned in
/// [`ImportedHss::attachments`] alongside their SHA-256 digests and relative paths.
pub fn import_ass(
    ass_bytes: &[u8],
    options: &ImportOptions<'_>,
) -> Result<ImportedHss, ImportError> {
    let loaded = load_ass(ass_bytes);
    let mut header = HssHeader::with_defaults();
    let mut diagnostics = Vec::new();
    let mut used_ids: HashSet<HssId> = HashSet::new();

    let seed = match &options.seed {
        Some(s) => s.clone(),
        None => next_unique_id(&mut used_ids)?,
    };
    used_ids.insert(seed.clone());
    header.seed = Some(seed);

    if let Some(filename) = options.source_filename {
        header.episode = extract_episode_from_filename(filename);
    }

    let mut ass_block = AssBlock::default();
    let mut notes: Vec<NoteBlock> = Vec::new();
    let mut srv3_by_style: HashMap<String, String> = HashMap::new();
    let mut default_templater = TemplaterKind::Aegisub;
    let mut play_res_x: Option<u32> = None;
    let mut play_res_y: Option<u32> = None;
    let mut layout_res_x: Option<u32> = None;
    let mut layout_res_y: Option<u32> = None;
    let mut cps_warn: Option<u32> = None;
    let mut cps_err: Option<u32> = None;
    let mut video_ar_mode: Option<i64> = None;
    let mut video_ar_value: Option<f64> = None;

    let mut styles: Vec<StyleBlock> = Vec::new();
    let mut seen_styles: HashSet<String> = HashSet::new();
    let mut attachments: Vec<ImportedAttachment> = Vec::new();

    for section in &loaded.document.sections {
        match section.kind {
            SectionKind::ScriptInfo => {
                for rec in section.records.iter() {
                    if let Record::Property(prop) = rec {
                        let key = String::from_utf8_lossy(&prop.key).trim().to_owned();
                        let val = String::from_utf8_lossy(&prop.value).trim().to_owned();
                        if key.is_empty() || key.starts_with(';') {
                            continue;
                        }
                        if key.eq_ignore_ascii_case("ScriptType")
                            || key.eq_ignore_ascii_case(SOURCE_STAMP_KEY)
                            || is_view_state_key(&key)
                        {
                            continue;
                        }
                        if key.eq_ignore_ascii_case("Title") {
                            header.title = Some(val);
                        } else if key.eq_ignore_ascii_case("Original Script") {
                            header.original_script = Some(val);
                        } else if key.eq_ignore_ascii_case("Original Translation") {
                            header.original_translation = Some(val);
                        } else if key.eq_ignore_ascii_case("Original Editing") {
                            header.original_editing = Some(val);
                        } else if key.eq_ignore_ascii_case("Original Timing") {
                            header.original_timing = Some(val);
                        } else if key.eq_ignore_ascii_case("Synch Point") {
                            header.synch_point = Some(val);
                        } else if key.eq_ignore_ascii_case("Script Updated By") {
                            header.updated_by = Some(val);
                        } else if key.eq_ignore_ascii_case("Update Details") {
                            header.update_details = Some(val);
                        } else if key.eq_ignore_ascii_case("PlayResX") {
                            play_res_x = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("PlayResY") {
                            play_res_y = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("LayoutResX") {
                            layout_res_x = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("LayoutResY") {
                            layout_res_y = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("WrapStyle") {
                            if let Ok(w) = val.parse::<u8>()
                                && w <= 3
                            {
                                header.wrap = w;
                            }
                        } else if key.eq_ignore_ascii_case("ScaledBorderAndShadow") {
                            header.scaled_border = !val.eq_ignore_ascii_case("no");
                        } else if key.eq_ignore_ascii_case("YCbCr Matrix") {
                            header.ycbcr = Some(val);
                        } else if key.eq_ignore_ascii_case("Collisions") {
                            header.collisions = if val.eq_ignore_ascii_case("reverse") {
                                Collisions::Reverse
                            } else {
                                Collisions::Normal
                            };
                        } else if key.eq_ignore_ascii_case("Kerning") {
                            header.kerning = Some(val.eq_ignore_ascii_case("yes"));
                        } else if key.eq_ignore_ascii_case("Timer") {
                            header.timer = parse_hss_number(&val);
                        } else if key.eq_ignore_ascii_case("Hikari CPS Warning") {
                            cps_warn = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("Hikari CPS Error") {
                            cps_err = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("Hikari Line Length") {
                            header.line_length = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("Hikari Max Lines") {
                            header.max_lines = val.parse().ok();
                        } else if key.eq_ignore_ascii_case("Honya Project") {
                            header.honya = Some(val);
                        } else if key.eq_ignore_ascii_case("Karaoke Templater") {
                            default_templater = match val.to_ascii_lowercase().as_str() {
                                "karaok" => TemplaterKind::Karaok,
                                "0x539" => TemplaterKind::Ox539,
                                "hikari" => TemplaterKind::Hikari,
                                _ => TemplaterKind::Aegisub,
                            };
                            if options.generators_as_lines {
                                ass_block.info.push(format!("{key}: {val}"));
                            }
                        } else if let Some((style, options)) = srv3_of(&key, &val) {
                            srv3_by_style.insert(style, options);
                        } else if let Some(note) = qc_note_of(&key, &val) {
                            notes.push(note.into_block(next_unique_id(&mut used_ids)?));
                        } else {
                            ass_block.info.push(format!("{key}: {val}"));
                        }
                    }
                }
            }
            SectionKind::Styles | SectionKind::SsaStyles => {
                for rec in section.records.iter() {
                    if let Record::Style(st) = rec {
                        let name = String::from_utf8_lossy(&st.name).into_owned();
                        if !seen_styles.insert(name.clone()) {
                            styles.retain(|style| style.name != name);
                            diagnostics.push(HssDiagnostic {
                                severity: HssSeverity::Warning,
                                kind: HssDiagnosticKind::DuplicateStyle { name },
                                pos: HssPosition::default(),
                                excerpt: String::new(),
                            });
                        }
                        styles.push(StyleBlock::from_ass_style_record(st));
                    }
                }
            }
            SectionKind::Fonts => {
                decode_embedded_section(
                    section,
                    &loaded.document.source,
                    AttachmentKind::Font,
                    "fontname:",
                    &mut attachments,
                    &mut header.font_files,
                );
            }
            SectionKind::Graphics => {
                decode_embedded_section(
                    section,
                    &loaded.document.source,
                    AttachmentKind::Graphic,
                    "filename:",
                    &mut attachments,
                    &mut header.graphic_files,
                );
            }
            SectionKind::Hikari
            | SectionKind::AegisubExtradata
            | SectionKind::Events
            | SectionKind::Preamble
            | SectionKind::Cues => {}
            SectionKind::Unknown => {
                let hdr = String::from_utf8_lossy(&section.header).trim().to_owned();
                if hdr.eq_ignore_ascii_case("[Aegisub Project Garbage]") {
                    for rec in section.records.iter() {
                        let (k, v) = match rec {
                            Record::Property(p) => (
                                String::from_utf8_lossy(&p.key).trim().to_owned(),
                                String::from_utf8_lossy(&p.value).trim().to_owned(),
                            ),
                            Record::Opaque(o) => {
                                let raw = opaque_bytes(o, &loaded.document.source);
                                let line = String::from_utf8_lossy(raw);
                                let Some((k, v)) = line.split_once(':') else {
                                    continue;
                                };
                                (k.trim().to_owned(), v.trim().to_owned())
                            }
                            _ => continue,
                        };
                        if k.eq_ignore_ascii_case("Video File") {
                            header.video = Some(normalize_rel_slashes(&v));
                        } else if k.eq_ignore_ascii_case("Audio File") {
                            header.audio = Some(normalize_rel_slashes(&v));
                        } else if k.eq_ignore_ascii_case("Keyframes File") {
                            header.keyframes = Some(normalize_rel_slashes(&v));
                        } else if k.eq_ignore_ascii_case("Timecodes File") {
                            header.timecodes = Some(normalize_rel_slashes(&v));
                        } else if k.eq_ignore_ascii_case("Automation Scripts") {
                            header.automation.extend(script_paths_of(&v));
                            diagnostics.extend(unmarked_script_paths(&v).into_iter().map(|path| {
                                HssDiagnostic {
                                    severity: HssSeverity::Info,
                                    pos: HssPosition::default(),
                                    excerpt: path.clone(),
                                    kind: HssDiagnosticKind::ScriptFoundByImport { path },
                                }
                            }));
                        } else if k.eq_ignore_ascii_case("Export Filters") {
                            for item in v.split('|').map(str::trim).filter(|s| !s.is_empty()) {
                                header.export_steps.push(item.to_owned());
                            }
                        } else if k.eq_ignore_ascii_case("Video AR Mode") {
                            video_ar_mode = v.parse().ok();
                        } else if k.eq_ignore_ascii_case("Video AR Value") {
                            video_ar_value = parse_hss_number(&v);
                        }
                    }
                } else if let Some(body) = section_body(section, &loaded.document.source) {
                    ass_block.sections.push(body);
                }
            }
        }
    }

    if let (Some(w), Some(h)) = (play_res_x, play_res_y) {
        header.playres = Some((w, h));
    }
    if let (Some(w), Some(h)) = (layout_res_x, layout_res_y) {
        header.layoutres = Some((w, h));
    }
    if let (Some(w), Some(e)) = (cps_warn, cps_err) {
        header.cps = Some((w, e));
    }
    if video_ar_mode == Some(4) {
        header.video_aspect = video_ar_value;
    }

    for st in &mut styles {
        if let Some(srv3) = srv3_by_style.remove(&st.name) {
            st.srv3 = Some(srv3);
        }
    }

    let raw_lines: Vec<_> = loaded.document.lines().collect();

    let sung = KaraokeSources::of(raw_lines.iter().map(|line| line.view()));

    let mut group_blocks: Vec<GroupBlock> = Vec::new();
    let mut open_groups: Vec<Option<HssId>> = Vec::new();
    let mut fold_groups_by_id: HashMap<String, HssId> = HashMap::new();
    let mut content_blocks: Vec<HssBlock> = Vec::new();
    let mut template_blocks: Vec<TemplateBlock> = Vec::new();
    let mut graph_blocks: Vec<GraphBlock> = Vec::new();

    for line in raw_lines {
        let v = line.view();
        let effect = String::from_utf8_lossy(v.effect).trim().to_owned();
        let style = String::from_utf8_lossy(v.style).into_owned();
        let actor = String::from_utf8_lossy(v.actor).into_owned();
        let text = String::from_utf8_lossy(v.text).into_owned();

        open_groups.resize(line.group_depth(), None);
        let current_group = open_groups.last().cloned().flatten();
        if v.group == GroupMarker::Description {
            let gid = next_unique_id(&mut used_ids)?;
            let gname = if !text.is_empty() {
                text.clone()
            } else if !actor.is_empty() {
                actor.clone()
            } else {
                "Group".to_owned()
            };
            group_blocks.push(GroupBlock {
                id: gid.clone(),
                name: gname,
                parent: current_group,
                meta: BlockMeta::edited_default(),
            });
            open_groups.push(Some(gid));
            continue;
        }

        if !options.generators_as_lines && TemplateBlock::is_aegisub_line(&v) {
            let id = next_unique_id(&mut used_ids)?;
            template_blocks.push(TemplateBlock::from_aegisub_line(id, &v, default_templater));
            continue;
        }

        if !options.generators_as_lines
            && v.comment
            && let Some(gname) = effect.strip_prefix("graph ")
        {
            let gid = next_unique_id(&mut used_ids)?;
            let body = serde_json::from_str::<serde_json::Value>(&text)
                .map_or_else(|_| text.clone(), |graph| format!("{graph:#}"));
            let body = body.split('\n').map(ToOwned::to_owned).collect();
            graph_blocks.push(GraphBlock {
                id: gid,
                name: gname.trim().to_owned(),
                style: if style.is_empty() { None } else { Some(style) },
                seed: None,
                body,
                meta: BlockMeta::edited_default(),
            });
            continue;
        }

        if !options.generators_as_lines && sung.has(&v) {
            let kid = next_unique_id(&mut used_ids)?;
            content_blocks.push(HssBlock::Karaoke(KaraokeBlock {
                style,
                layer: v.layer,
                actor,
                margin_left: v.margin_left,
                margin_right: v.margin_right,
                margin_vertical: v.margin_vertical,
                group: current_group,
                comment: sung.is_comment(&v),
                kanji_skip: line.extra().any(|(k, _)| k == b"_hikari_kanji_skip"),
                ..KaraokeBlock::from_source_text(kid, v.start, v.end, &text)
            }));
            continue;
        }

        if line.extra().any(|(k, _)| k == KARA_FROM_KEY)
            && (effect == "fx" || effect.starts_with("fx "))
        {
            let lid = next_unique_id(&mut used_ids)?;
            let block = line_from_ass(
                lid,
                line,
                current_group.as_ref(),
                &mut group_blocks,
                &mut fold_groups_by_id,
                &mut ass_block.data,
                &mut used_ids,
            )?;
            content_blocks.push(HssBlock::Line(block));
            continue;
        }

        let lid = next_unique_id(&mut used_ids)?;
        let block = line_from_ass(
            lid,
            line,
            current_group.as_ref(),
            &mut group_blocks,
            &mut fold_groups_by_id,
            &mut ass_block.data,
            &mut used_ids,
        )?;
        content_blocks.push(HssBlock::Line(block));
    }

    let mut blocks: Vec<HssBlock> = Vec::new();
    for s in styles {
        blocks.push(HssBlock::Style(s));
    }
    for g in group_blocks {
        blocks.push(HssBlock::Group(g));
    }
    blocks.extend(content_blocks);
    for n in notes {
        blocks.push(HssBlock::Note(n));
    }
    for t in template_blocks {
        blocks.push(HssBlock::Template(t));
    }
    for g in graph_blocks {
        blocks.push(HssBlock::Graph(g));
    }
    if !ass_block.info.is_empty() || !ass_block.data.is_empty() || !ass_block.sections.is_empty() {
        ass_block.meta.edited = true;
        blocks.push(HssBlock::Ass(ass_block));
    }

    header.meta.edited = true;
    let document = HssDocument {
        source: Arc::from([]),
        encoding: TextEncoding::Utf8,
        version: CURRENT_VERSION,
        read_only: Vec::new(),
        header,
        blocks,
    };

    Ok(ImportedHss {
        document,
        attachments,
        diagnostics,
    })
}

/// The `section:` lines that keep an unknown section, or `None` when its header has no brackets.
pub fn section_body<L: Clone>(section: &Section<L>, source: &[u8]) -> Option<Vec<String>> {
    let header = String::from_utf8_lossy(&section.header).trim().to_owned();
    if !header.starts_with('[') || !header.ends_with(']') {
        return None;
    }
    let mut body = vec![header];
    body.extend(section.records.iter().filter_map(|record| {
        let text = match record {
            Record::Opaque(o) => String::from_utf8_lossy(opaque_bytes(o, source)).into_owned(),
            Record::Property(p) => format!(
                "{}: {}",
                String::from_utf8_lossy(&p.key),
                String::from_utf8_lossy(&p.value)
            ),
            _ => return None,
        };
        (!text.is_empty()).then_some(text)
    }));
    Some(body)
}

fn next_unique_id(used: &mut HashSet<HssId>) -> Result<HssId, IdError> {
    loop {
        let candidate = HssId::generate()?;
        if used.insert(candidate.clone()) {
            return Ok(candidate);
        }
    }
}

fn normalize_rel_slashes(path: &str) -> String {
    path.replace('\\', "/")
}

fn opaque_bytes<'a>(o: &'a hikari_subtitle::OpaqueRecord, source: &'a [u8]) -> &'a [u8] {
    match &o.inserted {
        Some(bytes) => bytes.as_ref(),
        None => {
            if o.span.end() <= source.len() {
                &source[o.span.offset..o.span.end()]
            } else {
                &[]
            }
        }
    }
}

fn decode_embedded_section(
    section: &hikari_subtitle::Section<hikari_subtitle::SharedLine>,
    source: &[u8],
    kind: AttachmentKind,
    prefix: &str,
    attachments: &mut Vec<ImportedAttachment>,
    header_files: &mut Vec<HashedFile>,
) {
    let mut current_name: Option<String> = None;
    let mut current_lines: Vec<Vec<u8>> = Vec::new();

    let flush = |name: Option<String>,
                 lines: &mut Vec<Vec<u8>>,
                 attachments: &mut Vec<ImportedAttachment>,
                 header_files: &mut Vec<HashedFile>| {
        if let Some(n) = name {
            let slices: Vec<&[u8]> = lines.iter().map(Vec::as_slice).collect();
            let decoded = ass_uu_decode(&slices);
            let file = attachment_file(kind, &n, &decoded);
            attachments.push(ImportedAttachment {
                kind,
                name: file.path.rsplit('/').next().unwrap_or_default().to_owned(),
                rel_path: file.path.clone(),
                sha256_hex: file.sha256.clone(),
                bytes: decoded,
            });
            header_files.push(file);
        }
        lines.clear();
    };

    for rec in section.records.iter() {
        let raw_line: Vec<u8> = match rec {
            Record::Opaque(o) => opaque_bytes(o, source).to_vec(),
            Record::Property(p) => {
                let mut line = p.key.clone();
                line.extend_from_slice(b": ");
                line.extend_from_slice(&p.value);
                line
            }
            _ => continue,
        };
        let text = String::from_utf8_lossy(&raw_line);
        let trimmed = text.trim();
        if trimmed.is_empty() {
            continue;
        }
        if let Some(rest) = trimmed
            .strip_prefix(prefix)
            .or_else(|| trimmed.strip_prefix(&prefix.to_ascii_uppercase()))
        {
            flush(
                current_name.take(),
                &mut current_lines,
                attachments,
                header_files,
            );
            current_name = Some(rest.trim().to_owned());
        } else if current_name.is_some() {
            current_lines.push(trimmed.as_bytes().to_vec());
        }
    }
    flush(
        current_name.take(),
        &mut current_lines,
        attachments,
        header_files,
    );
}

/// Where a font or graphic goes beside the `.hss`, and its hash.
pub fn attachment_file(kind: AttachmentKind, name: &str, bytes: &[u8]) -> HashedFile {
    let folder = match kind {
        AttachmentKind::Font => "fonts",
        AttachmentKind::Graphic => "graphics",
    };
    let sha256 = hex_lower(&Sha256::digest(bytes));
    HashedFile {
        path: format!("{folder}/{}", sanitize_attachment_filename(name, &sha256)),
        sha256,
    }
}

fn sanitize_attachment_filename(raw: &str, digest: &str) -> String {
    let segment = raw.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let invalid = segment.is_empty()
        || segment.ends_with('.')
        || names_windows_device(segment)
        || segment
            .bytes()
            .any(|b| b < 0x20 || b":<>\"|?*".contains(&b));
    if invalid {
        format!("attachment-{}", &digest[..12.min(digest.len())])
    } else {
        segment.to_owned()
    }
}

impl StyleBlock {
    /// Reads a V4+ `Style:` record the way ASS import does.
    pub fn from_ass_style_record(st: &StyleRecord) -> Self {
        let get_str = |idx: usize| -> Option<String> {
            st.fields
                .get(idx)
                .map(|b| String::from_utf8_lossy(b).trim().to_owned())
        };
        let get_f64 =
            |idx: usize| -> Option<f64> { get_str(idx).and_then(|s| parse_hss_number(&s)) };
        let get_i64 = |idx: usize| -> Option<i64> { get_str(idx).and_then(|s| s.parse().ok()) };

        let raw_font = get_str(1).unwrap_or_default();
        let (vertical, font_name) = match raw_font.strip_prefix('@') {
            Some(stripped) => (true, stripped.to_owned()),
            None => (false, raw_font),
        };
        let mut block = StyleBlock::new(
            String::from_utf8_lossy(&st.name).into_owned(),
            get_f64(2).unwrap_or(48.0),
            if font_name.is_empty() {
                "Arial".to_owned()
            } else {
                font_name
            },
        );
        block.vertical = vertical;
        if let Some(c) = get_str(3).and_then(|s| canonical_ass_colour(&s)) {
            block.primary_colour = c;
        }
        if let Some(c) = get_str(4).and_then(|s| canonical_ass_colour(&s)) {
            block.secondary_colour = c;
        }
        if let Some(c) = get_str(5).and_then(|s| canonical_ass_colour(&s)) {
            block.outline_colour = c;
        }
        if let Some(c) = get_str(6).and_then(|s| canonical_ass_colour(&s)) {
            block.back_colour = c;
        }
        if let Some(bold) = get_i64(7) {
            if bold == -1 {
                block.bold = true;
            } else if bold != 0
                && let Ok(w) = i32::try_from(bold)
            {
                block.weight = Some(w);
            }
        }
        if let Some(it) = get_i64(8) {
            block.italic = it != 0;
        }
        if let Some(ul) = get_i64(9) {
            block.underline = ul != 0;
        }
        if let Some(so) = get_i64(10) {
            block.strikeout = so != 0;
        }
        if let Some(sx) = get_f64(11) {
            block.scale_x = sx;
        }
        if let Some(sy) = get_f64(12) {
            block.scale_y = sy;
        }
        if let Some(sp) = get_f64(13) {
            block.spacing = sp;
        }
        if let Some(an) = get_f64(14) {
            block.angle = an;
        }
        if let Some(bs) = get_i64(15).and_then(|v| i32::try_from(v).ok()) {
            block.border_style = bs;
        }
        if let Some(ol) = get_f64(16) {
            block.outline = ol;
        }
        if let Some(sh) = get_f64(17) {
            block.shadow = sh;
        }
        if let Some(al) = get_i64(18).and_then(|v| u8::try_from(v).ok()) {
            block.align = al;
        }
        if let Some(ml) = get_i64(19) {
            block.margin_left = ml;
        }
        if let Some(mr) = get_i64(20) {
            block.margin_right = mr;
        }
        if let Some(mv) = get_i64(21) {
            block.margin_vertical = mv;
        }
        if let Some(enc) = get_i64(22).and_then(|v| i32::try_from(v).ok()) {
            block.encoding = enc;
        }
        block.meta.edited = true;
        block
    }
}

fn line_from_ass(
    id: HssId,
    line: &hikari_subtitle::SharedLine,
    current_group: Option<&HssId>,
    group_blocks: &mut Vec<GroupBlock>,
    fold_groups: &mut HashMap<String, HssId>,
    ass_data: &mut Vec<AssExtraDataEntry>,
    used_ids: &mut HashSet<HssId>,
) -> Result<LineBlock, IdError> {
    let v = line.view();
    let mut group = current_group.cloned();
    let mut run_order = None;
    let mut plane = None;
    let mut motion_set = None;
    let mut motion_original = None;

    for (k, val) in line.extra() {
        let key_str = String::from_utf8_lossy(k).into_owned();
        let val_str = String::from_utf8_lossy(val).into_owned();
        match key_str.as_str() {
            "_hikari_tm_order" if val_str.starts_with(RUN_ORDER_VERSION) => {
                run_order = Some(val_str[RUN_ORDER_VERSION.len()..].to_owned());
            }
            "_aegi_perspective_ambient_plane" => {
                plane = Some(val_str);
            }
            "a-mo" => {
                let (uuid, orig) = parse_amo_extradata(&val_str);
                motion_set = uuid;
                motion_original = orig;
            }
            "_aegi_folddata" => {
                if let Some(fold_name) = parse_fold_name(&val_str) {
                    let gid = if let Some(existing) = fold_groups.get(&fold_name) {
                        existing.clone()
                    } else {
                        let fresh = next_unique_id(used_ids)?;
                        group_blocks.push(GroupBlock {
                            id: fresh.clone(),
                            name: fold_name.clone(),
                            parent: None,
                            meta: BlockMeta::edited_default(),
                        });
                        fold_groups.insert(fold_name, fresh.clone());
                        fresh
                    };
                    if group.is_none() {
                        group = Some(gid);
                    }
                }
            }
            _ if is_generated_link(k) => {}
            _ => {
                ass_data.push(AssExtraDataEntry::encode(
                    id.clone(),
                    &Extradata {
                        key: k.to_vec(),
                        value: val.to_vec(),
                    },
                ));
            }
        }
    }

    let mut block = LineBlock {
        id,
        start: v.start,
        end: v.end,
        style: String::from_utf8_lossy(v.style).into_owned(),
        layer: v.layer,
        actor: String::from_utf8_lossy(v.actor).into_owned(),
        speaker: None,
        effect: String::from_utf8_lossy(v.effect).into_owned(),
        margin_left: v.margin_left,
        margin_right: v.margin_right,
        margin_vertical: v.margin_vertical,
        group,
        comment: v.comment,
        bookmark: v.bookmark,
        hidden: v.visibility == hikari_subtitle::LineVisibility::Hidden
            && !line.is_in_closed_group(),
        forced: false,
        sound: false,
        status: None,
        origin: None,
        source: if !v.translation.is_empty() {
            Some(String::from_utf8_lossy(v.text).into_owned())
        } else {
            None
        },
        run_order,
        plane,
        motion_set,
        motion_original,
        text_format: None,
        text: if !v.translation.is_empty() {
            String::from_utf8_lossy(v.translation).into_owned()
        } else {
            String::from_utf8_lossy(v.text).into_owned()
        },
        meta: BlockMeta::edited_default(),
    };
    if block.style.is_empty() {
        block.style = "Default".to_owned();
    }
    Ok(block)
}

fn parse_amo_extradata(raw: &str) -> (Option<String>, Option<String>) {
    let set: serde_json::Value = serde_json::from_str(raw).unwrap_or_default();
    let text = |key: &str| Some(set.get(key)?.as_str()?.to_owned());
    let whole = Some(raw.trim().to_owned()).filter(|raw| !raw.is_empty());
    (text("uuid").or(whole), text("originalText"))
}

fn parse_fold_name(folddata: &str) -> Option<String> {
    let parts: Vec<&str> = folddata.split(';').collect();
    if parts.len() >= 3 && !parts[2].is_empty() {
        Some(parts[2].to_owned())
    } else {
        None
    }
}

fn is_template_word(word: &str) -> bool {
    let word = word.to_ascii_lowercase();
    TemplateClass::parse(&word).is_some()
        || matches!(
            word.as_str(),
            "all"
                | "keeptags"
                | "notext"
                | "noblank"
                | "multi"
                | "nok0"
                | "keepspace"
                | "nomerge"
                | "prefix"
                | "loop"
                | "repeat"
                | "fx"
                | "fxgroup"
                | "if"
                | "unless"
                | "style"
        )
}

impl TemplateBlock {
    /// Whether `line` is a template or code Line of Aegisub's karaoke templaters.
    pub fn is_aegisub_line(line: &LineView<'_>) -> bool {
        let effect = String::from_utf8_lossy(line.effect);
        line.comment && matches!(effect.split_whitespace().next(), Some("template" | "code"))
    }

    /// The template of an Aegisub Comment Line, which a `.hss` runs with `templater`.
    pub fn from_aegisub_line(id: HssId, line: &LineView<'_>, templater: TemplaterKind) -> Self {
        let text = |bytes| String::from_utf8_lossy(bytes);
        parse_template_comment(
            id,
            &text(line.effect),
            &text(line.style),
            &text(line.actor),
            line.layer,
            &text(line.text),
            templater,
        )
    }

    /// Takes over what the user changed in `line`, which was the Line at `index` of
    /// [`Self::aegisub_lines`]. A newline in its text starts a new body line.
    pub fn set_aegisub_line(&mut self, index: usize, line: &Line) {
        let Some(was) = self.aegisub_lines().into_iter().nth(index) else {
            return;
        };
        let read = Self::from_aegisub_line(self.id.clone(), &line.view(), self.templater);
        if line.effect != was.effect {
            let shown = Self::from_aegisub_line(self.id.clone(), &was.view(), self.templater);
            let name = if read.name == shown.name {
                self.name.take()
            } else {
                read.name
            };
            let styles = if read.all || self.styles.is_empty() {
                read.styles
            } else {
                std::mem::take(&mut self.styles)
            };
            *self = Self {
                id: self.id.clone(),
                name,
                styles,
                actors: std::mem::take(&mut self.actors),
                layer: self.layer,
                seed: self.seed.take(),
                body: std::mem::take(&mut self.body),
                meta: std::mem::take(&mut self.meta),
                ..read
            };
        }
        if line.style != was.style {
            let style = String::from_utf8_lossy(&line.style).into_owned();
            match self.styles.get_mut(index) {
                Some(changed) => *changed = style,
                None if !self.all => self.styles.push(style),
                None => {}
            }
        }
        if line.text != was.text {
            let text = String::from_utf8_lossy(&line.text);
            self.body = text.split('\n').map(ToOwned::to_owned).collect();
        }
        self.layer = line.layer.value;
    }
}

fn parse_template_comment(
    id: HssId,
    effect: &str,
    style: &str,
    actor: &str,
    layer: i64,
    text: &str,
    default_templater: TemplaterKind,
) -> TemplateBlock {
    let tokens: Vec<&str> = effect.split_whitespace().collect();
    let kind = if tokens
        .first()
        .is_some_and(|t| t.eq_ignore_ascii_case("code"))
    {
        TemplateKind::Code
    } else {
        TemplateKind::Template
    };
    let mut class = None;
    let mut name = None;
    let mut all = false;
    let mut keeptags = false;
    let mut notext = false;
    let mut noblank = false;
    let mut multi = false;
    let mut char_flag = false;
    let mut nok0 = false;
    let mut keepspace = false;
    let mut nomerge = false;
    let mut prefix = false;
    let mut loops = Vec::new();
    let mut fx = None;
    let mut fxgroup = None;
    let mut if_cond = None;
    let mut unless_cond = None;
    let mut extra_tokens = Vec::new();

    let mut i = 1usize;
    while i < tokens.len() {
        let word = tokens[i].to_ascii_lowercase();
        match word.as_str() {
            "char" if class.is_some() => char_flag = true,
            "syl" if class == Some(TemplateClass::Char) => {
                class = Some(TemplateClass::Syl);
                char_flag = true;
            }
            other if class.is_none() && TemplateClass::parse(other).is_some() => {
                class = TemplateClass::parse(other);
                let takes_name = kind == TemplateKind::Template
                    && matches!(other, "line" | "pre-line" | "lword" | "lsyl" | "lchar");
                if takes_name
                    && let Some(next) = tokens.get(i + 1)
                    && !is_template_word(next)
                {
                    name = Some((*next).to_owned());
                    i += 1;
                }
            }
            "all" => all = true,
            "keeptags" => keeptags = true,
            "notext" => notext = true,
            "noblank" => noblank = true,
            "multi" => multi = true,
            "nok0" => nok0 = true,
            "keepspace" => keepspace = true,
            "nomerge" => nomerge = true,
            "prefix" => prefix = true,
            "loop" | "repeat" => {
                if let Some(next) = tokens.get(i + 1) {
                    if let Ok(count) = next.parse::<u32>() {
                        loops.push(TemplateLoop { name: None, count });
                        i += 1;
                    } else if let Some(cnt_tok) = tokens.get(i + 2)
                        && let Ok(count) = cnt_tok.parse::<u32>()
                    {
                        loops.push(TemplateLoop {
                            name: Some((*next).to_owned()),
                            count,
                        });
                        i += 2;
                    } else {
                        extra_tokens.push(tokens[i]);
                    }
                } else {
                    extra_tokens.push(tokens[i]);
                }
            }
            "fx" => {
                if let Some(next) = tokens.get(i + 1) {
                    fx = Some((*next).to_owned());
                    i += 1;
                } else {
                    extra_tokens.push(tokens[i]);
                }
            }
            "fxgroup" => {
                if let Some(next) = tokens.get(i + 1) {
                    fxgroup = Some((*next).to_owned());
                    i += 1;
                } else {
                    extra_tokens.push(tokens[i]);
                }
            }
            "if" => {
                if let Some(next) = tokens.get(i + 1) {
                    if_cond = Some((*next).to_owned());
                    i += 1;
                } else {
                    extra_tokens.push(tokens[i]);
                }
            }
            "unless" => {
                if let Some(next) = tokens.get(i + 1) {
                    unless_cond = Some((*next).to_owned());
                    i += 1;
                } else {
                    extra_tokens.push(tokens[i]);
                }
            }
            _ => extra_tokens.push(tokens[i]),
        }
        i += 1;
    }

    let styles = if !all && !style.is_empty() {
        vec![style.to_owned()]
    } else {
        Vec::new()
    };
    let actors = if !actor.is_empty() {
        vec![actor.to_owned()]
    } else {
        Vec::new()
    };

    TemplateBlock {
        id,
        kind,
        class: class.unwrap_or(match kind {
            TemplateKind::Code => TemplateClass::Once,
            TemplateKind::Template | TemplateKind::Mixin => TemplateClass::Syl,
        }),
        name,
        templater: default_templater,
        styles,
        all,
        actors,
        fx,
        fxgroup,
        if_cond,
        unless_cond,
        keeptags,
        notext,
        noblank,
        multi,
        char_flag,
        nok0,
        keepspace,
        nomerge,
        prefix,
        loops,
        layer,
        seed: None,
        extra: if extra_tokens.is_empty() {
            None
        } else {
            Some(extra_tokens.join(" "))
        },
        body: text.split('\n').map(ToOwned::to_owned).collect(),
        meta: BlockMeta::edited_default(),
    }
}

/// Which Lines of an `.ass` are karaoke: Dialogue with `\k` tags, and the Comments that a template or graph selects.
/// A block has one kind of them, so a Dialogue that mixes `\k`, `\kf` and `\ko` is one only when its own look isn't shown.
#[derive(Debug, Clone, Default)]
pub struct KaraokeSources {
    all_styles: bool,
    styles: HashSet<Vec<u8>>,
    has_made_lines: bool,
}

impl KaraokeSources {
    pub fn of<'a>(lines: impl Iterator<Item = LineView<'a>>) -> Self {
        let mut sources = Self::default();
        for line in lines {
            let effect = String::from_utf8_lossy(line.effect);
            let mut words = effect.split_whitespace();
            if !line.comment {
                sources.has_made_lines |= words.next() == Some("fx");
                continue;
            }
            match words.next() {
                Some("template" | "code") if words.any(|word| word == "all") => {
                    sources.all_styles = true;
                }
                Some("template" | "code") => {
                    sources.styles.insert(line.style.to_vec());
                }
                Some("graph") if words.next().is_some() => {
                    sources.styles.insert(line.style.to_vec());
                }
                _ => {}
            }
        }
        sources
    }

    /// Whether `line` stays a comment as a block. The templates run on the others, so where they ran already, its Lines
    /// would show twice.
    pub fn is_comment(&self, line: &LineView<'_>) -> bool {
        line.comment && self.has_made_lines
    }

    /// Whether a template or graph selects the style of `line`.
    pub fn selects(&self, line: &LineView<'_>) -> bool {
        self.all_styles || self.styles.contains(line.style)
    }

    pub fn has(&self, line: &LineView<'_>) -> bool {
        let effect = line.effect.trim_ascii();
        let is_named = effect.eq_ignore_ascii_case(b"karaoke");
        let is_selected = self.selects(line);
        if line.comment {
            return is_named && is_selected;
        }
        if !is_named && !effect.is_empty() {
            return false;
        }
        let text = String::from_utf8_lossy(line.text);
        let mut tags = karaoke_tags(&text);
        tags.next()
            .is_some_and(|first| is_selected || tags.all(|tag| tag == first))
    }
}

/// Whether `text` holds a `\k`, `\kf`, `\ko` or `\K` tag inside an override block.
pub fn has_karaoke_tags(text: &str) -> bool {
    karaoke_tags(text).next().is_some()
}

/// The `\k`, `\kf`, `\ko` and `\K` tags inside the override blocks of `text`.
fn karaoke_tags(text: &str) -> impl Iterator<Item = KaraokeTag> {
    let mut in_brace = false;
    text.char_indices().filter_map(move |(at, c)| {
        match c {
            '{' => in_brace = true,
            '}' => in_brace = false,
            '\\' if in_brace => return parse_k_tag_at(text, at).map(|(tag, ..)| tag),
            _ => {}
        }
        None
    })
}

pub(crate) fn parse_k_tag_at(text: &str, backslash_idx: usize) -> Option<(KaraokeTag, u64, usize)> {
    let rest = &text[backslash_idx + 1..];
    let (tag, after_name) = if let Some(r) = rest.strip_prefix("kf") {
        (KaraokeTag::Kf, r)
    } else if let Some(r) = rest.strip_prefix("ko") {
        (KaraokeTag::Ko, r)
    } else if let Some(r) = rest.strip_prefix('K') {
        (KaraokeTag::Kf, r)
    } else {
        let r = rest.strip_prefix('k')?;
        (KaraokeTag::K, r)
    };
    let digits_len = after_name.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    let dur: u64 = after_name[..digits_len].parse().ok()?;
    let tag_name_len = rest.len() - after_name.len();
    Some((tag, dur, 1 + tag_name_len + digits_len))
}
