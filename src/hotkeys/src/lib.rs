#![forbid(unsafe_code)]

pub mod accel;
pub mod data;
pub mod ids;
pub mod legacy_import;
pub mod list;
pub mod map;
pub mod scripts;

pub use accel::{
    CaptureRefusal, HotkeyCapture, LegacyMacroBinding, accel_of_portable, alias_of_legacy_name,
    display_shortcut, invalid_hotkey_key, legacy_name_of, parse_legacy_script_hotkeys,
    portable_keys, qt_keys_of_accel, same_chord, shown_keys, split_accel_parts,
};
pub use data::{
    AUDIO_DEFAULTS, AUDIO_ORDER, EDITOR_ORDER, GLOBAL_ORDER, GRID_ORDER, HOTKEY_ACTIONS,
    HOTKEY_FTL_IDS, HOTKEY_NAMES, HotkeyActionDef, HotkeyDefaultDef, MAIN_DEFAULTS,
    NODE_GRAPH_ORDER, VIDEO_ORDER,
};
pub use ids::{
    AUDIO_COMMIT_ALT_ID, AUDIO_COMMIT_ID, AUDIO_NEXT_ID, EDITOR_TAG_BUTTON_1_ID,
    FIRST_SCRIPT_HOTKEY_ID, GLOBAL_CLOSE_WINDOW_ID, GLOBAL_QUIT_ID,
    GRID_FILTER_IGNORE_IN_ACTIONS_ID, GRID_FIRST_ID, HOTKEY_WINDOWS, HotkeyKey, HotkeyWindow,
    LEGACY_HOTKEY_ACTIONS, NODE_GRAPH_FIRST_ID, NODE_GRAPH_LAST_ID, PLUGIN_COMMAND_PREFIX,
    VIDEO_5_SECONDS_BACKWARD_ID, VIDEO_PLAY_PAUSE_ID, audio_default_hotkeys, changes_repository,
    hotkey_actions, hotkey_ftl_id, hotkey_id_of, hotkey_name, hotkey_names, hotkey_symbol,
    hotkey_window_of, is_ai_command, is_ai_command_id, is_plugin_command, is_retired_hotkey,
    main_default_hotkeys, reaches_git_server,
};
pub use legacy_import::{
    HotkeyFile, HotkeyRecord, MAX_LEGACY_HOTKEY_FILE_BYTES, hotkey_alias_of, imported_action_id,
    read_hotkey_file,
};
pub use list::{
    HiddenBlockState, HotkeyAnswer, HotkeyConflict, HotkeyFilterMode, HotkeyList, HotkeyListOrder,
    HotkeyListRow, HotkeyNowResult, HotkeySourceFilter, NameLessFn, RowSearchAlsoFn,
    map_hotkey_now, map_hotkey_now_conflict, natural_cmp,
};
pub use map::{
    Hotkey, HotkeyMap, RawHotkeyKey, default_hotkey, default_hotkeys, hotkey_label_number,
    hotkey_lines, labelled_action_id, load_default_hotkeys, read_hotkey_lines,
    read_hotkey_lines_for_platform, read_hotkey_lines_raw,
};
pub use scripts::{
    CustomShortcutKind, LegacyScriptImport, MacroProblem, RegisteredMacroCommand,
    RegisteredPluginCommand, SavedScriptBinding, ScriptCommandEntry, ScriptShortcutRegistry,
    TakenDefault, UnusableMacro,
};
