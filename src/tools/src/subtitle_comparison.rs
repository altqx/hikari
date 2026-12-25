use std::collections::{BTreeMap, BTreeSet};

use hikari_document::SubtitleDocument;
use hikari_seams::{ComparisonSnapshot, LineComparisonMarks};
use hikari_subtitle::{Line, LineId, LineVisibility, decode_styles};

pub mod compare_by {
    pub const TIMES: i32 = 1;
    pub const STYLES: i32 = 2;
    pub const CHOSEN_STYLES: i32 = 4;
    pub const VISIBLE: i32 = 8;
    pub const SELECTIONS: i32 = 16;
}

/// Character unit for diff offsets: UTF-16 code units (Windows legacy) or Unicode scalar values.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextUnits {
    Utf16,
    CodePoints,
}

#[cfg(windows)]
pub const LEGACY_TEXT_UNITS: TextUnits = TextUnits::Utf16;

#[cfg(not(windows))]
pub const LEGACY_TEXT_UNITS: TextUnits = TextUnits::CodePoints;

/// Comparison outcome for a single row (`marks` starts with `1` followed by inclusive `[start, end]` pairs).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LineComparison {
    pub matched_row: Option<usize>,
    pub differences: bool,
    pub marks: Vec<i32>,
}

impl Default for LineComparison {
    fn default() -> Self {
        Self {
            matched_row: None,
            differences: true,
            marks: Vec::new(),
        }
    }
}

impl LineComparison {
    pub fn mismatch(&self) -> bool {
        !self.marks.is_empty()
    }

    pub const fn is_match(&self) -> bool {
        !self.differences
    }
}

/// Document input for [`compare_subtitles`].
pub struct ComparedDocument<'a> {
    pub document: &'a SubtitleDocument,
    pub selected: BTreeSet<LineId>,
    pub translation_mode: bool,
}

/// Per-row comparison tables for both documents.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ComparisonResult {
    pub first: Vec<LineComparison>,
    pub second: Vec<LineComparison>,
}

/// UTF-16 span of one differing run in the shown text.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MarkedRun {
    pub start: usize,
    pub length: usize,
}

/// One style toggle entry returned by [`SubtitleComparison::open_menu`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MenuStyle {
    pub name: Vec<u8>,
    pub checked: bool,
}

fn to_utf16(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes).encode_utf16().collect()
}

fn pair_at(s: &[u16], i: usize) -> bool {
    (0xD800..0xDC00).contains(&s[i]) && i + 1 < s.len() && (0xDC00..0xE000).contains(&s[i + 1])
}

fn code_points(s: &[u16]) -> Vec<u32> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0;
    while i < s.len() {
        if pair_at(s, i) {
            let hi = (s[i] - 0xD800) as u32;
            let lo = (s[i + 1] - 0xDC00) as u32;
            out.push(0x10000 + (hi << 10) + lo);
            i += 2;
        } else {
            out.push(s[i] as u32);
            i += 1;
        }
    }
    out
}

/// Returns the compared UTF-16 text for `line` (translation in translation mode when present, else text).
pub fn compared_text(line: &Line, translation_mode: bool) -> Vec<u16> {
    let bytes = if translation_mode && !line.translation().is_empty() {
        line.translation()
    } else {
        &line.text
    };
    to_utf16(bytes)
}

const MAX_DIFF_CELLS: usize = 4_000_000;

