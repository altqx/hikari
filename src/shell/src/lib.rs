#![forbid(unsafe_code)]

pub mod adapters;
pub mod commands;
pub mod crash_scrub;
pub mod file_dialog;
pub mod fonts;
pub mod keymap;
pub mod keymap_data;
pub mod launch;
pub mod menu_bar;
pub mod menu_data;
pub mod overlays;
pub mod panel;
pub mod status_bar;
pub mod theme_bridge;

pub use adapters::{
    DocumentSessionChanged, DocumentSessionEntity, I18nEntity, LocaleChanged, SettingsChanged,
    SettingsEntity, SharedSessionEntity, WorkspaceChanged, WorkspaceEntity,
};
pub use commands::{
    AvailabilityProbe, CheckedProbe, CommandAvailability, CommandDescriptor, CommandError,
    CommandHandler, CommandId, CommandObserver, CommandRegistry, KeyDispatchContext,
};
pub use crash_scrub::{CrashScrubber, NamesProvider, TextsKey, TextsKeyProvider, TextsProvider};
pub use file_dialog::{
    FileDialogBackend, FileDialogCallback, FileDialogOutcome, FileDialogRole, FileDialogService,
    FileFilter, GpuiFileDialogBackend, LastDirMemory, OpenFileRequest, OpenFolderRequest,
    SaveFileRequest, all_files_filter, ensure_default_extension, filter_matching_paths,
    lyrics_filters, subtitles_filters, text_filters,
};
pub use fonts::{
    BundledFont, FontLoadFailure, FontLoadReport, FontRegistry, collect_font_files,
    is_supported_font_path,
};
pub use keymap::{
    CaptureRefusal, HotkeyBinding, HotkeyCapture, HotkeyKey, HotkeyWindow, Keymap,
    LegacyMacroBinding, accel_of_portable, alias_of_legacy_name, audio_default_hotkeys,
    capture_hotkey, display_shortcut, format_accel, hotkey_actions, hotkey_id_of, hotkey_name,
    hotkey_symbol, hotkey_window_of, is_ai_command, is_ai_command_id, is_retired_hotkey,
    legacy_name_of, main_default_hotkeys, parse_accel, parse_legacy_script_hotkeys, portable_keys,
    text_field_owns_key,
};
pub use launch::{
    APP_LINK_SCHEME, AppLinkHandler, AppLinkRouter, CRASH_FORMAT_HEADER, CRASH_FREEZE_TYPE,
    CRASH_RUST_PANIC_TYPE, CRASH_SLOW_START_TYPE, CrashFrame, CrashRecord, DrainedLaunch,
    ForwardedLaunchQueue, ForwardedRequest, ParsedAppLink, WindowRequest, diagnose_freeze,
    format_crash_record, is_app_link, launch_files, parse_app_link, parse_crash_record,
    parse_file_url,
};
pub use menu_bar::{
    MenuBarEvent, MenuBarHost, MenuBarModel, MenuItem, ParsedLabel, TopMenu, parse_mnemonic,
};
pub use menu_data::default_menu_bar;
pub use overlays::{
    ContextMenuEvent, ContextMenuHost, ContextMenuSpec, DialogButton, DialogButtonRole,
    DialogCallback, DialogControl, DialogHost, DialogHostEvent, DialogMemoryStore, DialogRequest,
    DialogResult, DialogSpec, DialogValue, DialogValueType, LastDialogAnswer, MAX_DIALOG_MEMORY,
    MAX_TOASTS, NamedDialogValues, SheetHost, SheetHostEvent, SheetSide, SheetSpec, ToastAction,
    ToastHost, ToastHostEvent, ToastItem, ToastLevel, accepted_dialog_value, cancel_answer,
    clamp_popup_origin, dialog_value_type, filled_by_name, initial_dialog_result, is_question,
    last_dialog_answer, named_dialog_values, replayed_answer, safe_prefill, same_dialog,
};
pub use panel::{
    DockPanelEntry, DockPanelMeta, DockPlacement, PanelCatalog, PanelDescriptor, PanelId,
    PanelRegistration, PanelRegistrationStore, PanelRegistry, PanelView, register_catalog_panels,
    register_panel,
};
pub use status_bar::{
    CancelCallback, ProgressSlot, StatusAlignment, StatusBarEvent, StatusBarHost, StatusSegment,
    format_plugins_busy, format_selection_status,
};
pub use theme_bridge::{active_theme, colour_to_rgba, ensure_theme_initialized, set_active_theme};

/// Registers default L2 shell globals on `cx` when not already installed.
pub fn install_shell_globals(cx: &mut gpui::App) {
    hikari_dock::init(cx);
    ensure_theme_initialized(cx);
    if !cx.has_global::<CommandRegistry>() {
        cx.set_global(CommandRegistry::with_builtin_actions());
    }
    if !cx.has_global::<PanelRegistrationStore>() {
        cx.set_global(PanelRegistrationStore::new());
    }
    if !cx.has_global::<FontRegistry>() {
        cx.set_global(FontRegistry::new());
    }
    if !cx.has_global::<LastDirMemory>() {
        cx.set_global(LastDirMemory::new());
    }
    if !cx.has_global::<FileDialogService>() {
        cx.set_global(FileDialogService::default());
    }
    if !cx.has_global::<ForwardedLaunchQueue>() {
        cx.set_global(ForwardedLaunchQueue::new());
    }
    if !cx.has_global::<AppLinkRouter>() {
        cx.set_global(AppLinkRouter::new());
    }
}
