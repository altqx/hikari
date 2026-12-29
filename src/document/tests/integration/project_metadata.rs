use hikari_ass::{SaveOptions, encode_ass, load_ass, load_subtitle};
use hikari_document::document_files::{
    NewFileStyles, ProjectGarbageEdit, aegisub_decimal, apply_project_garbage_edits,
    aspect_garbage, select_saved_active_line,
};
use hikari_document::{
    Document, DocumentId, DocumentSession, SavePlan, Selection, SubtitleFormat,
    document_with_save_extras,
};
use hikari_subtitle::{LineId, decode_style, decode_styles};

const K_ASS: &str = "[Script Info]\nTitle: t\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n";

#[test]
fn a_new_document_starts_with_the_new_file_styles() {
    let made = |styles: Option<&NewFileStyles>| -> Vec<String> {
        let session = DocumentSession::new_ass(styles);
        assert!(!session.is_dirty());
        assert!(session.is_new_document());
        let document = session.document();
        let text = |bytes: &[u8]| String::from_utf8(bytes.to_vec()).unwrap();
        let mut out = vec![
            text(
                document
                    .script_info(b"Last Style Storage")
                    .unwrap_or_default(),
            ),
            text(&document.lines().next().unwrap().style),
        ];
        for style in decode_styles(document) {
            out.push(format!("{},{}", text(&style.name), text(&style.fontname)));
        }
        out
    };
    let default_styles = ["Default", "Default", "Default,Garamond"];
    assert_eq!(made(None), default_styles);

    let mut styles = NewFileStyles {
        catalog: b"House".to_vec(),
        styles: vec![
            decode_style(
                b"Style: Sign,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1",
                false,
            ),
            decode_style(
                b"Style: Default,Verdana,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1",
                false,
            ),
        ],
    };
    assert_eq!(
        made(Some(&styles)),
        ["House", "Default", "Sign,Arial", "Default,Verdana"]
    );
    styles.styles.pop();
    assert_eq!(made(Some(&styles)), ["House", "Sign", "Sign,Arial"]);
    styles.styles.clear();
    assert_eq!(made(Some(&styles)), default_styles);
}

#[test]
fn reader_dispatch_follows_the_legacy_loader() {
    for (bytes, extension, format) in [
        (
            &b"1\n00:00:01,000 --> 00:00:02,000\nHello\n"[..],
            "ass",
            SubtitleFormat::Srt,
        ),
        (
            b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n",
            "txt",
            SubtitleFormat::Ass,
        ),
    ] {
        let loaded = load_subtitle(bytes, extension).expect("a known format");
        assert_eq!(loaded.document.format, format);
    }
}

#[test]
fn opening_selects_the_saved_active_line_as_qt_final_did() {
    for (info, garbage, row) in [
        ("", "", 0),
        ("Active Line: 2\n", "", 2),
        (
            "Active Line: 1\n",
            "\n[Aegisub Project Garbage]\nActive Line: 2\n",
            2,
        ),
        ("Active Line:  +1x\n", "", 1),
        ("Active Line: 3\n", "", 0),
        ("Active Line: -1\n", "", 0),
    ] {
        let ass = K_ASS.replacen("Title: t\n", &format!("Title: t\n{info}{garbage}"), 1)
            + "Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,three\n";
        let mut session = DocumentSession::from_loaded(load_ass(ass.as_bytes()));
        select_saved_active_line(&mut session);
        let ids: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
        assert_eq!(
            session.selection(),
            &Selection::single(ids[row]),
            "{info}{garbage}"
        );
    }
}

#[test]
fn project_garbage_keys_are_added_in_aegisubs_order_with_the_active_line() {
    let edit = |key: &[u8], value: &[u8]| ProjectGarbageEdit {
        key: key.to_vec(),
        value: Some(value.to_vec()),
    };
    let mut document = Document::new(load_ass(K_ASS.as_bytes()).document);
    apply_project_garbage_edits(
        &mut document,
        vec![
            edit(b"Video Position", b"12"),
            edit(b"Scroll Position", b"3"),
            edit(b"Video File", b"v.mkv"),
            edit(b"Video AR Value", b"1.777778"),
            edit(b"Audio File", b"a.wav"),
            edit(b"Video AR Mode", b"4"),
            edit(b"Active Line", b"1"),
        ],
    );
    let saved = encode_ass(document.parts(), SaveOptions::default());
    let saved = String::from_utf8(saved).unwrap();
    assert!(
        saved.contains(
            "[Aegisub Project Garbage]\nAudio File: a.wav\nVideo File: v.mkv\nVideo AR Mode: 4\n\
Video AR Value: 1.777778\nScroll Position: 3\nActive Line: 1\nVideo Position: 12\n"
        ),
        "{saved}"
    );
}

#[test]
fn only_ass_saves_write_the_active_line_layout_and_project_garbage() {
    let saved = |bytes: &[u8], extension: &str| {
        let loaded = load_subtitle(bytes, extension).expect("subtitles");
        let mut session = DocumentSession::from_loaded(loaded);
        let plan = SavePlan {
            document: DocumentId(1),
            generation: 1,
            snapshot: session.prepare_save().expect("snapshot"),
            destination: format!("/a.{extension}").into(),
            save_as: false,
            options: SaveOptions::default(),
            generator_version: None,
            active_line: Some(b"1".to_vec()),
            layout: Some(b"QUJD".to_vec()),
            project_garbage: vec![
                ProjectGarbageEdit {
                    key: b"Timecodes File".to_vec(),
                    value: None,
                },
                ProjectGarbageEdit {
                    key: b"Video File".to_vec(),
                    value: Some(b"v.mkv".to_vec()),
                },
            ],
        };
        document_with_save_extras(&plan)
    };

    let ass = format!("{K_ASS}\n[Aegisub Project Garbage]\nTimecodes File: old.txt\n");
    let document = saved(ass.as_bytes(), "ass").expect("an ASS file takes them");
    assert_eq!(document.script_info(b"Active Line"), Some(b"1".as_slice()));
    assert_eq!(
        document.hikari_property(b"Layout"),
        Some(b"QUJD".as_slice())
    );
    let garbage = |key: &[u8]| document.project_garbage(key);
    assert_eq!(garbage(b"Active Line"), Some(b"1".to_vec()));
    assert_eq!(garbage(b"Video File"), Some(b"v.mkv".to_vec()));
    assert_eq!(garbage(b"Timecodes File"), None);

    let srt = b"1\n00:00:01,000 --> 00:00:02,000\none\n";
    assert!(saved(srt, "srt").is_none());
}

#[test]
fn project_garbage_the_aspect_is_written_only_when_it_is_not_the_videos_own() {
    assert_eq!(
        aspect_garbage(16.0 / 9.0, 4.0 / 3.0),
        vec![
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: Some(b"4".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: Some(b"1.777778".to_vec()),
            },
        ]
    );
    assert_eq!(
        aspect_garbage(1.5, 1.5),
        vec![
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: None,
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: None,
            },
        ]
    );
    assert_eq!(aegisub_decimal(0.75), b"0.750000");
}
