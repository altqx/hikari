use hikari_settings::{
    Defaults, FileStorage, FileStore, FolderLock, SettingsStorage, SharedFileStorage, ids,
    read_owned_file, write_file_atomically,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    path: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-settings-store-test-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        if let Ok(entries) = fs::read_dir(&self.path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(meta) = fs::symlink_metadata(&p)
                    && meta.is_file()
                {
                    let mut perms = meta.permissions();
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        perms.set_mode(0o600);
                    }
                    #[cfg(windows)]
                    {
                        #[allow(clippy::permissions_set_readonly_false)]
                        perms.set_readonly(false);
                    }
                    let _ = fs::set_permissions(&p, perms);
                }
            }
        }
        let _ = fs::remove_dir_all(&self.path);
    }
}

struct TurnSignal {
    state: Mutex<u32>,
    cv: Condvar,
}

impl TurnSignal {
    fn new() -> Self {
        Self {
            state: Mutex::new(0),
            cv: Condvar::new(),
        }
    }

    fn signal(&self, next: u32) {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        *g = next;
        self.cv.notify_all();
    }

    fn wait_for(&self, target: u32) {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        while *g != target {
            g = self.cv.wait(g).unwrap_or_else(|e| e.into_inner());
        }
    }
}

// parity: SettingsStoreTests::storesOnOneFolderShareTheFiles
#[test]
fn stores_on_one_folder_share_the_files() {
    let tmp = TempDir::new("share-folder");
    let file = tmp.path().join("settings.toml");
    let a = SharedFileStorage::open(tmp.path());
    let b = SharedFileStorage::open(tmp.path());

    a.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert_eq!(b.integer(ids::AUDIO_VOLUME), 70);
    assert!(!file.exists());
    assert!(b.flush());
    assert!(file.exists());
    assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));
}

// parity: SettingsStoreTests::aConversionThatCannotBeWrittenIsTriedAgainWhole
#[test]
fn a_conversion_that_cannot_be_written_is_tried_again_whole() {
    let tmp = TempDir::new("conv-retry-whole");
    let ini = tmp.path().join("hikari.ini");
    let file = tmp.path().join("settings.toml");
    let blocked = tmp.path().join("state.json");
    fs::write(&ini, "[profile]\naudio.volume=70\nrecent.video=/v.mkv\n").unwrap();
    fs::create_dir_all(blocked.join("x")).unwrap();

    let mut store = FileStore::open(tmp.path(), Defaults::default());
    assert!(!store.files().converted());
    assert_eq!(
        store.integer(ids::AUDIO_VOLUME, hikari_settings::WindowId(0)),
        70
    );
    assert!(!file.exists());
    assert!(ini.exists());

    store.set(ids::AUDIO_DELAY, 5i64).unwrap();
    assert!(!store.flush());
    assert!(!file.exists());

    fs::remove_dir_all(&blocked).unwrap();
    assert!(store.flush());
    assert!(store.files().converted());
    assert!(tmp.path().join("hikari.ini.old").exists());
    assert!(!ini.exists());
    assert!(fs::read_to_string(&blocked).unwrap().contains("/v.mkv"));
    assert_eq!(
        fs::read_to_string(&file).unwrap(),
        "version = 1\n\n[audio]\ndelay = 5\nvolume = 70\n"
    );
}

// parity: SettingsStoreTests::aFileThatCannotBeWrittenIsWrittenLater
#[test]
fn a_file_that_cannot_be_written_is_written_later() {
    let tmp = TempDir::new("write-later");
    let state = tmp.path().join("state.json");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    fs::create_dir_all(state.join("x")).unwrap();

    store
        .set(ids::RECENT_VIDEO, vec![String::from("/v.mkv")])
        .unwrap();
    assert!(!store.flush());
    assert!(state.is_dir());

    fs::remove_dir_all(&state).unwrap();
    assert!(store.flush());
    assert!(fs::read_to_string(&state).unwrap().contains("/v.mkv"));
}

// parity: SettingsStoreTests::aLockedFolderIsWrittenOnceFree
#[test]
fn a_locked_folder_is_written_once_free() {
    let tmp = TempDir::new("locked-folder");
    let file = tmp.path().join("settings.toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());

    let other_lock = FolderLock::try_lock(tmp.path())
        .expect("lock io")
        .expect("acquired external lock");
    store.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert!(!store.flush());
    assert!(!file.exists());
    assert_eq!(
        store.integer(ids::AUDIO_VOLUME, hikari_settings::WindowId(0)),
        70
    );

    drop(other_lock);
    assert!(store.flush());
    assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));
}

