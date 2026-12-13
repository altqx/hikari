#![forbid(unsafe_code)]

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_launch::{
    BUSY_RETRY_MS, ForwardedLaunchRouter, ForwardedRequest, GATHER_MS, LaunchHost,
    LaunchWindowRequest, file_url_from_path, launch_files, parse_session_json,
    session_has_remote_paths,
};
use hikari_settings::{MemoryStorage, SettingLink, SettingValue, Settings};

static NEXT_ID: AtomicU64 = AtomicU64::new(1);

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("hk-fl-{tag}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self) -> &Path {
        &self.0
    }

    fn join(&self, rel: &str) -> PathBuf {
        self.0.join(rel)
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn write_ass(path: &Path, text: &str) -> String {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("mkdir");
    }
    let body = format!(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,{text}\n"
    );
    fs::write(path, body).expect("write ass");
    path.to_string_lossy().into_owned()
}

fn install_link(id: &str) -> String {
    format!("hikarisub://plugin/install?id={id}")
}

#[derive(Debug, Clone)]
struct TabState {
    title: String,
    untitled: bool,
    dirty: bool,
    history_size: usize,
    has_video: bool,
    has_keyframes: bool,
    unresolved_restore: bool,
}

impl TabState {
    fn untitled() -> Self {
        Self {
            title: "Untitled".to_owned(),
            untitled: true,
            dirty: false,
            history_size: 1,
            has_video: false,
            has_keyframes: false,
            unresolved_restore: false,
        }
    }

