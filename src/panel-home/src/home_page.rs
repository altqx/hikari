use std::cmp::Ordering;
use std::fs;
use std::path::{Path, PathBuf};

use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{MemoryStorage, SettingValue, Settings, ids};
use hikari_theme::{BuiltinTheme, Colour, ThemePicks, builtin_resolved};
use hikari_updates::{compare_semver, parse_semver};

/// Maximum number of highlight items rendered from a single What's New release file.
pub const WHATS_NEW_MAX_ITEMS: usize = 4;

/// One feature highlight entry in a What's New card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WhatsNewItem {
    pub icon: String,
    pub name: String,
    pub text: String,
}

/// Callback translating What's New strings when the active UI language changes.
pub type WhatsNewTranslator = Box<dyn Fn(&str) -> Option<String>>;

/// Loads version-matched What's New content from `assets/whats-new` (or a custom directory)
/// and translates strings through a live translator callback.
pub struct WhatsNewContent {
    folder: PathBuf,
    version: String,
    caption_raw: String,
    credit: String,
    picture: Option<PathBuf>,
    items_raw: Vec<WhatsNewItem>,
    translator: Option<WhatsNewTranslator>,
    change_count: usize,
}

impl WhatsNewContent {
    pub fn bundled_dir() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../assets/whats-new")
    }

    pub fn new() -> Self {
        Self {
            folder: Self::bundled_dir(),
            version: String::new(),
            caption_raw: String::new(),
            credit: String::new(),
            picture: None,
            items_raw: Vec::new(),
            translator: None,
            change_count: 0,
        }
    }

    pub fn set_folder(&mut self, folder: impl Into<PathBuf>) {
        self.folder = folder.into();
        self.reload();
    }

    pub fn set_version(&mut self, version: impl Into<String>) {
        self.version = version.into();
        self.reload();
    }

    pub fn set_translator(&mut self, translator: Option<WhatsNewTranslator>) {
        self.translator = translator;
        self.change_count += 1;
    }

    pub fn change_count(&self) -> usize {
        self.change_count
    }

    pub fn caption(&self) -> String {
        self.translate(&self.caption_raw)
    }

    pub fn credit(&self) -> &str {
        &self.credit
    }

    pub fn picture(&self) -> Option<&Path> {
        self.picture.as_deref()
    }

    pub fn items(&self) -> Vec<WhatsNewItem> {
        self.items_raw
            .iter()
            .map(|item| WhatsNewItem {
                icon: item.icon.clone(),
                name: self.translate(&item.name),
                text: self.translate(&item.text),
            })
            .collect()
    }

    /// Selects the `.toml` file matching `version`, or the newest older versioned file.
    pub fn file_for(folder: &Path, version: &str) -> Option<PathBuf> {
        let target = parse_semver(version)?;
        let entries = fs::read_dir(folder).ok()?;
        let mut best: Option<(hikari_updates::SemVer, PathBuf)> = None;
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("toml") {
                continue;
            }
            let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            let Some(ver) = parse_semver(stem) else {
                continue;
            };
            if compare_semver(&ver, &target) == Ordering::Greater {
                continue;
            }
            let better = match &best {
                None => true,
                Some((cur, _)) => compare_semver(&ver, cur) == Ordering::Greater,
            };
            if better {
                best = Some((ver, path));
            }
        }
        best.map(|(_, p)| p)
    }

    /// Collects all translatable caption, item name, and item text strings across every `.toml` in `folder`.
    pub fn source_texts(folder: &Path) -> Vec<String> {
        let Ok(entries) = fs::read_dir(folder) else {
            return Vec::new();
        };
        let mut files: Vec<PathBuf> = entries
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().and_then(|e| e.to_str()) == Some("toml"))
            .collect();
        files.sort();
        let mut out = Vec::new();
        for file in files {
            if let Some(parsed) = parse_whats_new_toml(&file) {
                if !parsed.caption.is_empty() {
                    out.push(parsed.caption);
                }
                for item in parsed.items {
                    if !item.name.is_empty() {
                        out.push(item.name);
                    }
                    if !item.text.is_empty() {
                        out.push(item.text);
                    }
                }
            }
        }
        out
    }

    /// Returns source strings from `folder` that are not present in `ftl_text`.
    pub fn untranslated_texts(folder: &Path, ftl_text: &str) -> Vec<String> {
        Self::source_texts(folder)
            .into_iter()
            .filter(|text| !ftl_text.contains(text.as_str()))
            .collect()
    }

    fn translate(&self, source: &str) -> String {
        if source.is_empty() {
            return String::new();
        }
        if let Some(ref tr) = self.translator
            && let Some(translated) = tr(source)
        {
            return translated;
        }
        source.to_owned()
    }

    fn reload(&mut self) {
        self.caption_raw.clear();
        self.credit.clear();
        self.picture = None;
        self.items_raw.clear();
        if let Some(file) = Self::file_for(&self.folder, &self.version)
            && let Some(parsed) = parse_whats_new_toml(&file)
        {
            self.caption_raw = parsed.caption;
            self.credit = parsed.credit;
            if !parsed.picture.is_empty() {
                self.picture = Some(self.folder.join(parsed.picture));
            }
            self.items_raw = parsed.items.into_iter().take(WHATS_NEW_MAX_ITEMS).collect();
        }
        self.change_count += 1;
    }
}

