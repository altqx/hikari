//! The notes that only a `.hss` keeps: every kind, on a Line, a time or the whole file.

use hikari_hss::NoteKind;
use hikari_hss_session::{
    FileNote, FileNoteText, NoteFor, add_file_note, can_turn_into_note, edit_file_note,
    remove_file_note, turn_into_note,
};
use hikari_subtitle::DocumentTime;
use hikari_tools::qc_notes::{QcNoteLine, QcNoteLines};

use super::*;
use crate::qc_notes_panel::{NoteAbout, NoteChoice, qc_time_text};

const ADD_STEP: &str = "Add note";
const EDIT_STEP: &str = "Edit note";

#[derive(Default)]
pub(crate) struct FileNotes {
    list: Vec<FileNote>,
    /// The Line that each note marks, with its row.
    lines: Vec<Option<(LineId, usize)>>,
    find_lines: QcNoteLines,
    read_from: Option<ReadKey>,
}

fn ms_of(note: &FileNote) -> Option<i64> {
    match note.text.about {
        NoteFor::Time(time) => Some(time.microseconds() / 1000),
        NoteFor::Line(_) | NoteFor::WholeFile => None,
    }
}

impl FileNotes {
    pub(super) fn read(&mut self, target: Option<(ReadKey, &SubtitleDocument)>) {
        let key = target.map(|(key, _)| key);
        if key.is_some() && key == self.read_from {
            return;
        }
        self.read_from = key;
        self.list.clear();
        self.lines.clear();
        let Some((_, document)) = target else {
            return;
        };
        let Some(binding) = HssBinding::of(document) else {
            return;
        };
        self.list = binding.file_notes(document);
        let times: Vec<i64> = self.list.iter().filter_map(ms_of).collect();
        let mut at_time = if times.is_empty() {
            Vec::new()
        } else {
            self.find_lines.find(document, times)
        }
        .into_iter();
        let mut line_at = || at_time.next().flatten();
        let place = |found: QcNoteLine| (found.line, found.row);
        self.lines = self
            .list
            .iter()
            .map(|note| match note.text.about {
                NoteFor::Line(line) => Some((line, document.row(line)?)),
                NoteFor::Time(_) => line_at().map(place),
                NoteFor::WholeFile => None,
            })
            .collect();
    }

    pub(super) fn len(&self) -> usize {
        self.list.len()
    }

    pub(super) fn count(&self, kind: NoteKind) -> usize {
        let kinds = self.list.iter().map(|note| note.text.kind);
        kinds.filter(|held| *held == kind).count()
    }

    /// The open notes on each Line.
    pub(super) fn marks(&self) -> impl Iterator<Item = (LineId, &FileNote)> {
        let placed = self.lines.iter().zip(&self.list);
        placed
            .filter(|(_, note)| !note.text.done)
            .filter_map(|(at, note)| Some((at.as_ref()?.0, note)))
    }
}

pub(super) const fn kind_id(kind: NoteKind) -> &'static str {
    match kind {
        NoteKind::Note => "qc-notes-kind-note",
        NoteKind::Qc => "qc-notes-kind-qc",
        NoteKind::Review => "qc-notes-kind-review",
    }
}

impl ProblemsPanelView {
    pub(super) fn notes_total(&self) -> usize {
        self.qc.total() + self.file_notes.len()
    }

    fn kind_count(&self, kind: NoteKind) -> usize {
        let timed = if kind == NoteKind::Qc {
            self.qc.total()
        } else {
            0
        };
        timed + self.file_notes.count(kind)
    }

    pub(super) fn shows_kind(&self, kind: NoteKind) -> bool {
        self.note_kind.is_none_or(|chosen| chosen == kind)
    }

    fn details(&self, note: &FileNote, cx: &App) -> String {
        let mut details = vec![self.tr(kind_id(note.text.kind), cx).to_string()];
        details.extend(note.text.section.clone());
        details.extend(ms_of(note).map(qc_time_text));
        details.extend(note.author.clone());
        details.join(" · ")
    }

