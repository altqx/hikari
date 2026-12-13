use std::cell::RefCell;
use std::collections::BTreeMap;
use std::rc::Rc;

use hikari_ass::lyrics_import::{LyricsProblem, LyricsProblemKind};
use hikari_document::document_files::{
    DeferredSave, DocumentFiles, FileReadPort, HIKARI_LAYOUT_KEY, NewFileStyles, OpenError,
    ProjectGarbageEdit, ReadError, aegisub_decimal, aspect_garbage,
};
use hikari_document::{
    ACTIVE_LINE_KEY, DestinationKey, DocumentId, FilePort, PermitId, SaveRefusal, Selection,
    SubtitleFormat, WriteOutcome,
};
use hikari_subtitle::{LineId, decode_style, decode_styles};

const K_ASS: &str = "[Script Info]\nTitle: t\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,one\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,two\n";

fn saved_with_active_line(ass: &str, row: &str) -> String {
    let line = format!("Active Line: {row}\n");
    ass.replacen(
        "Title: t\n",
        &format!("Title: t\n{line}\n[Aegisub Project Garbage]\n{line}\n"),
        1,
    )
}

#[derive(Default, Clone)]
struct Disk {
    files: Rc<RefCell<BTreeMap<String, Vec<u8>>>>,
}

impl Disk {
    fn set(&self, path: &str, bytes: impl Into<Vec<u8>>) {
        self.files
            .borrow_mut()
            .insert(path.to_string(), bytes.into());
    }

    fn get(&self, path: &str) -> Vec<u8> {
        self.files.borrow().get(path).cloned().unwrap_or_default()
    }

    fn text(&self, path: &str) -> String {
        String::from_utf8(self.get(path)).expect("utf-8 disk file")
    }
}

impl FileReadPort for Disk {
    fn read(&self, destination: &DestinationKey) -> Result<Vec<u8>, ReadError> {
        if destination.0 == "/denied.ass" {
            return Err(ReadError::AccessDenied);
        }
        self.files
            .borrow()
            .get(&destination.0)
            .cloned()
            .ok_or(ReadError::NotFound)
    }
}

#[derive(Clone)]
struct StartedWrite {
    permit: PermitId,
    destination: DestinationKey,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct Writer {
    started: Vec<StartedWrite>,
}

impl FilePort for Writer {
    fn start_write(&mut self, permit: PermitId, destination: &DestinationKey, bytes: Vec<u8>) {
        self.started.push(StartedWrite {
            permit,
            destination: destination.clone(),
            bytes,
        });
    }

    fn request_cancel(&mut self, _permit: PermitId) {}
}

struct Fixture {
    disk: Disk,
    service: DocumentFiles<Disk, Writer>,
}

impl Fixture {
    fn new() -> Self {
        let disk = Disk::default();
        disk.set("/a.ass", K_ASS.as_bytes());
        let service = DocumentFiles::new(disk.clone(), Writer::default());
        Self { disk, service }
    }

    fn open(&mut self, path: &str) -> DocumentId {
        let staged = self
            .service
            .stage_open(&DestinationKey::new(path))
            .expect("stage open");
        self.service.activate(staged).expect("activate")
    }

    fn line(&self, doc: DocumentId, index: usize) -> LineId {
        self.service
            .session(doc)
            .expect("session")
            .document()
            .lines()
            .nth(index)
            .expect("line")
            .id
    }

    fn finish(&mut self, outcome: WriteOutcome) {
        let started = self
            .service
            .port()
            .started
            .last()
            .expect("started write")
            .clone();
        if outcome.published() {
            self.disk.set(&started.destination.0, started.bytes);
        }
        self.service.complete_write(started.permit, outcome);
    }
}

// parity: Files.ADeferredSaveWritesTheBytesWhenTheyComeAndKnowsThemAfterwards
#[test]
fn a_deferred_save_writes_the_bytes_when_they_come_and_knows_them_afterwards() {
    let mut fx = Fixture::new();
    let doc = fx.open("/a.ass");
    fx.service.set_deferred_encoder(move |id, destination| {
        (id == doc && destination.0 == "/a.stl").then_some(DeferredSave::Pending)
    });
    let l0 = fx.line(doc, 0);
    assert!(
        fx.service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"edited".to_vec())
    );
    let plan = fx
        .service
        .prepare_save(doc, Some(DestinationKey::new("/a.stl")))
        .expect("plan");
    assert!(plan.deferred.is_some());
    let permit = fx.service.start_save(plan, false).expect("start save");
    assert!(fx.service.port().started.is_empty());