impl Default for WhatsNewContent {
    fn default() -> Self {
        Self::new()
    }
}

struct ParsedWhatsNewFile {
    caption: String,
    picture: String,
    credit: String,
    items: Vec<WhatsNewItem>,
}

fn parse_whats_new_toml(path: &Path) -> Option<ParsedWhatsNewFile> {
    let text = fs::read_to_string(path).ok()?;
    let value: toml::Table = text.parse().ok()?;
    let caption = value
        .get("caption")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let picture = value
        .get("picture")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let credit = value
        .get("credit")
        .and_then(toml::Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let mut items = Vec::new();
    if let Some(arr) = value.get("item").and_then(toml::Value::as_array) {
        for entry in arr {
            if let Some(tbl) = entry.as_table() {
                items.push(WhatsNewItem {
                    icon: tbl
                        .get("icon")
                        .and_then(toml::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    name: tbl
                        .get("name")
                        .and_then(toml::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                    text: tbl
                        .get("text")
                        .and_then(toml::Value::as_str)
                        .unwrap_or_default()
                        .to_owned(),
                });
            }
        }
    }
    Some(ParsedWhatsNewFile {
        caption,
        picture,
        credit,
        items,
    })
}

/// Parses JPEG width and height directly from SOF markers without external image decoding.
pub fn jpeg_dimensions(bytes: &[u8]) -> Option<(u16, u16)> {
    if bytes.len() < 4 || bytes[0] != 0xFF || bytes[1] != 0xD8 {
        return None;
    }
    let mut i = 2usize;
    while i + 3 < bytes.len() {
        if bytes[i] != 0xFF {
            return None;
        }
        while i < bytes.len() && bytes[i] == 0xFF {
            i += 1;
        }
        if i >= bytes.len() {
            break;
        }
        let marker = bytes[i];
        i += 1;
        if matches!(marker, 0xD8 | 0xD9 | 0x01) || (0xD0..=0xD7).contains(&marker) {
            continue;
        }
        if i + 2 > bytes.len() {
            break;
        }
        let len = u16::from_be_bytes([bytes[i], bytes[i + 1]]) as usize;
        if len < 2 || i + len > bytes.len() {
            break;
        }
        let is_sof = matches!(
            marker,
            0xC0 | 0xC1
                | 0xC2
                | 0xC3
                | 0xC5
                | 0xC6
                | 0xC7
                | 0xC9
                | 0xCA
                | 0xCB
                | 0xCD
                | 0xCE
                | 0xCF
        );
        if is_sof && len >= 7 {
            let height = u16::from_be_bytes([bytes[i + 3], bytes[i + 4]]);
            let width = u16::from_be_bytes([bytes[i + 5], bytes[i + 6]]);
            return Some((width, height));
        }
        i += len;
    }
    None
}

/// Rectangle in Home page logical pixels.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct HomeRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl HomeRect {
    pub fn left(self) -> f32 {
        self.x
    }
    pub fn top(self) -> f32 {
        self.y
    }
    pub fn right(self) -> f32 {
        self.x + self.width
    }
    pub fn bottom(self) -> f32 {
        self.y + self.height
    }
    pub fn contains(self, other: HomeRect) -> bool {
        other.left() >= self.left()
            && other.top() >= self.top()
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }
}

/// Layout check for a scrolling card verifying text width stability and scrollbar placement.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ScrollingCardLayout {
    pub card_width: f32,
    pub card_height: f32,
    pub padding: f32,
    pub words_width: f32,
    pub scrolls: bool,
    pub scrollbar_visible: bool,
    pub scrollbar_rect: HomeRect,
    pub text_right: f32,
}

impl ScrollingCardLayout {
    pub fn compute(card_width: f32, card_height: f32, padding: f32, content_height: f32) -> Self {
        let words_width = (card_width - 2.0 * padding).max(0.0);
        let inner_height = (card_height - 2.0 * padding).max(0.0);
        let scrolls = content_height > inner_height;
        let bar_width = (padding - 4.0).clamp(4.0, 8.0);
        let text_right = padding + words_width;
        let bar_x = (card_width - bar_width - 2.0).max(text_right);
        Self {
            card_width,
            card_height,
            padding,
            words_width,
            scrolls,
            scrollbar_visible: scrolls,
            scrollbar_rect: HomeRect {
                x: bar_x,
                y: padding,
                width: bar_width,
                height: inner_height,
            },
            text_right,
        }
    }
}

/// Startup recovery/session offer fed into the Home Continue card.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct StartupOfferSnapshot {
    pub kind: String,
    pub restorable: bool,
    pub names: Vec<String>,
    pub autosave_count: usize,
}

/// Resolved Continue card mode and copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContinueState {
    pub visible: bool,
    pub shows: String,
    pub title: String,
    pub line: String,
    pub accessible_name: String,
    pub border_colour: Colour,
    pub show_restore: bool,
    pub restore_label: String,
    pub show_always: bool,
    pub show_autosaves: bool,
    pub show_dismiss: bool,
    pub show_reopen_tabs: bool,
    pub reopen_tabs_label: String,
    pub show_last_session: bool,
}

