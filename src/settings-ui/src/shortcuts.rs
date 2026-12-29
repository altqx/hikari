use std::cmp::Ordering;
use std::collections::{BTreeSet, HashMap};
use std::rc::Rc;

use hikari_shell::keymap_data::{
    FIRST_SCRIPT_HOTKEY_ID, HiddenBlockState, HotkeyAnswer, HotkeyConflict, HotkeyFilterMode,
    HotkeyKey, HotkeyList, HotkeyListOrder, HotkeyListRow, HotkeyMap, HotkeySourceFilter,
    VIDEO_PLAY_PAUSE_ID, natural_cmp, same_chord,
};
use hikari_shell::{
    HotkeyWindow, MenuBarModel, MenuItem, hotkey_id_of, hotkey_name, hotkey_window_of,
    is_retired_hotkey, parse_mnemonic,
};

fn titles_and_first_ids(window: HotkeyWindow) -> &'static [(&'static str, i32)] {
    match window {
        HotkeyWindow::Global => &[
            ("hotkeys-group-files-and-session", 5301),
            ("hotkeys-group-editing-lines", 5150),
            ("options-generated-lines", 5401),
            ("options-timing", 5167),
            ("hotkeys-group-view-panels-and-layouts", 5029),
            ("hotkeys-group-tools-and-automation", 5283),
            ("source-control-panel-title", 5379),
        ],
        HotkeyWindow::Grid => &[
            ("options-insert", 4514),
            ("hotkeys-group-duplicate-swap-and-move", 4527),
            ("hotkeys-group-join-and-group", 4528),
            ("hotkeys-group-split", 4521),
            ("hotkeys-group-times", 4551),
            ("hotkeys-group-copy-and-paste", 4554),
            ("hotkeys-group-select", 4520),
            ("hotkeys-group-filtering", 4542),
            ("options-preview", 4534),
            ("options-columns", 4001),
            ("source-control-panel-title", 4561),
        ],
        HotkeyWindow::Editor => &[
            ("hotkeys-group-apply", 3010),
            ("hotkeys-group-original-line", 3123),
            ("hotkeys-group-split-at-cursor", 3120),
            ("hotkeys-group-formatting", 3012),
            ("hotkeys-group-insert-paste-and-complete", 3015),
            ("hotkeys-group-place-runs", 3020),
            ("options-display", 3127),
            ("options-tag-buttons", 3100),
        ],
        HotkeyWindow::Video => &[
            ("options-playback", 2000),
            ("options-view", 2012),
            ("hotkeys-group-capture", 2017),
            ("hotkeys-group-visual-tools", 2022),
            ("hotkeys-group-vector-clip-tools", 2034),
        ],
        HotkeyWindow::Audio => &[
            ("options-playback", 1011),
            ("hotkeys-group-navigation", 1013),
            ("options-editing", 1010),
            ("options-karaoke", 1028),
        ],
        HotkeyWindow::NodeGraph => &[("hotkeys-node-graph", 6001)],
    }
}

fn static_groups_for(window: HotkeyWindow) -> impl Iterator<Item = (&'static str, &'static [i32])> {
    let groups = titles_and_first_ids(window);
    let ids = window
        .order()
        .chunk_by(move |_, id| !groups.iter().any(|(_, first)| first == id));
    groups.iter().map(|(title, _)| *title).zip(ids)
}

/// The heading of each command's menu or group (`#1576`).
#[derive(Debug, Default)]
pub struct ShortcutGroups {
    titles: Vec<String>,
    by_id: HashMap<i32, usize>,
}

impl ShortcutGroups {
    pub fn build(menu_bar: &MenuBarModel, translate: impl Fn(&str) -> String) -> Self {
        let mut out = Self::default();
        let mut seen = BTreeSet::new();
        for top in &menu_bar.menus {
            let mut ids = Vec::new();
            collect_menu_global_ids(&top.items, &mut seen, &mut ids);
            let title = translate(&top.label_ftl);
            out.add(parse_mnemonic(&title).text.into_owned(), &ids);
        }
        for (title, ids) in HotkeyWindow::ALL.into_iter().flat_map(static_groups_for) {
            out.add(translate(title), ids);
        }
        out
    }

    fn add(&mut self, title: String, ids: &[i32]) {
        let group = self.titles.len();
        self.titles.push(title);
        for &id in ids {
            self.by_id.entry(id).or_insert(group);
        }
    }

    pub fn group_of(&self, key: HotkeyKey) -> Option<usize> {
        let group = self.by_id.get(&key.id).copied()?;
        (hotkey_window_of(key.id) == key.window).then_some(group)
    }

    pub fn title(&self, group: usize) -> &str {
        &self.titles[group]
    }
}

/// A macro or plugin command as the list names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptName {
    pub id: String,
    pub script: String,
    pub title: String,
    pub problem: String,
}

