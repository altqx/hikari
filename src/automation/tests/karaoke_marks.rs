use std::path::PathBuf;

use hikari_ass::{
    KARA_FROM_KEY, KARA_SOURCE_KEY, SaveOptions, encode_ass, extradata_value, load_ass,
};
use hikari_automation::{mark_generated_lines_with, random_kara_token};
use hikari_document::SubtitleDocument;
use hikari_subtitle::{Line, LineId, SharedLine};

const KARAOKE_SCRIPT: &[u8] =
    b"[Script Info]\nScriptType: v4.00+\nPlayResX: 640\nPlayResY: 360\n\n\
[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\fad(100,100)}\n\
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k50}ka{\\k50}ra\n\
Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,fx,{\\fad(100,100)}ka\n\
Dialogue: 0,0:00:01.50,0:00:02.00,Default,,0,0,0,fx,{\\fad(100,100)}ra\n\
Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,karaoke,{\\k100}oke\n";

fn fixture(name: &str) -> Vec<u8> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src/")
        .parent()
        .expect("repo root")
        .to_path_buf();
    std::fs::read(root.join("tests/fixtures/aegisub-extradata").join(name))
        .unwrap_or_else(|e| panic!("read fixture {name}: {e}"))
}

fn load_doc(bytes: &[u8]) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(bytes).document)
}

fn save_doc(doc: &SubtitleDocument) -> Vec<u8> {
    encode_ass(doc.parts(), SaveOptions::default())
}

fn edit_line(doc: &mut SubtitleDocument, id: LineId, f: impl FnOnce(&mut Line)) {
    let mut updated = (**doc.line(id).expect("line exists")).clone();
    f(&mut updated);
    updated.edited = true;
    assert!(doc.replace_line(SharedLine::new(updated)));
}

fn generated(pairs: &[(usize, usize)]) -> SubtitleDocument {
    let mut doc = load_doc(KARAOKE_SCRIPT);
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    for &(line, source) in pairs {
        edit_line(&mut doc, ids[line], |l| l.generated_from = ids[source]);
    }
    doc
}

fn value_at(doc: &SubtitleDocument, row: usize, key: &[u8]) -> Option<Vec<u8>> {
    let line = doc.lines().nth(row)?;
    extradata_value(&line.extra, key).map(<[u8]>::to_vec)
}

fn token_seq(given: &'static [&'static [u8]]) -> impl FnMut() -> Vec<u8> {
    let mut next = 0usize;
    move || {
        let tok = given[next];
        next += 1;
        tok.to_vec()
    }
}

// parity: KaraokeMarks.AGeneratedLineAndItsKaraokeLineShareAToken
#[test]
fn a_generated_line_and_its_karaoke_line_share_a_token() {
    let mut doc = generated(&[(2, 1), (3, 1)]);
    mark_generated_lines_with(&mut doc, token_seq(&[b"abcdefgh"]));
    assert_eq!(
        value_at(&doc, 1, KARA_SOURCE_KEY).as_deref(),
        Some(b"1;abcdefgh".as_slice())
    );
    assert_eq!(
        value_at(&doc, 2, KARA_FROM_KEY).as_deref(),
        Some(b"1;abcdefgh".as_slice())
    );
    assert_eq!(
        value_at(&doc, 3, KARA_FROM_KEY).as_deref(),
        Some(b"1;abcdefgh".as_slice())
    );
    for row in [0usize, 4] {
        assert!(doc.lines().nth(row).expect("row").extra.is_empty());
    }
    let file = save_doc(&doc);
    let reopened = load_doc(&file);
    let lines: Vec<_> = reopened.lines().collect();
    assert_eq!(lines[2].generated_from, lines[1].id);
    assert_eq!(lines[3].generated_from, lines[1].id);
    assert_eq!(lines[1].generated_from.0, 0);
    let mut again = load_doc(&file);
    mark_generated_lines_with(&mut again, token_seq(&[]));
    assert_eq!(save_doc(&again), file);
}

// parity: KaraokeMarks.AGeneratedLineLosesTheKaraokeLinesTokenItWasCopiedWith
#[test]
fn a_generated_line_loses_the_karaoke_lines_token_it_was_copied_with() {
    let mut doc = generated(&[(2, 1)]);
    mark_generated_lines_with(&mut doc, token_seq(&[b"abcdefgh"]));
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    let source_extra = doc.line(ids[1]).expect("row 1").extra.clone();
    edit_line(&mut doc, ids[3], |l| {
        l.extra = source_extra;
        l.generated_from = ids[1];
    });
    mark_generated_lines_with(&mut doc, token_seq(&[]));
    assert_eq!(value_at(&doc, 3, KARA_SOURCE_KEY), None);
    assert_eq!(
        value_at(&doc, 3, KARA_FROM_KEY).as_deref(),
        Some(b"1;abcdefgh".as_slice())
    );
}

// parity: KaraokeMarks.AKaraokeLineCopiedWithItsTokenGetsANewOne
#[test]
fn a_karaoke_line_copied_with_its_token_gets_a_new_one() {
    let mut doc = generated(&[(2, 1)]);
    mark_generated_lines_with(&mut doc, token_seq(&[b"abcdefgh"]));
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    let source_extra = doc.line(ids[1]).expect("row 1").extra.clone();
    edit_line(&mut doc, ids[4], |l| l.extra = source_extra);
    edit_line(&mut doc, ids[3], |l| l.generated_from = ids[4]);
    mark_generated_lines_with(&mut doc, token_seq(&[b"abcdefgh", b"ijklmnop"]));
    assert_eq!(
        value_at(&doc, 1, KARA_SOURCE_KEY).as_deref(),
        Some(b"1;abcdefgh".as_slice())
    );
    assert_eq!(
        value_at(&doc, 4, KARA_SOURCE_KEY).as_deref(),
        Some(b"1;ijklmnop".as_slice())
    );
    assert_eq!(
        value_at(&doc, 3, KARA_FROM_KEY).as_deref(),
        Some(b"1;ijklmnop".as_slice())
    );
    let reopened = load_doc(&save_doc(&doc));
    let lines: Vec<_> = reopened.lines().collect();
    assert_eq!(lines[2].generated_from, lines[1].id);
    assert_eq!(lines[3].generated_from, lines[4].id);
}

// parity: KaraokeMarks.RandomTokensAreEightBase32Letters
#[test]
fn random_tokens_are_eight_base32_letters() {
    let a = random_kara_token();
    let b = random_kara_token();
    assert_ne!(a, b);
    for token in [&a, &b] {
        assert_eq!(token.len(), 8);
        for &c in token {
            assert!(
                c.is_ascii_lowercase() || (b'2'..=b'7').contains(&c),
                "unexpected byte {c}"
            );
        }
    }
}

// parity: KaraokeMarks.HikarisSaveOfTheMarksIsTheGoldenFile
#[test]
fn hikaris_save_of_the_marks_is_the_golden_file() {
    let mut doc = generated(&[(2, 1), (3, 1)]);
    mark_generated_lines_with(&mut doc, token_seq(&[b"abcdefgh"]));
    let file = save_doc(&doc);
    assert_eq!(file, fixture("kara-marks-hikari.ass"));
}
