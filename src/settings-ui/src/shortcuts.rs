use std::cmp::Ordering;
use std::collections::BTreeSet;

use hikari_shell::keymap_data::{
    HiddenBlockState, HotkeyAnswer, HotkeyConflict, HotkeyFilterMode, HotkeyKey, HotkeyList,
    HotkeyListOrder, HotkeyMap, HotkeySourceFilter,
};
use hikari_shell::{
    HotkeyWindow, Keymap, MenuBarModel, MenuItem, display_shortcut, hotkey_ftl_id, hotkey_id_of,
    hotkey_name, hotkey_symbol, hotkey_window_of, is_retired_hotkey, parse_mnemonic,
};

#[derive(Debug, Clone, Copy)]
struct StaticGroupSpec {
    id: &'static str,
    title_ftl: &'static str,
    ids: &'static [i32],
}

const GLOBAL_OFF_MENU_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        id: "global.files-and-session",
        title_ftl: "hotkeys-group-files-and-session",
        ids: &[5301, 5155, 5154, 5221, 5222, 5223],
    },
    StaticGroupSpec {
        id: "global.editing-lines",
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
        id: "global.timing",
        title_ftl: "options-timing",
        ids: &[5167, 5158, 5159, 5304, 5305, 5300, 5215],
    },
    StaticGroupSpec {
        id: "global.view-panels-and-layouts",
        title_ftl: "hotkeys-group-view-panels-and-layouts",
        ids: &[5029],
    },
    StaticGroupSpec {
        id: "global.tools-and-automation",
        title_ftl: "hotkeys-group-tools-and-automation",
        ids: &[
            5283, 5284, 5252, 5253, 5251, 5248, 5247, 5245, 5246, 5249, 5250, 5254, 5243, 5242,
            5345,
        ],
    },
];

const GRID_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        id: "grid.insert",
        title_ftl: "options-insert",
        ids: &[4514, 4515, 4516, 4517, 4518, 4519],
    },
    StaticGroupSpec {
        id: "grid.duplicate-swap-and-move",
        title_ftl: "hotkeys-group-duplicate-swap-and-move",
        ids: &[4527, 4526, 4559, 4560],
    },
    StaticGroupSpec {
        id: "grid.join-and-group",
        title_ftl: "hotkeys-group-join-and-group",
        ids: &[4528, 4529, 4530, 4547],
    },
    StaticGroupSpec {
        id: "grid.split",
        title_ftl: "hotkeys-group-split",
        ids: &[4521, 4522, 4523, 4524, 4525, 4557, 4558],
    },
    StaticGroupSpec {
        id: "grid.times",
        title_ftl: "hotkeys-group-times",
        ids: &[4551, 4552, 4555, 4556],
    },
    StaticGroupSpec {
        id: "grid.copy-and-paste",
        title_ftl: "hotkeys-group-copy-and-paste",
        ids: &[4554, 4553, 4548, 4549, 4550],
    },
    StaticGroupSpec {
        id: "grid.select",
        title_ftl: "hotkeys-group-select",
        ids: &[4520],
    },
    StaticGroupSpec {
        id: "grid.filtering",
        title_ftl: "hotkeys-group-filtering",
        ids: &[
            4542, 4536, 4535, 4538, 4537, 4539, 4540, 4541, 4544, 4543, 4545, 4546,
        ],
    },
    StaticGroupSpec {
        id: "grid.preview",
        title_ftl: "options-preview",
        ids: &[4534],
    },
    StaticGroupSpec {
        id: "grid.columns",
        title_ftl: "options-columns",
        ids: &[
            4001, 4002, 4004, 4008, 4016, 4032, 4064, 4128, 4256, 4512, 4513,
        ],
    },
];

const EDITOR_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        id: "editor.apply",
        title_ftl: "hotkeys-group-apply",
        ids: &[3010, 3011, 3019, 3017, 3018],
    },
    StaticGroupSpec {
        id: "editor.original-line",
        title_ftl: "hotkeys-group-original-line",
        ids: &[3123, 3124, 3125],
    },
    StaticGroupSpec {
        id: "editor.split-at-cursor",
        title_ftl: "hotkeys-group-split-at-cursor",
        ids: &[3120, 3121, 3122],
    },
    StaticGroupSpec {
        id: "editor.formatting",
        title_ftl: "hotkeys-group-formatting",
        ids: &[3012, 3013, 3001, 3002, 3000, 3006, 3007, 3008, 3009, 3014],
    },
    StaticGroupSpec {
        id: "editor.insert-paste-and-complete",
        title_ftl: "hotkeys-group-insert-paste-and-complete",
        ids: &[3015, 3016, 3003, 3004, 3126, 3005],
    },
    StaticGroupSpec {
        id: "editor.place-runs",
        title_ftl: "hotkeys-group-place-runs",
        ids: &[3020, 3021, 3022, 3023, 3024, 3025, 3026, 3027, 3028, 3029],
    },
    StaticGroupSpec {
        id: "editor.tag-buttons",
        title_ftl: "options-tag-buttons",
        ids: &[
            3100, 3101, 3102, 3103, 3104, 3105, 3106, 3107, 3108, 3109, 3110, 3111, 3112, 3113,
            3114, 3115, 3116, 3117, 3118, 3119,
        ],
    },
];