/// One installed plugin entry displayed by the Home Plugins card.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomePluginEntry {
    pub id: String,
    pub name: String,
    pub enabled: bool,
    pub pending_permissions_version: Option<String>,
}

/// Computed Home Plugins card presentation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomePluginsCardState {
    pub line: String,
    pub show_marketplace: bool,
    pub show_manage: bool,
    pub show_updates_badge: bool,
    pub updates_badge_text: String,
    pub show_update_all: bool,
    pub show_review: bool,
    pub review_plugin_id: Option<String>,
}

/// One recent file or recent project row on the Home page.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeRecentEntry {
    pub name: String,
    pub path: String,
}

/// Active tab of the Home Recent list.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum HomeRecentTab {
    #[default]
    Files,
    Projects,
}

/// Focusable element identifiers matching the Home page keyboard tab order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeFocusTarget {
    HomeQuickOpen,
    HomeNew,
    HomeOpen,
    HomeOpenFolder,
    HomeOpenVideo,
    HomeMore,
    HomeContinueRestore,
    HomeFilter,
    HomeRecentRow0,
    HomeRecentList,
    WhatsNewClose,
}

/// Keyboard input routed to `HomePageState`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HomeKey {
    Tab,
    Left,
    Right,
    CtrlF,
    Escape,
    Return,
    Char(char),
}

/// Alias kept for public API parity.
pub type HomeTabKey = HomeKey;

/// Computed Quiet-token layout for the Home surface at a given viewport size.
#[derive(Debug, Clone, PartialEq)]
pub struct HomePageLayout {
    pub viewport: HomeRect,
    pub one_column: bool,
    pub radius: u32,
    pub quick_open: HomeRect,
    pub filter: HomeRect,
    pub home_new: HomeRect,
    pub home_open: HomeRect,
    pub home_open_folder: HomeRect,
    pub home_open_video: HomeRect,
    pub home_more: HomeRect,
    pub home_continue: HomeRect,
    pub continue_dismiss: HomeRect,
    pub continue_autosaves: HomeRect,
    pub continue_restore: HomeRect,
    pub home_recent_list: HomeRect,
    pub recent_row_height: f32,
    pub home_whats_new: HomeRect,
    pub whats_new_scrolls: bool,
    pub whats_new_picture_visible: bool,
    pub whats_new_visible_items: usize,
    pub whats_new_item_rects: Vec<HomeRect>,
    pub whats_new_all_rect: HomeRect,
    pub whats_new_heading_semibold: bool,
    pub home_plugins: HomeRect,
}

/// Complete L3 state model for the GPUI Home surface (`HomePageTests` 18 rows).
pub struct HomePageState {
    settings: Settings<MemoryStorage>,
    i18n: I18n,
    theme: BuiltinTheme,
    version: String,
    whats_new: WhatsNewContent,
    session_files: Vec<String>,
    project_name: String,
    project_tabs: Vec<String>,
    offer: StartupOfferSnapshot,
    plugins: Vec<HomePluginEntry>,
    marketplace_updates: usize,
    update_all_calls: usize,
    recent_files: Vec<HomeRecentEntry>,
    recent_projects: Vec<HomeRecentEntry>,
    recent_tab: HomeRecentTab,
    filter_text: String,
    quick_open_keys: String,
    open_folder_keys: String,
    more_menu_open: bool,
    focus: HomeFocusTarget,
    quick_open_requests: Vec<String>,
    all_news_requests: usize,
    plugins_requests: Vec<(String, String)>,
    setting_requests: Vec<String>,
    ai_turn_on_requests: usize,
    command_requests: Vec<String>,
}

impl HomePageState {
    pub fn new(i18n: I18n) -> Self {
        let mut whats_new = WhatsNewContent::new();
        whats_new.set_version("0.1.0-beta.6");
        Self {
            settings: Settings::new(MemoryStorage::default()),
            i18n,
            theme: BuiltinTheme::Light,
            version: "0.1.0-beta.6".to_owned(),
            whats_new,
            session_files: Vec::new(),
            project_name: String::new(),
            project_tabs: Vec::new(),
            offer: StartupOfferSnapshot::default(),
            plugins: Vec::new(),
            marketplace_updates: 0,
            update_all_calls: 0,
            recent_files: Vec::new(),
            recent_projects: Vec::new(),
            recent_tab: HomeRecentTab::Files,
            filter_text: String::new(),
            quick_open_keys: "Ctrl-P".to_owned(),
            open_folder_keys: "Ctrl-Shift-O".to_owned(),
            more_menu_open: false,
            focus: HomeFocusTarget::HomeQuickOpen,
            quick_open_requests: Vec::new(),
            all_news_requests: 0,
            plugins_requests: Vec::new(),
            setting_requests: Vec::new(),
            ai_turn_on_requests: 0,
            command_requests: Vec::new(),
        }
    }

    pub fn settings(&self) -> &Settings<MemoryStorage> {
        &self.settings
    }

    pub fn set_setting(&mut self, id: &str, value: impl Into<SettingValue>) -> bool {
        self.settings.set(id, value.into()).is_ok()
    }

    pub fn set_version(&mut self, version: impl Into<String>) {
        self.version = version.into();
        self.whats_new.set_version(self.version.clone());
    }

    pub fn set_session_files(&mut self, files: Vec<String>) {
        self.session_files = files;
    }