    /// The shown notes with what they are sorted by.
    pub(super) fn file_note_entries(
        &self,
        hide_done: bool,
        cx: &App,
    ) -> Vec<((usize, u8, i64), ProblemListEntry)> {
        let shown = |note: &FileNote| {
            self.shows_kind(note.text.kind)
                && !(note.text.done && hide_done)
                && (self.qc.section.is_empty()
                    || note.text.section.as_ref() == Some(&self.qc.section))
        };
        let notes = self.file_notes.list.iter().zip(&self.file_notes.lines);
        notes
            .enumerate()
            .filter(|(_, (note, _))| shown(note))
            .map(|(index, (note, at))| {
                let row = at.map_or(0, |(_, row)| row + 1);
                let place = if row == 0 { usize::MAX } else { row };
                let key = format!("file-note:{}", note.id.as_str());
                let text = note.text.text_lines.join("\n");
                let entry = ProblemListEntry {
                    id: key.clone(),
                    key,
                    kind: ProblemEntryKind::Note,
                    line_id: at.map(|(line, _)| line),
                    line_index: at.map(|(_, row)| row),
                    row,
                    severity: ProblemSeverity::Info,
                    source: QC_SOURCE.to_owned(),
                    source_name: String::new(),
                    message: text.clone(),
                    text,
                    section: note.text.section.clone().unwrap_or_default(),
                    fixes: Vec::new(),
                    note_index: None,
                    ms: ms_of(note).unwrap_or_default(),
                    time_text: String::new(),
                    done: note.text.done,
                    place: self.details(note, cx),
                    file_problem: None,
                    file_note: Some(index),
                    repairs: Vec::new(),
                };
                ((place, 0, ms_of(note).unwrap_or(-1)), entry)
            })
            .collect()
    }

    pub(super) fn kind_chips(&self, c: &ControlColours, cx: &mut Context<Self>) -> Div {
        const KINDS: [(NoteKind, &str, &str); 3] = [
            (NoteKind::Note, "noteKindNotes", "qc-notes-notes"),
            (NoteKind::Qc, "noteKindQc", "qc-notes-kind-qc"),
            (NoteKind::Review, "noteKindReview", "qc-notes-kind-review"),
        ];
        let mut row = self.chip_row(cx).child(self.pill_filter_chip(
            PillChipSpec {
                id: "noteKindAll".into(),
                label: self.tr("qc-notes-all", cx),
                count: Some(self.notes_total().to_string().into()),
                on: self.note_kind.is_none(),
                dot: None,
            },
            c,
            cx,
            cx.listener(|this, _, _, cx| this.show_kind(None, cx)),
        ));
        for (kind, id, name) in KINDS {
            let on = self.note_kind == Some(kind);
            row = row.child(self.pill_filter_chip(
                PillChipSpec {
                    id: id.into(),
                    label: self.tr(name, cx),
                    count: Some(self.kind_count(kind).to_string().into()),
                    on,
                    dot: None,
                },
                c,
                cx,
                cx.listener(move |this, _, _, cx| this.show_kind((!on).then_some(kind), cx)),
            ));
        }
        row
    }

    fn show_kind(&mut self, kind: Option<NoteKind>, cx: &mut Context<Self>) {
        self.note_kind = kind;
        if kind != Some(NoteKind::Qc) {
            self.qc.section.clear();
            self.publish_qc_marks(cx);
        }
        cx.notify();
    }

    fn active_line(&self, cx: &App) -> Option<(LineId, usize)> {
        let (_, session) = self.active_document(cx)?;
        let session = session.read(cx).session();
        let line = session.selection().active?;
        Some((line, session.document().row(line)? + 1))
    }

    /// What a new note of a `.hss` starts with: a note on the active Line.
    pub(super) fn new_choice(&self, cx: &App) -> Option<NoteChoice> {
        self.page()?;
        let line = self.active_line(cx);
        Some(NoteChoice {
            kind: NoteKind::Note,
            about: line.map_or(NoteAbout::WholeFile, |_| NoteAbout::Line),
            line: line.map(|(line, _)| line),
            row: line.map_or(0, |(_, row)| row),
        })
    }

    pub(super) fn timed_qc_choice(&self, cx: &App) -> Option<NoteChoice> {
        let choice = self.new_choice(cx)?;
        Some(NoteChoice {
            kind: NoteKind::Qc,
            about: NoteAbout::Time,
            ..choice
        })
    }