const VIDEO_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        id: "video.playback",
        title_ftl: "options-playback",
        ids: &[
            2000, 2001, 2003, 2002, 2004, 2005, 2010, 2011, 2008, 2009, 2007, 2006, 2013,
        ],
    },
    StaticGroupSpec {
        id: "video.view",
        title_ftl: "options-view",
        ids: &[2012, 2021, 2015, 2014],
    },
    StaticGroupSpec {
        id: "video.capture",
        title_ftl: "hotkeys-group-capture",
        ids: &[2017, 2018, 2019, 2020, 2042, 2041],
    },
    StaticGroupSpec {
        id: "video.visual-tools",
        title_ftl: "hotkeys-group-visual-tools",
        ids: &[
            2022, 2023, 2024, 2025, 2026, 2027, 2033, 2028, 2029, 2030, 2031, 2032, 2043, 2044,
        ],
    },
    StaticGroupSpec {
        id: "video.vector-clip-tools",
        title_ftl: "hotkeys-group-vector-clip-tools",
        ids: &[2034, 2035, 2036, 2037, 2038, 2039, 2045, 2040, 2046],
    },
];

const AUDIO_GROUPS: &[StaticGroupSpec] = &[
    StaticGroupSpec {
        id: "audio.playback",
        title_ftl: "options-playback",
        ids: &[
            1011, 1001, 1012, 1002, 1015, 1016, 1017, 1018, 1020, 1021, 1019, 1022, 1031, 1032,
        ],
    },
    StaticGroupSpec {
        id: "audio.navigation",
        title_ftl: "hotkeys-group-navigation",
        ids: &[1013, 1003, 1014, 1004, 1024, 1023, 1025, 1033, 1034],
    },
    StaticGroupSpec {
        id: "audio.editing",
        title_ftl: "options-editing",
        ids: &[1010, 1000, 1035, 1026, 1027],
    },
    StaticGroupSpec {
        id: "audio.karaoke",
        title_ftl: "options-karaoke",
        ids: &[1028, 1029, 1030],
    },
];

const NODE_GRAPH_GROUPS: &[StaticGroupSpec] = &[StaticGroupSpec {
    id: "nodeGraph.node-graph",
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

/// Non-interactive heading row for a menu or command group in Settings › Shortcuts (`#1576`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutGroupHeader {
    pub id: String,
    pub window: HotkeyWindow,
    pub title: String,
    pub is_menu: bool,
}

/// One selectable/editable command row in Settings › Shortcuts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShortcutRow {
    pub id: Option<i32>,
    pub symbol: String,
    pub window: HotkeyWindow,
    pub group_id: String,
    pub name: String,
    pub accel: String,
    pub display_shortcut: String,
}

/// One visual item in the Settings › Shortcuts list: either a non-interactive group header or a command row.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShortcutListItem {
    Header(ShortcutGroupHeader),
    Command(ShortcutRow),
}

impl ShortcutListItem {
    pub fn is_header(&self) -> bool {
        matches!(self, Self::Header(_))
    }

    pub fn is_selectable(&self) -> bool {
        !self.is_header()
    }

    pub fn is_editable(&self) -> bool {
        !self.is_header()
    }

    pub fn header(&self) -> Option<&ShortcutGroupHeader> {
        match self {
            Self::Header(h) => Some(h),
            Self::Command(_) => None,
        }
    }

    pub fn command(&self) -> Option<&ShortcutRow> {
        match self {
            Self::Command(c) => Some(c),
            Self::Header(_) => None,
        }
    }
}

/// Extra macro or plugin shortcut row appended after a context's named commands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CustomShortcutRow {
    pub window: HotkeyWindow,
    pub symbol: String,
    pub name: String,
    pub accel: String,
}

