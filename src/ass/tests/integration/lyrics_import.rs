use std::path::PathBuf;

use hikari_ass::Loaded;
use hikari_ass::lyrics_import::{
    ImportedLyrics, LyricsEncoding, LyricsFormat, LyricsOptions, LyricsProblem, LyricsProblemKind,
    MAX_LYRICS_FILE_SIZE, MAX_TTML_DEPTH, evident_lyrics_encoding, import_lrc, import_lyrics,
    import_ttml, is_lyrics_extension, lyrics_encrypted, lyrics_format_of, read_lyrics,
};
use hikari_subtitle::{Document, LineVisibility, SubtitleFormat};

use LyricsProblemKind as Kind;

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .join("tests/fixtures/lyrics")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("read {name}: {e}"))
}

#[derive(Debug, PartialEq, Eq)]
struct Row {
    start: i64,
    end: i64,
    actor: String,
    text: String,
}

fn row(start: i64, end: i64, actor: &str, text: &str) -> Row {
    Row {
        start,
        end,
        actor: actor.to_string(),
        text: text.to_string(),
    }
}

fn rows(loaded: &Loaded) -> Vec<Row> {
    let doc = Document::new(loaded.document.clone());
    doc.lines()
        .map(|line| Row {
            start: line.start.value.microseconds() / 1_000,
            end: line.end.value.microseconds() / 1_000,
            actor: String::from_utf8(line.actor.clone()).expect("utf-8 actor"),
            text: String::from_utf8(line.text.clone()).expect("utf-8 text"),
        })
        .collect()
}

fn script_info_str(loaded: &Loaded, key: &[u8]) -> Option<String> {
    let doc = Document::new(loaded.document.clone());
    doc.script_info(key)
        .map(|v| String::from_utf8(v.to_vec()).expect("utf-8 script info"))
}

fn expect_syllables_fill_the_lines(loaded: &Loaded) {
    let doc = Document::new(loaded.document.clone());
    for line in doc.lines() {
        let text = String::from_utf8(line.text.clone()).expect("utf-8 text");
        if !text.contains("{\\k") {
            continue;
        }
        let mut total: i64 = 0;
        let mut rest = text.as_str();
        while let Some(pos) = rest.find("{\\k") {
            let after = &rest[pos + 3..];
            if let Some(close) = after.find('}') {
                let digits = &after[..close];
                if !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit()) {
                    total += digits.parse::<i64>().expect("valid k duration");
                }
                rest = &after[close + 1..];
            } else {
                break;
            }
        }
        let expected_ms = (line.end.value.microseconds() - line.start.value.microseconds()) / 1_000;
        assert_eq!(total * 10, expected_ms, "{text}");
    }
}

fn problem_of(text: &[u8], extension: &str) -> LyricsProblem {
    import_lyrics(text, extension).expect_err("expected lyrics problem")
}

fn problem(kind: Kind, line: usize, excerpt: &str) -> LyricsProblem {
    LyricsProblem::new(kind, line, excerpt.as_bytes())
}

fn read_ok(data: &[u8], format: LyricsFormat, options: LyricsOptions) -> ImportedLyrics {
    read_lyrics(data, format, options).unwrap_or_else(|err| panic!("unexpected error: {err:?}"))
}

// parity: LyricsImport.Extensions
#[test]
fn extensions() {
    assert!(is_lyrics_extension("lrc"));
    assert!(is_lyrics_extension("ttml"));
    assert!(!is_lyrics_extension("ass"));
    assert!(!is_lyrics_extension("txt"));
}

// parity: LyricsImport.EnhancedLrcBecomesKaraokeLines
#[test]
fn enhanced_lrc_becomes_karaoke_lines() {
    let result = import_lrc(&fixture("enhanced.lrc")).expect("enhanced.lrc");
    assert_eq!(result.document.format, SubtitleFormat::Ass);
    assert_eq!(
        script_info_str(&result, b"Title").as_deref(),
        Some("Twinkle, Twinkle, Little Star")
    );
    let spaced = import_lrc(b"[ti:  My \t  Song ]\n[00:01.00]x\n").expect("spaced");
    assert_eq!(
        script_info_str(&spaced, b"Title").as_deref(),
        Some("My Song")
    );
    let kept = import_lrc(b"[ti:Song]\n[ti: ]\n[ti:\t]\n[00:01.00]x\n").expect("kept");
    assert_eq!(script_info_str(&kept, b"Title").as_deref(), Some("Song"));
    let later = import_lrc(b"[ti:]\n[ti:First]\n[ti:Second]\n[00:01.00]x\n").expect("later");
    assert_eq!(script_info_str(&later, b"Title").as_deref(), Some("Second"));
    let expected = vec![
        row(
            1000,
            4000,
            "",
            "{\\k20}{\\k70}Twinkle, {\\k70}twinkle, {\\k50}little {\\k90}star",
        ),
        row(
            4500,
            8000,
            "",
            "{\\k60}How {\\k30}I {\\k80}wonder {\\k40}what {\\k40}you {\\k100}are",
        ),
        row(
            8000,
            11200,
            "v1",
            "{\\k40}Up {\\k20}a{\\k40}bove {\\k30}the {\\k60}world {\\k50}so {\\k80}high",
        ),
        row(
            11500,
            15000,
            "v2",
            "{\\k40}Like {\\k20}a {\\k40}dia{\\k50}mond {\\k40}{\\k30}in {\\k30}the {\\k100}sky",
        ),
        row(17000, 20000, "v2", "Twinkle, twinkle, little star"),
        row(
            20000,
            27500,
            "v2",
            "{\\k60}How {\\k30}I {\\k80}wonder {\\k40}what {\\k40}you {\\k500}are",
        ),
    ];
    assert_eq!(rows(&result), expected);
    expect_syllables_fill_the_lines(&result);
}

// parity: LyricsImport.LineOnlyLrcBecomesPlainLines
#[test]
fn line_only_lrc_becomes_plain_lines() {
    let result = import_lrc(&fixture("line-only.lrc")).expect("line-only.lrc");
    assert_eq!(
        script_info_str(&result, b"Title").as_deref(),
        Some("Sakura")
    );
    let expected = vec![
        row(2000, 6000, "", "Sakura, sakura"),
        row(6000, 10000, "", "Noyama mo sato mo"),
        row(10000, 14000, "", "Miwatasu kagiri"),
        row(14000, 18000, "", "Kasumi ka kumo ka"),
        row(18000, 22000, "", "Asahi ni niou"),
        row(22000, 26000, "", "Noyama mo sato mo"),
        row(26000, 31000, "", "Sakura, sakura, hana zakari"),
    ];
    assert_eq!(rows(&result), expected);
}

// parity: LyricsImport.AmllTtmlBecomesKaraokeLines
#[test]
fn amll_ttml_becomes_karaoke_lines() {
    let result = import_ttml(&fixture("amll.ttml")).expect("amll.ttml");
    assert_eq!(
        script_info_str(&result, b"Title").as_deref(),
        Some("さくら さくら")
    );
    let untitled = import_ttml(
        br#"<tt xmlns:amll="http://www.example.com/ns/amll"><head><metadata><ttm:title> </ttm:title><amll:meta key="musicName" value="Song"/></metadata></head><body><p begin="1" end="2">x</p></body></tt>"#,
    )
    .expect("untitled");
    assert_eq!(
        script_info_str(&untitled, b"Title").as_deref(),
        Some("Song")
    );
    let named = import_ttml(
        b"<tt xmlns:amll=\"http://www.example.com/ns/amll\"><head><metadata><amll:meta key=\"musicName\" value=\"  My \t  Song \"/></metadata></head><body><p begin=\"1\" end=\"2\">x</p></body></tt>",
    )
    .expect("named");
    assert_eq!(
        script_info_str(&named, b"Title").as_deref(),
        Some("My Song")
    );
    let foreign = import_ttml(
        br#"<tt><head><metadata><f:title xmlns:f="urn:other">Wrong</f:title><f:x xmlns:f="urn:other"><ttm:title>Inside</ttm:title></f:x><ttm:title>Right</ttm:title><f:agent xmlns:f="urn:other" xml:id="v1"><ttm:name>Wrong</ttm:name></f:agent></metadata></head><body><p begin="1" end="2" ttm:agent="v1">x</p></body></tt>"#,
    )
    .expect("foreign");
    assert_eq!(
        script_info_str(&foreign, b"Title").as_deref(),
        Some("Right")
    );
    assert_eq!(rows(&foreign), vec![row(1000, 2000, "v1", "x")]);
    let xml_wrapped = import_ttml(
        br#"<tt><head><metadata><xml:x><ttm:title>Wrong</ttm:title></xml:x><ttm:title>Right</ttm:title></metadata></head><body><p begin="1" end="2">x</p></body></tt>"#,
    )
    .expect("xml_wrapped");
    assert_eq!(
        script_info_str(&xml_wrapped, b"Title").as_deref(),
        Some("Right")
    );
    let inside = import_ttml(
        br#"<tt><head><metadata><ttm:title>Right<f:x xmlns:f="urn:other">Wrong</f:x></ttm:title><ttm:agent xml:id="v1"><ttm:name>Lead<f:x xmlns:f="urn:other">Wrong</f:x></ttm:name></ttm:agent></metadata></head><body><p begin="1" end="2" ttm:agent="v1">x</p></body></tt>"#,
    )
    .expect("inside");
    assert_eq!(script_info_str(&inside, b"Title").as_deref(), Some("Right"));
    assert_eq!(rows(&inside), vec![row(1000, 2000, "Lead", "x")]);

    let expected = vec![
        row(
            1000,
            4000,
            "v1",
            "{\\k50}さ{\\k50}く{\\k60}ら {\\k30}{\\k40}さ{\\k30}く{\\k40}ら",
        ),
        row(
            4000,
            8000,
            "v1",
            "{\\k40}や{\\k40}よ{\\k50}い{\\k30}の {\\k10}{\\k35}そ{\\k55}ら{\\k90}は{\\k50}",
        ),
        row(6800, 7900, "v1", "{\\k50}(はな {\\k60}ざかり)"),
        row(9000, 12000, "v2", "Hana zakari"),
    ];
    assert_eq!(rows(&result), expected);
    expect_syllables_fill_the_lines(&result);
}

