use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{Hash, Hasher};

use hikari_ass::{ass_line_text, load_ass};
use hikari_seams::{RowMark, RowMarkKind, RowMarksStore};
use hikari_subtitle::{
    DocumentParts, LineFields, LineId, Record, SectionKind, SharedLine, SourceSpan,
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
    pub events_header: String,
    pub events_format: Option<String>,
    pub events_prefix: Vec<String>,
    pub trailing_sections: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct ParsedStyleSection {
    pub format_fields: Vec<String>,
    pub format_raw: Option<String>,
    pub styles: Vec<(String, Vec<String>, String)>,
}

impl ParsedAss {
    /// Whether nothing, such as a comment, stands between `line` and the Line or field order
    /// before it.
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
    let mut events_header = "[Events]".to_owned();
    let mut events_format: Option<String> = None;
    let mut events_prefix = Vec::new();
    let mut trailing_sections = Vec::new();
    let mut saw_events = false;

    for section in doc.sections.iter() {
        let sec_name = String::from_utf8_lossy(&section.header).into_owned();
        match section.kind {
            SectionKind::Events => {
                saw_events = true;
                if !sec_name.is_empty() {
                    events_header = sec_name;
                }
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
                        Record::Opaque(op) if lines.is_empty() => {
                            let raw = raw_span_string(&doc.source, op.span.offset, op.span.length);
                            if !raw.is_empty() {
                                events_prefix.push(raw);
                            }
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
                if saw_events && section.kind != SectionKind::ScriptInfo {
                    trailing_sections.push(render_section_verbatim(&doc.source, section, eol));
                    continue;
                }
                let entries = property_sections.entry(sec_name).or_default();
                for rec in section.records.iter() {
                    if let Record::Property(prop) = rec {
                        let k = String::from_utf8_lossy(&prop.key).trim().to_owned();
                        let v = String::from_utf8_lossy(&prop.value).trim().to_owned();
                        let raw = raw_span_string(&doc.source, prop.span.offset, prop.span.length);
                        entries.push((k, v, raw));
                    }
                }
            }
            SectionKind::Preamble => {}
            _ => {
                if saw_events {
                    trailing_sections.push(render_section_verbatim(&doc.source, section, eol));
                }
            }
        }
    }

    ParsedAss {
        eol,
        property_sections,
        style_sections,
        lines,
        line_spans,
        events_format_end,
        events_header,
        events_format,
        events_prefix,
        trailing_sections,
    }
}

fn render_section_verbatim(
    source: &[u8],
    section: &hikari_subtitle::Section<SharedLine>,
    eol: &str,
) -> String {
    let mut out = String::new();
    if !section.header.is_empty() {
        out.push_str(&String::from_utf8_lossy(&section.header));
        out.push_str(eol);
    }
    for rec in section.records.iter() {
        let span = match rec {
            Record::Format(r) => Some(r.span),
            Record::Property(r) => Some(r.span),
            Record::Style(r) => Some(r.span),
            Record::Opaque(r) => Some(r.span),
            Record::Line(l) => Some(l.view().span),
        };
        if let Some(sp) = span {
            out.push_str(&raw_span_string(source, sp.offset, sp.length));
            out.push_str(eol);
        }
    }
    out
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
                    key: (*k).to_owned(),
                    kind: ChangeKind::Removed,
                    old_value: Some((*old_v).to_owned()),
                    new_value: None,
                }),
                Some(new_v) if new_v != old_v => diffs.push(PropertyDiff {
                    section: sec.clone(),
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

/// Computes ordered identical anchors in O(N log N) via prefix/suffix trim + Patience LIS + bounded DP.
pub(crate) fn match_identical_lines(
    old: &[AssLineSnapshot],
    new: &[AssLineSnapshot],
) -> Vec<(usize, usize)> {
    let mut anchors = Vec::new();
    match_range(old, 0, old.len(), new, 0, new.len(), &mut anchors);
    anchors
}

fn match_range(
    old: &[AssLineSnapshot],
    mut old_lo: usize,
    mut old_hi: usize,
    new: &[AssLineSnapshot],
    mut new_lo: usize,
    mut new_hi: usize,
    out: &mut Vec<(usize, usize)>,
) {
    while old_lo < old_hi && new_lo < new_hi && old[old_lo].semantic_eq(&new[new_lo]) {
        out.push((old_lo, new_lo));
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
        let mut old_counts: HashMap<SemanticKey<'_>, (usize, usize)> = HashMap::new();
        for (idx, line) in old.iter().enumerate().take(old_hi).skip(old_lo) {
            let entry = old_counts.entry(SemanticKey(line)).or_insert((0, idx));
            entry.0 += 1;
        }
        let mut new_counts: HashMap<SemanticKey<'_>, (usize, usize)> = HashMap::new();
        for (idx, line) in new.iter().enumerate().take(new_hi).skip(new_lo) {
            let entry = new_counts.entry(SemanticKey(line)).or_insert((0, idx));
            entry.0 += 1;
        }

        let mut unique_pairs: Vec<(usize, usize)> = Vec::new();
        for (oi, line) in old.iter().enumerate().take(old_hi).skip(old_lo) {
            let key = SemanticKey(line);
            if old_counts.get(&key).is_some_and(|&(c, _)| c == 1)
                && let Some(&(1, ni)) = new_counts.get(&key)
            {
                unique_pairs.push((oi, ni));
            }
        }

        if !unique_pairs.is_empty() {
            let lis = longest_increasing_pairs(&unique_pairs);
            let mut prev_o = old_lo;
            let mut prev_n = new_lo;
            for (oi, ni) in lis {
                match_range(old, prev_o, oi, new, prev_n, ni, out);
                out.push((oi, ni));
                prev_o = oi + 1;
                prev_n = ni + 1;
            }
            match_range(old, prev_o, old_hi, new, prev_n, new_hi, out);
        } else {
            match_duplicates_ordered(old, old_lo, old_hi, new, new_lo, new_hi, out);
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

fn match_duplicates_ordered(
    old: &[AssLineSnapshot],
    old_lo: usize,
    old_hi: usize,
    new: &[AssLineSnapshot],
    new_lo: usize,
    new_hi: usize,
    out: &mut Vec<(usize, usize)>,
) {
    let m = old_hi - old_lo;
    let n = new_hi - new_lo;
    if m.saturating_mul(n) <= 65_536 {
        let mut dp = vec![0u32; (m + 1) * (n + 1)];
        let stride = n + 1;
        for i in (0..m).rev() {
            for j in (0..n).rev() {
                dp[i * stride + j] = if old[old_lo + i].semantic_eq(&new[new_lo + j]) {
                    dp[(i + 1) * stride + (j + 1)] + 1
                } else {
                    dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
                };
            }
        }
        let mut i = 0;
        let mut j = 0;
        while i < m && j < n {
            if old[old_lo + i].semantic_eq(&new[new_lo + j]) {
                out.push((old_lo + i, new_lo + j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
                i += 1;
            } else {
                j += 1;
            }
        }
        return;
    }

    let mut positions: HashMap<SemanticKey<'_>, Vec<usize>> = HashMap::new();
    for (j, line) in new.iter().enumerate().take(new_hi).skip(new_lo) {
        positions.entry(SemanticKey(line)).or_default().push(j);
    }
    let mut next_new = new_lo;
    for (i, line) in old.iter().enumerate().take(old_hi).skip(old_lo) {
        if let Some(list) = positions.get(&SemanticKey(line)) {
            let p = list.partition_point(|&idx| idx < next_new);
            if p < list.len() {
                let ni = list[p];
                out.push((i, ni));
                next_new = ni + 1;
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

    let m = a.len();
    let n = b.len();
    if m.saturating_mul(n) > 16_384 {
        push(&mut spans, TextDiffKind::Removed, old);
        push(&mut spans, TextDiffKind::Added, new);
        return spans;
    }

    let stride = n + 1;
    let mut dp = vec![0u32; (m + 1) * stride];
    for i in (0..m).rev() {
        for j in (0..n).rev() {
            dp[i * stride + j] = if a[i] == b[j] {
                dp[(i + 1) * stride + (j + 1)] + 1
            } else {
                dp[(i + 1) * stride + j].max(dp[i * stride + (j + 1)])
            };
        }
    }

    let mut i = 0;
    let mut j = 0;
    while i < m && j < n {
        if a[i] == b[j] {
            push(&mut spans, TextDiffKind::Equal, a[i]);
            i += 1;
            j += 1;
        } else if dp[(i + 1) * stride + j] >= dp[i * stride + (j + 1)] {
            push(&mut spans, TextDiffKind::Removed, a[i]);
            i += 1;
        } else {
            push(&mut spans, TextDiffKind::Added, b[j]);
            j += 1;
        }
    }
    while i < m {
        push(&mut spans, TextDiffKind::Removed, a[i]);
        i += 1;
    }
    while j < n {
        push(&mut spans, TextDiffKind::Added, b[j]);
        j += 1;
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

/// Source key used when publishing VCS row marks into [`hikari_seams::RowMarksStore`].
pub const VCS_ROW_MARKS_SOURCE: &str = "vcs.diff";

/// Anchor for one or more removed lines between live Grid rows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RemovedAnchor {
    pub anchor_line: Option<LineId>,
    pub removed_count: usize,
}

/// Result of projecting an [`AssDiff`] onto live [`LineId`]s for the Grid gutter.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct VcsRowMarksProjection {
    pub marks: Vec<RowMark>,
    pub removed_anchors: Vec<RemovedAnchor>,
}

/// Projects an [`AssDiff`] (`ref` → live document) onto live [`LineId`]s for [`RowMarksStore`].
pub fn project_vcs_row_marks(diff: &AssDiff, live_line_ids: &[LineId]) -> VcsRowMarksProjection {
    let mut marks = Vec::new();
    let mut removed_anchors = Vec::new();
    let mut pending_removed = 0usize;

    for row in &diff.lines {
        match row.kind {
            LineDiffKind::Removed => {
                pending_removed += 1;
            }
            LineDiffKind::Unchanged | LineDiffKind::Added | LineDiffKind::Changed => {
                let live_id = row
                    .new_index
                    .and_then(|idx| live_line_ids.get(idx).copied());
                if pending_removed > 0 {
                    removed_anchors.push(RemovedAnchor {
                        anchor_line: live_id,
                        removed_count: pending_removed,
                    });
                    if let Some(id) = live_id {
                        marks.push(RowMark {
                            line: id,
                            kind: RowMarkKind::Removed,
                            command_id: None,
                        });
                    }
                    pending_removed = 0;
                }
                if let Some(id) = live_id {
                    match row.kind {
                        LineDiffKind::Added => marks.push(RowMark {
                            line: id,
                            kind: RowMarkKind::Added,
                            command_id: None,
                        }),
                        LineDiffKind::Changed => marks.push(RowMark {
                            line: id,
                            kind: RowMarkKind::Changed,
                            command_id: None,
                        }),
                        _ => {}
                    }
                }
            }
        }
    }

    if pending_removed > 0 {
        let trailing_anchor = live_line_ids.last().copied();
        removed_anchors.push(RemovedAnchor {
            anchor_line: trailing_anchor,
            removed_count: pending_removed,
        });
        if let Some(id) = trailing_anchor {
            marks.push(RowMark {
                line: id,
                kind: RowMarkKind::Removed,
                command_id: None,
            });
        }
    }

    VcsRowMarksProjection {
        marks,
        removed_anchors,
    }
}

/// Publishes VCS diff row marks into `store` under [`VCS_ROW_MARKS_SOURCE`].
pub fn publish_vcs_row_marks(
    store: &mut RowMarksStore,
    diff: &AssDiff,
    live_line_ids: &[LineId],
) -> VcsRowMarksProjection {
    let projection = project_vcs_row_marks(diff, live_line_ids);
    store.replace_source(VCS_ROW_MARKS_SOURCE, projection.marks.clone());
    projection
}
