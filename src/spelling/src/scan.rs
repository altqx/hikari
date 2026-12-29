use crate::scripts::{Script, script_of};
use crate::segment::{
    CaseMapping, SpellingText, WordSegment, WordSegmenter, is_sea_non_letter_mark, is_sea_script,
};
use hikari_subtitle::SubtitleFormat;
use std::ops::Range;
use unicode_segmentation::UnicodeSegmentation;

/// A misspelled word and its half-open UTF-8 byte range in the checked text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misspell {
    pub word: String,
    pub range: Range<usize>,
}

/// Kind of highlight mark produced by [`check_text_and_brackets_into`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SpellMarkKind {
    Bracket,
    Misspell(Misspell),
}

/// One contiguous highlight span and its associated error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpellMark {
    pub range: Range<usize>,
    pub kind: SpellMarkKind,
}

/// All bracket and spelling marks for a single subtitle line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SpellMarks {
    pub marks: Vec<SpellMark>,
}

impl SpellMarks {
    pub fn clear(&mut self) {
        self.marks.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    pub fn len(&self) -> usize {
        self.marks.len()
    }

    /// Returns the index of the first misspelled-word mark whose outer span contains `byte_offset`.
    pub fn misspell_at(&self, byte_offset: usize) -> Option<usize> {
        self.marks.iter().position(|mark| match &mark.kind {
            SpellMarkKind::Misspell(m) => m.range.contains(&byte_offset),
            SpellMarkKind::Bracket => false,
        })
    }
}

/// Reusable scratch buffers for zero-allocation repeated line checks.
#[derive(Debug, Default)]
pub struct SpellScratch {
    text: String,
    offsets: Vec<usize>,
    segments: Vec<WordSegment>,
}

impl SpellScratch {
    pub fn new() -> Self {
        Self::default()
    }
}

#[derive(Clone, Copy)]
struct Syntax {
    line_format: bool,
    split: char,
    open: char,
    close: char,
}

const fn syntax_of(format: SubtitleFormat) -> Syntax {
    let line_format = matches!(
        format,
        SubtitleFormat::TmPlayer | SubtitleFormat::MicroDvd | SubtitleFormat::Mpl2
    );
    Syntax {
        line_format,
        split: if line_format { '|' } else { '\\' },
        open: if matches!(format, SubtitleFormat::Srt) {
            '<'
        } else {
            '{'
        },
        close: if matches!(format, SubtitleFormat::Srt) {
            '>'
        } else {
            '}'
        },
    }
}

fn push_checked_char(
    ch: char,
    raw_offset: usize,
    check_text: &mut String,
    offsets: &mut Vec<usize>,
) {
    let start_len = check_text.len();
    check_text.push(ch);
    let len = check_text.len() - start_len;
    for byte in 0..len {
        offsets.push(raw_offset + byte);
    }
}

fn collect_text(
    text: &str,
    format: SubtitleFormat,
    check_text: &mut String,
    offsets: &mut Vec<usize>,
) {
    check_text.clear();
    offsets.clear();
    let syntax = syntax_of(format);
    let bytes = text.as_bytes();
    let mut block = false;
    let mut drawing = false;
    let mut i = 0;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();
        if block
            && ch == 'p'
            && i > 0
            && bytes[i - 1] == b'\\'
            && i + 1 < bytes.len()
            && bytes[i + 1].is_ascii_digit()
        {
            drawing = bytes[i + 1] != b'0';
        }
        if ch == syntax.open {
            block = true;
            i += ch_len;
            continue;
        }
        if ch == syntax.close {
            block = false;
            i += ch_len;
            continue;
        }
        if !block && !drawing {
            if ch == syntax.split {
                if syntax.line_format {
                    check_text.push(' ');
                    offsets.push(i);
                } else if i + ch_len < bytes.len() {
                    let next_offset = i + ch_len;
                    let next = text[next_offset..].chars().next().unwrap();
                    let next_len = next.len_utf8();
                    if next == 'N' || next == 'n' || next == 'h' {
                        check_text.push_str("  ");
                        offsets.push(i);
                        offsets.push(next_offset);
                    } else {
                        push_checked_char(ch, i, check_text, offsets);
                        push_checked_char(next, next_offset, check_text, offsets);
                    }
                    i = next_offset + next_len;
                    continue;
                } else {
                    check_text.push(ch);
                    check_text.push(ch);
                    offsets.push(i);
                    offsets.push(i + 1);
                }
            } else {
                push_checked_char(ch, i, check_text, offsets);
            }
        }
        i += ch_len;
    }
}

