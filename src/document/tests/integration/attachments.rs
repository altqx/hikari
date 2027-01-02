#![forbid(unsafe_code)]

use crate::io::TempDir;
use hikari_ass::{SaveOptions, encode_ass, load_ass, load_srt};
use hikari_document::{
    AttachmentFile, AttachmentKind, AttachmentList, AttachmentWarning, Document, DocumentSession,
    ExtractOutcome, LARGE_ATTACHMENT_BYTES, LARGE_TOTAL_BYTES, atomic_write, attach_loaded_files,
    attachment_file_path, attachment_rows, can_attach, extract_attachment, load_ass_file_sync,
    load_attachment_files, remove_attachments, safe_attachment_name,
};
use hikari_subtitle::encode_ass_attachment;
use std::fs;
use std::path::{Path, PathBuf};

fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../tests/fixtures/attachments")
        .join(name)
}

fn write_script(dir: &Path, name: &str) -> PathBuf {
    let path = dir.join(name);
    let script = concat!(
        "[Script Info]\n",
        "ScriptType: v4.00+\n\n",
        "[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n"
    );
    fs::write(&path, script).unwrap();
    path
}

fn restricted_font_bytes() -> Vec<u8> {
    let mut font = Vec::new();
    let put = |buf: &mut Vec<u8>, value: u64, width: usize| {
        for shift in (0..width).rev().map(|k| k * 8) {
            buf.push(((value >> shift) & 0xFF) as u8);
        }
    };
    put(&mut font, 0x0001_0000, 4);
    put(&mut font, 1, 2);
    put(&mut font, 0, 6);
    put(&mut font, 0x4F53_2F32, 4);
    put(&mut font, 0, 4);
    put(&mut font, 28, 4);
    put(&mut font, 10, 4);
    put(&mut font, 0x0004, 2);
    put(&mut font, 500, 2);
    put(&mut font, 400, 2);
    put(&mut font, 5, 2);
    put(&mut font, 0x0002, 2);
    font
}

fn attach_files(session: &mut DocumentSession, kind: AttachmentKind, paths: &[PathBuf]) -> bool {
    load_attachment_files(paths).is_ok_and(|files| match kind {
        AttachmentKind::Font => attach_loaded_files(session, &files, &[]),
        AttachmentKind::Graphic => attach_loaded_files(session, &[], &files),
    })
}

fn attachment_warnings(
    session: &DocumentSession,
    fonts: bool,
    paths: &[PathBuf],
) -> Vec<AttachmentWarning> {
    let files = load_attachment_files(paths).unwrap();
    let (fonts, graphics) = if fonts {
        (files, vec![])
    } else {
        (vec![], files)
    };
    hikari_document::attachment_warnings(session, &fonts, &graphics)
}

fn session_with_graphics(files: &[(&str, &[u8])]) -> DocumentSession {
    let mut script = b"[Script Info]\nScriptType: v4.00+\n\n[Graphics]\n".to_vec();
    for (name, bytes) in files {
        script.extend(format!("filename: {name}\n").bytes());
        for line in encode_ass_attachment(bytes) {
            script.extend(line);
            script.push(b'\n');
        }
    }
    DocumentSession::new(Document::new(load_ass(&script).document), false)
}

fn row_names(session: &DocumentSession) -> Vec<String> {
    attachment_rows(session)
        .into_iter()
        .map(|row| row.name)
        .collect()
}

