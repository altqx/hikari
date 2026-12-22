#![no_main]

use hikari_matroska::{
    AttachmentReadLimits, MatroskaCodec, TimecodesRules, list_attachments, matroska_codec,
    matroska_document, matroska_line, offered_tracks, parse_attachments_bytes,
    parse_subtitles_bytes, parse_timecodes, parse_tracks_bytes,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let limits = AttachmentReadLimits {
        max_attachment_bytes: 256 * 1024,
        max_total_bytes: 512 * 1024,
        max_attachments: 64,
    };
    let _ = parse_attachments_bytes(input, limits);
    let _ = list_attachments(std::io::Cursor::new(input));
    if let Ok(tracks) = parse_tracks_bytes(input) {
        let offered = offered_tracks(&tracks);
        if let Some(first) = offered.first()
            && let Ok(subs) = parse_subtitles_bytes(input, first.track)
        {
            let codec = matroska_codec(&first.codec);
            let lines: Vec<Vec<u8>> = subs
                .packets
                .iter()
                .take(64)
                .map(|p| matroska_line(p.start, p.duration, &p.line, codec))
                .collect();
            let _ = matroska_document(&subs.codec_private, &lines, codec);
        }
    }

    let line_ass = matroska_line(1234, 2000, input, MatroskaCodec::Ass);
    let _ = matroska_document(input, &[line_ass], MatroskaCodec::Ass);
    let line_text = matroska_line(1001, 1499, input, MatroskaCodec::Text);
    let _ = matroska_document(&[], &[line_text], MatroskaCodec::Text);

    if let Ok(text) = std::str::from_utf8(input) {
        let _ = parse_timecodes(text, TimecodesRules::default());
    }
});
