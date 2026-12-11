#![forbid(unsafe_code)]

pub mod apply;
pub mod catalogue;
pub mod colour;
pub mod convert;
mod definitions;
pub mod files;
pub mod hub;
pub mod ids;
pub mod migrations;
pub mod owned_file;
pub mod qt_import;
pub mod schema;
pub mod settings;
pub mod storage;
pub mod user_folder;
pub mod value;

pub use apply::{
    APPEARANCE_SETTINGS, EXTRA_DIALOG_SETTINGS, apply_settings_batch, settings_window_extras,
    valid_ai_sidebar_edge, valid_appearance_value, valid_title_bar,
};
pub use catalogue::{
    CATALOGUE_PAGES, CATALOGUE_ROWS, CATALOGUE_SECTIONS, CataloguePage, CatalogueRow,
    CatalogueSearchResult, CatalogueSection, PluginCatalogueRow, ResolvedCataloguePage,
    ResolvedCatalogueSection, catalogue_description, catalogue_label, catalogue_page_of,
    catalogue_pages, catalogue_projectable, catalogue_section_of, catalogue_section_title,
    catalogue_settings, search_catalogue, section_shows_in_project, section_shows_in_yours,
};
pub use colour::parse_colour;
pub use convert::{convert, parse_integer};
pub use definitions::SETTING_DEFINITIONS;
pub use files::{
    AutomationHotkey, FORMAT_VERSION, FileStorage, FileStore, HotkeyOverride, Reloaded,
    SettingsFile, file_of, load_project_file, load_project_toml,
};
pub use hub::{BindingId, Hub, WindowId};
pub use owned_file::{
    Conversion, FileLoad, FileProblem, FileState, ParseFailure, check_file_version, convert_once,
    line_column_at, load_owned_file, read_owned_file, write_file_atomically,
};
pub use qt_import::{
    IniValue, QtImportOptions, QtImportOutcome, QtImportReport, import_qt_profile, migrate_qt_ini,
    parse_qt_ini,
};
pub use schema::{
    DefaultValue, SettingDefinition, SettingDisposition, SettingScope, UNREAD_SETTINGS,
    find_legacy_setting, find_setting, project_may_set,
};
pub use settings::{Defaults, SetError, Settings};
pub use storage::{LayeredStorage, MemoryStorage, SettingsStorage, SharedStorage};
pub use user_folder::{OldQtFolders, UserFolder, UserFolderEnv};
pub use value::{SettingType, SettingValue};
