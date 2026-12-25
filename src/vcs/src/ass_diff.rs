use std::collections::{BTreeMap, HashSet};
use std::hash::{Hash, Hasher};

use hikari_ass::{ass_line_text, load_ass};
use hikari_hss::is_view_state_key;
use hikari_subtitle::{
    DocumentParts, FxHashMap, LineFields, Record, SectionKind, SharedLine, SourceSpan,
};
use serde::{Deserialize, Serialize};

/// Canonical snapshot of one ASS event line for per-Line diffing, merging, and history tracing.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssLineSnapshot {
    pub comment: bool,
    pub layer: i64,
    pub start_us: i64,
    pub end_us: i64,
    pub style: String,
    pub actor: String,
    pub margin_l: i64,
    pub margin_r: i64,
    pub margin_v: i64,
    pub effect: String,
    pub text: String,
    pub raw: String,
}

impl AssLineSnapshot {
    pub fn semantic_eq(&self, other: &Self) -> bool {
        self.comment == other.comment
            && self.layer == other.layer
            && self.start_us == other.start_us
            && self.end_us == other.end_us
            && self.style == other.style
            && self.actor == other.actor
            && self.margin_l == other.margin_l
            && self.margin_r == other.margin_r
            && self.margin_v == other.margin_v
            && self.effect == other.effect
            && self.text == other.text
    }

    pub fn changed_fields(&self, other: &Self) -> Vec<LineField> {
        let mut fields = Vec::new();
        if self.comment != other.comment {
            fields.push(LineField::Comment);
        }
        if self.layer != other.layer {
            fields.push(LineField::Layer);
        }
        if self.start_us != other.start_us {
            fields.push(LineField::Start);
        }
        if self.end_us != other.end_us {
            fields.push(LineField::End);
        }
        if self.style != other.style {
            fields.push(LineField::Style);
        }
        if self.actor != other.actor {
            fields.push(LineField::Actor);
        }
        if self.margin_l != other.margin_l {
            fields.push(LineField::MarginL);
        }
        if self.margin_r != other.margin_r {
            fields.push(LineField::MarginR);
        }
        if self.margin_v != other.margin_v {
            fields.push(LineField::MarginV);
        }
        if self.effect != other.effect {
            fields.push(LineField::Effect);
        }
        if self.text != other.text {
            fields.push(LineField::Text);
        }
        fields
    }

    /// Counts matching fields among `(start, end, style, text)` per Q875.
    pub fn q875_similarity(&self, other: &Self) -> u8 {
        u8::from(self.start_us == other.start_us)
            + u8::from(self.end_us == other.end_us)
            + u8::from(self.style == other.style)
            + u8::from(self.text == other.text)
    }
}

#[derive(Clone, Copy)]
struct SemanticKey<'a>(&'a AssLineSnapshot);

impl PartialEq for SemanticKey<'_> {
    fn eq(&self, other: &Self) -> bool {
        self.0.semantic_eq(other.0)
    }
}

impl Eq for SemanticKey<'_> {}

impl Hash for SemanticKey<'_> {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.comment.hash(state);
        self.0.layer.hash(state);
        self.0.start_us.hash(state);
        self.0.end_us.hash(state);
        self.0.style.hash(state);
        self.0.actor.hash(state);
        self.0.margin_l.hash(state);
        self.0.margin_r.hash(state);
        self.0.margin_v.hash(state);
        self.0.effect.hash(state);
        self.0.text.hash(state);
    }
}

/// Which field on an ASS line changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineField {
    Comment,
    Layer,
    Start,
    End,
    Style,
    Actor,
    MarginL,
    MarginR,
    MarginV,
    Effect,
    Text,
}

/// Classification of one header or style change.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

/// Difference for one key-value property in `[Script Info]` or another property section.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PropertyDiff {
    pub section: String,
    /// The Line that the section changes a generated Line of, counted from 0 among Lines.
    pub source_line: Option<usize>,
    pub key: String,
    pub kind: ChangeKind,
    pub old_value: Option<String>,
    pub new_value: Option<String>,
}

/// One changed field within a `[V4+ Styles]` / `[V4 Styles]` style definition.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleFieldDiff {
    pub field: String,
    pub old_value: String,
    pub new_value: String,
}

/// Difference for one named style.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct StyleDiff {
    pub section: String,
    pub name: String,
    pub kind: ChangeKind,
    pub changed_fields: Vec<StyleFieldDiff>,
}

/// Inline diff span inside an ASS dialogue text field.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum TextDiffKind {
    Equal,
    Removed,
    Added,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextDiffSpan {
    pub kind: TextDiffKind,
    pub text: String,
}

/// Per-Line diff entry kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum LineDiffKind {
    Unchanged,
    Added,
    Removed,
    Changed,
}

/// One row of a per-Line ASS diff.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineDiffRow {
    pub kind: LineDiffKind,
    pub old_index: Option<usize>,
    pub new_index: Option<usize>,
    pub old_line: Option<AssLineSnapshot>,
    pub new_line: Option<AssLineSnapshot>,
    pub changed_fields: Vec<LineField>,
    pub text_spans: Vec<TextDiffSpan>,
}

/// Complete structured per-Line and header diff between two ASS documents.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct AssDiff {
    pub properties: Vec<PropertyDiff>,
    pub styles: Vec<StyleDiff>,
    pub lines: Vec<LineDiffRow>,
}

impl AssDiff {
    pub fn has_changes(&self) -> bool {
        !self.properties.is_empty()
            || !self.styles.is_empty()
            || self
                .lines
                .iter()
                .any(|row| row.kind != LineDiffKind::Unchanged)
    }

    pub fn changed_line_indices(&self) -> Vec<usize> {
        self.lines
            .iter()
            .enumerate()
            .filter_map(|(idx, row)| (row.kind != LineDiffKind::Unchanged).then_some(idx))
            .collect()
    }
}

