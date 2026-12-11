use std::ops::Range;

use gpui::{A11ySubtreeBuilder, Bounds, Pixels, Window, accesskit};
use unicode_segmentation::UnicodeSegmentation as _;

// AccessKit's per-run character length and word-start arrays are indexed by u8.
const MAX_RUN_CHARS: usize = u8::MAX as usize;

struct TextRun {
    text: String,
    character_lengths: Vec<u8>,
    word_starts: Vec<u8>,
    geometry: Option<(Vec<f32>, Vec<f32>)>,
    bounds: Option<accesskit::Rect>,
    start_char: usize,
    continues: bool,
}

impl TextRun {
    fn from_chunk(chunk: &[Grapheme<'_>], has_geometry: bool, scale: f32) -> Self {
        let text: String = chunk.iter().map(|g| g.text).collect();
        let character_lengths = chunk.iter().map(|g| g.text.len() as u8).collect();
        let word_starts = chunk
            .iter()
            .enumerate()
            .filter(|(_, g)| g.is_word_start)
            .map(|(i, _)| i as u8)
            .collect();
        let bounds: Option<Vec<Bounds<Pixels>>> =
            has_geometry.then(|| chunk.iter().filter_map(|g| g.bounds).collect());
        let run_bounds = bounds.as_ref().and_then(|all| union_bounds(all, scale));
        let geometry = bounds.zip(run_bounds).map(|(all, rect)| {
            let positions = all
                .iter()
                .map(|b| f32::from(b.origin.x) * scale - rect.x0 as f32)
                .collect();
            let widths = all
                .iter()
                .map(|b| f32::from(b.size.width) * scale)
                .collect();
            (positions, widths)
        });
        Self {
            text,
            character_lengths,
            word_starts,
            geometry,
            bounds: run_bounds,
            start_char: 0,
            continues: false,
        }
    }

    fn char_len(&self) -> usize {
        self.character_lengths.len()
    }

    fn ends_line(&self) -> bool {
        self.text.ends_with(['\n', '\r'])
    }
}

struct Grapheme<'a> {
    text: &'a str,
    is_word_start: bool,
    bounds: Option<Bounds<Pixels>>,
}

/// Grapheme-cluster `Role::TextRun` and `TextSelection` builder for custom editable text elements.
pub struct TextRunsA11y {
    runs: Vec<TextRun>,
    selection: Option<(usize, usize)>,
}

impl TextRunsA11y {
    /// Zero-allocation fast path: returns `None` immediately when `!window.is_a11y_active()`.
    #[inline]
    pub fn capture_if_active<'a>(
        window: &Window,
        text: impl FnOnce() -> &'a str,
        selection_bytes: Option<(usize, usize)>,
        bounds_of: impl Fn(Range<usize>) -> Option<Bounds<Pixels>>,
    ) -> Option<Self> {
        if !window.is_a11y_active() {
            return None;
        }
        Self::capture(text(), selection_bytes, window.scale_factor(), bounds_of)
    }

    /// Splits `text` into AccessKit `TextRun` chunks with grapheme lengths, word starts,
    /// optional character geometry, and `(anchor, focus)` character selection.
    pub fn capture(
        text: &str,
        selection_bytes: Option<(usize, usize)>,
        scale_factor: f32,
        bounds_of: impl Fn(Range<usize>) -> Option<Bounds<Pixels>>,
    ) -> Option<Self> {
        let mut runs = Vec::new();
        let mut start_char = 0usize;
        let mut line: Vec<Grapheme<'_>> = Vec::new();
        let mut was_space = true;

        let flush =
            |line: &mut Vec<Grapheme<'_>>, runs: &mut Vec<TextRun>, start_char: &mut usize| {
                if line.is_empty() {
                    return;
                }
                let has_geometry = line.iter().all(|g| g.bounds.is_some());
                let chunk_count = line.len().div_ceil(MAX_RUN_CHARS);
                for (idx, chunk) in line.chunks(MAX_RUN_CHARS).enumerate() {
                    let mut run = TextRun::from_chunk(chunk, has_geometry, scale_factor);
                    run.start_char = *start_char;
                    run.continues = idx + 1 < chunk_count;
                    *start_char += chunk.len();
                    runs.push(run);
                }
                line.clear();
            };

        for (offset, grapheme) in text.grapheme_indices(true) {
            if grapheme.len() > usize::from(u8::MAX) {
                return None;
            }
            let is_space = grapheme.chars().all(char::is_whitespace);
            let is_word_start = was_space && !is_space && offset != 0;
            was_space = is_space;
            line.push(Grapheme {
                text: grapheme,
                is_word_start,
                bounds: bounds_of(offset..offset + grapheme.len()),
            });
            if is_line_break(grapheme) {
                flush(&mut line, &mut runs, &mut start_char);
            }
        }
        flush(&mut line, &mut runs, &mut start_char);

        if runs.last().is_none_or(TextRun::ends_line) {
            let mut empty = TextRun::from_chunk(&[], false, scale_factor);
            empty.start_char = start_char;
            runs.push(empty);
        }

        Some(Self {
            runs,
            selection: selection_bytes
                .map(|(anchor, focus)| (char_index(text, anchor), char_index(text, focus))),
        })
    }

    pub fn run_count(&self) -> usize {
        self.runs.len()
    }

    pub fn selection(&self) -> Option<(usize, usize)> {
        self.selection
    }

    /// Pushes all `Role::TextRun` synthetic children and writes `TextSelection` onto the parent node.
    pub fn push(&self, builder: &mut A11ySubtreeBuilder) {
        let ids: Vec<_> = (0..self.runs.len())
            .map(|idx| builder.synthetic_node_id(("hikari-text-run", idx)))
            .collect();
        let selection = self
            .selection
            .map(|(anchor, focus)| accesskit::TextSelection {
                anchor: text_position(&self.runs, &ids, anchor),
                focus: text_position(&self.runs, &ids, focus),
            });

        let mut previous_continues = false;
        for (idx, run) in self.runs.iter().enumerate() {
            let mut node = accesskit::Node::new(accesskit::Role::TextRun);
            node.set_text_direction(accesskit::TextDirection::LeftToRight);
            if run.continues {
                node.set_next_on_line(ids[idx + 1]);
            }
            if previous_continues {
                node.set_previous_on_line(ids[idx - 1]);
            }
            previous_continues = run.continues;
            node.set_value(run.text.as_str());
            node.set_character_lengths(run.character_lengths.as_slice());
            node.set_word_starts(run.word_starts.as_slice());
            if let Some((positions, widths)) = &run.geometry {
                node.set_character_positions(positions.as_slice());
                node.set_character_widths(widths.as_slice());
            }
            if let Some(bounds) = run.bounds {
                node.set_bounds(bounds);
            }
            builder.push_child(ids[idx], node);
        }

        if let Some(selection) = selection {
            builder.parent_node().set_text_selection(selection);
        }
    }
}

