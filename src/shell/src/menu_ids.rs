//! Command ids behind the View > Layout and View > Panels rows and the panel `⋯` menu.
//! qt-final drives these through QML actions with no hotkey id; the app registers handlers.

pub const VIEW_LAYOUT_EDITING: &str = "VIEW_LAYOUT_EDITING";
pub const VIEW_LAYOUT_TIMING: &str = "VIEW_LAYOUT_TIMING";
pub const VIEW_LAYOUT_TRANSLATION: &str = "VIEW_LAYOUT_TRANSLATION";
pub const VIEW_LAYOUT_TYPESETTING: &str = "VIEW_LAYOUT_TYPESETTING";
pub const VIEW_LAYOUT_KARAOKE: &str = "VIEW_LAYOUT_KARAOKE";

/// `(command id, preset name)` in qt-final's LayoutMenu order.
pub const LAYOUT_PRESET_COMMANDS: [(&str, &str); 5] = [
    (VIEW_LAYOUT_EDITING, "Editing"),
    (VIEW_LAYOUT_TIMING, "Timing"),
    (VIEW_LAYOUT_TRANSLATION, "Translation"),
    (VIEW_LAYOUT_TYPESETTING, "Typesetting"),
    (VIEW_LAYOUT_KARAOKE, "Karaoke"),
];

pub const EDIT_SET_UP_AGENT: &str = "EDIT_SET_UP_AGENT";

pub const VIEW_LAYOUT_SAVE_AS: &str = "VIEW_LAYOUT_SAVE_AS";
pub const VIEW_LAYOUT_RESET: &str = "VIEW_LAYOUT_RESET";
pub const VIEW_LAYOUT_RESTORE_PREVIOUS: &str = "VIEW_LAYOUT_RESTORE_PREVIOUS";
pub const VIEW_LAYOUT_MANAGE: &str = "VIEW_LAYOUT_MANAGE";
pub const VIEW_RESET_SIDE_BARS: &str = "VIEW_RESET_SIDE_BARS";

pub const PANEL_MENU_MOVE: &str = "PANEL_MENU_MOVE";
pub const PANEL_MENU_TO_LEFT_SIDE_BAR: &str = "PANEL_MENU_TO_LEFT_SIDE_BAR";
pub const PANEL_MENU_TO_RIGHT_SIDE_BAR: &str = "PANEL_MENU_TO_RIGHT_SIDE_BAR";
pub const PANEL_MENU_OUT_OF_SIDE_BAR: &str = "PANEL_MENU_OUT_OF_SIDE_BAR";
pub const PANEL_MENU_SIDE_BAR_LEFT: &str = "PANEL_MENU_SIDE_BAR_LEFT";
pub const PANEL_MENU_SIDE_BAR_RIGHT: &str = "PANEL_MENU_SIDE_BAR_RIGHT";
pub const PANEL_MENU_TAB_LEFT: &str = "PANEL_MENU_TAB_LEFT";
pub const PANEL_MENU_TAB_RIGHT: &str = "PANEL_MENU_TAB_RIGHT";
pub const PANEL_MENU_FLOAT: &str = "PANEL_MENU_FLOAT";
pub const PANEL_MENU_CLOSE: &str = "PANEL_MENU_CLOSE";
pub const FLOATING_WINDOW_DOCK: &str = "FLOATING_WINDOW_DOCK";
pub const FLOATING_WINDOW_CLOSE: &str = "FLOATING_WINDOW_CLOSE";

/// Dock panel names listed in View > Panels, in qt-final's `panelMenuGroups` order.
pub const VIEW_PANEL_IDS: [&str; 22] = [
    "video",
    "audio",
    "grid",
    "Editor",
    "Original",
    "Reference",
    "timing",
    "Postprocessor",
    "History",
    "search",
    "spellchecker",
    "styles",
    "qc_notes",
    "hikari.templateEditor",
    "hikari.automation",
    "explorer",
    "Log",
    "Review",
    "agent",
    "NodeGraph",
    "NodeInspector",
    "NodeSources",
];

pub fn panel_show_command(panel: &str) -> String {
    format!("VIEW_PANEL_SHOW:{panel}")
}

pub fn panel_float_command(panel: &str) -> String {
    format!("VIEW_PANEL_FLOAT:{panel}")
}

pub fn panel_close_command(panel: &str) -> String {
    format!("VIEW_PANEL_CLOSE:{panel}")
}
