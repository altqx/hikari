use hikari_ass::load_ass;
use hikari_automation::karaoke_layout::{
    CharSplit, Layout, LayoutLine, LineOptions, Unit, chars_of, is_blank_text, layout_line,
    layout_of_snapshot,
};
use hikari_automation::{
    ExtentsCache, TextExtents, TextMeasurePort, macro_line_of, macro_snapshot_of,
};
use hikari_document::{Selection, SubtitleDocument};

const SCRIPT: &str = "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 480\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k20} ka {\\k30}ra{\\k50}น้ำ\nDialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,{\\k20} ka {\\k30}ra{\\k50}น้ำ\n";

struct CodePointMeasure {
    calls: usize,
    fail: bool,
}

impl CodePointMeasure {
    fn new() -> Self {
        Self {
            calls: 0,
            fail: false,
        }
    }
}

impl TextMeasurePort for CodePointMeasure {
    fn measure(&mut self, style: &[String], text: &str) -> Option<TextExtents> {
        self.calls += 1;
        if self.fail {
            return None;
        }
        let points = text.chars().count() as f64;
        let height = style
            .get(2)
            .and_then(|s| s.parse::<f64>().ok())
            .unwrap_or(0.0);
        Some(TextExtents {
            width: 10.0 * points,
            height,
            descent: 0.0,
            ext_lead: 0.0,
        })
    }
}

fn document() -> SubtitleDocument {
    SubtitleDocument::new(load_ass(SCRIPT.as_bytes()).document)
}

fn doc_line(doc: &SubtitleDocument, idx: usize) -> LayoutLine {
    layout_line(&macro_line_of(doc.lines().nth(idx).unwrap()))
}

fn texts(units: &[Unit]) -> Vec<String> {
    units.iter().map(|u| u.text.clone()).collect()
}

#[test]
fn karaoke_layout_syllables_sit_where_karaskel_puts_them() {
    let doc = document();
    let mut port = CodePointMeasure::new();
    let mut extents = ExtentsCache::new(&mut port);
    let layout = Layout::from_document(&doc, None);
    let mut problems = Vec::new();
    let l = layout.line(
        &doc_line(&doc, 0),
        10.0,
        LineOptions::default(),
        &mut extents,
        &mut problems,
    );
    assert_eq!(l.syls.len(), 4);
    assert_eq!(l.syln, 3);
    assert_eq!(l.line.left, 275.0);
    assert_eq!(l.line.width, 90.0);
    assert_eq!(l.line.top, 20.0);
    let ka = &l.syls[1];
    assert_eq!(ka.text, " ka ");
    assert_eq!(ka.space_stripped, "ka");
    assert_eq!(ka.prespace, " ");
    assert_eq!(ka.postspace, " ");
    assert_eq!(ka.prespace_width, 10.0);
    assert_eq!(ka.postspace_width, 10.0);
    assert_eq!(ka.left, 285.0);
    assert_eq!(ka.center, 295.0);
    assert_eq!(ka.right, 305.0);
    assert_eq!(ka.start, 0.0);
    assert_eq!(ka.end, 200.0);
    assert_eq!(l.syls[2].left, 315.0);
    assert_eq!(l.syls[3].left, 335.0);
    assert!(problems.is_empty());
}

#[test]
fn karaoke_layout_chars_are_grapheme_clusters_unless_code_points_are_asked_for() {
    let doc = document();
    let mut port = CodePointMeasure::new();
    let mut extents = ExtentsCache::new(&mut port);
    let layout = Layout::from_document(&doc, None);
    let mut problems = Vec::new();
    let macro_line = doc_line(&doc, 0);

    let clusters = layout.line(
        &macro_line,
        10.0,
        LineOptions {
            chars: true,
            ..LineOptions::default()
        },
        &mut extents,
        &mut problems,
    );
    assert_eq!(clusters.chars.len(), 4);
    assert_eq!(texts(&clusters.chars[3]), vec!["น้ำ"]);
    assert_eq!(clusters.chars[3][0].width, 30.0);
    assert_eq!(texts(&clusters.chars[1]), vec![" ", "k", "a", " "]);

    let points = layout.line(
        &macro_line,
        10.0,
        LineOptions {
            chars: true,
            split: CharSplit::CodePoints,
            ..LineOptions::default()
        },
        &mut extents,
        &mut problems,
    );
    assert_eq!(texts(&points.chars[3]), vec!["น", "้", "ำ"]);
    assert_eq!(points.chars[3][2].left, 355.0);
    assert_ne!(points.signature, clusters.signature);
    assert!(
        layout
            .line(
                &macro_line,
                10.0,
                LineOptions::default(),
                &mut extents,
                &mut problems,
            )
            .chars
            .is_empty()
    );
}