    pub(super) fn start_editing_file_note(
        &mut self,
        index: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(note) = self.file_notes.list.get(index).cloned() else {
            return;
        };
        if !self.qc_editable(cx) {
            return;
        }
        let at = self.file_notes.lines[index].map(|(line, row)| (line, row + 1));
        let (about, line) = match note.text.about {
            NoteFor::Line(_) => (NoteAbout::Line, at),
            NoteFor::Time(_) => (NoteAbout::Time, at.or(self.active_line(cx))),
            NoteFor::WholeFile => (NoteAbout::WholeFile, self.active_line(cx)),
        };
        let choice = NoteChoice {
            kind: note.text.kind,
            about,
            line: line.map(|(line, _)| line),
            row: line.map_or(0, |(_, row)| row),
        };
        self.qc_exporting = false;
        self.chosen_key = Some(format!("file-note:{}", note.id.as_str()));
        self.qc_editing = QcEditing::FileNote(index);
        let ms = ms_of(&note).unwrap_or_else(|| self.add_time(cx));
        let section = note.text.section.unwrap_or_else(|| self.last_section(cx));
        let text = note.text.text_lines.join("\n");
        let (sections, done) = (self.sections_for_editor(), note.text.done);
        let (line_ms, video_ms) = (self.line_start(cx), self.video_ms(cx));
        let editor = self.ensure_editor(false, window, cx);
        editor.update(cx, |editor, cx| {
            editor.load(
                ms,
                &section,
                &text,
                done,
                sections,
                line_ms,
                video_ms,
                Some(choice),
                window,
                cx,
            )
        });
        cx.notify();
    }

    fn run_note_edit(
        &mut self,
        step: &str,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut SubtitleDocument) -> bool,
    ) -> bool {
        if !self.qc_editable(cx) {
            return false;
        }
        let Some((_, session)) = self.active_document(cx) else {
            return false;
        };
        let done = session.update(cx, |entity, cx| {
            entity.update_session(cx, |session| {
                let revision = session.revision();
                session
                    .run(Command::new(step, revision, BTreeSet::new(), false, edit))
                    .is_ok()
            })
        });
        self.refresh_qc(cx);
        self.publish_qc_marks(cx);
        cx.notify();
        done
    }

    /// Runs the edits of one saved note as one undo step.
    fn as_one_step(
        &mut self,
        step: &str,
        cx: &mut Context<Self>,
        edit: impl FnOnce(&mut Self, &mut Context<Self>) -> bool,
    ) -> bool {
        let Some((_, session)) = self.active_document(cx) else {
            return false;
        };
        let began = session.update(cx, |entity, cx| {
            entity.update_session(cx, |session| session.begin_transaction(step))
        });
        let done = began && edit(self, cx);
        if began {
            session.update(cx, |entity, cx| {
                entity.update_session(cx, |session| {
                    if done {
                        session.commit_transaction()
                    } else {
                        session.rollback_transaction()
                    }
                })
            });
        }
        self.refresh_qc(cx);
        self.publish_qc_marks(cx);
        done
    }

    /// Saves the open editor's note of a `.hss`. A QC note with a time stays a property of the Document.
    pub(super) fn save_chosen_note(
        &mut self,
        ms: i64,
        section: &str,
        text: &str,
        done: bool,
        choice: &NoteChoice,
        cx: &mut Context<Self>,
    ) -> bool {
        let editing = self.qc_editing;
        let step = if editing == QcEditing::New {
            ADD_STEP
        } else {
            EDIT_STEP
        };
        let held = match editing {
            QcEditing::FileNote(index) => self.file_notes.list.get(index).map(|n| n.id.clone()),
            _ => None,
        };
        let timed = match editing {
            QcEditing::Note(index) => Some(index),
            _ => None,
        };
        if choice.kind == NoteKind::Qc && choice.about == NoteAbout::Time {
            return self.as_one_step(step, cx, |this, cx| {
                if let Some(id) = &held
                    && !this
                        .run_note_edit(step, cx, |document| remove_file_note(document, id).is_ok())
                {
                    return false;
                }
                match timed {
                    Some(index) => this.edit_qc_note(index, ms, section, text, done, cx),
                    None => {
                        let added = this.add_qc_note(ms, section, text, cx);
                        let open = this.qc.current(false).filter(|_| added && done);
                        open.map_or(added, |index| this.set_qc_done(index, true, cx))
                    }
                }
            });
        }
        let section = section.trim();
        let is_qc = choice.kind == NoteKind::Qc;
        let general = section.is_empty() || section.as_bytes() == QC_GENERAL_SECTION;
        let note = FileNoteText {
            kind: choice.kind,
            about: match (choice.about, choice.line) {
                (NoteAbout::Line, Some(line)) => NoteFor::Line(line),
                (NoteAbout::Time, _) => {
                    NoteFor::Time(DocumentTime::from_microseconds(ms.max(0) * 1000))
                }
                (NoteAbout::Line, None) | (NoteAbout::WholeFile, _) => NoteFor::WholeFile,
            },
            section: (is_qc && !general).then(|| section.to_owned()),
            done,
            text_lines: text.trim().lines().map(str::to_owned).collect(),
        };
        let saved = self.as_one_step(step, cx, |this, cx| {
            if let Some(index) = timed
                && !this.remove_qc_note(index, cx)
            {
                return false;
            }
            this.run_note_edit(step, cx, |document| {
                match &held {
                    Some(id) => edit_file_note(document, id, &note),
                    None => add_file_note(document, &note),
                }
                .is_ok()
            })
        });
        if saved {
            let id = held.or_else(|| self.file_notes.list.last().map(|note| note.id.clone()));
            self.chosen_key = id.map(|id| format!("file-note:{}", id.as_str()));
        }
        saved
    }

    pub(super) fn set_file_note_done(
        &mut self,
        index: usize,
        done: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(note) = self.file_notes.list.get(index).cloned() else {
            return false;
        };
        let text = FileNoteText { done, ..note.text };
        self.run_note_edit("Mark note done", cx, |document| {
            edit_file_note(document, &note.id, &text).is_ok()
        })
    }

    pub(super) fn delete_file_note(&mut self, index: usize, cx: &mut Context<Self>) -> bool {
        let Some(id) = self.file_notes.list.get(index).map(|note| note.id.clone()) else {
            return false;
        };
        let removed = self.run_note_edit("Delete note", cx, |document| {
            remove_file_note(document, &id).is_ok()
        });
        self.list_wants_focus |= removed;
        if removed && self.qc_editing == QcEditing::FileNote(index) {
            self.qc_editing = QcEditing::None;
        }
        removed
    }

    pub(super) fn go_to_file_note(&mut self, entry: &ProblemListEntry, cx: &mut Context<Self>) {
        if let Some(line) = entry.line_id {
            self.select_line(line, cx);
        }
        let note = entry.file_note.and_then(|at| self.file_notes.list.get(at));
        if let Some(ms) = note.and_then(ms_of)
            && self.video_ms(cx).is_some()
            && let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone())
        {
            media.update(cx, |media, cx| {
                media.seek_ms(ms, Instant::now(), cx);
            });
        }
    }
}