const MAX_DP_GRAPHEMES: usize = 64;
const MAX_DP_WORD_GRAPHEMES: usize = 24;

fn sea_segment_script(chunk: &str, seg: WordSegment) -> Option<Script> {
    if !seg.letters || seg.is_empty() {
        return None;
    }
    let mut found = None;
    for ch in chunk[seg.start..seg.end].chars() {
        let script = script_of(ch)?;
        if !is_sea_script(script) {
            return None;
        }
        match found {
            None => found = Some(script),
            Some(prev) if prev == script => {}
            Some(_) => return None,
        }
    }
    found
}

struct SubwordCache<'a, F> {
    span: &'a str,
    g: Vec<usize>,
    n: usize,
    skip_full: bool,
    table: Vec<u8>,
    word_check: &'a mut F,
}

impl<'a, F: FnMut(&str) -> bool> SubwordCache<'a, F> {
    fn new(span: &'a str, g: Vec<usize>, n: usize, skip_full: bool, word_check: &'a mut F) -> Self {
        Self {
            span,
            g,
            n,
            skip_full,
            table: vec![0u8; n * (n + 1)],
            word_check,
        }
    }

    fn is_valid(&mut self, a: usize, b: usize) -> bool {
        if self.skip_full && a == 0 && b == self.n {
            return false;
        }
        let slot = a * (self.n + 1) + b;
        match self.table[slot] {
            1 => return false,
            2 => return true,
            _ => {}
        }
        let sub = &self.span[self.g[a]..self.g[b]];
        let ok = if b - a == 1
            && !sub
                .chars()
                .any(|c| c.is_alphabetic() && !is_sea_non_letter_mark(c))
        {
            false
        } else {
            (self.word_check)(sub)
        };
        self.table[slot] = if ok { 2 } else { 1 };
        ok
    }
}

