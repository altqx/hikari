use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_i18n::{FluentArgs, I18n};
use serde_json::{Value, json};

use crate::home_page::{ContinueState, HomeFocusTarget, HomeKey, HomePageState, HomeRecentEntry};

const MAX_SESSION_BYTES: usize = 4 * 1024 * 1024;
const APP_TITLE: &str = "HikariSub";
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

fn read_bounded_string(path: &Path, max_bytes: usize) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    let limit = u64::try_from(max_bytes).ok()?.saturating_add(1);
    file.take(limit).read_to_end(&mut buf).ok()?;
    if buf.len() > max_bytes {
        return None;
    }
    String::from_utf8(buf).ok()
}

fn write_file_atomically(path: &Path, bytes: &[u8]) -> bool {
    let Some(parent) = path.parent() else {
        return false;
    };
    if !parent.as_os_str().is_empty() && fs::create_dir_all(parent).is_err() {
        return false;
    }
    let stamp = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let pid = std::process::id();
    let tmp = parent.join(format!(".home-session-{pid}-{stamp}.tmp"));
    let written = (|| -> std::io::Result<()> {
        let mut f = OpenOptions::new().write(true).create_new(true).open(&tmp)?;
        f.write_all(bytes)?;
        f.sync_all()?;
        Ok(())
    })();
    if written.is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    if fs::rename(&tmp, path).is_ok() {
        return true;
    }
    #[cfg(windows)]
    {
        let _ = fs::remove_file(path);
        if fs::rename(&tmp, path).is_ok() {
            return true;
        }
    }
    let _ = fs::remove_file(&tmp);
    false
}

/// Calendar date + clock time used for Home recent-row relative labels and midnight rollover.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HomeClock {
    pub day_index: i64,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl HomeClock {
    pub const fn new(day_index: i64, hour: u8, minute: u8, second: u8) -> Self {
        Self {
            day_index,
            hour,
            minute,
            second,
        }
    }

    fn hh_mm(self) -> String {
        format!("{:02}:{:02}", self.hour.min(23), self.minute.min(59))
    }

    fn iso_date(self) -> String {
        let day = self.day_index.max(0);
        format!("2026-01-{:02} {}", (day % 28) + 1, self.hh_mm())
    }
}

/// Keyboard input routed to `HomeShellSurface` (extending `HomeKey` with list navigation keys).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeShellKey {
    Down,
    Up,
    Home,
    End,
    Return,
    Delete,
    Menu,
    Escape,
    F6,
    ShiftTab,
    Tab,
}

/// Accessible role exposed for recent list rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HomeAccessibleRole {
    List,
    ListItem,
}

/// One open document tab tracked by the Home shell surface.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeShellTab {
    pub path: Option<PathBuf>,
    pub title: String,
    pub dirty: bool,
}

/// One recent file row with open timestamp metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HomeShellRecentItem {
    pub name: String,
    pub path: PathBuf,
    pub opened_at: HomeClock,
}

/// Sidebar visibility and width state maintained independently from pending Home session restore.
#[derive(Debug, Clone, PartialEq)]
pub struct HomeSideBarsState {
    pub loaded: bool,
    pub left_visible: bool,
    pub right_visible: bool,
    pub left_width: f32,
    pub right_width: f32,
}

impl Default for HomeSideBarsState {
    fn default() -> Self {
        Self {
            loaded: true,
            left_visible: true,
            right_visible: false,
            left_width: 240.0,
            right_width: 260.0,
        }
    }
}

/// Pending close operation queued by `review_close_tab` / `review_close_all`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PendingClose {
    Tab(usize),
    All,
}

/// Coordinates Home page visibility, document tabs, recent files list, keyboard navigation,
/// and last-session persistence/restore across restarts.
pub struct HomeShellSurface {
    i18n: I18n,
    page: HomePageState,
    docking_area_size: (f32, f32),
    tabs: Vec<HomeShellTab>,
    active_tab: Option<usize>,
    pending_close: Option<PendingClose>,
    recents: Vec<HomeShellRecentItem>,
    current_recent_index: usize,
    row_focus_visible: bool,
    row_menu_open: bool,
    clock: HomeClock,
    sidebars: HomeSideBarsState,
    session_store_path: Option<PathBuf>,
    saved_session_paths: Vec<PathBuf>,
    session_offer_active: bool,
}

