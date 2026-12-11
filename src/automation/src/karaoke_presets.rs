use crate::karaoke_templates::{Mode, document_mode};
use crate::template_preview::template_kind_of;
use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaraokePresetLine {
    pub layer: i64,
    pub effect: String,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KaraokePreset {
    pub title: String,
    pub description: String,
    pub kara_ok: bool,
    pub lines: Vec<KaraokePresetLine>,
}

/// Reads a karaoke preset ASS file. Returns `None` unless it has both a non-empty `Title`
/// and `Description` in `[Script Info]`, at least one dialogue/comment line, and every line is
/// a template or code comment.
pub fn read_karaoke_preset(bytes: &[u8]) -> Option<KaraokePreset> {
    let doc = SubtitleDocument::new(load_ass(bytes).document);
    let title = doc
        .script_info(b"Title")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    let description = doc
        .script_info(b"Description")
        .map(|b| String::from_utf8_lossy(b).into_owned())
        .unwrap_or_default();
    if title.is_empty() || description.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    for line in doc.lines() {
        template_kind_of(line)?;
        lines.push(KaraokePresetLine {
            layer: line.layer.value,
            effect: String::from_utf8_lossy(&line.effect).into_owned(),
            text: String::from_utf8_lossy(&line.text).into_owned(),
        });
    }
    if lines.is_empty() {
        return None;
    }
    let kara_ok = document_mode(&doc, Mode::Stock) == Mode::KaraOK;
    Some(KaraokePreset {
        title,
        description,
        kara_ok,
        lines,
    })
}