fn reconcile_unknown_sea_span<F, E>(
    chunk: &str,
    span_start: usize,
    span_end: usize,
    skip_full: bool,
    word_check: &mut F,
    emit: &mut E,
) where
    F: FnMut(&str) -> bool,
    E: FnMut(usize, usize),
{
    let span = &chunk[span_start..span_end];
    let mut g = Vec::new();
    for (idx, _) in span.grapheme_indices(true) {
        g.push(idx);
        if g.len() > MAX_DP_GRAPHEMES {
            emit(span_start, span_end);
            return;
        }
    }
    let n = g.len();
    if n <= 1 {
        emit(span_start, span_end);
        return;
    }
    g.push(span.len());

    let mut cache = SubwordCache::new(span, g, n, skip_full, word_check);

    let mut min_pieces = vec![u16::MAX; n + 1];
    min_pieces[0] = 0;
    for a in 0..n {
        if min_pieces[a] == u16::MAX {
            continue;
        }
        let next_pieces = min_pieces[a].saturating_add(1);
        let b_max = n.min(a + MAX_DP_WORD_GRAPHEMES);
        for (b, slot) in min_pieces
            .iter_mut()
            .enumerate()
            .take(b_max + 1)
            .skip(a + 1)
        {
            if next_pieces < *slot && cache.is_valid(a, b) {
                *slot = next_pieces;
            }
        }
    }
    if min_pieces[n] < u16::MAX {
        return;
    }

    const INF: (u16, u16, u16) = (u16::MAX, u16::MAX, u16::MAX);
    let mut dp_valid = vec![INF; n + 1];
    let mut dp_unk = vec![INF; n + 1];
    let mut prev_valid: Vec<Option<(usize, bool)>> = vec![None; n + 1];
    let mut prev_unk: Vec<Option<bool>> = vec![None; n + 1];
    dp_valid[0] = (0, 0, 0);

    for i in 0..n {
        if dp_valid[i] != INF {
            let (ug, us, pc) = dp_valid[i];
            let cand = (ug + 1, us + 1, pc + 1);
            if cand < dp_unk[i + 1] {
                dp_unk[i + 1] = cand;
                prev_unk[i + 1] = Some(true);
            }
        }
        if dp_unk[i] != INF {
            let (ug, us, pc) = dp_unk[i];
            let cand = (ug + 1, us, pc);
            if cand < dp_unk[i + 1] {
                dp_unk[i + 1] = cand;
                prev_unk[i + 1] = Some(false);
            }
        }

        let (src_cost, src_valid) = if dp_valid[i] <= dp_unk[i] {
            (dp_valid[i], true)
        } else {
            (dp_unk[i], false)
        };
        if src_cost == INF {
            continue;
        }
        let (ug, us, pc) = src_cost;
        let cand = (ug, us, pc + 1);
        let b_max = n.min(i + MAX_DP_WORD_GRAPHEMES);
        for b in (i + 1)..=b_max {
            if cand < dp_valid[b] && cache.is_valid(i, b) {
                dp_valid[b] = cand;
                prev_valid[b] = Some((i, src_valid));
            }
        }
    }

    let g = cache.g;

    let mut pos = n;
    let mut in_valid = dp_valid[n] <= dp_unk[n];
    let mut pieces: Vec<(usize, usize, bool)> = Vec::new();
    while pos > 0 {
        if in_valid {
            let Some((prev_pos, prev_was_valid)) = prev_valid[pos] else {
                emit(span_start, span_end);
                return;
            };
            pieces.push((prev_pos, pos, true));
            pos = prev_pos;
            in_valid = prev_was_valid;
        } else {
            let Some(prev_was_valid) = prev_unk[pos] else {
                emit(span_start, span_end);
                return;
            };
            if let Some(last) = pieces.last_mut()
                && !last.2
                && last.0 == pos
            {
                last.0 = pos - 1;
            } else {
                pieces.push((pos - 1, pos, false));
            }
            pos -= 1;
            in_valid = prev_was_valid;
        }
    }
    pieces.reverse();

    let len = pieces.len();
    let mut keep_valid = vec![true; len];
    for idx in 0..len {
        let (a, b, is_valid) = pieces[idx];
        if !is_valid || b - a != 1 {
            continue;
        }
        let left_unk = idx > 0 && !pieces[idx - 1].2;
        let right_unk = idx + 1 < len && !pieces[idx + 1].2;
        if !left_unk && !right_unk {
            continue;
        }
        let left_valid = idx > 0 && pieces[idx - 1].2;
        let right_valid = idx + 1 < len && pieces[idx + 1].2;
        let isolated = !left_valid && !right_valid;
        let adjacent_tiny_unk = (left_unk && pieces[idx - 1].1 - pieces[idx - 1].0 == 1)
            || (right_unk && pieces[idx + 1].1 - pieces[idx + 1].0 == 1);
        if isolated || adjacent_tiny_unk {
            keep_valid[idx] = false;
        }
    }

    let mut unk_range: Option<(usize, usize)> = None;
    for (idx, &(a, b, is_valid)) in pieces.iter().enumerate() {
        if is_valid && keep_valid[idx] {
            if let Some((ua, ub)) = unk_range.take() {
                emit(span_start + g[ua], span_start + g[ub]);
            }
        } else {
            match &mut unk_range {
                Some((_, ub)) => *ub = b,
                None => unk_range = Some((a, b)),
            }
        }
    }
    if let Some((ua, ub)) = unk_range {
        emit(span_start + g[ua], span_start + g[ub]);
    }
}

fn flush_unresolved_sea_segments<F, E>(
    chunk: &str,
    run: &[WordSegment],
    u_start: usize,
    u_end: usize,
    word_check: &mut F,
    emit: &mut E,
) where
    F: FnMut(&str) -> bool,
    E: FnMut(usize, usize),
{
    if u_end - u_start == 1 {
        let seg = run[u_start];
        reconcile_unknown_sea_span(chunk, seg.start, seg.end, true, word_check, emit);
        return;
    }
    let span_start = run[u_start].start;
    let span_end = run[u_end - 1].end;
    let grapheme_count = chunk[span_start..span_end]
        .graphemes(true)
        .take(MAX_DP_GRAPHEMES + 1)
        .count();
    if grapheme_count <= MAX_DP_GRAPHEMES {
        reconcile_unknown_sea_span(
            chunk,
            span_start,
            span_end,
            u_end - u_start <= 3,
            word_check,
            emit,
        );
    } else {
        for seg in &run[u_start..u_end] {
            reconcile_unknown_sea_span(chunk, seg.start, seg.end, true, word_check, emit);
        }
    }
}

