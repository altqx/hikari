use crate::binding::HssBinding;
use crate::edit::{HssEditError, edit_hss};
use hikari_document::SubtitleDocument;
use hikari_hss::{BlockMeta, HssBlock, HssId, IdError, NoteBlock, NoteKind, qc_note_value};
use hikari_subtitle::{DocumentTime, GroupMarker, LineId, LockReason};

/// What a note of a `.hss` is about.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NoteFor {
    Line(LineId),
    Time(DocumentTime),
    WholeFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNoteText {
    pub kind: NoteKind,
    pub about: NoteFor,
    pub section: Option<String>,
    pub done: bool,
    pub text_lines: Vec<String>,
}

/// A note that only the `.hss` holds: every one but a QC note with a time, which is a property of the Document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileNote {
    pub id: HssId,
    pub author: Option<String>,
    pub text: FileNoteText,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum NoteEditError {
    /// The Line can't have a note: no `.hss` block holds it.
    NoLine,
    /// The Document has QC notes with a time as properties.
    TimedQcNote,
    UnknownNote,
    Ids(IdError),
}

/// Whether the Document shows `note` as a `Hikari QC` property.
pub(crate) fn is_property(note: &NoteBlock) -> bool {
    qc_note_value(note).is_some()
}

impl HssBinding {
    /// The notes that aren't properties of the Document, in file order.
    pub fn file_notes(&self, document: &SubtitleDocument) -> Vec<FileNote> {
        let notes = self.hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Note(note) if !is_property(note) => Some(note),
            _ => None,
        });
        let notes: Vec<&NoteBlock> = notes.collect();
        let ids = notes.iter().filter_map(|note| note.line.as_ref()).collect();
        let lines = self.lines_of(ids);
        let line_of = |id: &HssId| {
            let held = lines.iter().find(|(_, held)| **held == id);
            let held = held.map(|(line, _)| *line).or_else(|| self.new_line(id));
            held.filter(|line| document.line(*line).is_some())
        };
        notes
            .into_iter()
            .map(|note| FileNote {
                id: note.id.clone(),
                author: note.author.clone(),
                text: FileNoteText {
                    kind: note.kind,
                    about: match (note.line.as_ref().and_then(line_of), note.time) {
                        (Some(line), _) => NoteFor::Line(line),
                        (None, Some(time)) => NoteFor::Time(time),
                        (None, None) => NoteFor::WholeFile,
                    },
                    section: note.section.clone(),
                    done: note.done,
                    text_lines: note.text_lines.clone(),
                },
            })
            .collect()
    }
}

type Refused = HssEditError<NoteEditError>;

fn refused(error: NoteEditError) -> Refused {
    HssEditError::Edit(error)
}

fn write_note(
    document: &SubtitleDocument,
    note: &mut NoteBlock,
    text: &FileNoteText,
) -> Result<(), Refused> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    (note.line, note.time) = match text.about {
        NoteFor::Line(line) => {
            let held = document.line(line).ok_or(refused(NoteEditError::NoLine))?;
            if held.group == GroupMarker::Description {
                return Err(refused(NoteEditError::NoLine));
            }
            let id = binding.id_for(line);
            (Some(id.map_err(|e| refused(NoteEditError::Ids(e)))?), None)
        }
        NoteFor::Time(time) => (None, Some(time)),
        NoteFor::WholeFile => (None, None),
    };
    note.kind = text.kind;
    note.section.clone_from(&text.section);
    note.done = text.done;
    note.text_lines.clone_from(&text.text_lines);
    if is_property(note) {
        return Err(refused(NoteEditError::TimedQcNote));
    }
    Ok(())
}

