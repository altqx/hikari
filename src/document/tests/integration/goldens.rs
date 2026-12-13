use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{Command, DocumentSession, DocumentTime, Line, SharedLine, SubtitleDocument};
use hikari_subtitle::AttachmentKind;
use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

fn repository_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../..")
}

fn goldens_dir() -> PathBuf {
    repository_root().join("tests/fixtures/document-goldens")
}

fn golden_inputs() -> Vec<String> {
    let manifest = fs::read_to_string(goldens_dir().join("inputs.txt")).expect("inputs.txt");
    let inputs: Vec<String> = manifest
        .lines()
        .filter(|line| !line.is_empty() && !line.starts_with('#'))
        .map(str::to_owned)
        .collect();
    assert!(!inputs.is_empty(), "inputs.txt lists no inputs");
    inputs
}

fn read_golden_entries(input: &str, input_bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let path = goldens_dir().join(format!("{}.golden", input.replace('/', "~")));
    let bytes = fs::read(&path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    let mut entries = BTreeMap::new();
    let mut rest = bytes.as_slice();
    while !rest.is_empty() {
        let newline = rest
            .iter()
            .position(|&c| c == b'\n')
            .expect("golden header newline");
        let header = std::str::from_utf8(&rest[..newline]).expect("ASCII golden header");
        rest = &rest[newline + 1..];
        let mut words = header
            .strip_prefix("== ")
            .expect("== <name> <length>")
            .split(' ');
        let name = words.next().expect("entry name").to_owned();
        let size = words.next().expect("entry size");
        if size == "input" {
            entries.insert(name, input_bytes.to_vec());
            continue;
        }
        let size: usize = size.parse().expect("byte count");
        entries.insert(name, rest[..size].to_vec());
        rest = &rest[size + 1..];
    }
    entries
}

fn variants_of(input: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::with_capacity(5);
    out.push(input.to_vec());
    for cut in [
        input.len() / 3,
        input.len() / 2,
        input.len() - input.len() / 7,
    ] {
        out.push(input[..cut].to_vec());
    }
    let mut flipped = input.to_vec();
    let mut i = 13usize;
    while i < flipped.len() {
        flipped[i] ^= 0x5a;
        i += 97;
    }
    out.push(flipped);
    out
}

fn all_save_modes(doc: &SubtitleDocument) -> [Vec<u8>; 4] {
    let parts = doc.parts();
    [
        encode_ass(parts, SaveOptions::default()),
        encode_ass(
            parts,
            SaveOptions {
                renderer: true,
                ..SaveOptions::default()
            },
        ),
        encode_ass(
            parts,
            SaveOptions {
                renderer: true,
                hide_original_on_video: true,
            },
        ),
        encode_ass(
            parts,
            SaveOptions {
                hide_original_on_video: true,
                ..SaveOptions::default()
            },
        ),
    ]
}

fn apply_golden_session_edits(session: &mut DocumentSession) {
    let first_id = session.document().lines().next().map(|l| l.id);
    let rev = session.revision();
    let touches: BTreeSet<_> = first_id.into_iter().collect();
    let font: Vec<u8> = (0..64usize).map(|i| ((i * 37) % 256) as u8).collect();

    session
        .run(Command::new(
            "Golden edits",
            rev,
            touches,
            false,
            move |doc| {
                if let Some(id) = first_id {
                    if let Some(existing) = doc.line(id) {
                        let mut updated = (**existing).clone();
                        updated.text = "Golden \u{e9}dit {\\i1}one{\\i0}".into();
                        updated.edited = true;
                        updated.unconfirmed = true;
                        let _ = doc.replace_line(SharedLine::new(updated));
                    }
                    let mut inserted = Line {
                        style: b"Default".to_vec(),
                        text: b"Inserted after".to_vec(),
                        ..Line::default()
                    };
                    inserted.start.value = DocumentTime::from_microseconds(1_000_000);
                    inserted.end.value = DocumentTime::from_microseconds(2_500_000);
                    let _ = doc.insert_line_after(id, &SharedLine::new(inserted));
                } else {
                    let mut appended = Line {
                        style: b"Default".to_vec(),
                        text: b"Appended to an empty script".to_vec(),
                        ..Line::default()
                    };
                    appended.start.value = DocumentTime::from_microseconds(0);
                    appended.end.value = DocumentTime::from_microseconds(1_500_000);
                    let _ = doc.append_line(&SharedLine::new(appended));
                }
                doc.set_hikari_property(b"golden", b"1".to_vec());
                doc.set_project_garbage(b"Video File", b"golden.mkv".to_vec());
                let _ = doc.add_attachment(AttachmentKind::Font, b"golden_0.ttf", &font);
                true
            },
        ))
        .expect("apply golden session edits");
}

// parity: DocumentSideBySide.TheRustAndCppReadersAndWritersAgree
#[test]
fn golden_inputs_truncated_and_corrupted_variants_roundtrip_and_undo_cleanly() {
    for input in golden_inputs() {
        let original = fs::read(repository_root().join(&input)).expect("read golden input");
        let golden = read_golden_entries(&input, &original);

        let loaded_original = load_ass(&original);
        let original_session = DocumentSession::from_loaded(loaded_original);
        let original_modes = all_save_modes(original_session.document());
        assert_eq!(original_modes[0], original, "{input}: unchanged roundtrip");
        assert_eq!(
            original_modes[1], golden["renderer"],
            "{input}: renderer golden"
        );
        assert_eq!(
            original_modes[2], golden["renderer-hidden"],
            "{input}: renderer-hidden golden"
        );
        assert_eq!(
            original_modes[3], golden["hidden"],
            "{input}: hidden golden"
        );

        for (idx, variant) in variants_of(&original).into_iter().enumerate() {
            let loaded = load_ass(&variant);
            let mut session = DocumentSession::from_loaded(loaded);
            let before_modes = all_save_modes(session.document());
            assert_eq!(
                before_modes[0], variant,
                "{input} variant {idx}: truncated/corrupted lossless roundtrip"
            );

            apply_golden_session_edits(&mut session);
            let after_modes = all_save_modes(session.document());
            assert_ne!(
                after_modes[0], before_modes[0],
                "{input} variant {idx}: edits mutate encoded output"
            );
            assert_eq!(
                encode_ass(&load_ass(&after_modes[0]).document, SaveOptions::default()),
                after_modes[0],
                "{input} variant {idx}: edited output roundtrips cleanly"
            );

            assert!(session.undo(), "{input} variant {idx}: undo");
            assert_eq!(
                all_save_modes(session.document()),
                before_modes,
                "{input} variant {idx}: undo restores all four encode modes"
            );

            assert!(session.redo(), "{input} variant {idx}: redo");
            assert_eq!(
                all_save_modes(session.document()),
                after_modes,
                "{input} variant {idx}: redo restores all four encode modes"
            );
        }
    }
}