    fn titled(path: &str) -> Self {
        let title = Path::new(path)
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or(path)
            .to_owned();
        Self {
            title,
            untitled: false,
            dirty: false,
            history_size: 1,
            has_video: false,
            has_keyframes: false,
            unresolved_restore: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PluginPrompt {
    title: String,
    text: String,
    plugin_id: String,
    kind: &'static str,
}

struct FakeAppHost {
    settings: Settings<MemoryStorage>,
    tabs: Vec<TabState>,
    current_tab: Option<usize>,
    last_session_log: Vec<String>,
    unresolved_restores: usize,
    startup_offer_visible: bool,
    startup_bar_visible: bool,
    startup_restore_in_progress: bool,
    close_review_active: bool,
    modal_dialog_open: bool,
    quitting: bool,
    quit_reviews: i32,
    quit_approved: bool,
    folder_picker_shown: bool,
    subtitles_from_video_prompt: bool,
    session_remote_prompt: Option<String>,
    window_minimized: bool,
    window_maximized: bool,
    window_visible: bool,
    activations: Vec<String>,
    refused_links: Vec<String>,
    opened_settings: Vec<SettingLink>,
    opened_folders: Vec<(String, LaunchWindowRequest)>,
    marketplace_listings: BTreeMap<String, (String, String)>,
    installed_plugins: BTreeMap<String, String>,
    marketplace_requests: Vec<String>,
    plugin_manager_visible: bool,
    chosen_listing_id: Option<String>,
    plugin_prompt: Option<PluginPrompt>,
}

impl FakeAppHost {
    fn new(_settings_path: &Path) -> Self {
        let mut settings = Settings::new(MemoryStorage::default());
        let _ = settings.set("plugins.checkUpdates", SettingValue::Bool(true));
        let mut listings = BTreeMap::new();
        listings.insert(
            "com.example.hello".to_owned(),
            ("Hello".to_owned(), "1.1.0".to_owned()),
        );
        listings.insert(
            "com.example.native".to_owned(),
            ("Native Tools".to_owned(), "1.0.0".to_owned()),
        );
        Self {
            settings,
            tabs: Vec::new(),
            current_tab: None,
            last_session_log: Vec::new(),
            unresolved_restores: 0,
            startup_offer_visible: false,
            startup_bar_visible: false,
            startup_restore_in_progress: false,
            close_review_active: false,
            modal_dialog_open: false,
            quitting: false,
            quit_reviews: 0,
            quit_approved: false,
            folder_picker_shown: false,
            subtitles_from_video_prompt: false,
            session_remote_prompt: None,
            window_minimized: false,
            window_maximized: false,
            window_visible: true,
            activations: Vec::new(),
            refused_links: Vec::new(),
            opened_settings: Vec::new(),
            opened_folders: Vec::new(),
            marketplace_listings: listings,
            installed_plugins: BTreeMap::new(),
            marketplace_requests: Vec::new(),
            plugin_manager_visible: false,
            chosen_listing_id: None,
            plugin_prompt: None,
        }
    }

    fn titles(&self) -> Vec<String> {
        self.tabs.iter().map(|t| t.title.clone()).collect()
    }

    fn add_page(&mut self) {
        self.tabs.push(TabState::untitled());
        self.current_tab = Some(self.tabs.len() - 1);
    }

    fn edit_tab(&mut self, index: usize) {
        self.tabs[index].dirty = true;
        self.tabs[index].history_size += 1;
    }

    fn begin_review(&mut self, quit: bool) {
        self.close_review_active = true;
        if quit {
            self.quitting = true;
            self.quit_reviews += 1;
            self.quit_approved = false;
        }
    }

    fn cancel_review(&mut self, router: &mut ForwardedLaunchRouter) {
        self.close_review_active = false;
        if self.quitting {
            self.quitting = false;
            router.on_quit_cancelled(self);
        }
    }

    fn approve_quit(&mut self) {
        self.close_review_active = false;
        self.quit_approved = true;
    }

    fn answer_plugin_prompt(&mut self, choice: &str) {
        let prompt = self.plugin_prompt.take().expect("plugin prompt open");
        match (prompt.kind, choice) {
            ("updates_off", "turnOn") => {
                let _ = self
                    .settings
                    .set("plugins.checkUpdates", SettingValue::Bool(true));
                self.open_install_link(&prompt.plugin_id);
            }
            ("updates_off", "close") => {}
            ("install", "cancel") => {
                self.plugin_manager_visible = true;
                self.chosen_listing_id = Some(prompt.plugin_id);
            }
            ("unlisted", "ok") => {}
            _ => panic!("unexpected prompt answer ({}, {})", prompt.kind, choice),
        }
    }

    fn answer_session_prompt(&mut self, choice: &str) {
        let path = self
            .session_remote_prompt
            .take()
            .expect("session remote prompt open");
        if choice == "open" {
            let session = parse_session_json(Path::new(&path)).expect("session json");
            self.apply_session(&session);
        }
    }

    fn apply_session(&mut self, session: &hikari_launch::SessionFile) {
        for tab in &session.tabs {
            if let Some(sub) = &tab.subtitles {
                if Path::new(sub).exists() {
                    self.tabs.push(TabState::titled(sub));
                } else {
                    let mut unresolved = TabState::untitled();
                    unresolved.unresolved_restore = true;
                    self.tabs.push(unresolved);
                    self.unresolved_restores += 1;
                }
            } else {
                self.tabs.push(TabState::untitled());
            }
        }
        if !self.tabs.is_empty() {
            self.current_tab = Some(session.current.min(self.tabs.len() - 1));
        }
    }

    fn open_single_subtitle(&mut self, path: &str, reuse_current: bool) -> bool {
        if !Path::new(path).exists() {
            return false;
        }
        let tab = TabState::titled(path);
        if reuse_current && let Some(idx) = self.current_tab {
            self.tabs[idx] = tab;
        } else {
            self.tabs.push(tab);
            self.current_tab = Some(self.tabs.len() - 1);
        }
        self.last_session_log.push(path.to_owned());
        true
    }
}

impl LaunchHost for FakeAppHost {
    fn quitting(&self) -> bool {
        self.quitting
    }

    fn quit_reviews(&self) -> i32 {
        self.quit_reviews
    }

    fn quit_approved(&self) -> bool {
        self.quit_approved
    }

    fn is_busy(&self) -> bool {
        self.close_review_active
            || self.modal_dialog_open
            || self.startup_restore_in_progress
            || self.quit_approved
    }

    fn target_untouched(&self) -> bool {
        let Some(idx) = self.current_tab else {
            return false;
        };
        let tab = &self.tabs[idx];
        tab.untitled
            && !tab.dirty
            && tab.history_size == 1
            && !tab.has_video
            && !tab.has_keyframes
            && !tab.unresolved_restore
    }

    fn activate_window(&mut self, activation_token: &str) {
        self.window_minimized = false;
        self.window_visible = true;
        self.activations.push(activation_token.to_owned());
    }

    fn log_refused_link(&mut self, sanitized_link: &str) {
        self.refused_links.push(sanitized_link.to_owned());
    }

    fn open_setting_link(&mut self, link: SettingLink) {
        self.opened_settings.push(link);
    }

    fn open_install_link(&mut self, plugin_id: &str) {
        if !self.settings.boolean("plugins.checkUpdates") {
            self.plugin_prompt = Some(PluginPrompt {
                title: "Install plugin".to_owned(),
                text: format!("“{plugin_id}” can’t be installed while plugin updates are off."),
                plugin_id: plugin_id.to_owned(),
                kind: "updates_off",
            });
            return;
        }
        self.marketplace_requests.push("/index.json".to_owned());
        self.marketplace_requests
            .push("/index.json.minisig".to_owned());
        let Some((name, version)) = self.marketplace_listings.get(plugin_id).cloned() else {
            self.plugin_prompt = Some(PluginPrompt {
                title: "Plugin not installed".to_owned(),
                text: format!("“{plugin_id}” isn’t in the marketplace for this HikariSub."),
                plugin_id: plugin_id.to_owned(),
                kind: "unlisted",
            });
            return;
        };
        if self.installed_plugins.get(plugin_id) == Some(&version) {
            self.plugin_manager_visible = true;
            self.chosen_listing_id = Some(plugin_id.to_owned());
            return;
        }
        self.marketplace_requests
            .push(format!("/p/{plugin_id}/{version}.hikariplugin"));
        self.plugin_prompt = Some(PluginPrompt {
            title: "Install plugin".to_owned(),
            text: format!("Install “{name}” {version}?"),
            plugin_id: plugin_id.to_owned(),
            kind: "install",
        });
    }

    fn show_folder_picker(&mut self) {
        self.folder_picker_shown = true;
    }

    fn open_folder(&mut self, path: &str, request: LaunchWindowRequest) {
        self.opened_folders.push((path.to_owned(), request));
    }

    fn open_new_window(&mut self) -> bool {
        true
    }

    fn open_subtitles(&mut self, path: &str, reuse_current: bool) -> bool {
        self.open_single_subtitle(path, reuse_current)
    }

    fn open_session_file(&mut self, path: &str) -> bool {
        let Some(session) = parse_session_json(Path::new(path)) else {
            return false;
        };
        if session_has_remote_paths(&session) {
            self.session_remote_prompt = Some(path.to_owned());
            return true;
        }
        self.apply_session(&session);
        true
    }

    fn open_video(&mut self, path: &str, reuse_current: bool) -> bool {
        if !reuse_current {
            self.add_page();
        }
        let idx = self.current_tab.expect("active tab");
        self.tabs[idx].has_video = true;
        let sibling_ass = Path::new(path).with_extension("ass");
        if sibling_ass.exists() {
            self.subtitles_from_video_prompt = true;
        }
        true
    }

    fn open_keyframes(&mut self, path: &str, reuse_current: bool) -> bool {
        if !Path::new(path).exists() {
            return false;
        }
        if !reuse_current {
            self.add_page();
        }
        let idx = self.current_tab.expect("active tab");
        self.tabs[idx].has_keyframes = true;
        true
    }

    fn open_multiple(&mut self, paths: &[String], reuse_first: bool) -> bool {
        let mut opened_any = false;
        let mut used_first = false;
        let seen_kinds: BTreeSet<&str> = BTreeSet::from(["ass", "ssa", "srt", "txt", "sub"]);
        for path in paths {
            let ext = Path::new(path)
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase)
                .unwrap_or_default();
            if seen_kinds.contains(ext.as_str()) {
                let reuse = reuse_first && !used_first;
                if self.open_single_subtitle(path, reuse) {
                    opened_any = true;
                    used_first = true;
                }
            }
        }
        opened_any
    }

    fn on_files_forwarded(&mut self) {
        self.startup_offer_visible = false;
        self.startup_bar_visible = false;
    }
}

fn take_files(router: &mut ForwardedLaunchRouter, host: &mut FakeAppHost, files: Vec<String>) {
    router.take(
        ForwardedRequest {
            files,
            ..ForwardedRequest::default()
        },
        host,
    );
}

fn flush(router: &mut ForwardedLaunchRouter, host: &mut FakeAppHost) {
    router.tick(GATHER_MS, host);
}

// parity: ForwardedLaunchesTests::aForwardedLinkOpensTheInstallQuestion
#[test]
fn a_forwarded_link_opens_the_install_question() {
    let dir = TempDir::new("install-q");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.native")],
    );
    flush(&mut router, &mut host);

    let prompt = host.plugin_prompt.clone().expect("install prompt");
    assert_eq!(prompt.title, "Install plugin");
    assert_eq!(prompt.text, "Install “Native Tools” 1.0.0?");
    host.answer_plugin_prompt("cancel");
    assert!(host.plugin_manager_visible);
    assert_eq!(
        host.chosen_listing_id.as_deref(),
        Some("com.example.native")
    );
    assert!(host.installed_plugins.is_empty());
    assert!(
        host.marketplace_requests
            .iter()
            .any(|r| r == "/p/com.example.native/1.0.0.hikariplugin")
    );
}

// parity: ForwardedLaunchesTests::aLinkOnAColdStartWaitsForTheWindow
#[test]
fn a_link_on_a_cold_start_waits_for_the_window() {
    let dir = TempDir::new("cold-link");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.native")],
    );
    assert!(router.pending());
    router.tick(GATHER_MS * 3, &mut host);
    assert!(host.plugin_prompt.is_none());

