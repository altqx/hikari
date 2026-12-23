use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::SubtitleDocument;

use crate::export::{ExportOptions, ExportResult};

/// The Document as Save writes it, or without the Lines that `options.lines` leaves out.
pub(crate) fn export_ass(document: &SubtitleDocument, options: &ExportOptions) -> ExportResult {
    let chosen = options.lines.as_ref().map(|lines| {
        let mut chosen = document.clone();
        chosen.remove_lines_if(|line| !lines.contains(&line.id));
        chosen
    });
    let document = chosen.as_ref().unwrap_or(document);
    ExportResult {
        bytes: encode_ass(document.parts(), SaveOptions::default()),
        lines_written: document.lines().count(),
        ..ExportResult::default()
    }
}
