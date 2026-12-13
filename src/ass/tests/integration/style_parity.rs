use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_subtitle::{
    Colour, Document, SharedLine, decode_style, decode_styles, parse_colour, style_raw_fields,
};
use std::fs;
use std::path::PathBuf;

fn repository_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .unwrap()
        .parent()
        .unwrap()
        .to_path_buf()
}

fn capture_input(name: &str) -> Vec<u8> {
    let path: PathBuf = repository_root()
        .join("tests/fixtures/legacy-cases/inputs")
        .join(name);
    fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn legacy_output(name: &str) -> String {
    let path: PathBuf = repository_root()
        .join("tests/fixtures/legacy-observations/run-37014681128/outputs/c4-ssa-edge-families")
        .join(name);
    let bytes =
        fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()));
    text_no_cr(&bytes)
}

fn text_no_cr(bytes: &[u8]) -> String {
    let mut s = String::from_utf8_lossy(bytes).into_owned();
    s.retain(|c| c != '\r');
    s
}

fn event_lines(file: &str) -> Vec<String> {
    file.split('\n')
        .filter(|line| line.starts_with("Dialogue: ") || line.starts_with("Comment: "))
        .map(str::to_owned)
        .collect()
}

fn load_doc(bytes: &[u8]) -> Document<SharedLine> {
    Document::new(load_ass(bytes).document)
}

fn edit_every_line(doc: &mut Document<SharedLine>) {
    doc.update_lines(|line| {
        let mut next = (**line).clone();
        next.edited = true;
        Some(SharedLine::new(next))
    });
}

// parity: Style.AssLayout
#[test]
fn ass_layout() {
    let v = decode_style(
        b"Style: Default,Arial,24,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,3,2,0,2,10,10,10,1",
        false,
    );
    assert!(v.complete);
    assert_eq!(v.name, b"Default");
    assert_eq!(
        v.primary,
        Colour {
            r: 255,
            g: 255,
            b: 255,
            a: 0
        }
    );
    assert_eq!(
        v.secondary,
        Colour {
            r: 255,
            g: 0,
            b: 0,
            a: 0
        }
    );
    assert_eq!(
        v.back,
        Colour {
            r: 0,
            g: 0,
            b: 0,
            a: 0x80
        }
    );
    assert!(v.bold);
    assert_eq!(v.border_style, 3);
    assert_eq!(v.alignment, b"2");
    assert!(v.ssa_tertiary_colour.is_none());
}

// parity: Style.SsaV4CaptureInput
#[test]
fn ssa_v4_capture_input() {
    let doc = load_doc(&capture_input("ssa-v4.ssa"));
    let styles = decode_styles(&doc);
    assert_eq!(styles.len(), 3);
    let d = &styles[0];
    assert!(d.complete);
    assert_eq!(
        d.primary,
        Colour {
            r: 255,
            g: 255,
            b: 255,
            a: 0
        }
    );
    assert_eq!(
        d.secondary,
        Colour {
            r: 255,
            g: 255,
            b: 0,
            a: 0
        }
    );
    assert_eq!(
        d.outline,
        Colour {
            r: 255,
            g: 0,
            b: 0,
            a: 0
        }
    );
    assert_eq!(d.back, d.outline);
    assert_eq!(d.ssa_tertiary_colour.as_deref(), Some(&b"65280"[..]));
    assert_eq!(d.ssa_alpha_level.as_deref(), Some(&b"0"[..]));
    assert!(d.bold);
    assert!(!d.italic);
    assert!(!d.underline);
    assert_eq!(d.scale_x, b"100");
    assert_eq!(d.margin_left, b"10");
    assert_eq!(d.margin_right, b"20");
    assert_eq!(d.margin_vertical, b"30");
    assert_eq!(d.encoding, b"0");
    assert_eq!(styles[1].alignment, b"8");
    assert_eq!(styles[1].border_style, 3);
    assert_eq!(
        styles[1].back,
        Colour {
            r: 0x80,
            g: 0,
            b: 0,
            a: 0
        }
    );
    assert_eq!(styles[2].alignment, b"4");
}

// parity: Style.SsaLayoutStaysOnForLaterSections
#[test]
fn ssa_layout_stays_on_for_later_sections() {
    let doc = load_doc(
        b"[V4 Styles]\nStyle: A,Arial,20,1,2,3,4,0,0,1,2,2,6,1,2,3,0,0\n\
          [V4+ Styles]\nStyle: B,Arial,20,1,2,3,4,0,0,1,2,2,6,1,2,3,0,0\n",
    );
    let styles = decode_styles(&doc);
    assert_eq!(styles.len(), 2);
    assert!(styles[1].complete);
    assert_eq!(styles[1].alignment, b"8");
}

// parity: Style.ShortLinesAndNames
#[test]
fn short_lines_and_names() {
    let short_line = decode_style(b"Style: S,Arial,20,&H00FFFFFF&", false);
    assert!(!short_line.complete);
    assert_eq!(short_line.fontname, b"Arial");
    assert_eq!(decode_style(b"Style:NoSpace,Arial", false).name, b"");
    assert_eq!(decode_style(b"Style:  Two", false).name, b" Two");
    assert!(
        !decode_style(
            b"Style: T,Arial,20,1,2,3,4,0,0,0,0,100,100,0,0,1,2,0,2,10,10,10,",
            false,
        )
        .complete
    );
}