    router.set_window_ready(&mut host);
    flush(&mut router, &mut host);
    let prompt = host.plugin_prompt.clone().expect("install prompt");
    assert_eq!(prompt.text, "Install “Native Tools” 1.0.0?");
    host.answer_plugin_prompt("cancel");
    assert_eq!(
        host.chosen_listing_id.as_deref(),
        Some("com.example.native")
    );
}

// parity: ForwardedLaunchesTests::aLinkToTheNewestInstalledVersionOnlySelectsIt
#[test]
fn a_link_to_the_newest_installed_version_only_selects_it() {
    let dir = TempDir::new("newest-installed");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    host.installed_plugins
        .insert("com.example.hello".to_owned(), "1.1.0".to_owned());
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.hello")],
    );
    flush(&mut router, &mut host);

    assert!(host.plugin_manager_visible);
    assert_eq!(host.chosen_listing_id.as_deref(), Some("com.example.hello"));
    assert!(host.plugin_prompt.is_none());
    assert_eq!(host.marketplace_requests.len(), 2);
}

// parity: ForwardedLaunchesTests::aLinkToAnUnlistedPluginSaysSo
#[test]
fn a_link_to_an_unlisted_plugin_says_so() {
    let dir = TempDir::new("unlisted");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.missing")],
    );
    flush(&mut router, &mut host);

    let prompt = host.plugin_prompt.clone().expect("unlisted prompt");
    assert_eq!(prompt.title, "Plugin not installed");
    assert_eq!(
        prompt.text,
        "“com.example.missing” isn’t in the marketplace for this HikariSub."
    );
    host.answer_plugin_prompt("ok");
}