fn reconcile_sea_run<F, E>(chunk: &str, run: &[WordSegment], word_check: &mut F, emit: &mut E)
where
    F: FnMut(&str) -> bool,
    E: FnMut(usize, usize),
{
    if run.len() == 1 {
        let seg = run[0];
        if !word_check(&chunk[seg.start..seg.end]) {
            reconcile_unknown_sea_span(chunk, seg.start, seg.end, true, word_check, emit);
        }
        return;
    }

    let mut first_invalid = None;
    for (idx, seg) in run.iter().enumerate() {
        if !word_check(&chunk[seg.start..seg.end]) {
            first_invalid = Some(idx);
            break;
        }
    }
    let Some(first_bad) = first_invalid else {
        return;
    };

    let mut valid = vec![true; run.len()];
    valid[first_bad] = false;
    for idx in (first_bad + 1)..run.len() {
        let seg = run[idx];
        valid[idx] = word_check(&chunk[seg.start..seg.end]);
    }

    let mut unresolved: Option<(usize, usize)> = None;
    let mut i = 0;
    while i < run.len() {
        if valid[i] {
            if let Some((u_start, u_end)) = unresolved.take() {
                flush_unresolved_sea_segments(chunk, run, u_start, u_end, word_check, emit);
            }
            if i + 2 < run.len()
                && (!valid[i + 1] || !valid[i + 2])
                && word_check(&chunk[run[i].start..run[i + 2].end])
            {
                i += 3;
                continue;
            }
            if i + 1 < run.len()
                && !valid[i + 1]
                && word_check(&chunk[run[i].start..run[i + 1].end])
            {
                i += 2;
                continue;
            }
            i += 1;
            continue;
        }

        if i + 2 < run.len() && word_check(&chunk[run[i].start..run[i + 2].end]) {
            if let Some((u_start, u_end)) = unresolved.take() {
                flush_unresolved_sea_segments(chunk, run, u_start, u_end, word_check, emit);
            }
            i += 3;
            continue;
        }
        if i + 1 < run.len() && word_check(&chunk[run[i].start..run[i + 1].end]) {
            if let Some((u_start, u_end)) = unresolved.take() {
                flush_unresolved_sea_segments(chunk, run, u_start, u_end, word_check, emit);
            }
            i += 2;
            continue;
        }

        match &mut unresolved {
            Some((_, u_end)) => *u_end = i + 1,
            None => unresolved = Some((i, i + 1)),
        }
        i += 1;
    }

    if let Some((u_start, u_end)) = unresolved {
        flush_unresolved_sea_segments(chunk, run, u_start, u_end, word_check, emit);
    }
}

fn check_segments_misspells<F, E>(
    chunk: &str,
    segments: &[WordSegment],
    word_check: &mut F,
    mut emit: E,
) where
    F: FnMut(&str) -> bool,
    E: FnMut(usize, usize),
{
    let mut i = 0;
    while i < segments.len() {
        let seg = segments[i];
        if !seg.letters || seg.is_empty() {
            i += 1;
            continue;
        }
        if let Some(script) = sea_segment_script(chunk, seg) {
            let run_start = i;
            i += 1;
            while i < segments.len()
                && segments[i - 1].end == segments[i].start
                && sea_segment_script(chunk, segments[i]) == Some(script)
            {
                i += 1;
            }
            reconcile_sea_run(chunk, &segments[run_start..i], word_check, &mut emit);
            continue;
        }
        if !word_check(&chunk[seg.start..seg.end]) {
            emit(seg.start, seg.end);
        }
        i += 1;
    }
}

fn emit_misspell_span(
    chunk: &str,
    seg_start: usize,
    seg_end: usize,
    offsets: Option<&[usize]>,
    base_offset: usize,
    out: &mut SpellMarks,
) {
    let word = &chunk[seg_start..seg_end];
    if let Some(offsets) = offsets {
        let start = offsets[seg_start];
        let end = offsets[seg_end - 1] + 1;
        let misspell = Misspell {
            word: word.to_owned(),
            range: start..end,
        };
        if end - start > seg_end - seg_start {
            let mut run_start = start;
            let mut k = seg_start;
            while k + 1 < seg_end {
                let first = offsets[k];
                let second = offsets[k + 1];
                if first + 1 != second {
                    out.marks.push(SpellMark {
                        range: run_start..(first + 1),
                        kind: SpellMarkKind::Misspell(misspell.clone()),
                    });
                    run_start = second;
                }
                k += 1;
            }
            out.marks.push(SpellMark {
                range: run_start..end,
                kind: SpellMarkKind::Misspell(misspell),
            });
        } else {
            out.marks.push(SpellMark {
                range: start..end,
                kind: SpellMarkKind::Misspell(misspell),
            });
        }
    } else {
        let range = (base_offset + seg_start)..(base_offset + seg_end);
        out.marks.push(SpellMark {
            range: range.clone(),
            kind: SpellMarkKind::Misspell(Misspell {
                word: word.to_owned(),
                range,
            }),
        });
    }
}