/// Ordered, filterable Settings › Shortcuts model with `#1576` group headers per menu and per group.
#[derive(Debug, Clone, Default)]
pub struct ShortcutsListModel {
    groups: Vec<ShortcutGroupHeader>,
    commands: Vec<ShortcutRow>,
    context_filter: Option<HotkeyWindow>,
    search_query: String,
    visible_items: Vec<ShortcutListItem>,
    selected_item: Option<usize>,
    editing_item: Option<usize>,
}

impl ShortcutsListModel {
    /// Builds the `#1493`-ordered list with `#1576` headers for each menu bar menu and off-menu group.
    pub fn build(
        menu_bar: &MenuBarModel,
        keymap: &Keymap,
        custom_rows: &[CustomShortcutRow],
        translate: impl Fn(&str) -> String,
    ) -> Self {
        let mut groups = Vec::new();
        let mut commands = Vec::new();
        let mut seen_global = BTreeSet::new();

        for top in &menu_bar.menus {
            let group_id = format!("global.menu.{}", top.id);
            let raw_title = translate(top.label_ftl.as_ref());
            let title = parse_mnemonic(&raw_title).text.into_owned();
            let mut menu_ids = Vec::new();
            collect_menu_global_ids(&top.items, &mut seen_global, &mut menu_ids);
            if menu_ids.is_empty() {
                continue;
            }
            groups.push(ShortcutGroupHeader {
                id: group_id.clone(),
                window: HotkeyWindow::Global,
                title,
                is_menu: true,
            });
            for id in menu_ids {
                if let Some(row) =
                    build_named_row(id, HotkeyWindow::Global, &group_id, keymap, &translate)
                {
                    commands.push(row);
                }
            }
        }

        for window in HotkeyWindow::ALL {
            for spec in static_groups_for(window) {
                let group_id = spec.id.to_owned();
                let mut added_any = false;
                for &id in spec.ids {
                    if window == HotkeyWindow::Global && seen_global.contains(&id) {
                        continue;
                    }
                    if let Some(row) = build_named_row(id, window, &group_id, keymap, &translate) {
                        commands.push(row);
                        added_any = true;
                    }
                }
                if added_any {
                    groups.push(ShortcutGroupHeader {
                        id: group_id,
                        window,
                        title: translate(spec.title_ftl),
                        is_menu: false,
                    });
                }
            }

            let mut extras: Vec<&CustomShortcutRow> = custom_rows
                .iter()
                .filter(|row| row.window == window)
                .collect();
            extras.sort_by(|a, b| natural_cmp(&a.name, &b.name));
            if !extras.is_empty() {
                let group_id = format!("{}.macros-and-plugins", window.toml_table_name());
                groups.push(ShortcutGroupHeader {
                    id: group_id.clone(),
                    window,
                    title: translate("hotkeys-group-macros-and-plugins"),
                    is_menu: false,
                });
                for extra in extras {
                    let accel = keymap
                        .shortcut_for(&extra.symbol, Some(window))
                        .unwrap_or(extra.accel.as_str())
                        .to_owned();
                    let display = if accel.is_empty() {
                        String::new()
                    } else {
                        display_shortcut(&accel)
                    };
                    commands.push(ShortcutRow {
                        id: None,
                        symbol: extra.symbol.clone(),
                        window,
                        group_id: group_id.clone(),
                        name: extra.name.clone(),
                        accel,
                        display_shortcut: display,
                    });
                }
            }
        }

        let mut model = Self {
            groups,
            commands,
            context_filter: None,
            search_query: String::new(),
            visible_items: Vec::new(),
            selected_item: None,
            editing_item: None,
        };
        model.rebuild_visible();
        model
    }

    /// Total command rows across all contexts, excluding non-interactive headers (`#1576`).
    pub fn command_count(&self) -> usize {
        self.commands.len()
    }

    /// All ordered command rows across all contexts, excluding headers.
    pub fn commands(&self) -> &[ShortcutRow] {
        &self.commands
    }

    /// All group headers in `#1493` order.
    pub fn groups(&self) -> &[ShortcutGroupHeader] {
        &self.groups
    }

    /// Interleaved visible headers and command rows after context and search filtering.
    pub fn visible_items(&self) -> &[ShortcutListItem] {
        &self.visible_items
    }

    /// Count of visible command rows (never counts headers).
    pub fn visible_command_count(&self) -> usize {
        self.visible_items
            .iter()
            .filter(|item| !item.is_header())
            .count()
    }

    /// Count of visible group headers.
    pub fn visible_header_count(&self) -> usize {
        self.visible_items
            .iter()
            .filter(|item| item.is_header())
            .count()
    }

