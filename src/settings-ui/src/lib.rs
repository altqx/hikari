#![forbid(unsafe_code)]

mod appearance_page;
mod catalogue_text;
mod column;
mod control_specs;
pub mod dialog;
mod discord_page;
mod file_notices;
mod landing;
mod legacy_section;
mod menus;
mod open_notices;
mod output_devices;
mod own_rows;
mod page_tree;
pub mod panel;
mod project_ai_keys;
mod project_pages;
mod qt_page;
mod questions;
mod renderers;
mod section_views;
pub mod shortcuts;
pub mod shortcuts_page;
pub mod sidebar;
mod spelling_page;
pub mod sync;
mod typed_fields;

pub use catalogue_text::catalogue_text;
pub use dialog::{
    ACCOUNT_SETTINGS_PAGE_ID, open_account_settings, open_settings_dialog, open_settings_page,
    open_shortcut_settings,
};
pub use discord_page::{DiscordPreview, DiscordSettingsHost};
pub use panel::{
    SETTINGS_COMMAND_ID, SETTINGS_LINK_HOST, SETTINGS_PANEL_NAME, SettingsLinkTarget,
    SettingsPanelRegistration, SettingsPanelView, VisibleSettingRow, register_settings_ui,
};
pub use project_ai_keys::{ProjectKeyProvider, ProjectKeyProviders};
pub use renderers::{SubtitleRenderers, subtitle_renderers};
pub use shortcuts::{
    ScriptName, ShortcutEditorRow, ShortcutGroups, ShortcutNames, ShortcutsEditor,
    menu_global_command_ids,
};
pub use shortcuts_page::{ShortcutArea, ShortcutItem, ShortcutsPageView};
pub use sidebar::{
    SIDEBAR_ACTIVE_PILL_INSET_Y_PX, SIDEBAR_ACTIVE_PILL_WIDTH_PX, SIDEBAR_CHEVRON_GAP_PX,
    SIDEBAR_CHEVRON_WIDTH_PX, SIDEBAR_CHILD_INDENT_STEP_PX, SIDEBAR_ICON_GAP_PX,
    SIDEBAR_ICON_WIDTH_PX, SIDEBAR_PARENT_LABEL_X_PX, SIDEBAR_ROW_HEIGHT_PX,
    SIDEBAR_ROW_INSET_X_PX, SIDEBAR_ROW_PAD_X_PX, SIDEBAR_ROW_PAD_Y_PX, SIDEBAR_ROW_RADIUS_PX,
    SIDEBAR_WIDTH_PX, SidebarEntry, SidebarEntryKind, SidebarRowGeometry, build_sidebar_entries,
    builtin_page_has_sections, builtin_page_order, compute_sidebar_geometry, parent_page_of,
};
pub use sync::{
    FontUpdateState, SystemColorScheme, apply_settings_to_app, apply_validated_settings,
    install_settings_live_sync, resolve_theme_from_settings, title_bar_look,
};
