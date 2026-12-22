use gpui::{App, Global};
use hikari_document::LineId;

/// Word the spellchecker is stopped on, in raw-text UTF-16 offsets with `end` inclusive.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CurrentMisspell {
    pub line: LineId,
    pub start: usize,
    pub end: usize,
}

impl CurrentMisspell {
    /// Converts a raw UTF-8 byte range (end exclusive) inside `raw`; `None` for an empty or split range.
    pub fn from_utf8_range(line: LineId, raw: &str, start: usize, end: usize) -> Option<Self> {
        let before = raw.get(..start)?;
        let word = raw.get(start..end).filter(|w| !w.is_empty())?;
        let start = before.encode_utf16().count();
        Some(Self {
            line,
            start,
            end: start + word.encode_utf16().count() - 1,
        })
    }
}

/// Spellchecker's current word; observe it with `cx.observe_global::<CurrentMisspellGlobal>`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CurrentMisspellGlobal(pub Option<CurrentMisspell>);

impl Global for CurrentMisspellGlobal {}

/// Publishes the spellchecker's current word; `None` once the walk stops or the panel closes.
pub fn set_current_misspell(misspell: Option<CurrentMisspell>, cx: &mut App) {
    if cx.try_global::<CurrentMisspellGlobal>().map(|g| g.0) == Some(misspell) {
        return;
    }
    cx.set_global(CurrentMisspellGlobal(misspell));
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn utf8_range_maps_to_inclusive_utf16_offsets() {
        let raw = "{\\i1}é 𝒜recieve";
        let start = raw.find("recieve").unwrap();
        let mark = CurrentMisspell::from_utf8_range(LineId(7), raw, start, start + 7).unwrap();
        assert_eq!((mark.line, mark.start, mark.end), (LineId(7), 9, 15));
        assert_eq!(CurrentMisspell::from_utf8_range(LineId(7), raw, 6, 7), None);
        assert_eq!(CurrentMisspell::from_utf8_range(LineId(7), raw, 3, 3), None);
    }
}