/// Parsed view of an ASS document used by both diff and 3-way merge.
#[derive(Debug, Clone)]
pub(crate) struct ParsedAss {
    pub eol: &'static str,
    pub property_sections: BTreeMap<String, Vec<(String, String, String)>>,
    pub style_sections: BTreeMap<String, ParsedStyleSection>,
    pub lines: Vec<AssLineSnapshot>,
    pub line_spans: Vec<SourceSpan>,
    pub events_format_end: Option<usize>,
    pub events_format: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedStyleSection {
    pub format_fields: Vec<String>,
    pub format_raw: Option<String>,
    pub styles: Vec<(String, Vec<String>, String)>,
}

impl ParsedAss {
    fn follows_a_line(&self, line: usize) -> bool {
        let before = match line.checked_sub(1) {
            Some(before) => Some(self.line_spans[before].full_end()),
            None => self.events_format_end,
        };
        before == Some(self.line_spans[line].offset)
    }
}

pub(crate) fn parse_ass_for_diff(bytes: &[u8]) -> ParsedAss {
    let loaded = load_ass(bytes);
    let eol = if bytes.windows(2).any(|w| w == b"\r\n") {
        "\r\n"
    } else {
        "\n"
    };
    extract_parsed_ass(&loaded.document, eol)
}

fn raw_span_string(source: &[u8], offset: usize, length: usize) -> String {
    let end = offset.saturating_add(length).min(source.len());
    let start = offset.min(end);
    String::from_utf8_lossy(&source[start..end]).into_owned()
}

pub(crate) fn line_snapshot_from_doc(source: &[u8], line: &SharedLine) -> AssLineSnapshot {
    let view = line.view();
    let raw = if view.span.length > 0
        && view.span.end() <= source.len()
        && !view.edited
        && !view.inserted
    {
        raw_span_string(source, view.span.offset, view.span.length)
    } else {
        let mut buf = Vec::new();
        ass_line_text(line, &view, b"", &mut buf);
        String::from_utf8_lossy(&buf).into_owned()
    };
    AssLineSnapshot {
        comment: view.comment,
        layer: view.layer,
        start_us: view.start.microseconds(),
        end_us: view.end.microseconds(),
        style: String::from_utf8_lossy(view.style).into_owned(),
        actor: String::from_utf8_lossy(view.actor).into_owned(),
        margin_l: view.margin_left,
        margin_r: view.margin_right,
        margin_v: view.margin_vertical,
        effect: String::from_utf8_lossy(view.effect).into_owned(),
        text: String::from_utf8_lossy(view.text).into_owned(),
        raw,
    }
}

fn extract_parsed_ass(doc: &DocumentParts<SharedLine>, eol: &'static str) -> ParsedAss {
    let mut property_sections: BTreeMap<String, Vec<(String, String, String)>> = BTreeMap::new();
    let mut style_sections: BTreeMap<String, ParsedStyleSection> = BTreeMap::new();
    let mut lines = Vec::new();
    let mut line_spans = Vec::new();
    let mut events_format_end = None;
    let mut events_format: Option<String> = None;

    for section in doc.sections.iter() {
        let sec_name = String::from_utf8_lossy(&section.header).into_owned();
        match section.kind {
            SectionKind::Events => {
                for rec in section.records.iter() {
                    match rec {
                        Record::Format(fmt) => {
                            let raw =
                                raw_span_string(&doc.source, fmt.span.offset, fmt.span.length);
                            events_format = Some(raw);
                            events_format_end = Some(fmt.span.full_end());
                        }
                        Record::Line(line) => {
                            lines.push(line_snapshot_from_doc(&doc.source, line));
                            line_spans.push(line.view().span);
                        }
                        _ => {}
                    }
                }
            }
            SectionKind::Styles | SectionKind::SsaStyles => {
                let entry = style_sections.entry(sec_name).or_default();
                for rec in section.records.iter() {
                    match rec {
                        Record::Format(fmt) => {
                            entry.format_fields = fmt
                                .fields
                                .iter()
                                .map(|f| String::from_utf8_lossy(f).trim().to_owned())
                                .collect();
                            entry.format_raw = Some(raw_span_string(
                                &doc.source,
                                fmt.span.offset,
                                fmt.span.length,
                            ));
                        }
                        Record::Style(st) => {
                            let name = String::from_utf8_lossy(&st.name).trim().to_owned();
                            let fields: Vec<String> = st
                                .fields
                                .iter()
                                .map(|f| String::from_utf8_lossy(f).trim().to_owned())
                                .collect();
                            let raw = raw_span_string(&doc.source, st.span.offset, st.span.length);
                            entry.styles.push((name, fields, raw));
                        }
                        _ => {}
                    }
                }
            }
            SectionKind::ScriptInfo | SectionKind::Hikari | SectionKind::Unknown => {
                let entries = property_sections.entry(sec_name).or_default();
                for rec in section.records.iter() {
                    if let Record::Property(prop) = rec {
                        let k = String::from_utf8_lossy(&prop.key).trim().to_owned();
                        if section.kind == SectionKind::ScriptInfo && is_view_state_key(&k) {
                            continue;
                        }
                        let v = String::from_utf8_lossy(&prop.value).trim().to_owned();
                        let raw = raw_span_string(&doc.source, prop.span.offset, prop.span.length);
                        entries.push((k, v, raw));
                    }
                }
            }
            _ => {}
        }
    }

    ParsedAss {
        eol,
        property_sections,
        style_sections,
        lines,
        line_spans,
        events_format_end,
        events_format,
    }
}

/// Computes a structured per-Line and header diff between two ASS documents per Q875.
pub fn diff_ass(old_bytes: &[u8], new_bytes: &[u8]) -> AssDiff {
    let old = parse_ass_for_diff(old_bytes);
    let new = parse_ass_for_diff(new_bytes);
    diff_parsed_ass(&old, &new)
}

pub(crate) fn diff_parsed_ass(old: &ParsedAss, new: &ParsedAss) -> AssDiff {
    let properties = diff_property_sections(&old.property_sections, &new.property_sections);
    let styles = diff_style_sections(&old.style_sections, &new.style_sections);
    let lines = diff_lines_q875(&old.lines, &new.lines);
    AssDiff {
        properties,
        styles,
        lines,
    }
}

fn diff_property_sections(
    old: &BTreeMap<String, Vec<(String, String, String)>>,
    new: &BTreeMap<String, Vec<(String, String, String)>>,
) -> Vec<PropertyDiff> {
    let mut diffs = Vec::new();
    let mut all_sections: Vec<&String> = old.keys().chain(new.keys()).collect();
    all_sections.sort();
    all_sections.dedup();

    for sec in all_sections {
        let old_map: BTreeMap<&str, &str> = old
            .get(sec)
            .into_iter()
            .flatten()
            .map(|(k, v, _)| (k.as_str(), v.as_str()))
            .collect();
        let new_map: BTreeMap<&str, &str> = new
            .get(sec)
            .into_iter()
            .flatten()
            .map(|(k, v, _)| (k.as_str(), v.as_str()))
            .collect();

        for (k, old_v) in &old_map {
            match new_map.get(k) {
                None => diffs.push(PropertyDiff {
                    section: sec.clone(),
                    source_line: None,
                    key: (*k).to_owned(),
                    kind: ChangeKind::Removed,
                    old_value: Some((*old_v).to_owned()),
                    new_value: None,
                }),
                Some(new_v) if new_v != old_v => diffs.push(PropertyDiff {
                    section: sec.clone(),
                    source_line: None,
                    key: (*k).to_owned(),
                    kind: ChangeKind::Changed,
                    old_value: Some((*old_v).to_owned()),
                    new_value: Some((*new_v).to_owned()),
                }),
                _ => {}
            }
        }
        for (k, new_v) in &new_map {
            if !old_map.contains_key(k) {
                diffs.push(PropertyDiff {
                    section: sec.clone(),
                    source_line: None,
                    key: (*k).to_owned(),
                    kind: ChangeKind::Added,
                    old_value: None,
                    new_value: Some((*new_v).to_owned()),
                });
            }
        }
    }
    diffs
}

fn diff_style_sections(
    old: &BTreeMap<String, ParsedStyleSection>,
    new: &BTreeMap<String, ParsedStyleSection>,
) -> Vec<StyleDiff> {
    let mut diffs = Vec::new();
    let mut all_sections: Vec<&String> = old.keys().chain(new.keys()).collect();
    all_sections.sort();
    all_sections.dedup();

    for sec in all_sections {
        let old_sec = old.get(sec);
        let new_sec = new.get(sec);
        let format_fields: Vec<String> = new_sec
            .filter(|s| !s.format_fields.is_empty())
            .or(old_sec)
            .map(|s| s.format_fields.clone())
            .unwrap_or_default();

        let old_map: BTreeMap<&str, &[String]> = old_sec
            .into_iter()
            .flat_map(|s| s.styles.iter())
            .map(|(name, fields, _)| (name.as_str(), fields.as_slice()))
            .collect();
        let new_map: BTreeMap<&str, &[String]> = new_sec
            .into_iter()
            .flat_map(|s| s.styles.iter())
            .map(|(name, fields, _)| (name.as_str(), fields.as_slice()))
            .collect();

        for (name, old_fields) in &old_map {
            match new_map.get(name) {
                None => diffs.push(StyleDiff {
                    section: sec.clone(),
                    name: (*name).to_owned(),
                    kind: ChangeKind::Removed,
                    changed_fields: Vec::new(),
                }),
                Some(new_fields) => {
                    let max_len = old_fields.len().max(new_fields.len());
                    let mut changed = Vec::new();
                    for idx in 0..max_len {
                        let ov = old_fields.get(idx).map(String::as_str).unwrap_or("");
                        let nv = new_fields.get(idx).map(String::as_str).unwrap_or("");
                        if ov != nv {
                            let label = format_fields
                                .get(idx)
                                .cloned()
                                .unwrap_or_else(|| format!("Field{idx}"));
                            changed.push(StyleFieldDiff {
                                field: label,
                                old_value: ov.to_owned(),
                                new_value: nv.to_owned(),
                            });
                        }
                    }
                    if !changed.is_empty() {
                        diffs.push(StyleDiff {
                            section: sec.clone(),
                            name: (*name).to_owned(),
                            kind: ChangeKind::Changed,
                            changed_fields: changed,
                        });
                    }
                }
            }
        }
        for name in new_map.keys() {
            if !old_map.contains_key(name) {
                diffs.push(StyleDiff {
                    section: sec.clone(),
                    name: (*name).to_owned(),
                    kind: ChangeKind::Added,
                    changed_fields: Vec::new(),
                });
            }
        }
    }
    diffs
}

const MYERS_D_LIMIT: usize = 512;
const BIT_PARALLEL_CELL_BUDGET: usize = 64 * 65_536;

pub(crate) fn match_identical_lines(
    old: &[AssLineSnapshot],
    new: &[AssLineSnapshot],
) -> Vec<(usize, usize)> {
    let mut anchors = Vec::new();
    let mut old_lo = 0usize;
    let mut old_hi = old.len();
    let mut new_lo = 0usize;
    let mut new_hi = new.len();

    while old_lo < old_hi && new_lo < new_hi && old[old_lo].semantic_eq(&new[new_lo]) {
        anchors.push((old_lo, new_lo));
        old_lo += 1;
        new_lo += 1;
    }

    let mut suffix = Vec::new();
    while old_lo < old_hi && new_lo < new_hi && old[old_hi - 1].semantic_eq(&new[new_hi - 1]) {
        old_hi -= 1;
        new_hi -= 1;
        suffix.push((old_hi, new_hi));
    }

    if old_lo < old_hi && new_lo < new_hi {
        let mut intern: FxHashMap<SemanticKey<'_>, u32> = FxHashMap::with_capacity_and_hasher(
            (old_hi - old_lo).max(new_hi - new_lo),
            Default::default(),
        );
        let mut next_id = 0u32;
        let mut old_ids = Vec::with_capacity(old_hi - old_lo);
        for line in &old[old_lo..old_hi] {
            let id = *intern.entry(SemanticKey(line)).or_insert_with(|| {
                let id = next_id;
                next_id += 1;
                id
            });
            old_ids.push(id);
        }
        let mut new_ids = Vec::with_capacity(new_hi - new_lo);
        for line in &new[new_lo..new_hi] {
            let id = *intern.entry(SemanticKey(line)).or_insert_with(|| {
                let id = next_id;
                next_id += 1;
                id
            });
            new_ids.push(id);
        }

        let mut scratch = MatchScratch::new(next_id as usize);
        let base_anchor = anchors.len();
        match_ids_range(
            &old_ids,
            0,
            old_ids.len(),
            &new_ids,
            0,
            new_ids.len(),
            &mut scratch,
            &mut anchors,
        );
        for (oi, ni) in &mut anchors[base_anchor..] {
            *oi += old_lo;
            *ni += new_lo;
        }
    }

