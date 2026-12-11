#![forbid(unsafe_code)]

use hikari_document::{DocumentStore, SaveError, SaveRefusal, load_ass_file_sync};
#[cfg(not(windows))]
use hikari_file_port::PublishError;
use hikari_file_port::{
    DestinationKey, DocumentId, FileManagerBus, FilePort, PermitId, WriteCoordinator, WriteOptions,
    WriteOutcome, WriteResult, containing_folder, extended_windows_path, file_uri_for_path,
    path_from_file_uri, select_in_folder_with,
};
use hikari_task_pool::TaskPool;
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(name: &str) -> Self {
        let n = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-file-port-{}-{n}-{name}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn leftovers(&self) -> usize {
        fs::read_dir(&self.0)
            .expect("read_dir")
            .filter_map(Result::ok)
            .filter(|entry| entry.file_name().to_string_lossy().contains(".hikari-tmp-"))
            .count()
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o755));
        }
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn unknown_sections_fixture() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/fixtures/approved-departures/inputs/unknown-sections.ass")
}

type OutcomeMap = Arc<Mutex<BTreeMap<PermitId, WriteOutcome>>>;

fn outcomes_recorder() -> (
    OutcomeMap,
    impl Fn(PermitId, WriteOutcome) + Send + Sync + 'static,
) {
    let map = Arc::new(Mutex::new(BTreeMap::new()));
    let map_cb = Arc::clone(&map);
    let cb = move |permit, outcome| {
        map_cb.lock().unwrap().insert(permit, outcome);
    };
    (map, cb)
}

#[cfg(target_os = "linux")]
fn virtual_kilobytes() -> usize {
    let status = fs::read_to_string("/proc/self/status").unwrap_or_default();
    for line in status.lines() {
        if let Some(rest) = line.strip_prefix("VmSize:") {
            return rest
                .split_whitespace()
                .next()
                .and_then(|v| v.parse().ok())
                .unwrap_or(0);
        }
    }
    0
}

// parity: PortTest.WritesANewFile
#[test]
fn port_writes_a_new_file() {
    let dir = TempDir::new("writes-new");
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    let target = dir.path().join("new.ass");
    port.start_write(
        PermitId(1),
        &DestinationKey(target.clone()),
        b"hello\r\n".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Written)
    );
    assert_eq!(fs::read(&target).unwrap(), b"hello\r\n");
    assert_eq!(dir.leftovers(), 0);
}

// parity: PortTest.ReplacesAtomicallyAndKeepsPermissions
#[test]
fn port_replaces_atomically_and_keeps_permissions() {
    let dir = TempDir::new("replace-perms");
    let target = dir.path().join("subs.ass");
    fs::write(&target, b"old content").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&target, fs::Permissions::from_mode(0o640)).unwrap();
    }
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::with_options(
        record,
        WriteOptions {
            chunk_size: 3,
            ..WriteOptions::default()
        },
    );
    port.start_write(
        PermitId(2),
        &DestinationKey(target.clone()),
        b"new content, written in chunks".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(2)),
        Some(&WriteOutcome::Written)
    );
    assert_eq!(
        fs::read(&target).unwrap(),
        b"new content, written in chunks"
    );
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mode = fs::metadata(&target).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode, 0o640);
    }
    assert_eq!(dir.leftovers(), 0);
}

// parity: PortTest.MissingDirectoryFails
#[test]
fn port_missing_directory_fails() {
    let dir = TempDir::new("missing-dir");
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    port.start_write(
        PermitId(3),
        &DestinationKey(dir.path().join("absent").join("x.ass")),
        b"x".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(3)),
        Some(&WriteOutcome::Failed)
    );
}