#[test]
fn attaching_and_removing_are_undo_steps_that_save() {
    let dir = TempDir::new("undo-save");
    let script_path = write_script(dir.path(), "attach.ass");
    let mut session =
        DocumentSession::from_loaded(load_ass_file_sync(&script_path, None).unwrap().loaded);

    let font = fixture("HikariAttachedTest.ttf");
    let png = fixture("red.png");
    let font_bytes = fs::read(&font).unwrap();

    assert!(can_attach(&session));
    assert!(attachment_rows(&session).is_empty());

    assert!(attach_files(
        &mut session,
        AttachmentKind::Font,
        std::slice::from_ref(&font)
    ));
    assert!(attach_files(
        &mut session,
        AttachmentKind::Graphic,
        std::slice::from_ref(&png)
    ));
    assert_eq!(
        row_names(&session),
        vec!["HikariAttachedTest_0.ttf", "red.png"]
    );
    let first = &attachment_rows(&session)[0];
    assert!(first.font);
    assert_eq!(first.size, font_bytes.len());

    let history = session.history_steps();
    assert_eq!(history[history.len() - 2].name, b"Attach fonts");
    assert_eq!(history[history.len() - 1].name, b"Attach graphics");

    assert!(session.undo());
    assert_eq!(row_names(&session), vec!["HikariAttachedTest_0.ttf"]);
    assert!(session.redo());
    assert!(remove_attachments(&mut session, &[0]));
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Remove attachment"
    );
    assert_eq!(row_names(&session), vec!["red.png"]);

    assert!(!attach_files(
        &mut session,
        AttachmentKind::Font,
        &[dir.path().join("missing.ttf")]
    ));
    assert_eq!(attachment_rows(&session).len(), 1);

    assert!(attach_files(
        &mut session,
        AttachmentKind::Font,
        &[font.clone(), font.clone()]
    ));
    assert_eq!(attachment_rows(&session).len(), 3);
    assert!(remove_attachments(&mut session, &[2, 0, 2]));
    assert_eq!(row_names(&session), vec!["HikariAttachedTest_0.ttf"]);
    assert_eq!(
        session.history_steps().last().unwrap().name,
        b"Remove attachment"
    );

    let bytes = encode_ass(session.parts(), SaveOptions::default());
    atomic_write(&script_path, &bytes, None).unwrap();
    let saved = fs::read_to_string(&script_path).unwrap();
    assert!(
        saved.contains("\n\n[Fonts]\nfontname: HikariAttachedTest_0.ttf\n")
            || saved.contains("\r\n\r\n[Fonts]\r\nfontname: HikariAttachedTest_0.ttf\r\n"),
        "saved script missing [Fonts] header: {saved}"
    );
    assert!(!saved.contains("[Graphics]"));

    let reopened =
        DocumentSession::from_loaded(load_ass_file_sync(&script_path, None).unwrap().loaded);
    assert_eq!(row_names(&reopened), vec!["HikariAttachedTest_0.ttf"]);

    let out = attachment_file_path(dir.path(), &reopened, 0).unwrap();
    assert_eq!(out.file_name().unwrap(), "HikariAttachedTest_0.ttf");
    assert_eq!(
        extract_attachment(&reopened, 0, &out, false),
        ExtractOutcome::Written
    );
    assert_eq!(fs::read(&out).unwrap(), font_bytes);
    assert_eq!(
        extract_attachment(&reopened, 0, &out, false),
        ExtractOutcome::Exists
    );
    fs::write(&out, b"old").unwrap();
    assert_eq!(
        extract_attachment(&reopened, 0, &out, true),
        ExtractOutcome::Written
    );
    assert_eq!(fs::read(&out).unwrap(), font_bytes);
}

#[test]
fn large_files_and_restricted_fonts_ask_first() {
    let dir = TempDir::new("warnings");
    let script_path = write_script(dir.path(), "warn.ass");
    let session =
        DocumentSession::from_loaded(load_ass_file_sync(&script_path, None).unwrap().loaded);

    let font = fixture("HikariAttachedTest.ttf");
    assert!(attachment_warnings(&session, true, std::slice::from_ref(&font)).is_empty());

    let restricted = dir.path().join("Locked.ttf");
    fs::write(&restricted, restricted_font_bytes()).unwrap();
    let licence = attachment_warnings(&session, true, &[font, restricted.clone()]);
    assert_eq!(
        licence,
        vec![AttachmentWarning::RestrictedLicence {
            name: String::from("Locked.ttf"),
        }]
    );
    assert!(attachment_warnings(&session, false, &[restricted]).is_empty());

    let big_size = 11 * 1024 * 1024;
    let big = dir.path().join("big.png");
    fs::write(&big, vec![b'x'; big_size]).unwrap();
    let large = attachment_warnings(&session, false, std::slice::from_ref(&big));
    assert_eq!(
        large,
        vec![AttachmentWarning::LargeFile {
            name: String::from("big.png"),
            bytes: big_size as u64,
        }]
    );
    assert!(big_size as u64 > LARGE_ATTACHMENT_BYTES);

    let five = vec![big.clone(), big.clone(), big.clone(), big.clone(), big];
    let total = attachment_warnings(&session, false, &five);
    assert_eq!(total.len(), 6);
    assert_eq!(
        total.last(),
        Some(&AttachmentWarning::LargeTotal {
            bytes: 5 * big_size as u64,
        })
    );
    assert!(5 * big_size as u64 > LARGE_TOTAL_BYTES);
}