fn compare_elements<T: PartialEq>(
    first_compare: &mut LineComparison,
    second_compare: &mut LineComparison,
    first: &[T],
    second: &[T],
) {
    if first == second {
        first_compare.differences = false;
        second_compare.differences = false;
        return;
    }
    first_compare.marks.push(1);
    second_compare.marks.push(1);

    let l1 = first.len();
    let l2 = second.len();
    let w = l2 + 1;
    let Some(cells) = (l1 + 1).checked_mul(w) else {
        return;
    };
    if cells > MAX_DIFF_CELLS {
        return;
    }
    let mut dpt = Vec::new();
    if dpt.try_reserve_exact(cells).is_err() {
        return;
    }
    dpt.resize(cells, 0usize);

    for i1 in 1..=l1 {
        for i2 in 1..=l2 {
            if first[l1 - i1] == second[l2 - i2] {
                dpt[w * i1 + i2] = dpt[w * (i1 - 1) + (i2 - 1)] + 1;
            } else if dpt[w * (i1 - 1) + i2] > dpt[w * i1 + (i2 - 1)] {
                dpt[w * i1 + i2] = dpt[w * (i1 - 1) + i2];
            } else {
                dpt[w * i1 + i2] = dpt[w * i1 + (i2 - 1)];
            }
        }
    }

    let mut sfirst: i32 = -1;
    let mut ssecond: i32 = -1;
    let mut i1 = l1;
    let mut i2 = l2;
    loop {
        if i1 > 0 && i2 > 0 && first[l1 - i1] == second[l2 - i2] {
            if sfirst >= 0 {
                first_compare.marks.push(sfirst);
                first_compare.marks.push((l1 - i1) as i32 - 1);
                sfirst = -1;
            }
            if ssecond >= 0 {
                second_compare.marks.push(ssecond);
                second_compare.marks.push((l2 - i2) as i32 - 1);
                ssecond = -1;
            }
            i1 -= 1;
            i2 -= 1;
            continue;
        }
        if i1 > 0 && (i2 == 0 || dpt[w * (i1 - 1) + i2] >= dpt[w * i1 + (i2 - 1)]) {
            if sfirst == -1 {
                sfirst = (l1 - i1) as i32;
            }
            i1 -= 1;
            continue;
        }
        if i2 > 0 && (i1 == 0 || dpt[w * (i1 - 1) + i2] < dpt[w * i1 + (i2 - 1)]) {
            if ssecond == -1 {
                ssecond = (l2 - i2) as i32;
            }
            i2 -= 1;
            continue;
        }
        break;
    }
    if sfirst >= 0 {
        first_compare.marks.push(sfirst);
        first_compare.marks.push((l1 - i1) as i32 - 1);
    }
    if ssecond >= 0 {
        second_compare.marks.push(ssecond);
        second_compare.marks.push((l2 - i2) as i32 - 1);
    }
}

/// Computes suffix-anchored LCS diff marks over UTF-16 units.
pub fn compare_texts_u16(
    first_compare: &mut LineComparison,
    second_compare: &mut LineComparison,
    first: &[u16],
    second: &[u16],
) {
    compare_elements(first_compare, second_compare, first, second);
}

/// Computes suffix-anchored LCS diff marks over Unicode code points.
pub fn compare_texts_u32(
    first_compare: &mut LineComparison,
    second_compare: &mut LineComparison,
    first: &[u32],
    second: &[u32],
) {
    compare_elements(first_compare, second_compare, first, second);
}

/// Converts one inclusive `[start, end]` mark pair into a UTF-16 slice offset and length in `shown`.
pub fn marked_run(shown: &[u16], start: i32, end: i32, units: TextUnits) -> Option<MarkedRun> {
    if start < 0 || end < start {
        return None;
    }
    if units == TextUnits::Utf16 {
        let from = start as usize;
        if from >= shown.len() {
            return None;
        }
        let to = (end as usize + 1).min(shown.len());
        return Some(MarkedRun {
            start: from,
            length: to - from,
        });
    }
    let mut from = shown.len();
    let mut to = shown.len();
    let after = i64::from(end) + 1;
    let mut index = 0i64;
    let mut i = 0usize;
    while i < shown.len() {
        if index == i64::from(start) {
            from = i;
        }
        if index == after {
            to = i;
            break;
        }
        if pair_at(shown, i) {
            i += 1;
        }
        i += 1;
        index += 1;
    }
    if from >= shown.len() {
        return None;
    }
    Some(MarkedRun {
        start: from,
        length: to - from,
    })
}