    fx.service
        .deliver_deferred_bytes(permit, Some(b"STL".to_vec()));
    assert_eq!(fx.service.port().started.len(), 1);
    assert_eq!(fx.service.port().started[0].bytes, b"STL");
    fx.finish(WriteOutcome::Written);
    assert!(!fx.service.session(doc).unwrap().is_dirty());
    assert_eq!(fx.service.destination(doc).unwrap().0, "/a.stl");

    assert!(
        fx.service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"again".to_vec())
    );
    let plan = fx.service.prepare_save(doc, None).expect("second plan");
    assert!(fx.service.start_save(plan, false).is_ok());
}

// parity: Files.ADeferredSaveWithoutBytesFailsAsAWriteWould
#[test]
fn a_deferred_save_without_bytes_fails_as_a_write_would() {
    let mut fx = Fixture::new();
    let reported = Rc::new(RefCell::new(Vec::new()));
    let reported_cb = Rc::clone(&reported);
    fx.service
        .set_write_observer(move |result| reported_cb.borrow_mut().push(result.outcome));
    let id = fx.open("/a.ass");
    fx.service
        .set_deferred_encoder(|_, _| Some(DeferredSave::Immediate(None)));
    let l0 = fx.line(id, 0);
    assert!(
        fx.service
            .session_mut(id)
            .unwrap()
            .edit_draft_text(l0, b"edited".to_vec())
    );
    let plan = fx.service.prepare_save(id, None).expect("plan");
    assert!(fx.service.start_save(plan, false).is_ok());
    assert_eq!(*reported.borrow(), vec![WriteOutcome::Failed]);
    assert_eq!(
        fx.service.last_save(id).unwrap().outcome,
        Some(WriteOutcome::Failed)
    );
    assert!(fx.service.session(id).unwrap().is_dirty());
    assert!(fx.service.port().started.is_empty());
}

// parity: Files.ADocumentBuiltFromAFileKnowsTheFilesOwnBytes
#[test]
fn a_document_built_from_a_file_knows_the_files_own_bytes() {
    let mut fx = Fixture::new();
    fx.disk.set("/a.stl", b"STL bytes");
    let mut staged = fx
        .service
        .stage_open(&DestinationKey::new("/a.ass"))
        .expect("stage");
    staged.destination = DestinationKey::new("/a.stl");
    staged.file_bytes = Some(b"STL bytes".to_vec());
    let doc = fx.service.activate(staged).expect("activate");
    fx.service
        .set_deferred_encoder(|_, _| Some(DeferredSave::Immediate(Some(b"STL 2".to_vec()))));
    let l0 = fx.line(doc, 0);
    assert!(
        fx.service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"edited".to_vec())
    );
    let plan = fx.service.prepare_save(doc, None).expect("plan");
    assert!(fx.service.start_save(plan, false).is_ok());
}

// parity: Files.AReloadThroughAnEncodingStartsModifiedAndSavesUtf8
#[test]
fn a_reload_through_an_encoding_starts_modified_and_saves_utf8() {
    let mut fx = Fixture::new();
    let mut latin = K_ASS.as_bytes().to_vec();
    let pos = latin.windows(4).position(|w| w == b",one").expect(",one");
    latin.splice(pos..pos + 4, b",caf\xE9".iter().copied());
    fx.disk.set("/a.ass", latin.clone());
    let doc = fx.open("/a.ass");

    let latin1 = |input: &[u8]| -> Option<Vec<u8>> {
        let mut out = Vec::with_capacity(input.len());
        for &b in input {
            if b == 0xFF {
                return None;
            }
            if b == 0xE9 {
                out.extend_from_slice(&[0xC3, 0xA9]);
            } else {
                out.push(b);
            }
        }
        Some(out)
    };

    let generation = fx.service.generation(doc);
    let staged = fx
        .service
        .stage_reload(doc, Some(&latin1))
        .expect("stage reload");
    assert!(fx.service.activate(staged).is_ok());
    assert_eq!(fx.service.generation(doc), generation + 1);
    assert_eq!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .text,
        "café".as_bytes()
    );
    assert!(fx.service.session(doc).unwrap().is_dirty());
    assert_eq!(fx.disk.get("/a.ass"), latin);

    let plan = fx.service.prepare_save(doc, None).expect("plan");
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert!(fx.disk.text("/a.ass").contains(",café\n"));
    assert!(!fx.service.session(doc).unwrap().is_dirty());

    let mut invalid = fx.disk.get("/a.ass");
    invalid.push(0xFF);
    fx.disk.set("/a.ass", invalid);
    let err = fx
        .service
        .stage_reload(doc, Some(&latin1))
        .expect_err("invalid byte");
    assert_eq!(err.reason, OpenError::NotInEncoding);
    assert_eq!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .text,
        "café".as_bytes()
    );
}

