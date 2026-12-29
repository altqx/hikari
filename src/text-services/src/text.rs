use icu_segmenter::{GraphemeClusterSegmenter, LineSegmenter};

/// UAX #14 / grapheme break services.
#[derive(Debug, Clone, Copy, Default)]
pub struct TextServices;

impl TextServices {
    pub fn new() -> Self {
        Self
    }

    /// UAX #29 extended grapheme cluster boundaries as UTF-8 byte offsets (including `0` and `text.len()`).
    pub fn grapheme_boundaries(&self, text: &str) -> Vec<usize> {
        GraphemeClusterSegmenter::new().segment_str(text).collect()
    }

    /// UAX #14 line break opportunities (including Thai/CJK segmentation) filtered to grapheme boundaries,
    /// excluding `0` and `text.len()`.
    pub fn line_breaks(&self, text: &str) -> Vec<usize> {
        if text.is_empty() {
            return Vec::new();
        }
        let graphemes = self.grapheme_boundaries(text);
        let segmenter = LineSegmenter::new_auto(Default::default());
        segmenter
            .segment_str(text)
            .filter(|&at| at > 0 && at < text.len() && graphemes.binary_search(&at).is_ok())
            .collect()
    }
}
