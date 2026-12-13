use std::collections::{BTreeMap, HashSet};
use std::fs::{self, File};
use std::io::Read;
use std::path::{Path, PathBuf};

use gpui::{Bounds, Pixels, Point, Size, px};
use hikari_i18n::I18n;
use hikari_theme::{Colour, ResolvedTheme, ThemeMetrics};

use crate::menu_bar::{MenuBarModel, MenuItem, parse_mnemonic};
use crate::menu_placement::{MenuHoverMotionGuard, fit_menu_origin};
use crate::window_frame::{Desktop, uses_system_title_bar};

/// Maximum file size read by static UI chrome/menu/dialog scanners.
pub const MAX_SCAN_BYTES: usize = 2 * 1024 * 1024;
/// Maximum directory recursion depth for static UI source scanners.
pub const MAX_SCAN_DEPTH: usize = 16;

/// Reads a regular non-symlink file bounded to [`MAX_SCAN_BYTES`].
pub fn read_bounded_text(path: &Path) -> Option<String> {
    let meta = fs::symlink_metadata(path).ok()?;
    if meta.file_type().is_symlink() || !meta.file_type().is_file() {
        return None;
    }
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take((MAX_SCAN_BYTES + 1) as u64)
        .read_to_end(&mut buf)
        .ok()?;
    if buf.len() > MAX_SCAN_BYTES {
        return None;
    }
    String::from_utf8(buf).ok()
}

/// Collects regular non-symlink files matching `ext` under `root`, guarded against symlink loops
/// via canonical directory tracking and [`MAX_SCAN_DEPTH`].
pub fn collect_bounded_files(root: &Path, ext: &str) -> Vec<PathBuf> {
    let mut visited = HashSet::new();
    let mut out = Vec::new();
    collect_bounded_files_inner(root, ext, 0, &mut visited, &mut out);
    out.sort();
    out
}

fn collect_bounded_files_inner(
    dir: &Path,
    ext: &str,
    depth: usize,
    visited: &mut HashSet<PathBuf>,
    out: &mut Vec<PathBuf>,
) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(canonical) = fs::canonicalize(dir) else {
        return;
    };
    if !visited.insert(canonical) {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let Ok(ft) = entry.file_type() else {
            continue;
        };
        if ft.is_symlink() {
            continue;
        }
        let path = entry.path();
        if ft.is_dir() {
            let name = entry.file_name();
            if name == "tests" || name == "benches" || name == "target" {
                continue;
            }
            collect_bounded_files_inner(&path, ext, depth + 1, visited, out);
        } else if ft.is_file() && path.extension().and_then(|e| e.to_str()) == Some(ext) {
            out.push(path);
        }
    }
}

/// Structural inventory of the custom main title bar (`appIcon`, `appMenus`, `layoutSwitcher`,
/// `titleBarTabs`, and window buttons).
#[derive(Debug, Clone, PartialEq)]
pub struct MainTitleBarInventory {
    pub custom_frame: bool,
    pub frameless: bool,
    pub height_px: f32,
    pub has_app_icon: bool,
    pub has_app_menus: bool,
    pub has_layout_switcher: bool,
    pub has_document_tabs: bool,
    pub has_window_buttons: bool,
}

impl MainTitleBarInventory {
    /// Computes title-bar inventory for `desktop` and `appearance.titleBar` setting.
    pub fn for_desktop(setting: &str, desktop: Desktop) -> Self {
        let custom = !uses_system_title_bar(setting, desktop);
        Self {
            custom_frame: custom,
            frameless: custom,
            height_px: ThemeMetrics::TITLE_BAR_HEIGHT,
            has_app_icon: custom,
            has_app_menus: true,
            has_layout_switcher: true,
            has_document_tabs: true,
            has_window_buttons: custom,
        }
    }
}

/// Interactive state machine for a menu and nested submenus with keyboard arrow navigation,
/// stationary-pointer hover suppression, checkable rows that stay open, and status-bar help text.
#[derive(Debug, Clone)]
pub struct InteractiveMenuState {
    pub opened: bool,
    pub current_index: Option<usize>,
    pub items: Vec<InteractiveMenuEntry>,
    pub opened_submenu: Option<Box<InteractiveMenuState>>,
    pub status_help_ftl: Option<String>,
    hover_guard: MenuHoverMotionGuard,
}