// parity: ForwardedLaunchesTests::aLinkWhilePluginUpdatesAreOffAsksToTurnThemOn
#[test]
fn a_link_while_plugin_updates_are_off_asks_to_turn_them_on() {
    let dir = TempDir::new("updates-off");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let _ = host
        .settings
        .set("plugins.checkUpdates", SettingValue::Bool(false));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.native")],
    );
    flush(&mut router, &mut host);
    let prompt = host.plugin_prompt.clone().expect("updates-off prompt");
    assert_eq!(prompt.title, "Install plugin");
    assert_eq!(
        prompt.text,
        "“com.example.native” can’t be installed while plugin updates are off."
    );
    host.answer_plugin_prompt("close");
    assert!(!host.plugin_manager_visible);
    assert!(host.marketplace_requests.is_empty());
    assert!(!host.settings.boolean("plugins.checkUpdates"));

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.native")],
    );
    flush(&mut router, &mut host);
    host.answer_plugin_prompt("turnOn");
    assert!(host.settings.boolean("plugins.checkUpdates"));
    let next_prompt = host.plugin_prompt.clone().expect("install prompt");
    assert_eq!(next_prompt.text, "Install “Native Tools” 1.0.0?");
    host.answer_plugin_prompt("cancel");
    assert_eq!(
        host.chosen_listing_id.as_deref(),
        Some("com.example.native")
    );
}

// parity: ForwardedLaunchesTests::refusedLinksAreOnlyLogged
#[test]
fn refused_links_are_only_logged() {
    let dir = TempDir::new("refused-links");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    let refused = vec![
        "hikarisub://plugin/uninstall?id=com.example.hello".to_owned(),
        "hikarisub://plugin/install?id=com.example.hello&url=https://evil.test/x".to_owned(),
        "hikarisub://plugin/install?id=com%2Eexample.hello".to_owned(),
        format!("{}{}", install_link("com.example.hello"), "a".repeat(5000)),
    ];
    take_files(&mut router, &mut host, refused);
    flush(&mut router, &mut host);

    assert_eq!(host.refused_links.len(), 4);
    assert!(host.refused_links[3].len() <= 200);
    assert!(host.plugin_prompt.is_none());
    assert!(!host.plugin_manager_visible);
    assert!(host.marketplace_requests.is_empty());
    assert!(!router.pending());
    assert!(host.titles().is_empty());
}