/// Compares two documents row-by-row according to `compare_by` flags and `chosen_styles`.
pub fn compare_subtitles(
    first: &ComparedDocument<'_>,
    second: &ComparedDocument<'_>,
    compare_by: i32,
    chosen_styles: &[Vec<u8>],
    units: TextUnits,
) -> ComparisonResult {
    let by_visible = (compare_by & compare_by::VISIBLE) != 0;
    let by_times = (compare_by & compare_by::TIMES) != 0;
    let by_styles = (compare_by & compare_by::STYLES) != 0;
    let by_chosen_styles = !chosen_styles.is_empty();
    let by_selections = (compare_by & compare_by::SELECTIONS) != 0;

    let lines1: Vec<&Line> = first.document.lines().map(|l| &**l).collect();
    let lines2: Vec<&Line> = second.document.lines().map(|l| &**l).collect();
    let mut result = ComparisonResult {
        first: vec![LineComparison::default(); lines1.len()],
        second: vec![LineComparison::default(); lines2.len()],
    };

    let mut last_j = 0usize;
    for (i, dial1) in lines1.iter().enumerate() {
        if by_visible && dial1.visibility == LineVisibility::Hidden {
            continue;
        }
        for (j, dial2) in lines2.iter().enumerate().skip(last_j) {
            if by_visible && dial2.visibility == LineVisibility::Hidden {
                continue;
            }
            if by_times
                && (dial1.start.value.microseconds() / 1000
                    != dial2.start.value.microseconds() / 1000
                    || dial1.end.value.microseconds() / 1000
                        != dial2.end.value.microseconds() / 1000)
            {
                continue;
            }
            if by_styles && dial1.style != dial2.style {
                continue;
            }
            if by_chosen_styles
                && (!chosen_styles.iter().any(|s| s == &dial1.style) || dial1.style != dial2.style)
            {
                continue;
            }
            if by_selections
                && (!first.selected.contains(&dial1.id) || !second.selected.contains(&dial2.id))
            {
                continue;
            }
            let text1 = compared_text(dial1, first.translation_mode);
            let text2 = compared_text(dial2, second.translation_mode);
            if units == TextUnits::CodePoints {
                compare_texts_u32(
                    &mut result.first[i],
                    &mut result.second[j],
                    &code_points(&text1),
                    &code_points(&text2),
                );
            } else {
                compare_texts_u16(&mut result.first[i], &mut result.second[j], &text1, &text2);
            }
            result.first[i].matched_row = Some(j);
            result.second[j].matched_row = Some(i);
            last_j = j + 1;
            break;
        }
    }
    result
}

/// Returns `first`'s style names (in document order) that also appear in `second`.
pub fn common_styles(first: &SubtitleDocument, second: &SubtitleDocument) -> Vec<Vec<u8>> {
    let styles2 = decode_styles(second);
    decode_styles(first)
        .into_iter()
        .filter(|s1| styles2.iter().any(|s2| s2.name == s1.name))
        .map(|s1| s1.name)
        .collect()
}

/// Builds an O(1)-lookup [`ComparisonSnapshot`] for Grid paint from a document and its comparison table.
pub fn build_comparison_snapshot(
    generation: u64,
    document: &SubtitleDocument,
    table: &[LineComparison],
    translation_mode: bool,
    units: TextUnits,
) -> ComparisonSnapshot {
    let rows: Vec<(LineId, LineComparisonMarks)> = document
        .lines()
        .zip(table.iter())
        .map(|(line, cmp)| {
            let mut diff_ranges = Vec::new();
            if cmp.marks.len() > 2 {
                let shown = compared_text(line, translation_mode);
                for &[start, end] in cmp.marks[1..].as_chunks::<2>().0 {
                    if let Some(run) = marked_run(&shown, start, end, units) {
                        diff_ranges.push(run.start..run.start + run.length);
                    }
                }
            }
            (
                line.id,
                LineComparisonMarks {
                    matched_row: cmp.matched_row,
                    differences: cmp.differences,
                    diff_ranges,
                },
            )
        })
        .collect();
    ComparisonSnapshot::build(generation, rows)
}

/// Application state tracking an active subtitle comparison pair and chosen styles.
#[derive(Clone, Debug, Default)]
pub struct SubtitleComparison {
    chosen_styles: Vec<Vec<u8>>,
    tables: BTreeMap<u64, Vec<LineComparison>>,
    first: Option<u64>,
    second: Option<u64>,
    active: bool,
    generation: u64,
}

