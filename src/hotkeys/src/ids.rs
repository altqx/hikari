use std::collections::BTreeMap;

use crate::data::{
    AUDIO_DEFAULTS, AUDIO_ORDER, EDITOR_ORDER, GLOBAL_ORDER, GRID_ORDER, HOTKEY_ACTIONS,
    HOTKEY_FTL_IDS, HOTKEY_NAMES, HOTKEY_SYMBOLS_BY_ID, HotkeyActionDef, HotkeyDefaultDef,
    MAIN_DEFAULTS, NODE_GRAPH_ORDER, VIDEO_ORDER,
};

pub const HOTKEY_WINDOWS: usize = 6;
pub const AUDIO_COMMIT_ALT_ID: i32 = 1000;
pub const AUDIO_COMMIT_ID: i32 = 1010;
pub const AUDIO_NEXT_ID: i32 = 1014;
pub const VIDEO_PLAY_PAUSE_ID: i32 = 2000;
pub const VIDEO_5_SECONDS_BACKWARD_ID: i32 = 2003;
pub const EDITOR_FIRST_ID: i32 = 3000;
pub const EDITOR_TAG_BUTTON_1_ID: i32 = 3100;
pub const EDITOR_TAG_BUTTON_20_ID: i32 = 3119;
pub const GRID_FIRST_ID: i32 = 4001;
pub const GRID_FILTER_IGNORE_IN_ACTIONS_ID: i32 = 4546;
pub const GLOBAL_FIRST_ID: i32 = 5000;
pub const GLOBAL_QUIT_ID: i32 = 5108;
pub const GLOBAL_CLOSE_WINDOW_ID: i32 = 5263;
pub const NODE_GRAPH_FIRST_ID: i32 = 6000;
pub const NODE_GRAPH_LAST_ID: i32 = 6999;
pub const LEGACY_HOTKEY_ACTIONS: usize = 243;
pub const FIRST_SCRIPT_HOTKEY_ID: i32 = 30100;
pub const PLUGIN_COMMAND_PREFIX: &str = "plugin.";

/// Scope in which a keyboard shortcut is active.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(usize)]
pub enum HotkeyWindow {
    #[default]
    Global = 0,
    Grid = 1,
    Editor = 2,
    Video = 3,
    Audio = 4,
    NodeGraph = 5,
}

impl HotkeyWindow {
    pub const ALL: [Self; HOTKEY_WINDOWS] = [
        Self::Global,
        Self::Grid,
        Self::Editor,
        Self::Video,
        Self::Audio,
        Self::NodeGraph,
    ];

    pub const fn index(self) -> usize {
        self as usize
    }

    pub const fn toml_table_name(self) -> &'static str {
        match self {
            Self::Global => "global",
            Self::Grid => "grid",
            Self::Editor => "editor",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::NodeGraph => "nodeGraph",
        }
    }

    pub fn from_toml_table_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|w| w.toml_table_name() == name)
    }

    pub const fn letter(self) -> char {
        match self {
            Self::Global => 'G',
            Self::Grid => 'S',
            Self::Editor => 'E',
            Self::Video => 'V',
            Self::Audio => 'A',
            Self::NodeGraph => 'N',
        }
    }

    pub const fn from_letter(letter: char) -> Option<Self> {
        match letter {
            'G' => Some(Self::Global),
            'S' => Some(Self::Grid),
            'E' => Some(Self::Editor),
            'V' => Some(Self::Video),
            'A' => Some(Self::Audio),
            'N' => Some(Self::NodeGraph),
            _ => None,
        }
    }

    pub const fn display_name(self) -> &'static str {
        match self {
            Self::Global => "Global",
            Self::Grid => "Subtitles",
            Self::Editor => "Editor",
            Self::Video => "Video",
            Self::Audio => "Audio",
            Self::NodeGraph => "Node graph",
        }
    }

    pub const fn fluent_id(self) -> &'static str {
        match self {
            Self::Global => "hotkeys-global-shortcut",
            Self::Grid => "hotkeys-grid-shortcut",
            Self::Editor => "hotkeys-line-editor-shortcut",
            Self::Video => "hotkeys-video-shortcut",
            Self::Audio => "hotkeys-audio-shortcut",
            Self::NodeGraph => "hotkeys-node-graph-shortcut",
        }
    }

    pub const fn order(self) -> &'static [i32] {
        match self {
            Self::Global => GLOBAL_ORDER,
            Self::Grid => GRID_ORDER,
            Self::Editor => EDITOR_ORDER,
            Self::Video => VIDEO_ORDER,
            Self::Audio => AUDIO_ORDER,
            Self::NodeGraph => NODE_GRAPH_ORDER,
        }
    }
}

/// Unique key for a shortcut binding: `(command id, window scope)`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct HotkeyKey {
    pub id: i32,
    pub window: HotkeyWindow,
}

impl Ord for HotkeyKey {
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        self.window
            .cmp(&other.window)
            .then_with(|| self.id.cmp(&other.id))
    }
}