impl HomeShellSurface {
    pub fn new(i18n: I18n, docking_area_size: (f32, f32)) -> Self {
        let mut page = HomePageState::new(I18n::bundled());
        page.set_focus(HomeFocusTarget::HomeNew);
        Self {
            i18n,
            page,
            docking_area_size,
            tabs: Vec::new(),
            active_tab: None,
            pending_close: None,
            recents: Vec::new(),
            current_recent_index: 0,
            row_focus_visible: false,
            row_menu_open: false,
            clock: HomeClock::new(10, 12, 0, 0),
            sidebars: HomeSideBarsState::default(),
            session_store_path: None,
            saved_session_paths: Vec::new(),
            session_offer_active: false,
        }
    }

    pub fn open_with_session_store(
        i18n: I18n,
        docking_area_size: (f32, f32),
        session_store_path: PathBuf,
    ) -> Self {
        let mut surface = Self::new(i18n, docking_area_size);
        surface.session_store_path = Some(session_store_path.clone());
        surface.load_persisted_session(&session_store_path);
        surface
    }

    fn load_persisted_session(&mut self, path: &Path) {
        let Some(raw) = read_bounded_string(path, MAX_SESSION_BYTES) else {
            return;
        };
        let Ok(value) = serde_json::from_str::<Value>(&raw) else {
            return;
        };
        let Some(arr) = value.get("tabs").and_then(Value::as_array) else {
            return;
        };
        let paths: Vec<PathBuf> = arr
            .iter()
            .filter_map(Value::as_str)
            .map(PathBuf::from)
            .collect();
        if paths.is_empty() {
            return;
        }
        let names: Vec<String> = paths.iter().map(|p| file_display_name(p)).collect();
        self.saved_session_paths = paths;
        self.session_offer_active = true;
        self.page.set_session_files(names);
    }

    pub fn persist_session(&self) -> bool {
        let Some(store_path) = &self.session_store_path else {
            return false;
        };
        let tab_paths: Vec<String> = self
            .tabs
            .iter()
            .filter_map(|t| t.path.as_ref().map(|p| p.to_string_lossy().into_owned()))
            .collect();
        let payload = json!({ "tabs": tab_paths });
        let Ok(bytes) = serde_json::to_vec_pretty(&payload) else {
            return false;
        };
        write_file_atomically(store_path, &bytes)
    }

    pub fn page(&self) -> &HomePageState {
        &self.page
    }

