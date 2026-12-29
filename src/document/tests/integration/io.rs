use hikari_ass::lyrics_import::LyricsProblemKind;
use hikari_ass::{SaveOptions, encode_ass, load_ass, load_subtitle};
use hikari_document::document_files::select_saved_active_line;
use hikari_document::{
    ACTIVE_LINE_KEY, AutosaveRequest, AutosaveStatus, BackgroundLoadOptions, DocumentSession,
    DocumentStore, DraftChange, LAYOUT_KEY, LoadCompletion, LoadError, LoadPhase, RecoveryContent,
    RecoveryStore, SaveError, SaveRefusal, Selection, SubtitleFormat, WriteOutcome, atomic_write,
    load_ass_file_sync, load_subtitle_file_sync, start_background_autosave, start_background_load,
    start_background_load_with_options,
};
use hikari_subtitle::Extradata;
use hikari_task_pool::TaskPool;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

static TEMP_DIR_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(prefix: &str) -> Self {
        let seq = TEMP_DIR_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("hikari-doc-{prefix}-{}-{seq}", std::process::id()));
        fs::create_dir_all(&dir).expect("create temp test dir");
        Self(dir)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn generate_ass(lines: usize) -> Vec<u8> {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        s.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line {i}\n"
        ));
    }
    s.into_bytes()
}

#[test]
fn atomic_write_creates_replaces_and_leaves_no_temp_files() {
    let dir = TempDir::new("atomic");
    let nested = dir.path().join("sub/script.ass");

    let first = atomic_write(&nested, b"version 1", None).expect("initial write");
    assert!(first.published());
    assert_eq!(fs::read(&nested).unwrap(), b"version 1");

    let second = atomic_write(&nested, b"version 2 longer", None).expect("replace write");
    assert!(second.published());
    assert_eq!(fs::read(&nested).unwrap(), b"version 2 longer");

    let entries: Vec<_> = fs::read_dir(nested.parent().unwrap())
        .unwrap()
        .flatten()
        .map(|e| e.file_name())
        .collect();
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0], "script.ass");
}

#[test]
fn background_load_reports_progress_wakes_and_round_trips() {
    let dir = TempDir::new("bg-load");
    let path = dir.path().join("big.ass");
    let original = generate_ass(8_000);
    fs::write(&path, &original).unwrap();

    let pool = TaskPool::new(2);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_cb = Arc::clone(&wakes);
    let (handle, rx) = start_background_load(
        &pool,
        path.clone(),
        None,
        Some(Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::Relaxed);
        })),
    );

    let completion = rx
        .recv_timeout(Duration::from_secs(10))
        .expect("load result");
    let staged = match completion {
        LoadCompletion::Loaded(staged) => staged,
        other => panic!("expected Loaded, got {other:?}"),
    };
    let progress = handle.progress();
    assert_eq!(progress.phase, LoadPhase::Done);
    assert_eq!(progress.bytes_processed, original.len() as u64);
    assert_eq!(progress.total_bytes, original.len() as u64);
    assert_eq!(progress.fraction(), 1.0);
    pool.wait_idle();
    assert!(wakes.load(Ordering::Relaxed) >= 1);
    assert_eq!(
        encode_ass(&staged.loaded.document, SaveOptions::default()),
        original
    );
}

#[test]
fn background_load_handles_missing_file_and_cancellation() {
    let dir = TempDir::new("bg-cancel");
    let pool = TaskPool::new(2);

    let missing = dir.path().join("nope.ass");
    let (handle, rx) = start_background_load(&pool, missing, None, None);
    match rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Failed { error, .. } => assert_eq!(error, LoadError::NotFound),
        other => panic!("expected NotFound, got {other:?}"),
    }
    assert_eq!(handle.progress().phase, LoadPhase::Failed);

    let script = dir.path().join("script.ass");
    fs::write(&script, generate_ass(1)).unwrap();
    let busy_pool = TaskPool::new(1);
    let (release_tx, release_rx) = mpsc::channel::<()>();
    busy_pool.submit(move || {
        let _ = release_rx.recv();
    });
    let (cancel_handle, cancel_rx) = start_background_load(&busy_pool, script, None, None);
    cancel_handle.cancel();
    release_tx.send(()).unwrap();
    match cancel_rx.recv_timeout(Duration::from_secs(10)).unwrap() {
        LoadCompletion::Cancelled { .. } => {
            assert_eq!(cancel_handle.progress().phase, LoadPhase::Cancelled);
        }
        other => panic!("expected Cancelled, got {other:?}"),
    }
}