/// Adds a note that isn't a QC note with a time. Run it in a Command.
pub fn add_file_note(document: &mut SubtitleDocument, text: &FileNoteText) -> Result<(), Refused> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    let id = binding
        .id_for_block()
        .map_err(|e| refused(NoteEditError::Ids(e)))?;
    let mut note = NoteBlock {
        id,
        time: None,
        line: None,
        kind: text.kind,
        section: None,
        author: None,
        done: false,
        text_lines: Vec::new(),
        meta: BlockMeta::edited_default(),
    };
    write_note(document, &mut note, text)?;
    edit_hss(document, |hss| {
        let last = hss
            .blocks
            .iter()
            .rposition(|block| matches!(block, HssBlock::Note(_)))
            .or_else(|| {
                let lines =
                    |block: &HssBlock| matches!(block, HssBlock::Line(_) | HssBlock::Karaoke(_));
                hss.blocks.iter().rposition(lines)
            })
            .or_else(|| {
                let styles = |block: &HssBlock| matches!(block, HssBlock::Style(_));
                hss.blocks.iter().rposition(styles)
            });
        let at = last.map_or(0, |last| last + 1);
        hss.blocks.insert(at, HssBlock::Note(note));
        Ok(())
    })
}

/// Changes the note with `id`, and keeps its author and the comments in it. Run it in a Command.
pub fn edit_file_note(
    document: &mut SubtitleDocument,
    id: &HssId,
    text: &FileNoteText,
) -> Result<(), Refused> {
    let binding = HssBinding::of(document).ok_or(HssEditError::NotHss)?;
    let mut note = binding
        .hss
        .blocks
        .iter()
        .find_map(|block| match block {
            HssBlock::Note(note) if note.id == *id && !is_property(note) => Some(note.clone()),
            _ => None,
        })
        .ok_or(refused(NoteEditError::UnknownNote))?;
    write_note(document, &mut note, text)?;
    edit_hss(document, |hss| {
        for block in &mut hss.blocks {
            if matches!(block, HssBlock::Note(held) if held.id == note.id) {
                *block = HssBlock::Note(note.clone());
            }
        }
        Ok(())
    })
}

/// Run it in a Command.
pub fn remove_file_note(document: &mut SubtitleDocument, id: &HssId) -> Result<(), Refused> {
    edit_hss(document, |hss| {
        let before = hss.blocks.len();
        hss.blocks.retain(
            |block| !matches!(block, HssBlock::Note(note) if note.id == *id && !is_property(note)),
        );
        if hss.blocks.len() == before {
            return Err(NoteEditError::UnknownNote);
        }
        Ok(())
    })
}

/// Whether [`turn_into_note`] can take `line`: a comment Line of the file's own that names no group.
pub fn can_turn_into_note(document: &SubtitleDocument, line: LineId) -> bool {
    let Some(binding) = HssBinding::of(document).filter(|b| !b.hss.is_read_only()) else {
        return false;
    };
    let own = |line: &LineId| {
        let lock = hikari_subtitle::NativeFormat::lock_of(binding, *line);
        !matches!(
            lock,
            Some(LockReason::Included | LockReason::Karaoke | LockReason::KaraokePart)
        )
    };
    let held = document.line(line).filter(|_| own(&line));
    held.is_some_and(|line| {
        line.comment && line.group != GroupMarker::Description && !line.text.is_empty()
    })
}

/// Makes a note on the next Line out of a comment Line and removes that Line. Run it in a Command.
///
/// The last Line of the file becomes a note for the whole file.
pub fn turn_into_note(document: &mut SubtitleDocument, line: LineId) -> Result<(), Refused> {
    if !can_turn_into_note(document, line) {
        return Err(refused(NoteEditError::NoLine));
    }
    let mut from = document.lines().skip_while(|held| held.id != line);
    let text = from
        .next()
        .map(|held| held.text.clone())
        .unwrap_or_default();
    let next = from.find(|held| !held.comment && held.group != GroupMarker::Description);
    let next = next.map(|next| next.id);
    drop(from);
    let note = FileNoteText {
        kind: NoteKind::Note,
        about: next.map_or(NoteFor::WholeFile, NoteFor::Line),
        section: None,
        done: false,
        text_lines: String::from_utf8_lossy(&text)
            .split("\\N")
            .map(str::to_owned)
            .collect(),
    };
    add_file_note(document, &note)?;
    document.remove_line(line);
    Ok(())
}