    suffix.reverse();
    anchors.extend(suffix);
    anchors
}

struct MatchScratch {
    epoch: u32,
    old_gen: Vec<u32>,
    old_cnt: Vec<u32>,
    new_gen: Vec<u32>,
    new_cnt: Vec<u32>,
    new_pos: Vec<u32>,
    myers: MyersScratch,
}

impl MatchScratch {
    fn new(vocab: usize) -> Self {
        Self {
            epoch: 0,
            old_gen: vec![0; vocab],
            old_cnt: vec![0; vocab],
            new_gen: vec![0; vocab],
            new_cnt: vec![0; vocab],
            new_pos: vec![0; vocab],
            myers: MyersScratch::default(),
        }
    }

    fn next_gen(&mut self) -> u32 {
        self.epoch = self.epoch.wrapping_add(1);
        if self.epoch == 0 {
            self.old_gen.fill(0);
            self.new_gen.fill(0);
            self.epoch = 1;
        }
        self.epoch
    }
}

#[derive(Default)]
struct MyersScratch {
    vf: Vec<isize>,
    vb: Vec<isize>,
}

#[allow(clippy::too_many_arguments)]
fn match_ids_range(
    old: &[u32],
    mut old_lo: usize,
    mut old_hi: usize,
    new: &[u32],
    mut new_lo: usize,
    mut new_hi: usize,
    scratch: &mut MatchScratch,
    out: &mut Vec<(usize, usize)>,
) {
    while old_lo < old_hi && new_lo < new_hi && old[old_lo] == new[new_lo] {
        out.push((old_lo, new_lo));
        old_lo += 1;
        new_lo += 1;
    }

    let mut suffix = Vec::new();
    while old_lo < old_hi && new_lo < new_hi && old[old_hi - 1] == new[new_hi - 1] {
        old_hi -= 1;
        new_hi -= 1;
        suffix.push((old_hi, new_hi));
    }

    if old_lo < old_hi && new_lo < new_hi {
        let g = scratch.next_gen();
        for &id in &old[old_lo..old_hi] {
            let slot = id as usize;
            if scratch.old_gen[slot] != g {
                scratch.old_gen[slot] = g;
                scratch.old_cnt[slot] = 1;
            } else {
                scratch.old_cnt[slot] = scratch.old_cnt[slot].saturating_add(1);
            }
        }
        for (idx, &id) in new.iter().enumerate().take(new_hi).skip(new_lo) {
            let slot = id as usize;
            if scratch.new_gen[slot] != g {
                scratch.new_gen[slot] = g;
                scratch.new_cnt[slot] = 1;
                scratch.new_pos[slot] = idx as u32;
            } else {
                scratch.new_cnt[slot] = scratch.new_cnt[slot].saturating_add(1);
            }
        }

        let mut unique_pairs: Vec<(usize, usize)> = Vec::new();
        for (oi, &id) in old.iter().enumerate().take(old_hi).skip(old_lo) {
            let slot = id as usize;
            if scratch.old_gen[slot] == g
                && scratch.old_cnt[slot] == 1
                && scratch.new_gen[slot] == g
                && scratch.new_cnt[slot] == 1
            {
                unique_pairs.push((oi, scratch.new_pos[slot] as usize));
            }
        }

        if !unique_pairs.is_empty() {
            let lis = longest_increasing_pairs(&unique_pairs);
            let mut prev_o = old_lo;
            let mut prev_n = new_lo;
            for (oi, ni) in lis {
                match_ids_range(old, prev_o, oi, new, prev_n, ni, scratch, out);
                out.push((oi, ni));
                prev_o = oi + 1;
                prev_n = ni + 1;
            }
            match_ids_range(old, prev_o, old_hi, new, prev_n, new_hi, scratch, out);
        } else {
            myers_lcs_u32(
                &old[old_lo..old_hi],
                old_lo,
                &new[new_lo..new_hi],
                new_lo,
                &mut scratch.myers,
                out,
            );
        }
    }

    suffix.reverse();
    out.extend(suffix);
}

