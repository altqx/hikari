use std::ops::Range;
use std::time::{Duration, Instant};

use similar::{Algorithm, DiffTag, capture_diff_slices_deadline};

/// Past this the diff is still right, but no longer the shortest.
pub(crate) const TIME_FOR_SHORTEST: Duration = Duration::from_secs(2);
const UTF16_LE_BOM: [u8; 2] = [0xFF, 0xFE];
const UTF16_BE_BOM: [u8; 2] = [0xFE, 0xFF];

/// Neighbouring text lines that differ, by their places in [`text_lines`] of each side. One side
/// is empty when the lines were only added or only removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextHunk {
    pub old: Range<usize>,
    pub new: Range<usize>,
}

/// The text lines of a file, each with its line ending. UTF-16 is split between its characters.
pub fn text_lines(bytes: &[u8]) -> Vec<&[u8]> {
    let line_feed: &[u8] = if bytes.starts_with(&UTF16_LE_BOM) {
        &[b'\n', 0]
    } else if bytes.starts_with(&UTF16_BE_BOM) {
        &[0, b'\n']
    } else {
        b"\n"
    };
    let width = line_feed.len();
    let mut lines = Vec::new();
    let mut start = 0;
    for (index, unit) in bytes.chunks(width).enumerate() {
        if unit == line_feed {
            let end = (index + 1) * width;
            lines.push(&bytes[start..end]);
            start = end;
        }
    }
    if start < bytes.len() {
        lines.push(&bytes[start..]);
    }
    lines
}

pub fn diff_text(old: &[u8], new: &[u8]) -> Vec<TextHunk> {
    let deadline = Instant::now() + TIME_FOR_SHORTEST;
    let (old, new) = (text_lines(old), text_lines(new));
    let mut hunks: Vec<TextHunk> = Vec::new();
    for change in capture_diff_slices_deadline(Algorithm::Myers, &old, &new, Some(deadline)) {
        let (tag, old, new) = change.as_tag_tuple();
        if tag == DiffTag::Equal {
            continue;
        }
        match hunks.last_mut() {
            Some(last) if last.old.end == old.start && last.new.end == new.start => {
                last.old.end = old.end;
                last.new.end = new.end;
            }
            _ => hunks.push(TextHunk { old, new }),
        }
    }
    hunks
}

/// `old` with the chosen hunks of `diff_text(old, new)`, in their order, as `new` has them.
/// `None` when they aren't hunks of these two texts.
pub fn apply_hunks(old: &[u8], new: &[u8], chosen: &[TextHunk]) -> Option<Vec<u8>> {
    let changes = chosen.iter().map(|hunk| (&hunk.old, &hunk.new));
    replace_lines(&text_lines(old), &text_lines(new), changes)
}

/// `new` with the chosen hunks of `diff_text(old, new)` back as `old` has them. The same as
/// [`apply_hunks`] otherwise.
pub fn revert_hunks(old: &[u8], new: &[u8], chosen: &[TextHunk]) -> Option<Vec<u8>> {
    let changes = chosen.iter().map(|hunk| (&hunk.new, &hunk.old));
    replace_lines(&text_lines(new), &text_lines(old), changes)
}

/// `file` with `lines` in place of some of its text lines, which keep their line ending. `None`
/// when it hasn't got those lines, or isn't UTF-8.
pub fn with_lines(file: &[u8], replaced: Range<usize>, lines: &[String]) -> Option<Vec<u8>> {
    std::str::from_utf8(file).ok()?;
    let old = text_lines(file);
    let ending: &[u8] = match old.get(replaced.clone())?.last() {
        Some(last) if last.ends_with(b"\r\n") => b"\r\n",
        _ => b"\n",
    };
    let new: Vec<Vec<u8>> = lines
        .iter()
        .map(|line| [line.as_bytes(), ending].concat())
        .collect();
    let new: Vec<&[u8]> = new.iter().map(Vec::as_slice).collect();
    replace_lines(&old, &new, [(&replaced, &(0..new.len()))].into_iter())
}

fn replace_lines<'a>(
    target: &[&[u8]],
    source: &[&[u8]],
    changes: impl Iterator<Item = (&'a Range<usize>, &'a Range<usize>)>,
) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut copied = 0;
    for (replaced, with) in changes {
        out.extend_from_slice(&target.get(copied..replaced.start)?.concat());
        out.extend_from_slice(&source.get(with.clone())?.concat());
        copied = replaced.end;
    }
    out.extend_from_slice(&target.get(copied..)?.concat());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn utf16(text: &str) -> Vec<u8> {
        let units = text.encode_utf16().flat_map(u16::to_le_bytes);
        UTF16_LE_BOM.into_iter().chain(units).collect()
    }

    #[test]
    fn any_choice_of_hunks_keeps_the_other_lines_and_all_of_them_give_the_other_side() {
        let plain = |text: &str| text.as_bytes().to_vec();
        let old = "a\r\nb\nĊ\nd\ne";
        let new = "a\nb\nĊ\nD\ne\nf\n";
        for (old, new, first_only) in [
            (plain(old), plain(new), plain("a\nb\nĊ\nd\ne")),
            (utf16(old), utf16(new), utf16("a\nb\nĊ\nd\ne")),
            (plain(""), plain("a\nb"), plain("a\nb")),
        ] {
            let hunks = diff_text(&old, &new);
            assert_eq!(apply_hunks(&old, &new, &hunks[..1]).unwrap(), first_only);
            assert_eq!(apply_hunks(&old, &new, &hunks).unwrap(), new);
            assert_eq!(revert_hunks(&old, &new, &hunks).unwrap(), old);
            assert_eq!(revert_hunks(&old, &new, &hunks[1..]).unwrap(), first_only);
            assert_eq!(apply_hunks(&old, &new, &[]).unwrap(), old);
        }
        let elsewhere = TextHunk {
            old: 5..9,
            new: 0..1,
        };
        assert_eq!(apply_hunks(b"a\n", b"b\n", &[elsewhere]), None);
    }
}