// parity: PortTest.ReadOnlyDirectoryFailsAndKeepsTheOriginal
#[test]
fn port_read_only_directory_fails_and_keeps_the_original() {
    let dir = TempDir::new("ro-dir");
    let locked = dir.path().join("locked");
    fs::create_dir_all(&locked).unwrap();
    let target = locked.join("keep.ass");
    fs::write(&target, b"original").unwrap();

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o555)).unwrap();
        let probe = locked.join(".probe-writable");
        let root_bypass = fs::File::create(&probe).is_ok();
        let _ = fs::remove_file(&probe);
        if root_bypass {
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
            return;
        }
        let (outcomes, record) = outcomes_recorder();
        let port = FilePort::new(record);
        port.start_write(
            PermitId(4),
            &DestinationKey(target.clone()),
            b"replacement".to_vec(),
        );
        port.wait_idle();
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o755)).unwrap();
        assert_eq!(
            outcomes.lock().unwrap().get(&PermitId(4)),
            Some(&WriteOutcome::Failed)
        );
        assert_eq!(fs::read(&target).unwrap(), b"original");
    }

    #[cfg(not(unix))]
    {
        let original_perms = fs::metadata(&target).unwrap().permissions();
        let mut readonly = original_perms.clone();
        readonly.set_readonly(true);
        fs::set_permissions(&target, readonly).unwrap();
        let (outcomes, record) = outcomes_recorder();
        let port = FilePort::new(record);
        port.start_write(
            PermitId(4),
            &DestinationKey(target.clone()),
            b"replacement".to_vec(),
        );
        port.wait_idle();
        fs::set_permissions(&target, original_perms).unwrap();
        assert_eq!(
            outcomes.lock().unwrap().get(&PermitId(4)),
            Some(&WriteOutcome::Failed)
        );
        assert_eq!(fs::read(&target).unwrap(), b"original");
    }
}

// parity: PortTest.PublishFailureLeavesNoTemporaryFile
#[test]
fn port_publish_failure_leaves_no_temporary_file() {
    let dir = TempDir::new("publish-fail");
    let occupied = dir.path().join("occupied.ass");
    fs::create_dir_all(occupied.join("child")).unwrap();
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    port.start_write(
        PermitId(5),
        &DestinationKey(occupied.clone()),
        b"data".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(5)),
        Some(&WriteOutcome::Failed)
    );
    assert!(occupied.is_dir());
    assert_eq!(dir.leftovers(), 0);
}

// parity: PortTest.CancelBeforePublishKeepsTheOriginal
#[test]
fn port_cancel_before_publish_keeps_the_original() {
    let dir = TempDir::new("cancel-before-publish");
    let target = dir.path().join("subs.ass");
    fs::write(&target, b"original").unwrap();
    let (outcomes, record) = outcomes_recorder();
    let port_slot: Arc<Mutex<Option<Arc<FilePort>>>> = Arc::new(Mutex::new(None));
    let slot_cb = Arc::clone(&port_slot);
    let port = Arc::new(FilePort::with_options(
        record,
        WriteOptions {
            before_publish: Some(Arc::new(move |permit| {
                if let Some(port) = slot_cb.lock().unwrap().as_ref() {
                    port.request_cancel(permit);
                }
            })),
            ..WriteOptions::default()
        },
    ));
    *port_slot.lock().unwrap() = Some(Arc::clone(&port));
    port.start_write(
        PermitId(6),
        &DestinationKey(target.clone()),
        b"never published".to_vec(),
    );
    port.wait_idle();
    *port_slot.lock().unwrap() = None;
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(6)),
        Some(&WriteOutcome::Cancelled)
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(dir.leftovers(), 0);
}

// parity: PortTest.EndToEndThroughTheCoordinator
#[test]
fn port_end_to_end_through_the_coordinator() {
    let dir = TempDir::new("coordinator-e2e");
    let reports = Arc::new(Mutex::new(Vec::<(PermitId, WriteOutcome)>::new()));
    let reports_cb = Arc::clone(&reports);
    let port = FilePort::new(move |permit, outcome| {
        reports_cb.lock().unwrap().push((permit, outcome));
    });
    let results = Arc::new(Mutex::new(Vec::<WriteResult>::new()));
    let results_cb = Arc::clone(&results);
    let mut coordinator = WriteCoordinator::new(&port, move |result| {
        results_cb.lock().unwrap().push(result);
    });
    let key = DestinationKey(dir.path().join("doc.ass"));
    coordinator.associate(DocumentId(1), key.clone());
    let permit = coordinator
        .request_permit(DocumentId(1), key.clone(), 9)
        .expect("permit");
    assert!(coordinator.write(permit, b"[Script Info]\n".to_vec()));
    port.wait_idle();
    let batch = std::mem::take(&mut *reports.lock().unwrap());
    for (permit, outcome) in batch {
        coordinator.complete(permit, outcome);
    }
    let recorded = results.lock().unwrap();
    assert_eq!(recorded.len(), 1);
    assert_eq!(recorded[0].outcome, WriteOutcome::Written);
    assert_eq!(recorded[0].revision, 9);
    assert_eq!(fs::read(&key.0).unwrap(), b"[Script Info]\n");
}

