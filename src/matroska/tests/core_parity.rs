use hikari_ass::{SaveOptions, encode_ass};
use hikari_matroska::{
    MatroskaCodec, encode_srt, matroska_codec, matroska_document, matroska_line,
};
use hikari_subtitle::{DocumentTime, SubtitleFormat};

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

fn ms(t: DocumentTime) -> i64 {
    t.microseconds() / 1_000
}

fn ass(start: i64, duration: i64, line: &[u8]) -> Vec<u8> {
    matroska_line(start, duration, line, MatroskaCodec::Ass)
}

// parity: MatroskaCodec.LegacyCodecType
#[test]
fn legacy_codec_type() {
    assert_eq!(matroska_codec(b"ass"), MatroskaCodec::Ass);
    assert_eq!(matroska_codec(b"ssa"), MatroskaCodec::Ssa);
    assert_eq!(matroska_codec(b"subrip"), MatroskaCodec::Text);
    assert_eq!(matroska_codec(b"srt"), MatroskaCodec::Text);
    assert_eq!(matroska_codec(b"text"), MatroskaCodec::Text);
    assert_eq!(matroska_codec(b"ASS"), MatroskaCodec::Text);
}

// parity: MatroskaLine.AssTimesAddFiveThenTruncateToCentiseconds
#[test]
fn ass_times_add_five_then_truncate_to_centiseconds() {
    assert_eq!(
        ass(1234, 2000, b"0,0,Default,,0,0,0,,Hello, world"),
        b"Dialogue: 0,0:00:01.23,0:00:03.23,Default,,0,0,0,,Hello, world"
    );
    assert_eq!(
        ass(500, 1000, b"1,2,Sign,Actor,10,20,30,fx,{\\pos(1,2)}Sign"),
        b"Dialogue: 2,0:00:00.50,0:00:01.50,Sign,Actor,10,20,30,fx,{\\pos(1,2)}Sign"
    );
    assert_eq!(
        ass(1235, 10, b"0,0,D,,0,0,0,,t"),
        b"Dialogue: 0,0:00:01.24,0:00:01.25,D,,0,0,0,,t"
    );
    assert_eq!(
        ass(4000, 994, b"4,0,Default,,0,0,0,,t"),
        b"Dialogue: 0,0:00:04.00,0:00:04.99,Default,,0,0,0,,t"
    );
    assert_eq!(
        ass(7_199_996, 1, b"3,0,Default,,0,0,0,,large"),
        b"Dialogue: 0,2:00:00.00,2:00:00.00,Default,,0,0,0,,large"
    );
    assert_eq!(
        matroska_line(
            2000,
            500,
            b"0,Marked=0,Default,,0000,0000,0000,,SSA line",
            MatroskaCodec::Ssa
        ),
        b"Dialogue: 0,0:00:02.00,0:00:02.50,Default,,0000,0000,0000,,SSA line"
    );
}

// parity: MatroskaLine.NegativeTimesAreZeroAndIntWraps
#[test]
fn negative_times_are_zero_and_int_wraps() {
    assert_eq!(
        ass(-30, 10, b"0,0,D,,0,0,0,,t"),
        b"Dialogue: 0,0:00:00.00,0:00:00.00,D,,0,0,0,,t"
    );
    assert_eq!(
        ass((1i64 << 32) + 1000, 1000, b"0,0,D,,0,0,0,,t"),
        b"Dialogue: 0,0:00:01.00,0:00:02.00,D,,0,0,0,,t"
    );
    assert_eq!(
        ass(2_147_483_646, 0, b"0,0,D,,0,0,0,,t"),
        b"Dialogue: 0,0:00:00.00,0:00:00.00,D,,0,0,0,,t"
    );
}