    pub fn context_filter(&self) -> Option<HotkeyWindow> {
        self.context_filter
    }

    pub fn search_query(&self) -> &str {
        &self.search_query
    }

    pub fn set_context_filter(&mut self, filter: Option<HotkeyWindow>) {
        if self.context_filter != filter {
            self.context_filter = filter;
            self.rebuild_visible();
        }
    }

    pub fn set_search_query(&mut self, query: impl Into<String>) {
        let query = query.into();
        if self.search_query != query {
            self.search_query = query;
            self.rebuild_visible();
        }
    }

    pub fn selected_item(&self) -> Option<usize> {
        self.selected_item
    }

    pub fn editing_item(&self) -> Option<usize> {
        self.editing_item
    }

    pub fn selected_command(&self) -> Option<&ShortcutRow> {
        self.selected_item
            .and_then(|idx| self.visible_items.get(idx))
            .and_then(ShortcutListItem::command)
    }

    /// Selects `index` only when it is a command row; headers cannot be selected (`#1576`).
    pub fn select_item(&mut self, index: usize) -> bool {
        if self
            .visible_items
            .get(index)
            .is_some_and(ShortcutListItem::is_selectable)
        {
            self.selected_item = Some(index);
            if self.editing_item != Some(index) {
                self.editing_item = None;
            }
            true
        } else {
            false
        }
    }

    /// Starts shortcut capture on `index` only when it is a command row; headers cannot be edited (`#1576`).
    pub fn begin_edit(&mut self, index: usize) -> bool {
        if self
            .visible_items
            .get(index)
            .is_some_and(ShortcutListItem::is_editable)
        {
            self.selected_item = Some(index);
            self.editing_item = Some(index);
            true
        } else {
            false
        }
    }

    pub fn cancel_edit(&mut self) {
        self.editing_item = None;
    }

    /// Moves keyboard selection to the next command row, skipping every group header (`#1576`).
    pub fn select_next(&mut self) -> Option<usize> {
        let start = self.selected_item.map_or(0, |idx| idx + 1);
        for idx in start..self.visible_items.len() {
            if self.visible_items[idx].is_selectable() {
                self.selected_item = Some(idx);
                self.editing_item = None;
                return Some(idx);
            }
        }
        self.selected_item
    }

    /// Moves keyboard selection to the previous command row, skipping every group header (`#1576`).
    pub fn select_previous(&mut self) -> Option<usize> {
        let end = self.selected_item.unwrap_or(self.visible_items.len());
        for idx in (0..end).rev() {
            if self.visible_items[idx].is_selectable() {
                self.selected_item = Some(idx);
                self.editing_item = None;
                return Some(idx);
            }
        }
        self.selected_item
    }