/// Single row inside [`InteractiveMenuState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InteractiveMenuEntry {
    pub id: String,
    pub label_ftl: String,
    pub help_ftl: Option<String>,
    pub icon_role: Option<String>,
    pub shortcut_display: String,
    pub checkable: bool,
    pub checked: bool,
    pub enabled: bool,
    pub disabled_reason_ftl: Option<String>,
    pub submenu: Option<Vec<InteractiveMenuEntry>>,
}

impl InteractiveMenuState {
    pub fn open_at(items: Vec<InteractiveMenuEntry>, pointer: Point<Pixels>) -> Self {
        let first = items.iter().position(|e| e.enabled);
        Self {
            opened: true,
            current_index: first,
            items,
            opened_submenu: None,
            status_help_ftl: None,
            hover_guard: MenuHoverMotionGuard::on_menu_shown(pointer),
        }
    }

    /// Handles pointer motion over `index`; stationary pointers right after show leave keyboard selection intact.
    pub fn on_pointer_move(&mut self, index: usize, pointer: Point<Pixels>) -> bool {
        if !self.opened || index >= self.items.len() {
            return false;
        }
        if !self.hover_guard.should_accept_hover(pointer) {
            return false;
        }
        self.current_index = Some(index);
        self.status_help_ftl = self.items[index].help_ftl.clone();
        if let Some(sub_items) = self.items[index].submenu.clone() {
            self.opened_submenu = Some(Box::new(Self::open_at(sub_items, pointer)));
        } else {
            self.opened_submenu = None;
        }
        true
    }

    /// Moves highlight with Up/Down arrow keys.
    pub fn on_vertical_arrow(&mut self, down: bool) {
        if !self.opened || self.items.is_empty() {
            return;
        }
        let len = self.items.len();
        let next = match self.current_index {
            None => 0,
            Some(i) if down => (i + 1) % len,
            Some(i) => (i + len - 1) % len,
        };
        self.current_index = Some(next);
        self.status_help_ftl = self.items[next].help_ftl.clone();
    }

    /// Opens the highlighted row's submenu on Right arrow (consuming the key so global hotkeys do not fire).
    pub fn on_right_arrow(&mut self, pointer: Point<Pixels>) -> bool {
        if !self.opened {
            return false;
        }
        if let Some(sub) = &mut self.opened_submenu {
            return sub.on_right_arrow(pointer);
        }
        if let Some(idx) = self.current_index
            && let Some(entry) = self.items.get(idx)
            && let Some(sub_items) = entry.submenu.clone()
        {
            self.opened_submenu = Some(Box::new(Self::open_at(sub_items, pointer)));
            return true;
        }
        true
    }

    /// Closes the deepest open submenu on Left arrow.
    pub fn on_left_arrow(&mut self) -> bool {
        if !self.opened {
            return false;
        }
        if let Some(sub) = &mut self.opened_submenu {
            if sub.opened_submenu.is_some() {
                return sub.on_left_arrow();
            }
            self.opened_submenu = None;
            return true;
        }
        false
    }

    /// Activates `index`: checkable items toggle in place and keep the menu open; regular actions close it.
    pub fn activate(&mut self, index: usize) -> bool {
        let Some(entry) = self.items.get_mut(index) else {
            return false;
        };
        if !entry.enabled {
            return false;
        }
        if entry.checkable {
            entry.checked = !entry.checked;
            true
        } else {
            self.opened = false;
            self.opened_submenu = None;
            true
        }
    }

    pub fn close(&mut self) {
        self.opened = false;
        self.opened_submenu = None;
        self.status_help_ftl = None;
    }

    /// Resolves status-bar help text for the currently hovered/selected entry via `i18n`.
    pub fn resolved_status_help(&self, i18n: &I18n) -> String {
        self.status_help_ftl
            .as_deref()
            .map(|id| i18n.get(id).into_owned())
            .unwrap_or_default()
    }
}

/// Visual indicator tokens for a checked, unchecked, or plain menu row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MenuCheckIndicatorSpec {
    pub visible: bool,
    pub fill: Colour,
    pub border: Colour,
    pub tick: Option<Colour>,
}

impl MenuCheckIndicatorSpec {
    pub const fn for_row(checkable: bool, checked: bool, resolved: &ResolvedTheme) -> Self {
        if !checkable {
            return Self {
                visible: false,
                fill: resolved.roles.panel(),
                border: resolved.roles.panel(),
                tick: None,
            };
        }
        if checked {
            Self {
                visible: true,
                fill: resolved.roles.accent(),
                border: resolved.roles.accent(),
                tick: Some(resolved.roles.on_accent()),
            }
        } else {
            Self {
                visible: true,
                fill: resolved.roles.field(),
                border: resolved.roles.control(),
                tick: None,
            }
        }
    }
}