#[test]
fn karaoke_layout_the_macro_snapshot_lays_out_as_the_document_does() {
    let doc = document();
    let mut port_a = CodePointMeasure::new();
    let mut extents_a = ExtentsCache::new(&mut port_a);
    let layout_doc = Layout::from_document(&doc, None);
    let mut problems_a = Vec::new();
    let opts = LineOptions {
        chars: true,
        ..LineOptions::default()
    };
    let a = layout_doc.line(
        &doc_line(&doc, 0),
        10.0,
        opts,
        &mut extents_a,
        &mut problems_a,
    );

    let snapshot = macro_snapshot_of(&doc, &Selection::default());
    let mut port_b = CodePointMeasure::new();
    let mut extents_b = ExtentsCache::new(&mut port_b);
    let layout_snap = layout_of_snapshot(&snapshot.info, &snapshot.styles, None);
    let mut problems_b = Vec::new();
    let b = layout_snap.line(
        &layout_line(&snapshot.dialogues[0]),
        10.0,
        opts,
        &mut extents_b,
        &mut problems_b,
    );

    assert_eq!(a.signature, b.signature);
    assert_eq!(a.line.left, b.line.left);
    assert_eq!(a.syls[3].center, b.syls[3].center);
    assert_eq!(
        layout_snap.furigana_styles_added(),
        layout_doc.furigana_styles_added()
    );
    assert_eq!(
        layout_snap.added_style("Default-furigana"),
        layout_doc.added_style("Default-furigana")
    );
}

#[test]
fn karaoke_layout_each_style_and_text_is_measured_once_per_run() {
    let doc = document();
    let mut port = CodePointMeasure::new();
    let layout = Layout::from_document(&doc, None);
    let mut problems = Vec::new();
    let opts = LineOptions {
        chars: true,
        ..LineOptions::default()
    };

    let first;
    let measured;
    {
        let mut extents = ExtentsCache::new(&mut port);
        layout.line(&doc_line(&doc, 0), 10.0, opts, &mut extents, &mut problems);
        measured = extents.measured();
        layout.line(&doc_line(&doc, 1), 10.0, opts, &mut extents, &mut problems);
        first = extents.measured();
    }
    assert_eq!(port.calls, measured);
    assert_eq!(port.calls, first);
}

#[test]
fn karaoke_layout_text_that_cannot_be_measured_is_a_problem_once() {
    let doc = document();
    let mut port = CodePointMeasure::new();
    port.fail = true;
    let mut extents = ExtentsCache::new(&mut port);
    let layout = Layout::from_document(&doc, None);
    let mut problems = Vec::new();
    layout.line(
        &doc_line(&doc, 0),
        10.0,
        LineOptions::default(),
        &mut extents,
        &mut problems,
    );
    assert!(!problems.is_empty());
    assert_eq!(
        problems[0],
        "could not measure text in the Style \"Default\""
    );
    problems.clear();
    let again = layout.line(
        &doc_line(&doc, 1),
        10.0,
        LineOptions::default(),
        &mut extents,
        &mut problems,
    );
    assert!(problems.is_empty());
    assert_eq!(again.syls[1].width, 0.0);
}

#[test]
fn karaoke_layout_chars_of_keeps_ass_escapes_indivisible_and_blank() {
    assert_eq!(
        chars_of("กิ้\\Nน้ำ\\n\\h", CharSplit::Graphemes),
        vec!["กิ้", "\\N", "น้ำ", "\\n", "\\h"]
    );
    assert_eq!(
        chars_of("a\\Nb", CharSplit::CodePoints),
        vec!["a", "\\N", "b"]
    );
    assert!(is_blank_text("\\N"));
    assert!(is_blank_text("\\n"));
    assert!(is_blank_text("\\h"));
    assert!(is_blank_text(" \\N\t\\h "));
    assert!(!is_blank_text("กิ้"));
    assert!(!is_blank_text("\\X"));
    assert_eq!(
        hikari_automation::karaoke_templates::format_timeout_seconds(
            std::time::Duration::from_nanos(100)
        ),
        "0.001 seconds"
    );
    assert_eq!(
        hikari_automation::karaoke_templates::format_timeout_seconds(
            std::time::Duration::from_secs(1)
        ),
        "1 second"
    );
    assert_eq!(
        hikari_automation::karaoke_templates::format_timeout_seconds(
            std::time::Duration::from_millis(250)
        ),
        "0.25 seconds"
    );
}
