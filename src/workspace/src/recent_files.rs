use std::collections::BTreeMap;
use std::path::Path;

use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};

use crate::saved_path::{native_path, same_path};

pub const RECENT_FILES_CAPACITY: usize = 20;

/// Distinguishes which recent-files setting pair (`recent.subtitles*` vs `recent.projects*`) is persisted.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecentKind {
    Subtitles,
    Projects,
}

impl RecentKind {
    pub const fn paths_setting_id(self) -> &'static str {
        match self {
            Self::Subtitles => ids::RECENT_SUBTITLES,
            Self::Projects => ids::RECENT_PROJECTS,
        }
    }

    pub const fn opened_setting_id(self) -> &'static str {
        match self {
            Self::Subtitles => ids::RECENT_SUBTITLES_OPENED,
            Self::Projects => ids::RECENT_PROJECTS_OPENED,
        }
    }
}

/// Bounded MRU list of recently opened files with optional per-file opened timestamps.
/// On Windows, spellings of one path that differ in separators or case are one entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentFiles {
    paths: Vec<String>,
    opened: BTreeMap<String, i64>,
    windows: bool,
}

impl Default for RecentFiles {
    fn default() -> Self {
        Self::with_windows_paths(cfg!(windows))
    }
}

impl RecentFiles {
    pub const CAPACITY: usize = RECENT_FILES_CAPACITY;

    pub fn new() -> Self {
        Self::default()
    }

    fn with_windows_paths(windows: bool) -> Self {
        Self {
            paths: Vec::new(),
            opened: BTreeMap::new(),
            windows,
        }
    }

    fn listed(&self, path: &str) -> Option<&String> {
        self.paths.iter().find(|p| same_path(p, path, self.windows))
    }

    pub fn entries(&self) -> &[String] {
        &self.paths
    }

    pub fn add(&mut self, path: impl Into<String>, opened_ms: Option<i64>) {
        let path = native_path(&path.into(), self.windows);
        if path.is_empty() {
            return;
        }
        self.remove(&path);
        self.paths.insert(0, path.clone());
        if let Some(ms) = opened_ms {
            self.opened.insert(path, ms);
        }
        if self.paths.len() > Self::CAPACITY {
            self.paths.truncate(Self::CAPACITY);
            self.forget_unlisted();
        }
    }

    pub fn set(&mut self, paths: Vec<String>) {
        self.paths.clear();
        self.opened.clear();
        for path in paths.into_iter().rev() {
            self.add(path, None);
        }
    }

    pub fn prune(&mut self, mut missing: impl FnMut(&str) -> bool) -> bool {
        let before = self.paths.len();
        self.paths.retain(|p| !missing(p));
        self.forget_unlisted();
        self.paths.len() != before
    }

    pub fn remove(&mut self, path: &str) -> bool {
        let windows = self.windows;
        self.prune(|p| same_path(p, path, windows))
    }

    pub fn opened(&self, path: &str) -> Option<i64> {
        self.opened.get(self.listed(path)?).copied()
    }

    pub fn opened_records(&self) -> Vec<String> {
        let mut records = Vec::new();
        for path in &self.paths {
            if let Some(&ms) = self.opened.get(path) {
                records.push(format!("{ms} {path}"));
            }
        }
        records
    }

    pub fn set_opened_records(&mut self, records: &[String]) {
        self.opened.clear();
        for record in records {
            let Some((ms_str, path)) = record.split_once(' ') else {
                continue;
            };
            if ms_str.is_empty() {
                continue;
            }
            let Ok(ms) = ms_str.parse::<i64>() else {
                continue;
            };
            if let Some(listed) = self.listed(path).cloned() {
                self.opened.entry(listed).or_insert(ms);
            }
        }
    }

    fn forget_unlisted(&mut self) {
        self.opened.retain(|k, _| self.paths.iter().any(|p| p == k));
    }