impl SubtitleComparison {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open_menu(&mut self, common: &[Vec<u8>], option_styles: &[Vec<u8>]) -> Vec<MenuStyle> {
        let mut items = Vec::with_capacity(common.len());
        for name in common {
            let checked = option_styles.iter().any(|s| s == name);
            items.push(MenuStyle {
                name: name.clone(),
                checked,
            });
            if checked && !self.chosen_styles.iter().any(|s| s == name) {
                self.chosen_styles.push(name.clone());
            }
        }
        items
    }

    pub fn chosen_styles_shown(&self) -> bool {
        !self.chosen_styles.is_empty()
    }

    pub fn chosen_styles(&self) -> &[Vec<u8>] {
        &self.chosen_styles
    }

    pub fn toggle_style(&mut self, mut compare_by: i32, name: &[u8], checked: bool) -> i32 {
        if self.chosen_styles.is_empty() && (compare_by & compare_by::CHOSEN_STYLES) != 0 {
            compare_by ^= compare_by::CHOSEN_STYLES;
        }
        if let Some(pos) = self.chosen_styles.iter().position(|s| s == name) {
            if !checked {
                self.chosen_styles.remove(pos);
            }
        } else if checked {
            self.chosen_styles.push(name.to_vec());
        }
        if (!self.chosen_styles.is_empty() && (compare_by & compare_by::CHOSEN_STYLES) == 0)
            || (self.chosen_styles.is_empty() && (compare_by & compare_by::CHOSEN_STYLES) != 0)
        {
            compare_by ^= compare_by::CHOSEN_STYLES;
        }
        compare_by
    }

    pub const fn toggle_bit(compare_by: i32, bit: i32) -> i32 {
        compare_by ^ bit
    }

    pub fn compare(
        &mut self,
        first: u64,
        second: u64,
        a: &ComparedDocument<'_>,
        b: &ComparedDocument<'_>,
        compare_by: i32,
    ) {
        self.tables.clear();
        self.first = Some(first);
        self.second = Some(second);
        self.recompare(a, b, compare_by);
        self.active = true;
    }

    pub fn recompare(
        &mut self,
        a: &ComparedDocument<'_>,
        b: &ComparedDocument<'_>,
        compare_by: i32,
    ) {
        let (Some(first), Some(second)) = (self.first, self.second) else {
            return;
        };
        let result = compare_subtitles(a, b, compare_by, &self.chosen_styles, LEGACY_TEXT_UNITS);
        self.tables.insert(first, result.first);
        self.tables.insert(second, result.second);
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn remove(&mut self) {
        self.tables.clear();
        self.first = None;
        self.second = None;
        self.active = false;
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn replaced(&mut self, old: u64, replacement: u64) {
        self.tables.remove(&old);
        if self.first == Some(old) {
            self.first = Some(replacement);
        }
        if self.second == Some(old) {
            self.second = Some(replacement);
        }
        self.generation = self.generation.wrapping_add(1);
    }

    pub fn forget(&mut self, id: u64) {
        self.tables.remove(&id);
        self.generation = self.generation.wrapping_add(1);
    }

    pub const fn active(&self) -> bool {
        self.active
    }

    pub const fn first(&self) -> Option<u64> {
        self.first
    }

    pub const fn second(&self) -> Option<u64> {
        self.second
    }

    pub fn tabled(&self) -> Vec<u64> {
        self.tables.keys().copied().collect()
    }

    pub fn table(&self, id: u64) -> Option<&[LineComparison]> {
        self.tables.get(&id).map(Vec::as_slice)
    }

    /// Produces a [`ComparisonSnapshot`] for Grid painting of `id`.
    pub fn snapshot_for(
        &self,
        id: u64,
        document: &SubtitleDocument,
        translation_mode: bool,
    ) -> ComparisonSnapshot {
        let Some(table) = self.table(id) else {
            return ComparisonSnapshot::inactive(self.generation);
        };
        build_comparison_snapshot(
            self.generation,
            document,
            table,
            translation_mode,
            LEGACY_TEXT_UNITS,
        )
    }
}