// parity: Files.ANewDocumentIsKaraOKButSavesNoModeLine
#[test]
fn a_new_document_is_karaok_but_saves_no_mode_line() {
    let mut fx = Fixture::new();
    let doc = fx.service.create_new();
    assert!(fx.service.session(doc).unwrap().is_new_document());
    let opened = fx.open("/a.ass");
    assert!(!fx.service.session(opened).unwrap().is_new_document());
    let l0 = fx.line(doc, 0);
    assert!(
        fx.service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"words".to_vec())
    );
    let plan = fx
        .service
        .prepare_save(doc, Some(DestinationKey::new("/new.ass")))
        .expect("plan");
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert!(!fx.disk.text("/new.ass").contains("Karaoke Templater"));
}

// parity: Files.ANewDocumentStartsWithTheNewFileStyles
#[test]
fn a_new_document_starts_with_the_new_file_styles() {
    let mut fx = Fixture::new();
    let styles_slot: Rc<RefCell<Option<NewFileStyles>>> = Rc::new(RefCell::new(None));
    let styles_cb = Rc::clone(&styles_slot);
    fx.service
        .set_new_file_styles(move || styles_cb.borrow().clone());

    let made = |fx: &mut Fixture| -> Vec<String> {
        let doc = fx.service.create_new();
        let document = fx.service.session(doc).unwrap().document();
        let mut out = vec![
            String::from_utf8(
                document
                    .script_info(b"Last Style Storage")
                    .map(|b| b.to_vec())
                    .unwrap_or_default(),
            )
            .unwrap(),
            String::from_utf8(document.lines().next().unwrap().style.clone()).unwrap(),
        ];
        for style in decode_styles(document) {
            out.push(format!(
                "{},{}",
                String::from_utf8(style.name).unwrap(),
                String::from_utf8(style.fontname).unwrap()
            ));
        }
        out
    };

    assert_eq!(
        made(&mut fx),
        vec!["Default", "Default", "Default,Garamond"]
    );

    *styles_slot.borrow_mut() = Some(NewFileStyles {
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
    });
    assert_eq!(
        made(&mut fx),
        vec!["House", "Default", "Sign,Arial", "Default,Verdana"]
    );

    styles_slot.borrow_mut().as_mut().unwrap().styles.pop();
    assert_eq!(made(&mut fx), vec!["House", "Sign", "Sign,Arial"]);

    let doc = fx.service.create_new();
    assert!(!fx.service.session(doc).unwrap().is_dirty());
    assert!(fx.service.session(doc).unwrap().is_new_document());

    styles_slot.borrow_mut().as_mut().unwrap().styles.clear();
    assert_eq!(
        made(&mut fx),
        vec!["Default", "Default", "Default,Garamond"]
    );
}