fn longest_increasing_pairs(pairs: &[(usize, usize)]) -> Vec<(usize, usize)> {
    let mut tails_val: Vec<usize> = Vec::new();
    let mut tails_idx: Vec<usize> = Vec::new();
    let mut prev: Vec<Option<usize>> = vec![None; pairs.len()];

    for (i, &(_, ni)) in pairs.iter().enumerate() {
        let pos = tails_val.partition_point(|&v| v < ni);
        if pos > 0 {
            prev[i] = Some(tails_idx[pos - 1]);
        }
        if pos == tails_val.len() {
            tails_val.push(ni);
            tails_idx.push(i);
        } else {
            tails_val[pos] = ni;
            tails_idx[pos] = i;
        }
    }

    let mut result = Vec::with_capacity(tails_idx.len());
    let mut cur = tails_idx.last().copied();
    while let Some(idx) = cur {
        result.push(pairs[idx]);
        cur = prev[idx];
    }
    result.reverse();
    result
}

/// Linear-space Myers divide-and-conquer with 64-wide bit-parallel Hirschberg fallback for high-divergence blocks.
fn myers_lcs_u32(
    a: &[u32],
    a_off: usize,
    b: &[u32],
    b_off: usize,
    scratch: &mut MyersScratch,
    out: &mut Vec<(usize, usize)>,
) {
    let mut a_lo = 0usize;
    let mut a_hi = a.len();
    let mut b_lo = 0usize;
    let mut b_hi = b.len();

    while a_lo < a_hi && b_lo < b_hi && a[a_lo] == b[b_lo] {
        out.push((a_off + a_lo, b_off + b_lo));
        a_lo += 1;
        b_lo += 1;
    }

    let mut suffix = Vec::new();
    while a_lo < a_hi && b_lo < b_hi && a[a_hi - 1] == b[b_hi - 1] {
        a_hi -= 1;
        b_hi -= 1;
        suffix.push((a_off + a_hi, b_off + b_hi));
    }

    let a_mid = &a[a_lo..a_hi];
    let b_mid = &b[b_lo..b_hi];
    let a_base = a_off + a_lo;
    let b_base = b_off + b_lo;

    if !a_mid.is_empty() && !b_mid.is_empty() {
        if a_mid.len() == 1 {
            if let Some(j) = b_mid.iter().position(|&x| x == a_mid[0]) {
                out.push((a_base, b_base + j));
            }
        } else if b_mid.len() == 1 {
            if let Some(i) = a_mid.iter().position(|&x| x == b_mid[0]) {
                out.push((a_base + i, b_base));
            }
        } else if let Some((x1, y1, x2, y2)) =
            myers_middle_snake(a_mid, b_mid, MYERS_D_LIMIT, scratch)
        {
            myers_lcs_u32(&a_mid[..x1], a_base, &b_mid[..y1], b_base, scratch, out);
            for step in 0..(x2 - x1) {
                out.push((a_base + x1 + step, b_base + y1 + step));
            }
            myers_lcs_u32(
                &a_mid[x2..],
                a_base + x2,
                &b_mid[y2..],
                b_base + y2,
                scratch,
                out,
            );
        } else if a_mid.len().saturating_mul(b_mid.len()) <= BIT_PARALLEL_CELL_BUDGET {
            bit_parallel_hirschberg(a_mid, a_base, b_mid, b_base, out);
        } else {
            greedy_ordered_u32(a_mid, a_base, b_mid, b_base, out);
        }
    }

    suffix.reverse();
    out.extend(suffix);
}

