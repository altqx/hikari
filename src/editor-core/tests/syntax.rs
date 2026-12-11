use hikari_editor_core::{SyntaxRole as R, SyntaxRun as Span, TextState, colour_runs, text_state};

fn runs(text: &str) -> Vec<Span> {
    colour_runs(text, TextState::Dialogue)
}

fn runs_in(text: &str, state: TextState) -> Vec<Span> {
    colour_runs(text, state)
}

fn span(start: usize, end: usize, role: R) -> Span {
    Span { start, end, role }
}

fn coordinates(text: &str, state: TextState) -> String {
    let mut out = vec![b'.'; text.len()];
    for r in runs_in(text, state) {
        let ch = match r.role {
            R::DrawingX => b'x',
            R::DrawingY => b'y',
            _ => b'.',
        };
        for slot in &mut out[r.start..r.end] {
            *slot = ch;
        }
    }
    String::from_utf8(out).unwrap()
}

// parity: EditorSyntax.StateFollowsCommentAndEffect
#[test]
fn state_follows_comment_and_effect() {
    assert_eq!(text_state(false, "template line"), TextState::Dialogue);
    assert_eq!(text_state(true, ""), TextState::Comment);
    assert_eq!(text_state(true, "template line"), TextState::Template);
    assert_eq!(text_state(true, "templatefoo"), TextState::Template);
    assert_eq!(text_state(true, "code once"), TextState::Code);
    assert_eq!(text_state(true, "mixin line"), TextState::Template);
    assert_eq!(text_state(false, "mixin line"), TextState::Dialogue);
    assert_eq!(text_state(true, "Mixin"), TextState::Comment);
    assert_eq!(text_state(true, "Template"), TextState::Comment);
    assert_eq!(text_state(true, " code"), TextState::Comment);
    assert!(TextState::Dialogue.is_spell_checked());
    assert!(!TextState::Comment.is_spell_checked());
    assert!(!TextState::Template.is_spell_checked());
    assert!(!TextState::Code.is_spell_checked());
}

// parity: EditorSyntax.OverrideTagsTakeBracesOperatorsNamesAndValues
#[test]
fn override_tags_take_braces_operators_names_and_values() {
    assert!(runs("").is_empty());
    assert_eq!(runs("Hello"), vec![span(0, 5, R::Text)]);
    assert_eq!(
        runs("{\\fs20}Hello"),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 4, R::Names),
            span(4, 6, R::Values),
            span(6, 7, R::CurlyBraces),
            span(7, 12, R::Text),
        ]
    );
    assert_eq!(
        runs("{\\pos(10,20)}"),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 5, R::Names),
            span(5, 6, R::Operators),
            span(6, 8, R::Values),
            span(8, 9, R::Operators),
            span(9, 11, R::Values),
            span(11, 12, R::Operators),
            span(12, 13, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs("{\\fnArial}"),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 4, R::Names),
            span(4, 9, R::Values),
            span(9, 10, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs("{\\1c&HFF&}"),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 4, R::Names),
            span(4, 9, R::Values),
            span(9, 10, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs("{\\b}x"),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 3, R::Names),
            span(3, 4, R::CurlyBraces),
            span(4, 5, R::Text),
        ]
    );
}

// parity: EditorSyntax.BreaksAndDrawingsTakeTheirColour
#[test]
fn breaks_and_drawings_take_their_colour() {
    assert_eq!(
        runs("a\\Nb"),
        vec![
            span(0, 1, R::Text),
            span(1, 3, R::SplitAndDrawings),
            span(3, 4, R::Text),
        ]
    );
    assert_eq!(
        runs("a\\hb"),
        vec![
            span(0, 1, R::Text),
            span(1, 3, R::SplitAndDrawings),
            span(3, 4, R::Text),
        ]
    );
    assert_eq!(runs("a\\xb"), vec![span(0, 4, R::Text)]);
    assert_eq!(
        runs("{\\p1}m 0 0{\\p0}x"),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 3, R::Names),
            span(3, 4, R::Values),
            span(4, 5, R::CurlyBraces),
            span(5, 7, R::SplitAndDrawings),
            span(7, 8, R::DrawingX),
            span(8, 9, R::SplitAndDrawings),
            span(9, 10, R::DrawingY),
            span(10, 11, R::CurlyBraces),
            span(11, 12, R::Operators),
            span(12, 13, R::Names),
            span(13, 14, R::Values),
            span(14, 15, R::CurlyBraces),
            span(15, 16, R::Text),
        ]
    );
    assert_eq!(
        runs("{\\p1}m 0 0").last().copied(),
        Some(span(9, 10, R::DrawingY))
    );
    assert_eq!(runs("a\tb"), vec![span(0, 1, R::Text), span(2, 3, R::Text)]);
}

// parity: EditorSyntax.CommentsAreColouredAsDialogue
#[test]
fn comments_are_coloured_as_dialogue() {
    assert_eq!(
        runs_in("{\\fs20}if x", TextState::Comment),
        runs("{\\fs20}if x")
    );
    assert_eq!(
        runs_in("!a.b!", TextState::Comment),
        vec![span(0, 5, R::Text)]
    );
}

