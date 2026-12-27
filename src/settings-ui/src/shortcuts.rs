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

#[derive(Debug, Clone, Copy)]
struct StaticGroupSpec {
    title_ftl: &'static str,
    ids: &'static [i32],
}

const GLOBAL_OFF_MENU_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        title_ftl: "hotkeys-group-files-and-session",
        ids: &[5301, 5155, 5154, 5221, 5222, 5223],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-editing-lines",
        ids: &[
            5150, 5151, 5166, 5156, 5157, 5357, 5152, 5153, 5359, 5360, 5266, 5267, 5282, 5271,
            5272, 5273, 5274, 5275, 5276, 5277, 5278, 5279, 5280, 5281, 5307, 5306, 5309, 5308,
            5311, 5310, 5313, 5312, 5315, 5314, 5317, 5316, 5285, 5286, 5287, 5288, 5289, 5290,
            5291, 5292, 5293, 5294, 5295, 5296, 5297, 5298, 5299, 5334, 5335, 5303, 5336, 5168,
            5373,
        ],
    },
    StaticGroupSpec {
        title_ftl: "options-generated-lines",
        ids: &[5401, 5402, 5422, 5403, 5404, 5411],
    },
    StaticGroupSpec {
        title_ftl: "options-timing",
        ids: &[5167, 5158, 5159, 5304, 5305, 5300, 5215],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-view-panels-and-layouts",
        ids: &[5029, 5398, 5395, 5396, 5397, 5399],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-tools-and-automation",
        ids: &[
            5283, 5284, 5252, 5253, 5251, 5248, 5247, 5245, 5246, 5249, 5250, 5254, 5243, 5242,
            5345,
        ],
    },
    StaticGroupSpec {
        title_ftl: "source-control-panel-title",
        ids: &[
            5379, 5380, 5381, 5382, 5383, 5384, 5385, 5386, 5387, 5388, 5389, 5390, 5391, 5392,
            5393,
        ],
    },
];

const GRID_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        title_ftl: "options-insert",
        ids: &[4514, 4515, 4516, 4517, 4518, 4519],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-duplicate-swap-and-move",
        ids: &[4527, 4526, 4559, 4560],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-join-and-group",
        ids: &[4528, 4529, 4530, 4547],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-split",
        ids: &[4521, 4522, 4523, 4524, 4525, 4557, 4558],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-times",
        ids: &[4551, 4552, 4555, 4556],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-copy-and-paste",
        ids: &[4554, 4553, 4548, 4549, 4550],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-select",
        ids: &[4520],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-filtering",
        ids: &[
            4542, 4536, 4535, 4538, 4537, 4539, 4540, 4541, 4544, 4543, 4545, 4546,
        ],
    },
    StaticGroupSpec {
        title_ftl: "options-preview",
        ids: &[4534],
    },
    StaticGroupSpec {
        title_ftl: "options-columns",
        ids: &[
            4001, 4002, 4004, 4008, 4016, 4032, 4064, 4128, 4256, 4512, 4513,
        ],
    },
    StaticGroupSpec {
        title_ftl: "source-control-panel-title",
        ids: &[4561, 4562],
    },
];

const EDITOR_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        title_ftl: "hotkeys-group-apply",
        ids: &[3010, 3011, 3019, 3017, 3018],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-original-line",
        ids: &[3123, 3124, 3125],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-split-at-cursor",
        ids: &[3120, 3121, 3122],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-formatting",
        ids: &[3012, 3013, 3001, 3002, 3000, 3006, 3007, 3008, 3009, 3014],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-insert-paste-and-complete",
        ids: &[3015, 3016, 3003, 3004, 3126, 3005],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-place-runs",
        ids: &[3020, 3021, 3022, 3023, 3024, 3025, 3026, 3027, 3028, 3029],
    },
    StaticGroupSpec {
        title_ftl: "options-display",
        ids: &[3127, 3128, 3129],
    },
    StaticGroupSpec {
        title_ftl: "options-tag-buttons",
        ids: &[
            3100, 3101, 3102, 3103, 3104, 3105, 3106, 3107, 3108, 3109, 3110, 3111, 3112, 3113,
            3114, 3115, 3116, 3117, 3118, 3119,
        ],
    },
];