    pub fn home_visible(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn tab_bar_shown(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn docking_area_enabled(&self) -> bool {
        !self.tabs.is_empty()
    }

    pub fn docking_area_size(&self) -> (f32, f32) {
        self.docking_area_size
    }

    pub fn home_size(&self) -> (f32, f32) {
        self.docking_area_size
    }

    pub fn window_title(&self) -> String {
        let Some(idx) = self.active_tab else {
            return APP_TITLE.to_owned();
        };
        let Some(tab) = self.tabs.get(idx) else {
            return APP_TITLE.to_owned();
        };
        if tab.title.is_empty() {
            APP_TITLE.to_owned()
        } else {
            format!("{} - {APP_TITLE}", tab.title)
        }
    }

    pub fn tabs(&self) -> &[HomeShellTab] {
        &self.tabs
    }

    pub fn target_untitled(&self) -> bool {
        self.active_tab
            .and_then(|idx| self.tabs.get(idx))
            .is_some_and(|tab| tab.path.is_none())
    }

    pub fn active_focus(&self) -> HomeFocusTarget {
        self.page.active_focus()
    }

    pub fn set_focus(&mut self, target: HomeFocusTarget) {
        self.page.set_focus(target);
        if target != HomeFocusTarget::HomeRecentList {
            self.row_focus_visible = false;
        }
    }

    pub fn side_bars(&self) -> &HomeSideBarsState {
        &self.sidebars
    }

    pub fn toggle_side_bar(&mut self, left: bool) {
        if left {
            self.sidebars.left_visible = !self.sidebars.left_visible;
        } else {
            self.sidebars.right_visible = !self.sidebars.right_visible;
        }
    }

    pub fn resize_side_bar(&mut self, left: bool, width: f32, visible: bool) {
        let clamped = width.clamp(120.0, 960.0);
        if left {
            self.sidebars.left_width = clamped;
            self.sidebars.left_visible = visible;
        } else {
            self.sidebars.right_width = clamped;
            self.sidebars.right_visible = visible;
        }
    }

    pub fn continue_state(&self) -> ContinueState {
        self.page.continue_state()
    }

    pub fn click_continue_restore(&mut self) -> bool {
        if !self.session_offer_active || self.saved_session_paths.is_empty() {
            return false;
        }
        let paths = self.saved_session_paths.clone();
        let mut opened_any = false;
        for path in paths {
            if self.open_file(&path) {
                opened_any = true;
            }
        }
        if opened_any {
            self.session_offer_active = false;
            self.saved_session_paths.clear();
            self.page.set_session_files(Vec::new());
            self.page.dismiss_continue_offer();
        }
        opened_any
    }

    pub fn open_file(&mut self, path: &Path) -> bool {
        let Ok(meta) = fs::symlink_metadata(path) else {
            return false;
        };
        if meta.file_type().is_symlink() || !meta.is_file() {
            return false;
        }
        let name = file_display_name(path);
        let tab = HomeShellTab {
            path: Some(path.to_path_buf()),
            title: name.clone(),
            dirty: false,
        };
        self.tabs.push(tab);
        self.active_tab = Some(self.tabs.len() - 1);
        self.record_recent(name, path.to_path_buf());
        true
    }

    pub fn click_home_new(&mut self) {
        self.add_page();
    }

    pub fn add_page(&mut self) {
        self.tabs.push(HomeShellTab {
            path: None,
            title: String::new(),
            dirty: false,
        });
        self.active_tab = Some(self.tabs.len() - 1);
    }

    pub fn review_close_tab(&mut self, index: usize) -> Vec<usize> {
        self.pending_close = Some(PendingClose::Tab(index));
        self.tabs
            .get(index)
            .filter(|tab| tab.dirty)
            .map(|_| vec![index])
            .unwrap_or_default()
    }

    pub fn review_close_all(&mut self) -> Vec<usize> {
        self.pending_close = Some(PendingClose::All);
        self.tabs
            .iter()
            .enumerate()
            .filter_map(|(i, tab)| tab.dirty.then_some(i))
            .collect()
    }

    pub fn finish_close(&mut self) {
        let Some(pending) = self.pending_close.take() else {
            return;
        };
        match pending {
            PendingClose::Tab(idx) => {
                if idx < self.tabs.len() {
                    self.tabs.remove(idx);
                }
                if self.tabs.is_empty() {
                    self.active_tab = None;
                } else {
                    self.active_tab = Some(idx.min(self.tabs.len() - 1));
                }
            }
            PendingClose::All => {
                self.tabs.clear();
                self.active_tab = None;
            }
        }
        if self.tabs.is_empty() {
            self.on_returned_to_home();
        }
    }

    fn on_returned_to_home(&mut self) {
        self.row_menu_open = false;
        self.row_focus_visible = false;
        self.current_recent_index = 0;
        if !self.recents.is_empty() {
            self.page.set_focus(HomeFocusTarget::HomeRecentList);
        } else {
            self.page.set_focus(HomeFocusTarget::HomeNew);
        }
    }

    fn record_recent(&mut self, name: String, path: PathBuf) {
        self.recents.retain(|entry| entry.path != path);
        self.recents.insert(
            0,
            HomeShellRecentItem {
                name,
                path,
                opened_at: self.clock,
            },
        );
        self.sync_page_recents();
    }

    fn sync_page_recents(&mut self) {
        let rows = self
            .recents
            .iter()
            .map(|entry| HomeRecentEntry {
                name: entry.name.clone(),
                path: entry.path.to_string_lossy().into_owned(),
            })
            .collect();
        self.page.set_recent_files(rows);
        let filtered_len = self.filtered_recents().len();
        if filtered_len == 0 {
            self.current_recent_index = 0;
        } else if self.current_recent_index >= filtered_len {
            self.current_recent_index = filtered_len - 1;
        }
    }

    pub fn set_now(&mut self, now: HomeClock) {
        self.clock = now;
    }

    pub fn advance_seconds(&mut self, seconds: u32) {
        let total = u64::from(self.clock.hour) * 3600
            + u64::from(self.clock.minute) * 60
            + u64::from(self.clock.second)
            + u64::from(seconds);
        let extra_days = (total / 86_400) as i64;
        let rem = (total % 86_400) as u32;
        self.clock = HomeClock {
            day_index: self.clock.day_index.saturating_add(extra_days),
            hour: (rem / 3600) as u8,
            minute: ((rem % 3600) / 60) as u8,
            second: (rem % 60) as u8,
        };
    }

    pub fn filtered_recents(&self) -> Vec<&HomeShellRecentItem> {
        let filter = self.page.filter_text();
        if filter.is_empty() {
            return self.recents.iter().collect();
        }
        let needle = filter.to_lowercase();
        self.recents
            .iter()
            .filter(|entry| {
                entry.name.to_lowercase().contains(&needle)
                    || entry
                        .path
                        .to_string_lossy()
                        .to_lowercase()
                        .contains(&needle)
            })
            .collect()
    }

    pub fn recent_count(&self) -> usize {
        self.filtered_recents().len()
    }

    pub fn current_recent_index(&self) -> usize {
        self.current_recent_index
    }

    pub fn set_current_recent_index(&mut self, index: usize) {
        let len = self.filtered_recents().len();
        if len > 0 {
            self.current_recent_index = index.min(len - 1);
        }
    }

    pub fn row_focus_visible(&self) -> bool {
        self.row_focus_visible && self.active_focus() == HomeFocusTarget::HomeRecentList
    }

    pub fn row_menu_open(&self) -> bool {
        self.row_menu_open
    }

    pub fn row_menu_open_enabled(&self) -> bool {
        self.filtered_recents()
            .get(self.current_recent_index)
            .is_some_and(|entry| !is_missing(&entry.path))
    }

    pub fn row_menu_remove_missing_enabled(&self) -> bool {
        self.recents.iter().any(|entry| is_missing(&entry.path))
    }

    pub fn row_missing(&self, row: usize) -> bool {
        self.filtered_recents()
            .get(row)
            .is_some_and(|entry| is_missing(&entry.path))
    }

    pub fn row_remove_visible(&self, row: usize) -> bool {
        self.row_missing(row)
    }

    pub fn row_opened_label(&self, row: usize) -> String {
        let filtered = self.filtered_recents();
        let Some(entry) = filtered.get(row) else {
            return String::new();
        };
        let time = entry.opened_at.hh_mm();
        if entry.opened_at.day_index == self.clock.day_index {
            let mut args = FluentArgs::new();
            args.set("arg1", time.as_str());
            self.i18n.format("home-today", &args)
        } else if entry.opened_at.day_index + 1 == self.clock.day_index {
            let mut args = FluentArgs::new();
            args.set("arg1", time.as_str());
            self.i18n.format("home-yesterday", &args)
        } else {
            entry.opened_at.iso_date()
        }
    }

    pub fn recent_list_accessible_name(&self) -> String {
        self.page.recent_list_accessible_name()
    }

    pub fn recent_row_accessible_role(&self, row: usize) -> Option<HomeAccessibleRole> {
        self.filtered_recents()
            .get(row)
            .map(|_| HomeAccessibleRole::ListItem)
    }

    pub fn recent_row_accessible_name(&self, row: usize) -> String {
        let filtered = self.filtered_recents();
        let Some(entry) = filtered.get(row) else {
            return String::new();
        };
        let path_str = entry.path.to_string_lossy();
        let mut parts = vec![entry.name.clone(), path_str.into_owned()];
        if is_missing(&entry.path) {
            parts.push(self.i18n.get("home-missing-aeb88850").into_owned());
        }
        parts.join(", ")
    }

    pub fn set_filter_text(&mut self, text: impl Into<String>) {
        self.page.set_filter_text(text);
        let len = self.filtered_recents().len();
        if len == 0 {
            self.current_recent_index = 0;
        } else if self.current_recent_index >= len {
            self.current_recent_index = len - 1;
        }
    }

    pub fn no_match_visible(&self) -> bool {
        self.page.no_match_visible()
    }

    pub fn no_match_text(&self) -> String {
        self.page.no_match_text()
    }

    pub fn no_recent_visible(&self) -> bool {
        self.page.recent_empty_state_visible()
    }

    pub fn filter_visible(&self) -> bool {
        self.page.filter_visible()
    }

    pub fn click_remove_row(&mut self, row: usize) -> bool {
        let Some(path) = self
            .filtered_recents()
            .get(row)
            .map(|entry| entry.path.clone())
        else {
            return false;
        };
        let before = self.recents.len();
        self.recents.retain(|entry| entry.path != path);
        if self.recents.len() != before {
            self.sync_page_recents();
            true
        } else {
            false
        }
    }

    pub fn handle_key(&mut self, key: HomeShellKey) {
        match key {
            HomeShellKey::F6 => {
                if !self.recents.is_empty() {
                    self.page.set_focus(HomeFocusTarget::HomeRecentList);
                }
            }
            HomeShellKey::Down => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList {
                    let len = self.filtered_recents().len();
                    if self.current_recent_index + 1 < len {
                        self.current_recent_index += 1;
                    }
                    if len > 0 {
                        self.row_focus_visible = true;
                    }
                }
            }
            HomeShellKey::Up => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList {
                    self.current_recent_index = self.current_recent_index.saturating_sub(1);
                    if !self.filtered_recents().is_empty() {
                        self.row_focus_visible = true;
                    }
                }
            }
            HomeShellKey::Home => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList {
                    self.current_recent_index = 0;
                    if !self.filtered_recents().is_empty() {
                        self.row_focus_visible = true;
                    }
                }
            }
            HomeShellKey::End => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList {
                    let len = self.filtered_recents().len();
                    if len > 0 {
                        self.current_recent_index = len - 1;
                        self.row_focus_visible = true;
                    }
                }
            }
            HomeShellKey::Menu => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList
                    && !self.filtered_recents().is_empty()
                {
                    self.row_menu_open = true;
                }
            }
            HomeShellKey::Escape => {
                if self.row_menu_open {
                    self.row_menu_open = false;
                } else {
                    self.page.handle_key(HomeKey::Escape);
                }
            }
            HomeShellKey::Return => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList {
                    let path = self
                        .filtered_recents()
                        .get(self.current_recent_index)
                        .map(|entry| entry.path.clone());
                    if let Some(path) = path {
                        let _ = self.open_file(&path);
                    }
                } else {
                    self.page.handle_key(HomeKey::Return);
                }
            }
            HomeShellKey::Delete => {
                if self.active_focus() == HomeFocusTarget::HomeRecentList {
                    let _ = self.click_remove_row(self.current_recent_index);
                }
            }
            HomeShellKey::ShiftTab => {
                let order = self.shell_tab_order();
                let current = self.active_focus();
                if let Some(pos) = order.iter().position(|&t| t == current) {
                    let prev = if pos == 0 { order.len() - 1 } else { pos - 1 };
                    self.set_focus(order[prev]);
                } else if let Some(&last) = order.last() {
                    self.set_focus(last);
                }
            }
            HomeShellKey::Tab => {
                let order = self.shell_tab_order();
                let current = self.active_focus();
                if let Some(pos) = order.iter().position(|&t| t == current) {
                    self.set_focus(order[(pos + 1) % order.len()]);
                } else if let Some(&first) = order.first() {
                    self.set_focus(first);
                }
            }
        }
    }

    fn shell_tab_order(&self) -> Vec<HomeFocusTarget> {
        let mut order = vec![
            HomeFocusTarget::HomeQuickOpen,
            HomeFocusTarget::HomeNew,
            HomeFocusTarget::HomeOpen,
            HomeFocusTarget::HomeOpenFolder,
            HomeFocusTarget::HomeOpenVideo,
            HomeFocusTarget::HomeMore,
        ];
        if self.filter_visible() {
            order.push(HomeFocusTarget::HomeFilter);
            order.push(HomeFocusTarget::HomeRecentList);
        }
        order
    }
}

impl Drop for HomeShellSurface {
    fn drop(&mut self) {
        if self.session_store_path.is_some() && !self.tabs.is_empty() {
            let _ = self.persist_session();
        }
    }
}

fn file_display_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned())
}

fn is_missing(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.file_type().is_symlink() || !meta.is_file(),
        Err(_) => true,
    }
}