// parity: Files.APublishedSaveReportsTheFileItReplaced
#[test]
fn a_published_save_reports_the_file_it_replaced() {
    let mut fx = Fixture::new();
    let replaced: Rc<RefCell<Vec<(String, String)>>> = Rc::new(RefCell::new(Vec::new()));
    let replaced_cb = Rc::clone(&replaced);
    fx.service.set_saved_over(move |destination, previous| {
        replaced_cb.borrow_mut().push((
            destination.0.clone(),
            String::from_utf8(previous).expect("utf-8 previous"),
        ));
    });

    let doc = fx.open("/a.ass");
    let l0 = fx.line(doc, 0);
    assert!(
        fx.service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"failed".to_vec())
    );
    let plan = fx.service.prepare_save(doc, None).unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Failed);
    assert!(replaced.borrow().is_empty());

    let plan = fx.service.prepare_save(doc, None).unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert_eq!(replaced.borrow().len(), 1);
    assert_eq!(
        replaced.borrow()[0],
        ("/a.ass".to_string(), K_ASS.to_string())
    );

    let plan = fx.service.prepare_save(doc, None).unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert_eq!(replaced.borrow().len(), 1);

    let plan = fx
        .service
        .prepare_save(doc, Some(DestinationKey::new("/new.ass")))
        .unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert_eq!(replaced.borrow().len(), 1);

    fx.disk.set("/b.ass", b"theirs");
    let plan = fx
        .service
        .prepare_save(doc, Some(DestinationKey::new("/b.ass")))
        .unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::DurabilityUncertain);
    assert_eq!(replaced.borrow().len(), 2);
    assert_eq!(
        replaced.borrow()[1],
        ("/b.ass".to_string(), "theirs".to_string())
    );
}

// parity: Files.ReaderDispatchFollowsTheLegacyLoader
#[test]
fn reader_dispatch_follows_the_legacy_loader() {
    let mut fx = Fixture::new();
    fx.disk
        .set("/cues.ass", b"1\n00:00:01,000 --> 00:00:02,000\nHello\n");
    fx.disk.set(
        "/events.txt",
        b"Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,x\n",
    );
    let cues = fx.open("/cues.ass");
    let events = fx.open("/events.txt");
    assert_eq!(
        fx.service.session(cues).unwrap().parts().format,
        SubtitleFormat::Srt
    );
    assert_eq!(
        fx.service.session(events).unwrap().parts().format,
        SubtitleFormat::Ass
    );
}

// parity: Files.OnlyAssSavesWriteTheActiveLine
#[test]
fn only_ass_saves_write_the_active_line() {
    let mut fx = Fixture::new();
    fx.disk.set(
        "/a.srt",
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n",
    );
    let doc = fx.open("/a.srt");
    let plan = fx.service.prepare_save(doc, None).expect("plan");
    assert!(plan.active_line.is_none());
    assert!(
        !String::from_utf8(plan.bytes)
            .unwrap()
            .contains("Active Line")
    );
}

// parity: Files.SaveWritesTheLayoutIntoTheHikariSection
#[test]
fn save_writes_the_layout_into_the_hikari_section() {
    let mut fx = Fixture::new();
    let layouts: Rc<RefCell<BTreeMap<u64, Vec<u8>>>> = Rc::new(RefCell::new(BTreeMap::new()));
    let layouts_cb = Rc::clone(&layouts);
    fx.service
        .set_layout_source(move |d| layouts_cb.borrow().get(&d.0).cloned());

    let doc = fx.open("/a.ass");
    layouts.borrow_mut().insert(doc.0, b"QUJD".to_vec());
    assert!(!fx.service.session(doc).unwrap().is_dirty());
    let steps = fx.service.session(doc).unwrap().history_size();
    let content = fx.service.session(doc).unwrap().content_id();

    let failed = fx.service.prepare_save(doc, None).expect("failed plan");
    assert_eq!(failed.layout.as_deref(), Some(b"QUJD".as_slice()));
    assert!(fx.service.start_save(failed, false).is_ok());
    fx.finish(WriteOutcome::Failed);
    assert!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .hikari_property(HIKARI_LAYOUT_KEY)
            .is_none()
    );

    let plan = fx.service.prepare_save(doc, None).unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    let expected = saved_with_active_line(K_ASS, "0");
    assert_eq!(
        fx.disk.text("/a.ass"),
        format!("{expected}\n[Hikari]\nLayout=QUJD\n")
    );
    assert_eq!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .hikari_property(HIKARI_LAYOUT_KEY),
        Some(b"QUJD".as_slice())
    );
    assert_eq!(fx.service.session(doc).unwrap().history_size(), steps);
    assert_eq!(fx.service.session(doc).unwrap().content_id(), content);
    assert!(!fx.service.session(doc).unwrap().is_dirty());

    layouts.borrow_mut().insert(doc.0, b"TEFTVA==".to_vec());
    let plan = fx.service.prepare_save(doc, None).unwrap();
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert_eq!(
        fx.disk.text("/a.ass"),
        format!("{expected}\n[Hikari]\nLayout=TEFTVA==\n")
    );

    layouts.borrow_mut().remove(&doc.0);
    let kept = fx.service.prepare_save(doc, None).unwrap();
    assert!(kept.layout.is_none());
    assert_eq!(
        String::from_utf8(kept.bytes).unwrap(),
        format!("{expected}\n[Hikari]\nLayout=TEFTVA==\n")
    );

    assert!(fx.service.close(doc));
    let reopened = fx.open("/a.ass");
    assert_eq!(
        fx.service
            .session(reopened)
            .unwrap()
            .document()
            .hikari_property(HIKARI_LAYOUT_KEY),
        Some(b"TEFTVA==".as_slice())
    );
}