// parity: ForwardedLaunchesTests::onlyTheLastOfSeveralLinksCounts
#[test]
fn only_the_last_of_several_links_counts() {
    let dir = TempDir::new("last-link");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![install_link("com.example.missing")],
    );
    take_files(
        &mut router,
        &mut host,
        vec![
            install_link("com.example.native"),
            install_link("com.example.glossary"),
            install_link("com.example.native"),
        ],
    );
    flush(&mut router, &mut host);

    let prompt = host.plugin_prompt.clone().expect("install prompt");
    assert_eq!(prompt.text, "Install “Native Tools” 1.0.0?");
    host.answer_plugin_prompt("cancel");
    router.tick(GATHER_MS, &mut host);
    assert!(host.plugin_prompt.is_none());
}

// parity: ForwardedLaunchesTests::aFileUrlOpensTheFile
#[test]
fn a_file_url_opens_the_file() {
    let dir = TempDir::new("file-url");
    let path = write_ass(&dir.join("a b").join("字幕.ass"), "url");
    let url = file_url_from_path(Path::new(&path));
    assert!(url.contains("a%20b/%E5%AD%97%E5%B9%95.ass"));
    let files = launch_files(&[url], dir.path());
    assert_eq!(files, vec![path]);

    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);
    take_files(&mut router, &mut host, files.clone());
    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["字幕.ass".to_owned()]);

    let mut cold_host = FakeAppHost::new(&dir.join("settings-cold.toml"));
    let mut cold_router = ForwardedLaunchRouter::new();
    take_files(&mut cold_router, &mut cold_host, files);
    cold_router.set_window_ready(&mut cold_host);
    flush(&mut cold_router, &mut cold_host);
    assert_eq!(cold_host.titles(), vec!["字幕.ass".to_owned()]);
}

// parity: ForwardedLaunchesTests::theUntouchedEmptyTabTakesTheFile
#[test]
fn the_untouched_empty_tab_takes_the_file() {
    let dir = TempDir::new("empty-tab");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    assert!(host.titles().is_empty());
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("a.ass"), "a")],
    );
    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["a.ass".to_owned()]);

    host.add_page();
    assert_eq!(
        host.titles(),
        vec!["a.ass".to_owned(), "Untitled".to_owned()]
    );
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("b.ass"), "b")],
    );
    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["a.ass".to_owned(), "b.ass".to_owned()]);
    assert_eq!(host.current_tab, Some(1));
}

// parity: ForwardedLaunchesTests::aSessionFileLoadsAsASession
#[test]
fn a_session_file_loads_as_a_session() {
    let dir = TempDir::new("session-load");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    let s1 = write_ass(&dir.join("s1.ass"), "s1");
    let s2 = write_ass(&dir.join("s2.ass"), "s2");
    let session_path = dir.join("two.hksession");
    let payload = serde_json::json!({
        "tabs": [{ "subtitles": s1 }, { "subtitles": s2 }],
        "current": 0
    });
    fs::write(&session_path, payload.to_string()).expect("write session");
    let session_str = session_path.to_string_lossy().into_owned();

    take_files(&mut router, &mut host, vec![session_str.clone()]);
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec!["s1.ass".to_owned(), "s2.ass".to_owned()]
    );
    assert_eq!(host.current_tab, Some(0));

    let s3 = write_ass(&dir.join("s3.ass"), "s3");
    take_files(&mut router, &mut host, vec![s3, session_str]);
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec![
            "s1.ass".to_owned(),
            "s2.ass".to_owned(),
            "s3.ass".to_owned()
        ]
    );
}