#[test]
fn other_formats_take_no_attachments() {
    let srt = b"1\n00:00:00,000 --> 00:00:01,000\nx\n";
    let mut session = DocumentSession::new(Document::new(load_srt(srt).document), false);
    assert!(!can_attach(&session));
    assert!(!attach_files(
        &mut session,
        AttachmentKind::Font,
        &[fixture("HikariAttachedTest.ttf")]
    ));
    assert!(attachment_rows(&session).is_empty());
}

#[test]
fn the_window_lists_removes_and_follows_undo() {
    let dir = TempDir::new("window");
    let script_path = write_script(dir.path(), "window.ass");
    let mut session =
        DocumentSession::from_loaded(load_ass_file_sync(&script_path, None).unwrap().loaded);
    assert!(attach_files(
        &mut session,
        AttachmentKind::Graphic,
        &[fixture("red.png")]
    ));

    let mut model = AttachmentList::from_session(&session);
    assert_eq!(model.rows().len(), 1);
    assert_eq!(model.rows()[0].name, "red.png");
    assert!(!model.is_empty());
    assert!(!model.can_remove());
    assert!(!model.can_extract());

    model.choose(0, false, false);
    assert!(model.can_remove());
    assert!(model.can_extract());

    assert!(remove_attachments(&mut session, &model.selected_rows()));
    model.sync(&session);
    assert_eq!(model.rows().len(), 0);
    assert!(model.is_empty());
    assert!(!model.can_remove());
    assert!(!model.can_extract());

    assert!(session.undo());
    model.sync(&session);
    assert_eq!(model.rows().len(), 1);
    assert_eq!(model.rows()[0].name, "red.png");
    assert!(model.can_attach());
}

#[test]
fn the_selection_stays_on_its_attachments_when_others_come_and_go() {
    let mut session =
        session_with_graphics(&[("a", b"1"), ("b", b"2"), ("same", b"3"), ("same", b"3")]);
    let mut list = AttachmentList::from_session(&session);
    list.choose(1, false, false);
    list.choose(3, false, true);
    assert!(remove_attachments(&mut session, &[0]));
    list.sync(&session);
    assert_eq!(list.selected_rows(), [0, 2]);
    assert!(remove_attachments(&mut session, &[0]));
    list.sync(&session);
    assert_eq!(list.selected_rows(), [1]);
}

#[test]
fn fonts_and_graphics_dropped_together_are_one_step() {
    let mut session = session_with_graphics(&[("a.png", b"1")]);
    let file = |name: &str| AttachmentFile {
        name: name.to_owned(),
        bytes: b"bytes".to_vec(),
    };
    assert!(attach_loaded_files(
        &mut session,
        &[file("Sans.ttf")],
        &[file("b.png")]
    ));
    let names = |session: &DocumentSession| -> Vec<(String, bool)> {
        let rows = hikari_document::attachment_rows(session).into_iter();
        rows.map(|row| (row.name, row.font)).collect()
    };
    let mut added = names(&session);
    added.sort();
    let expected = [("Sans_0.ttf", true), ("a.png", false), ("b.png", false)];
    assert_eq!(added, expected.map(|(name, font)| (name.to_owned(), font)));
    assert!(session.undo());
    assert_eq!(names(&session), [("a.png".to_owned(), false)]);
}

#[test]
fn extract_refuses_directories_and_symlinks() {
    let dir = TempDir::new("safety");
    let script_path = write_script(dir.path(), "safety.ass");
    let mut session =
        DocumentSession::from_loaded(load_ass_file_sync(&script_path, None).unwrap().loaded);
    assert!(attach_files(
        &mut session,
        AttachmentKind::Graphic,
        &[fixture("red.png")]
    ));

    let subdir = dir.path().join("folder");
    fs::create_dir(&subdir).unwrap();
    assert_eq!(
        extract_attachment(&session, 0, &subdir, true),
        ExtractOutcome::Failed
    );

    #[cfg(unix)]
    {
        let victim = dir.path().join("victim.txt");
        fs::write(&victim, b"keep").unwrap();
        let link = dir.path().join("link.png");
        std::os::unix::fs::symlink(&victim, &link).unwrap();
        assert_eq!(
            extract_attachment(&session, 0, &link, true),
            ExtractOutcome::Failed
        );
        assert_eq!(
            extract_attachment(&session, 0, &link, false),
            ExtractOutcome::Failed
        );
        assert_eq!(fs::read(&victim).unwrap(), b"keep");
    }
}