fn emit_chunk_marks<F>(
    chunk: &str,
    offsets: Option<&[usize]>,
    base_offset: usize,
    segmenter: &WordSegmenter,
    check: &mut Option<F>,
    segments: &mut Vec<WordSegment>,
    out: &mut SpellMarks,
) where
    F: FnMut(&str) -> bool,
{
    let Some(word_check) = check.as_mut() else {
        return;
    };
    if chunk.is_empty() {
        return;
    }
    segmenter.segment_into(chunk, segments);
    check_segments_misspells(chunk, segments, word_check, |start, end| {
        emit_misspell_span(chunk, start, end, offsets, base_offset, out);
    });
}

/// Checks `text` for misspelled words outside override blocks and drawings, plus bracket errors,
/// reusing `scratch` and writing marks into `out`.
///
/// When `check` is `None`, only bracket errors are reported. When `replace_tags_len` is `Some(n)`,
/// each tag block counts as `n` bytes in the returned offsets and in-block bracket checks are skipped.
pub fn check_text_and_brackets_into<F>(
    text: &str,
    format: SubtitleFormat,
    segmenter: &WordSegmenter,
    mut check: Option<F>,
    replace_tags_len: Option<usize>,
    scratch: &mut SpellScratch,
    out: &mut SpellMarks,
) where
    F: FnMut(&str) -> bool,
{
    out.clear();
    scratch.text.clear();
    scratch.offsets.clear();

    let push_bracket = |out: &mut SpellMarks, at: usize| {
        out.marks.push(SpellMark {
            range: at..(at + 1),
            kind: SpellMarkKind::Bracket,
        });
    };

    let syntax = syntax_of(format);
    let repltags = replace_tags_len.is_some();
    let tag_len = replace_tags_len.unwrap_or(0);
    let bytes = text.as_bytes();

    let mut block = false;
    let mut drawing = false;
    let mut last_start_bracket: Option<usize> = None;
    let mut last_end_bracket: Option<usize> = None;
    let mut last_start_t_bracket: Option<usize> = None;
    let mut last_start_c_bracket: Option<usize> = None;
    let mut last_end_c_bracket: Option<usize> = None;

    // Fast path: track a contiguous slice of `text` until a tag/escape splits it mid-chunk.
    let mut slice_start: Option<usize> = None;
    let mut slice_end: usize = 0;
    let mut slice_offset_base: usize = 0;
    let mut using_scratch = false;

    let flush_chunk = |slice_start: &mut Option<usize>,
                       slice_end: &mut usize,
                       slice_offset_base: &mut usize,
                       using_scratch: &mut bool,
                       scratch: &mut SpellScratch,
                       check: &mut Option<F>,
                       out: &mut SpellMarks| {
        if *using_scratch {
            if scratch.text.len() == scratch.offsets.len() {
                emit_chunk_marks(
                    &scratch.text,
                    Some(&scratch.offsets),
                    0,
                    segmenter,
                    check,
                    &mut scratch.segments,
                    out,
                );
            }
            scratch.text.clear();
            scratch.offsets.clear();
            *using_scratch = false;
        } else if let Some(start) = *slice_start {
            emit_chunk_marks(
                &text[start..*slice_end],
                None,
                *slice_offset_base,
                segmenter,
                check,
                &mut scratch.segments,
                out,
            );
        }
        *slice_start = None;
        *slice_end = 0;
    };

    let spill_to_scratch = |slice_start: &mut Option<usize>,
                            slice_end: &mut usize,
                            slice_offset_base: usize,
                            using_scratch: &mut bool,
                            scratch: &mut SpellScratch| {
        if *using_scratch {
            return;
        }
        *using_scratch = true;
        if let Some(start) = *slice_start {
            let chunk = &text[start..*slice_end];
            scratch.text.push_str(chunk);
            for offset in 0..chunk.len() {
                scratch.offsets.push(slice_offset_base + offset);
            }
        }
        *slice_start = None;
    };

    let mut i = 0;
    let mut tag_replace_i: usize = 0;
    while i < bytes.len() {
        let ch = text[i..].chars().next().unwrap();
        let ch_len = ch.len_utf8();

        if block {
            if ch == 'p'
                && i > 0
                && bytes[i - 1] == b'\\'
                && i + 1 < bytes.len()
                && bytes[i + 1].is_ascii_digit()
            {
                drawing = bytes[i + 1] != b'0';
            } else if !repltags {
                if ch == syntax.open
                    && let Some(c_start) = last_start_c_bracket
                {
                    push_bracket(out, c_start);
                }
                if ch == '\\' && i > 0 && bytes[i - 1] == b'\\' {
                    push_bracket(out, i);
                }
                if ch == '(' {
                    if i > 1 && bytes[i - 2] == b'\\' && bytes[i - 1] != 0 {
                        last_start_t_bracket = Some(i);
                        i += ch_len;
                        continue;
                    }
                    if last_start_bracket > last_end_bracket
                        && let Some(start) = last_start_bracket
                    {
                        push_bracket(out, start);
                    }
                    last_start_bracket = Some(i);
                }
                if ch == ')' {
                    if last_start_bracket < last_end_bracket || last_start_bracket.is_none() {
                        if let Some(t_start) = last_start_t_bracket
                            && t_start > 0
                            && (last_end_bracket.is_some_and(|e| t_start < e)
                                || last_start_bracket.is_none_or(|s| s < t_start))
                        {
                            last_start_t_bracket = None;
                            i += ch_len;
                            continue;
                        }
                        push_bracket(out, i);
                    }
                    last_end_bracket = Some(i);
                }
            }
        }

        if let Some(t_start) = last_start_t_bracket
            && !repltags
            && (ch == syntax.open || ch == syntax.close)
        {
            push_bracket(out, t_start);
            last_start_t_bracket = None;
        }

        if ch == syntax.open {
            if repltags {
                tag_replace_i += tag_len;
            }
            block = true;
            last_start_c_bracket = Some(i);
            i += ch_len;
            continue;
        }
        if ch == syntax.close {
            if !block && !repltags {
                push_bracket(out, i);
            }
            block = false;
            last_end_c_bracket = Some(i);
            i += ch_len;
            continue;
        }

        if !block && !drawing {
            if ch == syntax.split {
                if syntax.line_format {
                    flush_chunk(
                        &mut slice_start,
                        &mut slice_end,
                        &mut slice_offset_base,
                        &mut using_scratch,
                        scratch,
                        &mut check,
                        out,
                    );
                    tag_replace_i += ch_len;
                    i += ch_len;
                    continue;
                }
                if i + ch_len < bytes.len() {
                    let next_offset = i + ch_len;
                    let next = text[next_offset..].chars().next().unwrap();
                    let next_len = next.len_utf8();
                    if next == 'N' || next == 'n' {
                        flush_chunk(
                            &mut slice_start,
                            &mut slice_end,
                            &mut slice_offset_base,
                            &mut using_scratch,
                            scratch,
                            &mut check,
                            out,
                        );
                    } else if next == 'h' {
                        if using_scratch || slice_start.is_some() {
                            spill_to_scratch(
                                &mut slice_start,
                                &mut slice_end,
                                slice_offset_base,
                                &mut using_scratch,
                                scratch,
                            );
                            scratch.text.push_str("  ");
                            let off0 = if repltags { tag_replace_i } else { i };
                            let off1 = if repltags {
                                tag_replace_i + 1
                            } else {
                                next_offset
                            };
                            scratch.offsets.push(off0);
                            scratch.offsets.push(off1);
                        }
                    } else {
                        let off0 = if repltags { tag_replace_i } else { i };
                        let off1 = if repltags {
                            tag_replace_i + ch_len
                        } else {
                            next_offset
                        };
                        if !using_scratch {
                            if let Some(_start) = slice_start {
                                if slice_end == i {
                                    slice_end = next_offset + next_len;
                                } else {
                                    spill_to_scratch(
                                        &mut slice_start,
                                        &mut slice_end,
                                        slice_offset_base,
                                        &mut using_scratch,
                                        scratch,
                                    );
                                    push_checked_char(
                                        ch,
                                        off0,
                                        &mut scratch.text,
                                        &mut scratch.offsets,
                                    );
                                    push_checked_char(
                                        next,
                                        off1,
                                        &mut scratch.text,
                                        &mut scratch.offsets,
                                    );
                                }
                            } else {
                                slice_start = Some(i);
                                slice_end = next_offset + next_len;
                                slice_offset_base = off0;
                            }
                        } else {
                            push_checked_char(ch, off0, &mut scratch.text, &mut scratch.offsets);
                            push_checked_char(next, off1, &mut scratch.text, &mut scratch.offsets);
                        }
                    }
                    tag_replace_i += ch_len + next_len;
                    i = next_offset + next_len;
                    continue;
                }
                // Trailing backslash at end of text.
                flush_chunk(
                    &mut slice_start,
                    &mut slice_end,
                    &mut slice_offset_base,
                    &mut using_scratch,
                    scratch,
                    &mut check,
                    out,
                );
                tag_replace_i += ch_len + 1;
                i += ch_len;
                continue;
            }

            let mapped_offset = if repltags { tag_replace_i } else { i };
            if !using_scratch {
                if slice_start.is_none() {
                    slice_start = Some(i);
                    slice_end = i + ch_len;
                    slice_offset_base = mapped_offset;
                } else if slice_end == i {
                    slice_end = i + ch_len;
                } else {
                    spill_to_scratch(
                        &mut slice_start,
                        &mut slice_end,
                        slice_offset_base,
                        &mut using_scratch,
                        scratch,
                    );
                    push_checked_char(ch, mapped_offset, &mut scratch.text, &mut scratch.offsets);
                }
            } else {
                push_checked_char(ch, mapped_offset, &mut scratch.text, &mut scratch.offsets);
            }
            tag_replace_i += ch_len;
        }

        i += ch_len;
    }

    flush_chunk(
        &mut slice_start,
        &mut slice_end,
        &mut slice_offset_base,
        &mut using_scratch,
        scratch,
        &mut check,
        out,
    );

    if last_start_c_bracket > last_end_c_bracket
        && let Some(start) = last_start_c_bracket
    {
        push_bracket(out, start);
    }
    if last_start_bracket > last_end_bracket
        && let Some(start) = last_start_bracket
    {
        push_bracket(out, start);
    }
    if let Some(t_start) = last_start_t_bracket {
        push_bracket(out, t_start);
    }
}