fn myers_middle_snake(
    a: &[u32],
    b: &[u32],
    d_limit: usize,
    scratch: &mut MyersScratch,
) -> Option<(usize, usize, usize, usize)> {
    let n = a.len() as isize;
    let m = b.len() as isize;
    let delta = n - m;
    let odd = (delta & 1) != 0;
    let max_d = ((n + m + 1) / 2).min(d_limit as isize);
    let offset = max_d + 1;
    let size = (2 * max_d + 3) as usize;

    scratch.vf.resize(size, -1);
    scratch.vb.resize(size, -1);
    scratch.vf[..size].fill(-1);
    scratch.vb[..size].fill(-1);

    for d in 0..=max_d {
        let mut k = -d;
        while k <= d {
            let idx = (k + offset) as usize;
            let x_start = if d == 0 {
                0
            } else {
                let down = (k != d)
                    .then(|| scratch.vf[idx + 1])
                    .filter(|&x| x >= 0 && x - k <= m);
                let right = (k != -d)
                    .then(|| scratch.vf[idx - 1])
                    .filter(|&x| x >= 0 && x < n)
                    .map(|x| x + 1);
                match (down, right) {
                    (Some(dx), Some(rx)) => dx.max(rx),
                    (Some(dx), None) => dx,
                    (None, Some(rx)) => rx,
                    (None, None) => {
                        scratch.vf[idx] = -1;
                        k += 2;
                        continue;
                    }
                }
            };
            let y_start = x_start - k;
            let mut x = x_start;
            let mut y = y_start;
            while x < n && y < m && a[x as usize] == b[y as usize] {
                x += 1;
                y += 1;
            }
            scratch.vf[idx] = x;

            if odd && d > 0 {
                let c = delta - k;
                if c >= -(d - 1) && c < d {
                    let rev_u = scratch.vb[(c + offset) as usize];
                    if rev_u >= 0 && x + rev_u >= n {
                        let (x1, y1, x2, y2) =
                            (x_start as usize, y_start as usize, x as usize, y as usize);
                        if (x1 < a.len() || y1 < b.len()) && (x2 > 0 || y2 > 0) {
                            return Some((x1, y1, x2, y2));
                        }
                    }
                }
            }
            k += 2;
        }

        let mut c = -d;
        while c <= d {
            let idx = (c + offset) as usize;
            let u_start = if d == 0 {
                0
            } else {
                let down = (c != d)
                    .then(|| scratch.vb[idx + 1])
                    .filter(|&u| u >= 0 && u - c <= m);
                let right = (c != -d)
                    .then(|| scratch.vb[idx - 1])
                    .filter(|&u| u >= 0 && u < n)
                    .map(|u| u + 1);
                match (down, right) {
                    (Some(du), Some(ru)) => du.max(ru),
                    (Some(du), None) => du,
                    (None, Some(ru)) => ru,
                    (None, None) => {
                        scratch.vb[idx] = -1;
                        c += 2;
                        continue;
                    }
                }
            };
            let v_start = u_start - c;
            let mut u = u_start;
            let mut v = v_start;
            while u < n && v < m && a[(n - 1 - u) as usize] == b[(m - 1 - v) as usize] {
                u += 1;
                v += 1;
            }
            scratch.vb[idx] = u;

            if !odd && d > 0 {
                let k = delta - c;
                if k >= -d && k <= d {
                    let fwd_x = scratch.vf[(k + offset) as usize];
                    if fwd_x >= 0 && fwd_x + u >= n {
                        let x1 = (n - u) as usize;
                        let y1 = (m - v) as usize;
                        let x2 = (n - u_start) as usize;
                        let y2 = (m - v_start) as usize;
                        if (x1 < a.len() || y1 < b.len()) && (x2 > 0 || y2 > 0) {
                            return Some((x1, y1, x2, y2));
                        }
                    }
                }
            }
            c += 2;
        }
    }

    None
}

/// Computes the full last row `L[0..=a.len()]` of `LCS(a, b)` in `O((a.len()/64) * b.len())` time
/// and `O(a.len())` space using the Allison-Dix/Hyyrö 64-bit word-parallel recurrence.
fn bit_parallel_lcs_row(a: &[u32], b: &[u32], reverse: bool) -> Vec<u32> {
    let m = a.len();
    let mut row = vec![0u32; m + 1];
    if m == 0 || b.is_empty() {
        return row;
    }

    let words = m.div_ceil(64);
    let mut masks: FxHashMap<u32, Vec<u64>> =
        FxHashMap::with_capacity_and_hasher(b.len().min(1024), Default::default());
    for &sym in b {
        masks.entry(sym).or_default();
    }
    for i in 0..m {
        let sym = if reverse { a[m - 1 - i] } else { a[i] };
        if let Some(entry) = masks.get_mut(&sym) {
            if entry.is_empty() {
                entry.resize(words, 0u64);
            }
            entry[i / 64] |= 1u64 << (i % 64);
        }
    }

    let mut s = vec![!0u64; words];
    let n = b.len();
    for j in 0..n {
        let sym = if reverse { b[n - 1 - j] } else { b[j] };
        let Some(mask) = masks.get(&sym).filter(|v| !v.is_empty()) else {
            continue;
        };
        let mut carry = 0u64;
        for w in 0..words {
            let s_w = s[w];
            let m_w = mask[w];
            let u = s_w & m_w;
            let (sum1, c1) = s_w.overflowing_add(u);
            let (sum2, c2) = sum1.overflowing_add(carry);
            carry = u64::from(c1 || c2);
            s[w] = sum2 | (s_w & !m_w);
        }
    }

    let mut acc = 0u32;
    for i in 0..m {
        let bit = (!s[i / 64] >> (i % 64)) & 1;
        acc += bit as u32;
        row[i + 1] = acc;
    }
    row
}

fn bit_parallel_hirschberg(
    a: &[u32],
    a_off: usize,
    b: &[u32],
    b_off: usize,
    out: &mut Vec<(usize, usize)>,
) {
    if a.is_empty() || b.is_empty() {
        return;
    }
    if a.len() == 1 {
        if let Some(j) = b.iter().position(|&x| x == a[0]) {
            out.push((a_off, b_off + j));
        }
        return;
    }
    if b.len() == 1 {
        if let Some(i) = a.iter().position(|&x| x == b[0]) {
            out.push((a_off + i, b_off));
        }
        return;
    }

    let mid = b.len() / 2;
    let fwd = bit_parallel_lcs_row(a, &b[..mid], false);
    let rev = bit_parallel_lcs_row(a, &b[mid..], true);

    let m = a.len();
    let mut split = 0usize;
    let mut best = 0u32;
    for i in 0..=m {
        let score = fwd[i] + rev[m - i];
        if score > best {
            best = score;
            split = i;
        }
    }
    if best == 0 {
        return;
    }

    bit_parallel_hirschberg(&a[..split], a_off, &b[..mid], b_off, out);
    bit_parallel_hirschberg(&a[split..], a_off + split, &b[mid..], b_off + mid, out);
}

fn greedy_ordered_u32(
    a: &[u32],
    a_off: usize,
    b: &[u32],
    b_off: usize,
    out: &mut Vec<(usize, usize)>,
) {
    let mut positions: FxHashMap<u32, Vec<usize>> = Default::default();
    for (j, &sym) in b.iter().enumerate() {
        positions.entry(sym).or_default().push(j);
    }
    let mut next_b = 0usize;
    for (i, &sym) in a.iter().enumerate() {
        if let Some(list) = positions.get(&sym) {
            let p = list.partition_point(|&idx| idx < next_b);
            if p < list.len() {
                let bj = list[p];
                out.push((a_off + i, b_off + bj));
                next_b = bj + 1;
            }
        }
    }
}

