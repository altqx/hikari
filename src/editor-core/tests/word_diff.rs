use hikari_editor_core::{DiffKind, to_utf8, to_utf16, word_diff};

fn render(before: &str, after: &str) -> String {
    let b = to_utf16(before);
    let a = to_utf16(after);
    let mut out = String::new();
    for part in word_diff(&b, &a) {
        match part.kind {
            DiffKind::Same => out.push_str(&to_utf8(&a[part.start..part.start + part.length])),
            DiffKind::Removed => {
                out.push_str("[-");
                out.push_str(&to_utf8(&b[part.start..part.start + part.length]));
                out.push(']');
            }
            DiffKind::Added => {
                out.push_str("[+");
                out.push_str(&to_utf8(&a[part.start..part.start + part.length]));
                out.push(']');
            }
        }
    }
    out
}

// parity: WordDiff.MarksTheWordsThatChanged
#[test]
fn marks_the_words_that_changed() {
    assert_eq!(
        render("I can't go there", "I cannot go there"),
        "I [-can't][+cannot] go there"
    );
}

// parity: WordDiff.KeepsOverrideTagsApartFromWords
#[test]
fn keeps_override_tags_apart_from_words() {
    assert_eq!(
        render("{\\i1}hello", "{\\i1}hello world"),
        "{\\i1}hello[+ world]"
    );
}

// parity: WordDiff.EqualTextsAreOneSamePart
#[test]
fn equal_texts_are_one_same_part() {
    let text = to_utf16("same text");
    let parts = word_diff(&text, &text);
    assert_eq!(parts.len(), 1);
    assert_eq!(parts[0].kind, DiffKind::Same);
    assert_eq!(parts[0].length, 9);
}

// parity: WordDiff.EmptySidesAreWholeInsertionsOrRemovals
#[test]
fn empty_sides_are_whole_insertions_or_removals() {
    assert_eq!(render("", "new"), "[+new]");
    assert_eq!(render("gone", ""), "[-gone]");
}

// parity: WordDiff.NonAsciiTextIsOneWordPerRun
#[test]
fn non_ascii_text_is_one_word_per_run() {
    assert_eq!(
        render("こんにちは 世界", "こんばんは 世界"),
        "[-こんにちは][+こんばんは] 世界"
    );
}
