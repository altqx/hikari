#![forbid(unsafe_code)]

pub mod apply;
pub mod apply_audit;
pub mod catalogue;
pub mod colour;
pub mod convert;
mod definitions;
pub mod files;
pub mod hub;
pub mod ids;
pub mod migrations;
pub mod options_dialog;
pub mod owned_file;
pub mod qt_import;
pub mod schema;
pub mod setting_link;
pub mod settings;
pub mod storage;
pub mod tiered_presets;
pub mod tiers;
pub mod user_folder;
pub mod value;

pub use apply::{
    APPEARANCE_SETTINGS, EXTRA_DIALOG_SETTINGS, GIVEN_HERE_ONLY, apply_settings_batch,
    settings_window_extras, valid_ai_sidebar_edge, valid_appearance_value, valid_title_bar,
};
pub use apply_audit::{
    ApplyAuditCounts, ApplyMode, SETTING_APPLY_AUDIT, SettingApplyAuditEntry, apply_notice_ftl,
    find_apply_audit, mode_counts, pending_counts_by_card,
};
pub use catalogue::{
    CATALOGUE_PAGES, CATALOGUE_ROWS, CATALOGUE_SECTIONS, CataloguePage, CatalogueRow,
    CatalogueSearchResult, CatalogueSection, PluginCatalogueRow, ResolvedCataloguePage,
    ResolvedCatalogueSection, catalogue_description, catalogue_label, catalogue_page_of,
    catalogue_pages, catalogue_projectable, catalogue_section_of, catalogue_section_title,
    catalogue_settings, catalogue_text_args, search_catalogue, section_shows_in_project,
    section_shows_in_yours,
};
pub use colour::parse_colour;
pub use convert::{convert, parse_integer};
pub use definitions::SETTING_DEFINITIONS;
pub use files::{
    AutomationHotkey, FORMAT_VERSION, FileStorage, FileStore, HotkeyOverride, Reloaded,
    SettingsFile, SharedFileStorage, file_of, load_project_file, load_project_toml,
};
pub use hub::{BindingId, Hub, WindowId};
pub use options_dialog::{
    OptionsBinding, OptionsControl, OptionsLists, OptionsOpening, OptionsPage, OptionsState,
    OutputDeviceChoice, OutputDeviceKind, choose_options_dialog_catalog, commit_options_dialog,
    find_options_binding, legacy_atoi, num_ctrl_value, open_options_dialog, options_binding_shown,
    options_bindings, options_catalog_to_load, options_conversion_fps, options_page_id,
    options_page_of_id, refresh_options_dialog_after_reset,
};
pub use owned_file::{
    Conversion, FOLDER_LOCK_NAME, FileLoad, FileProblem, FileState, FolderLock,
    MAX_OWNED_FILE_BYTES, ParseFailure, check_file_version, convert_once, line_column_at,
    load_owned_file, load_owned_file_in_place, read_owned_file, resolve_in_project,
    write_file_atomically, write_in_project,
};
pub use qt_import::{
    IniValue, QtImportOptions, QtImportOutcome, QtImportReport, import_qt_profile, migrate_qt_ini,
    parse_qt_ini,
};
pub use schema::{
    DefaultValue, NEVER_SYNC, SettingAccess, SettingDefinition, SettingDisposition, SettingGuard,
    SettingScope, UNREAD_SETTINGS, find_legacy_setting, find_setting, is_syncable_setting_id,
    project_may_set,
};
pub use setting_link::{SettingLink, parse_setting_link};
pub use settings::{Defaults, SetError, Settings};
pub use storage::{LayeredStorage, MemoryStorage, SettingsStorage, SharedStorage};
pub use tiered_presets::{
    NamedPreset, PresetsFile, TieredPresets, json_of, presets_of, presets_of_rows,
    remember_save_tier, remembered_save_tier, rows_of, tier_clash_suggestion, tier_from_text,
    tier_text,
};
pub use tiers::{
    ClashAction, ClashChoice, HasTierMark, Tier, TierMark, TierRule, TierStore, TieredName,
    combine_tiers, hide_by_name, items_in, landing_name, landing_name_by, mark_hidden,
    numbered_name, other_tier, other_tier_clash, project_path_of, resolve_by_name, resolve_item,
    send_to_other_tier, tier_end, tier_store, tier_stores, visible_items,
};
pub use user_folder::{
    MANIFEST_NAME, MoveReport, OldAppFolders, OldQtFolders, SeedReport, UserFolder, UserFolderEnv,
};
pub use value::{SettingType, SettingValue};