#[test]
fn document_store_save_save_as_external_change_and_edits_during_write() {
    let dir = TempDir::new("store");
    let path_a = dir.path().join("a.ass");
    let path_b = dir.path().join("b.ass");
    fs::write(&path_a, generate_ass(3)).unwrap();

    let mut store = DocumentStore::new();
    store.set_generator_version(Some(b"0.1.0-beta.7".to_vec()));
    let staged = load_ass_file_sync(&path_a, None).unwrap();
    let doc_a = store.activate(staged).unwrap();
    let ids: Vec<_> = store
        .session(doc_a)
        .unwrap()
        .document()
        .lines()
        .map(|l| l.id)
        .collect();
    store
        .session_mut(doc_a)
        .unwrap()
        .set_selection(Selection::single(ids[1]));
    store
        .session_mut(doc_a)
        .unwrap()
        .edit_draft_text(ids[1], b"Edited during write test".to_vec());

    let pool = TaskPool::new(2);
    let plan = store
        .prepare_save(doc_a, None, Some(b"v1-layout".to_vec()))
        .unwrap();
    let (_permit, rx) = store.start_save(&pool, plan, false, None).unwrap();

    let second_plan = store.prepare_save(doc_a, None, None).unwrap();
    assert_eq!(
        store.start_save(&pool, second_plan, false, None).err(),
        Some(SaveRefusal::WriteInProgress)
    );

    store
        .session_mut(doc_a)
        .unwrap()
        .edit_draft_text(ids[2], b"Newer edit".to_vec());
    store.session_mut(doc_a).unwrap().commit_draft();

    let completion = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(completion.outcome.published());
    store.apply_save_completion(completion);
    assert!(store.session(doc_a).unwrap().is_dirty());
    assert_eq!(
        store
            .session(doc_a)
            .unwrap()
            .document()
            .parts()
            .script_info(ACTIVE_LINE_KEY),
        Some(b"1".as_slice())
    );
    let saved_bytes = fs::read(&path_a).unwrap();
    let saved_text = String::from_utf8_lossy(&saved_bytes);
    assert!(saved_text.contains("Active Line: 1"));
    assert!(saved_text.contains("Layout=v1-layout"));
    assert!(saved_text.contains("HikariSub v0.1.0-beta.7"));

    fs::write(&path_a, generate_ass(1)).unwrap();
    assert_eq!(
        store.save_sync(doc_a, None, None, false),
        Err(SaveError::Refused(SaveRefusal::ExternalChange))
    );
    store.accept_external_change(doc_a).unwrap();
    assert!(
        store
            .save_sync(doc_a, None, None, false)
            .unwrap()
            .published()
    );
    assert!(!store.session(doc_a).unwrap().is_dirty());

    fs::write(&path_b, generate_ass(2)).unwrap();
    let doc_b = store
        .activate(load_ass_file_sync(&path_b, None).unwrap())
        .unwrap();
    let plan_collide = store
        .prepare_save(doc_a, Some(path_b.clone()), None)
        .unwrap();
    assert_eq!(
        store.start_save(&pool, plan_collide, false, None).err(),
        Some(SaveRefusal::DestinationOwnedByOtherDocument)
    );
    assert!(store.close(doc_b));
    let outcome = store
        .save_sync(doc_a, Some(path_b.clone()), None, false)
        .unwrap();
    assert_eq!(outcome, WriteOutcome::Written);
    assert_eq!(store.destination(doc_a), Some(path_b.as_path()));
    assert_eq!(
        store
            .session(doc_a)
            .unwrap()
            .document()
            .parts()
            .sections
            .iter()
            .find(|s| s.kind == hikari_subtitle::SectionKind::Hikari)
            .and_then(|s| s.records.iter().find_map(|r| match r {
                hikari_subtitle::Record::Property(p) if p.key == LAYOUT_KEY =>
                    Some(p.value.as_slice()),
                _ => None,
            })),
        Some(b"v1-layout".as_slice())
    );
}