fn active_comment(cx: &App) -> Option<(Entity<DocumentSessionEntity>, LineId)> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let entity = workspace.active_session_entity()?;
    let session = entity.read(cx).session();
    let line = session.selection().active?;
    let can = !session.is_protected() && can_turn_into_note(session.document(), line);
    can.then_some((entity, line))
}

pub(crate) fn turn_into_note_availability(cx: &App) -> CommandAvailability {
    match active_comment(cx) {
        Some(_) => CommandAvailability::Enabled,
        None => CommandAvailability::Disabled(None),
    }
}

pub(crate) fn turn_comment_into_note(cx: &mut App) -> bool {
    let Some((session, line)) = active_comment(cx) else {
        return false;
    };
    session.update(cx, |entity, cx| {
        entity.update_session(cx, |session| {
            let document = session.document();
            let lines: Vec<LineId> = document.lines().map(|line| line.id).collect();
            let row = lines.iter().position(|id| *id == line).unwrap_or(0);
            let next = lines.get(row + 1).or(lines[..row].last()).copied();
            let revision = session.revision();
            let turned = session
                .run(Command::new(
                    "Turn into a note",
                    revision,
                    BTreeSet::from([line]),
                    false,
                    |document: &mut SubtitleDocument| turn_into_note(document, line).is_ok(),
                ))
                .is_ok();
            if turned && let Some(next) = next {
                session.set_selection(Selection {
                    active: Some(next),
                    selected: BTreeSet::from([next]),
                    anchor: Some(next),
                    extent: Some(next),
                });
            }
            turned
        })
    })
}
