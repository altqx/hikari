use std::collections::BTreeMap;
use std::path::Path;

pub const RECENT_FILES_CAPACITY: usize = 20;

/// Bounded MRU list of recently opened files with optional per-file opened timestamps.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct RecentFiles {
    paths: Vec<String>,
    opened: BTreeMap<String, i64>,
}

impl RecentFiles {
    pub const CAPACITY: usize = RECENT_FILES_CAPACITY;

    pub fn new() -> Self {
        Self::default()
    }

    pub fn entries(&self) -> &[String] {
        &self.paths
    }

    pub fn add(&mut self, path: impl Into<String>, opened_ms: Option<i64>) {
        let path = path.into();
        if path.is_empty() {
            return;
        }
        self.paths.retain(|p| p != &path);
        self.paths.insert(0, path.clone());
        if let Some(ms) = opened_ms {
            self.opened.insert(path, ms);
        } else {
            self.opened.remove(&path);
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
        self.opened.remove(path);
        let before = self.paths.len();
        self.paths.retain(|p| p != path);
        self.paths.len() != before
    }

    pub fn opened(&self, path: &str) -> Option<i64> {
        self.opened.get(path).copied()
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
            if self.paths.iter().any(|p| p == path) {
                self.opened.insert(path.to_owned(), ms);
            }
        }
    }

    fn forget_unlisted(&mut self) {
        self.opened.retain(|k, _| self.paths.iter().any(|p| p == k));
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
        "ass" | "ssa" | "txt" | "srt" | "sub" | "lrc" | "ttml" | "krc" | "qrc" | "ytt" | "srv3"
    ) {
        return OpenKind::Subtitles;
    }
    if more_subtitles.iter().any(|s| s == &ext) {
        return OpenKind::Subtitles;
    }
    OpenKind::Video
}
