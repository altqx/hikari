#![forbid(unsafe_code)]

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
