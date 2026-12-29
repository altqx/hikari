use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_node_effects::karaoke_layout::{
    CharSplit, ExtentsCache, Layout, LineOptions, MacroDialogueLine, MacroInfoLine, MacroStyleLine,
    number_text, parse_karaoke_syllables, written_script_resolution_info,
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

#[test]
fn ass_escapes_are_single_blank_characters() {
    let doc = sample_doc();
    let line = MacroDialogueLine {
        text: "{\\k20}ab\\Ncd{\\k20}\\h".to_owned(),
        ..MacroDialogueLine::from_doc_line(doc.lines().next().unwrap())
    };
    for split in [CharSplit::Graphemes, CharSplit::CodePoints] {
        let port = CodePointMeasure::new();
        let mut extents = ExtentsCache::new(&port);
        let mut layout = Layout::from_document(&doc, &mut extents, None);
        let options = LineOptions {
            chars: true,
            split,
            ..LineOptions::default()
        };
        let laid = layout.line(&line, 10.0, options, &mut Vec::new());
        let start = laid.syls[1].left;
        let chars: Vec<(&str, f64, bool)> = laid.chars[1]
            .iter()
            .map(|c| (c.text.as_str(), c.left - start, c.blank))
            .collect();
        assert_eq!(
            chars,
            [
                ("a", 0.0, false),
                ("b", 10.0, false),
                ("\\N", 20.0, true),
                ("c", 20.0, false),
                ("d", 30.0, false),
            ]
        );
        assert_eq!(laid.chars[2].len(), 1);
        assert!(laid.chars[2][0].blank && laid.syls[2].blank);
    }
}

#[test]
fn oversized_script_numbers_clamp() {
    for written in ["4294967295", "99999999999999999999"] {
        let syls = parse_karaoke_syllables(&format!("{{\\k{written}}}a{{\\k20}}b"), 0, 1000);
        assert_eq!(syls[1].duration, i32::MAX);
        assert_eq!((syls[2].start, syls[2].end), (i32::MAX, i32::MAX));
        let info = [MacroInfoLine {
            key: "PlayResX".to_owned(),
            value: written.to_owned(),
        }];
        assert_eq!(written_script_resolution_info(&info).width, i32::MAX);
    }
}

#[test]
fn number_text_takes_the_exponent_after_rounding() {
    for (value, text) in [
        (0.0003 - 0.0002, "0.0001"),
        (99999999999999.5, "1e+14"),
        (-99999999999999.5, "-1e+14"),
        (99999999999999.0, "99999999999999"),
        (0.1 + 0.2, "0.3"),
        (0.00001, "1e-05"),
        (1200.0, "1200"),
    ] {
        assert_eq!(number_text(value), text);
    }
}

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
