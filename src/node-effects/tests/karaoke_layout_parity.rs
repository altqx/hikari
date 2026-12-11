use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_node_effects::karaoke_layout::{
    CharSplit, ExtentsCache, Layout, LineOptions, MacroDialogueLine, MacroInfoLine, MacroStyleLine,
    Unit,
};
use hikari_seams::{TextExtents, TextMeasurePort, TextMeasureStyle};
use hikari_subtitle::{Record, SectionKind};

struct CodePointMeasure {
    calls: AtomicUsize,
    fail: AtomicBool,
}

impl CodePointMeasure {
    fn new() -> Self {
        Self {
            calls: AtomicUsize::new(0),
            fail: AtomicBool::new(false),
        }
    }

    fn calls(&self) -> usize {
        self.calls.load(Ordering::Relaxed)
    }

    fn set_fail(&self, fail: bool) {
        self.fail.store(fail, Ordering::Relaxed);
    }
}

impl TextMeasurePort for CodePointMeasure {
    fn measure(&self, style: &TextMeasureStyle, text: &str) -> Option<TextExtents> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        if self.fail.load(Ordering::Relaxed) {
            return None;
        }
        let points = text.chars().count() as f64;
        Some(TextExtents {
            width: 10.0 * points,
            height: style.font_size,
            descent: 0.0,
            ext_lead: 0.0,
        })
    }
}

const SCRIPT: &str = concat!(
    "[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 480\n\n",
    "[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, ",
    "Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, ",
    "Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n",
    "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:03.00,Default,,0,0,0,,{\\k20} ka {\\k30}ra{\\k50}น้ำ\n",
    "Dialogue: 0,0:00:04.00,0:00:06.00,Default,,0,0,0,,{\\k20} ka {\\k30}ra{\\k50}น้ำ\n",
);

fn sample_doc() -> SubtitleDocument {
    SubtitleDocument::new(load_ass(SCRIPT.as_bytes()).document)
}

fn texts(units: &[Unit]) -> Vec<&str> {
    units.iter().map(|u| u.text.as_str()).collect()
}