// parity: PortTest.ThousandWritesLeaveNoThreadStacksBehind
#[test]
fn port_thousand_writes_leave_no_thread_stacks_behind() {
    let dir = TempDir::new("thousand-writes");
    let target = DestinationKey(dir.path().join("autosaved.ass"));
    let progress = Arc::new((Mutex::new(0u64), Condvar::new()));
    let progress_cb = Arc::clone(&progress);
    let port = FilePort::new(move |_, outcome| {
        assert_eq!(outcome, WriteOutcome::Written);
        let mut count = progress_cb.0.lock().unwrap();
        *count += 1;
        progress_cb.1.notify_one();
    });
    let mut next = 1u64;
    let mut write_batch = |count: u64| {
        let end = next + count;
        while next < end {
            port.start_write(PermitId(next), &target, b"[Script Info]\n".to_vec());
            let mut done = progress.0.lock().unwrap();
            while *done < next {
                done = progress.1.wait(done).unwrap();
            }
            next += 1;
        }
    };
    write_batch(20);
    #[cfg(target_os = "linux")]
    let before = virtual_kilobytes();
    write_batch(1000);
    #[cfg(target_os = "linux")]
    {
        let after = virtual_kilobytes();
        let growth = after.saturating_sub(before);
        assert!(growth < 256 * 1024, "VmSize grew by {growth} kB");
    }
    assert_eq!(fs::read(&target.0).unwrap(), b"[Script Info]\n");
}

// parity: WinPortTest.WritesANewFile
#[test]
fn win_port_writes_a_new_file() {
    let dir = TempDir::new("win-writes-new");
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    let target = dir.path().join("new.ass");
    port.start_write(
        PermitId(1),
        &DestinationKey(target.clone()),
        b"hello".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Written)
    );
    assert_eq!(fs::read(&target).unwrap(), b"hello");
    assert_eq!(dir.leftovers(), 0);
}

// parity: WinPortTest.ReplacesACopiedFile
#[test]
fn win_port_replaces_a_copied_file() {
    let dir = TempDir::new("win-replace-copy");
    let target = dir.path().join("copy.ass");
    fs::copy(unknown_sections_fixture(), &target).unwrap();
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    port.start_write(
        PermitId(1),
        &DestinationKey(target.clone()),
        b"replaced".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Written)
    );
    assert_eq!(fs::read(&target).unwrap(), b"replaced");
    assert_eq!(dir.leftovers(), 0);
}

// parity: WinPortTest.DeepPathsBeyondMaxPath
#[test]
fn win_port_deep_paths_beyond_max_path() {
    assert_eq!(extended_windows_path("C:/a/b/c.ass"), r"\\?\C:\a\b\c.ass");
    assert_eq!(
        extended_windows_path(r"\\?\C:\already\extended.ass"),
        r"\\?\C:\already\extended.ass"
    );

    let dir = TempDir::new("win-deep");
    let mut deep = dir.path().to_path_buf();
    while deep.to_string_lossy().len() < 300 {
        deep.push("a-fairly-long-directory-name");
    }
    let deep_create = if cfg!(windows) {
        PathBuf::from(extended_windows_path(&deep.to_string_lossy()))
    } else {
        deep.clone()
    };
    fs::create_dir_all(&deep_create).unwrap();

    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    let target = deep.join("deep.ass");
    port.start_write(
        PermitId(1),
        &DestinationKey(target.clone()),
        b"deep".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Written)
    );
    let target_read = if cfg!(windows) {
        PathBuf::from(extended_windows_path(&target.to_string_lossy()))
    } else {
        target
    };
    assert_eq!(fs::read(&target_read).unwrap(), b"deep");
}

