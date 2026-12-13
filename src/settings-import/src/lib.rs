#![forbid(unsafe_code)]

pub mod aegisub;
pub mod config;
pub mod controller;
pub mod decode;
pub mod plan;
pub mod store;
pub mod tables;
pub mod wizard;

pub use aegisub::{
    AegisubCommand, AegisubHotkey, AegisubHotkeyFile, accel_of_aegisub_keys, aegisub_commands,
    aegisub_window, read_aegisub_hotkey_file,
};
pub use config::{
    ConfigFile, ConfigRecord, TableMode, config_needs_conversion, convert_config_text,
    legacy_table, read_config_file,
};
pub use controller::{ControllerSignals, RootView, RowView, SettingsImportController};
pub use decode::{
    CURRENT_READ_BY, DecodedText, Interpretation, MAX_SOURCE_FILE_BYTES, ReadBy, TextEvidence,
    decode_settings_text, is_safe_relative_path, sha256_hex,
};
pub use hikari_hotkeys::{HotkeyFile, HotkeyRecord, read_hotkey_file};
pub use plan::{
    Destination, DestinationFile, Disposition, KnownSource, MAPPING_VERSION, MacroProblemFn,
    PathExistsFn, Plan, PlanOptions, PlanRow, Profile, Receipt, RendererInstalledFn, RowKind,
    SourceFile, SourceKind, apply_plan, build_plan, disposition_name, is_foreign_path,
    is_path_list_setting, is_path_setting, known_sources, profile_of, proposed_rows, receipt_of,
};
pub use store::{
    FailAtFn, Root, SettingsBackend, SettingsImportStore, SharedMacroProblemFn,
    SharedRendererInstalledFn, Snapshot, Step, StoreResult,
};
pub use tables::{
    ConfigAlias, NameAlias, audio_default_keys, colour_aliases, config_aliases, hotkey_aliases,
    is_retired_action, is_retired_option, main_default_keys, retired_action_reason,
    retired_option_reason, theme_colour_keys,
};
pub use wizard::{
    ImportRowFilter, ImportWizardModel, RemovedRulesNotice, check_removed_features_rules,
};