#[test]
fn rows_are_chosen_like_qt_final() {
    let session = session_with_graphics(&[("a", b"1"), ("b", b"2"), ("c", b"3"), ("d", b"4")]);
    let mut model = AttachmentList::from_session(&session);
    let (shift, ctrl) = (true, true);

    model.choose(1, false, false);
    model.choose(3, shift, false);
    assert_eq!(model.selected_rows(), [1, 2, 3]);
    model.choose(0, shift, false);
    assert_eq!(model.selected_rows(), [0, 1]);
    model.choose(3, false, ctrl);
    model.choose(0, false, ctrl);
    assert_eq!(model.selected_rows(), [1, 3]);
    model.choose(9, false, false);
    assert_eq!(model.selected_rows(), [1, 3]);

    model.step(true, false, false);
    assert_eq!(model.selected_rows(), [1]);
    model.step(false, false, false);
    model.step(false, false, false);
    assert_eq!(model.selected_rows(), [0]);
}

#[test]
fn attachment_names_never_leave_the_chosen_folder() {
    let cases: &[(&str, Option<&str>, Option<&str>)] = &[
        ("font.ttf", Some("font.ttf"), Some("font.ttf")),
        ("../../evil.ttf", Some("evil.ttf"), Some("evil.ttf")),
        ("..\\..\\evil.ttf", Some("evil.ttf"), Some("evil.ttf")),
        ("/etc/passwd", Some("passwd"), Some("passwd")),
        ("C:\\Windows\\evil.dll", Some("evil.dll"), Some("evil.dll")),
        (
            "\\\\host\\share\\evil.dll",
            Some("evil.dll"),
            Some("evil.dll"),
        ),
        ("", None, None),
        (".", None, None),
        ("..", None, None),
        ("folder/", None, None),
        ("a/..", None, None),
        ("a\0b", None, Some("a_b")),
        ("C:evil.ttf", Some("C:evil.ttf"), Some("C_evil.ttf")),
        ("a.ttf:stream", Some("a.ttf:stream"), Some("a.ttf_stream")),
        ("... ", Some("... "), None),
        ("name.ttf. .", Some("name.ttf. ."), Some("name.ttf")),
        ("CON", Some("CON"), Some("_CON")),
        ("nul.ttf", Some("nul.ttf"), Some("_nul.ttf")),
        ("Com1 .png", Some("Com1 .png"), Some("_Com1 .png")),
        (
            "LPT\u{b9}.png",
            Some("LPT\u{b9}.png"),
            Some("_LPT\u{b9}.png"),
        ),
        ("console.png", Some("console.png"), Some("console.png")),
        ("COM10.png", Some("COM10.png"), Some("COM10.png")),
    ];
    for (raw, unix, windows) in cases {
        assert_eq!(
            safe_attachment_name(raw, false).as_deref(),
            *unix,
            "{raw:?}"
        );
        assert_eq!(
            safe_attachment_name(raw, true).as_deref(),
            *windows,
            "{raw:?} on Windows"
        );
    }

    let folder = Path::new("picked");
    let hostile: Vec<(&str, &[u8])> = cases[1..6].iter().map(|c| (c.0, &b"x"[..])).collect();
    let session = session_with_graphics(&hostile);
    assert_eq!(attachment_rows(&session).len(), hostile.len());
    for row in 0..hostile.len() {
        let path = attachment_file_path(folder, &session, row).unwrap();
        assert_eq!(path.parent(), Some(folder), "{path:?}");
    }
}

#[test]
fn extracting_duplicates_keeps_the_first_until_replaced() {
    let dir = TempDir::new("duplicates");
    let session = session_with_graphics(&[("same.png", b"first"), ("x/same.png", b"second")]);
    let target = attachment_file_path(dir.path(), &session, 0).unwrap();
    assert_eq!(
        attachment_file_path(dir.path(), &session, 1).unwrap(),
        target
    );

    let steps = [
        (0, false, ExtractOutcome::Written, &b"first"[..]),
        (1, false, ExtractOutcome::Exists, b"first"),
        (1, true, ExtractOutcome::Written, b"second"),
    ];
    for (row, replace, outcome, content) in steps {
        assert_eq!(extract_attachment(&session, row, &target, replace), outcome);
        assert_eq!(fs::read(&target).unwrap(), content);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
