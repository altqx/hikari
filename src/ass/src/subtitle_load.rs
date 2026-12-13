use hikari_subtitle::{DocumentParts, Record, SharedLine, SubtitleFormat};

use crate::line_formats::{encode_line_format, load_line_formats};
use crate::reader::{Loaded, load_ass};
use crate::srt::{encode_srt, load_srt};
use crate::writer::{SaveOptions, encode_ass};

fn found(loaded: Loaded) -> Option<Loaded> {
    let has_line = loaded
        .document
        .sections
        .iter()
        .flat_map(|section| section.records.iter())
        .any(|record| matches!(record, Record::Line(_)));
    has_line.then_some(loaded)
}

/// Dispatches subtitle loading by lowercase extension, falling back to content detection matching legacy order.
pub fn load_subtitle(bytes: &[u8], extension: &str) -> Option<Loaded> {
    if extension.eq_ignore_ascii_case("ass") || extension.eq_ignore_ascii_case("ssa") {
        if let Some(r) = found(load_ass(bytes)) {
            return Some(r);
        }
        if let Some(r) = found(load_srt(bytes)) {
            return Some(r);
        }
        return found(load_line_formats(bytes));
    }
    if extension.eq_ignore_ascii_case("srt") {
        if let Some(r) = found(load_srt(bytes)) {
            return Some(r);
        }
        if let Some(r) = found(load_ass(bytes)) {
            return Some(r);
        }
        return found(load_line_formats(bytes));
    }
    found(load_line_formats(bytes))
}

/// Encodes `parts` using the writer matching `parts.format`.
pub fn encode_subtitle(parts: &DocumentParts<SharedLine>, options: SaveOptions) -> Vec<u8> {
    match parts.format {
        SubtitleFormat::Ass => encode_ass(parts, options),
        SubtitleFormat::Srt => encode_srt(parts),
        _ => encode_line_format(parts),
    }
}