fn is_line_break(grapheme: &str) -> bool {
    matches!(grapheme, "\n" | "\r\n" | "\r")
}

fn char_index(text: &str, byte_offset: usize) -> usize {
    text.grapheme_indices(true)
        .take_while(|(start, _)| *start < byte_offset)
        .count()
}

fn text_position(
    runs: &[TextRun],
    ids: &[accesskit::NodeId],
    character: usize,
) -> accesskit::TextPosition {
    let idx = runs
        .partition_point(|run| run.start_char + run.char_len() < character)
        .min(runs.len() - 1);
    let run = &runs[idx];
    let offset = character.saturating_sub(run.start_char).min(run.char_len());
    accesskit::TextPosition {
        node: ids[idx],
        character_index: offset,
    }
}

fn union_bounds(all: &[Bounds<Pixels>], scale: f32) -> Option<accesskit::Rect> {
    let first = all.first()?;
    let mut x0 = f32::from(first.origin.x);
    let mut y0 = f32::from(first.origin.y);
    let mut x1 = x0 + f32::from(first.size.width);
    let mut y1 = y0 + f32::from(first.size.height);
    for bounds in &all[1..] {
        let bx0 = f32::from(bounds.origin.x);
        let by0 = f32::from(bounds.origin.y);
        let bx1 = bx0 + f32::from(bounds.size.width);
        let by1 = by0 + f32::from(bounds.size.height);
        x0 = x0.min(bx0);
        y0 = y0.min(by0);
        x1 = x1.max(bx1);
        y1 = y1.max(by1);
    }
    let s = f64::from(scale);
    Some(accesskit::Rect {
        x0: f64::from(x0) * s,
        y0: f64::from(y0) * s,
        x1: f64::from(x1) * s,
        y1: f64::from(y1) * s,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_multiline_text_and_tracks_grapheme_selection() {
        let text = "Hello café\nWorld";
        let anchor = "Hello ".len();
        let focus = "Hello café".len();
        let runs = TextRunsA11y::capture(text, Some((anchor, focus)), 1.0, |_| None).unwrap();
        assert_eq!(runs.run_count(), 2);
        assert_eq!(runs.selection(), Some((6, 10)));
    }

    #[test]
    fn empty_and_trailing_newline_keep_caret_run() {
        let empty = TextRunsA11y::capture("", Some((0, 0)), 1.0, |_| None).unwrap();
        assert_eq!(empty.run_count(), 1);
        assert_eq!(empty.selection(), Some((0, 0)));

        let trailing = TextRunsA11y::capture("abc\n", Some((4, 4)), 1.0, |_| None).unwrap();
        assert_eq!(trailing.run_count(), 2);
        assert_eq!(trailing.selection(), Some((4, 4)));
    }
}