// parity: MatroskaLine.ReadOrderAndLayerFields
#[test]
fn read_order_and_layer_fields() {
    assert_eq!(
        ass(3725, 10, b"2,,Default,,0,0,0,,no layer"),
        b"Dialogue: 0,0:00:03.73,0:00:03.74,Default,,0,0,0,,no layer"
    );
    assert_eq!(
        ass(4500, 99, b"8, 3,Default,,0,0,0,,spaced layer"),
        b"Dialogue: 3,0:00:04.50,0:00:04.60,Default,,0,0,0,,spaced layer"
    );
    assert_eq!(
        ass(4600, 100, b"9,12abc,Default,,0,0,0,,partial layer"),
        b"Dialogue: 12,0:00:04.60,0:00:04.70,Default,,0,0,0,,partial layer"
    );
    assert_eq!(
        ass(4600, 100, b"9,x,Default,,0,0,0,,no number"),
        b"Dialogue: 0,0:00:04.60,0:00:04.70,Default,,0,0,0,,no number"
    );
    assert_eq!(ass(4100, 100, b"x"), b"Dialogue: 0,0:00:04.10,0:00:04.20,x");
    assert_eq!(
        ass(4200, 100, b"56"),
        b"Dialogue: 56,0:00:04.20,0:00:04.30,56"
    );
    assert_eq!(
        ass(4000, 994, b"4,0,,Actor,0,0,0,,empty style"),
        b"Dialogue: 0,0:00:04.00,0:00:04.99,Actor,0,0,0,,empty style"
    );
    assert_eq!(
        ass(1000, 0, b"1,2,"),
        b"Dialogue: 2,0:00:01.00,0:00:01.00,Default,,0000,0000,0000,,"
    );
}

// parity: MatroskaLine.BytesThatAreNotUtf8AreEmpty
#[test]
fn bytes_that_are_not_utf8_are_empty() {
    assert_eq!(
        ass(4300, 100, b"6,0,Default,,0,0,0,,\xff\xfe"),
        b"Dialogue: 0,0:00:04.30,0:00:04.40,Default,,0000,0000,0000,,"
    );
    assert_eq!(
        matroska_line(1000, 1000, b"\xc0", MatroskaCodec::Text),
        b"00:00:01,000 --> 00:00:02,000\r\n"
    );
    assert_eq!(
        ass(0, 0, "0,0,D,,0,0,0,,żółw".as_bytes()),
        "Dialogue: 0,0:00:00.00,0:00:00.00,D,,0,0,0,,żółw".as_bytes()
    );
}

// parity: MatroskaLine.TextPacketsKeepMilliseconds
#[test]
fn text_packets_keep_milliseconds() {
    assert_eq!(
        matroska_line(1001, 1499, b"Line one\nLine two", MatroskaCodec::Text),
        b"00:00:01,001 --> 00:00:02,500\r\nLine one\nLine two"
    );
    assert_eq!(
        matroska_line(0, 0, b"At zero", MatroskaCodec::Text),
        b"00:00:00,000 --> 00:00:00,000\r\nAt zero"
    );
    assert_eq!(
        matroska_line(3_661_001, 2999, b"a\r\nb", MatroskaCodec::Text),
        b"01:01:01,001 --> 01:01:04,000\r\na\r\nb"
    );
    assert_eq!(
        matroska_line(-5, 10, b"neg", MatroskaCodec::Text),
        b"00:00:00,000 --> 00:00:00,005\r\nneg"
    );
}

const PRIVATE_HEADER: &[u8] = concat!(
    "[Script Info]\r\n",
    "; Script generated by a muxer\r\n",
    "Title: Fixture\r\n",
    "ScriptType: v4.00+\r\n",
    "PlayResX: 1920\r\n",
    "NoColonLine\r\n",
    "Title: Fixture again\r\n",
    "YCbCr Matrix: None\r\n",
    "\r\n",
    "[V4+ Styles]\r\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, ",
    "BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, ",
    "BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n",
    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,",
    "0,1,2,2,2,10,10,10,1\r\n",
    "Late: after the styles\r\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,header comment\n",
)
.as_bytes();

const EXPECTED_ASS_HEADER: &str = concat!(
    "[Script Info]\r\n",
    "Title: Fixture again\r\n",
    "ScriptType: v4.00+\r\n",
    "PlayResX: 1920\r\n",
    "NoColonLine: \r\n",
    "YCbCr Matrix: TV.601\r\n",
    "\r\n[V4+ Styles]\r\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, ",
    "MarginV, Encoding\r\n",
    "Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n",
    "\r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
);

