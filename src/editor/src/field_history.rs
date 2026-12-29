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
    composing: Option<(State, Range<usize>)>,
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

    /// Keeps the text from before an input method started to replace `replaced`.
    pub(crate) fn compose(&mut self, before: State, replaced: Range<usize>) {
        self.composing.get_or_insert((before, replaced));
    }

    pub(crate) fn end_composition(&mut self, new_text: &str) {
        if let Some((before, replaced)) = self.composing.take() {
            self.record(before, &replaced, new_text);
        }
    }

    pub(crate) fn cancel_composition(&mut self) -> Option<State> {
        self.composing.take().map(|(before, _)| before)
    }

    pub(crate) fn record(&mut self, before: State, replaced: &Range<usize>, new_text: &str) {
        if self.composing.is_some() {
            self.end_composition(new_text);
            return;
        }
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
        if self.composing.is_some() {
            return None;
        }
        let before = self.undo.pop()?;
        self.run = None;
        self.redo.push(now);
        Some(before)
    }

    pub(crate) fn redo(&mut self, now: State) -> Option<State> {
        if self.composing.is_some() {
            return None;
        }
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

    #[test]
    fn undo_after_an_input_method_goes_back_to_the_text_before_it() {
        let mut history = FieldHistory::default();
        history.compose(("ab".into(), 1), 1..1);
        history.compose(("a\u{b4}b".into(), 3), 1..3);
        assert!(history.undo(("a\u{b4}b".into(), 3)).is_none());
        history.record(("a\u{b4}b".into(), 3), &(1..3), "\u{e9}");
        let now: State = ("a\u{e9}b".into(), 3);
        assert_eq!(history.undo(now.clone()), Some(("ab".into(), 1)));
        assert_eq!(history.redo(("ab".into(), 1)), Some(now));
    }
}