/// Allocating convenience wrapper around [`check_text_and_brackets_into`].
pub fn check_text_and_brackets<F>(
    text: &str,
    format: SubtitleFormat,
    segmenter: &WordSegmenter,
    check: Option<F>,
    replace_tags_len: Option<usize>,
) -> SpellMarks
where
    F: FnMut(&str) -> bool,
{
    let mut scratch = SpellScratch::new();
    let mut out = SpellMarks::default();
    check_text_and_brackets_into(
        text,
        format,
        segmenter,
        check,
        replace_tags_len,
        &mut scratch,
        &mut out,
    );
    out
}

/// Returns misspelled words outside override blocks and drawings (no bracket errors).
pub fn check_text<F>(
    text: &str,
    format: SubtitleFormat,
    segmenter: &WordSegmenter,
    check: Option<F>,
) -> Vec<Misspell>
where
    F: FnMut(&str) -> bool,
{
    let Some(mut word_check) = check else {
        return Vec::new();
    };
    let mut check_buf = String::new();
    let mut offsets = Vec::new();
    collect_text(text, format, &mut check_buf, &mut offsets);
    if check_buf.len() != offsets.len() {
        return Vec::new();
    }
    let mut segments = Vec::new();
    segmenter.segment_into(&check_buf, &mut segments);
    let mut out = Vec::new();
    check_segments_misspells(&check_buf, &segments, &mut word_check, |start, end| {
        out.push(Misspell {
            word: check_buf[start..end].to_owned(),
            range: offsets[start]..(offsets[end - 1] + 1),
        });
    });
    out
}