/// Diffs two ASS event line slices following Q875 exact + ≥2-of-4 field pairing.
pub fn diff_lines_q875(old: &[AssLineSnapshot], new: &[AssLineSnapshot]) -> Vec<LineDiffRow> {
    let anchors = match_identical_lines(old, new);
    let mut rows = Vec::with_capacity(old.len().max(new.len()));

    let mut prev_o = 0usize;
    let mut prev_n = 0usize;
    for (oi, ni) in anchors {
        emit_gap_q875(old, prev_o, oi, new, prev_n, ni, &mut rows);
        rows.push(LineDiffRow {
            kind: LineDiffKind::Unchanged,
            old_index: Some(oi),
            new_index: Some(ni),
            old_line: Some(old[oi].clone()),
            new_line: Some(new[ni].clone()),
            changed_fields: Vec::new(),
            text_spans: Vec::new(),
        });
        prev_o = oi + 1;
        prev_n = ni + 1;
    }
    emit_gap_q875(old, prev_o, old.len(), new, prev_n, new.len(), &mut rows);
    rows
}

fn emit_gap_q875(
    old: &[AssLineSnapshot],
    old_lo: usize,
    old_hi: usize,
    new: &[AssLineSnapshot],
    new_lo: usize,
    new_hi: usize,
    out: &mut Vec<LineDiffRow>,
) {
    let m = old_hi - old_lo;
    let n = new_hi - new_lo;
    if m == 0 && n == 0 {
        return;
    }
    if m == 0 {
        for (j, line) in new.iter().enumerate().take(new_hi).skip(new_lo) {
            out.push(LineDiffRow {
                kind: LineDiffKind::Added,
                old_index: None,
                new_index: Some(j),
                old_line: None,
                new_line: Some(line.clone()),
                changed_fields: Vec::new(),
                text_spans: Vec::new(),
            });
        }
        return;
    }
    if n == 0 {
        for (i, line) in old.iter().enumerate().take(old_hi).skip(old_lo) {
            out.push(LineDiffRow {
                kind: LineDiffKind::Removed,
                old_index: Some(i),
                new_index: None,
                old_line: Some(line.clone()),
                new_line: None,
                changed_fields: Vec::new(),
                text_spans: Vec::new(),
            });
        }
        return;
    }

    let pairs = pair_gap_q875(&old[old_lo..old_hi], &new[new_lo..new_hi]);
    let mut cur_o = 0usize;
    let mut cur_n = 0usize;
    for (pi, pj) in pairs {
        while cur_o < pi {
            let idx = old_lo + cur_o;
            out.push(LineDiffRow {
                kind: LineDiffKind::Removed,
                old_index: Some(idx),
                new_index: None,
                old_line: Some(old[idx].clone()),
                new_line: None,
                changed_fields: Vec::new(),
                text_spans: Vec::new(),
            });
            cur_o += 1;
        }
        while cur_n < pj {
            let idx = new_lo + cur_n;
            out.push(LineDiffRow {
                kind: LineDiffKind::Added,
                old_index: None,
                new_index: Some(idx),
                old_line: None,
                new_line: Some(new[idx].clone()),
                changed_fields: Vec::new(),
                text_spans: Vec::new(),
            });
            cur_n += 1;
        }
        let oi = old_lo + pi;
        let ni = new_lo + pj;
        let changed_fields = old[oi].changed_fields(&new[ni]);
        let text_spans = if changed_fields.contains(&LineField::Text) {
            diff_ass_text(&old[oi].text, &new[ni].text)
        } else {
            Vec::new()
        };
        out.push(LineDiffRow {
            kind: LineDiffKind::Changed,
            old_index: Some(oi),
            new_index: Some(ni),
            old_line: Some(old[oi].clone()),
            new_line: Some(new[ni].clone()),
            changed_fields,
            text_spans,
        });
        cur_o = pi + 1;
        cur_n = pj + 1;
    }
    while cur_o < m {
        let idx = old_lo + cur_o;
        out.push(LineDiffRow {
            kind: LineDiffKind::Removed,
            old_index: Some(idx),
            new_index: None,
            old_line: Some(old[idx].clone()),
            new_line: None,
            changed_fields: Vec::new(),
            text_spans: Vec::new(),
        });
        cur_o += 1;
    }
    while cur_n < n {
        let idx = new_lo + cur_n;
        out.push(LineDiffRow {
            kind: LineDiffKind::Added,
            old_index: None,
            new_index: Some(idx),
            old_line: None,
            new_line: Some(new[idx].clone()),
            changed_fields: Vec::new(),
            text_spans: Vec::new(),
        });
        cur_n += 1;
    }
}

fn pair_gap_q875(old: &[AssLineSnapshot], new: &[AssLineSnapshot]) -> Vec<(usize, usize)> {
    let m = old.len();
    let n = new.len();
    if m.saturating_mul(n) <= 4096 {
        let stride = n + 1;
        let mut dp = vec![0u32; (m + 1) * stride];
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                let mut best = dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)]);
                let sim = old[i].q875_similarity(&new[j]);
                if sim >= 2 {
                    let cand = dp[(i + 1) * stride + (j + 1)] + u32::from(sim) * 16 + 1;
                    if cand > best {
                        best = cand;
                    }
                }
                dp[i * stride + j] = best;
            }
        }
        let mut pairs = Vec::new();
        let mut i = 0;
        let mut j = 0;
        while i < m && j < n {
            let sim = old[i].q875_similarity(&new[j]);
            if sim >= 2
                && dp[i * stride + j] == dp[(i + 1) * stride + (j + 1)] + u32::from(sim) * 16 + 1
            {
                pairs.push((i, j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
        return pairs;
    }

    let mut pairs = Vec::new();
    let mut next_j = 0usize;
    for (i, o) in old.iter().enumerate() {
        let search_end = (next_j + 32).min(n);
        let mut best: Option<(usize, u8)> = None;
        for (j, cand) in new.iter().enumerate().take(search_end).skip(next_j) {
            let sim = o.q875_similarity(cand);
            if sim >= 2 && best.is_none_or(|(_, bs)| sim > bs) {
                best = Some((j, sim));
            }
        }
        if let Some((j, _)) = best {
            pairs.push((i, j));
            next_j = j + 1;
        }
    }
    pairs
}

/// Tokenizes ASS dialogue text treating `{...}` override blocks and `\N`/`\n`/`\h` as atomic units.
pub fn tokenize_ass_text(text: &str) -> Vec<&str> {
    let mut tokens = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => {
                let start = i;
                i += 1;
                while i < bytes.len() && bytes[i] != b'}' {
                    i += 1;
                }
                if i < bytes.len() {
                    i += 1;
                }
                tokens.push(&text[start..i]);
            }
            b'\\' if i + 1 < bytes.len() && matches!(bytes[i + 1], b'N' | b'n' | b'h') => {
                tokens.push(&text[i..i + 2]);
                i += 2;
            }
            b if b.is_ascii_whitespace() => {
                let start = i;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                tokens.push(&text[start..i]);
            }
            _ => {
                let start = i;
                let first = text[i..].chars().next().unwrap();
                if first.is_alphanumeric() || first == '_' || first == '\'' {
                    for (off, ch) in text[start..].char_indices() {
                        if off > 0 && !(ch.is_alphanumeric() || ch == '_' || ch == '\'') {
                            break;
                        }
                        i = start + off + ch.len_utf8();
                    }
                } else {
                    i += first.len_utf8();
                }
                tokens.push(&text[start..i]);
            }
        }
    }
    tokens
}