/// The names the list shows and searches, in the interface language.
#[derive(Debug, Default)]
pub struct ShortcutNames {
    pub commands: HashMap<i32, String>,
    pub areas: HashMap<HotkeyWindow, String>,
    pub windows: HashMap<HotkeyWindow, String>,
    pub scripts: HashMap<String, ScriptName>,
    pub missing_macro: String,
}

impl ShortcutNames {
    pub fn shown(&self, key: HotkeyKey, name: &str) -> String {
        if let Some(script) = self.scripts.get(name) {
            let title = if script.title.is_empty() {
                &self.missing_macro
            } else {
                &script.title
            };
            return if script.script.is_empty() {
                title.clone()
            } else {
                format!("{} › {title}", script.script)
            };
        }
        self.commands
            .get(&key.id)
            .cloned()
            .unwrap_or_else(|| name.to_owned())
    }

    pub fn shown_with_window(&self, row: &HotkeyListRow) -> String {
        let shown = self.shown(row.key, &row.name);
        match self.windows.get(&row.key.window) {
            Some(window) if !self.scripts.contains_key(&row.name) => format!("{window} {shown}"),
            _ => shown,
        }
    }

    fn searched(&self, row: &HotkeyListRow) -> String {
        match self.scripts.get(&row.name) {
            Some(script) => format!("{} {}", script.script, script.title),
            None => self.shown_with_window(row),
        }
    }
}

fn collect_menu_global_ids(items: &[MenuItem], seen: &mut BTreeSet<i32>, out: &mut Vec<i32>) {
    for item in items {
        match item {
            MenuItem::Command { command_id, .. } => {
                if let Some(id) = hotkey_id_of(command_id)
                    && !is_retired_hotkey(id)
                    && hotkey_window_of(id) == HotkeyWindow::Global
                    && hotkey_name(id).is_some()
                    && seen.insert(id)
                {
                    out.push(id);
                }
            }
            MenuItem::Submenu { items, .. } => collect_menu_global_ids(items, seen, out),
            MenuItem::Literal(_)
            | MenuItem::LabelOnly { .. }
            | MenuItem::Heading { .. }
            | MenuItem::Separator
            | MenuItem::View(_) => {}
        }
    }
}

/// Returns Global command IDs in top-level menu bar order (deduplicated, excluding retired IDs).
pub fn menu_global_command_ids(menu_bar: &MenuBarModel) -> Vec<i32> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    for top in &menu_bar.menus {
        collect_menu_global_ids(&top.items, &mut seen, &mut out);
    }
    out
}

/// One visible row snapshot from [`ShortcutsEditor`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutEditorRow {
    pub raw_index: usize,
    pub text: String,
    pub name: String,
    pub accel: String,
    pub key: HotkeyKey,
    pub key_modified: bool,
    pub text_modified: bool,
    pub block: HiddenBlockState,
    pub in_block: bool,
    pub clashes: Vec<usize>,
}

/// Interactive conflict-aware, undoable editor backing Settings › Shortcuts.
#[derive(Default)]
pub struct ShortcutsEditor {
    list: HotkeyList,
    live: HotkeyMap,
}