/// Every letter word outside tags and drawings equal to `find` ignoring case under `cases`.
pub fn find_misspells(
    text: &str,
    find: &str,
    format: SubtitleFormat,
    segmenter: &WordSegmenter,
    cases: CaseMapping,
) -> Vec<Misspell> {
    let mut check_buf = String::new();
    let mut offsets = Vec::new();
    collect_text(text, format, &mut check_buf, &mut offsets);
    if check_buf.len() != offsets.len() {
        return Vec::new();
    }
    let lower = |s: &str| -> String { s.chars().map(|c| cases.to_lower(c)).collect() };
    if !lower(&check_buf).contains(&lower(find)) {
        return Vec::new();
    }
    let same_no_case = |a: &str, b: &str| {
        let mut ia = a.chars();
        let mut ib = b.chars();
        loop {
            match (ia.next(), ib.next()) {
                (Some(ca), Some(cb)) => {
                    if cases.to_lower(ca) != cases.to_lower(cb) {
                        return false;
                    }
                }
                (None, None) => return true,
                _ => return false,
            }
        }
    };
    let mut segments = Vec::new();
    segmenter.segment_into(&check_buf, &mut segments);
    let mut out = Vec::new();
    for seg in segments {
        if !seg.letters || seg.is_empty() {
            continue;
        }
        let word = &check_buf[seg.start..seg.end];
        if same_no_case(word, find) {
            let start = offsets[seg.start];
            let end = offsets[seg.end - 1] + 1;
            out.push(Misspell {
                word: word.to_owned(),
                range: start..end,
            });
        }
    }
    out
}