// parity: Files.OnlyAssSavesWriteTheLayout
#[test]
fn only_ass_saves_write_the_layout() {
    let mut fx = Fixture::new();
    let asked = Rc::new(RefCell::new(false));
    let asked_cb = Rc::clone(&asked);
    fx.service.set_layout_source(move |_| {
        *asked_cb.borrow_mut() = true;
        Some(b"QUJD".to_vec())
    });
    fx.disk.set(
        "/a.srt",
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n",
    );
    let doc = fx.open("/a.srt");
    let plan = fx.service.prepare_save(doc, None).expect("plan");
    assert!(!*asked.borrow());
    assert!(plan.layout.is_none());
    assert_eq!(
        plan.bytes,
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n"
    );
}

// parity: Files.AnAssSaveNamesTheHikariSubThatWroteIt
#[test]
fn an_ass_save_names_the_hikari_sub_that_wrote_it() {
    let mut fx = Fixture::new();
    fx.service.set_generator_version(b"0.1.0-beta.6");
    let doc = fx.open("/a.ass");
    let plan = fx.service.prepare_save(doc, None).expect("plan");
    let saved_text = String::from_utf8(plan.bytes.clone()).unwrap();
    assert!(
        saved_text.starts_with(
            "[Script Info]\n; Script generated by HikariSub v0.1.0-beta.6\n; https://hikarisub.org/\nTitle: t\n"
        ),
        "{saved_text}"
    );
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert!(!fx.service.session(doc).unwrap().is_dirty());
    assert_eq!(
        fx.service.session(doc).unwrap().parts().source.as_ref(),
        K_ASS.as_bytes()
    );

    fx.disk.set(
        "/srt.srt",
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n",
    );
    let srt = fx.open("/srt.srt");
    let plan = fx.service.prepare_save(srt, None).expect("srt plan");
    assert!(!String::from_utf8(plan.bytes).unwrap().contains("HikariSub"));
}

