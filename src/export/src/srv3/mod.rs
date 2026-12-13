mod ass;
mod import;
mod karaoke;
mod model;
mod net;
mod xml;
mod ytt;

use hikari_ass::{Loaded, SaveOptions, encode_ass, load_ass};
use hikari_document::SubtitleDocument;
use hikari_document::document_files::{OpenError, StageFailure};
use hikari_subtitle::Line;

use crate::export::{ExportLineNote, ExportLoss, ExportOptions, ExportResult};
use crate::srv3_options::srv3_style_options;

pub use import::{ass_from_srv3, is_srv3_extension};
pub use ytt::srv3_from_ass;

/// Returns a [`hikari_document::document_files::DocumentFiles`] import hook for YouTube Timed Text (`.srv3`/`.ytt`).
pub fn srv3_import_hook() -> impl Fn(&[u8], &str) -> Option<Result<Loaded, StageFailure>> {
    |bytes, extension| {
        if !is_srv3_extension(extension) {
            return None;
        }
        Some(match ass_from_srv3(bytes) {
            Ok(ass) => Ok(load_ass(&ass)),
            Err(problem) => Err(StageFailure::with_detail(OpenError::MalformedSrv3, problem)),
        })
    }
}

const DROPPED_TAGS: &[(&[u8], ExportLoss)] = &[
    (b"p", ExportLoss::Drawing),
    (b"clip", ExportLoss::Clip),
    (b"iclip", ExportLoss::Clip),
    (b"fr", ExportLoss::Rotation),
    (b"frx", ExportLoss::Rotation),
    (b"fry", ExportLoss::Rotation),
    (b"frz", ExportLoss::Rotation),
    (b"fax", ExportLoss::Rotation),
    (b"fay", ExportLoss::Rotation),
    (b"org", ExportLoss::Rotation),
    (b"fscx", ExportLoss::Font),
    (b"fscy", ExportLoss::Font),
    (b"fsp", ExportLoss::Font),
    (b"bord", ExportLoss::Outline),
    (b"xbord", ExportLoss::Outline),
    (b"ybord", ExportLoss::Outline),
    (b"shad", ExportLoss::Outline),
    (b"xshad", ExportLoss::Outline),
    (b"yshad", ExportLoss::Outline),
    (b"be", ExportLoss::Outline),
    (b"blur", ExportLoss::Outline),
    (b"s", ExportLoss::Formatting),
    (b"a", ExportLoss::Position),
    (b"kf", ExportLoss::Karaoke),
    (b"ko", ExportLoss::Karaoke),
];

fn dropped_in(block: &[u8]) -> u32 {
    let mut losses = 0u32;
    let mut at = 0usize;
    while let Some(rel) = block[at..].iter().position(|&b| b == b'\\') {
        let slash = at + rel;
        let mut end = slash + 1;
        if end < block.len() && block[end] == b'K' {
            losses |= ExportLoss::Karaoke.bit();
            at = slash + 1;
            continue;
        }
        if end < block.len() && block[end].is_ascii_digit() {
            end += 1;
        }
        let name_start = slash + 1;
        while end < block.len() && block[end].is_ascii_lowercase() {
            end += 1;
        }
        let name = &block[name_start..end];
        let switched_on = end < block.len() && (b'1'..=b'9').contains(&block[end]);
        for &(tag_name, loss) in DROPPED_TAGS {
            if tag_name == name && ((name != b"p" && name != b"s") || switched_on) {
                losses |= loss.bit();
            }
        }
        at = slash + 1;
    }
    losses
}

fn srv3_losses(line: &Line) -> u32 {
    let mut losses = 0u32;
    let text = &line.text;
    let mut open_from = 0usize;
    while let Some(rel) = text[open_from..].iter().position(|&b| b == b'{') {
        let open = open_from + rel;
        let close = text[open..]
            .iter()
            .position(|&b| b == b'}')
            .map(|r| open + r);
        let slice = match close {
            Some(c) => &text[open..c],
            None => &text[open..],
        };
        losses |= dropped_in(slice);
        if close.is_none() {
            break;
        }
        open_from = open + 1;
    }
    if line.effect.starts_with(b"Banner;")
        || line.effect.starts_with(b"Scroll up;")
        || line.effect.starts_with(b"Scroll down;")
    {
        losses |= ExportLoss::Effect.bit();
    }
    losses
}

fn attachment_header(line: &[u16]) -> bool {
    net::eq_ascii(line, "[Fonts]") || net::eq_ascii(line, "[Graphics]")
}

fn real_header(line: &[u16]) -> bool {
    line.first() == Some(&(b'[' as u16))
        && line.last() == Some(&(b']' as u16))
        && line
            .iter()
            .any(|&c| c == b' ' as u16 || (b'a' as u16..=b'z' as u16).contains(&c))
}

fn without_attachments(script: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(script.len());
    let mut skipping = false;
    let mut at = 0usize;
    while at < script.len() {
        let next = script[at..]
            .iter()
            .position(|&c| c == b'\n' as u16)
            .map_or(script.len(), |r| at + r + 1);
        let line = &script[at..next];
        let mut bare = line;
        while let Some(&last) = bare.last() {
            if last == b'\n' as u16 || last == b'\r' as u16 || last == b' ' as u16 {
                bare = &bare[..bare.len() - 1];
            } else {
                break;
            }
        }
        if attachment_header(bare) {
            skipping = true;
        } else if real_header(bare) {
            skipping = false;
        }
        if !skipping {
            out.extend_from_slice(line);
        }
        at = next;
    }
    out
}

pub(crate) fn export_srv3(document: &SubtitleDocument, options: &ExportOptions) -> ExportResult {
    let mut result = ExportResult::default();
    let mut chosen = document.clone();
    if let Some(selected) = &options.lines {
        chosen.remove_lines_if(|line| !selected.contains(&line.id));
    }
    for line in chosen.lines() {
        if line.comment || line.unparsed {
            result.comments_skipped += 1;
            continue;
        }
        result.lines_written += 1;
        let losses = srv3_losses(line);
        if losses != 0 {
            result.notes.push(ExportLineNote {
                line: line.id,
                losses,
            });
        }
    }

    let encoded = encode_ass(
        chosen.parts(),
        SaveOptions {
            renderer: true,
            ..SaveOptions::default()
        },
    );
    let script = without_attachments(&net::utf8_to_u16(&encoded));
    let style_options = srv3_style_options(document);
    match srv3_from_ass(&script, &style_options) {
        Ok(bytes) => {
            result.bytes = bytes;
            result
        }
        Err(reason) => ExportResult {
            refusal: reason,
            ..ExportResult::default()
        },
    }
}
