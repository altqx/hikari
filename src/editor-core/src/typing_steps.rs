use hikari_document::{ContentId, DocumentSession, DraftTexts, SessionSerial};
use hikari_subtitle::LineId;

type Place = (SessionSerial, ContentId, Option<LineId>);

fn place(session: &DocumentSession) -> Place {
    let line = session.selection().active;
    (session.serial(), session.content_id(), line)
}

#[derive(Debug, Default)]
pub(crate) struct TypingSteps {
    place: Option<Place>,
    left: DraftTexts,
    undo: Vec<DraftTexts>,
    redo: Vec<DraftTexts>,
}

impl TypingSteps {
    fn belong_to(&self, session: &DocumentSession) -> bool {
        self.place == Some(place(session)) && self.left == session.draft_texts()
    }

    pub(crate) fn can_undo(&self, session: &DocumentSession) -> bool {
        !self.undo.is_empty() && self.belong_to(session)
    }

    pub(crate) fn can_redo(&self, session: &DocumentSession) -> bool {
        !self.redo.is_empty() && self.belong_to(session)
    }

    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn run(
        &mut self,
        session: &mut DocumentSession,
        edit: impl FnOnce(&mut DocumentSession) -> bool,
    ) -> bool {
        if !self.belong_to(session) {
            self.clear();
        }
        let (from, before) = (place(session), session.draft_texts());
        let edited = edit(session);
        let left = session.draft_texts();
        if edited && place(session) != from {
            self.clear();
        } else if edited && left != before {
            self.undo.push(before);
            self.redo.clear();
            self.left = left;
            self.place = Some(from);
        }
        edited
    }

    pub(crate) fn undo(&mut self, session: &mut DocumentSession) -> bool {
        if session.draft_line().is_none() || !self.can_undo(session) {
            self.clear();
            return false;
        }
        Self::step(&mut self.undo, &mut self.redo, &mut self.left, session)
    }

    pub(crate) fn redo(&mut self, session: &mut DocumentSession) -> bool {
        self.can_redo(session)
            && Self::step(&mut self.redo, &mut self.undo, &mut self.left, session)
    }

    fn step(
        from: &mut Vec<DraftTexts>,
        to: &mut Vec<DraftTexts>,
        left: &mut DraftTexts,
        session: &mut DocumentSession,
    ) -> bool {
        let (Some(line), Some(texts)) = (session.selection().active, from.last()) else {
            return false;
        };
        let now = session.draft_texts();
        if !session.restore_draft_texts(line, texts) {
            return false;
        }
        from.pop();
        to.push(now);
        *left = session.draft_texts();
        true
    }
}
