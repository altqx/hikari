use hikari_tools::text_commands::{
    Case, TextServices, Width, change_case, change_width, remove_breaks, swap_alternatives,
};
use std::fs;
use std::path::PathBuf;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn ascii_upper(t: &[u16]) -> Vec<u16> {
    t.iter()
        .map(|&c| {
            if c >= b'a' as u16 && c <= b'z' as u16 {
                c - 32
            } else {
                c
            }
        })
        .collect()
}

fn ascii_lower(t: &[u16]) -> Vec<u16> {
    t.iter()
        .map(|&c| {
            if c >= b'A' as u16 && c <= b'Z' as u16 {
                c + 32
            } else {
                c
            }
        })
        .collect()
}

fn ascii_breaks(t: &[u16]) -> Vec<usize> {
    let mut out = Vec::new();
    for i in 1..t.len() {
        if t[i - 1] == b' ' as u16 && t[i] != b' ' as u16 {
            out.push(i);
        }
    }
    out
}

fn ascii_services() -> TextServices<'static> {
    TextServices {
        upper: &ascii_upper,
        lower: &ascii_lower,
        line_breaks: &ascii_breaks,
    }
}

fn changed(text: &str, kind: Case) -> String {
    String::from_utf8(change_case(text.as_bytes(), kind, &ascii_services())).unwrap()
}

// parity: TextCommands.LowerAndUpperLeaveTagsBreaksAndDrawings
#[test]
fn lower_and_upper_leave_tags_breaks_and_drawings() {
    assert_eq!(
        changed(r"{\b1}HeLLo\NWORLD{\p1}M 0 0 L{\p0} \hX", Case::Lower),
        r"{\b1}hello\Nworld{\p1}M 0 0 L{\p0} \hx"
    );
    assert_eq!(
        changed("say {Note: Keep} hi\\n", Case::Upper),
        "SAY {Note: Keep} HI\\n"
    );
}

// parity: TextCommands.TitleCaseFollowsFluxTitleCase
#[test]
fn title_case_follows_flux_title_case() {
    assert_eq!(
        changed("the lord of the rings", Case::Title),
        "The Lord of the Rings"
    );
    assert_eq!(
        changed("a tale of two cities: the end", Case::Title),
        "A Tale of Two Cities: The End"
    );
    assert_eq!(changed("my iPhone is new", Case::Title), "My iPhone Is New");
    assert_eq!(
        changed("THE KING OF THE HILL", Case::Title),
        "The King of the Hill"
    );
    assert_eq!(
        changed(r"{\i1}war{\i0} and peace", Case::Title),
        r"{\i1}War{\i0} and Peace"
    );
    assert_eq!(changed("'twas the night", Case::Title), "'Twas the Night");
    assert_eq!(changed(r"go up\Nand away", Case::Title), r"Go up\Nand Away");
}

// parity: TextCommands.SentenceCaseCapitalisesSentencesAndKeepsNames
#[test]
fn sentence_case_capitalises_sentences_and_keeps_names() {
    assert_eq!(
        changed(r"hello there. how are you? i'm fine!\Nyes.", Case::Sentence),
        r"Hello there. How are you? I'm fine!\NYes."
    );
    assert_eq!(
        changed("WHAT IS THIS. NOTHING.", Case::Sentence),
        "What is this. Nothing."
    );
    assert_eq!(
        changed("my friend in Tokyo", Case::Sentence),
        "My friend in Tokyo"
    );
    assert_eq!(
        changed("and i said i'd go", Case::Sentence),
        "And I said I'd go"
    );
    assert_eq!(
        changed(r#"{\an8}"wait," he said"#, Case::Sentence),
        r#"{\an8}"Wait," he said"#
    );
}

// parity: TextCommands.FullWidthMatchesTheBundledDemoByteForByte
#[test]
fn full_width_matches_the_bundled_demo_byte_for_byte() {
    let path = repo_root().join("tests/fixtures/au20/fullwidth-golden.tsv");
    let content = fs::read_to_string(&path).unwrap();
    let mut rows = 0;
    for row in content.lines() {
        let (input, expected) = row.split_once('\t').unwrap();
        assert_eq!(
            change_width(input.as_bytes(), Width::Full),
            expected.as_bytes(),
            "{row}"
        );
        rows += 1;
    }
    assert_eq!(rows, 8);
}

// parity: TextCommands.FullWidthKeepsBreaksAndDrawingsUnlikeTheDemo
#[test]
fn full_width_keeps_breaks_and_drawings_unlike_the_demo() {
    assert_eq!(
        String::from_utf8(change_width(br"a\Nb\hc\nd", Width::Full)).unwrap(),
        r"ａ\Nｂ\hｃ\nｄ"
    );
    assert_eq!(
        String::from_utf8(change_width(br"{\p1}m 0 0 l 1 1{\p0}x", Width::Full)).unwrap(),
        r"{\p1}m 0 0 l 1 1{\p0}ｘ"
    );
}

// parity: TextCommands.HalfWidthNeverMakesTagsOrEscapes
#[test]
fn half_width_never_makes_tags_or_escapes() {
    assert_eq!(
        String::from_utf8(change_width(
            "Ｈｅｌｌｏ　ｗｏｒｌｄ！ ｛＼Ｎ｝".as_bytes(),
            Width::Half
        ))
        .unwrap(),
        "Hello world! ｛＼N｝"
    );
    let full = change_width(b"Plain (text) 42!", Width::Full);
    assert_eq!(change_width(&full, Width::Half), b"Plain (text) 42!");
}

// parity: TextCommands.SwapAlternativesIsFluxDialogSwapper
#[test]
fn swap_alternatives_is_flux_dialog_swapper() {
    assert_eq!(swap_alternatives(b"Tanaka{*}-san{*}"), b"Tanaka{**-san}");
    assert_eq!(swap_alternatives(b"Tanaka{**-san}"), b"Tanaka{*}-san{*}");
    assert_eq!(
        swap_alternatives(b"{*}Big brother{*Onii-chan}!"),
        b"{*}Onii-chan{*Big brother}!"
    );
    assert_eq!(
        swap_alternatives(b"{*}Onii-chan{*Big brother}!"),
        b"{*}Big brother{*Onii-chan}!"
    );
    assert_eq!(swap_alternatives(br"{\b1}x{*note}"), br"{\b1}x{*note}");
}

// parity: TextCommands.RemoveBreaksLeavesOneSpace
#[test]
fn remove_breaks_leaves_one_space() {
    let s = ascii_services();
    assert_eq!(remove_breaks(br"one two\Nthree", &s), b"one two three");
    assert_eq!(remove_breaks(br"one \N three\Nfour", &s), b"one three four");
    assert_eq!(
        remove_breaks(br"one {\i1}\N{\i0}two", &s),
        br"one {\i1}{\i0}two"
    );
    assert_eq!(
        remove_breaks(br"one{\i1}\N{\i0}two", &s),
        br"one{\i1} {\i0}two"
    );
}
