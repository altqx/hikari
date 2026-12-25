use crate::text::replace;
use hikari_document::{CommandRefusal, DocumentSession, DraftChange, InvalidCommitPolicy};
use hikari_subtitle::{Line, LineId};

/// Applies a grammar suggestion over checked-text UTF-16 range `[start, end)` on `line`, committing
/// draft + replacement as one undo step. Returns the new raw UTF-8 byte caret offset.
///
/// Refuses with `StaleRevision` if the field no longer matches `checked`, and `Invalid` if the range
/// touches a drawing/malformed span or is invalid.
pub fn replace_grammar(
    session: &mut DocumentSession,
    line: LineId,
    translation: bool,
    checked: &str,
    start: usize,
    end: usize,
    replacement: &str,
) -> Result<usize, CommandRefusal> {
    if session.is_read_only() {
        return Err(CommandRefusal::ReadOnly);
    }
    let drafted = session.draft_line() == Some(line);
    if drafted
        && session.draft_problem().is_some()
        && session.invalid_commit_policy() == InvalidCommitPolicy::Block
    {
        return Err(CommandRefusal::InvalidDraft);
    }
    let record: Line = if drafted {
        session.draft_record().ok_or(CommandRefusal::UnknownLine)?
    } else {
        session
            .document()
            .line(line)
            .map(|l| (**l).clone())
            .ok_or(CommandRefusal::UnknownLine)?
    };
    let raw_bytes = if translation {
        record.translation()
    } else {
        &record.text
    };
    let text = String::from_utf8_lossy(raw_bytes);
    if text != checked {
        return Err(CommandRefusal::StaleRevision);
    }
    let format = session.document().parts().format;
    let replaced =
        replace(&text, format, start, end, replacement).ok_or(CommandRefusal::Invalid)?;
    let mut change = DraftChange::default();
    if translation {
        change.translation = Some(replaced.raw.into_bytes());
    } else {
        change.text = Some(replaced.raw.into_bytes());
    }
    if !session.edit_draft(line, &change) {
        return Err(CommandRefusal::Protected);
    }
    if !session.commit_draft_as(b"Correcting grammar errors in the text field")
        && session.draft_line().is_some()
    {
        return Err(CommandRefusal::InvalidDraft);
    }
    Ok(replaced.caret)
}