// parity: ForwardedLaunchesTests::aSessionOnAnotherComputerAsksFirst
#[test]
fn a_session_on_another_computer_asks_first() {
    let dir = TempDir::new("session-remote");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    let session_path = dir.join("shared.hksession");
    let payload = serde_json::json!({
        "tabs": [{ "subtitles": r"\\nas\subs\x.ass" }],
        "current": 0
    });
    fs::write(&session_path, payload.to_string()).expect("write remote session");
    let session_str = session_path.to_string_lossy().into_owned();

    take_files(&mut router, &mut host, vec![session_str.clone()]);
    flush(&mut router, &mut host);
    assert!(host.session_remote_prompt.is_some());
    host.answer_session_prompt("cancel");
    assert!(host.titles().is_empty());

    take_files(&mut router, &mut host, vec![session_str]);
    flush(&mut router, &mut host);
    assert!(host.session_remote_prompt.is_some());
    host.answer_session_prompt("open");
    assert_eq!(host.titles(), vec!["Untitled".to_owned()]);
    assert_eq!(host.unresolved_restores, 1);
}

// parity: ForwardedLaunchesTests::aTabWithWorkKeepsIt
#[test]
fn a_tab_with_work_keeps_it() {
    let dir = TempDir::new("tab-work");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("a.ass"), "a")],
    );
    flush(&mut router, &mut host);
    host.edit_tab(0);
    host.add_page();
    host.edit_tab(1);

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("b.ass"), "b")],
    );
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec![
            "a.ass".to_owned(),
            "Untitled".to_owned(),
            "b.ass".to_owned()
        ]
    );
    assert_eq!(host.current_tab, Some(2));
    assert!(host.tabs[0].dirty && host.tabs[1].dirty);
    assert!(host.last_session_log.iter().any(|p| p.ends_with("b.ass")));
}

// parity: ForwardedLaunchesTests::startsInARowOpenTogether
#[test]
fn starts_in_a_row_open_together() {
    let dir = TempDir::new("row");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.add_page();
    host.edit_tab(0);
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("row/d.ass"), "d")],
    );
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("row/c.ass"), "c")],
    );
    flush(&mut router, &mut host);

    assert_eq!(
        host.titles(),
        vec![
            "Untitled".to_owned(),
            "c.ass".to_owned(),
            "d.ass".to_owned()
        ]
    );
    assert!(host.tabs[0].dirty);
}

// parity: ForwardedLaunchesTests::tabsWithSomethingOfTheirOwnKeepIt
#[test]
fn tabs_with_something_of_their_own_keep_it() {
    let dir = TempDir::new("own-tab");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    let mut unresolved = TabState::untitled();
    unresolved.unresolved_restore = true;
    host.tabs.push(unresolved);
    host.current_tab = Some(0);
    host.unresolved_restores = 1;

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("m/b.ass"), "b")],
    );
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec!["Untitled".to_owned(), "b.ass".to_owned()]
    );
    assert_eq!(host.unresolved_restores, 1);

    host.add_page();
    let idx = host.current_tab.unwrap();
    host.tabs[idx].has_keyframes = true;
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("m/c.ass"), "c")],
    );
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec![
            "Untitled".to_owned(),
            "b.ass".to_owned(),
            "Untitled".to_owned(),
            "c.ass".to_owned()
        ]
    );
}

// parity: ForwardedLaunchesTests::aVideoOpensInANewTab
#[test]
fn a_video_opens_in_a_new_tab() {
    let dir = TempDir::new("video-tab");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("a.ass"), "a")],
    );
    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["a.ass".to_owned()]);

    let video = dir.join("v/clip.mkv");
    fs::create_dir_all(video.parent().unwrap()).expect("mkdir");
    fs::write(&video, b"fake-mkv").expect("write video");
    write_ass(&dir.join("v/clip.ass"), "c");

    take_files(
        &mut router,
        &mut host,
        vec![video.to_string_lossy().into_owned()],
    );
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec!["a.ass".to_owned(), "Untitled".to_owned()]
    );
    assert_eq!(host.current_tab, Some(1));
    assert!(host.tabs[1].has_video);
    assert!(host.subtitles_from_video_prompt);
}

// parity: ForwardedLaunchesTests::aKeyframesFileOpensInANewTab
#[test]
fn a_keyframes_file_opens_in_a_new_tab() {
    let dir = TempDir::new("keyframes-tab");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("k/a.ass"), "a")],
    );
    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["a.ass".to_owned()]);

    let keyframes = dir.join("k/clip_keyframes.txt");
    fs::write(&keyframes, "# keyframe format v1\nfps 0\n0\n24\n").expect("write keyframes");
    take_files(
        &mut router,
        &mut host,
        vec![keyframes.to_string_lossy().into_owned()],
    );
    flush(&mut router, &mut host);

    assert_eq!(
        host.titles(),
        vec!["a.ass".to_owned(), "Untitled".to_owned()]
    );
    assert_eq!(host.current_tab, Some(1));
    assert!(!host.tabs[0].has_keyframes);
    assert!(host.tabs[1].has_keyframes);
}

