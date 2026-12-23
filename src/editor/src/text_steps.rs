use std::ops::Range;

use unicode_segmentation::UnicodeSegmentation as _;

const SEPARATORS: &str = ".,?!@#$:;-<>[](){}=/+%&^*'\"`~|\\";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Class {
    Space,
    Separator,
    Word,
}

fn class(c: char) -> Class {
    if c.is_whitespace() {
        Class::Space
    } else if SEPARATORS.contains(c) {
        Class::Separator
    } else {
        Class::Word
    }
}

fn run_end(text: &str, at: usize, of: Class) -> usize {
    text[at..]
        .find(|c| class(c) != of)
        .map_or(text.len(), |i| at + i)
}

fn run_start(text: &str, at: usize, of: Class) -> usize {
    text[..at]
        .char_indices()
        .rev()
        .take_while(|(_, c)| class(*c) == of)
        .last()
        .map_or(at, |(i, _)| i)
}

pub(crate) fn next_word(text: &str, at: usize) -> usize {
    let run = match text[at..].chars().next().map(class) {
        Some(of @ (Class::Separator | Class::Word)) => run_end(text, at, of),
        _ => at,
    };
    run_end(text, run, Class::Space)
}

pub(crate) fn previous_word(text: &str, at: usize) -> usize {
    let at = run_start(text, at, Class::Space);
    text[..at]
        .chars()
        .next_back()
        .map_or(at, |c| run_start(text, at, class(c)))
}

/// The word a double-click at `at` selects: over spaces, the word before them.
pub(crate) fn word_at(text: &str, at: usize) -> Range<usize> {
    let start = match text[at..].chars().next() {
        Some(c) => previous_word(text, at + c.len_utf8()),
        None if text.chars().next_back().map(class) == Some(Class::Word) => previous_word(text, at),
        None => at,
    };
    let end = match text[start..].chars().next().map(class) {
        Some(of @ (Class::Separator | Class::Word)) => run_end(text, start, of),
        _ => start,
    };
    start..end
}

pub(crate) fn next_grapheme(text: &str, at: usize) -> usize {
    text[at..]
        .graphemes(true)
        .next()
        .map_or(at, |g| at + g.len())
}

pub(crate) fn previous_grapheme(text: &str, at: usize) -> usize {
    text[..at]
        .graphemes(true)
        .next_back()
        .map_or(at, |g| at - g.len())
}

/// Where Backspace at `at` deletes from: a letter's last accent, or a whole emoji.
pub(crate) fn backspace_start(text: &str, at: usize) -> usize {
    let start = previous_grapheme(text, at);
    if text[start..at].starts_with(char::is_alphabetic) {
        text[start..at]
            .char_indices()
            .next_back()
            .map_or(start, |(i, _)| start + i)
    } else {
        start
    }
}

#[cfg(test)]
mod tests {
    use super::{backspace_start, next_grapheme, next_word, previous_word, word_at};

    const TEXT: &str = "alpha beta-gamma, [delta] it's eta_x 12.5  omega";

    fn stops(text: &str, from: usize, step: fn(&str, usize) -> usize) -> Vec<usize> {
        let mut at = from;
        std::iter::from_fn(|| {
            let next = step(text, at);
            (next != at).then(|| {
                at = next;
                next
            })
        })
        .collect()
    }

    #[test]
    fn words_split_where_qt_splits_them() {
        let forward = [
            6, 10, 11, 16, 18, 19, 24, 26, 28, 29, 31, 37, 39, 40, 43, 48,
        ];
        assert_eq!(stops(TEXT, 0, next_word), forward);
        let mut back = forward.to_vec();
        back.pop();
        back.reverse();
        back.push(0);
        assert_eq!(stops(TEXT, TEXT.len(), previous_word), back);
        assert_eq!(next_word(TEXT, 8), 10);
        assert_eq!(previous_word(TEXT, 8), 6);

        for (at, word) in [
            (0, "alpha"),
            (5, "alpha"),
            (8, "beta"),
            (10, "-"),
            (25, "]"),
            (42, "5"),
            (48, "omega"),
        ] {
            assert_eq!(&TEXT[word_at(TEXT, at)], word, "double-click at {at}");
        }
        assert_eq!(word_at("end.", 4), 4..4);
        assert_eq!(word_at("", 0), 0..0);
    }

    #[test]
    fn accents_and_joined_emoji_are_one_step() {
        let text =
            "ka\u{301}ra \u{1F468}\u{200D}\u{1F469}\u{200D}\u{1F467} \u{65e5}\u{3001}\u{30c6}";
        assert_eq!(next_grapheme(text, 1), 4);
        assert_eq!(backspace_start(text, 4), 2);
        assert_eq!(next_grapheme(text, 7), 25);
        assert_eq!(backspace_start(text, 25), 7);
        assert_eq!(next_word(text, 0), 7);
        assert_eq!(next_word(text, 7), 26);
        assert_eq!(next_word(text, 26), text.len());
    }
}
