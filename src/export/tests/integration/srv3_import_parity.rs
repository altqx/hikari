use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::load_ass;
use hikari_export::{ass_from_srv3, is_srv3_extension, srv3_from_ass};

fn fixtures_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo")
        .join("tests/fixtures")
}

fn export_dir() -> PathBuf {
    fixtures_root().join("export")
}

fn import_dir() -> PathBuf {
    fixtures_root().join("import/srv3")
}

fn imported(ytt: &[u8]) -> String {
    match ass_from_srv3(ytt) {
        Ok(bytes) => String::from_utf8(bytes).expect("utf8"),
        Err(reason) => format!("refused: {reason}"),
    }
}

fn exported(script_path: &Path) -> Vec<u8> {
    let text = fs::read_to_string(script_path).expect("read script");
    let u16s: Vec<u16> = text.encode_utf16().collect();
    srv3_from_ass(&u16s, &[]).unwrap_or_default()
}

fn ytts(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = fs::read_dir(dir)
        .expect("dir")
        .map(|e| e.expect("entry").path())
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("ytt"))
        .collect();
    out.sort();
    out
}

fn strip_tags_and_escapes(raw: &str) -> (String, bool) {
    let mut out = String::new();
    let mut in_drawing = false;
    let mut saw_drawing = false;
    let bytes = raw.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'{' {
            let end = raw[i + 1..].find('}').map(|r| i + 1 + r);
            if let Some(close) = end {
                let block = &raw[i + 1..close];
                let mut at = 0usize;
                while let Some(rel) = block[at..].find('\\') {
                    let slash = at + rel;
                    let rest = &block[slash + 1..];
                    if let Some(after_p) = rest.strip_prefix('p')
                        && after_p.as_bytes().first().is_some_and(u8::is_ascii_digit)
                    {
                        let level = after_p
                            .chars()
                            .take_while(char::is_ascii_digit)
                            .collect::<String>()
                            .parse::<i32>()
                            .unwrap_or(0);
                        in_drawing = level > 0;
                        if in_drawing {
                            saw_drawing = true;
                        }
                    }
                    at = slash + 1;
                }
                i = close + 1;
                continue;
            }
        }
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            match bytes[i + 1] {
                b'N' => {
                    if !in_drawing {
                        out.push('\n');
                    }
                    i += 2;
                    continue;
                }
                b'n' | b'h' => {
                    if !in_drawing {
                        out.push(' ');
                    }
                    i += 2;
                    continue;
                }
                _ => {}
            }
        }
        let ch = raw[i..].chars().next().unwrap();
        if !in_drawing {
            out.push(ch);
        }
        i += ch.len_utf8();
    }
    (out, saw_drawing)
}

struct Event {
    start: i64,
    end: i64,
    raw: String,
    text: String,
    has_drawing: bool,
}

fn events(ass: &str) -> Vec<Event> {
    let loaded = load_ass(ass.as_bytes());
    let mut out = Vec::new();
    for line in loaded.document.lines() {
        if line.comment {
            continue;
        }
        let raw = String::from_utf8_lossy(&line.text).into_owned();
        let (mut text, has_drawing) = strip_tags_and_escapes(&raw);
        text = text.replace('\u{00A0}', " ");
        while text.ends_with(' ') || text.ends_with('\n') {
            text.pop();
        }
        out.push(Event {
            start: line.start.value.microseconds(),
            end: line.end.value.microseconds(),
            raw,
            text,
            has_drawing,
        });
    }
    out
}

// parity: Srv3Import.EveryFileMatchesYtSubConvertersReverseConversionByteForByte
#[test]
fn every_file_matches_yt_sub_converters_reverse_conversion_byte_for_byte() {
    let mut inputs = ytts(&export_dir().join("srv3/golden"));
    inputs.extend(ytts(&import_dir().join("inputs")));
    assert_eq!(inputs.len(), 35);
    for input in inputs {
        let name = input.file_name().unwrap().to_str().unwrap();
        let golden_name = input
            .with_extension("ass")
            .file_name()
            .unwrap()
            .to_str()
            .unwrap()
            .to_owned();
        let golden = fs::read_to_string(import_dir().join("golden").join(&golden_name)).unwrap();
        let actual = imported(&fs::read(&input).unwrap());
        assert_eq!(actual, golden, "mismatch on {name}");
    }
    assert!(is_srv3_extension("ytt"));
    assert!(is_srv3_extension("srv3"));
    assert!(!is_srv3_extension("ass"));
}