// parity: ForwardedLaunchesTests::filesWaitForAReview
#[test]
fn files_wait_for_a_review() {
    let dir = TempDir::new("wait-review");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.add_page();
    host.edit_tab(0);
    host.begin_review(false);
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("e.ass"), "e")],
    );

    flush(&mut router, &mut host);
    router.tick(BUSY_RETRY_MS, &mut host);
    assert_eq!(host.titles(), vec!["Untitled".to_owned()]);
    assert!(router.pending());

    host.cancel_review(&mut router);
    router.tick(BUSY_RETRY_MS, &mut host);
    assert_eq!(
        host.titles(),
        vec!["Untitled".to_owned(), "e.ass".to_owned()]
    );
}

// parity: ForwardedLaunchesTests::filesWaitForAModalDialog
#[test]
fn files_wait_for_a_modal_dialog() {
    let dir = TempDir::new("wait-modal");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.add_page();
    host.edit_tab(0);
    host.modal_dialog_open = true;
    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("f.ass"), "f")],
    );

    flush(&mut router, &mut host);
    router.tick(BUSY_RETRY_MS, &mut host);
    assert_eq!(host.titles(), vec!["Untitled".to_owned()]);
    assert!(router.pending());

    host.modal_dialog_open = false;
    router.tick(BUSY_RETRY_MS, &mut host);
    assert_eq!(
        host.titles(),
        vec!["Untitled".to_owned(), "f.ass".to_owned()]
    );
}

// parity: ForwardedLaunchesTests::filesDoNotWaitForTheStartupOffer
#[test]
fn files_do_not_wait_for_the_startup_offer() {
    let dir = TempDir::new("startup-offer");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    host.startup_offer_visible = true;
    host.startup_bar_visible = true;
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("s/g.ass"), "g")],
    );
    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["g.ass".to_owned()]);
    assert!(!router.pending());
    assert!(!host.startup_bar_visible);
    assert!(!host.startup_offer_visible);
}

// parity: ForwardedLaunchesTests::forwardedFilesEndTheStartupBar
#[test]
fn forwarded_files_end_the_startup_bar() {
    let dir = TempDir::new("startup-bar");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let given = write_ass(&dir.join("b/given.ass"), "g");
    host.open_single_subtitle(&given, false);
    host.startup_bar_visible = true;

    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    take_files(
        &mut router,
        &mut host,
        vec![dir.join("b/missing.ass").to_string_lossy().into_owned()],
    );
    flush(&mut router, &mut host);
    assert!(!router.pending());
    assert!(host.startup_bar_visible);

    let broken = dir.join("b/broken.hksession");
    fs::write(&broken, "{ not json").expect("write broken session");
    take_files(
        &mut router,
        &mut host,
        vec![broken.to_string_lossy().into_owned()],
    );
    flush(&mut router, &mut host);
    assert!(!router.pending());
    assert!(host.startup_bar_visible);

    take_files(
        &mut router,
        &mut host,
        vec![write_ass(&dir.join("b/more.ass"), "m")],
    );
    flush(&mut router, &mut host);
    assert_eq!(
        host.titles(),
        vec!["given.ass".to_owned(), "more.ass".to_owned()]
    );
    assert!(!host.startup_bar_visible);
}

// parity: ForwardedLaunchesTests::filesOpenAfterTheStartupSession
#[test]
fn files_open_after_the_startup_session() {
    let dir = TempDir::new("after-session");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    host.startup_restore_in_progress = true;
    let last = write_ass(&dir.join("s/last.ass"), "l");
    let next = write_ass(&dir.join("s/h.ass"), "h");

    let mut router = ForwardedLaunchRouter::new();
    take_files(&mut router, &mut host, vec![next]);
    router.set_window_ready(&mut host);

    flush(&mut router, &mut host);
    assert!(host.titles().is_empty());
    assert!(router.pending());

    host.open_single_subtitle(&last, false);
    host.startup_restore_in_progress = false;
    router.tick(BUSY_RETRY_MS, &mut host);
    assert_eq!(
        host.titles(),
        vec!["last.ass".to_owned(), "h.ass".to_owned()]
    );
}