    pub fn set_project(&mut self, name: impl Into<String>, tabs: Vec<String>) {
        self.project_name = name.into();
        self.project_tabs = tabs;
    }

    pub fn set_offer(&mut self, offer: StartupOfferSnapshot) {
        self.offer = offer;
    }

    pub fn set_plugins(&mut self, plugins: Vec<HomePluginEntry>) {
        self.plugins = plugins;
    }

    pub fn set_marketplace_updates(&mut self, count: usize) {
        self.marketplace_updates = count;
    }

    pub fn set_recent_files(&mut self, rows: Vec<HomeRecentEntry>) {
        self.recent_files = rows;
    }

    pub fn set_recent_projects(&mut self, rows: Vec<HomeRecentEntry>) {
        self.recent_projects = rows;
        if self.recent_projects.is_empty() {
            self.recent_tab = HomeRecentTab::Files;
        }
    }

    pub fn set_shortcut_labels(&mut self, quick_open: &str, open_folder: &str) {
        self.quick_open_keys = quick_open.to_owned();
        self.open_folder_keys = open_folder.to_owned();
    }

    pub fn quick_open_keys(&self) -> &str {
        &self.quick_open_keys
    }

    pub fn open_folder_keys(&self) -> &str {
        &self.open_folder_keys
    }

    pub fn home_new_border_colour(&self) -> Colour {
        builtin_resolved(self.theme, &ThemePicks::default())
            .roles
            .accent()
    }

    pub fn continue_state(&self) -> ContinueState {
        let roles = builtin_resolved(self.theme, &ThemePicks::default()).roles;
        let neutral_border = roles.line();
        if self.offer.kind == "crash" && self.offer.restorable {
            let title = self
                .i18n
                .get("session-hikarisub-did-not-close-properly-fb8c89fd")
                .into_owned();
            let docs_line = self.format_doc_summary(&self.offer.names);
            let autosave_note = if self.offer.autosave_count > 0 {
                let mut args = FluentArgs::new();
                args.set("count", self.offer.autosave_count as i64);
                let suffix = self
                    .i18n
                    .format("session-unsaved-work-in-documents-was", &args);
                format!("{docs_line} {suffix}")
            } else {
                docs_line
            };
            let mut acc_args = FluentArgs::new();
            acc_args.set("arg1", title.as_str());
            let accessible_name = self.i18n.format("home-continue", &acc_args);
            return ContinueState {
                visible: true,
                shows: "crash".to_owned(),
                title,
                line: autosave_note,
                accessible_name,
                border_colour: roles.warning(),
                show_restore: true,
                restore_label: self.i18n.get("home-restore-session").into_owned(),
                show_always: false,
                show_autosaves: self.offer.autosave_count > 0,
                show_dismiss: true,
                show_reopen_tabs: false,
                reopen_tabs_label: String::new(),
                show_last_session: false,
            };
        }
        if self.offer.kind == "ask" && self.offer.restorable {
            let title = self
                .i18n
                .get("session-restore-the-last-session")
                .into_owned();
            let line = self.format_doc_summary(&self.offer.names);
            let mut acc_args = FluentArgs::new();
            acc_args.set("arg1", title.as_str());
            let accessible_name = self.i18n.format("home-continue", &acc_args);
            return ContinueState {
                visible: true,
                shows: "ask".to_owned(),
                title,
                line,
                accessible_name,
                border_colour: neutral_border,
                show_restore: true,
                restore_label: self.i18n.get("home-restore").into_owned(),
                show_always: true,
                show_autosaves: false,
                show_dismiss: false,
                show_reopen_tabs: false,
                reopen_tabs_label: String::new(),
                show_last_session: false,
            };
        }
        if !self.project_name.is_empty() && !self.project_tabs.is_empty() {
            let title = self.project_name.clone();
            let joined = self.project_tabs.join(", ");
            let mut line_args = FluentArgs::new();
            line_args.set("arg1", joined.as_str());
            let mut reopen_args = FluentArgs::new();
            reopen_args.set("arg1", self.project_tabs.len() as i64);
            let mut acc_args = FluentArgs::new();
            acc_args.set("arg1", title.as_str());
            let accessible_name = self.i18n.format("home-continue", &acc_args);
            return ContinueState {
                visible: true,
                shows: "project".to_owned(),
                title,
                line: self.i18n.format("home-last-tabs", &line_args),
                accessible_name,
                border_colour: neutral_border,
                show_restore: false,
                restore_label: String::new(),
                show_always: false,
                show_autosaves: false,
                show_dismiss: false,
                show_reopen_tabs: true,
                reopen_tabs_label: self.i18n.format("home-reopen-last-tabs", &reopen_args),
                show_last_session: !self.session_files.is_empty(),
            };
        }
        if !self.session_files.is_empty() {
            let title = self
                .i18n
                .get("home-continue-where-you-left-off")
                .into_owned();
            let line = self.format_doc_summary(&self.session_files);
            let mut acc_args = FluentArgs::new();
            acc_args.set("arg1", title.as_str());
            let accessible_name = self.i18n.format("home-continue", &acc_args);
            return ContinueState {
                visible: true,
                shows: "session".to_owned(),
                title,
                line,
                accessible_name,
                border_colour: neutral_border,
                show_restore: true,
                restore_label: self.i18n.get("home-restore").into_owned(),
                show_always: false,
                show_autosaves: false,
                show_dismiss: false,
                show_reopen_tabs: false,
                reopen_tabs_label: String::new(),
                show_last_session: false,
            };
        }
        ContinueState {
            visible: false,
            shows: String::new(),
            title: String::new(),
            line: String::new(),
            accessible_name: String::new(),
            border_colour: neutral_border,
            show_restore: false,
            restore_label: String::new(),
            show_always: false,
            show_autosaves: false,
            show_dismiss: false,
            show_reopen_tabs: false,
            reopen_tabs_label: String::new(),
            show_last_session: false,
        }
    }

