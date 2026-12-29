#![allow(dead_code)]

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{Line, LineId, SharedLine};

pub fn load(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

pub fn session_of(text: &str) -> DocumentSession {
    DocumentSession::new(load(text), false)
}

pub fn line_at(doc: &SubtitleDocument, index: usize) -> &Line {
    doc.lines()
        .nth(index)
        .unwrap_or_else(|| panic!("missing line at index {index}"))
}

pub fn line_count(doc: &SubtitleDocument) -> usize {
    doc.lines().count()
}

pub fn encode(doc: &SubtitleDocument) -> Vec<u8> {
    encode_ass(doc.parts(), SaveOptions::default())
}

pub fn select(session: &mut DocumentSession, lines: &[LineId], active: LineId) {
    session.set_selection(Selection {
        active: Some(active),
        selected: lines.iter().copied().collect(),
        anchor: Some(active),
        extent: None,
    });
}

pub fn texts(session: &DocumentSession) -> Vec<String> {
    session
        .document()
        .lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

pub fn set_unconfirmed(doc: &mut SubtitleDocument, id: LineId, value: bool) -> bool {
    let Some(existing) = doc.line(id) else {
        return false;
    };
    let mut updated = (**existing).clone();
    updated.unconfirmed = value;
    doc.replace_line(SharedLine::new(updated))
}