// parity: Style.BorderStylesKeepTheirValue
#[test]
fn border_styles_keep_their_value() {
    let border = |value: &[u8]| {
        let mut line = Vec::from(&b"Style: B,Arial,20,1,2,3,4,0,0,0,0,100,100,0,0,"[..]);
        line.extend_from_slice(value);
        line.extend_from_slice(b",2,0,2,10,10,10,1");
        let v = decode_style(&line, false);
        (v.border_style, style_raw_fields(&v)[15].clone())
    };
    assert_eq!(border(b"1"), (1, b"1".to_vec()));
    assert_eq!(border(b"3"), (3, b"3".to_vec()));
    assert_eq!(border(b"4"), (4, b"4".to_vec()));
    assert_eq!(border(b"0"), (1, b"1".to_vec()));
    assert_eq!(border(b"30"), (1, b"1".to_vec()));
    assert_eq!(border(b"x"), (1, b"1".to_vec()));
}

// parity: Style.LegacyColourParsing
#[test]
fn legacy_colour_parsing() {
    assert_eq!(
        parse_colour(b"&H0000FF&"),
        Colour {
            r: 255,
            g: 0,
            b: 0,
            a: 0
        }
    );
    assert_eq!(
        parse_colour(b"&h40ff0000"),
        Colour {
            r: 0,
            g: 0,
            b: 255,
            a: 0x40
        }
    );
    assert_eq!(
        parse_colour(b"#FF8000"),
        Colour {
            r: 255,
            g: 0x80,
            b: 0,
            a: 0
        }
    );
    assert_eq!(parse_colour(b"-"), Colour::default());
}

// parity: LegacyCapture.EventEdgeFamilies
#[test]
fn event_edge_families() {
    let mut doc = load_doc(&capture_input("ass-event-edges.ass"));
    edit_every_line(&mut doc);
    let expected = event_lines(&legacy_output("saved-ass-event-edges.ass"));
    assert_eq!(expected.len(), 12);
    let encoded = text_no_cr(&encode_ass(doc.parts(), SaveOptions::default()));
    assert_eq!(event_lines(&encoded), expected);
}

// parity: LegacyCapture.TLModeEdgeFamilies
#[test]
fn tlmode_edge_families() {
    let mut doc = load_doc(&capture_input("tlmode-edges.ass"));
    assert!(doc.lines().next().unwrap().unconfirmed);
    edit_every_line(&mut doc);
    let events_from = |s: &str| {
        let pos = s.rfind("Format: Layer").expect("Format: Layer");
        s[pos..].to_owned()
    };
    let mut expected = events_from(&legacy_output("saved-tlmode-edges.ass"));
    assert_eq!(event_lines(&expected).len(), 6);
    let lost = "Orig,Tl,1,2,3,fx,unconfirmed original";
    expected = expected.replacen(lost, "Orig,Tl,1,2,3,\\fD,unconfirmed original", 1);
    let twice = "original before comment\noriginal before comment\n";
    expected = expected.replacen(
        twice,
        "Dialogue: 0,0:00:07.00,0:00:08.00,Orig,,0,0,0,,original before comment\n\
         ; comment taken as translation\n",
        1,
    );
    let encoded = text_no_cr(&encode_ass(doc.parts(), SaveOptions::default()));
    assert_eq!(events_from(&encoded), expected);
}

// parity: LegacyCapture.SsaStylesDecodeAsTheLegacyConversion
#[test]
fn ssa_styles_decode_as_the_legacy_conversion() {
    let mut doc = load_doc(&capture_input("ssa-v4.ssa"));
    let ours = decode_styles(&doc);
    let legacy = legacy_output("saved-ssa-v4.ssa.ass");
    let saved = decode_styles(&load_doc(legacy.as_bytes()));
    assert_eq!(ours.len(), 3);
    assert_eq!(ours.len(), saved.len());
    for (a, b) in ours.iter().zip(saved.iter()) {
        assert_eq!(a.name, b.name);
        assert_eq!(a.primary, b.primary);
        assert_eq!(a.secondary, b.secondary);
        assert_eq!(a.outline, b.outline);
        assert_eq!(a.back, b.back);
        assert_eq!(a.bold, b.bold);
        assert_eq!(a.italic, b.italic);
        assert_eq!(a.border_style, b.border_style);
        assert_eq!(a.alignment, b.alignment);
        assert_eq!(a.margin_left, b.margin_left);
        assert_eq!(a.margin_vertical, b.margin_vertical);
        assert_eq!(a.encoding, b.encoding);
        assert!(b.complete);
    }
    edit_every_line(&mut doc);
    assert_eq!(event_lines(&legacy).len(), 2);
    let encoded = text_no_cr(&encode_ass(doc.parts(), SaveOptions::default()));
    assert_eq!(event_lines(&encoded), event_lines(&legacy));
}