#[test]
fn recovery_store_and_background_autosave_preserve_drafts_and_integrity() {
    let dir = TempDir::new("recovery");
    let store = Arc::new(RecoveryStore::new(
        dir.path().to_path_buf(),
        String::from("session-1"),
        2,
    ));

    let mut docs = DocumentStore::new();
    let doc = docs.create_new();
    let line_id = docs
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    docs.session_mut(doc).unwrap().edit_draft(
        line_id,
        &DraftChange {
            text: Some(b"Unsaved draft line".to_vec()),
            translation: Some(b"Translated draft".to_vec()),
            translation_carried: true,
            extra: Some(vec![
                Extradata {
                    key: b"order".to_vec(),
                    value: b"2 1\n\0\xff".to_vec(),
                },
                Extradata {
                    key: b"empty".to_vec(),
                    value: Vec::new(),
                },
            ]),
            layer: Some(3),
            ..DraftChange::default()
        },
    );
    let pending = docs.session(doc).unwrap().draft_change().unwrap().1.clone();

    let session = docs.session(doc).unwrap();
    let version = session.version();
    assert!(
        AutosaveRequest::capture(
            session,
            "doc-1",
            "Untitled",
            "",
            SaveOptions::default(),
            Some(version)
        )
        .is_none()
    );
    let req = AutosaveRequest::capture(
        session,
        "doc-1",
        "Untitled",
        "",
        SaveOptions::default(),
        None,
    )
    .expect("dirty version captures request");

    let pool = TaskPool::new(1);
    let wakes = Arc::new(AtomicUsize::new(0));
    let wakes_cb = Arc::clone(&wakes);
    let rx = start_background_autosave(
        &pool,
        Arc::clone(&store),
        req,
        Some(Arc::new(move || {
            wakes_cb.fetch_add(1, Ordering::Relaxed);
        })),
    );
    let res = rx.recv_timeout(Duration::from_secs(5)).unwrap();
    pool.wait_idle();
    assert_eq!(res.key, "doc-1");
    assert_eq!(res.status, AutosaveStatus::Written { generation: 1 });
    assert_eq!(wakes.load(Ordering::Relaxed), 1);

    let loaded = store.read("doc-1", 1).expect("read generation 1");
    assert_eq!(loaded.draft_row, Some(0));
    assert_eq!(loaded.draft, Some(pending));

    let now_ms = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_millis() as u64;
    for written_ms in [1000u64, now_ms] {
        let content = RecoveryContent {
            extension: String::from("ass"),
            title: String::from("Untitled"),
            original_path: String::new(),
            written_ms,
            bytes: generate_ass(1),
            draft_row: None,
            draft: None,
            frame_rate: Some((24000, 1001)),
            files: Vec::new(),
        };
        store.write("doc-1", &content).unwrap();
    }
    let bundles = store.list();
    assert_eq!(bundles.len(), 1);
    assert_eq!(bundles[0].generations, vec![2, 3]);
    assert!(store.read("doc-1", 1).is_none());

    let corrupt_path = dir.path().join("doc-1/3/content");
    let mut bytes = fs::read(&corrupt_path).unwrap();
    bytes[0] ^= 0xff;
    fs::write(&corrupt_path, bytes).unwrap();
    assert!(store.read("doc-1", 3).is_none());

    store.prune(SystemTime::now(), Duration::from_secs(60));
    assert!(store.list().is_empty());
}