    pub fn dismiss_continue_offer(&mut self) {
        self.offer.kind.clear();
        self.offer.restorable = false;
    }

    pub fn whats_new_visible(&self) -> bool {
        let closed = self.settings.text(ids::HOME_WHATS_NEW_CLOSED);
        closed != self.version && !self.whats_new.items().is_empty()
    }

    pub fn whats_new_heading(&self) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", self.version.as_str());
        self.i18n.format("home-new-in", &args)
    }

    pub fn whats_new_shown_items(&self, viewport_width: f32) -> Vec<WhatsNewItem> {
        let items = self.whats_new.items();
        let limit = if viewport_width < 1000.0 {
            3
        } else if self.continue_state().visible {
            2
        } else {
            WHATS_NEW_MAX_ITEMS
        };
        items.into_iter().take(limit).collect()
    }

    pub fn click_whats_new_all(&mut self) {
        self.all_news_requests += 1;
    }

    pub fn all_news_requests(&self) -> usize {
        self.all_news_requests
    }

    pub fn click_whats_new_close(&mut self) {
        let _ = self.settings.set(
            ids::HOME_WHATS_NEW_CLOSED,
            SettingValue::Text(self.version.clone()),
        );
    }

    pub fn plugins_card(&self) -> HomePluginsCardState {
        let check_updates = self.settings.boolean(ids::PLUGINS_CHECK_UPDATES);
        let enabled: Vec<&HomePluginEntry> = self.plugins.iter().filter(|p| p.enabled).collect();
        let waiting_perm: Vec<&HomePluginEntry> = self
            .plugins
            .iter()
            .filter(|p| p.pending_permissions_version.is_some())
            .collect();

        if self.plugins.is_empty() {
            let mut line = self
                .i18n
                .get("home-official-plugins-add-formats-presets")
                .into_owned();
            if !check_updates {
                line.push(' ');
                line.push_str(&self.i18n.get("home-update-checks-are-off"));
            }
            return HomePluginsCardState {
                line,
                show_marketplace: true,
                show_manage: false,
                show_updates_badge: false,
                updates_badge_text: String::new(),
                show_update_all: false,
                show_review: false,
                review_plugin_id: None,
            };
        }

        let mut on_args = FluentArgs::new();
        on_args.set("count", enabled.len() as i64);
        let on_part = self.i18n.format("home-on", &on_args);
        let preview_names: Vec<&str> = enabled.iter().take(3).map(|p| p.name.as_str()).collect();
        let ellipsis = if enabled.len() > 3 { "…" } else { "" };
        let mut line = format!("{on_part} · {}{ellipsis}", preview_names.join(", "));
        if !waiting_perm.is_empty() {
            let mut perm_args = FluentArgs::new();
            perm_args.set("count", waiting_perm.len() as i64);
            let perm_text = self.i18n.format("home-update-s-ask-s-for", &perm_args);
            line.push(' ');
            line.push_str(&perm_text);
        }
        if !check_updates {
            line.push(' ');
            line.push_str(&self.i18n.get("home-update-checks-are-off"));
        }

        let show_updates_badge = check_updates && self.marketplace_updates > 0;
        let updates_badge_text = if show_updates_badge {
            let mut upd_args = FluentArgs::new();
            upd_args.set("count", self.marketplace_updates as i64);
            self.i18n.format("home-updates", &upd_args)
        } else {
            String::new()
        };
        let show_review = !waiting_perm.is_empty();
        let show_update_all = show_updates_badge && !show_review;
        let show_manage = !show_review && !show_update_all;
        HomePluginsCardState {
            line,
            show_marketplace: false,
            show_manage,
            show_updates_badge,
            updates_badge_text,
            show_update_all,
            show_review,
            review_plugin_id: waiting_perm.first().map(|p| p.id.clone()),
        }
    }

    pub fn click_plugins_update_all(&mut self) {
        self.update_all_calls += 1;
    }

    pub fn update_all_calls(&self) -> usize {
        self.update_all_calls
    }

    pub fn click_plugins_review(&mut self) {
        if let Some(id) = self.plugins_card().review_plugin_id {
            self.plugins_requests.push(("installed".to_owned(), id));
        }
    }

    pub fn plugins_requests(&self) -> &[(String, String)] {
        &self.plugins_requests
    }

    pub fn activate_plugins_line_link(&mut self, target: &str) {
        if target == "settings" {
            self.setting_requests
                .push(ids::PLUGINS_CHECK_UPDATES.to_owned());
        }
    }

    pub fn ai_card_visible(&self) -> bool {
        self.settings.boolean(ids::AI_OFF) && !self.settings.boolean(ids::HOME_AI_CARD_CLOSED)
    }

    pub fn click_ai_turn_on(&mut self) {
        self.ai_turn_on_requests += 1;
    }

    pub fn ai_turn_on_requests(&self) -> usize {
        self.ai_turn_on_requests
    }

    pub fn click_ai_close(&mut self) {
        let _ = self
            .settings
            .set(ids::HOME_AI_CARD_CLOSED, SettingValue::Bool(true));
    }

    pub fn recent_tab_visible(&self) -> bool {
        !self.recent_projects.is_empty()
    }

    pub fn select_recent_tab(&mut self, index: usize) {
        if index == 1 && !self.recent_projects.is_empty() {
            self.recent_tab = HomeRecentTab::Projects;
            let _ = self.settings.set(
                ids::HOME_RECENT_TAB,
                SettingValue::Text("projects".to_owned()),
            );
        } else {
            self.recent_tab = HomeRecentTab::Files;
            let _ = self
                .settings
                .set(ids::HOME_RECENT_TAB, SettingValue::Text("files".to_owned()));
        }
    }

    pub fn recent_list_accessible_name(&self) -> String {
        match self.recent_tab {
            HomeRecentTab::Files => self.i18n.get("home-recent-files").into_owned(),
            HomeRecentTab::Projects => self.i18n.get("home-recent-projects").into_owned(),
        }
    }

    pub fn filtered_recent_rows(&self) -> Vec<&HomeRecentEntry> {
        let source = match self.recent_tab {
            HomeRecentTab::Files => &self.recent_files,
            HomeRecentTab::Projects => &self.recent_projects,
        };
        if self.filter_text.is_empty() {
            return source.iter().collect();
        }
        let needle = self.filter_text.to_lowercase();
        source
            .iter()
            .filter(|r| {
                r.name.to_lowercase().contains(&needle) || r.path.to_lowercase().contains(&needle)
            })
            .collect()
    }

    pub fn recent_empty_state_visible(&self) -> bool {
        let source = match self.recent_tab {
            HomeRecentTab::Files => &self.recent_files,
            HomeRecentTab::Projects => &self.recent_projects,
        };
        source.is_empty()
    }

    pub fn recent_box_border_width(&self) -> f32 {
        if self.recent_empty_state_visible() {
            0.0
        } else {
            1.0
        }
    }

    pub fn filter_visible(&self) -> bool {
        !self.recent_empty_state_visible()
    }

    pub fn set_filter_text(&mut self, text: impl Into<String>) {
        self.filter_text = text.into();
    }

    pub fn filter_text(&self) -> &str {
        &self.filter_text
    }

    pub fn no_match_visible(&self) -> bool {
        !self.recent_empty_state_visible()
            && !self.filter_text.is_empty()
            && self.filtered_recent_rows().is_empty()
    }

    pub fn no_match_text(&self) -> String {
        let mut args = FluentArgs::new();
        args.set("arg1", self.filter_text.as_str());
        self.i18n.format("home-nothing-matches", &args)
    }

    pub fn click_empty_import_text(&mut self) {
        self.command_requests.push("GLOBAL_IMPORT_TEXT".to_owned());
    }

    pub fn click_empty_import_settings(&mut self) {
        self.command_requests
            .push("GLOBAL_IMPORT_LEGACY_SETTINGS".to_owned());
    }

    pub fn command_requests(&self) -> &[String] {
        &self.command_requests
    }

    pub fn take_focus(&mut self) {
        self.focus = HomeFocusTarget::HomeNew;
    }

    pub fn set_focus(&mut self, target: HomeFocusTarget) {
        self.focus = target;
    }

    pub fn active_focus(&self) -> HomeFocusTarget {
        self.focus
    }

    pub fn handle_key(&mut self, key: HomeKey) {
        match key {
            HomeKey::Char(ch) => match self.focus {
                HomeFocusTarget::HomeQuickOpen => {
                    self.quick_open_requests.push(ch.to_string());
                }
                HomeFocusTarget::HomeFilter => {
                    self.filter_text.push(ch);
                }
                _ => {}
            },
            HomeKey::Return => {
                if self.focus == HomeFocusTarget::HomeQuickOpen {
                    self.quick_open_requests.push(String::new());
                }
            }
            HomeKey::Tab => {
                let order = self.tab_order();
                if let Some(pos) = order.iter().position(|&t| t == self.focus) {
                    self.focus = order[(pos + 1) % order.len()];
                } else if let Some(&first) = order.first() {
                    self.focus = first;
                }
            }
            HomeKey::Right => {
                self.focus = match self.focus {
                    HomeFocusTarget::HomeNew => HomeFocusTarget::HomeOpen,
                    HomeFocusTarget::HomeOpen => HomeFocusTarget::HomeOpenFolder,
                    HomeFocusTarget::HomeOpenFolder => HomeFocusTarget::HomeOpenVideo,
                    HomeFocusTarget::HomeOpenVideo => HomeFocusTarget::HomeMore,
                    other => other,
                };
            }
            HomeKey::Left => {
                self.focus = match self.focus {
                    HomeFocusTarget::HomeMore => HomeFocusTarget::HomeOpenVideo,
                    HomeFocusTarget::HomeOpenVideo => HomeFocusTarget::HomeOpenFolder,
                    HomeFocusTarget::HomeOpenFolder => HomeFocusTarget::HomeOpen,
                    HomeFocusTarget::HomeOpen => HomeFocusTarget::HomeNew,
                    other => other,
                };
            }
            HomeKey::CtrlF => {
                if self.filter_visible() {
                    self.focus = HomeFocusTarget::HomeFilter;
                }
            }
            HomeKey::Escape => {
                if self.focus == HomeFocusTarget::HomeFilter {
                    if !self.filter_text.is_empty() {
                        self.filter_text.clear();
                    } else {
                        self.focus = HomeFocusTarget::HomeRecentList;
                    }
                }
            }
        }
    }

    pub fn quick_open_requests(&self) -> &[String] {
        &self.quick_open_requests
    }

    pub fn open_more_menu(&mut self) {
        self.more_menu_open = true;
    }

    pub fn more_menu_open(&self) -> bool {
        self.more_menu_open
    }

    pub fn more_catalogue_text(&self) -> String {
        let catalog = self.settings.text(ids::NEW_STYLE_CATALOG);
        if catalog.is_empty() {
            self.i18n
                .get("home-new-files-use-no-catalogue")
                .into_owned()
        } else {
            let mut args = FluentArgs::new();
            args.set("arg1", catalog.as_str());
            self.i18n.format("home-new-files-use", &args)
        }
    }

    pub fn trigger_more_catalogue(&mut self) {
        self.setting_requests
            .push(ids::NEW_STYLE_CATALOG.to_owned());
    }

    pub fn setting_requests(&self) -> &[String] {
        &self.setting_requests
    }

    /// Computes Quiet-token layout geometry for the given viewport width and height.
    pub fn layout(&self, width: f32, height: f32) -> HomePageLayout {
        let viewport = HomeRect {
            x: 0.0,
            y: 0.0,
            width,
            height,
        };
        let one_column = width < 1000.0;
        let margin = ((width - 1120.0) / 2.0).max(24.0);
        let content_width = width - 2.0 * margin;
        let top_y = 24.0_f32;
        let quick_open = HomeRect {
            x: margin,
            y: top_y,
            width: 360.0_f32.min(content_width),
            height: 36.0,
        };
        let actions_y = quick_open.bottom() + 16.0;
        let btn_h = 34.0_f32;
        let btn_gap = 8.0_f32;
        let home_new = HomeRect {
            x: margin,
            y: actions_y,
            width: 84.0,
            height: btn_h,
        };
        let home_open = HomeRect {
            x: home_new.right() + btn_gap,
            y: actions_y,
            width: 92.0,
            height: btn_h,
        };
        let home_open_folder = HomeRect {
            x: home_open.right() + btn_gap,
            y: actions_y,
            width: 126.0,
            height: btn_h,
        };
        let home_open_video = HomeRect {
            x: home_open_folder.right() + btn_gap,
            y: actions_y,
            width: 118.0,
            height: btn_h,
        };
        let home_more = HomeRect {
            x: home_open_video.right() + btn_gap,
            y: actions_y,
            width: 78.0,
            height: btn_h,
        };

        let body_y = home_new.bottom() + 16.0;
        let has_continue = self.continue_state().visible;
        let continue_h = if has_continue { 92.0 } else { 0.0 };
        let row_h = 38.0_f32;

        if one_column {
            let home_continue = HomeRect {
                x: margin,
                y: body_y,
                width: content_width,
                height: continue_h,
            };
            let (continue_dismiss, continue_autosaves, continue_restore) =
                continue_button_rects(home_continue);
            let cards_y = if has_continue {
                home_continue.bottom() + 12.0
            } else {
                body_y
            };
            let cards_h = 188.0_f32;
            let card_gap = 12.0_f32;
            let left_card_w = ((content_width - card_gap) * 0.62).floor();
            let right_card_w = content_width - card_gap - left_card_w;
            let home_whats_new = HomeRect {
                x: margin,
                y: cards_y,
                width: left_card_w,
                height: cards_h,
            };
            let home_plugins = HomeRect {
                x: home_whats_new.right() + card_gap,
                y: cards_y,
                width: right_card_w,
                height: cards_h,
            };
            let item_count = self.whats_new_shown_items(width).len();
            let mut item_rects = Vec::new();
            for i in 0..item_count {
                item_rects.push(HomeRect {
                    x: home_whats_new.x + 12.0,
                    y: home_whats_new.y + 36.0 + i as f32 * 38.0,
                    width: home_whats_new.width - 24.0,
                    height: 32.0,
                });
            }
            let whats_new_all_rect = HomeRect {
                x: home_whats_new.x + 12.0,
                y: home_whats_new.bottom() - 28.0,
                width: 110.0,
                height: 22.0,
            };
            let filter_y = home_whats_new.bottom() + 12.0;
            let filter = HomeRect {
                x: margin + content_width - 200.0,
                y: filter_y,
                width: 200.0,
                height: 30.0,
            };
            let recent_y = filter.bottom() + 8.0;
            let recent_h = (height - recent_y - 20.0).max(row_h * 3.0);
            let home_recent_list = HomeRect {
                x: margin,
                y: recent_y,
                width: content_width,
                height: recent_h.min(height - recent_y),
            };
            return HomePageLayout {
                viewport,
                one_column: true,
                radius: 6,
                quick_open,
                filter,
                home_new,
                home_open,
                home_open_folder,
                home_open_video,
                home_more,
                home_continue,
                continue_dismiss,
                continue_autosaves,
                continue_restore,
                home_recent_list,
                recent_row_height: row_h,
                home_whats_new,
                whats_new_scrolls: false,
                whats_new_picture_visible: false,
                whats_new_visible_items: item_count,
                whats_new_item_rects: item_rects,
                whats_new_all_rect,
                whats_new_heading_semibold: true,
                home_plugins,
            };
        }

        let right_w = 320.0_f32;
        let col_gap = 20.0_f32;
        let left_w = content_width - col_gap - right_w;
        let right_x = margin + left_w + col_gap;

        let home_continue = HomeRect {
            x: margin,
            y: body_y,
            width: left_w,
            height: continue_h,
        };
        let (continue_dismiss, continue_autosaves, continue_restore) =
            continue_button_rects(home_continue);

        let filter_y = if has_continue {
            home_continue.bottom() + 16.0
        } else {
            body_y
        };
        let filter = HomeRect {
            x: margin + left_w - 200.0,
            y: filter_y,
            width: 200.0,
            height: 30.0,
        };
        let recent_y = filter.bottom() + 8.0;
        let home_recent_list = HomeRect {
            x: margin,
            y: recent_y,
            width: left_w,
            height: (height - recent_y - 24.0).max(row_h * 3.0),
        };

        let item_count = self.whats_new_shown_items(width).len();
        let whats_new_h = 340.0_f32.min((height - body_y - 140.0).max(180.0));
        let home_whats_new = HomeRect {
            x: right_x,
            y: body_y,
            width: right_w,
            height: whats_new_h,
        };
        let mut item_rects = Vec::new();
        for i in 0..item_count {
            item_rects.push(HomeRect {
                x: home_whats_new.x + 12.0,
                y: home_whats_new.y + 132.0 + i as f32 * 42.0,
                width: home_whats_new.width - 24.0,
                height: 36.0,
            });
        }
        let whats_new_all_rect = HomeRect {
            x: home_whats_new.x + 12.0,
            y: home_whats_new.bottom() - 28.0,
            width: 110.0,
            height: 22.0,
        };
        let home_plugins = HomeRect {
            x: right_x,
            y: home_whats_new.bottom() + 12.0,
            width: right_w,
            height: 96.0,
        };

        HomePageLayout {
            viewport,
            one_column: false,
            radius: 6,
            quick_open,
            filter,
            home_new,
            home_open,
            home_open_folder,
            home_open_video,
            home_more,
            home_continue,
            continue_dismiss,
            continue_autosaves,
            continue_restore,
            home_recent_list,
            recent_row_height: row_h,
            home_whats_new,
            whats_new_scrolls: false,
            whats_new_picture_visible: true,
            whats_new_visible_items: item_count,
            whats_new_item_rects: item_rects,
            whats_new_all_rect,
            whats_new_heading_semibold: true,
            home_plugins,
        }
    }

    fn tab_order(&self) -> Vec<HomeFocusTarget> {
        let mut order = vec![
            HomeFocusTarget::HomeQuickOpen,
            HomeFocusTarget::HomeNew,
            HomeFocusTarget::HomeOpen,
            HomeFocusTarget::HomeOpenFolder,
            HomeFocusTarget::HomeOpenVideo,
            HomeFocusTarget::HomeMore,
        ];
        if self.continue_state().show_restore {
            order.push(HomeFocusTarget::HomeContinueRestore);
        }
        if self.filter_visible() {
            order.push(HomeFocusTarget::HomeFilter);
        }
        if !self.filtered_recent_rows().is_empty() {
            order.push(HomeFocusTarget::HomeRecentRow0);
        }
        if self.whats_new_visible() {
            order.push(HomeFocusTarget::WhatsNewClose);
        }
        order
    }

    fn format_doc_summary(&self, names: &[String]) -> String {
        let count = names.len();
        let mut count_args = FluentArgs::new();
        count_args.set("count", count as i64);
        let count_label = self.i18n.format("home-documents", &count_args);
        if count == 0 {
            return count_label;
        }
        let shown: Vec<&str> = names.iter().take(3).map(String::as_str).collect();
        if count <= 3 {
            format!("{count_label} · {}", shown.join(", "))
        } else {
            let mut more_args = FluentArgs::new();
            more_args.set("count", (count - 3) as i64);
            let more = self.i18n.format("home-and-more", &more_args);
            format!("{count_label} · {} {more}", shown.join(", "))
        }
    }
}

fn continue_button_rects(card: HomeRect) -> (HomeRect, HomeRect, HomeRect) {
    let y = card.bottom() - 36.0;
    let h = 28.0;
    let restore = HomeRect {
        x: card.right() - 124.0,
        y,
        width: 112.0,
        height: h,
    };
    let autosaves = HomeRect {
        x: restore.left() - 108.0,
        y,
        width: 100.0,
        height: h,
    };
    let dismiss = HomeRect {
        x: autosaves.left() - 88.0,
        y,
        width: 80.0,
        height: h,
    };
    (dismiss, autosaves, restore)
}