/// Computes inline word/override-block diff spans between old and new ASS dialogue text.
pub fn diff_ass_text(old: &str, new: &str) -> Vec<TextDiffSpan> {
    let a = tokenize_ass_text(old);
    let b = tokenize_ass_text(new);
    let mut spans: Vec<TextDiffSpan> = Vec::new();

    let push = |out: &mut Vec<TextDiffSpan>, kind: TextDiffKind, seg: &str| {
        if seg.is_empty() {
            return;
        }
        if let Some(last) = out.last_mut()
            && last.kind == kind
        {
            last.text.push_str(seg);
            return;
        }
        out.push(TextDiffSpan {
            kind,
            text: seg.to_owned(),
        });
    };

    let mut a_lo = 0usize;
    let mut a_hi = a.len();
    let mut b_lo = 0usize;
    let mut b_hi = b.len();

    while a_lo < a_hi && b_lo < b_hi && a[a_lo] == b[b_lo] {
        push(&mut spans, TextDiffKind::Equal, a[a_lo]);
        a_lo += 1;
        b_lo += 1;
    }
    while a_lo < a_hi && b_lo < b_hi && a[a_hi - 1] == b[b_hi - 1] {
        a_hi -= 1;
        b_hi -= 1;
    }

    if a_lo < a_hi && b_lo < b_hi {
        let mut intern: FxHashMap<&str, u32> =
            FxHashMap::with_capacity_and_hasher((a_hi - a_lo).max(b_hi - b_lo), Default::default());
        let mut next_id = 0u32;
        let a_ids: Vec<u32> = a[a_lo..a_hi]
            .iter()
            .map(|&tok| {
                *intern.entry(tok).or_insert_with(|| {
                    let id = next_id;
                    next_id += 1;
                    id
                })
            })
            .collect();
        let b_ids: Vec<u32> = b[b_lo..b_hi]
            .iter()
            .map(|&tok| {
                *intern.entry(tok).or_insert_with(|| {
                    let id = next_id;
                    next_id += 1;
                    id
                })
            })
            .collect();

        let mut matches = Vec::new();
        let mut scratch = MyersScratch::default();
        myers_lcs_u32(&a_ids, a_lo, &b_ids, b_lo, &mut scratch, &mut matches);

        let mut cur_a = a_lo;
        let mut cur_b = b_lo;
        for (mi, mj) in matches {
            while cur_a < mi {
                push(&mut spans, TextDiffKind::Removed, a[cur_a]);
                cur_a += 1;
            }
            while cur_b < mj {
                push(&mut spans, TextDiffKind::Added, b[cur_b]);
                cur_b += 1;
            }
            push(&mut spans, TextDiffKind::Equal, a[mi]);
            cur_a = mi + 1;
            cur_b = mj + 1;
        }
        while cur_a < a_hi {
            push(&mut spans, TextDiffKind::Removed, a[cur_a]);
            cur_a += 1;
        }
        while cur_b < b_hi {
            push(&mut spans, TextDiffKind::Added, b[cur_b]);
            cur_b += 1;
        }
    } else {
        for &tok in &a[a_lo..a_hi] {
            push(&mut spans, TextDiffKind::Removed, tok);
        }
        for &tok in &b[b_lo..b_hi] {
            push(&mut spans, TextDiffKind::Added, tok);
        }
    }

    for &tok in &a[a_hi..] {
        push(&mut spans, TextDiffKind::Equal, tok);
    }
    spans
}

/// `old` with the chosen rows of `diff_ass(old, new)` as `new` has them. Every other byte stays.
///
/// `None` when the two files order their event fields differently, so that a Line of one can't
/// stand in the other.
pub fn apply_rows(old: &[u8], new: &[u8], chosen: &[usize]) -> Option<Vec<u8>> {
    let (old_ass, new_ass) = (parse_ass_for_diff(old), parse_ass_for_diff(new));
    let rows = diff_lines_q875(&old_ass.lines, &new_ass.lines);
    let moves = chosen_rows(&rows, chosen, |row| (row.old_index, row.new_index));
    copy_lines((new, &new_ass), (old, &old_ass), moves)
}

/// `new` with the chosen rows of `diff_ass(old, new)` back as `old` has them. The same as
/// [`apply_rows`] otherwise.
pub fn revert_rows(old: &[u8], new: &[u8], chosen: &[usize]) -> Option<Vec<u8>> {
    let (old_ass, new_ass) = (parse_ass_for_diff(old), parse_ass_for_diff(new));
    let rows = diff_lines_q875(&old_ass.lines, &new_ass.lines);
    let moves = chosen_rows(&rows, chosen, |row| (row.new_index, row.old_index));
    copy_lines((old, &old_ass), (new, &new_ass), moves)
}

struct LineMove {
    is_chosen: bool,
    replaces: Option<usize>,
    with: Option<usize>,
}

fn chosen_rows(
    rows: &[LineDiffRow],
    chosen: &[usize],
    sides: impl Fn(&LineDiffRow) -> (Option<usize>, Option<usize>),
) -> Vec<LineMove> {
    let chosen: HashSet<usize> = chosen.iter().copied().collect();
    let rows = rows.iter().enumerate();
    rows.map(|(index, row)| {
        let (replaces, with) = sides(row);
        LineMove {
            is_chosen: row.kind != LineDiffKind::Unchanged && chosen.contains(&index),
            replaces,
            with,
        }
    })
    .collect()
}

fn field_order(ass: &ParsedAss) -> Option<String> {
    let format = ass.events_format.as_ref()?;
    let format = format.split_whitespace().collect::<String>();
    Some(format.to_ascii_lowercase())
}

