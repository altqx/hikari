use std::ops::Range;

use hikari_editor_core::{DiffKind, word_diff};

pub(crate) fn added_words(before: &[u16], after: &[u16]) -> Vec<Range<usize>> {
    word_diff(before, after)
        .into_iter()
        .filter(|part| part.kind == DiffKind::Added)
        .map(|part| part.start..part.start + part.length)
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use hikari_document::SubtitleDocument;
    use hikari_grid_core::{GridTagsMode, LineTableModel, ReviewMark, ReviewState};

    use super::*;

    #[test]
    fn changes_waiting_for_review_mark_the_added_words_of_the_shown_text() {
        let script = "[Events]\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}one three\n\
            Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,new\n\
            Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,same\n";
        let document = SubtitleDocument::new(hikari_ass::load_ass(script.as_bytes()).document);
        let mut model = LineTableModel::new();
        model.set_tags_mode(GridTagsMode::Show, "");
        model.set_document(&document, None);
        let changed = document.lines().next().expect("a line");
        let mut before = (**changed).clone();
        before.text = b"{\\i1}one two".to_vec();
        let mark = |before, edited_since| ReviewMark {
            before,
            edited_since,
        };
        let added = document.lines().nth(1).expect("a line").id;
        model.set_review_marks(&HashMap::from([
            (changed.id, mark(Some(before), true)),
            (added, mark(None, false)),
        ]));

        let words = |model: &LineTableModel, row| -> Vec<(usize, usize)> {
            let added = model.review_added_words(row, added_words);
            added.iter().map(|words| (words.start, words.end)).collect()
        };
        assert_eq!(words(&model, 0), [(9, 14)]);
        assert_eq!(words(&model, 1), [(0, 3)]);
        assert!(words(&model, 2).is_empty());
        let states: Vec<ReviewState> = (0..3).map(|row| model.review_state(row)).collect();
        assert_eq!(
            states,
            [
                ReviewState::EditedSince,
                ReviewState::Waiting,
                ReviewState::None
            ]
        );

        model.set_tags_mode(GridTagsMode::Hide, "");
        assert_eq!(words(&model, 0), [(4, 9)]);
        model.set_review_marks(&HashMap::new());
        assert!(words(&model, 0).is_empty());
    }
}