// parity: EditorSyntax.TemplateLinesColourTheirCode
#[test]
fn template_lines_colour_their_code() {
    assert_eq!(
        runs_in("!line.start_time!", TextState::Template),
        vec![
            span(0, 1, R::TemplateCodeMarks),
            span(1, 5, R::TemplateVariables),
            span(5, 6, R::Operators),
            span(6, 16, R::TemplateVariables),
            span(16, 17, R::TemplateCodeMarks),
        ]
    );
    assert_eq!(
        runs_in("ab cd+1.5 x", TextState::Template),
        vec![
            span(0, 2, R::Text),
            span(3, 5, R::TemplateVariables),
            span(5, 6, R::Operators),
            span(6, 9, R::Text),
            span(10, 11, R::Text),
        ]
    );
    assert_eq!(
        runs_in("!x+1.5!", TextState::Template),
        vec![
            span(0, 1, R::TemplateCodeMarks),
            span(1, 2, R::TemplateVariables),
            span(2, 3, R::Operators),
            span(3, 6, R::Values),
            span(6, 7, R::TemplateCodeMarks),
        ]
    );
    assert_eq!(
        runs_in("!if f(2) then!", TextState::Template),
        vec![
            span(0, 1, R::TemplateCodeMarks),
            span(1, 3, R::TemplateKeywords),
            span(4, 5, R::TemplateFunctions),
            span(5, 6, R::Operators),
            span(6, 7, R::Values),
            span(7, 8, R::Operators),
            span(9, 13, R::TemplateKeywords),
            span(13, 14, R::TemplateCodeMarks),
        ]
    );
}

// parity: EditorSyntax.CodeLinesAreCodeThroughout
#[test]
fn code_lines_are_code_throughout() {
    assert_eq!(
        runs_in("if x then \"a b\" end", TextState::Code),
        vec![
            span(0, 2, R::TemplateKeywords),
            span(3, 4, R::TemplateVariables),
            span(5, 9, R::TemplateKeywords),
            span(10, 15, R::TemplateStrings),
            span(16, 19, R::TemplateKeywords),
        ]
    );
    assert_eq!(
        runs_in("a!b", TextState::Code),
        vec![
            span(0, 1, R::TemplateVariables),
            span(1, 2, R::TemplateCodeMarks),
            span(2, 3, R::TemplateVariables),
        ]
    );
    assert_eq!(
        runs_in("x=\"ab", TextState::Code),
        vec![
            span(0, 1, R::TemplateVariables),
            span(1, 2, R::Operators),
            span(2, 5, R::TemplateStrings),
        ]
    );
    assert_eq!(
        runs_in("{\\b1}", TextState::Code),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::Operators),
            span(2, 3, R::Names),
            span(3, 4, R::Values),
            span(4, 5, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs_in("ab{\\b1}", TextState::Code),
        vec![
            span(0, 2, R::TemplateVariables),
            span(2, 3, R::CurlyBraces),
            span(3, 4, R::Operators),
            span(4, 5, R::Names),
            span(5, 6, R::Values),
            span(6, 7, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs_in("{x}", TextState::Code),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::TemplateVariables),
            span(2, 3, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs_in("{a\\b1}", TextState::Code),
        vec![
            span(0, 1, R::CurlyBraces),
            span(1, 2, R::TemplateVariables),
            span(2, 3, R::Operators),
            span(3, 4, R::Names),
            span(4, 5, R::Values),
            span(5, 6, R::CurlyBraces),
        ]
    );
    assert_eq!(
        runs_in("a\\Nb", TextState::Code),
        vec![
            span(0, 1, R::TemplateVariables),
            span(1, 3, R::SplitAndDrawings),
            span(3, 4, R::TemplateVariables),
        ]
    );
}

// parity: EditorSyntax.DrawingCoordinatesAlternateXAndY
#[test]
fn drawing_coordinates_alternate_x_and_y() {
    assert_eq!(
        coordinates(
            "{\\p1}m 10 -20 l 30.5 40 b 1 2 3 4 5 6{\\p0}7 8",
            TextState::Dialogue
        ),
        ".......xx.yyy...xxxx.yy...x.y.x.y.x.y........"
    );
    assert_eq!(
        coordinates("{\\p2}m 1 2 3", TextState::Dialogue),
        ".......x.y.x"
    );
    assert_eq!(
        coordinates("{\\p0}m 1 2", TextState::Dialogue),
        ".........."
    );
    assert_eq!(
        coordinates("{\\pos(1,2)}m 1 2", TextState::Dialogue),
        "................"
    );
    assert_eq!(
        coordinates("{\\p1}m 1 2", TextState::Template),
        ".......x.y"
    );
}

// parity: EditorSyntax.VectorClipCoordinatesAlternateXAndY
#[test]
fn vector_clip_coordinates_alternate_x_and_y() {
    assert_eq!(
        coordinates("{\\clip(m 10 20 l 30 40)}a", TextState::Dialogue),
        ".........xx.yy...xx.yy..."
    );
    assert_eq!(
        coordinates("{\\iclip(m 1 2)}a", TextState::Dialogue),
        "..........x.y..."
    );
    assert_eq!(
        coordinates("{\\clip(2,m 1 2)}a", TextState::Dialogue),
        "...........x.y..."
    );
    assert_eq!(
        coordinates("{\\clip(10,20,30,40)}a", TextState::Dialogue),
        "....................."
    );
}