// parity: MatroskaDocument.AssHeaderFromTheCodecPrivateData
#[test]
fn ass_header_from_the_codec_private_data() {
    let lines = vec![
        ass(1234, 2000, b"0,0,Default,,0,0,0,,Hello"),
        ass(500, 1000, b"1,2,Sign,Actor,10,20,30,fx,Sign"),
    ];
    let doc = matroska_document(PRIVATE_HEADER, &lines, MatroskaCodec::Ass);
    assert_eq!(doc.parts().format, SubtitleFormat::Ass);
    let encoded = text(&encode_ass(doc.parts(), SaveOptions::default()));
    assert_eq!(
        encoded,
        format!(
            "{EXPECTED_ASS_HEADER}\
Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,,header comment\r\n\
Dialogue: 0,0:00:01.23,0:00:03.23,Default,,0,0,0,,Hello\r\n\
Dialogue: 2,0:00:00.50,0:00:01.50,Sign,Actor,10,20,30,fx,Sign\r\n"
        )
    );
    let doc_lines: Vec<_> = doc.lines().collect();
    assert_eq!(doc_lines.len(), 3);
    assert!(doc_lines[0].comment);
    assert_eq!(ms(doc_lines[1].start.value), 1230);
    assert_eq!(ms(doc_lines[1].end.value), 3230);
    assert_eq!(doc_lines[2].layer.value, 2);
    assert_eq!(doc_lines[2].actor, b"Actor");
    assert_eq!(doc.script_info(b"Late"), None);
    assert_eq!(doc.script_info(b"YCbCr Matrix"), Some(&b"TV.601"[..]));
}

// parity: MatroskaDocument.KeepsNoHikariSection
#[test]
fn keeps_no_hikari_section() {
    let after = concat!(
        "[Script Info]\r\nScriptType: v4.00+\r\n\r\n[V4+ Styles]\r\n",
        "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,",
        "0,1,2,2,2,10,10,10,1\r\n\r\n[Events]\r\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n\r\n",
        "[Hikari]\r\nLayout=eyJlbmdpbmUiOiJLRERvY2tXaWRnZXRzIn0=\r\n",
    );
    let before = concat!(
        "[Script Info]\r\nScriptType: v4.00+\r\n\r\n",
        "[Hikari]\r\nLayout=eyJlbmdpbmUiOiJLRERvY2tXaWRnZXRzIn0=\r\n\r\n[V4+ Styles]\r\n",
    );
    for priv_data in [after, before] {
        let doc = matroska_document(
            priv_data.as_bytes(),
            &[ass(0, 1000, b"0,0,Default,,0,0,0,,one")],
            MatroskaCodec::Ass,
        );
        assert_eq!(doc.hikari_property(b"Layout"), None);
        assert!(!text(&encode_ass(doc.parts(), SaveOptions::default())).contains("[Hikari]"));
    }
}

// parity: MatroskaDocument.MatrixIsAddedForAssOnly
#[test]
fn matrix_is_added_for_ass_only() {
    let no_matrix = matroska_document(b"[Script Info]\r\nTitle: t\r\n", &[], MatroskaCodec::Ass);
    assert_eq!(no_matrix.script_info(b"YCbCr Matrix"), Some(&b"TV.601"[..]));
    assert!(
        text(&encode_ass(no_matrix.parts(), SaveOptions::default()))
            .starts_with("[Script Info]\r\nTitle: t\r\nYCbCr Matrix: TV.601\r\n\r\n")
    );
    let kept = matroska_document(b"YCbCr Matrix: TV.709\r\n", &[], MatroskaCodec::Ass);
    assert_eq!(kept.script_info(b"YCbCr Matrix"), Some(&b"TV.709"[..]));
    let ssa = matroska_document(
        b"[Script Info]\r\nScriptType: v4.00\r\n",
        &[],
        MatroskaCodec::Ssa,
    );
    assert_eq!(ssa.script_info(b"YCbCr Matrix"), None);
}