/// Replaces `text[range]` with `replacement`, preserving the tag blocks of `format` inside the word.
/// Returns the byte offset immediately after the replacement.
pub fn replace_misspell(
    misspell: &str,
    replacement: &str,
    range: Range<usize>,
    format: SubtitleFormat,
    text: &mut String,
) -> usize {
    if range.start > range.end || range.start > text.len() || !text.is_char_boundary(range.start) {
        return range.start;
    }
    let end = range.end.min(text.len());
    if !text.is_char_boundary(end) {
        return range.start;
    }
    let span_len = end - range.start;
    let has_tags = misspell.len() + 2 < span_len;
    if !has_tags {
        text.replace_range(range.start..end, replacement);
        return range.start + replacement.len();
    }
    let mut new_replace = String::with_capacity(span_len.max(replacement.len()));
    let mut rep_chars = replacement.chars();
    let syntax = syntax_of(format);
    let mut block = false;
    for ch in text[range.start..end].chars() {
        if block {
            new_replace.push(ch);
        } else if ch == syntax.open {
            block = true;
            new_replace.push(ch);
        } else if let Some(rc) = rep_chars.next() {
            new_replace.push(rc);
        }
        if ch == syntax.close {
            block = false;
        }
    }
    new_replace.push_str(rep_chars.as_str());
    let new_len = new_replace.len();
    text.replace_range(range.start..end, &new_replace);
    range.start + new_len
}

/// Formats `replacement` in the capitalization pattern of `misspell`.
pub fn right_case(replacement: &str, misspell: &str, cases: CaseMapping) -> String {
    let mut upper_count = 0usize;
    let mut total_count = 0usize;
    for ch in misspell.chars() {
        total_count += 1;
        if cases.is_upper(ch) {
            upper_count += 1;
        }
    }
    if upper_count == total_count {
        replacement.chars().map(|c| cases.to_upper(c)).collect()
    } else {
        let mut out = String::with_capacity(replacement.len());
        let mut chars = replacement.chars();
        if let Some(first) = chars.next() {
            out.push(if upper_count > 0 {
                cases.to_upper(first)
            } else {
                cases.to_lower(first)
            });
        }
        for ch in chars {
            out.push(cases.to_lower(ch));
        }
        out
    }
}

/// True when every character in `word` is uppercase under `cases` (true for empty).
pub fn is_all_upper_case(word: &str, cases: CaseMapping) -> bool {
    word.chars().all(|c| cases.is_upper(c))
}

/// True for empty, or an optional `+`/`-` sign followed by ASCII digits only.
pub fn legacy_is_number(text: &str) -> bool {
    let bytes = text.as_bytes();
    if bytes.is_empty() {
        return true;
    }
    let rest = if bytes[0] == b'-' || bytes[0] == b'+' {
        &bytes[1..]
    } else {
        bytes
    };
    rest.iter().all(u8::is_ascii_digit)
}

/// Extracts every letter word outside override blocks and drawings (for suggestion context).
pub fn line_words(text: &str, format: SubtitleFormat, spelling: &SpellingText) -> Vec<String> {
    let mut check_buf = String::new();
    let mut offsets = Vec::new();
    collect_text(text, format, &mut check_buf, &mut offsets);
    let mut segments = Vec::new();
    spelling.segment.segment_into(&check_buf, &mut segments);
    segments
        .into_iter()
        .filter(|seg| seg.letters && !seg.is_empty())
        .map(|seg| check_buf[seg.start..seg.end].to_owned())
        .collect()
}