fn copy_lines(
    (source, source_ass): (&[u8], &ParsedAss),
    (target, target_ass): (&[u8], &ParsedAss),
    moves: Vec<LineMove>,
) -> Option<Vec<u8>> {
    if field_order(source_ass) != field_order(target_ass) {
        return None;
    }
    let eol = target_ass.eol.as_bytes();
    let first_line = target_ass.line_spans.first().map(|span| span.offset);
    let mut insert_at = match (target_ass.events_format_end, first_line) {
        (Some(format), Some(line)) => format.min(line),
        (format, line) => format.or(line)?,
    };
    let mut next_line = 0;
    let mut out = Vec::with_capacity(target.len());
    let mut copied = 0;
    for LineMove {
        is_chosen,
        replaces,
        with,
    } in moves
    {
        let replaces = replaces.map(|line| target_ass.line_spans[line]);
        let follows_a_line = with.is_some_and(|line| source_ass.follows_a_line(line));
        let with = with.map(|line| {
            let span = source_ass.line_spans[line];
            &source[span.offset..span.end()]
        });
        match (replaces, with) {
            (Some(span), Some(line)) if is_chosen => {
                out.extend_from_slice(&target[copied..span.offset]);
                out.extend_from_slice(line);
                copied = span.end();
            }
            (Some(span), None) if is_chosen => {
                out.extend_from_slice(&target[copied..span.offset]);
                copied = span.full_end();
            }
            (None, Some(line)) if is_chosen => {
                if !follows_a_line && let Some(next) = target_ass.line_spans.get(next_line) {
                    insert_at = next.offset;
                }
                out.extend_from_slice(&target[copied..insert_at]);
                copied = insert_at;
                if !out.ends_with(b"\n") {
                    out.extend_from_slice(eol);
                }
                out.extend_from_slice(line);
                out.extend_from_slice(eol);
            }
            _ => {}
        }
        if let Some(span) = replaces {
            insert_at = span.full_end();
            next_line += 1;
        }
    }
    out.extend_from_slice(&target[copied..]);
    Some(out)
}

#[cfg(test)]
mod myers_tests {
    use super::*;

    fn reference_lcs_len(a: &[u32], b: &[u32]) -> usize {
        let mut prev = vec![0usize; b.len() + 1];
        let mut cur = vec![0usize; b.len() + 1];
        for &xa in a {
            for (j, &xb) in b.iter().enumerate() {
                cur[j + 1] = if xa == xb {
                    prev[j] + 1
                } else {
                    prev[j + 1].max(cur[j])
                };
            }
            std::mem::swap(&mut prev, &mut cur);
        }
        prev[b.len()]
    }

    fn verify_lcs_pairs(a: &[u32], b: &[u32], pairs: &[(usize, usize)], expected_len: usize) {
        assert_eq!(pairs.len(), expected_len);
        let mut prev: Option<(usize, usize)> = None;
        for &(i, j) in pairs {
            assert_eq!(a[i], b[j]);
            if let Some((pi, pj)) = prev {
                assert!(i > pi && j > pj);
            }
            prev = Some((i, j));
        }
    }

    #[test]
    fn myers_and_bit_parallel_hirschberg_match_exact_lcs_across_multiword_and_random_inputs() {
        let mut seed: u64 = 0x9E37_79B9_7F4A_7C15;
        let mut next_u32 = |bound: u32| -> u32 {
            seed = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
            ((seed >> 33) as u32) % bound
        };

        let cases: Vec<(Vec<u32>, Vec<u32>)> = vec![
            (vec![], vec![]),
            (vec![1], vec![2]),
            (vec![1], vec![2, 1]),
            (vec![1, 2], vec![2, 1]),
            (vec![0, 1, 0, 1, 0], vec![1, 0, 1, 0, 1]),
            (vec![7; 140], vec![7; 135]),
            (
                (0..135).map(|i| i % 5).collect(),
                (0..139).map(|i| (i + 2) % 5).collect(),
            ),
        ];

        let mut all_cases = cases;
        for _ in 0..80 {
            let m = next_u32(140) as usize;
            let n = next_u32(140) as usize;
            let alphabet = 2 + next_u32(12);
            let a: Vec<u32> = (0..m).map(|_| next_u32(alphabet)).collect();
            let b: Vec<u32> = (0..n).map(|_| next_u32(alphabet)).collect();
            all_cases.push((a, b));
        }

        let mut scratch = MyersScratch::default();
        for (a, b) in &all_cases {
            let expected = reference_lcs_len(a, b);

            let mut myers_pairs = Vec::new();
            myers_lcs_u32(a, 0, b, 0, &mut scratch, &mut myers_pairs);
            verify_lcs_pairs(a, b, &myers_pairs, expected);

            let mut bp_pairs = Vec::new();
            bit_parallel_hirschberg(a, 0, b, 0, &mut bp_pairs);
            verify_lcs_pairs(a, b, &bp_pairs, expected);
        }
    }

    #[test]
    fn bit_parallel_lcs_and_myers_handle_skewed_inputs_without_quadratic_masks() {
        let a: Vec<u32> = (0..20_000).collect();
        let b = vec![19_999, 500, 10_000, 50_000, 12_345, 50_001, 18_000, 19_998];

        let fwd = bit_parallel_lcs_row(&a, &b, false);
        let rev = bit_parallel_lcs_row(&a, &b, true);
        assert_eq!(fwd[a.len()], 5);
        assert_eq!(rev[a.len()], 5);

        let mut bp_pairs = Vec::new();
        bit_parallel_hirschberg(&a, 0, &b, 0, &mut bp_pairs);
        verify_lcs_pairs(&a, &b, &bp_pairs, 5);

        let mut scratch = MyersScratch::default();
        let mut myers_pairs = Vec::new();
        myers_lcs_u32(&a, 0, &b, 0, &mut scratch, &mut myers_pairs);
        verify_lcs_pairs(&a, &b, &myers_pairs, 5);

        let disjoint: Vec<u32> = (30_000..30_008).collect();
        assert_eq!(bit_parallel_lcs_row(&a, &disjoint, false)[a.len()], 0);
        let mut empty_pairs = Vec::new();
        bit_parallel_hirschberg(&a, 0, &disjoint, 0, &mut empty_pairs);
        assert!(empty_pairs.is_empty());
    }

    #[test]
    fn long_ass_text_diff_preserves_inline_spans_without_quadratic_bailout() {
        let mut old = String::new();
        let mut new = String::new();
        for i in 0..200 {
            old.push_str(&format!("{{\\k20}}tok{i} "));
            if i == 100 {
                new.push_str("{\\k40}EDITED ");
            } else {
                new.push_str(&format!("{{\\k20}}tok{i} "));
            }
        }
        let spans = diff_ass_text(&old, &new);
        let reconstructed_old: String = spans
            .iter()
            .filter(|s| s.kind != TextDiffKind::Added)
            .map(|s| s.text.as_str())
            .collect();
        let reconstructed_new: String = spans
            .iter()
            .filter(|s| s.kind != TextDiffKind::Removed)
            .map(|s| s.text.as_str())
            .collect();
        assert_eq!(reconstructed_old, old);
        assert_eq!(reconstructed_new, new);
        assert_eq!(
            spans
                .iter()
                .filter(|s| s.kind == TextDiffKind::Equal)
                .count(),
            2
        );
        assert!(
            spans
                .iter()
                .any(|s| s.kind == TextDiffKind::Added && s.text.contains("EDITED"))
        );
    }
}