// parity: MatroskaDocument.SsaStylesAreReadWithTheSsaLayout
#[test]
fn ssa_styles_are_read_with_the_ssa_layout() {
    let priv_data = b"[V4 Styles]\r\nStyle: Default,Arial,20,16777215,65535,65535,-2147483640,-1,0,1,3,0,2,30,30,30,0,0\r\n";
    let doc = matroska_document(priv_data, &[], MatroskaCodec::Ssa);
    let out = text(&encode_ass(doc.parts(), SaveOptions::default()));
    let at = out.find("Style: Default,Arial,20,").expect(&out);
    let end = out[at..].find("\r\n").unwrap() + at;
    assert_eq!(
        &out[at..end],
        "Style: Default,Arial,20,&H00FFFFFF,&H0000FFFF,&H80000008,&H80000008,-1,0,0,0,100,100,0,0,1,3,0,2,30,30,30,0"
    );
}

// parity: MatroskaDocument.TextTracksAreSrtDocuments
#[test]
fn text_tracks_are_srt_documents() {
    let lines = vec![
        matroska_line(1001, 1499, b"Line one\nLine two", MatroskaCodec::Text),
        matroska_line(0, 0, b"At zero", MatroskaCodec::Text),
    ];
    let doc = matroska_document(b"Title: ignored\r\n", &lines, MatroskaCodec::Text);
    assert_eq!(doc.parts().format, SubtitleFormat::Srt);
    let doc_lines: Vec<_> = doc.lines().collect();
    assert_eq!(doc_lines.len(), 2);
    assert_eq!(doc_lines[0].text, b"Line one\\NLine two");
    assert_eq!(ms(doc_lines[0].start.value), 1001);
    assert_eq!(ms(doc_lines[0].end.value), 2500);
    assert_eq!(ms(doc_lines[1].start.value), 0);
    assert_eq!(
        text(&encode_srt(&doc)),
        "1\r\n00:00:01,001 --> 00:00:02,500\r\nLine one\r\nLine two\r\n\r\n\
         2\r\n00:00:00,000 --> 00:00:00,000\r\nAt zero\r\n\r\n"
    );
}

// parity: MatroskaDocument.PlainTextLinesKeepTheAssFormat
#[test]
fn plain_text_lines_keep_the_ass_format() {
    let lines = vec![
        ass(4200, 100, b"56"),
        ass(1000, 1000, b"0,0,Default,,0,0,0,,real"),
    ];
    let doc = matroska_document(b"", &lines, MatroskaCodec::Ass);
    assert_eq!(doc.parts().format, SubtitleFormat::Ass);
    let doc_lines: Vec<_> = doc.lines().collect();
    assert_eq!(doc_lines.len(), 2);
    assert_eq!(doc_lines[0].text, b"Dialogue: 56,0:00:04.20,0:00:04.30,56");
    assert_eq!(doc_lines[0].style, b"Default");
    assert_eq!(ms(doc_lines[0].start.value), 0);
    assert_eq!(doc_lines[1].text, b"real");
}

// parity: MatroskaDocument.EmptyTrackIsAnEmptyAssDocument
#[test]
fn empty_track_is_an_empty_ass_document() {
    let doc = matroska_document(b"", &[], MatroskaCodec::Ass);
    assert_eq!(doc.parts().format, SubtitleFormat::Ass);
    assert_eq!(doc.lines().count(), 0);
    assert_eq!(doc.script_info(b"YCbCr Matrix"), Some(&b"TV.601"[..]));
}

// parity: MatroskaDocument.PrivateDataThatIsNotUtf8IsIgnored
#[test]
fn private_data_that_is_not_utf8_is_ignored() {
    let doc = matroska_document(
        b"Title: caf\xe9\r\nStyle: X,Arial,20\r\n",
        &[],
        MatroskaCodec::Ass,
    );
    assert_eq!(doc.script_info(b"Title"), None);
    assert!(!text(&encode_ass(doc.parts(), SaveOptions::default())).contains("Style: X"));
}

// parity: MatroskaDocument.EmptyStyleShiftsTheFields
#[test]
fn empty_style_shifts_the_fields() {
    let doc = matroska_document(
        b"",
        &[ass(4000, 994, b"4,0,,Actor,0,0,0,,empty style")],
        MatroskaCodec::Ass,
    );
    let doc_lines: Vec<_> = doc.lines().collect();
    assert_eq!(doc_lines.len(), 1);
    assert_eq!(doc_lines[0].style, b"Actor");
    assert_eq!(doc_lines[0].actor, b"0");
    assert_eq!(doc_lines[0].effect, b"empty style");
    assert_eq!(doc_lines[0].text, b"");
}