#[test]
fn an_autosave_reads_back_in_its_own_format_with_the_active_line() {
    let dir = TempDir::new("autosave-format");
    let folder = dir.path().to_path_buf();
    let store = Arc::new(RecoveryStore::new(folder, String::from("session-1"), 2));
    let pool = TaskPool::new(1);
    let srt =
        b"1\n00:00:01,000 --> 00:00:02,000\nLine 0\n\n2\n00:00:03,000 --> 00:00:04,000\nLine 1\n";
    for (extension, source) in [("ass", generate_ass(2)), ("srt", srt.to_vec())] {
        let mut session =
            DocumentSession::from_loaded(load_subtitle(&source, extension).expect("subtitles"));
        let second = session.document().lines().nth(1).expect("line").id;
        session.set_selection(Selection::single(second));
        session.edit_draft(
            second,
            &DraftChange {
                text: Some(b"Changed".to_vec()),
                ..DraftChange::default()
            },
        );
        assert!(session.commit_draft());

        let options = SaveOptions::default();
        let request = AutosaveRequest::capture(&session, extension, "", "", options, None);
        let request = request.expect("unsaved change");
        start_background_autosave(&pool, Arc::clone(&store), request, None);
        pool.wait_idle();

        let saved = store.read(extension, 1).expect("autosave");
        let loaded = load_subtitle(&saved.bytes, &saved.extension).expect("reads back");
        assert_eq!(saved.extension, extension);
        assert_eq!(loaded.document.format, session.parts().format);
        let mut restored = DocumentSession::from_loaded(loaded);
        let texts: Vec<_> = restored
            .document()
            .lines()
            .map(|l| l.text.to_vec())
            .collect();
        assert_eq!(texts, [b"Line 0".to_vec(), b"Changed".to_vec()]);
        if extension == "ass" {
            select_saved_active_line(&mut restored);
            let active = restored.selection().active.expect("active line");
            assert_eq!(restored.document().row(active), Some(1));
        }
    }
}

#[test]
fn background_load_enforces_size_limit_regular_file_and_symlink_policy() {
    let dir = TempDir::new("bg-bounds");
    let pool = TaskPool::new(2);

    let (_h, dir_rx) = start_background_load(&pool, dir.path().to_path_buf(), None, None);
    match dir_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Failed { error, .. } => assert_eq!(error, LoadError::AccessDenied),
        other => panic!("expected AccessDenied for directory, got {other:?}"),
    }

    let script = generate_ass(4);
    let file_path = dir.path().join("bounded.ass");
    fs::write(&file_path, &script).unwrap();

    let too_small_cap = BackgroundLoadOptions {
        max_bytes: (script.len() - 1) as u64,
        ..BackgroundLoadOptions::default()
    };
    let (_h, rx_large) =
        start_background_load_with_options(&pool, file_path.clone(), None, too_small_cap, None);
    match rx_large.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Failed { error, .. } => {
            assert_eq!(
                error,
                LoadError::TooLarge {
                    max_bytes: (script.len() - 1) as u64,
                }
            );
        }
        other => panic!("expected TooLarge, got {other:?}"),
    }

    let exact_cap = BackgroundLoadOptions {
        max_bytes: script.len() as u64,
        ..BackgroundLoadOptions::default()
    };
    let (_h, rx_exact) =
        start_background_load_with_options(&pool, file_path.clone(), None, exact_cap, None);
    match rx_exact.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(staged) => assert_eq!(staged.loaded.document.lines().count(), 4),
        other => panic!("expected Loaded at exact cap, got {other:?}"),
    }

    #[cfg(unix)]
    {
        let link_path = dir.path().join("linked.ass");
        std::os::unix::fs::symlink(&file_path, &link_path).unwrap();

        let (_h, rx_allow) = start_background_load(&pool, link_path.clone(), None, None);
        match rx_allow.recv_timeout(Duration::from_secs(5)).unwrap() {
            LoadCompletion::Loaded(staged) => assert_eq!(staged.loaded.document.lines().count(), 4),
            other => panic!("expected regular-file symlink allowed by default, got {other:?}"),
        }

        let strict = BackgroundLoadOptions {
            reject_symlinks: true,
            ..BackgroundLoadOptions::default()
        };
        let (_h, rx_deny) =
            start_background_load_with_options(&pool, link_path, None, strict, None);
        match rx_deny.recv_timeout(Duration::from_secs(5)).unwrap() {
            LoadCompletion::Failed { error, .. } => assert_eq!(error, LoadError::AccessDenied),
            other => panic!("expected AccessDenied when reject_symlinks=true, got {other:?}"),
        }
    }
}

