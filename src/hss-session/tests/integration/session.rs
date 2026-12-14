use crate::{MemoryIncludes, fixtures, line_of, open, replace};
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, parse_hss};
use hikari_hss_session::{HssSaveRefusal, LockReason, UnsupportedEdit, open_hss};
use hikari_subtitle::SharedLine;
use std::collections::HashMap;

fn lf_without_bom(bytes: &[u8]) -> Vec<u8> {
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes);
    let mut out = Vec::with_capacity(bytes.len());
    for (i, &b) in bytes.iter().enumerate() {
        if !(b == b'\r' && bytes.get(i + 1) == Some(&b'\n')) {
            out.push(b);
        }
    }
    out
}

#[test]
fn conformance_fixtures_open_as_documents_and_save_back_byte_for_byte() {
    let mut checked = 0;
    for entry in std::fs::read_dir(fixtures()).unwrap() {
        let path = entry.unwrap().path();
        if path.extension().is_none_or(|ext| ext != "hss") {
            continue;
        }
        let bytes = std::fs::read(&path).unwrap();
        let opened = open_hss(&bytes, None);
        let doc = SubtitleDocument::new(opened.loaded.document);
        match opened.binding.encode(&doc) {
            Ok(save) => {
                assert_eq!(save.bytes, lf_without_bom(&bytes), "{}", path.display());
                let again = save.binding.encode(&doc).unwrap();
                assert_eq!(again.bytes, save.bytes, "{} after rebase", path.display());
                checked += 1;
            }
            Err(HssSaveRefusal::ReadOnly(reasons)) => {
                assert!(!reasons.is_empty());
                assert!(path.ends_with("invalid-syntax.hss"), "{}", path.display());
            }
            Err(other) => panic!("{}: {other:?}", path.display()),
        }
    }
    assert!(checked >= 5, "only {checked} fixtures round-tripped");
}

fn blocks_of(bytes: &[u8]) -> Vec<String> {
    String::from_utf8(bytes.to_vec())
        .unwrap()
        .split("\n\n")
        .map(str::to_owned)
        .collect()
}

#[test]
fn edits_lay_out_only_the_changed_blocks_and_keep_ids() {
    let source = std::fs::read(fixtures().join("valid-all-blocks.hss")).unwrap();
    let opened = open_hss(&source, None);
    let mut doc = SubtitleDocument::new(opened.loaded.document);
    let binding = opened.binding;

    let mut hana = line_of(&doc, &binding, "p7d4n2ce", 0);
    hana.text = b"{\\an8}To the temple.".to_vec();
    replace(&mut doc, hana);
    let saved = binding.encode(&doc).unwrap();

    let before = blocks_of(&source);
    let after = blocks_of(&saved.bytes);
    assert_eq!(before.len(), after.len());
    let changed: Vec<&String> = before
        .iter()
        .zip(&after)
        .filter(|(a, b)| a != b)
        .map(|(_, b)| b)
        .collect();
    assert_eq!(changed.len(), 1);
    assert!(changed[0].contains("> {\\an8}To the temple."));
    assert!(changed[0].contains("x-review-tag: check-kanji"));
    assert!(changed[0].contains("speaker: Hana Sato"));
    assert!(!changed[0].contains("origin:"), "a hand edit drops origin");

    let binding = saved.binding;
    let first = line_of(&doc, &binding, "k3m5x2qa", 0);
    let comment = line_of(&doc, &binding, "x2b6t7mq", 0);
    let mut added = first.clone();
    added.text = b"Wait!".to_vec();
    doc.insert_line_after(first.id, &SharedLine::new(added))
        .unwrap();
    assert!(doc.remove_line(comment.id));
    assert!(doc.set_script_info(b"Title", b"Episode 5".to_vec()));

    let saved = binding.encode(&doc).unwrap();
    let reparsed = parse_hss(&saved.bytes).document;
    assert!(reparsed.read_only.is_empty());
    assert_eq!(reparsed.header.title.as_deref(), Some("Episode 5"));
    assert_eq!(reparsed.header.episode.as_deref(), Some("04"));
    assert_eq!(reparsed.header.includes.len(), 2);
    let order: Vec<String> = reparsed
        .blocks
        .iter()
        .filter_map(|b| match b {
            HssBlock::Line(l) => Some(format!("{}:{}", l.id, l.text)),
            HssBlock::Karaoke(k) => Some(format!("{}:karaoke", k.id)),
            _ => None,
        })
        .collect();
    assert_eq!(order.len(), 4);
    assert_eq!(order[0], "k3m5x2qa:Where are you going?");
    assert!(order[1].ends_with(":Wait!"));
    assert!(order[2].starts_with("p7d4n2ce:"));
    assert_eq!(order[3], "r6m2q4za:karaoke");

    assert_eq!(saved.binding.encode(&doc).unwrap().bytes, saved.bytes);
}

const LOCKED: &str = "HikariSub Source 1
seed: q4m7d2xa
include: op.hss

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> Hello

[karaoke r6m2q4za] 5 8
style: Default
~ 0 hi
~ 100 ka
kanji-style: Default
kanji:
  2 光
translation: Light
";

const OP: &str = "HikariSub Source 1

@b2b3c4d5 0 1
style: Default
> La la
";

#[test]
fn locked_lines_refuse_to_save_instead_of_dropping_edits() {
    let includes = MemoryIncludes(HashMap::from([("op.hss", OP)]));
    let cases: [(&str, usize, bool, LockReason); 4] = [
        ("r6m2q4za", 0, false, LockReason::Karaoke),
        ("r6m2q4za", 1, true, LockReason::KaraokePart),
        ("b2b3c4d5", 0, false, LockReason::Included),
        ("b2b3c4d5", 0, true, LockReason::Included),
    ];
    for (id, nth, remove, lock) in cases {
        let (mut doc, binding) = open(LOCKED, &includes);
        assert_eq!(binding.encode(&doc).unwrap().bytes, LOCKED.as_bytes());
        let mut line = line_of(&doc, &binding, id, nth);
        let target = line.id;
        let expected = if remove {
            assert!(doc.remove_line(target));
            UnsupportedEdit::LockedLineRemoved { line: target, lock }
        } else {
            line.text.extend_from_slice(b" edited");
            replace(&mut doc, line);
            UnsupportedEdit::LockedLineEdited { line: target, lock }
        };
        assert_eq!(
            binding.encode(&doc).unwrap_err(),
            HssSaveRefusal::Unsupported(vec![expected]),
            "{id} #{nth}"
        );
    }
}