    fn rebuild_visible(&mut self) {
        let prev_symbol = self
            .selected_command()
            .map(|row| (row.window, row.symbol.clone()));
        let needle = self.search_query.trim().to_lowercase();

        self.visible_items.clear();
        for group in &self.groups {
            if let Some(filter) = self.context_filter
                && group.window != filter
            {
                continue;
            }
            let matching: Vec<&ShortcutRow> = self
                .commands
                .iter()
                .filter(|row| row.group_id == group.id && command_matches_search(row, &needle))
                .collect();
            if matching.is_empty() {
                continue;
            }
            self.visible_items
                .push(ShortcutListItem::Header(group.clone()));
            for row in matching {
                self.visible_items
                    .push(ShortcutListItem::Command(row.clone()));
            }
        }

        self.editing_item = None;
        self.selected_item = prev_symbol.and_then(|(win, sym)| {
            self.visible_items.iter().position(|item| {
                item.command()
                    .is_some_and(|c| c.window == win && c.symbol == sym)
            })
        });
        if self.selected_item.is_none() {
            self.selected_item = self
                .visible_items
                .iter()
                .position(ShortcutListItem::is_selectable);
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

fn build_named_row(
    id: i32,
    window: HotkeyWindow,
    group_id: &str,
    keymap: &Keymap,
    translate: &impl Fn(&str) -> String,
) -> Option<ShortcutRow> {
    if is_retired_hotkey(id) {
        return None;
    }
    let symbol = hotkey_symbol(id)?;
    let fallback_name = hotkey_name(id)?;
    let name = hotkey_ftl_id(id)
        .map(translate)
        .unwrap_or_else(|| fallback_name.to_owned());
    let accel = keymap
        .shortcut_for(symbol, Some(window))
        .unwrap_or_default()
        .to_owned();
    let display = if accel.is_empty() {
        String::new()
    } else {
        display_shortcut(&accel)
    };
    Some(ShortcutRow {
        id: Some(id),
        symbol: symbol.to_owned(),
        window,
        group_id: group_id.to_owned(),
        name,
        accel,
        display_shortcut: display,
    })
}

fn command_matches_search(row: &ShortcutRow, needle_lower: &str) -> bool {
    if needle_lower.is_empty() {
        return true;
    }
    row.name.to_lowercase().contains(needle_lower)
        || row.symbol.to_lowercase().contains(needle_lower)
        || row.accel.to_lowercase().contains(needle_lower)
        || row.display_shortcut.to_lowercase().contains(needle_lower)
}

/// Natural numeric-aware case-insensitive comparison (`"Macro 2"` before `"Macro 10"`).
pub fn natural_cmp(a: &str, b: &str) -> Ordering {
    let mut ai = a.chars().peekable();
    let mut bi = b.chars().peekable();
    loop {
        match (ai.peek().copied(), bi.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, Some(_)) => return Ordering::Less,
            (Some(_), None) => return Ordering::Greater,
            (Some(ac), Some(bc)) if ac.is_ascii_digit() && bc.is_ascii_digit() => {
                let an = take_digits(&mut ai);
                let bn = take_digits(&mut bi);
                let ord = compare_numeric_str(&an, &bn);
                if ord != Ordering::Equal {
                    return ord;
                }
            }
            (Some(ac), Some(bc)) => {
                ai.next();
                bi.next();
                let ord = ac.to_lowercase().cmp(bc.to_lowercase());
                if ord != Ordering::Equal {
                    return ord;
                }
            }
        }
    }
}

fn take_digits(iter: &mut std::iter::Peekable<std::str::Chars<'_>>) -> String {
    let mut out = String::new();
    while let Some(&c) = iter.peek() {
        if c.is_ascii_digit() {
            out.push(c);
            iter.next();
        } else {
            break;
        }
    }
    out
}

fn compare_numeric_str(a: &str, b: &str) -> Ordering {
    let at = a.trim_start_matches('0');
    let bt = b.trim_start_matches('0');
    at.len()
        .cmp(&bt.len())
        .then_with(|| at.cmp(bt))
        .then_with(|| a.len().cmp(&b.len()))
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
    pub display_shortcut: String,
    pub key: HotkeyKey,
    pub key_modified: bool,
    pub text_modified: bool,
    pub block: HiddenBlockState,
    pub in_block: bool,
    pub clashes: bool,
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

    pub fn search(&mut self, query: impl Into<String>) {
        self.list.search(query, None);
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
                let display = if row.accel.is_empty() {
                    String::new()
                } else {
                    display_shortcut(&row.accel)
                };
                ShortcutEditorRow {
                    raw_index,
                    shown_position: pos,
                    text: row.text.clone(),
                    name: row.name.clone(),
                    accel: row.accel.clone(),
                    display_shortcut: display,
                    key: row.key,
                    key_modified: row.key_modified,
                    text_modified: row.text_modified,
                    block: self.list.hidden_block(pos as isize),
                    in_block: row.visible == 2,
                    clashes: !self.list.clashes(raw_index).is_empty(),
                }
            })
            .collect()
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
    use hikari_shell::{default_menu_bar, hotkey_actions};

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
    fn every_non_retired_named_command_appears_once_without_inflating_count() {
        let i18n = I18n::bundled();
        let model =
            ShortcutsListModel::build(&default_menu_bar(), &Keymap::with_defaults(), &[], |id| {
                i18n.get(id).into_owned()
            });

        let expected: BTreeSet<i32> = hotkey_actions()
            .iter()
            .map(|a| a.id)
            .filter(|&id| !is_retired_hotkey(id) && hotkey_name(id).is_some())
            .collect();
        let actual: BTreeSet<i32> = model.commands().iter().filter_map(|r| r.id).collect();
        assert_eq!(actual, expected);
        assert_eq!(model.command_count(), expected.len());
        assert_eq!(model.visible_command_count(), expected.len());
        assert!(model.visible_header_count() >= 30);
    }

    #[test]
    fn natural_cmp_orders_numbers_numerically() {
        assert_eq!(natural_cmp("Macro 2", "Macro 10"), Ordering::Less);
        assert_eq!(natural_cmp("Macro 10", "Macro 2"), Ordering::Greater);
        assert_eq!(natural_cmp("macro 2", "Macro 2"), Ordering::Equal);
    }
}