#[test]
fn background_load_dispatches_srt_lyrics_and_custom_import_hooks() {
    let dir = TempDir::new("bg-formats");
    let pool = TaskPool::new(2);

    let srt_path = dir.path().join("sample.srt");
    fs::write(
        &srt_path,
        b"1\n00:00:01,000 --> 00:00:03,500\nHello from SRT\n\n",
    )
    .unwrap();
    let (_h, srt_rx) = start_background_load(&pool, srt_path, None, None);
    match srt_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(staged) => {
            assert_eq!(staged.loaded.document.format, SubtitleFormat::Srt);
            assert_eq!(staged.loaded.document.lines().count(), 1);
            assert_eq!(
                staged
                    .loaded
                    .document
                    .lines()
                    .next()
                    .unwrap()
                    .text
                    .as_slice(),
                b"Hello from SRT"
            );
        }
        other => panic!("expected SRT Loaded, got {other:?}"),
    }

    let lrc_path = dir.path().join("song.lrc");
    fs::write(
        &lrc_path,
        b"[00:01.00]First verse\n[00:04.50]Second verse\n",
    )
    .unwrap();
    let (_h, lrc_rx) = start_background_load(&pool, lrc_path, None, None);
    match lrc_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(staged) => {
            assert_eq!(staged.loaded.document.lines().count(), 2);
            assert_eq!(
                staged
                    .loaded
                    .document
                    .lines()
                    .next()
                    .unwrap()
                    .text
                    .as_slice(),
                b"First verse"
            );
        }
        other => panic!("expected LRC Loaded, got {other:?}"),
    }

    let krc_path = dir.path().join("locked.krc");
    fs::write(&krc_path, b"krc1encryptedpayload").unwrap();
    let (_h, krc_rx) = start_background_load(&pool, krc_path, None, None);
    match krc_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Failed {
            error: LoadError::MalformedLyrics(problem),
            ..
        } => assert_eq!(problem.kind, LyricsProblemKind::Encrypted),
        other => panic!("expected Encrypted MalformedLyrics, got {other:?}"),
    }

    let encoded_lrc = dir.path().join("decoded.lrc");
    fs::write(&encoded_lrc, b"RAW-TOKEN").unwrap();
    let decoder_opts = BackgroundLoadOptions {
        lyrics_decoder: Some(Arc::new(|raw| {
            (raw == b"RAW-TOKEN").then(|| b"[00:02.00]Decoded line\n".to_vec())
        })),
        ..BackgroundLoadOptions::default()
    };
    let (_h, dec_rx) =
        start_background_load_with_options(&pool, encoded_lrc, None, decoder_opts, None);
    match dec_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(staged) => {
            assert_eq!(
                staged
                    .loaded
                    .document
                    .lines()
                    .next()
                    .unwrap()
                    .text
                    .as_slice(),
                b"Decoded line"
            );
        }
        other => panic!("expected decoded LRC Loaded, got {other:?}"),
    }

    let ytt_path = dir.path().join("captions.ytt");
    fs::write(&ytt_path, b"<timedtext>ok</timedtext>").unwrap();
    let hook_ok = BackgroundLoadOptions {
        import_hook: Some(Arc::new(|bytes, ext, _| {
            if ext != "ytt" {
                return None;
            }
            if bytes == b"<timedtext>ok</timedtext>" {
                Some(Ok(load_ass(&generate_ass(2))))
            } else {
                Some(Err(LoadError::ImportFailed(Box::from("bad srv3"))))
            }
        })),
        ..BackgroundLoadOptions::default()
    };
    let (_h, ytt_ok_rx) =
        start_background_load_with_options(&pool, ytt_path.clone(), None, hook_ok.clone(), None);
    match ytt_ok_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Loaded(staged) => assert_eq!(staged.loaded.document.lines().count(), 2),
        other => panic!("expected hook Loaded, got {other:?}"),
    }

    let bad_ytt = dir.path().join("broken.ytt");
    fs::write(&bad_ytt, b"<broken/>").unwrap();
    let (_h, ytt_err_rx) = start_background_load_with_options(&pool, bad_ytt, None, hook_ok, None);
    match ytt_err_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Failed { error, .. } => {
            assert_eq!(error, LoadError::ImportFailed(Box::from("bad srv3")));
        }
        other => panic!("expected ImportFailed, got {other:?}"),
    }

    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let release_rx = Mutex::new(release_rx);
    let gated_opts = BackgroundLoadOptions {
        import_hook: Some(Arc::new(move |_, ext, _| {
            if ext != "ytt" {
                return None;
            }
            let _ = entered_tx.send(());
            let _ = release_rx
                .lock()
                .ok()
                .and_then(|rx| rx.recv_timeout(Duration::from_secs(5)).ok());
            Some(Ok(load_ass(&generate_ass(1))))
        })),
        ..BackgroundLoadOptions::default()
    };
    let (cancel_handle, cancel_rx) =
        start_background_load_with_options(&pool, ytt_path, None, gated_opts, None);
    entered_rx
        .recv_timeout(Duration::from_secs(5))
        .expect("worker entered import_hook");
    cancel_handle.cancel();
    release_tx.send(()).unwrap();
    match cancel_rx.recv_timeout(Duration::from_secs(5)).unwrap() {
        LoadCompletion::Cancelled { .. } => {
            assert_eq!(cancel_handle.progress().phase, LoadPhase::Cancelled);
        }
        other => panic!("expected Cancelled after mid-hook cancel, got {other:?}"),
    }
}

