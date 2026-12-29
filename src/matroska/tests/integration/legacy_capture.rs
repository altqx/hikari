use std::path::PathBuf;

use hikari_matroska::{
    AttachmentReadLimits, AttachmentReader, EbmlAttachmentReader, MatroskaFailure,
};
use serde_json::Value;

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn observations() -> Vec<Value> {
    let path = repo_root()
        .join("tests/fixtures/legacy-observations/local-y9-demux-20261013/observations.jsonl");
    let text = std::fs::read_to_string(&path).expect("read observations.jsonl");
    text.lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| serde_json::from_str(l).expect("valid jsonl"))
        .collect()
}

fn fnv1a64(bytes: &[u8]) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{h:016x}")
}

fn attachment_display_name(
    track: i32,
    has_filename: bool,
    filename: &[u8],
    mimetype: &[u8],
) -> String {
    let mut name = if has_filename && !filename.is_empty() {
        match std::str::from_utf8(filename) {
            Ok(s) => s.to_owned(),
            Err(_) => filename.iter().map(|&b| char::from(b)).collect(),
        }
    } else {
        String::new()
    };
    name = name.replace('\\', "/");
    if let Some(slash) = name.rfind('/') {
        name = name[slash + 1..].to_owned();
    }
    if name == "." || name == ".." {
        name.clear();
    }
    if name.is_empty() {
        let opentype = mimetype == b"font/otf" || mimetype == b"application/vnd.ms-opentype";
        name = format!(
            "attachment_{track}{}",
            if opentype { ".otf" } else { ".ttf" }
        );
    }
    name
}

fn is_legacy_font_mime(mime: &[u8]) -> bool {
    matches!(
        mime,
        b"font/ttf" | b"font/otf" | b"application/x-truetype-font" | b"application/vnd.ms-opentype"
    )
}

#[test]
fn replays_the_legacy_font_list() {
    let cases = observations();
    let mut compared = 0usize;
    let reader = EbmlAttachmentReader;

    for case in &cases {
        if case["kind"].as_str() != Some("fonts") {
            continue;
        }
        let case_name = case["case"].as_str().unwrap();
        let file = repo_root()
            .join("tests/fixtures/matroska-muxed")
            .join(case["file"].as_str().unwrap());

        let result = reader.list(&file);
        if case["open"].as_bool() != Some(true) {
            assert_eq!(
                result.unwrap_err().failure,
                MatroskaFailure::CannotOpen,
                "{case_name}"
            );
            compared += 1;
            continue;
        }
        let attachments = result.expect(case_name);
        let fonts: Vec<_> = attachments
            .into_iter()
            .filter(|a| is_legacy_font_mime(&a.mimetype))
            .collect();
        let expected = case["fonts"].as_array().unwrap();
        assert_eq!(fonts.len(), expected.len(), "{case_name}");
        for (actual, exp) in fonts.iter().zip(expected.iter()) {
            let name = attachment_display_name(
                actual.track,
                actual.has_filename,
                &actual.filename,
                &actual.mimetype,
            );
            assert_eq!(name, exp["name"].as_str().unwrap(), "{case_name}");
            assert_eq!(actual.size, exp["size"].as_u64().unwrap(), "{case_name}");
            let uid = actual.uid.expect(case_name);
            let blob = reader
                .read_attachment(&file, uid, AttachmentReadLimits::default())
                .expect(case_name);
            assert_eq!(blob.data.len() as u64, actual.size, "{case_name}");
            assert_eq!(
                fnv1a64(&blob.data),
                exp["fnv1a64"].as_str().unwrap(),
                "{case_name}"
            );
        }
        compared += 1;
    }
    assert_eq!(compared, 3);
}

#[test]
fn ebml_attachment_reader_lists_reads_and_enforces_limits() {
    let reader = EbmlAttachmentReader;
    let multi = repo_root().join("tests/fixtures/matroska-muxed/multi.mkv");
    let listed = reader.list(&multi).expect("list multi.mkv attachments");
    assert_eq!(listed.len(), 5);
    assert_eq!(listed[0].filename, b"a.ttf");
    assert_eq!(listed[0].mimetype, b"font/ttf");
    assert_eq!(listed[0].size, 21);

    let uid = listed[0].uid.expect("mkvmerge assigns FileUID");
    let blob = reader
        .read_attachment(&multi, uid, AttachmentReadLimits::default())
        .expect("read attachment by uid");
    assert_eq!(blob.meta, listed[0]);
    assert_eq!(fnv1a64(&blob.data), "74f55900669a80a8");

    let tiny_limits = AttachmentReadLimits {
        max_attachment_bytes: 4,
        max_total_bytes: 4,
        max_attachments: 10,
    };
    assert_eq!(
        reader
            .read_attachment(&multi, uid, tiny_limits)
            .unwrap_err()
            .failure,
        MatroskaFailure::LimitExceeded
    );
    assert_eq!(
        reader
            .read_attachment(&multi, 0xDEAD_BEEF, AttachmentReadLimits::default())
            .unwrap_err()
            .failure,
        MatroskaFailure::NotFound
    );
}