impl PartialOrd for HotkeyKey {
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyBinding {
    pub window: HotkeyWindow,
    pub action: String,
    pub legacy_id: Option<i32>,
    pub accel: String,
}

pub const fn hotkey_actions() -> &'static [HotkeyActionDef] {
    HOTKEY_ACTIONS
}

pub const fn main_default_hotkeys() -> &'static [HotkeyDefaultDef] {
    MAIN_DEFAULTS
}

pub const fn audio_default_hotkeys() -> &'static [HotkeyDefaultDef] {
    AUDIO_DEFAULTS
}

pub fn hotkey_id_of(symbol: &str) -> Option<i32> {
    HOTKEY_ACTIONS
        .binary_search_by_key(&symbol, |a| a.symbol)
        .ok()
        .map(|idx| HOTKEY_ACTIONS[idx].id)
}

pub fn hotkey_symbol(id: i32) -> Option<&'static str> {
    HOTKEY_SYMBOLS_BY_ID
        .binary_search_by_key(&id, |entry| entry.0)
        .ok()
        .map(|idx| HOTKEY_SYMBOLS_BY_ID[idx].1)
}

pub fn hotkey_name(id: i32) -> Option<&'static str> {
    HOTKEY_NAMES
        .binary_search_by_key(&id, |entry| entry.0)
        .ok()
        .map(|idx| HOTKEY_NAMES[idx].1)
}

pub fn hotkey_ftl_id(id: i32) -> Option<&'static str> {
    HOTKEY_FTL_IDS
        .binary_search_by_key(&id, |entry| entry.0)
        .ok()
        .map(|idx| HOTKEY_FTL_IDS[idx].1)
}

pub fn hotkey_names() -> BTreeMap<i32, &'static str> {
    HOTKEY_NAMES.iter().copied().collect()
}

pub fn is_ai_command(symbol: &str) -> bool {
    symbol.ends_with("_AI") || symbol.contains("_AI_")
}

pub fn is_ai_command_id(id: i32) -> bool {
    hotkey_symbol(id).is_some_and(is_ai_command)
}

pub fn is_plugin_command(name: &str) -> bool {
    name.starts_with(PLUGIN_COMMAND_PREFIX)
}

/// Whether `name` is a source control command that isn't known to only show something.
pub fn changes_repository(name: &str) -> bool {
    const ONLY_SHOW: [&str; 12] = [
        "source_control.compare_rows_with",
        "source_control.line_history",
        "source_control.next_change",
        "source_control.open_changes",
        "source_control.open_on_site",
        "source_control.open_review_thread",
        "source_control.previous_change",
        "source_control.refresh",
        "source_control.settings",
        "source_control.show",
        "source_control.show_in_folder",
        "source_control.show_pull_requests",
    ];
    name.starts_with("source_control.") && !ONLY_SHOW.contains(&name)
}

/// Whether `name` is a source control command that talks to a Git server.
pub fn reaches_git_server(name: &str) -> bool {
    matches!(
        name.strip_prefix("source_control."),
        Some(
            "fetch"
                | "pull"
                | "pull_rebase"
                | "push"
                | "commit_and_push"
                | "clone"
                | "publish"
                | "create_pull_request"
        )
    )
}

pub const fn is_retired_hotkey(id: i32) -> bool {
    matches!(
        id,
        5012 | 5015 | 5020..=5024 | 5031..=5035 | 5039 | 5104 | 5109
    )
}

/// Reason a retired hotkey is dropped during import or profile load, if retired.
pub fn retired_hotkey_reason(id: i32) -> Option<&'static str> {
    match id {
        5015 => Some("retired: indexing runs automatically without a separate dialog"),
        5039 => Some("retired: each macro's shortcut is set in the Automation panel"),
        5104 => Some("retired: a dummy video brings its own silent audio"),
        5020 => Some("retired: Save as converts to ASS"),
        5021..=5024 => Some("retired: Export as writes a copy in that format"),
        5031..=5035 => {
            Some("retired: layout presets and saved layouts replace the View arrangements")
        }
        5109 => Some("retired: the editor is always shown, layouts replace the editor switch"),
        5012 => Some("retired: Fix minor errors (experimental) is removed"),
        _ => None,
    }
}

pub const fn hotkey_window_of(id: i32) -> HotkeyWindow {
    if id < VIDEO_PLAY_PAUSE_ID {
        HotkeyWindow::Audio
    } else if id < EDITOR_FIRST_ID {
        HotkeyWindow::Video
    } else if id < GRID_FIRST_ID - 1
        || (id >= EDITOR_TAG_BUTTON_1_ID && id <= EDITOR_TAG_BUTTON_20_ID)
    {
        HotkeyWindow::Editor
    } else if id < GLOBAL_FIRST_ID {
        HotkeyWindow::Grid
    } else if id >= NODE_GRAPH_FIRST_ID && id <= NODE_GRAPH_LAST_ID {
        HotkeyWindow::NodeGraph
    } else {
        HotkeyWindow::Global
    }
}

pub const fn hotkey_window_name(window: HotkeyWindow) -> &'static str {
    window.display_name()
}

pub const fn hotkey_order(window: HotkeyWindow) -> &'static [i32] {
    window.order()
}