#[test]
fn an_ass_file_opens_in_the_format_its_text_has() {
    let folder = TempDir::new("ass-text");
    let path = folder.0.join("song.ass");
    let ass_without_lines = Ok((SubtitleFormat::Ass, 0));
    for (text, expected) in [
        (
            "1\n00:00:01,000 --> 00:00:02,500\nfirst\n\n",
            Ok((SubtitleFormat::Srt, 1)),
        ),
        ("[Script Info]\nTitle: Empty\n", ass_without_lines.clone()),
        ("[Events]\n", ass_without_lines.clone()),
        ("", ass_without_lines.clone()),
        ("\u{feff}\r\n", ass_without_lines),
        ("shopping list\n", Err(LoadError::InvalidFormat)),
        ("[remote]\nurl = here\n", Err(LoadError::InvalidFormat)),
    ] {
        fs::write(&path, text).unwrap();
        let opened =
            load_subtitle_file_sync(&path, None, &BackgroundLoadOptions::default()).map(|staged| {
                let session = DocumentSession::from_loaded(staged.loaded);
                let document = session.document();
                (document.parts().format, document.lines().count())
            });
        assert_eq!(opened, expected, "{text:?}");
    }

    fs::write(&path, b"\xff\xd8\xff\xe0\n\x80\x81\n").unwrap();
    let picture = load_subtitle_file_sync(&path, None, &BackgroundLoadOptions::default());
    assert_eq!(picture.unwrap_err(), LoadError::InvalidFormat);
}
