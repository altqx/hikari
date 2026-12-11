pub use hikari_seams::{TextExtents, TextMeasurePort as SeamTextMeasurePort, TextMeasureStyle};
use std::collections::{HashMap, HashSet};

/// Text measurement keyed by raw positional ASS v4+ style fields (Name first), as `aegisub.text_extents` passes them.
pub trait TextMeasurePort {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents>;

    fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<Option<TextExtents>> {
        texts.iter().map(|text| self.measure(style, text)).collect()
    }
}

/// Parses positional ASS v4+ style fields (Name, Fontname, Fontsize, ..., Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, ..., Encoding) into a `hikari_seams::TextMeasureStyle`.
pub fn parse_text_measure_style(fields: &[String]) -> TextMeasureStyle {
    let mut style = TextMeasureStyle::default();
    if let Some(font) = fields.get(1)
        && !font.is_empty()
    {
        style.font_family = font.clone();
    }
    if let Some(size) = fields.get(2).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.font_size = size;
    }
    let flag = |idx: usize| {
        fields
            .get(idx)
            .and_then(|s| s.trim().parse::<i32>().ok())
            .is_some_and(|v| v != 0)
    };
    style.bold = flag(7);
    style.italic = flag(8);
    style.underline = flag(9);
    style.strikeout = flag(10);
    if let Some(sx) = fields.get(11).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.scale_x = sx;
    }
    if let Some(sy) = fields.get(12).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.scale_y = sy;
    }
    if let Some(sp) = fields.get(13).and_then(|s| s.trim().parse::<f64>().ok()) {
        style.spacing = sp;
    }
    if let Some(enc) = fields.get(22).and_then(|s| s.trim().parse::<i32>().ok()) {
        style.encoding = enc;
    }
    style
}

/// Adapts a workspace `hikari_seams::TextMeasurePort` (L0 seam implemented by B7) to ASS-style-field measurement.
pub struct SeamTextMeasureAdapter<'a, P: SeamTextMeasurePort + ?Sized> {
    port: &'a P,
    scratch: Vec<Option<TextExtents>>,
}

impl<'a, P: SeamTextMeasurePort + ?Sized> SeamTextMeasureAdapter<'a, P> {
    pub fn new(port: &'a P) -> Self {
        Self {
            port,
            scratch: Vec::new(),
        }
    }
}

impl<P: SeamTextMeasurePort + ?Sized> TextMeasurePort for SeamTextMeasureAdapter<'_, P> {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents> {
        let parsed = parse_text_measure_style(style);
        self.port.measure(&parsed, text)
    }

    fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<Option<TextExtents>> {
        let parsed = parse_text_measure_style(style);
        let refs: Vec<&str> = texts.iter().map(String::as_str).collect();
        self.port.measure_many(&parsed, &refs, &mut self.scratch);
        self.scratch.clone()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ExtentsCacheResult {
    pub extents: Option<TextExtents>,
    pub measured_now: bool,
}

pub struct ExtentsCache<'a, M: TextMeasurePort + ?Sized> {
    measure: &'a mut M,
    cache: HashMap<(String, String), Option<TextExtents>>,
    measured: usize,
}

impl<'a, M: TextMeasurePort + ?Sized> ExtentsCache<'a, M> {
    pub fn new(measure: &'a mut M) -> Self {
        Self {
            measure,
            cache: HashMap::new(),
            measured: 0,
        }
    }

    pub fn measured(&self) -> usize {
        self.measured
    }

    fn style_key(style: &[String]) -> String {
        let total = style.iter().map(|f| f.len() + 1).sum();
        let mut key = String::with_capacity(total);
        for field in style {
            key.push_str(field);
            key.push(',');
        }
        key
    }

    pub fn measure(&mut self, style: &[String], text: &str) -> ExtentsCacheResult {
        let key = (Self::style_key(style), text.to_owned());
        if let Some(&extents) = self.cache.get(&key) {
            return ExtentsCacheResult {
                extents,
                measured_now: false,
            };
        }
        self.measured += 1;
        let extents = self.measure.measure(style, text);
        self.cache.insert(key, extents);
        ExtentsCacheResult {
            extents,
            measured_now: true,
        }
    }

    pub fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<ExtentsCacheResult> {
        let style_key = Self::style_key(style);
        let mut misses = Vec::new();
        let mut missed = HashSet::new();
        for text in texts {
            let lookup = (style_key.clone(), text.clone());
            if !self.cache.contains_key(&lookup) && missed.insert(text.clone()) {
                misses.push(text.clone());
            }
        }
        if !misses.is_empty() {
            let measured = self.measure.measure_many(style, &misses);
            self.measured += misses.len();
            for (i, text) in misses.into_iter().enumerate() {
                let extents = measured.get(i).copied().flatten();
                self.cache.insert((style_key.clone(), text), extents);
            }
        }
        let mut out = Vec::with_capacity(texts.len());
        for text in texts {
            let extents = self
                .cache
                .get(&(style_key.clone(), text.clone()))
                .copied()
                .flatten();
            out.push(ExtentsCacheResult {
                extents,
                measured_now: missed.remove(text),
            });
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct StubSeamPort;

    impl SeamTextMeasurePort for StubSeamPort {
        fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
            Some(TextExtents {
                width: text.len() as f64 * style.font_size,
                height: style.font_size,
                descent: 2.0,
                ext_lead: 1.0,
            })
        }
    }

    #[test]
    fn seam_adapter_parses_ass_style_fields_and_batches() {
        let fields: Vec<String> = [
            "Default",
            "Noto Sans",
            "24",
            "",
            "",
            "",
            "",
            "-1",
            "1",
            "0",
            "0",
            "110",
            "95",
            "1.5",
            "0",
            "1",
            "2",
            "2",
            "2",
            "10",
            "10",
            "10",
            "128",
        ]
        .into_iter()
        .map(ToOwned::to_owned)
        .collect();
        let parsed = parse_text_measure_style(&fields);
        assert_eq!(parsed.font_family, "Noto Sans");
        assert_eq!(parsed.font_size, 24.0);
        assert!(parsed.bold);
        assert!(parsed.italic);
        assert!(!parsed.underline);
        assert_eq!(parsed.scale_x, 110.0);
        assert_eq!(parsed.scale_y, 95.0);
        assert_eq!(parsed.spacing, 1.5);
        assert_eq!(parsed.encoding, 128);

        let seam = StubSeamPort;
        let mut adapter = SeamTextMeasureAdapter::new(&seam);
        let many = adapter.measure_many(&fields, &["hi".into(), "world".into()]);
        assert_eq!(many[0].unwrap().width, 48.0);
        assert_eq!(many[1].unwrap().width, 120.0);
    }
}