// parity: WinPortTest.SharingViolationKeepsTheOriginalAndCleansUp
#[test]
fn win_port_sharing_violation_keeps_the_original_and_cleans_up() {
    let dir = TempDir::new("win-sharing-violation");
    let target = dir.path().join("busy.ass");
    fs::write(&target, b"original").unwrap();
    let (outcomes, record) = outcomes_recorder();

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ)
            .open(&target)
            .unwrap();
        let port = FilePort::with_options(
            record,
            WriteOptions {
                replace_patience: Duration::from_millis(200),
                ..WriteOptions::default()
            },
        );
        port.start_write(
            PermitId(1),
            &DestinationKey(target.clone()),
            b"new".to_vec(),
        );
        port.wait_idle();
        drop(holder);
    }

    #[cfg(not(windows))]
    {
        let port = FilePort::with_options(
            record,
            WriteOptions {
                replace_patience: Duration::from_millis(120),
                publish: Some(Arc::new(|_, _| Err(PublishError::Retryable))),
                ..WriteOptions::default()
            },
        );
        port.start_write(
            PermitId(1),
            &DestinationKey(target.clone()),
            b"new".to_vec(),
        );
        port.wait_idle();
    }

    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Failed)
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(dir.leftovers(), 0);
}

// parity: WinPortTest.ReplaceWaitsOutABriefHolder
#[test]
fn win_port_replace_waits_out_a_brief_holder() {
    let dir = TempDir::new("win-brief-holder");
    let target = dir.path().join("scanned.ass");
    fs::write(&target, b"original").unwrap();
    let (outcomes, record) = outcomes_recorder();

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 0x1;
        const FILE_SHARE_WRITE: u32 = 0x2;
        let holder = fs::OpenOptions::new()
            .read(true)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE)
            .open(&target)
            .unwrap();
        let releaser = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(250));
            drop(holder);
        });
        let port = FilePort::new(record);
        port.start_write(
            PermitId(1),
            &DestinationKey(target.clone()),
            b"new".to_vec(),
        );
        port.wait_idle();
        releaser.join().unwrap();
    }

    #[cfg(not(windows))]
    {
        let attempts = Arc::new(AtomicUsize::new(0));
        let attempts_cb = Arc::clone(&attempts);
        let port = FilePort::with_options(
            record,
            WriteOptions {
                replace_patience: Duration::from_secs(2),
                publish: Some(Arc::new(move |temp, dest| {
                    if attempts_cb.fetch_add(1, Ordering::SeqCst) < 3 {
                        Err(PublishError::Retryable)
                    } else {
                        fs::rename(temp, dest).map_err(|_| PublishError::Fatal)
                    }
                })),
                ..WriteOptions::default()
            },
        );
        port.start_write(
            PermitId(1),
            &DestinationKey(target.clone()),
            b"new".to_vec(),
        );
        port.wait_idle();
        assert_eq!(attempts.load(Ordering::SeqCst), 4);
    }

    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Written)
    );
    assert_eq!(fs::read(&target).unwrap(), b"new");
    assert_eq!(dir.leftovers(), 0);
}

// parity: WinPortTest.ReadOnlyDestinationIsNotOverwritten
#[test]
fn win_port_read_only_destination_is_not_overwritten() {
    let dir = TempDir::new("win-ro-dest");
    let target = dir.path().join("ro.ass");
    fs::write(&target, b"original").unwrap();
    let original_perms = fs::metadata(&target).unwrap().permissions();
    let mut perms = original_perms.clone();
    perms.set_readonly(true);
    fs::set_permissions(&target, perms).unwrap();

    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::with_options(
        record,
        WriteOptions {
            reject_readonly_destination: true,
            ..WriteOptions::default()
        },
    );
    port.start_write(
        PermitId(1),
        &DestinationKey(target.clone()),
        b"new".to_vec(),
    );
    port.wait_idle();

    fs::set_permissions(&target, original_perms).unwrap();

    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Failed)
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(dir.leftovers(), 0);
}

// parity: WinPortTest.CancelBeforePublishKeepsTheOriginal
#[test]
fn win_port_cancel_before_publish_keeps_the_original() {
    let dir = TempDir::new("win-cancel");
    let target = dir.path().join("c.ass");
    fs::write(&target, b"original").unwrap();
    let (outcomes, record) = outcomes_recorder();
    let port_slot: Arc<Mutex<Option<Arc<FilePort>>>> = Arc::new(Mutex::new(None));
    let slot_cb = Arc::clone(&port_slot);
    let port = Arc::new(FilePort::with_options(
        record,
        WriteOptions {
            chunk_size: 4,
            before_publish: Some(Arc::new(move |permit| {
                if let Some(port) = slot_cb.lock().unwrap().as_ref() {
                    port.request_cancel(permit);
                }
            })),
            ..WriteOptions::default()
        },
    ));
    *port_slot.lock().unwrap() = Some(Arc::clone(&port));
    port.start_write(
        PermitId(1),
        &DestinationKey(target.clone()),
        b"interrupted write".to_vec(),
    );
    port.wait_idle();
    *port_slot.lock().unwrap() = None;
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Cancelled)
    );
    assert_eq!(fs::read(&target).unwrap(), b"original");
    assert_eq!(dir.leftovers(), 0);
}

