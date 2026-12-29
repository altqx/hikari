pub use hikari_seams::TextExtents;
use std::collections::{HashMap, HashSet};

/// Text measurement keyed by raw positional ASS v4+ style fields (Name first), as `aegisub.text_extents` passes them.
pub trait TextMeasurePort {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents>;

    fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<Option<TextExtents>> {
        texts.iter().map(|text| self.measure(style, text)).collect()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ExtentsCacheResult {
    pub extents: Option<TextExtents>,
    pub measured_now: bool,
}

pub struct ExtentsCache<'a, M: TextMeasurePort + ?Sized> {
    measure: &'a mut M,
    cache: HashMap<String, HashMap<String, Option<TextExtents>>>,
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
        let style_key = Self::style_key(style);
        let entries = self.cache.entry(style_key).or_default();
        if let Some(&extents) = entries.get(text) {
            return ExtentsCacheResult {
                extents,
                measured_now: false,
            };
        }
        self.measured += 1;
        let extents = self.measure.measure(style, text);
        entries.insert(text.to_owned(), extents);
        ExtentsCacheResult {
            extents,
            measured_now: true,
        }
    }

    pub fn measure_many(&mut self, style: &[String], texts: &[String]) -> Vec<ExtentsCacheResult> {
        let style_key = Self::style_key(style);
        let entries = self.cache.entry(style_key).or_default();
        let mut misses = Vec::new();
        let mut missed: HashSet<&str> = HashSet::new();
        for text in texts {
            if !entries.contains_key(text.as_str()) && missed.insert(text.as_str()) {
                misses.push(text.clone());
            }
        }
        if !misses.is_empty() {
            let measured = self.measure.measure_many(style, &misses);
            self.measured += misses.len();
            for (i, text) in misses.into_iter().enumerate() {
                let extents = measured.get(i).copied().flatten();
                entries.insert(text, extents);
            }
        }
        let mut out = Vec::with_capacity(texts.len());
        for text in texts {
            let extents = entries.get(text.as_str()).copied().flatten();
            out.push(ExtentsCacheResult {
                extents,
                measured_now: missed.remove(text.as_str()),
            });
        }
        out
    }
}