/// Exemption entry for the menu-icon scanner (`menuIconScanFindsItemsWithoutIcons` / `everyMenuItemHasAnIcon`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MenuIconExemption {
    pub file: String,
    pub needle: String,
}

/// Scans `ShellMenuItem` / `ShellMenu` declarations in `text` and reports any item lacking an
/// `iconRole` (outside comments, handlers, checkable items, or explicit exemptions).
pub fn scan_missing_menu_icons(
    file_name: &str,
    text: &str,
    exemptions: &[MenuIconExemption],
) -> Vec<String> {
    let mut findings = Vec::new();
    let lines: Vec<&str> = text.lines().collect();
    let mut i = 0usize;
    while i < lines.len() {
        let trimmed = lines[i].trim();
        let is_item = trimmed.contains("ShellMenuItem {") || trimmed.contains("ShellMenu {");
        if !is_item || trimmed.starts_with("//") {
            i += 1;
            continue;
        }
        let start_line = i + 1;
        let is_shell_menu = trimmed.contains("ShellMenu {") && !trimmed.contains("ShellMenuItem {");
        let mut depth: i32 = 0;
        let mut block = String::new();
        let mut has_icon_prop = false;
        let mut checkable_true = false;
        let mut has_title = false;
        let mut j = i;
        while j < lines.len() {
            let l = lines[j];
            let lt = l.trim();
            let before_comment = lt.split("//").next().unwrap_or("");
            if !before_comment.contains("onTriggered:") {
                if depth <= 1 && before_comment.contains("iconRole:") {
                    has_icon_prop = true;
                }
                if depth <= 1 && before_comment.contains("checkable: true") {
                    checkable_true = true;
                }
                if depth <= 1 && before_comment.contains("title:") {
                    has_title = true;
                }
            }
            block.push_str(l);
            block.push('\n');
            depth += before_comment.matches('{').count() as i32;
            depth -= before_comment.matches('}').count() as i32;
            if depth <= 0 {
                break;
            }
            j += 1;
        }
        let exempt = exemptions
            .iter()
            .any(|ex| ex.file == file_name && block.contains(&ex.needle));
        let needs_icon = if is_shell_menu {
            has_title
        } else {
            !checkable_true
        };
        if needs_icon && !has_icon_prop && !exempt {
            findings.push(format!("{file_name}:{start_line}"));
        }
        i = if is_shell_menu { i + 1 } else { j + 1 };
    }
    findings
}

/// Scans source files for raw unstyled `Menu {` / `MenuItem {` or `FileDialog {` / `FolderDialog {`
/// declarations outside their canonical shell wrapper modules.
pub fn scan_disallowed_declarations(
    file_name: &str,
    text: &str,
    disallowed_types: &[&str],
) -> Vec<String> {
    let mut hits = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        for &ty in disallowed_types {
            let needle = format!("{ty} {{");
            if let Some(pos) = trimmed.find(&needle) {
                let prev_ok = pos == 0
                    || trimmed[..pos]
                        .chars()
                        .next_back()
                        .is_some_and(|ch| !ch.is_alphanumeric() && ch != '_');
                if prev_ok {
                    hits.push(format!("{file_name}:{}: {ty}", idx + 1));
                }
            }
        }
    }
    hits
}

/// Flattens a [`MenuBarModel`] into its localized plain-label outline (`Menu > Submenu > Item`).
pub fn outline_menu_bar(model: &MenuBarModel, i18n: &I18n) -> Vec<String> {
    let mut out = Vec::new();
    for top in &model.menus {
        let top_label = parse_mnemonic(&i18n.get(top.label_ftl.as_ref()))
            .text
            .into_owned();
        out.push(top_label.clone());
        outline_items(&top.items, &top_label, i18n, &mut out);
    }
    out
}

fn outline_items(items: &[MenuItem], prefix: &str, i18n: &I18n, out: &mut Vec<String>) {
    for item in items {
        match item {
            MenuItem::Command { label_ftl, .. } | MenuItem::LabelOnly { label_ftl } => {
                let text = parse_mnemonic(&i18n.get(label_ftl.as_ref()))
                    .text
                    .into_owned();
                out.push(format!("{prefix} > {text}"));
            }
            MenuItem::Submenu {
                label_ftl, items, ..
            } => {
                let text = parse_mnemonic(&i18n.get(label_ftl.as_ref()))
                    .text
                    .into_owned();
                let next = format!("{prefix} > {text}");
                out.push(next.clone());
                outline_items(items, &next, i18n, out);
            }
            MenuItem::Separator => {}
        }
    }
}