// parity: Files.ProjectGarbageKeysAreAddedInAegisubsOrderWithTheActiveLine
#[test]
fn project_garbage_keys_are_added_in_aegisubs_order_with_the_active_line() {
    let mut fx = Fixture::new();
    fx.service.set_project_garbage_source(|_, _| {
        vec![
            ProjectGarbageEdit {
                key: b"Video Position".to_vec(),
                value: Some(b"12".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Scroll Position".to_vec(),
                value: Some(b"3".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Video File".to_vec(),
                value: Some(b"v.mkv".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Video AR Value".to_vec(),
                value: Some(b"1.777778".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Audio File".to_vec(),
                value: Some(b"a.wav".to_vec()),
            },
            ProjectGarbageEdit {
                key: b"Video AR Mode".to_vec(),
                value: Some(b"4".to_vec()),
            },
        ]
    });
    let doc = fx.open("/a.ass");
    let second = fx.line(doc, 1);
    fx.service
        .session_mut(doc)
        .unwrap()
        .set_selection(Selection::single(second));
    let plan = fx.service.prepare_save(doc, None).expect("plan");
    let saved = String::from_utf8(plan.bytes.clone()).unwrap();
    assert!(
        saved.contains(
            "[Aegisub Project Garbage]\nAudio File: a.wav\nVideo File: v.mkv\nVideo AR Mode: 4\n\
Video AR Value: 1.777778\nScroll Position: 3\nActive Line: 1\nVideo Position: 12\n"
        ),
        "{saved}"
    );
    assert!(saved.contains("Title: t\nActive Line: 1\n"), "{saved}");

    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert_eq!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .project_garbage(ACTIVE_LINE_KEY),
        Some(b"1".to_vec())
    );
    assert_eq!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .script_info(ACTIVE_LINE_KEY),
        Some(b"1".as_slice())
    );
    assert!(!fx.service.session(doc).unwrap().is_dirty());
}

// parity: ProjectGarbage.TheAspectIsWrittenOnlyWhenItIsNotTheVideosOwn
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

// parity: Files.SaveAppliesTheProjectGarbageEditsForItsDestination
#[test]
fn save_applies_the_project_garbage_edits_for_its_destination() {
    let mut fx = Fixture::new();
    let destinations: Rc<RefCell<Vec<String>>> = Rc::new(RefCell::new(Vec::new()));
    let edits: Rc<RefCell<Vec<ProjectGarbageEdit>>> =
        Rc::new(RefCell::new(vec![ProjectGarbageEdit {
            key: b"Timecodes File".to_vec(),
            value: Some(b"tc/a.txt".to_vec()),
        }]));
    let destinations_cb = Rc::clone(&destinations);
    let edits_cb = Rc::clone(&edits);
    fx.service
        .set_project_garbage_source(move |_, destination| {
            destinations_cb.borrow_mut().push(destination.0.clone());
            edits_cb.borrow().clone()
        });

    let doc = fx.open("/a.ass");
    let plan = fx.service.prepare_save(doc, None).expect("plan");
    let text = String::from_utf8(plan.bytes.clone()).unwrap();
    assert!(text.contains("\n[Aegisub Project Garbage]\nTimecodes File: tc/a.txt\n"));
    assert!(fx.service.start_save(plan, false).is_ok());
    fx.finish(WriteOutcome::Written);
    assert!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .project_garbage(b"Timecodes File")
            .is_none()
    );

    assert!(
        fx.service
            .prepare_save(doc, Some(DestinationKey::new("/b/c.ass")))
            .is_ok()
    );
    assert_eq!(*destinations.borrow(), vec!["/a.ass", "/b/c.ass"]);

    *edits.borrow_mut() = vec![ProjectGarbageEdit {
        key: b"Timecodes File".to_vec(),
        value: None,
    }];
    fx.disk.set(
        "/g.ass",
        format!("{K_ASS}\n[Aegisub Project Garbage]\nAudio File: a.wav\nTimecodes File: old.txt\n"),
    );
    let g = fx.open("/g.ass");
    let plan = fx.service.prepare_save(g, None).expect("g plan");
    let text = String::from_utf8(plan.bytes).unwrap();
    assert!(text.contains("[Aegisub Project Garbage]\nAudio File: a.wav\n"));
    assert!(!text.contains("Timecodes File"));

    fx.disk.set(
        "/srt.srt",
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n",
    );
    destinations.borrow_mut().clear();
    *edits.borrow_mut() = vec![ProjectGarbageEdit {
        key: b"Timecodes File".to_vec(),
        value: Some(b"x.txt".to_vec()),
    }];
    let srt = fx.open("/srt.srt");
    let plan = fx.service.prepare_save(srt, None).expect("srt plan");
    assert!(destinations.borrow().is_empty());
    assert_eq!(
        plan.bytes,
        b"1\r\n00:00:01,000 --> 00:00:02,000\r\none\r\n\r\n"
    );
}

#[test]
fn untitled_document_refuses_save_without_destination() {
    let mut fx = Fixture::new();
    let doc = fx.service.create_new();
    assert_eq!(
        fx.service.prepare_save(doc, None).unwrap_err(),
        SaveRefusal::NoDestination
    );
}

// parity: Files.LyricsOpenAsUntitledImports
#[test]
fn lyrics_open_as_untitled_imports() {
    let mut fx = Fixture::new();
    fx.disk.set(
        "/song.lrc",
        b"[00:01.00]<00:01.00>Twin<00:01.50>kle<00:02.00>\n",
    );
    let staged = fx
        .service
        .stage_open(&DestinationKey::new("/song.lrc"))
        .expect("stage lrc");
    assert!(staged.imported);
    let doc = fx.service.activate(staged).expect("activate");
    assert!(fx.service.destination(doc).unwrap().0.is_empty());
    assert!(fx.service.session(doc).unwrap().is_dirty());
    let lines: Vec<_> = fx
        .service
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .collect();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].text, b"{\\k50}Twin{\\k50}kle");
    assert_eq!(
        fx.service.prepare_save(doc, None).unwrap_err(),
        SaveRefusal::NoDestination
    );
    assert!(
        fx.service
            .prepare_save(doc, Some(DestinationKey::new("/song.ass")))
            .is_ok()
    );
}