// parity: Srv3Import.FilesYtSubConverterRefusesAreRefusedWithItsReason
#[test]
fn files_yt_sub_converter_refuses_are_refused_with_its_reason() {
    let cases = [
        ("", "Root element is missing."),
        ("hello", "Data at the root level is invalid."),
        (
            r#"<timedtext><body><p t="0" d="1000">x</s></body></timedtext>"#,
            "The 'p' start tag does not match the end tag of 's'.",
        ),
        (
            r#" <?xml version="1.0"?><timedtext/>"#,
            "Unexpected XML declaration.",
        ),
        (
            r#"<timedtext><body><p t="0" d="1000" t="5">x</p></body></timedtext>"#,
            "'t' is a duplicate attribute name.",
        ),
        (
            r#"<timedtext><body><p t="0" d="1000">&e;</p></body></timedtext>"#,
            "Reference to undeclared entity 'e'.",
        ),
        (r#"<a:timedtext/>"#, "'a' is an undeclared prefix."),
        (
            r#"<timedtext><head><pen id="1" et="9"/></head></timedtext>"#,
            "Specified argument was out of the range of valid values.",
        ),
        (
            r#"<timedtext><head><wp ap="9"/></head></timedtext>"#,
            "Specified argument was out of the range of valid values.",
        ),
        (
            r#"<timedtext><head><pen of="5"/></head></timedtext>"#,
            "Specified argument was out of the range of valid values.",
        ),
        (
            r#"<timedtext><head><pen fc="red"/></head></timedtext>"#,
            "One of the identified items was in an invalid format.",
        ),
        (
            r#"<timedtext><head><pen id="-1"/></head></timedtext>"#,
            "Index was out of range.",
        ),
        (
            r#"<timedtext><head><pen id="1" rb="1"/></head><body><p t="0" d="1000"><s p="1">a</s></p></body></timedtext>"#,
            "Invalid ruby sequence",
        ),
        (
            r#"<!DOCTYPE timedtext><timedtext/>"#,
            "Document type declarations aren't supported.",
        ),
    ];
    for (ytt, reason) in cases {
        let result = imported(ytt.as_bytes());
        assert!(result.starts_with("refused: "), "{ytt} -> {result}");
        assert!(result.contains(reason), "{ytt} -> {result}");
    }
}

// parity: Srv3Import.EmptyBodyAndOtherNamespacesGiveAScriptWithoutLines
#[test]
fn empty_body_and_other_namespaces_give_a_script_without_lines() {
    for ytt in [
        r#"<timedtext format="3"/>"#,
        r#"<timedtext xmlns="urn:x"><body><p>x</p></body></timedtext>"#,
    ] {
        let ass = imported(ytt.as_bytes());
        assert!(ass.starts_with("\u{FEFF}[Script Info]\n"), "{ass}");
        assert!(
            ass.ends_with(
                "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n"
            ),
            "{ass}"
        );
    }
}

// parity: Srv3Import.ExportThenImportKeepsTheFixturesTextAndTiming
#[test]
fn export_then_import_keeps_the_fixtures_text_and_timing() {
    const ONE_FRAME: i64 = 40_000;
    for name in ["plain.ass", "karaoke.ass", "typesetting.ass"] {
        let path = export_dir().join(name);
        let back = events(&imported(&exported(&path)));
        assert!(!back.is_empty());
        let mut checked = 0usize;
        for original in events(&fs::read_to_string(&path).unwrap()) {
            if original.end <= original.start || original.text.is_empty() || original.has_drawing {
                continue;
            }
            let mut start = i64::MAX;
            let mut end = i64::MIN;
            for e in &back {
                if !e.text.contains(&original.text) {
                    continue;
                }
                start = start.min(e.start);
                end = end.max(e.end);
            }
            assert_ne!(start, i64::MAX, "{name}: missing '{}'", original.text);
            assert!((start - original.start).abs() <= ONE_FRAME);
            assert!((end - original.end).abs() <= ONE_FRAME);
            checked += 1;
        }
        assert!(checked >= 5);
    }
}

// parity: Srv3Import.ExportThenImportKeepsEmphasisAndColourOnYouTubeStyles
#[test]
fn export_then_import_keeps_emphasis_and_colour_on_you_tube_styles() {
    let ass = imported(&exported(&export_dir().join("plain.ass")));
    let back = events(&ass);
    let raw_of = |prefix: &str| {
        back.iter()
            .find(|e| e.text.starts_with(prefix))
            .map(|e| e.raw.as_str())
            .unwrap_or("")
    };
    assert!(raw_of("You're late").contains("{\\i1}again{\\i0}"));
    assert!(raw_of("Why does he").contains("\\i1"));
    assert!(raw_of("Hurry").contains("\\b1}Hurry"));
    assert!(raw_of("Chapter").contains("\\u1}Chapter"));
    assert!(raw_of("Wrong Right").contains("\\c&H00FFFF&}tomorrow"));

    let loaded = load_ass(ass.as_bytes());
    for line in loaded.document.lines() {
        assert!(line.style.starts_with(b"YT"));
    }
}

#[test]
fn deeply_nested_xml_is_rejected_without_stack_overflow() {
    let mut xml = String::with_capacity(300 * 7);
    for _ in 0..300 {
        xml.push_str("<a>");
    }
    for _ in 0..300 {
        xml.push_str("</a>");
    }
    let err = ass_from_srv3(xml.as_bytes()).unwrap_err();
    assert!(err.contains("nesting depth"), "unexpected error: {err}");
}
