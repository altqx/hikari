use hikari_text_encoding::{LyricsEncoding, detect_lyrics_encoding, lyrics_utf8};
use std::path::PathBuf;

const SIMPLIFIED: &str =
    "[ti:夜空]\r\n[ar:星光乐队]\r\n[00:01.00]星星在夜里闪烁\r\n[00:04.00]风轻轻吹过窗台\r\n";

fn fixture(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/lyrics")
        .join(name);
    std::fs::read(&path).unwrap_or_else(|e| panic!("failed to read {}: {e}", path.display()))
}

fn as_text(bytes: Option<Vec<u8>>) -> Option<String> {
    bytes.map(|b| String::from_utf8(b).expect("valid utf8"))
}

// parity: LyricsText.EachEncodingDecodesToTheSameText
#[test]
fn each_encoding_decodes_to_the_same_text() {
    assert_eq!(
        as_text(lyrics_utf8(
            &fixture("gb18030.lrc"),
            LyricsEncoding::Gb18030
        )),
        Some(SIMPLIFIED.to_owned())
    );
    assert_eq!(
        as_text(lyrics_utf8(
            &fixture("utf16le.lrc"),
            LyricsEncoding::Utf16Le
        )),
        Some(SIMPLIFIED.to_owned())
    );
    assert_eq!(
        as_text(lyrics_utf8(
            &fixture("utf16be.lrc"),
            LyricsEncoding::Utf16Be
        )),
        Some(SIMPLIFIED.to_owned())
    );
    assert_eq!(
        as_text(lyrics_utf8(&fixture("big5.lrc"), LyricsEncoding::Big5)),
        Some("[ti:夜空]\r\n[00:01.00]星星在夜裡閃爍\r\n[00:04.00]風輕輕吹過窗台\r\n".to_owned())
    );
    let utf8 = as_text(lyrics_utf8(&fixture("enhanced.lrc"), LyricsEncoding::Utf8)).unwrap();
    assert!(
        utf8.starts_with("[ti:Twinkle"),
        "got prefix: {}",
        &utf8[..12.min(utf8.len())]
    );
}

// parity: LyricsText.EncodingsAreDetected
#[test]
fn encodings_are_detected() {
    assert_eq!(
        detect_lyrics_encoding(&fixture("utf16le.lrc")),
        LyricsEncoding::Utf16Le
    );
    assert_eq!(
        detect_lyrics_encoding(&fixture("utf16be.lrc")),
        LyricsEncoding::Utf16Be
    );
    assert_eq!(
        detect_lyrics_encoding(&fixture("decoded.krc")),
        LyricsEncoding::Utf8
    );
    assert_eq!(
        detect_lyrics_encoding(&fixture("gb18030.lrc")),
        LyricsEncoding::Gb18030
    );
}

// parity: LyricsText.BytesThatAreNotTextInTheEncodingAreRefused
#[test]
fn bytes_that_are_not_text_in_the_encoding_are_refused() {
    assert_eq!(
        lyrics_utf8(&fixture("gb18030.lrc"), LyricsEncoding::Utf8),
        None
    );
    assert_eq!(
        lyrics_utf8(&fixture("utf16le.lrc"), LyricsEncoding::Utf8),
        None
    );
}