    /// Loads paths and opened timestamps for `kind` from `settings`, ignoring malformed records.
    pub fn load_from_settings<S: SettingsStorage>(
        &mut self,
        settings: &Settings<S>,
        kind: RecentKind,
    ) {
        self.set(settings.list(kind.paths_setting_id()));
        self.set_opened_records(&settings.list(kind.opened_setting_id()));
    }

    /// Persists paths and opened timestamps for `kind` into `settings`.
    pub fn save_to_settings<S: SettingsStorage>(
        &self,
        settings: &mut Settings<S>,
        kind: RecentKind,
    ) {
        let _ = settings.set(kind.paths_setting_id(), self.paths.clone());
        let _ = settings.set(kind.opened_setting_id(), self.opened_records());
    }

    /// Loads paths and opened timestamps for `kind` from `hub` for `window`, ignoring malformed records.
    pub fn load_from_hub(&mut self, hub: &Hub, window: WindowId, kind: RecentKind) {
        self.set(hub.list(kind.paths_setting_id(), window));
        self.set_opened_records(&hub.list(kind.opened_setting_id(), window));
    }

    /// Persists paths and opened timestamps for `kind` into `hub`.
    pub fn save_to_hub(&self, hub: &mut Hub, kind: RecentKind) {
        let _ = hub.set(kind.paths_setting_id(), self.paths.clone());
        let _ = hub.set(kind.opened_setting_id(), self.opened_records());
    }
}

/// Returns true only for local files that do not exist; UNC paths and remote drives count as present.
pub fn is_missing_local_file(
    path: &str,
    exists: impl Fn(&str) -> bool,
    is_remote_drive: impl Fn(char) -> bool,
) -> bool {
    if path.starts_with("\\\\") {
        return false;
    }
    let bytes = path.as_bytes();
    if bytes.len() > 2 && bytes[1] == b':' && is_remote_drive(char::from(bytes[0])) {
        return false;
    }
    !exists(path)
}

/// Classification of a file or folder dropped onto or passed to the application.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenKind {
    Subtitles,
    Script,
    Keyframes,
    Video,
    Session,
    Folder,
    Refused,
}

fn lower_extension(path: &str) -> String {
    let ext = match path.rfind('.') {
        Some(dot) => &path[dot + 1..],
        None => path,
    };
    ext.to_ascii_lowercase()
}

/// Classifies `path` as folder, subtitles, script, keyframes, session, video, or refused.
pub fn open_kind_of(path: &str, single: bool, more_subtitles: &[String]) -> OpenKind {
    if Path::new(path).is_dir() {
        return OpenKind::Folder;
    }
    let ext = lower_extension(path);
    if matches!(ext.as_str(), "exe" | "zip" | "rar" | "7z") {
        return OpenKind::Refused;
    }
    if matches!(ext.as_str(), "lua" | "moon") {
        return OpenKind::Script;
    }
    if matches!(ext.as_str(), "hksession" | "kls") {
        return if single {
            OpenKind::Session
        } else {
            OpenKind::Refused
        };
    }
    if single
        && (matches!(ext.as_str(), "pass" | "stats" | "log")
            || (ext == "txt" && path.ends_with("_keyframes.txt")))
    {
        return OpenKind::Keyframes;
    }
    if matches!(
        ext.as_str(),
        "hss"
            | "ass"
            | "ssa"
            | "txt"
            | "srt"
            | "sub"
            | "lrc"
            | "ttml"
            | "krc"
            | "qrc"
            | "ytt"
            | "srv3"
    ) {
        return OpenKind::Subtitles;
    }
    if more_subtitles.iter().any(|s| s == &ext) {
        return OpenKind::Subtitles;
    }
    OpenKind::Video
}

