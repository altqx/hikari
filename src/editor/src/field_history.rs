use std::ops::Range;

use gpui::SharedString;
use unicode_segmentation::UnicodeSegmentation as _;

/// A field's text and its caret.
type State = (SharedString, usize);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stroke {
    Typed,
    Deleted,
}

/// The undo steps of a one-row field: letters typed in a row are one step, and so are letters deleted
/// in a row.
#[derive(Default)]
pub(crate) struct FieldHistory {
    undo: Vec<State>,
    redo: Vec<State>,
    run: Option<(Stroke, usize)>,
}

impl FieldHistory {
    pub(crate) fn clear(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub(crate) fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub(crate) fn record(&mut self, before: State, replaced: &Range<usize>, new_text: &str) {
        let removed = &before.0[replaced.clone()];
        let is_letter = |text: &str| text.graphemes(true).count() == 1;
        let stroke = match (removed.is_empty(), new_text.is_empty()) {
            (true, true) => return,
            (true, false) => is_letter(new_text).then_some(Stroke::Typed),
            (false, true) => is_letter(removed).then_some(Stroke::Deleted),
            (false, false) => None,
        };
        let continues = self.run.is_some_and(|(last, at)| {
            Some(last) == stroke && (at == replaced.start || at == replaced.end)
        });
        self.run = stroke.map(|stroke| (stroke, replaced.start + new_text.len()));
        if !continues {
            self.undo.push(before);
        }
        self.redo.clear();
    }

    pub(crate) fn undo(&mut self, now: State) -> Option<State> {
        let before = self.undo.pop()?;
        self.run = None;
        self.redo.push(now);
        Some(before)
    }

    pub(crate) fn redo(&mut self, now: State) -> Option<State> {
        let after = self.redo.pop()?;
        self.run = None;
        self.undo.push(now);
        Some(after)
    }
}

#[cfg(test)]
mod tests {
    use super::{FieldHistory, State};

    #[test]
    fn each_deleted_word_is_its_own_step() {
        let mut history = FieldHistory::default();
        let mut now: State = ("one two".into(), 7);
        let mut edit = |now: &mut State, range: std::ops::Range<usize>, new: &str| {
            history.record(now.clone(), &range, new);
            let text = format!("{}{new}{}", &now.0[..range.start], &now.0[range.end..]);
            *now = (text.into(), range.start + new.len());
        };
        edit(&mut now, 4..7, "");
        edit(&mut now, 0..4, "");
        edit(&mut now, 0..0, "a");
        edit(&mut now, 1..1, "b");
        edit(&mut now, 1..2, "");
        assert_eq!(now.0, "a");

        let mut seen = Vec::new();
        while let Some(before) = history.undo(now.clone()) {
            now = before;
            seen.push(now.0.to_string());
        }
        assert_eq!(seen, ["ab", "", "one ", "one two"]);
        while let Some(after) = history.redo(now.clone()) {
            now = after;
        }
        assert_eq!(now.0, "a");
    }
}