// parity: ForwardedLaunchesTests::filesTheQuitLeavesGoToTheNextStart
#[test]
fn files_the_quit_leaves_go_to_the_next_start() {
    let dir = TempDir::new("quit-leaves");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.add_page();
    host.edit_tab(0);
    host.begin_review(true);
    let late = write_ass(&dir.join("q/late.ass"), "q");
    take_files(&mut router, &mut host, vec![late.clone()]);

    flush(&mut router, &mut host);
    assert_eq!(host.titles(), vec!["Untitled".to_owned()]);
    assert!(router.pending());

    host.approve_quit();
    router.tick(GATHER_MS, &mut host);
    assert_eq!(host.titles(), vec!["Untitled".to_owned()]);
    assert_eq!(router.take_unopened(), vec![late]);
    assert!(!router.pending());
}

// parity: ForwardedLaunchesTests::aStartWithoutFilesDuringTheQuitOutlivesIt
#[test]
fn a_start_without_files_during_the_quit_outlives_it() {
    let dir = TempDir::new("quit-cancel-empty");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.add_page();
    host.edit_tab(0);
    router.take(
        ForwardedRequest {
            activation_token: "before".to_owned(),
            ..ForwardedRequest::default()
        },
        &mut host,
    );

    host.begin_review(true);
    router.take(
        ForwardedRequest {
            activation_token: "cancelled".to_owned(),
            ..ForwardedRequest::default()
        },
        &mut host,
    );
    assert!(!router.start_after_quit(&host));

    host.cancel_review(&mut router);
    assert_eq!(
        host.activations.last().map(String::as_str),
        Some("cancelled")
    );

    host.begin_review(true);
    host.approve_quit();
    assert!(!router.start_after_quit(&host));
    assert!(router.activation_token_after_quit(&host).is_empty());
    assert!(router.take_unopened().is_empty());
}

// parity: ForwardedLaunchesTests::aStartWithoutFilesBeforeTheQuitGoesAheadOutlivesIt
#[test]
fn a_start_without_files_before_the_quit_goes_ahead_outlives_it() {
    let dir = TempDir::new("quit-approve-empty");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.add_page();
    host.edit_tab(0);
    host.begin_review(true);
    router.take(
        ForwardedRequest {
            activation_token: "token".to_owned(),
            ..ForwardedRequest::default()
        },
        &mut host,
    );
    host.approve_quit();

    assert!(router.start_after_quit(&host));
    assert_eq!(router.activation_token_after_quit(&host), "token");
    assert!(router.take_unopened().is_empty());
}

// parity: ForwardedLaunchesTests::aForwardedOpenFolderShowsTheFolderPicker
#[test]
fn a_forwarded_open_folder_shows_the_folder_picker() {
    let dir = TempDir::new("open-folder");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    assert!(!host.folder_picker_shown);
    router.take(
        ForwardedRequest {
            pick_folder: true,
            ..ForwardedRequest::default()
        },
        &mut host,
    );
    flush(&mut router, &mut host);
    assert!(host.folder_picker_shown);
    assert!(!router.pending());
}

// parity: ForwardedLaunchesTests::openFolderOnAColdStartWaitsForTheWindow
#[test]
fn open_folder_on_a_cold_start_waits_for_the_window() {
    let dir = TempDir::new("cold-open-folder");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();

    router.take(
        ForwardedRequest {
            pick_folder: true,
            ..ForwardedRequest::default()
        },
        &mut host,
    );
    router.tick(GATHER_MS * 2, &mut host);
    assert!(!host.folder_picker_shown);

    router.set_window_ready(&mut host);
    flush(&mut router, &mut host);
    assert!(host.folder_picker_shown);
}

// parity: ForwardedLaunchesTests::theWindowComesForward
#[test]
fn the_window_comes_forward() {
    let dir = TempDir::new("window-forward");
    let mut host = FakeAppHost::new(&dir.join("settings.toml"));
    let mut router = ForwardedLaunchRouter::new();
    router.set_window_ready(&mut host);

    host.window_minimized = true;
    take_files(&mut router, &mut host, Vec::new());
    assert!(!host.window_minimized);
    assert!(host.window_visible);
    assert!(!router.pending());
    assert!(host.titles().is_empty());

    host.window_maximized = true;
    host.window_minimized = true;
    take_files(&mut router, &mut host, Vec::new());
    assert!(!host.window_minimized);
    assert!(host.window_maximized);
}