#[cfg(test)]
mod tests {
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};

    use super::{RecentFiles, RecentKind};

    #[test]
    fn recent_files_roundtrip_subtitles_and_projects_opened_timestamps() {
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        let mut subs = RecentFiles::new();
        subs.add("/media/ep01.ass", Some(1_700_000_000_000));
        subs.add("/media/ep02.ass", Some(1_700_000_060_000));
        subs.save_to_settings(&mut settings, RecentKind::Subtitles);

        assert_eq!(
            settings.list(ids::RECENT_SUBTITLES_OPENED),
            vec![
                "1700000060000 /media/ep02.ass".to_owned(),
                "1700000000000 /media/ep01.ass".to_owned(),
            ]
        );

        settings
            .set(
                ids::RECENT_SUBTITLES_OPENED,
                vec![
                    "not-a-timestamp /media/ep02.ass".to_owned(),
                    "missing-space".to_owned(),
                    "1700000000000 /media/unlisted.ass".to_owned(),
                    "1700000000000 /media/ep01.ass".to_owned(),
                ],
            )
            .unwrap();
        let mut reloaded_subs = RecentFiles::new();
        reloaded_subs.load_from_settings(&settings, RecentKind::Subtitles);
        assert_eq!(
            reloaded_subs.opened("/media/ep01.ass"),
            Some(1_700_000_000_000)
        );
        assert_eq!(reloaded_subs.opened("/media/ep02.ass"), None);
        assert_eq!(reloaded_subs.opened("/media/unlisted.ass"), None);

        let mut hub = Hub::new(Defaults::default());
        let w = WindowId(1);
        hub.open_window(w, None, false);
        let mut projects = RecentFiles::new();
        projects.add("/work/show-a", Some(1_710_000_000_000));
        projects.save_to_hub(&mut hub, RecentKind::Projects);
        assert_eq!(
            hub.list(ids::RECENT_PROJECTS_OPENED, w),
            vec!["1710000000000 /work/show-a".to_owned()]
        );

        let mut reloaded_projects = RecentFiles::new();
        reloaded_projects.load_from_hub(&hub, w, RecentKind::Projects);
        assert_eq!(reloaded_projects.entries(), &["/work/show-a"]);
        assert_eq!(
            reloaded_projects.opened("/work/show-a"),
            Some(1_710_000_000_000)
        );
    }

    #[test]
    fn spellings_of_one_windows_path_are_one_entry() {
        let cases = [
            (true, r"C:\sa\Ep 01.ass", "C:/sa/Ep 01.ass", true),
            (true, r"C:\sa\ep 01.ass", r"c:\SA\Ep 01.ASS", true),
            (true, r"C:\sa\Épisode.ass", "C:/sa/épisode.ass", true),
            (true, r"C:\sa\show", r"\\?\C:\sa\show", true),
            (true, r"\\nas\subs\a.ass", "//nas/subs/a.ass", true),
            (true, r"\\nas\subs\a.ass", r"\\?\UNC\nas\subs\a.ass", true),
            (true, r"C:\sa\a.ass", r"D:\sa\a.ass", false),
            (true, r"C:\sa\a.ass", r"C:\sa\b\a.ass", false),
            (false, "/sa/a.ass", "/sa/A.ass", false),
            (false, "/sa/a.ass", r"/sa\a.ass", false),
        ];
        for (windows, newer, older, same) in cases {
            let mut stored = RecentFiles::with_windows_paths(windows);
            stored.set(vec![newer.to_owned(), older.to_owned()]);
            stored.set_opened_records(&[format!("2 {newer}"), format!("1 {older}")]);
            let mut added = RecentFiles::with_windows_paths(windows);
            added.add(older, Some(1));
            added.add(newer, Some(2));
            assert_eq!(stored, added, "{newer} | {older}");
            assert_eq!(added.entries()[0], newer);
            assert_eq!(added.entries().len(), if same { 1 } else { 2 }, "{older}");
            assert_eq!(added.opened(older), Some(if same { 2 } else { 1 }));
            assert!(added.remove(older));
            assert_eq!(added.entries().is_empty(), same, "{older}");
        }
    }
}