const VIDEO_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        title_ftl: "options-playback",
        ids: &[
            2000, 2001, 2003, 2002, 2004, 2005, 2010, 2011, 2008, 2009, 2007, 2006, 2013, 2047,
        ],
    },
    StaticGroupSpec {
        title_ftl: "options-view",
        ids: &[2012, 2021, 2015, 2014],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-capture",
        ids: &[2017, 2018, 2019, 2020, 2042, 2041],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-visual-tools",
        ids: &[
            2022, 2023, 2024, 2025, 2026, 2027, 2033, 2028, 2029, 2030, 2031, 2032, 2043, 2044,
        ],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-vector-clip-tools",
        ids: &[2034, 2035, 2036, 2037, 2038, 2039, 2045, 2040, 2046],
    },
];

const AUDIO_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        title_ftl: "options-playback",
        ids: &[
            1011, 1001, 1012, 1002, 1015, 1016, 1017, 1018, 1020, 1021, 1019, 1022, 1031, 1032,
        ],
    },
    StaticGroupSpec {
        title_ftl: "hotkeys-group-navigation",
        ids: &[1013, 1003, 1014, 1004, 1024, 1023, 1025, 1033, 1034],
    },
    StaticGroupSpec {
        title_ftl: "options-editing",
        ids: &[1010, 1000, 1035, 1026, 1027],
    },
    StaticGroupSpec {
        title_ftl: "options-karaoke",
        ids: &[1028, 1029, 1030],
    },
];

const NODE_GRAPH_GROUPS: &[StaticGroupSpec] = &[StaticGroupSpec {
    title_ftl: "hotkeys-node-graph",
    ids: &[
        6001, 6002, 6003, 6004, 6005, 6006, 6007, 6008, 6009, 6010, 6011, 6012, 6013, 6014, 6015,
        6016, 6017, 6018, 6019, 6020, 6021, 6022, 6023, 6024, 6025, 6026, 6027, 6028, 6029,
    ],
}];

fn static_groups_for(window: HotkeyWindow) -> &'static [StaticGroupSpec] {
    match window {
        HotkeyWindow::Global => GLOBAL_OFF_MENU_GROUPS,
        HotkeyWindow::Grid => GRID_GROUPS,
        HotkeyWindow::Editor => EDITOR_GROUPS,
        HotkeyWindow::Video => VIDEO_GROUPS,
        HotkeyWindow::Audio => AUDIO_GROUPS,
        HotkeyWindow::NodeGraph => NODE_GRAPH_GROUPS,
    }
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
        for spec in HotkeyWindow::ALL.into_iter().flat_map(static_groups_for) {
            out.add(translate(spec.title_ftl), spec.ids);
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
    pub shown_position: usize,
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
    active: bool,
}

impl ShortcutsEditor {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn begin_options(&mut self, live: &HotkeyMap, menu_bar: &MenuBarModel) {
        self.live = live.clone();
        self.list = HotkeyList::new(live.clone());
        let order = HotkeyListOrder {
            menu: menu_global_command_ids(menu_bar),
            name_less: Some(Box::new(|a, b| natural_cmp(a, b) == Ordering::Less)),
        };
        self.list.build(&self.live, None, &order);
        self.active = true;
    }

    pub fn add_script_rows(&mut self, extra: &HotkeyMap) {
        if self.active {
            self.list.add_rows(extra);
        }
    }

    pub fn live_map(&self) -> &HotkeyMap {
        &self.live
    }

    pub fn working_map(&self) -> &HotkeyMap {
        self.list.copy_map()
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
                    shown_position: pos,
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

    pub fn row_by_text(&self, text: &str) -> Option<ShortcutEditorRow> {
        self.rows().into_iter().find(|row| row.text == text)
    }

    pub fn position_by_text(&self, text: &str) -> Option<usize> {
        self.rows().into_iter().position(|row| row.text == text)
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

    pub fn selected_map_name(&self) -> Option<&str> {
        let raw = self.selected_raw_index()?;
        Some(self.list.map_name(raw))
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

    pub fn can_undo(&self) -> bool {
        self.list.can_undo()
    }

    pub fn can_redo(&self) -> bool {
        self.list.can_redo()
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

    pub fn reset_all(&mut self) {
        self.list.reset_all(&self.live);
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
    fn static_groups_concatenate_to_exact_shell_order_for_every_context() {
        for window in HotkeyWindow::ALL {
            let grouped: Vec<i32> = static_groups_for(window)
                .iter()
                .flat_map(|spec| spec.ids.iter().copied())
                .collect();
            assert_eq!(
                grouped.as_slice(),
                window.order(),
                "group slices for {window:?} drifted from HotkeyWindow::order()"
            );
        }
    }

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
