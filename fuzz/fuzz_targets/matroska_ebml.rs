#![no_main]

use hikari_matroska::{MatroskaCodec, list_attachments, matroska_document, matroska_line};
use hikari_tools::parse_timecodes;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let _ = list_attachments(std::io::Cursor::new(input));

    let line_ass = matroska_line(1234, 2000, input, MatroskaCodec::Ass);
    let _ = matroska_document(input, &[line_ass], MatroskaCodec::Ass);
    let line_text = matroska_line(1001, 1499, input, MatroskaCodec::Text);
    let _ = matroska_document(&[], &[line_text], MatroskaCodec::Text);

    if let Ok(text) = std::str::from_utf8(input) {
        let _ = parse_timecodes(text);
    }
});
