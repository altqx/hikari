use hikari_text_encoding::{
    encode_utf8, encoding_label, reopen_encodings, suggested_encoding, utf8_from,
};

const SHIFT_JIS: &[u8] =
    b"\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x81\x41\x90\xa2\x8a\x45\x81\x42\
\x93\xfa\x96\x7b\x8c\xea\x82\xcc\x8e\x9a\x96\x8b\x82\xc5\x82\xb7\x81\x42";
const UTF8: &str = "こんにちは、世界。日本語の字幕です。";

fn as_text(bytes: Option<Vec<u8>>) -> Option<String> {
    bytes.map(|b| String::from_utf8(b).expect("valid utf8"))
}

// parity: TextEncoding.TheReopenListIsTheApprovedSeventeen
#[test]
fn the_reopen_list_is_the_approved_seventeen() {
    let list = reopen_encodings();
    assert_eq!(list.len(), 17);
    assert_eq!(list.first().unwrap().name, "UTF-8");
    assert_eq!(list.last().unwrap().name, "KOI8-R");
    assert_eq!(encoding_label("Shift_JIS"), "Shift-JIS");
    assert_eq!(encoding_label("shift_jis"), "Shift-JIS");
    assert_eq!(encoding_label("x-unknown"), "x-unknown");
}

// parity: TextEncoding.UtfEightIsNotSuggestedAndALegacyFileIs
#[test]
fn utf_eight_is_not_suggested_and_a_legacy_file_is() {
    assert_eq!(suggested_encoding(UTF8.as_bytes()), None);
    assert_eq!(suggested_encoding(b"[Script Info]\nTitle: plain\n"), None);
    assert_eq!(
        suggested_encoding(b"\xff\xfe[\x00S\x00"),
        Some("UTF-16LE".to_owned())
    );
    assert_eq!(
        suggested_encoding(b"\xfe\xff\x00[\x00S"),
        Some("UTF-16BE".to_owned())
    );
    let mut repeated = Vec::with_capacity(SHIFT_JIS.len() * 3);
    for _ in 0..3 {
        repeated.extend_from_slice(SHIFT_JIS);
    }
    assert_eq!(suggested_encoding(&repeated), Some("Shift_JIS".to_owned()));
}

// parity: TextEncoding.ReadingIsStrictAndDropsTheBom
#[test]
fn reading_is_strict_and_drops_the_bom() {
    assert_eq!(
        as_text(utf8_from(SHIFT_JIS, "Shift_JIS")),
        Some(UTF8.to_owned())
    );
    assert_eq!(
        as_text(utf8_from(b"\xef\xbb\xbfok", "UTF-8")),
        Some("ok".to_owned())
    );
    assert_eq!(utf8_from(b"\x82", "Shift_JIS"), None);
    assert_eq!(utf8_from(b"ok", "no-such-encoding"), None);
}

// parity: TextEncoding.WritingListsWhatTheEncodingCannotHold
#[test]
fn writing_lists_what_the_encoding_cannot_hold() {
    let japanese = encode_utf8(UTF8.as_bytes(), "Shift_JIS").expect("shift_jis encode");
    assert_eq!(japanese.bytes, SHIFT_JIS);
    assert!(japanese.unencodable.is_empty());

    let mut latin_in = Vec::from(b"\xef\xbb\xbf".as_slice());
    latin_in.extend_from_slice("café 日本日".as_bytes());
    let latin = encode_utf8(&latin_in, "ISO-8859-1").expect("iso-8859-1 encode");
    assert_eq!(latin.bytes, b"caf\xe9 \x1a\x1a\x1a");
    assert_eq!(latin.unencodable, vec!['日', '本']);

    let wide = encode_utf8(b"A", "UTF-16LE").expect("utf-16le encode");
    assert_eq!(wide.bytes, b"\xff\xfeA\x00");
    assert_eq!(encode_utf8(b"\xff", "ISO-8859-1"), None);
}
