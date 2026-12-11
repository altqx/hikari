use crate::check::{
    MAX_WHATS_NEW, ReleaseEntry, is_prerelease, whats_new_copy_key, whats_new_releases,
    whats_new_shown, whats_new_since,
};
use crate::checker::{UpdateChecker, UpdateFeed};
use crate::installer::UpdateEnvironment;
use crate::markdown::{is_web_link, render_markdown};
use hikari_package_info::PackageKind;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};

/// Maximum size accepted when reading or writing the What's New cache file.
pub const MAX_WHATS_NEW_CACHE_BYTES: usize = 4 * 1024 * 1024;

/// State of [`WhatsNew`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WhatsNewState {
    Ready,
    None,
    Fetching,
    Failed,
    Off,
}

impl WhatsNewState {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::None => "none",
            Self::Fetching => "fetching",
            Self::Failed => "failed",
            Self::Off => "off",
        }
    }
}

/// One release formatted for display in the What's New card/dialog.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownRelease {
    pub version: String,
    pub name: String,
    /// Calendar date `YYYY-MM-DD` parsed from `published_at`, or empty if absent/invalid.
    pub date: String,
    pub prerelease: bool,
    pub notes: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CacheEntry {
    tag: String,
    name: String,
    published: String,
    prerelease: bool,
    notes: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct CacheDocument {
    installed: String,
    since: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    releases: Option<Vec<CacheEntry>>,
}

fn shown_release(release: &ReleaseEntry) -> ShownRelease {
    let version = release
        .tag
        .strip_prefix('v')
        .unwrap_or(&release.tag)
        .to_owned();
    let name = if release.name.is_empty() || release.name == release.tag {
        format!("HikariSub {version}")
    } else {
        release.name.clone()
    };
    let date = parse_iso_date(&release.published);
    ShownRelease {
        version,
        name,
        date,
        prerelease: is_prerelease(release),
        notes: release.notes.clone(),
    }
}

fn parse_iso_date(published: &str) -> String {
    let bytes = published.as_bytes();
    if bytes.len() >= 10
        && bytes[4] == b'-'
        && bytes[7] == b'-'
        && bytes[0..4].iter().all(u8::is_ascii_digit)
        && bytes[5..7].iter().all(u8::is_ascii_digit)
        && bytes[8..10].iter().all(u8::is_ascii_digit)
    {
        published[..10].to_owned()
    } else {
        String::new()
    }
}

/// Manages release-notes history, bounded cache persistence, and safe Markdown rendering for What's New.
pub struct WhatsNew {
    cache_file: Option<PathBuf>,
    installed: String,
    since: String,
    between: Vec<ReleaseEntry>,
    shown: Vec<ShownRelease>,
    more: usize,
    known: bool,
    waiting: bool,
    started: bool,
    updated: bool,
}

impl WhatsNew {
    pub fn new(installed: impl Into<String>, cache_file: Option<PathBuf>) -> Self {
        Self {
            cache_file,
            installed: installed.into(),
            since: String::new(),
            between: Vec::new(),
            shown: Vec::new(),
            more: 0,
            known: false,
            waiting: false,
            started: false,
            updated: false,
        }
    }

    pub fn releases(&self) -> &[ShownRelease] {
        &self.shown
    }

    pub fn more(&self) -> usize {
        self.more
    }

    pub fn since(&self) -> &str {
        &self.since
    }

    pub fn updated(&self) -> bool {
        self.updated
    }

    pub fn state(&self, auto_check: bool) -> WhatsNewState {
        if self.waiting {
            return WhatsNewState::Fetching;
        }
        if self.known {
            return if self.shown.is_empty() {
                WhatsNewState::None
            } else {
                WhatsNewState::Ready
            };
        }
        if auto_check {
            WhatsNewState::Failed
        } else {
            WhatsNewState::Off
        }
    }

    /// Loads cached history, updates the version-run-before marker, and marks a fetch needed when uncached and `auto_check` is on.
    pub fn start(&mut self, checker: &UpdateChecker) {
        self.started = true;
        self.installed = checker.version().to_owned();
        let cache = self.read_cache();
        let last_run = cache.as_ref().map(|c| c.installed.as_str()).unwrap_or("");
        let last_since = cache.as_ref().map(|c| c.since.as_str()).unwrap_or("");
        self.updated = !last_run.is_empty() && last_run != self.installed;
        self.since = whats_new_since(last_run, last_since, &self.installed);
        self.known = cache.as_ref().is_some_and(|c| self.load_cache(c));
        if last_run != self.installed || last_since != self.since {
            self.save_cache();
        }
        if !self.known && checker.auto_check() {
            self.waiting = true;
        }
        self.refresh_shown(checker.stable_only_applied());
    }

    /// Triggers a deferred fetch when nothing is cached and `auto_check` is enabled.
    pub fn fetch_if_needed(&mut self, checker: &mut UpdateChecker) {
        if self.known || !checker.auto_check() {
            return;
        }
        if !self.waiting {
            self.waiting = true;
        }
        if let Some(true) = checker.last_list_read()
            && !checker.releases().is_empty()
        {
            self.on_releases_read(true, checker);
            return;
        }
        let ok = checker.read_releases();
        self.on_releases_read(ok, checker);
    }

    /// Consumes a completed release-list read from [`UpdateChecker`].
    pub fn on_releases_read(&mut self, ok: bool, checker: &UpdateChecker) {
        if !self.waiting && !(ok && checker.auto_check()) {
            return;
        }
        self.waiting = false;
        if ok {
            self.between = whats_new_releases(checker.releases(), &self.since, &self.installed);
            self.known = true;
            self.save_cache();
        }
        self.refresh_shown(checker.stable_only_applied());
    }

    /// Refreshes displayed releases when `UpdateChecker` options (`auto_check` / `stable_only`) change.
    pub fn on_options_changed(&mut self, checker: &mut UpdateChecker) {
        if self.started && !self.known && checker.auto_check() {
            self.fetch_if_needed(checker);
        } else {
            self.refresh_shown(checker.stable_only_applied());
        }
    }

    /// Renders release-notes Markdown into safe HTML without raw HTML or images.
    pub fn render(markdown: &str, muted: &str, link: &str, code: &str) -> String {
        render_markdown(markdown, muted, link, code)
    }

    /// Opens `url` via the environment callback only if it is an `http(s)` web link without userinfo.
    pub fn open_link(url: &str, env: &UpdateEnvironment) -> bool {
        if !is_web_link(url) {
            return false;
        }
        env.open_url.as_ref().map(|open| open(url)).unwrap_or(false)
    }

    /// Opens the feed's full release-notes index page.
    pub fn open_all_release_notes(feed: &UpdateFeed, env: &UpdateEnvironment) -> bool {
        let url = Self::all_release_notes_url(feed);
        env.open_url
            .as_ref()
            .map(|open| open(&url))
            .unwrap_or(false)
    }

    /// Computes the full release-notes page URL for `feed`.
    pub fn all_release_notes_url(feed: &UpdateFeed) -> String {
        feed.page_base
            .strip_suffix("/tag/")
            .unwrap_or(&feed.page_base)
            .to_owned()
    }

    /// Computes the per-copy cache file path inside `env.cache_dir`.
    pub fn cache_file_in(env: &UpdateEnvironment) -> String {
        if env.cache_dir.is_empty() {
            return String::new();
        }
        let path = if env.package.kind == PackageKind::AppImage {
            env.package
                .app_image
                .as_ref()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default()
        } else {
            env.executable.clone()
        };
        let key = whats_new_copy_key(env.package.kind.token(env.windows), &path);
        format!("{}/whats-new-{key}.json", env.cache_dir)
    }

    /// Serializes the What's New cache JSON within `limit` bytes, trimming unseen notes first then oldest versions.
    pub fn cache_content(
        installed: &str,
        since: &str,
        releases: &[ReleaseEntry],
        limit: usize,
    ) -> Vec<u8> {
        let mut entries: Vec<CacheEntry> = releases
            .iter()
            .map(|r| CacheEntry {
                tag: r.tag.clone(),
                name: r.name.clone(),
                published: r.published.clone(),
                prerelease: r.prerelease,
                notes: r.notes.clone(),
            })
            .collect();

        let serialize = |entries: &[CacheEntry]| -> Vec<u8> {
            let doc = CacheDocument {
                installed: installed.to_owned(),
                since: since.to_owned(),
                releases: Some(entries.to_vec()),
            };
            serde_json::to_vec(&doc).unwrap_or_default()
        };

        let mut bytes = serialize(&entries);
        if bytes.len() <= limit {
            return bytes;
        }

        let mut shown = vec![false; releases.len()];
        let mut stable = 0usize;
        for (i, r) in releases.iter().enumerate() {
            let pre = is_prerelease(r);
            shown[i] = i < MAX_WHATS_NEW || (!pre && stable < MAX_WHATS_NEW);
            if !pre {
                stable += 1;
            }
        }
        let mut order = Vec::with_capacity(entries.len());
        for i in (0..entries.len()).rev() {
            if !shown[i] {
                order.push(i);
            }
        }
        for i in (0..entries.len()).rev() {
            if shown[i] {
                order.push(i);
            }
        }

        let mut next = 0;
        while bytes.len() > limit && next < order.len() {
            let mut over = (bytes.len() - limit) as isize;
            while over > 0 && next < order.len() {
                let idx = order[next];
                next += 1;
                over -= entries[idx].notes.len() as isize;
                entries[idx].notes.clear();
            }
            bytes = serialize(&entries);
        }

        while bytes.len() > limit && !entries.is_empty() {
            let mut over = (bytes.len() - limit) as isize;
            while over > 0 && !entries.is_empty() {
                let share = serde_json::to_vec(entries.last().unwrap())
                    .map(|v| v.len() + 1)
                    .unwrap_or(1);
                over -= share as isize;
                entries.pop();
            }
            bytes = serialize(&entries);
        }

        if bytes.len() <= limit {
            bytes
        } else {
            Vec::new()
        }
    }

    fn refresh_shown(&mut self, stable_only: bool) {
        self.shown.clear();
        self.more = 0;
        if !self.known {
            return;
        }
        let selected = whats_new_shown(&self.between, &self.installed, stable_only);
        self.shown = selected.releases.iter().map(shown_release).collect();
        self.more = selected.more;
    }

    fn read_cache(&self) -> Option<CacheDocument> {
        let path = self.cache_file.as_deref()?;
        let meta = fs::metadata(path).ok()?;
        if meta.len() as usize > MAX_WHATS_NEW_CACHE_BYTES {
            return None;
        }
        let bytes = fs::read(path).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    fn load_cache(&mut self, cache: &CacheDocument) -> bool {
        self.between.clear();
        if cache.installed != self.installed || cache.since != self.since {
            return false;
        }
        let Some(entries) = &cache.releases else {
            return false;
        };
        let raw: Vec<ReleaseEntry> = entries
            .iter()
            .map(|e| ReleaseEntry {
                tag: e.tag.clone(),
                name: e.name.clone(),
                url: String::new(),
                notes: e.notes.clone(),
                draft: false,
                prerelease: e.prerelease,
                assets: Vec::new(),
                published: e.published.clone(),
            })
            .collect();
        self.between = whats_new_releases(&raw, &self.since, &self.installed);
        true
    }

    fn save_cache(&self) {
        let Some(path) = self.cache_file.as_deref() else {
            return;
        };
        let content = if self.known {
            Self::cache_content(
                &self.installed,
                &self.since,
                &self.between,
                MAX_WHATS_NEW_CACHE_BYTES,
            )
        } else {
            serde_json::to_vec(&CacheDocument {
                installed: self.installed.clone(),
                since: self.since.clone(),
                releases: None,
            })
            .unwrap_or_default()
        };
        if content.is_empty() {
            let _ = fs::remove_file(path);
            return;
        }
        write_cache_atomic(path, &content);
    }
}

fn write_cache_atomic(path: &Path, bytes: &[u8]) {
    if let Some(parent) = path.parent()
        && fs::create_dir_all(parent).is_err()
    {
        return;
    }
    let tmp = path.with_extension("tmp");
    if let Ok(mut file) = File::create(&tmp)
        && file.write_all(bytes).is_ok()
        && file.sync_all().is_ok()
    {
        drop(file);
        let _ = fs::rename(&tmp, path);
    } else {
        let _ = fs::remove_file(&tmp);
    }
}