// parity: WinPortTest.MissingDirectoryFails
#[test]
fn win_port_missing_directory_fails() {
    let dir = TempDir::new("win-missing-dir");
    let (outcomes, record) = outcomes_recorder();
    let port = FilePort::new(record);
    port.start_write(
        PermitId(1),
        &DestinationKey(dir.path().join("missing").join("x.ass")),
        b"x".to_vec(),
    );
    port.wait_idle();
    assert_eq!(
        outcomes.lock().unwrap().get(&PermitId(1)),
        Some(&WriteOutcome::Failed)
    );
}

// parity: WinPortTest.ThousandWritesLeaveNoThreadHandlesBehind
#[test]
fn win_port_thousand_writes_leave_no_thread_handles_behind() {
    let dir = TempDir::new("win-thousand");
    let target = DestinationKey(dir.path().join("autosaved.ass"));
    let pool = Arc::new(TaskPool::new(2));
    let completed = Arc::new(AtomicUsize::new(0));
    let completed_cb = Arc::clone(&completed);
    let port = FilePort::with_pool(
        Arc::clone(&pool),
        move |_, outcome| {
            assert_eq!(outcome, WriteOutcome::Written);
            completed_cb.fetch_add(1, Ordering::SeqCst);
        },
        WriteOptions::default(),
    );
    for i in 1..=1000u64 {
        port.start_write(PermitId(i), &target, b"[Script Info]\n".to_vec());
        port.wait_idle();
    }
    assert_eq!(completed.load(Ordering::SeqCst), 1000);
    assert_eq!(pool.workers(), 2);
    assert_eq!(fs::read(&target.0).unwrap(), b"[Script Info]\n");
}

// parity: Reopen.CopiedFileOpenEditSaveReopen
#[test]
fn reopen_copied_file_open_edit_save_reopen() {
    let dir = TempDir::new("reopen-edit-save");
    let copy = dir.path().join("copy.ass");
    fs::copy(unknown_sections_fixture(), &copy).unwrap();

    let pool = TaskPool::new(2);
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&copy, None).unwrap())
        .unwrap();
    let first = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    store
        .session_mut(doc)
        .unwrap()
        .edit_draft_text(first, b"Gate, edited".to_vec());
    let plan = store.prepare_save(doc, None, None).unwrap();
    let (_permit, rx) = store.start_save(&pool, plan, false, None).unwrap();
    let completion = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(completion.outcome.published());
    store.apply_save_completion(completion);
    assert!(!store.session(doc).unwrap().is_dirty());

    let saved = String::from_utf8(fs::read(&copy).unwrap()).unwrap();
    assert!(saved.contains(",,Gate, edited"));
    assert!(saved.contains("[Hikari Synthetic Opaque]"));

    store.close(doc);
    let again = store
        .activate(load_ass_file_sync(&copy, None).unwrap())
        .unwrap();
    let first_line = store
        .session(again)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap();
    assert_eq!(first_line.text.as_slice(), b"Gate, edited");
    assert!(!store.session(again).unwrap().is_dirty());
}

// parity: Reopen.ExternalEditOnDiskIsDetectedByContent
#[test]
fn reopen_external_edit_on_disk_is_detected_by_content() {
    let dir = TempDir::new("reopen-external-edit");
    let copy = dir.path().join("copy.ass");
    fs::copy(unknown_sections_fixture(), &copy).unwrap();

    let pool = TaskPool::new(2);
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&copy, None).unwrap())
        .unwrap();

    let modified = String::from_utf8(fs::read(&copy).unwrap())
        .unwrap()
        .replacen("Gate", "gate", 1);
    fs::write(&copy, modified.as_bytes()).unwrap();

    let first = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    store
        .session_mut(doc)
        .unwrap()
        .edit_draft_text(first, b"x".to_vec());
    let plan = store.prepare_save(doc, None, None).unwrap();
    let (_permit, rx) = store.start_save(&pool, plan, false, None).unwrap();
    let completion = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!completion.outcome.published());
    assert_eq!(
        completion.error,
        Some(SaveError::Refused(SaveRefusal::ExternalChange))
    );
    store.apply_save_completion(completion);
    assert!(
        String::from_utf8(fs::read(&copy).unwrap())
            .unwrap()
            .contains("gate")
    );
}