// parity: Files.MalformedLyricsSayWhereAndChangeNothing
#[test]
fn malformed_lyrics_say_where_and_change_nothing() {
    let mut fx = Fixture::new();
    let doc = fx.open("/a.ass");
    let l0 = fx.line(doc, 0);
    assert!(
        fx.service
            .session_mut(doc)
            .unwrap()
            .edit_draft_text(l0, b"work".to_vec())
    );
    fx.disk.set(
        "/bad.ttml",
        b"<tt>\n<body>\n<p>no time</p>\n</body>\n</tt>\n",
    );
    let failed = fx
        .service
        .stage_open(&DestinationKey::new("/bad.ttml"))
        .expect_err("malformed ttml");
    assert_eq!(failed.reason, OpenError::MalformedLyrics);
    assert_eq!(
        failed.lyrics,
        Some(LyricsProblem::new(
            LyricsProblemKind::MissingTime,
            3,
            b"no time"
        ))
    );
    assert_eq!(
        fx.service.session(doc).unwrap().draft_text(),
        Some(b"work".as_slice())
    );
}

// parity: Files.DecodedKrcAndQrcOpenAsUntitledImports
#[test]
fn decoded_krc_and_qrc_open_as_untitled_imports() {
    let mut fx = Fixture::new();
    fx.disk.set(
        "/song.krc",
        b"[ti:x]\n[1000,1000]<0,500,0>Twin<500,500,0>kle\n",
    );
    fx.disk
        .set("/song.qrc", b"[1000,1000]Twin(1000,500)kle(1500,500)\n");
    for path in ["/song.krc", "/song.qrc"] {
        let staged = fx
            .service
            .stage_open(&DestinationKey::new(path))
            .expect(path);
        let doc = fx.service.activate(staged).expect(path);
        assert_eq!(
            fx.service
                .session(doc)
                .unwrap()
                .document()
                .lines()
                .next()
                .unwrap()
                .text,
            b"{\\k50}Twin{\\k50}kle",
            "{path}"
        );
    }
}

// parity: Files.EncryptedLyricsAreRefused
#[test]
fn encrypted_lyrics_are_refused() {
    let fx = Fixture::new();
    fx.disk.set("/song.krc", b"krc1\x01\x02\x00\x80".as_slice());
    let failed = fx
        .service
        .stage_open(&DestinationKey::new("/song.krc"))
        .expect_err("encrypted krc");
    assert_eq!(failed.reason, OpenError::MalformedLyrics);
    assert_eq!(
        failed.lyrics.map(|p| p.kind),
        Some(LyricsProblemKind::Encrypted)
    );
}

// parity: Files.LyricsGoThroughTheDecoder
#[test]
fn lyrics_go_through_the_decoder() {
    let mut fx = Fixture::new();
    let seen: Rc<RefCell<Vec<u8>>> = Rc::new(RefCell::new(Vec::new()));
    let seen_cb = Rc::clone(&seen);
    fx.service.set_lyrics_decoder(move |bytes| {
        *seen_cb.borrow_mut() = bytes.to_vec();
        if bytes.len() == 1 {
            None
        } else {
            Some(b"[00:01.00]decoded\n".to_vec())
        }
    });
    fx.disk.set("/song.lrc", b"\xB8\xE8".as_slice());
    let staged = fx
        .service
        .stage_open(&DestinationKey::new("/song.lrc"))
        .expect("decoded lrc");
    assert_eq!(*seen.borrow(), b"\xB8\xE8");
    let doc = fx.service.activate(staged).expect("activate");
    assert_eq!(
        fx.service
            .session(doc)
            .unwrap()
            .document()
            .lines()
            .next()
            .unwrap()
            .text,
        b"decoded"
    );

    fx.disk.set("/bad.lrc", b"\xFF".as_slice());
    let failed = fx
        .service
        .stage_open(&DestinationKey::new("/bad.lrc"))
        .expect_err("decoder returned none");
    assert_eq!(
        failed.lyrics.map(|p| p.kind),
        Some(LyricsProblemKind::NotUtf8)
    );
}
