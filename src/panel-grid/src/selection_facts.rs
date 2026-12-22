use std::cell::RefCell;

use hikari_document::{DocumentSession, SessionGenerations, SessionSerial};

/// What a menu row or a hotkey asks about the selected lines, over and over while a menu is open.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SelectionFact {
    CanMoveUp,
    CanMoveDown,
    WrapsAtBreaksOnly,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ShownLinesVersion {
    pub structure: u64,
    pub content: u64,
    pub filter: u64,
}

type Version = (SessionSerial, SessionGenerations, ShownLinesVersion);

#[derive(Debug, Default)]
struct KnownFacts {
    version: Option<Version>,
    answers: Vec<(SelectionFact, bool)>,
}

/// Answers that hold until the document, the selection or the shown lines change.
#[derive(Debug, Default)]
pub(crate) struct SelectionFacts {
    known: RefCell<KnownFacts>,
}

impl SelectionFacts {
    pub fn get(
        &self,
        fact: SelectionFact,
        session: &DocumentSession,
        shown: ShownLinesVersion,
        work_out: impl FnOnce() -> bool,
    ) -> bool {
        let version = Some((
            session.serial(),
            SessionGenerations {
                playback: 0,
                ..session.generations()
            },
            shown,
        ));
        let mut known = self.known.borrow_mut();
        if known.version != version {
            *known = KnownFacts {
                version,
                answers: Vec::new(),
            };
        }
        if let Some(&(_, answer)) = known.answers.iter().find(|(held, _)| *held == fact) {
            return answer;
        }
        let answer = work_out();
        known.answers.push((fact, answer));
        answer
    }
}