/// Lifetime tracker for text-field context menus (`fieldMenusKeepTheirFieldAndGoAwayWithTheirWindow`).
#[derive(Debug, Default)]
pub struct FieldContextMenuRegistry {
    menus: BTreeMap<String, (u64, String)>,
}

impl FieldContextMenuRegistry {
    pub fn register(&mut self, menu_name: &str, window_id: u64, field_id: &str) {
        self.menus
            .insert(menu_name.to_owned(), (window_id, field_id.to_owned()));
    }

    pub fn field_of(&self, menu_name: &str) -> Option<&str> {
        self.menus.get(menu_name).map(|(_, f)| f.as_str())
    }

    pub fn close_window(&mut self, window_id: u64) {
        self.menus.retain(|_, (w, _)| *w != window_id);
    }

    pub fn len(&self) -> usize {
        self.menus.len()
    }

    pub fn is_empty(&self) -> bool {
        self.menus.is_empty()
    }
}

/// Dialog footer button role ordering at the trailing edge (`windowFootersSitAtTheTrailingEdgeInThePlatformOrder`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterButtonRole {
    Accept,
    Apply,
    Action,
    Destructive,
    Reject,
}

/// Platform button order convention for dialog footers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterPlatformOrder {
    WindowsTrailingReject,
    MacOsTrailingAccept,
}

/// Orders dialog footer buttons cleanly at the trailing edge according to platform convention.
pub fn order_footer_buttons<'a>(
    buttons: &[(&'a str, FooterButtonRole)],
    order: FooterPlatformOrder,
) -> Vec<(&'a str, FooterButtonRole)> {
    let rank = |role: FooterButtonRole| -> u8 {
        match order {
            FooterPlatformOrder::WindowsTrailingReject => match role {
                FooterButtonRole::Action => 0,
                FooterButtonRole::Destructive => 1,
                FooterButtonRole::Accept => 2,
                FooterButtonRole::Apply => 3,
                FooterButtonRole::Reject => 4,
            },
            FooterPlatformOrder::MacOsTrailingAccept => match role {
                FooterButtonRole::Action => 0,
                FooterButtonRole::Destructive => 1,
                FooterButtonRole::Reject => 2,
                FooterButtonRole::Apply => 3,
                FooterButtonRole::Accept => 4,
            },
        }
    };
    let mut ordered = buttons.to_vec();
    ordered.sort_by_key(|&(_, r)| rank(r));
    ordered
}

/// Placement target kind in the keyboard-driven panel placement dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlacementKind {
    TabWith,
    LeftOf,
    RightOf,
    Above,
    Below,
}

impl PlacementKind {
    pub const ALL: [Self; 5] = [
        Self::TabWith,
        Self::LeftOf,
        Self::RightOf,
        Self::Above,
        Self::Below,
    ];
}

/// Model for the Move Panel (`placementWindow`) keyboard dialog.
#[derive(Debug, Clone)]
pub struct PlacementDialogModel {
    pub open: bool,
    pub panels: Vec<String>,
    pub panel_index: usize,
    pub kind_index: usize,
    pub target_index: usize,
    pub panel_sizes: BTreeMap<String, (i32, i32)>,
    pub group_tabs: Vec<Vec<String>>,
    pub focused_panel: String,
}

impl PlacementDialogModel {
    pub fn new(panels: Vec<String>, focused: &str) -> Self {
        let idx = panels.iter().position(|p| p == focused).unwrap_or(0);
        let mut sizes = BTreeMap::new();
        for p in &panels {
            sizes.insert(p.clone(), (360, 240));
        }
        let groups = panels.iter().map(|p| vec![p.clone()]).collect();
        Self {
            open: false,
            panels,
            panel_index: idx,
            kind_index: 0,
            target_index: idx,
            panel_sizes: sizes,
            group_tabs: groups,
            focused_panel: focused.to_owned(),
        }
    }

    pub fn open_for_focused(&mut self) {
        let idx = self
            .panels
            .iter()
            .position(|p| p == &self.focused_panel)
            .unwrap_or(0);
        self.panel_index = idx;
        self.kind_index = 0;
        self.target_index = idx;
        self.open = true;
    }

    pub fn step_panel(&mut self, delta: isize) {
        if self.panels.is_empty() {
            return;
        }
        let len = self.panels.len() as isize;
        let next = (self.panel_index as isize + delta).clamp(0, len - 1) as usize;
        self.panel_index = next;
    }