// parity: Reopen.FailedSaveAsKeepsWorkAndAssociation
#[test]
fn reopen_failed_save_as_keeps_work_and_association() {
    let dir = TempDir::new("reopen-failed-save-as");
    let copy = dir.path().join("copy.ass");
    fs::copy(unknown_sections_fixture(), &copy).unwrap();

    let pool = TaskPool::new(2);
    let mut store = DocumentStore::new();
    let doc = store
        .activate(load_ass_file_sync(&copy, None).unwrap())
        .unwrap();
    let first = store
        .session(doc)
        .unwrap()
        .document()
        .lines()
        .next()
        .unwrap()
        .id;
    store
        .session_mut(doc)
        .unwrap()
        .edit_draft_text(first, b"x".to_vec());

    let occupied = dir.path().join("occupied.ass");
    fs::create_dir_all(occupied.join("child")).unwrap();
    let plan = store
        .prepare_save(doc, Some(occupied.clone()), None)
        .unwrap();
    let (_permit, rx) = store.start_save(&pool, plan, false, None).unwrap();
    let completion = rx.recv_timeout(Duration::from_secs(10)).unwrap();
    assert!(!completion.outcome.published());
    store.apply_save_completion(completion);
    assert!(store.session(doc).unwrap().is_dirty());
    assert_eq!(store.destination(doc), Some(copy.as_path()));
    assert!(occupied.is_dir());
}

// parity: ShowInFolderTests::containingFolder
#[test]
fn show_in_folder_containing_folder() {
    assert_eq!(
        containing_folder("/media/show/ep01.mkv").replace('\\', "/"),
        "/media/show"
    );
    assert_eq!(containing_folder("/ep01.mkv").replace('\\', "/"), "/");
    assert_eq!(containing_folder("ep01.mkv"), "ep01.mkv");
}

struct FakeFileManagerBus {
    connected: bool,
    fail: bool,
    shown: Mutex<Vec<(Vec<String>, String)>>,
}

impl FileManagerBus for FakeFileManagerBus {
    fn is_connected(&self) -> bool {
        self.connected
    }

    fn show_items(&self, uris: &[String], startup_id: &str) -> Result<(), String> {
        if self.fail {
            return Err(String::from("org.freedesktop.DBus.Error.ServiceUnknown"));
        }
        self.shown
            .lock()
            .unwrap()
            .push((uris.to_vec(), startup_id.to_owned()));
        Ok(())
    }
}

// parity: ShowInFolderTests::fileManagerShowsTheFileSelected
#[test]
fn show_in_folder_file_manager_shows_the_file_selected() {
    let dir = TempDir::new("show-in-folder");
    let file = dir.path().join("ep 01 (ä).mkv");
    fs::write(&file, b"").unwrap();

    let mut fallbacks = Vec::new();
    let no_service = FakeFileManagerBus {
        connected: true,
        fail: true,
        shown: Mutex::new(Vec::new()),
    };
    select_in_folder_with(&file, &no_service, |folder| {
        fallbacks.push(folder.to_path_buf());
    });
    assert_eq!(fallbacks.len(), 1);
    assert_eq!(fallbacks[0], dir.path());

    let ok_bus = FakeFileManagerBus {
        connected: true,
        fail: false,
        shown: Mutex::new(Vec::new()),
    };
    select_in_folder_with(&file, &ok_bus, |folder| {
        fallbacks.push(folder.to_path_buf());
    });
    assert_eq!(fallbacks.len(), 1);
    let shown = ok_bus.shown.lock().unwrap();
    assert_eq!(shown.len(), 1);
    assert_eq!(shown[0].0, vec![file_uri_for_path(&file)]);
    assert_eq!(shown[0].1, "");
    let decoded = path_from_file_uri(&shown[0].0[0]).expect("decode file URI");
    assert!(decoded.ends_with("ep 01 (ä).mkv"));

    let disconnected = FakeFileManagerBus {
        connected: false,
        fail: false,
        shown: Mutex::new(Vec::new()),
    };
    select_in_folder_with(&file, &disconnected, |folder| {
        fallbacks.push(folder.to_path_buf());
    });
    assert_eq!(fallbacks.len(), 2);
}