// parity: KaraokeLayout.SyllablesSitWhereKaraskelPutsThem
#[test]
fn syllables_sit_where_karaskel_puts_them() {
    let port = CodePointMeasure::new();
    let mut extents = ExtentsCache::new(&port);
    let doc = sample_doc();
    let mut layout = Layout::from_document(&doc, &mut extents, None);
    let mut problems = Vec::new();
    let line0 = MacroDialogueLine::from_doc_line(doc.lines().next().unwrap());
    let l = layout.line(&line0, 10.0, LineOptions::default(), &mut problems);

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

// parity: KaraokeLayout.CharsAreGraphemeClustersUnlessCodePointsAreAskedFor
#[test]
fn chars_are_grapheme_clusters_unless_code_points_are_asked_for() {
    let port = CodePointMeasure::new();
    let mut extents = ExtentsCache::new(&port);
    let doc = sample_doc();
    let mut layout = Layout::from_document(&doc, &mut extents, None);
    let mut problems = Vec::new();
    let line0 = MacroDialogueLine::from_doc_line(doc.lines().next().unwrap());

    let clusters = layout.line(
        &line0,
        10.0,
        LineOptions {
            chars: true,
            ..LineOptions::default()
        },
        &mut problems,
    );
    assert_eq!(clusters.chars.len(), 4);
    assert_eq!(texts(&clusters.chars[3]), vec!["น้ำ"]);
    assert_eq!(clusters.chars[3][0].width, 30.0);
    assert_eq!(texts(&clusters.chars[1]), vec![" ", "k", "a", " "]);

    let points = layout.line(
        &line0,
        10.0,
        LineOptions {
            chars: true,
            split: CharSplit::CodePoints,
            ..LineOptions::default()
        },
        &mut problems,
    );
    assert_eq!(texts(&points.chars[3]), vec!["น", "้", "ำ"]);
    assert_eq!(points.chars[3][2].left, 355.0);
    assert_ne!(points.signature, clusters.signature);
    assert!(
        layout
            .line(&line0, 10.0, LineOptions::default(), &mut problems)
            .chars
            .is_empty()
    );
}

// parity: KaraokeLayout.TheMacroSnapshotLaysOutAsTheDocumentDoes
#[test]
fn the_macro_snapshot_lays_out_as_the_document_does() {
    let doc = sample_doc();
    let mut info = Vec::new();
    let mut styles = Vec::new();
    for section in &doc.parts().sections {
        match section.kind {
            SectionKind::ScriptInfo => {
                for rec in section.records.iter() {
                    if let Record::Property(p) = rec {
                        info.push(MacroInfoLine {
                            key: String::from_utf8_lossy(&p.key).into_owned(),
                            value: String::from_utf8_lossy(&p.value).into_owned(),
                        });
                    }
                }
            }
            SectionKind::Styles => {
                for rec in section.records.iter() {
                    if let Record::Style(s) = rec {
                        styles.push(MacroStyleLine {
                            fields: s
                                .fields
                                .iter()
                                .map(|f| String::from_utf8_lossy(f).into_owned())
                                .collect(),
                        });
                    }
                }
            }
            _ => {}
        }
    }
    let line0 = MacroDialogueLine::from_doc_line(doc.lines().next().unwrap());

    let port_a = CodePointMeasure::new();
    let mut extents_a = ExtentsCache::new(&port_a);
    let mut layout_a = Layout::from_document(&doc, &mut extents_a, None);
    let mut problems_a = Vec::new();
    let a = layout_a.line(
        &line0,
        10.0,
        LineOptions {
            chars: true,
            ..LineOptions::default()
        },
        &mut problems_a,
    );

    let port_b = CodePointMeasure::new();
    let mut extents_b = ExtentsCache::new(&port_b);
    let mut layout_b = Layout::from_snapshot(&info, &styles, &mut extents_b, None);
    let mut problems_b = Vec::new();
    let b = layout_b.line(
        &line0,
        10.0,
        LineOptions {
            chars: true,
            ..LineOptions::default()
        },
        &mut problems_b,
    );

    assert_eq!(a.signature, b.signature);
    assert_eq!(a.line.left, b.line.left);
    assert_eq!(a.syls[3].center, b.syls[3].center);
    assert_eq!(
        layout_b.furigana_styles_added(),
        layout_a.furigana_styles_added()
    );
    assert_eq!(
        layout_b.added_style("Default-furigana"),
        layout_a.added_style("Default-furigana")
    );
}

// parity: KaraokeLayout.EachStyleAndTextIsMeasuredOncePerRun
#[test]
fn each_style_and_text_is_measured_once_per_run() {
    let port = CodePointMeasure::new();
    let mut extents = ExtentsCache::new(&port);
    let doc = sample_doc();
    let line0 = MacroDialogueLine::from_doc_line(doc.lines().next().unwrap());
    let line1 = MacroDialogueLine::from_doc_line(doc.lines().nth(1).unwrap());
    let mut problems = Vec::new();
    let opts = LineOptions {
        chars: true,
        ..LineOptions::default()
    };

    let first;
    {
        let mut layout = Layout::from_document(&doc, &mut extents, None);
        layout.line(&line0, 10.0, opts, &mut problems);
        first = port.calls();
    }
    assert_eq!(first, extents.measured());
    {
        let mut layout = Layout::from_document(&doc, &mut extents, None);
        layout.line(&line1, 10.0, opts, &mut problems);
    }
    assert_eq!(port.calls(), first);
}

// parity: KaraokeLayout.TextThatCannotBeMeasuredIsAProblemOnce
#[test]
fn text_that_cannot_be_measured_is_a_problem_once() {
    let port = CodePointMeasure::new();
    port.set_fail(true);
    let mut extents = ExtentsCache::new(&port);
    let doc = sample_doc();
    let mut layout = Layout::from_document(&doc, &mut extents, None);
    let line0 = MacroDialogueLine::from_doc_line(doc.lines().next().unwrap());
    let line1 = MacroDialogueLine::from_doc_line(doc.lines().nth(1).unwrap());
    let mut problems = Vec::new();

    layout.line(&line0, 10.0, LineOptions::default(), &mut problems);
    assert!(!problems.is_empty());
    assert_eq!(
        problems[0],
        "could not measure text in the Style \"Default\""
    );
    problems.clear();
    let again = layout.line(&line1, 10.0, LineOptions::default(), &mut problems);
    assert!(problems.is_empty());
    assert_eq!(again.syls[1].width, 0.0);
}
