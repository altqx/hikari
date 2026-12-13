use std::collections::BTreeMap;
use std::fs::File;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use hikari_workspace::{LocalTime, list_legacy_autosaves, list_legacy_autosaves_with_clock};

struct AutosaveFixture {
    folder: PathBuf,
    times: BTreeMap<u64, LocalTime>,
}

impl AutosaveFixture {
    fn new(prefix: &str) -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let folder = std::env::temp_dir().join(format!(
            "hikari-legacy-subs-{prefix}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).expect("create temp folder");
        Self {
            folder,
            times: BTreeMap::new(),
        }
    }

    fn path(&self) -> &Path {
        &self.folder
    }

    fn write(&mut self, name: &str, text: &str, when: LocalTime) {
        let path = self.folder.join(name);
        let mut file = File::create(&path).expect("create file");
        file.write_all(text.as_bytes()).expect("write file");
        let secs = 1_700_000_000u64 + self.times.len() as u64;
        file.set_modified(UNIX_EPOCH + Duration::from_secs(secs))
            .expect("set mtime");
        self.times.insert(secs, when);
    }

    fn clock(&self) -> impl Fn(SystemTime) -> LocalTime + '_ {
        move |t| {
            let secs = t
                .duration_since(UNIX_EPOCH)
                .expect("mtime after epoch")
                .as_secs();
            self.times[&secs]
        }
    }
}

impl Drop for AutosaveFixture {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.folder);
    }
}

fn lt(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> LocalTime {
    LocalTime {
        year,
        month,
        day,
        hour,
        minute,
        second,
    }
}

// parity: LegacyAutosaves.GroupsByNameNewestFirst
#[test]
fn groups_by_name_newest_first() {
    let mut fx = AutosaveFixture::new("groups");
    fx.write("ep01_0_1.ass", "a", lt(2026, 9, 30, 10, 0, 5));
    fx.write("ep01_0_2.ass", "b", lt(2026, 10, 1, 9, 0, 0));
    fx.write("ep01_1_1.ass", "c", lt(2025, 12, 31, 23, 59, 59));
    fx.write("Untitled_2_1.srt", "d", lt(2026, 1, 2, 3, 4, 5));
    fx.write("ep01_0_3.srt", "e", lt(2026, 1, 1, 0, 0, 0));
    fx.write("empty_0_1.ass", "", lt(2026, 1, 1, 0, 0, 0));
    std::fs::create_dir_all(fx.path().join("folder_0_1.ass")).expect("create folder");

    let files = list_legacy_autosaves_with_clock(fx.path(), "Untitled", fx.clock());
    let mut by_name: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in &files {
        for version in &file.versions {
            by_name
                .entry(file.name.clone())
                .or_default()
                .push(version.written.clone());
        }
    }
    assert_eq!(files.len(), 3);
    assert_eq!(
        by_name["ep01.ass"],
        vec![
            "10/01/2026   09:00:00",
            "09/30/2026   10:00:05",
            "12/31/2025   23:59:59",
        ]
    );
    assert_eq!(by_name["Untitled.srt"], vec!["01/02/2026   03:04:05"]);
    assert_eq!(by_name["ep01.srt"], vec!["01/01/2026   00:00:00"]);
    for file in &files {
        for version in &file.versions {
            assert_eq!(version.file.parent(), Some(fx.path()));
        }
    }
}

// parity: LegacyAutosaves.NamesAsBeforeLastLeavesThem
#[test]
fn names_as_before_last_leaves_them() {
    let mut fx = AutosaveFixture::new("names");
    fx.write("_0_1.ass", "a", lt(2026, 1, 1, 0, 0, 1));
    fx.write("one_1.ass", "b", lt(2026, 1, 1, 0, 0, 2));
    fx.write("DummySubs_0_1.ass", "c", lt(2026, 1, 1, 0, 0, 3));
    fx.write("DummySubs.ass", "d", lt(2026, 1, 1, 0, 0, 4));
    fx.write("noextension", "e", lt(2026, 1, 1, 0, 0, 5));
    fx.write("a_b_c_0_1.ass", "f", lt(2026, 1, 1, 0, 0, 6));

    let files = list_legacy_autosaves_with_clock(fx.path(), "Bez nazwy", fx.clock());
    let versions: BTreeMap<String, usize> = files
        .into_iter()
        .map(|file| (file.name, file.versions.len()))
        .collect();
    assert_eq!(versions.get("Bez nazwy.ass"), Some(&2));
    assert_eq!(versions.get("Bez nazwy.noextension"), Some(&1));
    assert_eq!(versions.get("DummySubs.ass"), Some(&1));
    assert_eq!(versions.get("a_b_c.ass"), Some(&1));
    assert!(!versions.contains_key("DummySubs_0_1.ass"));
}

// parity: LegacyAutosaves.OneVersionPerSecond
#[test]
fn one_version_per_second() {
    let mut fx = AutosaveFixture::new("persec");
    fx.write("ep_0_1.ass", "a", lt(2026, 3, 4, 5, 6, 7));
    fx.write("ep_0_2.ass", "b", lt(2026, 3, 4, 5, 6, 7));

    let files = list_legacy_autosaves_with_clock(fx.path(), "Untitled", fx.clock());
    assert_eq!(files.len(), 1);
    assert_eq!(files[0].versions.len(), 1);
    let first = std::fs::read_dir(fx.path())
        .expect("read_dir")
        .next()
        .expect("at least one entry")
        .expect("entry ok")
        .file_name();
    assert!(first == "ep_0_1.ass" || first == "ep_0_2.ass");
    assert_eq!(
        files[0].versions[0].file.file_name(),
        Some(first.as_os_str())
    );
}

// parity: LegacyAutosaves.NothingIsWritten
#[test]
fn nothing_is_written() {
    let mut fx = AutosaveFixture::new("readonly");
    fx.write("ep_0_1.ass", "content", lt(2026, 3, 4, 5, 6, 7));
    let target = fx.path().join("ep_0_1.ass");
    let before = std::fs::metadata(&target)
        .expect("metadata")
        .modified()
        .expect("mtime");

    let _ = list_legacy_autosaves_with_clock(fx.path(), "Untitled", fx.clock());

    let after = std::fs::metadata(&target)
        .expect("metadata")
        .modified()
        .expect("mtime");
    assert_eq!(after, before);
    assert_eq!(std::fs::read_to_string(&target).expect("read"), "content");
    assert_eq!(std::fs::read_dir(fx.path()).expect("read_dir").count(), 1);
    assert!(list_legacy_autosaves(&fx.path().join("missing"), "Untitled").is_empty());
}
