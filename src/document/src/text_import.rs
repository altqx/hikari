use std::collections::BTreeSet;

use hikari_ass::{Loaded, TextImportLine, load_ass};
use hikari_subtitle::{Line, LineId, SharedLine, SubtitleFormat};

use crate::{
    Command, CommandRefusal, DEFAULT_ASS_SCRIPT, DocumentSession, Selection, SubtitleDocument,
};

fn line_record(line: &TextImportLine, style: &[u8], change_version: u64) -> Line {
    Line {
        comment: line.comment,
        style: style.to_vec(),
        actor: line.actor.as_bytes().to_vec(),
        text: line.text.as_bytes().to_vec(),
        change_version,
        ..Line::default()
    }
}

/// Builds a new untitled ASS document (as File > New starts it) holding `lines` untimed in style `Default`.
pub fn text_import_file(lines: &[TextImportLine]) -> Loaded {
    let header_len = DEFAULT_ASS_SCRIPT
        .windows(b"Dialogue:".len())
        .rposition(|window| window == b"Dialogue:")
        .unwrap_or(DEFAULT_ASS_SCRIPT.len());
    let mut loaded = load_ass(&DEFAULT_ASS_SCRIPT[..header_len]);
    let mut doc = SubtitleDocument::new(loaded.document);
    for line in lines {
        let _ = doc.append_line(&SharedLine::new(line_record(line, b"Default", 0)));
    }
    loaded.document = doc.parts().clone();
    loaded
}

/// Appends `lines` untimed after the session's last line in `style` as one history step named `"Import text"` and selects them.
pub fn add_text_lines(
    session: &mut DocumentSession,
    lines: &[TextImportLine],
    style: &[u8],
) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass || lines.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let change_version = session.next_change_version();
    let mut ids: Vec<LineId> = Vec::new();
    session.run(Command::new(
        b"Import text",
        session.revision(),
        BTreeSet::new(),
        false,
        |doc| {
            ids.clear();
            for line in lines {
                let Some(id) =
                    doc.append_line(&SharedLine::new(line_record(line, style, change_version)))
                else {
                    return false;
                };
                ids.push(id);
            }
            true
        },
    ))?;
    let first = ids.first().copied();
    session.set_selection(Selection {
        active: first,
        selected: ids.into_iter().collect(),
        anchor: first,
        extent: None,
    });
    Ok(())
}