impl ShortcutsEditor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn begin_options(&mut self, live: &HotkeyMap, menu_bar: &MenuBarModel) {
        self.live = live.clone();
        self.list = HotkeyList::new(live.clone());
        let order = HotkeyListOrder {
            menu: menu_global_command_ids(menu_bar),
            name_less: Some(Box::new(|a, b| natural_cmp(a, b) == Ordering::Less)),
        };
        self.list.build(&self.live, None, &order);
    }

    pub fn list_filtered(&self) -> bool {
        self.list.is_filtered()
    }

    pub fn filter_mode(&self) -> HotkeyFilterMode {
        self.list.filter_mode()
    }

    pub fn source_filter(&self) -> HotkeySourceFilter {
        self.list.source_filter()
    }

    pub fn conflicts_only(&self) -> bool {
        self.list.conflicts_only()
    }

    pub fn search_text(&self) -> &str {
        self.list.search_text()
    }

    pub fn filter(&mut self, mode: HotkeyFilterMode) {
        self.list.filter(mode);
    }

    pub fn filter_source(&mut self, source: HotkeySourceFilter) {
        self.list.filter_source(source);
    }

    pub fn filter_conflicts(&mut self, on: bool) {
        self.list.filter_conflicts(on);
    }

    pub fn search(&mut self, query: impl Into<String>, names: Rc<ShortcutNames>) {
        self.list
            .search(query, Some(Box::new(move |row| names.searched(row))));
    }

    pub fn top_block(&self) -> HiddenBlockState {
        self.list.hidden_block(-1)
    }

    pub fn toggle_block(&mut self, position: isize) {
        self.list.toggle_block(position);
    }

    pub fn rows(&self) -> Vec<ShortcutEditorRow> {
        let shown = self.list.shown();
        shown
            .into_iter()
            .enumerate()
            .map(|(pos, raw_index)| {
                let row = self.list.row(raw_index);
                ShortcutEditorRow {
                    raw_index,
                    text: row.text.clone(),
                    name: row.name.clone(),
                    accel: row.accel.clone(),
                    key: row.key,
                    key_modified: row.key_modified,
                    text_modified: row.text_modified,
                    block: self.list.hidden_block(pos as isize),
                    in_block: row.visible == 2,
                    clashes: if self.list.conflicts_only() {
                        self.list.clashes(raw_index)
                    } else {
                        Vec::new()
                    },
                }
            })
            .collect()
    }

    /// The built-in command that runs instead of a macro or plugin command on `accel`.
    pub fn taker_of(&self, accel: &str) -> Option<&HotkeyListRow> {
        self.list_rows().find(|row| {
            let everywhere = match row.key.window {
                HotkeyWindow::Global => row.key.id < FIRST_SCRIPT_HOTKEY_ID,
                HotkeyWindow::Video => row.key.id == VIDEO_PLAY_PAUSE_ID,
                _ => false,
            };
            everywhere && same_chord(&row.accel, accel)
        })
    }

    /// Every row in list order, whatever the filters and the search hide.
    pub fn list_rows(&self) -> impl Iterator<Item = &HotkeyListRow> {
        (0..self.list.row_count()).map(|index| self.list.row(index))
    }

    pub fn list_row(&self, raw_index: usize) -> &HotkeyListRow {
        self.list.row(raw_index)
    }

    pub fn selected(&self) -> Option<usize> {
        self.list
            .selection()
            .and_then(|raw| self.list.find_shown(raw))
    }

    pub fn select(&mut self, position: Option<usize>) {
        self.list.select_shown(position);
    }

    pub fn selected_raw_index(&self) -> Option<usize> {
        self.list.selection()
    }

    pub fn selected_row(&self) -> Option<ShortcutEditorRow> {
        let pos = self.selected()?;
        self.rows().into_iter().nth(pos)
    }

    pub fn selected_offers_windows(&self) -> bool {
        self.selected_raw_index()
            .is_some_and(|raw| self.list.map_offers_windows(raw))
    }

    pub fn map_conflict(&mut self, accel: &str, window: HotkeyWindow) -> Option<HotkeyConflict> {
        let raw = self.selected_raw_index()?;
        self.list.map_conflict(raw, accel, window, &self.live)
    }

    pub fn map(&mut self, accel: &str, window: HotkeyWindow, answer: HotkeyAnswer) -> bool {
        let Some(raw) = self.selected_raw_index() else {
            return false;
        };
        let before = self.snapshot_current_map();
        self.list.map(raw, accel, window, answer, &self.live);
        self.snapshot_current_map() != before
    }

    pub fn restore_selected(&mut self) -> bool {
        let Some(raw) = self.selected_raw_index() else {
            return false;
        };
        self.list.reset(raw, &self.live);
        true
    }

    pub fn remove_selected(&mut self) -> bool {
        let Some(raw) = self.selected_raw_index() else {
            return false;
        };
        self.list.remove(raw, &self.live);
        true
    }

    pub fn undo(&mut self) -> bool {
        if !self.list.can_undo() {
            return false;
        }
        self.list.undo();
        true
    }

    pub fn redo(&mut self) -> bool {
        if !self.list.can_redo() {
            return false;
        }
        self.list.redo();
        true
    }

    pub fn commit(&mut self) -> Option<HotkeyMap> {
        let next = self.list.commit()?;
        self.live = next.clone();
        Some(next)
    }

    pub fn snapshot_current_map(&self) -> HotkeyMap {
        let mut out = HotkeyMap::new();
        for idx in 0..self.list.row_count() {
            let row = self.list.row(idx);
            if !row.accel.is_empty() {
                out.insert(
                    row.key,
                    hikari_shell::keymap_data::Hotkey {
                        name: row.name.clone(),
                        accel: row.accel.clone(),
                    },
                );
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_i18n::I18n;
    use hikari_shell::default_menu_bar;
    use hikari_shell::keymap_data::default_hotkeys;

    #[test]
    fn every_built_in_row_has_a_group_and_the_groups_never_split() {
        let i18n = I18n::bundled();
        let menu_bar = default_menu_bar();
        let groups = ShortcutGroups::build(&menu_bar, |id| i18n.get(id).into_owned());
        let mut editor = ShortcutsEditor::new();
        editor.begin_options(&default_hotkeys(), &menu_bar);

        let mut order = Vec::new();
        for row in editor.rows() {
            let group = groups.group_of(row.key).expect(&row.text);
            if order.last() != Some(&group) {
                assert!(!order.contains(&group), "{} is split", groups.title(group));
                order.push(group);
            }
        }
        let global: Vec<&str> = order.iter().map(|&g| groups.title(g)).take(9).collect();
        assert_eq!(
            global,
            [
                "File",
                "Edit",
                "Subtitles",
                "Video",
                "Audio",
                "Automation",
                "View",
                "Help",
                "Files and session"
            ]
        );
    }
}