// parity: LyricsImport.AppleTtmlBecomesKaraokeLines
#[test]
fn apple_ttml_becomes_karaoke_lines() {
    let result = import_ttml(&fixture("apple.ttml")).expect("apple.ttml");
    assert_eq!(
        script_info_str(&result, b"Title").as_deref(),
        Some("Twinkle, Twinkle, Little Star")
    );
    let expected = vec![
        row(
            1200,
            4600,
            "Jane Taylor",
            "{\\k55}When {\\k25}the {\\k60}blazing {\\k50}sun {\\k30}is {\\k120}gone",
        ),
        row(
            5000,
            9500,
            "Jane Taylor",
            "{\\k50}When {\\k40}he {\\k110}nothing {\\k60}shines {\\k50}up{\\k140}on",
        ),
    ];
    assert_eq!(rows(&result), expected);
    expect_syllables_fill_the_lines(&result);
}

// parity: LyricsImport.LineOnlyTtmlBecomesPlainLines
#[test]
fn line_only_ttml_becomes_plain_lines() {
    let result = import_ttml(&fixture("line-only.ttml")).expect("line-only.ttml");
    assert_eq!(
        script_info_str(&result, b"Title").as_deref(),
        Some("HikariSub Ass File")
    );
    let expected = vec![
        row(2000, 6000, "", "Sakura, sakura"),
        row(6000, 10000, "", "Noyama mo sato mo\\Nmiwatasu kagiri"),
        row(10000, 14000, "", "Kasumi ka kumo ka & asahi ni niou"),
    ];
    assert_eq!(rows(&result), expected);
}

// parity: LyricsImport.MalformedFixtureNamesItsLine
#[test]
fn malformed_fixture_names_its_line() {
    assert_eq!(
        import_lrc(&fixture("malformed.lrc")).unwrap_err(),
        problem(Kind::TimeGoesBack, 3, "<00:04.20>")
    );
}

// parity: LyricsImport.MalformedLrcNamesTheLineAtFault
#[test]
fn malformed_lrc_names_the_line_at_fault() {
    assert_eq!(
        problem_of(b"[00:01.00]ok\n[00:0x.00]bad\n", "lrc"),
        problem(Kind::UnreadableTime, 2, "[00:0x.00]")
    );
    assert_eq!(
        problem_of(b"[00:01.00]<00:0x.00>bad", "lrc"),
        problem(Kind::UnreadableTime, 1, "<00:0x.00>")
    );
    assert_eq!(
        problem_of(b"[00:01.00]open <00:02.00", "lrc"),
        problem(Kind::UnreadableTime, 1, "<00:02.00")
    );
    assert_eq!(
        problem_of(b"[00:01.00]ok\r\n\r\nno time here\r\n", "lrc"),
        problem(Kind::MissingTime, 3, "no time here")
    );
    assert_eq!(
        problem_of(b"[00:01.00]ok\n[Chorus]\n", "lrc"),
        problem(Kind::MissingTime, 2, "[Chorus]")
    );
    assert_eq!(
        problem_of(b"[00:01.00][00:05.00]<00:01.00>a <00:02.00>b", "lrc"),
        problem(
            Kind::RepeatedWordLine,
            1,
            "[00:01.00][00:05.00]<00:01.00>a <00:02.00>b"
        )
    );
    assert_eq!(
        problem_of(b"[00:01.00]ok\n[00:02.00]ok\n[00:03.00]\xff\n", "lrc"),
        problem(Kind::NotUtf8, 3, "")
    );
    assert_eq!(
        problem_of(b"[00:05.00]lead <00:04.00>word", "lrc"),
        problem(Kind::TimeGoesBack, 1, "<00:04.00>")
    );
    assert_eq!(
        problem_of(b"[6000:00.01]x", "lrc"),
        problem(Kind::UnreadableTime, 1, "[6000:00.01]")
    );
    assert_eq!(
        problem_of(b"[00:01.00]<999999999:00.00>x", "lrc"),
        problem(Kind::UnreadableTime, 1, "<999999999:00.00>")
    );
    assert_eq!(
        problem_of(b"[offset:100oops]\n[00:01.00]x", "lrc"),
        problem(Kind::UnreadableTime, 1, "[offset:100oops]")
    );
    assert_eq!(
        problem_of(b"[offset:+]\n[00:01.00]x", "lrc"),
        problem(Kind::UnreadableTime, 1, "[offset:+]")
    );
    assert_eq!(
        problem_of(b"[offset: - ]\n[00:01.00]x", "lrc"),
        problem(Kind::UnreadableTime, 1, "[offset: - ]")
    );
    assert!(import_lrc(b"[offset:]\n[offset: ]\n[00:01.00]x").is_ok());
    assert_eq!(
        problem_of(b"[offset:1234567890]\n[00:01.00]x", "lrc"),
        problem(Kind::UnreadableTime, 1, "[offset:1234567890]")
    );
    assert_eq!(
        problem_of(b"[offset:-360000001]\n[00:01.00]x", "lrc"),
        problem(Kind::UnreadableTime, 1, "[offset:-360000001]")
    );
    assert_eq!(
        problem_of(b"[ti:Only tags]\n[ar:Nobody]\n", "lrc"),
        problem(Kind::NoLyrics, 0, "")
    );
    assert_eq!(problem_of(b"", "lrc"), problem(Kind::NoLyrics, 0, ""));
}

// parity: LyricsImport.MalformedTtmlNamesTheLineAtFault
#[test]
fn malformed_ttml_names_the_line_at_fault() {
    let head = "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n<body>\n";
    let with_head = |s: &str| format!("{head}{s}").into_bytes();

    assert_eq!(
        problem_of(
            &with_head("<p begin=\"1\" end=\"2\">x</span>\n</body></tt>"),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 3, "</span>")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"1\" end=\"2\">x &nbsp; y</p>\n</body></tt>"),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 3, "x &nbsp; y</p>")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"1\" end=\"2\">ok\nnot &nbsp; y</p>\n</body></tt>"),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 4, "not &nbsp; y</p>")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"1\" end=\"2\" x:a=\"ok\nnot &nbsp;\">x</p>\n</body></tt>"),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 4, "not &nbsp;\">")
    );
    assert_eq!(
        problem_of(&with_head("<!-- open\n</body></tt>"), "ttml"),
        problem(Kind::NotWellFormed, 3, "<!-- open")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"1\" end=2>x</p>\n</body></tt>"),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 3, "end=2>")
    );
    assert_eq!(
        problem_of(&with_head("<p begin=\"1\" end=\"2\">x</p>\n"), "ttml"),
        problem(Kind::NotWellFormed, 4, "")
    );
    assert_eq!(
        problem_of(b"<html>\n<body/></html>", "ttml"),
        problem(Kind::NotTtml, 1, "<html>")
    );
    assert_eq!(
        problem_of(
            b"<x:tt xmlns:x=\"urn:other\"><x:body><x:p begin=\"1\" end=\"2\">x</x:p></x:body></x:tt>",
            "ttml"
        ),
        problem(Kind::NotTtml, 1, "<x:tt>")
    );
    assert_eq!(
        problem_of(
            b"<tt xmlns=\"urn:other\"><body><p begin=\"1\" end=\"2\">x</p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NotTtml
    );
    assert!(
        import_ttml(
            b"<t:tt xmlns:t=\"http://www.w3.org/ns/ttml\"><t:body><t:p begin=\"1\" end=\"2\">x</t:p></t:body></t:tt>"
        )
        .is_ok()
    );
    assert_eq!(
        problem_of(
            b"<tt xmlns:x=\"urn:other\"><x:body><p begin=\"1\" end=\"2\">x</p></x:body></tt>",
            "ttml"
        )
        .kind,
        Kind::NoLyrics
    );
    assert_eq!(
        problem_of(
            b"<tt xmlns:x=\"urn:other\"><body><x:p begin=\"1\" end=\"2\">x</x:p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NoLyrics
    );
    assert_eq!(
        problem_of(
            &with_head(
                "<p>\n<span begin=\"00:01:02:03\" end=\"00:01:03.000\">x</span></p></body></tt>"
            ),
            "ttml"
        ),
        problem(Kind::UnreadableTime, 4, "00:01:02:03")
    );
    assert_eq!(
        problem_of(
            &with_head("<p>\n<span begin=\"2.0\" end=\"1.5\">x</span></p></body></tt>"),
            "ttml"
        ),
        problem(Kind::EndBeforeBegin, 4, "1.5")
    );
    assert_eq!(
        problem_of(
            &with_head(
                "<p><span begin=\"2\" end=\"3\">a</span>\n<span begin=\"1\" end=\"2\">b</span></p></body></tt>"
            ),
            "ttml"
        ),
        problem(Kind::TimeGoesBack, 4, "1")
    );
    assert_eq!(
        problem_of(
            &with_head("<p\nbegin=\"bad\" end=\"2\">x</p></body></tt>"),
            "ttml"
        ),
        problem(Kind::UnreadableTime, 4, "bad")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"99:59:59\"\ndur=\"10\">x</p></body></tt>"),
            "ttml"
        ),
        problem(Kind::UnreadableTime, 4, "10")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"2\"\nend=\"1\">x</p></body></tt>"),
            "ttml"
        ),
        problem(Kind::EndBeforeBegin, 4, "1")
    );
    assert_eq!(
        problem_of(
            &with_head("<div end=\"1\"><p\nbegin=\"2\">x</p></div></body></tt>"),
            "ttml"
        ),
        problem(Kind::OutsideParent, 4, "2")
    );
    assert_eq!(
        problem_of(
            &with_head(
                "<p><span begin=\"2\" end=\"3\">a</span><span\nbegin=\"1\" end=\"2\">b</span></p></body></tt>"
            ),
            "ttml"
        ),
        problem(Kind::TimeGoesBack, 4, "1")
    );
    assert_eq!(
        problem_of(&with_head("<p>no time</p></body></tt>"), "ttml"),
        problem(Kind::MissingTime, 3, "no time")
    );
    assert_eq!(
        problem_of(
            &with_head("<p begin=\"1\"><span begin=\"1\">a</span></p></body></tt>"),
            "ttml"
        ),
        problem(Kind::MissingTime, 3, "a")
    );
    let mut bad_utf8 = head.as_bytes().to_vec();
    bad_utf8.extend_from_slice(b"<p begin=\"1\" end=\"2\">\xc3\x28</p></body></tt>");
    assert_eq!(problem_of(&bad_utf8, "ttml"), problem(Kind::NotUtf8, 3, ""));
    assert_eq!(
        problem_of(&with_head("</body></tt>"), "ttml"),
        problem(Kind::NoLyrics, 0, "")
    );
}

