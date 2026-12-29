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

pub fn panel_show_command(panel: &str) -> String {
    format!("VIEW_PANEL_SHOW:{panel}")
}

pub fn panel_float_command(panel: &str) -> String {
    format!("VIEW_PANEL_FLOAT:{panel}")
}

pub fn panel_close_command(panel: &str) -> String {
    format!("VIEW_PANEL_CLOSE:{panel}")
}