// parity: SettingsStoreTests::anotherProgramReplacesTheFileBetweenReads
#[test]
fn another_program_replaces_the_file_between_reads() {
    let tmp = TempDir::new("replace-between-reads");
    let file = tmp.path().join("settings.toml");
    let version = |n: u32| format!("version = 1\n\n[audio]\nvolume = {n}\n");
    let padding = "#".repeat(64 * 1024);
    write_file_atomically(&file, format!("{}{padding}", version(0)).as_bytes(), None).unwrap();

    let saved = Arc::new(TurnSignal::new());
    let read_done = Arc::new(TurnSignal::new());
    let saved_r = Arc::clone(&saved);
    let read_r = Arc::clone(&read_done);
    let reader_path = file.clone();

    let reader = thread::spawn(move || {
        let mut unread = 0usize;
        let mut stale = 0usize;
        for n in 1..=200u32 {
            saved_r.wait_for(n);
            match read_owned_file(&reader_path) {
                None => unread += 1,
                Some(text) if !text.starts_with(&version(n)) => stale += 1,
                Some(_) => {}
            }
            read_r.signal(n);
        }
        (unread, stale)
    });

    let mut failed = 0usize;
    for n in 1..=200u32 {
        let payload = format!("{}{padding}", version(n));
        if write_file_atomically(&file, payload.as_bytes(), None).is_err() {
            failed += 1;
        }
        saved.signal(n);
        read_done.wait_for(n);
    }

    let (unread, stale) = reader.join().expect("reader thread");
    assert_eq!(failed, 0);
    assert_eq!(unread, 0);
    assert_eq!(stale, 0);
}

// parity: SettingsStoreTests::aReplacedFileReloadsAfterEachSave
#[test]
fn a_replaced_file_reloads_after_each_save() {
    let tmp = TempDir::new("reloads-after-save");
    let file = tmp.path().join("settings.toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    store.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert!(store.flush());

    for n in 1..=20i64 {
        let text = format!("version = 1\n\n[audio]\nvolume = {n}\n");
        write_file_atomically(&file, text.as_bytes(), None).expect("external replace");
        let reloaded = store.reload_settings();
        assert!(reloaded.failure.is_none());
        assert_eq!(
            store.integer(ids::AUDIO_VOLUME, hikari_settings::WindowId(0)),
            n
        );
    }
    assert_eq!(
        store.integer(ids::AUDIO_VOLUME, hikari_settings::WindowId(0)),
        20
    );
    assert!(store.files().file_problem().is_none());
}

// parity: SettingsStoreTests::aSaveWaitsOutAShortHoldOnTheFile
#[test]
fn a_save_waits_out_a_short_hold_on_the_file() {
    let tmp = TempDir::new("short-hold");
    let file = tmp.path().join("settings.toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    store.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert!(store.flush());
    assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(&file)
            .expect("open without FILE_SHARE_DELETE");
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(300));
            drop(held);
        });
        store.set(ids::AUDIO_VOLUME, 40i64).unwrap();
        assert!(store.flush());
        release.join().expect("release thread");
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 40"));
        assert!(!tmp.path().join("settings.toml.writing").exists());
    }
    #[cfg(not(windows))]
    {
        store.set(ids::AUDIO_VOLUME, 40i64).unwrap();
        assert!(store.flush());
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 40"));
        assert!(!tmp.path().join("settings.toml.writing").exists());
    }
}

// parity: SettingsStoreTests::aSaveTriesAgainAfterALongerHold
#[test]
fn a_save_tries_again_after_a_longer_hold() {
    let tmp = TempDir::new("longer-hold");
    let file = tmp.path().join("settings.toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    store.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert!(store.flush());

    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        let held = fs::OpenOptions::new()
            .read(true)
            .share_mode(1 | 2)
            .open(&file)
            .expect("open without FILE_SHARE_DELETE");
        let release = thread::spawn(move || {
            thread::sleep(Duration::from_millis(1600));
            drop(held);
        });
        store.set(ids::AUDIO_VOLUME, 40i64).unwrap();
        assert!(!store.flush());
        assert!(store.is_dirty());
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));
        release.join().expect("release thread");
        assert!(store.flush());
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 40"));
    }
    #[cfg(not(windows))]
    {
        let held = FolderLock::try_lock(tmp.path())
            .expect("lock io")
            .expect("acquired lock");
        store.set(ids::AUDIO_VOLUME, 40i64).unwrap();
        assert!(!store.flush());
        assert!(store.is_dirty());
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));
        drop(held);
        assert!(store.flush());
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 40"));
    }
}