// parity: LyricsImport.TtmlMustBeWellFormedXml
#[test]
fn ttml_must_be_well_formed_xml() {
    let head = "<tt xmlns=\"http://www.w3.org/ns/ttml\">\n<body>\n";
    let tail = "</p>\n</body></tt>";
    let wrap = |mid: &str| format!("{head}{mid}{tail}").into_bytes();

    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\" begin=\"3\">x"), "ttml"),
        problem(
            Kind::NotWellFormed,
            3,
            "<p begin=\"1\" end=\"2\" begin=\"3\">"
        )
    );
    assert!(import_ttml(&wrap("<p begin=\"1\" ttm:a=\"1\" end=\"2\" xml:a=\"1\">x")).is_ok());
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\"end=\"2\">x"), "ttml"),
        problem(Kind::NotWellFormed, 3, "end=\"2\">")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\">a ]]> b"), "ttml"),
        problem(Kind::NotWellFormed, 3, "]]>")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\"><1x/>"), "ttml"),
        problem(Kind::NotWellFormed, 3, "<1x/>")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" -end=\"2\">x"), "ttml"),
        problem(Kind::NotWellFormed, 3, "-end=\"2\">")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\"><$>x</$>"), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\"><a$>x</a$>"), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\" $a=\"1\">x"), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(
            b"<:tt><:body><:p begin=\"1\" end=\"2\">x</:p></:body></:tt>",
            "ttml"
        ),
        problem(Kind::NotWellFormed, 1, "<:tt>")
    );
    for bad in [
        "<a:/>",
        "<a:b:c/>",
        "<p:/>",
        "<x/ :a=\"1\">",
        "<a:1/>",
        "<a:-b/>",
        "<a:.b/>",
        "<a:\u{00B7}b/>",
    ] {
        assert_eq!(
            problem_of(&wrap(&format!("<p begin=\"1\" end=\"2\">{bad}x")), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    for bad in [
        " :a=\"1\"",
        " a:=\"1\"",
        " a:b:c=\"1\"",
        " xmlns:a=\"urn:x\" a:1=\"x\"",
        " xmlns:a=\"urn:x\" a:-x=\"x\"",
    ] {
        assert_eq!(
            problem_of(&wrap(&format!("<p begin=\"1\" end=\"2\"{bad}>x")), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert!(
        import_ttml(&wrap(
            "<p begin=\"1\" end=\"2\" xmlns:x=\"urn:x\" x:l\u{00E9}-g\u{00B7}.1=\"1\"><\u{65E5}\u{672C}/>x"
        ))
        .is_ok()
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\">x &#xFFFE; y"), "ttml"),
        problem(Kind::NotWellFormed, 3, "x &#xFFFE; y</p>")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\">x &#1; y"), "ttml"),
        problem(Kind::NotWellFormed, 3, "x &#1; y</p>")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\">x \x01 y"), "ttml"),
        problem(Kind::NotWellFormed, 3, "U+0001")
    );
    let mut ffff = head.as_bytes().to_vec();
    ffff.extend_from_slice(b"<p begin=\"1\" end=\"2\">x \xEF\xBF\xBF y");
    ffff.extend_from_slice(tail.as_bytes());
    assert_eq!(
        problem_of(&ffff, "ttml"),
        problem(Kind::NotWellFormed, 3, "U+FFFF")
    );
    assert!(import_ttml(&wrap("<p begin=\"1\" end=\"2\">x&#9;y\ty")).is_ok());
    assert_eq!(
        rows(
            &import_ttml(&wrap(
                "<p begin=\"1\" end=\"2\" xml:id=\"&#x0000000041;\">&#00000000065;&#x000000042;"
            ))
            .unwrap()
        ),
        vec![row(1000, 2000, "", "AB")]
    );
    assert!(
        import_ttml(
            format!(
                "<!DOCTYPE tt [<!ENTITY e '&#0000000065;'>]>{head}<p begin=\"1\" end=\"2\">x{tail}"
            )
            .as_bytes()
        )
        .is_ok()
    );
    for bad in [
        "&#x110000;",
        "&#x0000000110000;",
        "&#99999999999999999999;",
        "&#x;",
        "&#;",
    ] {
        assert_eq!(
            problem_of(&wrap(&format!("<p begin=\"1\" end=\"2\">{bad}")), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert_eq!(
        problem_of(
            &wrap("<p begin=\"1\" end=\"2\">a<!-- bad -- comment -->b"),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 3, "<!-- bad -- comment -->")
    );
    assert_eq!(
        problem_of(&wrap("<p begin=\"1\" end=\"2\">a<!-- x --->b"), "ttml"),
        problem(Kind::NotWellFormed, 3, "<!-- x --->")
    );
    assert_eq!(
        problem_of(
            format!("<!-- a -- b -->\n{head}<p begin=\"1\" end=\"2\">a{tail}").as_bytes(),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 1, "<!-- a -- b -->")
    );
    assert!(import_ttml(&wrap("<p begin=\"1\" end=\"2\">a<!-- fine - here -->b")).is_ok());
}

// parity: LyricsImport.TtmlNestedTooDeepIsRefused
#[test]
fn ttml_nested_too_deep_is_refused() {
    let nested = |divs: usize| -> Vec<u8> {
        let mut s = String::from("<tt>\n<body>\n");
        for _ in 0..divs {
            s.push_str("<div>");
        }
        s.push_str("<p begin=\"1\" end=\"2\">x</p>");
        for _ in 0..divs {
            s.push_str("</div>");
        }
        s.push_str("</body></tt>");
        s.into_bytes()
    };
    assert!(import_ttml(&nested(MAX_TTML_DEPTH - 3)).is_ok());
    assert_eq!(
        problem_of(&nested(MAX_TTML_DEPTH - 2), "ttml"),
        problem(Kind::TooDeep, 3, "<p begin=\"1\" end=\"2\">")
    );
    assert_eq!(
        problem_of(&nested(50_000), "ttml"),
        problem(Kind::TooDeep, 3, "<div>")
    );
}

// parity: LyricsImport.TtmlWhitespaceAndBreaksAcrossElements
#[test]
fn ttml_whitespace_and_breaks_across_elements() {
    let plain =
        import_ttml(b"<tt><body><p begin=\"1\" end=\"2\">a <span> b </span> c</p></body></tt>")
            .expect("plain");
    assert_eq!(rows(&plain), vec![row(1000, 2000, "", "a b c")]);
    let words = import_ttml(
        b"<tt><body><p begin=\"1\" end=\"3\"><span begin=\"1\" end=\"2\">a<br/>b</span> <span begin=\"2\" end=\"3\">c <span>d</span></span></p></body></tt>",
    )
    .expect("words");
    assert_eq!(
        rows(&words),
        vec![row(1000, 3000, "", "{\\k100}a\\Nb {\\k100}c d")]
    );
}

// parity: LyricsImport.RepeatedTextCannotOutgrowTheFile
#[test]
fn repeated_text_cannot_outgrow_the_file() {
    let mut lrc = "[00:01.00]".repeat(3_000);
    lrc.push_str(&"x".repeat(2_000));
    lrc.push('\n');
    assert_eq!(
        problem_of(lrc.as_bytes(), "lrc"),
        problem(Kind::TooLarge, 1, "")
    );
    let mut ttml = format!(
        "<tt><head><ttm:agent xml:id=\"a\"><ttm:name>{}</ttm:name></ttm:agent></head><body>\n",
        "n".repeat(100_000)
    );
    for _ in 0..2_000 {
        ttml.push_str("<p ttm:agent=\"a\" begin=\"1\" end=\"2\">x</p>\n");
    }
    ttml.push_str("</body></tt>");
    assert_eq!(problem_of(ttml.as_bytes(), "ttml").kind, Kind::TooLarge);
    let voices = import_lrc(b"[00:01.00]v123456789:a\n[00:02.00]v1234567890:b\n").expect("voices");
    assert_eq!(
        rows(&voices),
        vec![
            row(1000, 2000, "v123456789", "a"),
            row(2000, 7000, "v123456789", "v1234567890:b")
        ]
    );
    assert!(import_lrc(b"[00:01.00][00:05.00][00:09.00]chorus\n[00:03.00]verse\n").is_ok());
}

// parity: LyricsImport.FilesAndXmlTreesHaveALimit
#[test]
fn files_and_xml_trees_have_a_limit() {
    let big = format!("[00:01.00]{}", "x".repeat(MAX_LYRICS_FILE_SIZE));
    assert_eq!(
        problem_of(big.as_bytes(), "lrc"),
        problem(Kind::TooLarge, 0, "")
    );
    let big_ttml = format!("<tt>{}</tt>", " ".repeat(MAX_LYRICS_FILE_SIZE));
    assert_eq!(
        problem_of(big_ttml.as_bytes(), "ttml"),
        problem(Kind::TooLarge, 0, "")
    );
    let mut dense = String::from("<tt><body>\n<p begin=\"1\" end=\"2\">");
    for _ in 0..100_000 {
        dense.push_str("a<x/>");
    }
    dense.push_str("</p></body></tt>");
    assert_eq!(
        problem_of(dense.as_bytes(), "ttml"),
        problem(Kind::TooLarge, 2, "")
    );
    assert!(import_lrc("[0:0]x\n".repeat(10_000).as_bytes()).is_ok());
    assert_eq!(
        problem_of("[0:0]x\n".repeat(10_001).as_bytes(), "lrc"),
        problem(Kind::TooLarge, 10_001, "")
    );
    assert_eq!(
        problem_of("[0:0]x\n".repeat(149_796).as_bytes(), "lrc"),
        problem(Kind::TooLarge, 10_001, "")
    );
    assert_eq!(
        problem_of(
            format!("[0:0]x\n{}", "[0:0]\n".repeat(10_000)).as_bytes(),
            "lrc"
        ),
        problem(Kind::TooLarge, 10_001, "")
    );
    assert_eq!(
        problem_of(
            format!("[0:0][0:1]x\n{}", "<0:0>x\n".repeat(9_999)).as_bytes(),
            "lrc"
        ),
        problem(Kind::TooLarge, 10_000, "")
    );
    let p = "<p begin=\"1\" end=\"2\">x</p>";
    assert!(import_ttml(format!("<tt><body>{}</body></tt>", p.repeat(10_000)).as_bytes()).is_ok());
    assert_eq!(
        problem_of(
            format!("<tt><body>{}</body></tt>", p.repeat(10_001)).as_bytes(),
            "ttml"
        )
        .kind,
        Kind::TooLarge
    );
}

// parity: LyricsImport.TtmlHeadNamesShareTheBudget
#[test]
fn ttml_head_names_share_the_budget() {
    let mut head = String::new();
    for i in 0..30 {
        head.push_str(&format!("<agent xml:id=\"a{i}\"><name>"));
    }
    head.push_str(&"n".repeat(200_000));
    for _ in 0..30 {
        head.push_str("</name></agent>");
    }
    assert_eq!(
        problem_of(
            format!("<tt><head>{head}</head><body><p begin=\"1\" end=\"2\">x</p></body></tt>")
                .as_bytes(),
            "ttml"
        )
        .kind,
        Kind::TooLarge
    );
    let braces = format!(
        "<!DOCTYPE tt [<!ENTITY a0 '{}'><!ENTITY a1 '&a0;&a0;&a0;&a0;&a0;&a0;&a0;&a0;&a0;&a0;'><!ENTITY a2 '&a1;&a1;&a1;&a1;&a1;&a1;&a1;&a1;&a1;&a1;'>]>",
        "{".repeat(1_000)
    );
    assert_eq!(
        problem_of(
            format!("{braces}<tt><body><p begin=\"1\" end=\"2\">&a2;&a2;</p></body></tt>")
                .as_bytes(),
            "ttml"
        )
        .kind,
        Kind::TooLarge
    );
    assert_eq!(
        problem_of(
            format!("{braces}<tt><body><p begin=\"1\" end=\"3\"><span begin=\"1\" end=\"2\">&a2;&a2;</span></p></body></tt>")
                .as_bytes(),
            "ttml"
        )
        .kind,
        Kind::TooLarge
    );
    let refs = "&e;".repeat(40);
    let named = format!(
        "<!DOCTYPE tt [<!ENTITY e '{}'>]><tt xmlns:amll=\"http://www.example.com/ns/amll\"><head><metadata><amll:meta key=\"musicName\" value=\"{refs}\"/></metadata></head><body><p begin=\"1\" end=\"2\">",
        "n".repeat(20_000)
    );
    assert_eq!(
        problem_of(
            format!("{named}&e;&e;&e;</p></body></tt>").as_bytes(),
            "ttml"
        )
        .kind,
        Kind::TooLarge
    );
    let titled = import_ttml(format!("{named}x</p></body></tt>").as_bytes()).expect("titled");
    assert_eq!(script_info_str(&titled, b"Title").unwrap().len(), 800_000);
    let one = import_ttml(
        format!(
            "<tt><head><ttm:agent xml:id=\"v1\"><ttm:name>{}</ttm:name></ttm:agent></head><body><p begin=\"1\" end=\"2\" ttm:agent=\"v1\">x</p></body></tt>",
            "n".repeat(200_000)
        )
        .as_bytes(),
    )
    .expect("one");
    assert_eq!(rows(&one)[0].actor.len(), 200_000);
}

// parity: LyricsImport.TtmlTimesPast100HoursAreRefused
#[test]
fn ttml_times_past_100_hours_are_refused() {
    let head = "<tt><body>\n";
    assert_eq!(
        problem_of(
            format!("{head}<p begin=\"101h\" end=\"102h\">x</p></body></tt>").as_bytes(),
            "ttml"
        ),
        problem(Kind::UnreadableTime, 2, "101h")
    );
    assert_eq!(
        problem_of(
            format!("{head}<p begin=\"1\" end=\"999999999999999\">x</p></body></tt>").as_bytes(),
            "ttml"
        ),
        problem(Kind::UnreadableTime, 2, "999999999999999")
    );
    assert!(
        import_ttml(format!("{head}<p begin=\"99h\" end=\"100h\">x</p></body></tt>").as_bytes())
            .is_ok()
    );
    let padded = import_ttml(
        b"<tt><body><p begin=\"000000000000000000001s\" end=\"00:00:0000000000000000000002.5000000000000000000\">x</p></body></tt>",
    )
    .expect("padded");
    assert_eq!(rows(&padded), vec![row(1000, 2500, "", "x")]);
    let huge = "9".repeat(400);
    assert_eq!(
        problem_of(
            format!("{head}<p begin=\"1\" end=\"{huge}s\">x</p></body></tt>").as_bytes(),
            "ttml"
        )
        .kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(
            format!("{head}<p begin=\"99h\" dur=\"2h\">x</p></body></tt>").as_bytes(),
            "ttml"
        ),
        problem(Kind::UnreadableTime, 2, "2h")
    );
    let last = import_lrc(b"[99:59:59.99]x\n").expect("last");
    assert_eq!(rows(&last), vec![row(359_999_990, 360_000_000, "", "x")]);
    let shifted = import_lrc(b"[offset:-99999999]\n[99:00:00.00]x\n").expect("shifted");
    assert_eq!(rows(&shifted)[0].start, 360_000_000);
    let lrc_padded = import_lrc(
        b"[offset:+0000000000000500]\n[0000000001:00.00]a <0000000001:000000000001.5>b\n",
    )
    .expect("lrc padded");
    assert_eq!(
        rows(&lrc_padded),
        vec![row(59_500, 66_000, "", "{\\k150}a {\\k500}b")]
    );
    assert_eq!(
        problem_of(format!("[{huge}:00.00]x\n").as_bytes(), "lrc").kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(format!("[00:{huge}.00]x\n").as_bytes(), "lrc").kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(format!("[offset:-{huge}]\n[00:01.00]x\n").as_bytes(), "lrc").kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(b"[00:0000000060.00]x\n", "lrc").kind,
        Kind::UnreadableTime
    );
}

// parity: LyricsImport.LyricsTextStaysLiteral
#[test]
fn lyrics_text_stays_literal() {
    let wj = "\u{2060}";
    let lrc = import_lrc(b"[00:01.00]<00:01.00>{a}\\N <00:02.00>b\\\n[00:03.00]{\\i1}x\\n\\h\n")
        .expect("lrc");
    assert_eq!(
        rows(&lrc),
        vec![
            row(
                1000,
                3000,
                "",
                &format!("{{\\k100}}\u{FF5B}a\u{FF5D}\\{wj}N {{\\k100}}b\\{wj}")
            ),
            row(
                3000,
                8000,
                "",
                &format!("\u{FF5B}\\i1\u{FF5D}x\\{wj}n\\{wj}h")
            ),
        ]
    );
    let ttml = import_ttml(
        b"<tt><body><p begin=\"1\" end=\"3\"><span begin=\"1\" end=\"2\">{x}</span> <span begin=\"2\" end=\"3\">a\\h</span><br/>c\\</p></body></tt>",
    )
    .expect("ttml");
    assert_eq!(
        rows(&ttml),
        vec![row(
            1000,
            3000,
            "",
            &format!("{{\\k100}}\u{FF5B}x\u{FF5D} {{\\k100}}a\\{wj}h\\Nc\\{wj}")
        )]
    );
}

// parity: LyricsImport.TtmlTimesAndWordEnds
#[test]
fn ttml_times_and_word_ends() {
    let result = import_ttml(
        b"<tt><body><p begin=\"1500ms\" dur=\"2s\"><span begin=\"1.5s\">a</span> <span begin=\"0.04m\" dur=\"0.5s\">b</span></p></body></tt>",
    )
    .expect("ttml");
    assert_eq!(
        rows(&result),
        vec![row(1500, 3500, "", "{\\k90}a {\\k50}b{\\k60}")]
    );
    let p = "<tt><body><p begin=\"";
    for bad in ["1.", "1.s", ".5s", "1:02.", "0:.5", "."] {
        assert_eq!(
            problem_of(
                format!("{p}{bad}\" end=\"9\">x</p></body></tt>").as_bytes(),
                "ttml"
            ),
            problem(Kind::UnreadableTime, 1, bad),
            "{bad}"
        );
    }
    assert!(import_ttml(format!("{p}0.5s\" dur=\"1.0\">x</p></body></tt>").as_bytes()).is_ok());
}

// parity: LyricsImport.ClockMinutesAndSecondsStayUnder60
#[test]
fn clock_minutes_and_seconds_stay_under_60() {
    assert_eq!(problem_of(b"[00:99.00]x", "lrc").kind, Kind::UnreadableTime);
    assert_eq!(
        problem_of(b"[1:60:00.00]x", "lrc").kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(b"[00:01.00]<00:61.00>x", "lrc").kind,
        Kind::UnreadableTime
    );
    assert!(import_lrc(b"[75:02.00]x\n[1:02:03.50]y\n[1:02:04.123]z").is_ok());
    assert_eq!(
        problem_of(b"[00:01.1234]x", "lrc").kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(b"[00:01:1234]x", "lrc").kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(b"[00:01.00]<00:01.5000>x", "lrc").kind,
        Kind::UnreadableTime
    );
    let ttml = "<tt><body><p begin=\"";
    assert_eq!(
        problem_of(
            format!("{ttml}0:99\" end=\"1:40\">x</p></body></tt>").as_bytes(),
            "ttml"
        )
        .kind,
        Kind::UnreadableTime
    );
    assert_eq!(
        problem_of(
            format!("{ttml}1:60:00\" end=\"2:00:00\">x</p></body></tt>").as_bytes(),
            "ttml"
        )
        .kind,
        Kind::UnreadableTime
    );
    assert!(
        import_ttml(format!("{ttml}1:59.5\" end=\"1:02:03.5\">x</p></body></tt>").as_bytes())
            .is_ok()
    );
}

// parity: LyricsImport.LinesEndAtLfCrlfOrALoneCr
#[test]
fn lines_end_at_lf_crlf_or_a_lone_cr() {
    let lrc = import_lrc(b"[00:01.00]a\r[00:02.00]b\r\n[00:03.00]c\n").expect("lrc");
    assert_eq!(rows(&lrc).len(), 3);
    assert_eq!(problem_of(b"[00:01.00]a\r[00:0x.00]b", "lrc").line, 2);
    assert_eq!(
        problem_of(
            b"<tt>\r<body>\r<p begin=\"x\" end=\"2\">a</p></body></tt>",
            "ttml"
        ),
        problem(Kind::UnreadableTime, 3, "x")
    );
    assert_eq!(
        problem_of(
            b"<tt>\r\n<body>\r\n<p begin=\"1\" end=\"2\"><$>a</p></body></tt>",
            "ttml"
        )
        .line,
        3
    );
    assert_eq!(
        problem_of(
            b"<tt>\r<body>\r<p begin=\"1\" end=\"2\">\x01</p></body></tt>",
            "ttml"
        ),
        problem(Kind::NotWellFormed, 3, "U+0001")
    );
}

// parity: LyricsImport.TtmlPrologIsChecked
#[test]
fn ttml_prolog_is_checked() {
    let root = "<tt><body><p begin=\"1\" end=\"2\">x</p></body></tt>";
    let imports = |prolog: &str| import_ttml(format!("{prolog}{root}").as_bytes()).is_ok();

    assert!(imports(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<!DOCTYPE tt>\n"
    ));
    assert!(imports(
        "\u{FEFF}<?xml version=\"1.0\"?><!-- c --><?app data?><!DOCTYPE tt [<!ENTITY a \"]>\"><!-- ]> -->]>"
    ));
    assert_eq!(
        problem_of(
            format!("<!DOCTYPE tt [<!ENTITY a \"]>{root}").as_bytes(),
            "ttml"
        )
        .kind,
        Kind::NotWellFormed
    );
    assert!(imports("<!DOCTYPE tt [ ] >"));
    assert!(imports(
        "<?xml version='1.1' encoding=\"utf-8\" standalone='no' ?>"
    ));
    assert!(imports("<?xml version=\"1.0\" encoding=\"Utf-8\"?>"));
    for other in ["UTF-16", "ISO-8859-1", "Shift_JIS", "utf8"] {
        assert_eq!(
            problem_of(
                format!("<?xml version=\"1.0\" encoding=\"{other}\"?>{root}").as_bytes(),
                "ttml"
            ),
            problem(Kind::NotUtf8, 1, ""),
            "{other}"
        );
    }
    assert_eq!(
        problem_of(
            b"<?xml version=\"1.1\"?><tt><body><p begin=\"1\" end=\"2\">&#1;</p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NotWellFormed
    );
    for bad in [
        "<?xml?>",
        "<?xml garbage?>",
        "<?xml version=\"2.0\"?>",
        "<?xml version=\"1.\"?>",
        "<?xml encoding=\"UTF-8\" version=\"1.0\"?>",
        "<?xml version=\"1.0\" standalone=\"maybe\"?>",
        "<?xml version=\"1.0\" encoding=\"8bit\"?>",
        "<?xml version=\"1.0\"encoding=\"UTF-8\"?>",
        "<?xml version=\"1.0\" extra=\"x\"?>",
        "<?xml version=\"1.0\"",
    ] {
        assert_eq!(
            problem_of(format!("{bad}{root}").as_bytes(), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert!(imports("<!DOCTYPE tt SYSTEM \"ttml.dtd\">"));
    assert!(imports(
        "<!DOCTYPE tt PUBLIC '-//W3C//DTD TTML//EN' 'ttml.dtd' [ ]>"
    ));
    assert!(imports("<!DOCTYPE tt[]>"));
    for bad in [
        "<!DOCTYPE tt garbage>",
        "<!DOCTYPE tt SYSTEM>",
        "<!DOCTYPE tt PUBLIC \"x\">",
        "<!DOCTYPE tt SYSTEM \"a\" \"b\">",
        "<!DOCTYPE tt SYSTEM\"a\">",
        "<!DOCTYPE tt [] SYSTEM \"a\">",
    ] {
        assert_eq!(
            problem_of(format!("{bad}{root}").as_bytes(), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert_eq!(
        problem_of(format!("<!DOCTYPE tt ]>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(format!("<!DOCTYPE tt []]>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(format!("<!DOCTYPE tt [] x>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(format!("<!DOCTYPE tt [][]>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert!(imports(
        "<!DOCTYPE tt [\n <!ELEMENT tt ANY>\n <!ATTLIST p begin CDATA #IMPLIED>\n <!ENTITY % e \"<!-- x -->\"> %e; <!NOTATION n SYSTEM 'n'> <?pi x?> <!-- c -->\n]>"
    ));
    for bad in [
        "<!DOCTYPE tt [garbage]>",
        "<!DOCTYPE tt [<!ELEMENT>]>",
        "<!DOCTYPE tt [<!ELEMENTtt ANY>]>",
        "<!DOCTYPE tt [<!ELEMENT tt <x>>]>",
        "<!DOCTYPE tt [%e]>",
        "<!DOCTYPE tt [<!FOO x>]>",
        "<!DOCTYPE tt [<!ENTITY a 'x'>",
    ] {
        assert_eq!(
            problem_of(format!("{bad}{root}").as_bytes(), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert!(imports(
        "<!DOCTYPE tt [<!ELEMENT tt (head?, body)> <!ELEMENT p (#PCDATA | span | br)*> <!ELEMENT x (#PCDATA)> <!ELEMENT y ((a | b)+, c*)> <!ELEMENT z EMPTY> <!ATTLIST p begin CDATA #IMPLIED end CDATA #REQUIRED role (a|b) 'a' n NOTATION (x) #FIXED \"x\"> <!ATTLIST q> <!ENTITY e 'v'> <!ENTITY f SYSTEM 'f.xml'> <!ENTITY g PUBLIC 'id' 'g.png' NDATA png> <!ENTITY % p PUBLIC 'id' 'p.dtd'> <!NOTATION png PUBLIC 'image/png'> <!NOTATION j SYSTEM 'j'>]>"
    ));
    for bad in [
        "<!DOCTYPE tt [<!ELEMENT tt ???>]>",
        "<!DOCTYPE tt [<!ELEMENT tt (a | b, c)>]>",
        "<!DOCTYPE tt [<!ELEMENT tt (#PCDATA | a)>]>",
        "<!DOCTYPE tt [<!ELEMENT tt (a>]>",
        "<!DOCTYPE tt [<!ELEMENT tt ()>]>",
        "<!DOCTYPE tt [<!ATTLIST p begin STRING #IMPLIED>]>",
        "<!DOCTYPE tt [<!ATTLIST p begin CDATA>]>",
        "<!DOCTYPE tt [<!ATTLIST p a CDATA '<'>]>",
        "<!DOCTYPE tt [<!ENTITY e>]>",
        "<!DOCTYPE tt [<!ENTITY e junk>]>",
        "<!DOCTYPE tt [<!ENTITY % p 'v' NDATA x>]>",
        "<!DOCTYPE tt [<!NOTATION n>]>",
        "<!DOCTYPE tt [<!NOTATION n FOO 'x'>]>",
    ] {
        assert_eq!(
            problem_of(format!("{bad}{root}").as_bytes(), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert!(imports(
        "<!DOCTYPE tt [<!ENTITY e 'a &amp; &#x41; &#65; &g; b'> <!ATTLIST p a CDATA 'a %b &amp; &#9;'> <!ATTLIST p refs ENTITIES #IMPLIED ref ENTITY #IMPLIED> <!ENTITY g PUBLIC '-//W3C//x (1) +:=?;!*#@$_%' 'u'>]>"
    ));
    for bad in [
        "<!DOCTYPE tt [<!ENTITY e '&broken'>]>",
        "<!DOCTYPE tt [<!ENTITY e 'a & b'>]>",
        "<!DOCTYPE tt [<!ENTITY e '%p'>]>",
        "<!DOCTYPE tt [<!ENTITY e '50%'>]>",
        "<!DOCTYPE tt [<!ENTITY e '%p;'>]>",
        "<!DOCTYPE tt [<!ENTITY e '&#1;'>]>",
        "<!DOCTYPE tt [<!ENTITY e '&#xZ;'>]>",
        "<!DOCTYPE tt [<!ENTITY e '&1a;'>]>",
        "<!DOCTYPE tt [<!ATTLIST p a CDATA '&x'>]>",
        "<!DOCTYPE tt [<!ATTLIST p a CDATA '&#xFFFE;'>]>",
        "<!DOCTYPE tt [<!ENTITY g PUBLIC 'a{b' 'u'>]>",
        "<!DOCTYPE tt [<!NOTATION n PUBLIC 'a\\b'>]>",
    ] {
        assert_eq!(
            problem_of(format!("{bad}{root}").as_bytes(), "ttml").kind,
            Kind::NotWellFormed,
            "{bad}"
        );
    }
    assert_eq!(
        problem_of(format!("<!DOCTYPE>{root}").as_bytes(), "ttml"),
        problem(Kind::NotWellFormed, 1, "<!DOCTYPE>")
    );
    assert_eq!(
        problem_of(format!("<!DOCTYPEtt>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(format!("<!DOCTYPE html>\n{root}").as_bytes(), "ttml"),
        problem(Kind::NotWellFormed, 2, "<tt>")
    );
    assert_eq!(
        problem_of(
            format!("<!DOCTYPE tt>\n<!DOCTYPE tt>\n{root}").as_bytes(),
            "ttml"
        ),
        problem(Kind::NotWellFormed, 2, "<!DOCTYPE tt>")
    );
    assert_eq!(
        problem_of(format!("{root}\n<!DOCTYPE tt>").as_bytes(), "ttml"),
        problem(Kind::NotWellFormed, 2, "<!DOCTYPE tt>")
    );
    assert_eq!(
        problem_of(
            format!("<!-- c -->\n<?xml version=\"1.0\"?>{root}").as_bytes(),
            "ttml"
        )
        .line,
        2
    );
    assert_eq!(
        problem_of(format!(" <?xml version=\"1.0\"?>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(format!("<?XML version=\"1.0\"?>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(format!("<? x?>{root}").as_bytes(), "ttml").kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"1\" end=\"2\">x<?xml a?></p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NotWellFormed
    );
}

// parity: LyricsImport.TtmlParagraphsTakeTheirAncestorsTimes
#[test]
fn ttml_paragraphs_take_their_ancestors_times() {
    let timed = |body: &str| -> Vec<Row> {
        import_ttml(format!("<tt><body>{body}</body></tt>").as_bytes())
            .map(|r| rows(&r))
            .unwrap_or_default()
    };

    assert_eq!(
        timed("<div begin=\"1\" end=\"3\"><p>hello</p></div>"),
        vec![row(1000, 3000, "", "hello")]
    );
    assert_eq!(
        timed("<div begin=\"1\" dur=\"1\"><div><p>a</p></div></div>"),
        vec![row(1000, 2000, "", "a")]
    );
    assert_eq!(
        timed("<div begin=\"1\" end=\"10\"><p dur=\"2\">x</p></div>"),
        vec![row(1000, 3000, "", "x")]
    );
    assert_eq!(
        timed("<div begin=\"1\"><div dur=\"3\"><p>y</p></div></div>"),
        vec![row(1000, 4000, "", "y")]
    );
    assert_eq!(
        timed(
            "<p begin=\"0\" end=\"4\">a <f:span xmlns:f=\"urn:other\" begin=\"1\" end=\"2\">x</f:span></p>"
        ),
        vec![row(0, 4000, "", "a")]
    );
    assert_eq!(
        timed(
            "<p begin=\"0\" end=\"4\"><span begin=\"0\" end=\"1\">a<f:i xmlns:f=\"urn:o\">x</f:i></span><span begin=\"1\" end=\"4\">b</span></p>"
        ),
        vec![row(0, 4000, "", "{\\k100}a{\\k300}b")]
    );
    assert_eq!(
        problem_of(
            b"<tt><body dur=\"bogus\"><p begin=\"1\" end=\"2\">x</p></body></tt>",
            "ttml"
        ),
        problem(Kind::UnreadableTime, 1, "bogus")
    );
    assert_eq!(
        timed("<p begin=\"1\" end=\"4\"><span dur=\"1\">a</span></p>"),
        vec![row(1000, 4000, "", "{\\k100}a{\\k200}")]
    );
    assert_eq!(
        timed(
            "<p begin=\"1\" end=\"4\"><span begin=\"1\" end=\"2\">a</span><span end=\"3\">b</span></p>"
        ),
        vec![row(1000, 4000, "", "{\\k100}a{\\k100}b{\\k100}")]
    );
    assert_eq!(
        timed(
            "<p begin=\"0\" end=\"4\"><span end=\"3\">hello <span begin=\"2\" end=\"3\">world</span></span></p>"
        ),
        vec![row(0, 4000, "", "{\\k200}hello {\\k100}world{\\k100}")]
    );
    assert_eq!(
        timed("<p begin=\"1\" end=\"5\" dur=\"2\">x</p>"),
        vec![row(1000, 3000, "", "x")]
    );
    assert_eq!(
        timed("<p begin=\"1\" end=\"2\" dur=\"5\">x</p>"),
        vec![row(1000, 2000, "", "x")]
    );
    assert_eq!(
        timed("<p begin=\"99:59:59\" end=\"99:59:59.5\" dur=\"10\">x</p>"),
        vec![row(359_999_000, 359_999_500, "", "x")]
    );
    assert_eq!(
        timed(
            "<p begin=\"1\" end=\"9\"><span begin=\"1\" end=\"2\">a</span><span dur=\"2\"><span begin=\"2\">b</span></span></p>"
        ),
        vec![row(1000, 9000, "", "{\\k100}a{\\k100}b{\\k600}")]
    );
    assert_eq!(
        timed("<div begin=\"1\" end=\"3\"><p begin=\"2\">a</p><p end=\"2\">b</p></div>"),
        vec![row(2000, 3000, "", "a"), row(1000, 2000, "", "b")]
    );
    assert_eq!(
        timed("<div begin=\"0\" end=\"4\"><p begin=\"3\" dur=\"5\">x</p></div>"),
        vec![row(3000, 4000, "", "x")]
    );
    assert_eq!(
        timed("<div begin=\"0\" end=\"4\"><p begin=\"3\" end=\"8\">x</p></div>"),
        vec![row(3000, 4000, "", "x")]
    );
    assert_eq!(
        timed("<div begin=\"0\" end=\"4\"><div dur=\"9\"><p>x</p></div></div>"),
        vec![row(0, 4000, "", "x")]
    );
    assert_eq!(
        timed(
            "<div begin=\"0\" end=\"4\"><p begin=\"1\" end=\"8\"><span begin=\"1\" end=\"2\">a</span></p></div>"
        ),
        vec![row(1000, 4000, "", "{\\k100}a{\\k200}")]
    );
    assert_eq!(
        timed(
            "<p begin=\"0\" end=\"6\"><span begin=\"0\" end=\"3\">a <span begin=\"1\" dur=\"9\"><span begin=\"1\">b</span></span></span></p>"
        ),
        vec![row(0, 6000, "", "{\\k100}a {\\k200}b{\\k300}")]
    );
    assert_eq!(
        timed("<p begin=\"0\" end=\"4\"><span begin=\"3\" end=\"8\">x</span></p>"),
        vec![row(0, 4000, "", "{\\k300}{\\k100}x")]
    );
    assert_eq!(
        timed("<p begin=\"2\" end=\"4\"><span begin=\"1\" end=\"3\">x</span></p>"),
        vec![row(2000, 4000, "", "{\\k100}x{\\k100}")]
    );
    assert_eq!(
        timed("<div begin=\"2\" end=\"4\"><p begin=\"1\" end=\"3\">x</p></div>"),
        vec![row(2000, 3000, "", "x")]
    );
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"0\" end=\"4\"><span begin=\"5\" end=\"6\">x</span></p></body></tt>",
            "ttml"
        ),
        problem(Kind::OutsideParent, 1, "5")
    );
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"2\" end=\"4\"><span begin=\"0\" end=\"1\">x</span></p></body></tt>",
            "ttml"
        ),
        problem(Kind::OutsideParent, 1, "1")
    );
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"0\" end=\"4\"><span begin=\"5\" end=\"6\">a<span begin=\"5\">b</span></span></p></body></tt>",
            "ttml"
        ),
        problem(Kind::OutsideParent, 1, "5")
    );
    assert_eq!(
        problem_of(
            b"<tt><body><div begin=\"0\" end=\"2\">\n<div begin=\"3\"><p>x</p></div></div></body></tt>",
            "ttml"
        ),
        problem(Kind::OutsideParent, 2, "3")
    );
    assert_eq!(
        timed(
            "<p begin=\"1\" end=\"3\"><span begin=\"1\" end=\"3\">a</span><span ttm:role=\"x-bg\" begin=\"0.5\" end=\"3.5\"><span begin=\"0.5\" end=\"3.5\">b</span></span></p>"
        ),
        vec![
            row(1000, 3000, "", "{\\k200}a"),
            row(500, 3500, "", "{\\k300}b"),
        ]
    );
    assert_eq!(
        timed(
            "<div begin=\"0\" end=\"4\"><p><span begin=\"1\" end=\"2\">a</span> <span begin=\"2\">b</span></p></div>"
        ),
        vec![row(1000, 4000, "", "{\\k100}a {\\k200}b")]
    );
    assert_eq!(
        problem_of(
            b"<tt><body>\n<div begin=\"1\" end=\"3\">\n<p begin=\"5\">x</p></div></body></tt>",
            "ttml"
        ),
        problem(Kind::OutsideParent, 3, "5")
    );
    assert_eq!(
        problem_of(b"<tt><body><div><p>x</p></div></body></tt>", "ttml").kind,
        Kind::MissingTime
    );
    assert_eq!(
        rows(&import_ttml(b"<tt><body dur=\"2s\"><p>x</p></body></tt>").unwrap()),
        vec![row(0, 2000, "", "x")]
    );
    assert_eq!(
        rows(
            &import_ttml(b"<tt><body><div end=\"3\"><p>x</p><p end=\"1\">y</p></div></body></tt>")
                .unwrap()
        ),
        vec![row(0, 3000, "", "x"), row(0, 1000, "", "y")]
    );
}

// parity: LyricsImport.TtmlTextBeforeTheFirstWordJoinsItAsWritten
#[test]
fn ttml_text_before_the_first_word_joins_it_as_written() {
    let text = |p: &str| -> String {
        import_ttml(format!("<tt><body>{p}</body></tt>").as_bytes())
            .ok()
            .and_then(|r| rows(&r).into_iter().next().map(|row| row.text))
            .unwrap_or_else(|| "(none)".to_string())
    };
    assert_eq!(
        text("<p begin=\"2\" end=\"3\">hello<span begin=\"2\" end=\"3\">world</span></p>"),
        "{\\k100}helloworld"
    );
    assert_eq!(
        text("<p begin=\"2\" end=\"3\">hello <span begin=\"2\" end=\"3\">world</span></p>"),
        "{\\k100}hello world"
    );
    assert_eq!(
        text("<p begin=\"2\" end=\"3\">hello<span begin=\"2\" end=\"3\"> world</span></p>"),
        "{\\k100}hello world"
    );
}

// parity: LyricsImport.ActorsKeepAMarkerLikeStart
#[test]
fn actors_keep_a_marker_like_start() {
    let result = import_ttml(
        b"<tt><head><metadata><ttm:agent xml:id=\"v1\"><ttm:name>[hidden]Singer</ttm:name></ttm:agent></metadata></head><body><p begin=\"1\" end=\"2\" ttm:agent=\"v1\">a</p><p begin=\"2\" end=\"3\" ttm:agent=\"[bookmark]v2\">b</p></body></tt>",
    )
    .expect("ttml");
    let doc = Document::new(result.document);
    let lines: Vec<_> = doc.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].actor, "\u{2060}[hidden]Singer".as_bytes());
    assert_eq!(lines[0].visibility, LineVisibility::Visible);
    assert_eq!(lines[1].actor, "\u{2060}[bookmark]v2".as_bytes());
    assert!(!lines[1].bookmark);
}

// parity: LyricsImport.TtmlAttributesAreReadByNamespace
#[test]
fn ttml_attributes_are_read_by_namespace() {
    let lines = |tt: &str| -> Vec<Row> {
        import_ttml(tt.as_bytes())
            .map(|r| rows(&r))
            .unwrap_or_default()
    };
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"1\" end=\"2\" foo:a=\"x\">x</p></body></tt>",
            "ttml"
        ),
        problem(
            Kind::NotWellFormed,
            1,
            "<p begin=\"1\" end=\"2\" foo:a=\"x\">"
        )
    );
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"1\" end=\"2\">x<foo:b/></p></body></tt>",
            "ttml"
        ),
        problem(Kind::NotWellFormed, 1, "<foo:b/>")
    );
    assert_eq!(
        lines(
            "<tt><body><p begin=\"1\" end=\"2\">a<span ttm:role=\"x-roman\">b</span></p></body></tt>"
        ),
        vec![row(1000, 2000, "", "a")]
    );
    assert_eq!(
        lines(
            "<tt xmlns:foo=\"urn:x\"><body><p foo:begin=\"10\" begin=\"1\" end=\"2\">x</p></body></tt>"
        ),
        vec![row(1000, 2000, "", "x")]
    );
    assert_eq!(
        lines(
            "<tt xmlns:foo=\"urn:x\"><body><p begin=\"1\" foo:end=\"0\" end=\"2\">x</p></body></tt>"
        ),
        vec![row(1000, 2000, "", "x")]
    );
    assert_eq!(
        problem_of(
            b"<tt xmlns:a=\"http://www.w3.org/ns/ttml#metadata\" xmlns:b=\"http://www.w3.org/ns/ttml#metadata\"><body><p begin=\"1\" end=\"2\"><span a:role=\"x-translation\" b:role=\"x-bg\">x</span></p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        problem_of(
            b"<tt xmlns:a=\"urn:x\" xmlns:b=\"urn:x\"><body><p begin=\"1\" end=\"2\" a:k=\"1\" b:k=\"2\">x</p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        lines(
            "<tt xmlns:a=\"urn:x\" xmlns:b=\"urn:y\"><body><p begin=\"1\" end=\"2\" a:k=\"1\" b:k=\"2\">x</p></body></tt>"
        ),
        vec![row(1000, 2000, "", "x")]
    );
    assert_eq!(
        lines(
            "<tt xmlns:m=\"http://www.w3.org/ns/ttml#metadata\"><body><p begin=\"1\" end=\"2\">a<span m:role=\"x-translation\">b</span></p></body></tt>"
        ),
        vec![row(1000, 2000, "", "a")]
    );
    assert_eq!(
        lines(
            "<tt xmlns:foo=\"urn:x\"><body><p begin=\"1\" end=\"2\">a <span foo:role=\"x-translation\">b</span></p></body></tt>"
        ),
        vec![row(1000, 2000, "", "a b")]
    );
    for bad in [
        " xmlns:xml=\"urn:other\"",
        " xmlns:xmlns=\"http://www.w3.org/2000/xmlns/\"",
        " xmlns:xmlns=\"urn:x\"",
        " xmlns:x=\"http://www.w3.org/XML/1998/namespace\"",
        " xmlns=\"http://www.w3.org/XML/1998/namespace\"",
        " xmlns:x=\"http://www.w3.org/2000/xmlns/\"",
        " xmlns=\"http://www.w3.org/2000/xmlns/\"",
        " xmlns:x=\"\"",
    ] {
        assert_eq!(
            problem_of(
                format!("<tt><body><p begin=\"1\" end=\"2\"{bad}>x</p></body></tt>").as_bytes(),
                "ttml"
            )
            .kind,
            Kind::NotWellFormed,
            "{bad}"
        );
        assert_eq!(
            problem_of(
                format!("<tt><body>\n<p begin=\"1\" end=\"2\"{bad} xml:id=\"a\">x</p></body></tt>")
                    .as_bytes(),
                "ttml"
            )
            .line,
            2,
            "{bad}"
        );
    }
    assert_eq!(
        problem_of(
            b"<tt><body><p begin=\"1\" end=\"2\">x<xmlns:a/></p></body></tt>",
            "ttml"
        )
        .kind,
        Kind::NotWellFormed
    );
    assert_eq!(
        lines(
            "<tt xmlns:xml=\"http://www.w3.org/XML/1998/namespace\" xmlns=\"\"><body><p begin=\"1\" end=\"2\">x</p></body></tt>"
        ),
        vec![row(1000, 2000, "", "x")]
    );
    let mut many = format!(
        "<tt xmlns:n=\"urn:{}\"><body><p begin=\"1\" end=\"2\"",
        "x".repeat(100_000)
    );
    for i in 0..8_000 {
        many.push_str(&format!(" n:a{i}=\"\""));
    }
    many.push_str(">x</p></body></tt>");
    assert_eq!(lines(&many), vec![row(1000, 2000, "", "x")]);

    let mut declared = String::from("<tt");
    for i in 0..2_000 {
        declared.push_str(&format!(" xmlns:n{i}=\"urn:{i}\""));
    }
    declared.push_str("><body><p begin=\"1\" end=\"2\"");
    for i in 0..30_000 {
        declared.push_str(&format!(" n{}:a{i}=\"\"", i % 2_000));
    }
    declared.push_str(">x</p></body></tt>");
    assert_eq!(lines(&declared), vec![row(1000, 2000, "", "x")]);
}

// parity: LyricsImport.TtmlBackgroundVocalsNameTheirOwnAgent
#[test]
fn ttml_background_vocals_name_their_own_agent() {
    let head = "<tt><head><metadata><ttm:agent xml:id=\"v1\"><ttm:name>Lead</ttm:name></ttm:agent><ttm:agent xml:id=\"v2\"><ttm:name>Choir</ttm:name></ttm:agent></metadata></head><body>";
    let actors = |background: &str| -> Vec<String> {
        import_ttml(
            format!("{head}<p begin=\"1\" end=\"3\" ttm:agent=\"v1\"><span begin=\"1\" end=\"2\">a</span><span ttm:role=\"x-bg\"{background}><span begin=\"2\" end=\"3\">b</span></span></p></body></tt>").as_bytes(),
        )
        .map(|r| rows(&r).into_iter().map(|row| row.actor).collect())
        .unwrap_or_default()
    };
    assert_eq!(actors(" ttm:agent=\"v2\""), vec!["Lead", "Choir"]);
    assert_eq!(actors(""), vec!["Lead", "Lead"]);

    let nested = import_ttml(
        b"<tt><body><p begin=\"1\" end=\"3\"><span begin=\"1\" end=\"3\">lead<span ttm:role=\"x-bg\"><span begin=\"2\" end=\"3\">back</span></span></span></p></body></tt>",
    )
    .expect("nested");
    let nested_rows = rows(&nested);
    assert_eq!(nested_rows.len(), 2);
    assert_eq!(nested_rows[1].text, "{\\k100}back");

    let timed_by = |p: &str| -> Row {
        import_ttml(format!("<tt><body>{p}</body></tt>").as_bytes())
            .ok()
            .and_then(|r| {
                let mut rs = rows(&r);
                (rs.len() == 2).then(|| rs.remove(1))
            })
            .unwrap_or_else(|| row(-1, -1, "", ""))
    };
    assert_eq!(
        timed_by(
            "<p begin=\"0\" end=\"4\"><span begin=\"1\" end=\"2\">lead<span ttm:role=\"x-bg\">back</span></span></p>"
        ),
        row(1000, 2000, "", "back")
    );
    assert_eq!(
        timed_by(
            "<p begin=\"0\" end=\"4\"><span begin=\"1\" end=\"3\"><span begin=\"1\" end=\"2\">lead</span><span><span ttm:role=\"x-bg\">back</span></span></span></p>"
        ),
        row(1000, 3000, "", "back")
    );
    assert_eq!(
        timed_by(
            "<p begin=\"0\" end=\"4\"><span begin=\"1\" end=\"2\">lead</span><span ttm:role=\"x-bg\">back</span></p>"
        ),
        row(0, 4000, "", "back")
    );
}

// parity: LyricsImport.LrcAngleAndSquareBracketsThatAreNotStamps
#[test]
fn lrc_angle_and_square_brackets_that_are_not_stamps() {
    let result = import_lrc(
        b"[ti:Song][00:01.00][Verse: 1]Hello\n[00:03.00][class:shhh]Bye\n[00:05.00][Part:A]x\n[00:07.00]",
    )
    .expect("result");
    assert_eq!(
        rows(&result),
        vec![
            row(1000, 3000, "", "[Verse: 1]Hello"),
            row(3000, 5000, "", "Bye"),
            row(5000, 7000, "", "[Part:A]x"),
        ]
    );
    for line in [
        "[00:01.00]<00:01.00>a<00:02.00>   b<00:03.00>",
        "[00:01.00]<00:01.00>a   <00:02.00>b<00:03.00>",
        "[00:01.00]<00:01.00>a <00:02.00>  b<00:03.00>",
    ] {
        let result = import_lrc(line.as_bytes()).expect(line);
        assert_eq!(rows(&result)[0].text, "{\\k100}a   {\\k100}b", "{line}");
    }
    let result = import_lrc(b"[00:01.00]Meet me <12: tonight>\n[00:03.00]").expect("meet");
    assert_eq!(
        rows(&result),
        vec![row(1000, 3000, "", "Meet me <12: tonight>")]
    );
    let plain = import_lrc(b"[00:01.00]I <3 you, <12 roses>\n").expect("plain");
    assert_eq!(rows(&plain)[0].text, "I <3 you, <12 roses>");
    let words = import_lrc(b"[00:01.00]<00:01.00>I <00:02.00><3\n").expect("words");
    assert_eq!(rows(&words)[0].text, "{\\k100}I {\\k500}<3");
    assert_eq!(
        problem_of(b"[00:01.00]ok\n[1st verse]\n", "lrc"),
        problem(Kind::MissingTime, 2, "[1st verse]")
    );
}

// parity: LyricsImport.LrcOffsets
#[test]
fn lrc_offsets() {
    let none = import_lrc(b"[offset:]\n[00:01.00]x\n").expect("none");
    assert_eq!(rows(&none)[0].start, 1000);
    let sooner = import_lrc(b"[offset: +250 ]\n[00:01.00]x\n").expect("sooner");
    assert_eq!(rows(&sooner)[0].start, 750);
}

// parity: LyricsImport.LrcTimeForms
#[test]
fn lrc_time_forms() {
    let result = import_lrc(b"[00:01]a\n[00:02.5]b\n[00:03:25]c\n[0:00:04.75]d\n").expect("forms");
    let r = rows(&result);
    assert_eq!(r.len(), 4);
    assert_eq!(r[0].start, 1000);
    assert_eq!(r[1].start, 2500);
    assert_eq!(r[2].start, 3250);
    assert_eq!(r[3].start, 4750);
}

// parity: LyricsImport.KrcAndQrcAreLyricsExtensions
#[test]
fn krc_and_qrc_are_lyrics_extensions() {
    assert_eq!(lyrics_format_of("krc"), Some(LyricsFormat::Krc));
    assert_eq!(lyrics_format_of("qrc"), Some(LyricsFormat::Qrc));
    assert_eq!(lyrics_format_of("lrc"), Some(LyricsFormat::Lrc));
    assert_eq!(lyrics_format_of("ttml"), Some(LyricsFormat::Ttml));
    assert_eq!(lyrics_format_of("srt"), None);
    assert!(is_lyrics_extension("krc"));
    assert!(is_lyrics_extension("qrc"));
}

// parity: LyricsImport.DecodedKrcBecomesKaraokeLines
#[test]
fn decoded_krc_becomes_karaoke_lines() {
    let lyrics = read_ok(
        &fixture("decoded.krc"),
        LyricsFormat::Krc,
        LyricsOptions::default(),
    );
    let expected = vec![
        row(
            1000,
            4000,
            "",
            "{\\k50}星{\\k40}の{\\k60}帰{\\k50}り{\\k100}道",
        ),
        row(4000, 6500, "", "{\\k70}Walk {\\k60}with {\\k120}me"),
        row(6500, 8500, "", "夜空を見上げて"),
        row(
            9000,
            12000,
            "",
            "{\\k50}\u{FF5B}shine\u{FF5D}{\\k10}{\\k90}a\\\u{2060}Nlight{\\k150}",
        ),
    ];
    assert_eq!(rows(&lyrics.load), expected);
    expect_syllables_fill_the_lines(&lyrics.load);
    assert_eq!(lyrics.facts.format, LyricsFormat::Krc);
    assert!(lyrics.facts.word_timed);
    assert_eq!(lyrics.facts.lines, 4);
    assert_eq!(lyrics.facts.title, "星の帰り道".as_bytes());
    assert_eq!(lyrics.facts.artist, b"Hoshi Band");
    assert_eq!(lyrics.facts.offset, 100);
    assert_eq!(
        script_info_str(&lyrics.load, b"Title").as_deref(),
        Some("星の帰り道")
    );
}

// parity: LyricsImport.BareQrcBecomesKaraokeLines
#[test]
fn bare_qrc_becomes_karaoke_lines() {
    let lyrics = read_ok(
        &fixture("bare.qrc"),
        LyricsFormat::Qrc,
        LyricsOptions::default(),
    );
    assert_eq!(
        rows(&lyrics.load),
        vec![row(1000, 3000, "", "{\\k100}a{\\k100}b")]
    );
    assert_eq!(lyrics.facts.title, b"Bare");
}

// parity: LyricsImport.KrcAndQrcProblemsNameTheirFileLine
#[test]
fn krc_and_qrc_problems_name_their_file_line() {
    let prob = |text: &[u8], format: LyricsFormat| -> LyricsProblem {
        read_lyrics(text, format, LyricsOptions::default()).expect_err("expected error")
    };
    assert_eq!(
        prob(b"[ti:x]\n[1000,abc]<0,1,0>x\n", LyricsFormat::Krc),
        problem(Kind::UnreadableTime, 2, "[1000,abc]")
    );
    assert_eq!(
        prob(b"[1000,500]x\nloose words\n", LyricsFormat::Krc),
        problem(Kind::MissingTime, 2, "loose words")
    );
    assert_eq!(
        prob(
            b"<a>\n<b LyricContent=\"[ti:x]\n[1000,500]a(1000,500)\n[9x]\"/>\n",
            LyricsFormat::Qrc
        ),
        problem(Kind::UnreadableTime, 4, "[9x]")
    );
    assert_eq!(
        prob(b"[ti:only tags]\n", LyricsFormat::Qrc),
        problem(Kind::NoLyrics, 0, "")
    );
    assert_eq!(
        prob(b"[offset:soon]\n[1000,500]x\n", LyricsFormat::Krc),
        problem(Kind::UnreadableTime, 1, "[offset:soon]")
    );
}

// parity: LyricsImport.EncryptedKrcAndQrcAreRecognisedNotRead
#[test]
fn encrypted_krc_and_qrc_are_recognised_not_read() {
    assert!(lyrics_encrypted(
        &fixture("encrypted.krc"),
        LyricsFormat::Krc
    ));
    assert!(lyrics_encrypted(
        &fixture("encrypted.qrc"),
        LyricsFormat::Qrc
    ));
    assert!(lyrics_encrypted(
        format!("{}\r\n", "A".repeat(64)).as_bytes(),
        LyricsFormat::Qrc
    ));
    assert!(!lyrics_encrypted(
        &fixture("decoded.krc"),
        LyricsFormat::Krc
    ));
    assert!(!lyrics_encrypted(
        &fixture("decoded.qrc"),
        LyricsFormat::Qrc
    ));
    assert!(!lyrics_encrypted(
        &fixture("utf16le.lrc"),
        LyricsFormat::Krc
    ));
    assert!(!lyrics_encrypted(
        &fixture("encrypted.krc"),
        LyricsFormat::Lrc
    ));
    let refused = import_lyrics(&fixture("encrypted.krc"), "krc").expect_err("refused");
    assert_eq!(refused.kind, Kind::Encrypted);
}

// parity: LyricsImport.EvidentEncodings
#[test]
fn evident_encodings() {
    assert_eq!(
        evident_lyrics_encoding(&fixture("utf16le.lrc")),
        Some(LyricsEncoding::Utf16Le)
    );
    assert_eq!(
        evident_lyrics_encoding(&fixture("utf16be.lrc")),
        Some(LyricsEncoding::Utf16Be)
    );
    assert_eq!(
        evident_lyrics_encoding(&fixture("enhanced.lrc")),
        Some(LyricsEncoding::Utf8)
    );
    assert_eq!(
        evident_lyrics_encoding(&fixture("decoded.krc")),
        Some(LyricsEncoding::Utf8)
    );
    assert_eq!(evident_lyrics_encoding(&fixture("gb18030.lrc")), None);
    assert_eq!(evident_lyrics_encoding(&fixture("big5.lrc")), None);
}

// parity: LyricsImport.EndTimeOptionsApplyToOpenEnds
#[test]
fn end_time_options_apply_to_open_ends() {
    let plain = b"[00:01.00]a\n[00:03.00]b\n[00:03.10]c\n";
    assert_eq!(
        rows(&read_ok(plain, LyricsFormat::Lrc, LyricsOptions::default()).load),
        vec![
            row(1000, 3000, "", "a"),
            row(3000, 3100, "", "b"),
            row(3100, 8100, "", "c"),
        ]
    );
    let gapped = LyricsOptions {
        gap: Some(200),
        last_line: 2_000,
    };
    assert_eq!(
        rows(&read_ok(plain, LyricsFormat::Lrc, gapped).load),
        vec![
            row(1000, 2800, "", "a"),
            row(3000, 3100, "", "b"),
            row(3100, 5100, "", "c"),
        ]
    );
    let words = b"[00:01.00]<00:01.00>x <00:01.50>y\n[00:03.00]z\n";
    assert_eq!(
        rows(&read_ok(words, LyricsFormat::Lrc, gapped).load),
        vec![
            row(1000, 2800, "", "{\\k50}x {\\k130}y"),
            row(3000, 5000, "", "z"),
        ]
    );
    let ended = b"[00:01.00]<00:01.00>x <00:01.50>y<00:02.00>\n[00:03.00]z\n";
    assert_eq!(
        rows(&read_ok(ended, LyricsFormat::Lrc, gapped).load)[0],
        row(1000, 2000, "", "{\\k50}x {\\k50}y")
    );
}