    pub fn current_panel(&self) -> &str {
        self.panels
            .get(self.panel_index)
            .map(String::as_str)
            .unwrap_or_default()
    }

    pub fn current_target(&self) -> &str {
        self.panels
            .get(self.target_index)
            .map(String::as_str)
            .unwrap_or_default()
    }

    pub fn current_kind(&self) -> PlacementKind {
        PlacementKind::ALL
            .get(self.kind_index)
            .copied()
            .unwrap_or(PlacementKind::TabWith)
    }

    /// Moves `current_panel` relative to `current_target` and focuses the moved panel.
    pub fn apply_move(&mut self) -> bool {
        let panel = self.current_panel().to_owned();
        let target = self.current_target().to_owned();
        if panel.is_empty() || target.is_empty() || panel == target {
            return false;
        }
        for group in &mut self.group_tabs {
            group.retain(|p| p != &panel);
        }
        self.group_tabs.retain(|g| !g.is_empty());
        if self.current_kind() == PlacementKind::TabWith {
            if let Some(group) = self
                .group_tabs
                .iter_mut()
                .find(|g| g.iter().any(|p| p == &target))
            {
                group.push(panel.clone());
            }
        } else {
            let target_pos = self
                .group_tabs
                .iter()
                .position(|g| g.iter().any(|p| p == &target))
                .unwrap_or(0);
            let insert_at = match self.current_kind() {
                PlacementKind::LeftOf | PlacementKind::Above => target_pos,
                _ => (target_pos + 1).min(self.group_tabs.len()),
            };
            self.group_tabs.insert(insert_at, vec![panel.clone()]);
        }
        self.focused_panel = panel;
        true
    }

    /// Reorders `panel` inside its tab group by `delta` (`-1` left, `+1` right).
    pub fn move_tab_within_group(&mut self, panel: &str, delta: isize) -> bool {
        let Some(group) = self
            .group_tabs
            .iter_mut()
            .find(|g| g.iter().any(|p| p == panel))
        else {
            return false;
        };
        let Some(pos) = group.iter().position(|p| p == panel) else {
            return false;
        };
        let next = pos as isize + delta;
        if next < 0 || next >= group.len() as isize {
            return false;
        }
        group.swap(pos, next as usize);
        true
    }

    pub fn resize_panel(&mut self, panel: &str, width: i32, height: i32) {
        self.panel_sizes
            .insert(panel.to_owned(), (width.max(80), height.max(60)));
    }
}

/// Computes panel-options menu placement relative to its header button so the button stays uncovered.
pub fn place_panel_menu(
    window_bounds: Bounds<Pixels>,
    button_bounds: Bounds<Pixels>,
    menu_size: Size<Pixels>,
) -> Bounds<Pixels> {
    let below = Point {
        x: button_bounds.origin.x,
        y: button_bounds.origin.y + button_bounds.size.height,
    };
    let origin = fit_menu_origin(window_bounds, button_bounds, below, menu_size);
    Bounds {
        origin,
        size: menu_size,
    }
}

/// Computes available toolbar room inside a bottom panel header (`header_w - tab_w - 12`).
pub fn panel_header_toolbar_room(header_width: f32, tab_natural_width: f32) -> f32 {
    (header_width - tab_natural_width - 12.0).max(0.0)
}

/// Returns the minimum `(width, height)` for a core docked panel.
pub fn core_panel_minimum_size(panel: &str) -> (f32, f32) {
    match panel {
        "Video" => (240.0, 210.0),
        "Audio" => (240.0, 120.0),
        "Editor" => (260.0, 170.0),
        "Grid" => (280.0, 120.0),
        _ => (200.0, 120.0),
    }
}

/// Builds the screen-reader-ordered list of visible panel menu rows (matching visual top-to-bottom order).
pub fn ordered_panel_menu_entries(panel_own_items: &[&str], tab_count: usize) -> Vec<String> {
    let mut entries: Vec<String> = panel_own_items.iter().map(|s| (*s).to_owned()).collect();
    if tab_count > 1 {
        entries.push("move-tab-left".to_owned());
        entries.push("move-tab-right".to_owned());
    }
    entries.push("move-panel".to_owned());
    entries.push("float-panel".to_owned());
    entries.push("close-panel".to_owned());
    entries
}

/// Creates a pixel bounds rectangle from integer coordinates.
pub fn px_bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
    Bounds {
        origin: Point { x: px(x), y: px(y) },
        size: Size {
            width: px(w),
            height: px(h),
        },
    }
}