// parity: SettingsStoreTests::aReadOnlyFileFailsWithoutWaiting
#[test]
fn a_read_only_file_fails_without_waiting() {
    let tmp = TempDir::new("readonly-fast-fail");
    let file = tmp.path().join("settings.toml");
    let mut store = FileStore::open(tmp.path(), Defaults::default());
    store.set(ids::AUDIO_VOLUME, 70i64).unwrap();
    assert!(store.flush());

    #[cfg(windows)]
    {
        let mut perms = fs::metadata(&file).unwrap().permissions();
        perms.set_readonly(true);
        fs::set_permissions(&file, perms).unwrap();
        store.set(ids::AUDIO_VOLUME, 40i64).unwrap();
        let start = Instant::now();
        let ok = store.flush();
        let elapsed = start.elapsed();
        let mut restore = fs::metadata(&file).unwrap().permissions();
        #[allow(clippy::permissions_set_readonly_false)]
        restore.set_readonly(false);
        fs::set_permissions(&file, restore).unwrap();
        assert!(!ok);
        assert!(elapsed < Duration::from_millis(500), "took {elapsed:?}");
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));
    }
    #[cfg(not(windows))]
    {
        let blocked = tmp.path().join("state.json");
        fs::create_dir_all(blocked.join("x")).unwrap();
        store
            .set(ids::RECENT_VIDEO, vec![String::from("/v.mkv")])
            .unwrap();
        let start = Instant::now();
        let ok = store.flush();
        let elapsed = start.elapsed();
        assert!(!ok);
        assert!(elapsed < Duration::from_millis(500), "took {elapsed:?}");
        assert!(fs::read_to_string(&file).unwrap().contains("volume = 70"));
    }
}

// parity: SettingsStoreTests::aHikariIniThatCannotBeReadIsNotConverted
#[test]
fn a_hikari_ini_that_cannot_be_read_is_not_converted() {
    let tmp = TempDir::new("unreadable-ini");
    let ini = tmp.path().join("hikari.ini");
    let file = tmp.path().join("settings.toml");

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::write(&ini, "[profile]\naudio.volume=70\n").unwrap();
        fs::set_permissions(&ini, fs::Permissions::from_mode(0o000)).unwrap();
        if fs::File::open(&ini).is_ok() {
            fs::set_permissions(&ini, fs::Permissions::from_mode(0o600)).unwrap();
            return;
        }
        {
            let mut storage = FileStorage::open(tmp.path());
            assert!(!storage.converted());
            assert_eq!(storage.problems().len(), 1);
            assert_eq!(
                storage.problems()[0]
                    .file
                    .file_name()
                    .and_then(|n| n.to_str()),
                Some("hikari.ini")
            );
            let delay = hikari_settings::find_setting(ids::AUDIO_DELAY).unwrap();
            storage.write(delay, hikari_settings::SettingValue::Int(5));
            assert!(!storage.flush());
        }
        assert!(!file.exists());
        assert!(!tmp.path().join("hikari.ini.old").exists());

        fs::set_permissions(&ini, fs::Permissions::from_mode(0o600)).unwrap();
        let again = FileStorage::open(tmp.path());
        assert!(again.converted());
        let vol = hikari_settings::find_setting(ids::AUDIO_VOLUME).unwrap();
        assert_eq!(
            again.read(vol),
            Some(hikari_settings::SettingValue::Int(70))
        );
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(&ini).unwrap();
        {
            let mut storage = FileStorage::open(tmp.path());
            assert!(!storage.converted());
            assert_eq!(storage.problems().len(), 1);
            assert_eq!(
                storage.problems()[0]
                    .file
                    .file_name()
                    .and_then(|n| n.to_str()),
                Some("hikari.ini")
            );
            let delay = hikari_settings::find_setting(ids::AUDIO_DELAY).unwrap();
            storage.write(delay, hikari_settings::SettingValue::Int(5));
            assert!(!storage.flush());
        }
        assert!(!file.exists());
        assert!(!tmp.path().join("hikari.ini.old").exists());

        fs::remove_dir_all(&ini).unwrap();
        fs::write(&ini, "[profile]\naudio.volume=70\n").unwrap();
        let again = FileStorage::open(tmp.path());
        assert!(again.converted());
        let vol = hikari_settings::find_setting(ids::AUDIO_VOLUME).unwrap();
        assert_eq!(
            again.read(vol),
            Some(hikari_settings::SettingValue::Int(70))
        );
    }
}
