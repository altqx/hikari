#![forbid(unsafe_code)]

pub use hikari_seams;

pub mod adapters;
pub mod app_log;
pub mod choose_styles;
pub mod clash_review;
pub mod colour_picker_content;
mod colour_picker_parts;
mod colour_picker_window;
pub mod colour_popover;
pub mod command_needs;
pub mod commands;
pub mod controls;
pub mod crash_scrub;
pub mod current_misspell;
pub mod dialog_frame;
pub mod dialog_open;
pub mod dynamic_menu;
pub mod editbox_selection;
pub mod edited_caret;
pub mod file_dialog;
pub mod file_drop;
pub mod focus;
pub mod font_catalog_bar;
pub mod font_checks;
pub mod font_family_box;
pub mod font_scan;
pub mod fonts;
pub mod framed_window;
pub mod generated_lines;
mod generator_failure;
pub mod guide;
pub mod header_tools;
pub mod held_key;
pub mod hotkey_capture;
pub mod hss_lua;
pub mod i18n_layout;
pub mod inline_ai;
pub mod inline_bars;
pub mod inline_overlay;
pub mod key_router;
pub mod keymap;
pub use hikari_hotkeys as keymap_data;
pub mod launch;
pub mod line_advance;
pub mod line_jumps;
pub mod line_loop;
pub mod line_step;
pub mod line_suggestions;
pub mod list_window;
pub mod lua_trust;
pub mod lua_trust_bar;
pub mod markdown;
pub mod menu_bar;
pub mod menu_data;
pub mod menu_help;
pub mod menu_hosts;
pub mod menu_icons;
pub mod menu_ids;
pub mod menu_placement;
pub mod menu_popup;
pub mod occlusion;
pub mod overlays;
pub mod panel;
pub mod panel_chrome;
pub mod panel_commands;
pub mod pending_edits;
pub mod plugin_content;
pub mod pointer_focus;
pub mod popup_kit;
pub mod popup_window;
pub mod preferences;
pub mod projects;
mod questions;
pub mod quick_input;
pub mod run_card;
pub mod save_request;
pub mod seams_adapters;
pub mod search_hits;
pub mod settings_file_sync;
pub mod settings_page;
pub mod shell_windows;
pub mod shown_lines;
pub mod slow_lines;
mod status_actions;
pub mod status_bar;
pub mod style_preview;
pub mod text_menu;
pub mod theme_bridge;
pub mod timing_keys;
pub mod typed_document;
pub mod typing_history;
pub mod unapplied_work;
pub mod user_interaction;
pub mod video_cover;
pub mod video_overlay;
mod video_preview;
pub mod video_still;
pub mod wheel_scroll;
pub mod widgets;
pub mod window_frame;
pub mod window_grammar;
pub mod window_spelling;
pub mod window_values;

pub use adapters::{
    ActiveDocumentChanged, DocumentSessionChanged, DocumentSessionEntity, DraftFlushHook,
    I18nEntity, LocaleChanged, NEW_FORMAT_HSS, NewFileStylesSource, OpenedFileHook,
    ProjectGarbageSource, SettingsChanged, SettingsEntity, SharedSessionEntity, TabId, TabText,
    TabView, ViewTabId, ViewTabState, WindowDocumentChanged, WorkspaceChanged, WorkspaceEntity,
    ask_view_to_close, open_view_tab,
};
pub use app_log::{
    LogNoticeAction, LogNoticeRequest, LogPost, LogSeverity, log_line, notice as log_notice,
    post_notice, set_app_log_sink,
};
pub use choose_styles::{ChooseStylesEvent, ChooseStylesPopover};
pub use clash_review::{
    ClashAcceptText, ClashAction, ClashNameTaken, ClashReviewCallback, ClashReviewSpec, ClashRow,
    ClashRowResult, open_clash_review,
};
pub use colour_picker_content::ColourPickerContent;
pub use colour_popover::{ColourPickerOptions, ColourPopover, ColourPopoverEvent};
pub use command_needs::{Need, needs_met};
pub use commands::{
    AvailabilityProbe, CheckedProbe, CommandAvailability, CommandCaller, CommandDescriptor,
    CommandError, CommandHandler, CommandId, CommandObserver, CommandRegistry, CommandVia,
    KeyDispatchContext, MenuRowExtras, note_command_use, on_command_use,
};
pub use crash_scrub::{CrashScrubber, NamesProvider, TextsKey, TextsKeyProvider, TextsProvider};
pub use current_misspell::{CurrentMisspell, CurrentMisspellGlobal, set_current_misspell};
pub use dialog_frame::{
    DIALOG_DROP_PX, DIALOG_GRIP_PX, DIALOG_MARGIN_PX, DIALOG_UNBOUNDED_PX, DialogFocusedControl,
    DialogFrameEvent, DialogFrameHost, DialogModality, IntMargins, IntPoint, IntRect, IntSize,
    WrappedTextLayout, centred_dialog_rect, find_dialog_geometry, replace_dialog_geometry,
    restored_dialog_rect,
};
pub use dialog_open::{AppDialog, dialog_body, dialog_window_handle, show_dialog_window};
pub use dynamic_menu::{
    fill_open_submenus, refresh_open_submenus, register_submenu_additions, register_submenu_closed,
    register_submenu_opened, register_submenu_provider,
};
pub use editbox_selection::{
    EditboxSelection, EditboxSelectionFn, EditboxSelectionSource, editbox_selection,
};
pub use edited_caret::{
    EditedCaret, EditedCaretFn, EditedCaretSource, LineSelection, LineSelectionPort, LineSpan,
    LineText, ReadLineSelectionFn, SelectInLineFn, edited_caret, line_selection, select_in_line,
};
pub use file_dialog::{
    AUDIO_EXTENSIONS, FileDialogBackend, FileDialogCallback, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, GpuiFileDialogBackend, LastDirMemory, OpenFileRequest,
    OpenFolderRequest, SaveFileRequest, SaveTargetCallback, VIDEO_EXTENSIONS, all_files_filter,
    audio_filters, confirm_completed_name, ensure_default_extension, filter_matching_paths,
    is_video_extension, keyframes_filters, lyrics_filters, path_to_file_url, picker_folder,
    picker_start_folder, remember_picker_folder, session_load_filters, session_save_filters,
    subtitles_filters, text_filters, timecodes_filters, video_file_patterns, video_filters,
    with_picker_folder,
};
pub use file_drop::{accept_file_drops, file_drop_area};
pub use font_catalog_bar::{
    FontCatalogBarFonts, FontCatalogBarFontsChanged, FontCatalogBarHandle, FontCatalogBarProvider,
    FontCatalogBarRegistry, build_font_catalog_bar, register_font_catalog_bar_provider,
};
pub use font_family_box::{FontFamilyBoxEvent, FontFamilyBoxState, FontFamilyBoxView};
pub use fonts::{
    BundledFont, FontLoadFailure, FontLoadReport, FontRegistry, collect_font_files,
    is_supported_font_path,
};
pub use framed_window::{
    FramedView, FramedWindowSpec, WindowFrame, ask_before_close, dialog_top_margin,
    framed_dialog_size, new_dialog_size, open_framed_window, set_window_title, title_bar_height,
};
pub use generated_lines::{
    GeneratedLinesChanged, GeneratedLinesReady, GeneratedLinesStore, SELECT_GENERATED_AT,
    SHOW_GENERATED_LINES, TOGGLE_GENERATED_IN_PICTURE, UnseenSources, current_generated_lines,
    generated_lines, picture_shows_generated_lines, ready_generated_lines,
    remembered_unseen_sources, shows_generated_lines, unseen_generated_sources,
};
pub use generator_failure::generator_failure_text;
pub use guide::{
    GUIDE_HOME_PATH, GUIDE_LINKS, GUIDE_SITE_URL, GuideLink, GuideSurface, guide_links, guide_page,
    guide_surface_name, guide_url, has_guide_page, open_guide,
};
pub use header_tools::{HeaderTool, HeaderToolAction, HeaderTools, header_row};
pub use held_key::{HeldKey, after_blur};
pub use hikari_editor_core::TagColour;
pub use hikari_theme::{
    DEFAULT_MONO_FONT_FAMILY, DEFAULT_UI_FONT_FALLBACKS, DEFAULT_UI_FONT_FAMILY,
    DEFAULT_UI_FONT_POINTS, RoleScale, TypeRole, UiFont, UiFontRoot, UiFontStyled,
    open_hikari_window, points_to_px,
};
pub use hotkey_capture::{
    CustomCaptureValidator, HotkeyCaptureCallback, HotkeyCaptureConflict, HotkeyCaptureEvent,
    HotkeyCaptureHandle, HotkeyCaptureMode, HotkeyCapturePopup, HotkeyCaptureRequest,
    HotkeyClearCallback, HotkeyConflictCallback, split_key_parts,
};
pub use hss_lua::{
    HssLua, RememberedLua, WaitingLua, allow_hss_lua, allow_hss_lua_codes, close_hss_lua_bar,
    hss_lua_codes, hss_lua_permission, hss_lua_saved, install_hss_lua, is_hss_lua_bar_closed,
    is_hss_lua_remembered, remember_hss_lua, waiting_hss_lua,
};
pub use i18n_layout::{
    LayoutDirection, LocaleDirectionExt, assert_pseudo_localized, is_pseudo_localized,
    program_direction, text_direction,
};
pub use inline_ai::{
    AiSteps, AiStepsHandle, EDITOR_AI_MENU, EDITOR_AI_SUBMENU, EditedText, GRID_AI_MENU,
    GRID_AI_QUICK_ACTIONS, GRID_AI_SUBMENU, InlineAi, InlineAiHandle, LinesToReview,
    LinesToReviewHandle, QUICK_ACTIONS_OVERLAY_ID, QuickActionContext, QuickActionsHandle,
    QuickActionsHost, WaitingLine,
};
pub use inline_bars::{
    BarCommand, InlineBarAction, InlineBarProgress, InlineBarSources, InlineBarSpec,
    inline_bar_order, inline_bars, register_inline_bar_source,
};
pub use inline_overlay::{
    InlineAnchorTarget, InlineOverlayEvent, InlineOverlayHost, InlineOverlayPlacement,
    InlineOverlaySpec, compute_inline_overlay_bounds,
};
pub use key_router::{
    AUDIO_KEY_CONTEXT, EDITOR_KEY_CONTEXT, FULLSCREEN_BAR_COMMAND, GRID_KEY_CONTEXT,
    NODE_GRAPH_KEY_CONTEXT, OWN_ALT_LETTERS_CONTEXT, RECORDS_KEYS_CONTEXT,
    TAKES_ESCAPE_KEY_CONTEXT, TEXT_INPUT_KEY_CONTEXT, VIDEO_KEY_CONTEXT, command_of_key,
    dispatch_floating_shortcut, dispatch_global_shortcut, escape_is_free, is_user_guide_key,
    keep_shell_keys_reachable, key_dispatch_context, menu_is_open, menu_took_press,
    move_focus_by_tab, route_shell_keys,
};
pub use keymap::{
    CaptureRefusal, CommandsByKind, CustomShortcutKind, HotkeyBinding, HotkeyCapture, HotkeyKey,
    HotkeyWindow, Keymap, KeymapChanged, KeymapEntity, KeymapHandle, LegacyMacroBinding,
    ScriptCommandEntry, accel_of_portable, alias_of_legacy_name, audio_default_hotkeys,
    capture_hotkey, capture_refusal_ftl, capture_refusal_text, check_stored_shortcuts,
    display_shortcut, format_accel, hotkey_actions, hotkey_ftl_id, hotkey_id_of, hotkey_label,
    hotkey_name, hotkey_symbol, hotkey_window_label, hotkey_window_of, hotkey_window_short_ftl_id,
    is_ai_command, is_ai_command_id, is_retired_hotkey, legacy_name_of, main_default_hotkeys,
    open_button_shortcut_gesture, open_shortcut_gesture, parse_accel, parse_legacy_script_hotkeys,
    portable_keys, retired_hotkey_notice_ftl, shown_keys, text_field_owns_key,
};
pub use launch::{
    APP_LINK_SCHEME, AppLinkHandler, AppLinkRouter, CRASH_FORMAT_HEADER, CRASH_FREEZE_TYPE,
    CRASH_RUST_PANIC_TYPE, CRASH_SLOW_START_TYPE, CrashFrame, CrashRecord, DrainedLaunch,
    ForwardedLaunchQueue, ForwardedRequest, ParsedAppLink, WindowRequest, diagnose_freeze,
    format_crash_record, is_app_link, launch_files, parse_app_link, parse_crash_record,
    parse_file_url,
};
pub use line_jumps::{LineJump, LineJumpGlobal, show_line_in_grid};
pub use line_loop::LineLoop;
pub use line_step::{LineStep, select_only};
pub use line_suggestions::{EditedPlace, LineSuggestions, LineSuggestionsHandle, line_suggestions};
pub use list_window::{ListPlace, ListWindow, widest_text};
pub use lua_trust::{LuaTrustGlobal, lua_trust, lua_trust_given};
pub use lua_trust_bar::LuaTrustBar;
pub use menu_bar::{
    LiteralMenuItem, MenuBarEvent, MenuBarHost, MenuBarModel, MenuContributions, MenuItem,
    MenuOpenHook, MenuOpenHooks, MenuRowColours, MenuView, ParsedLabel, RenderedMenuRow, TopMenu,
    menu_row_colours, parse_mnemonic,
};
pub use menu_data::{LAYOUT_PRESETS, default_menu_bar};
pub use menu_help::{menu_help_text, show_menu_help};
pub use menu_hosts::{
    MenuHosts, ShowFocusedContextMenu, command_dialog_host, context_menu_for, dialog_host_for,
    dismiss_menus, menu_bar_for, show_context_menu, show_dialog, update_context_menu,
};
pub use menu_icons::menu_icon_role;
pub use menu_placement::{MENU_HOVER_MOTION_SLACK_PX, MenuHoverMotionGuard, fit_menu_origin};
pub use menu_popup::{MenuAnchor, MenuCheck, MenuKeyOutcome, MenuNav, MenuRowState, row_state};
pub use occlusion::{
    OcclusionId, OcclusionRegion, OverlayOcclusion, OverlayOcclusionEvent, covers_web_views,
    cuts_into_web_views,
};
pub use overlays::{
    AdmitClose, ContextMenuEvent, ContextMenuHandler, ContextMenuHost, ContextMenuSpec,
    DialogAction, DialogButton, DialogButtonLook, DialogButtonRole, DialogButtonState,
    DialogCallback, DialogContent, DialogControl, DialogHost, DialogHostEvent, DialogMemoryStore,
    DialogRequest, DialogResult, DialogSpec, DialogValue, DialogValueType, DialogWindowHandle,
    DialogWindowSpec, LastDialogAnswer, LoggedToast, MAX_DIALOG_MEMORY, MAX_TOASTS, Modality,
    NamedDialogValues, SheetHost, SheetHostEvent, SheetSide, SheetSpec, ToastAction, ToastButton,
    ToastHost, ToastHostEvent, ToastItem, ToastLevel, accepted_dialog_value, cancel_answer,
    clamp_popup_origin, dialog_value_type, filled_by_name, initial_dialog_result,
    is_modal_dialog_open, is_question, last_dialog_answer, named_dialog_values, open_dialog_window,
    replayed_answer, safe_prefill, same_dialog,
};
pub use panel::{
    DockPanelEntry, DockPanelMeta, DockPlacement, LayoutKind, LayoutStatus, PanelAction,
    PanelActionHandler, PanelApi, PanelCatalog, PanelChanged, PanelDescriptor, PanelEvents,
    PanelEventsHandle, PanelHost, PanelId, PanelRegistration, PanelRegistrationStore,
    PanelRegistry, PanelStatus, PanelView, api_close_panel, api_focus_panel, api_open_panel,
    apply_layout, layout_statuses, panel_menu_handler, panel_menu_rows, panel_statuses,
    register_catalog_panels, register_panel, register_panel_menu, register_panel_menu_handler,
    request_panel, request_panel_in, show_panel,
};
pub use panel_chrome::{
    EMPTY_STATE_ICON_SIZE, EmptyStateView, PANEL_CONTENT_PADDING, panel_padding_px,
};
pub use panel_commands::{PanelCommands, offer_panel_commands, register_panel_commands};
pub use pending_edits::commit_pending_edits;
pub use plugin_content::{
    PluginContent, PluginContentFile, PluginDictionaryFiles, PluginLayoutFile, PluginTextSnippet,
    plugin_content, set_plugin_content,
};
pub use pointer_focus::{
    PanelScope, focus_stays, follows_pointer, install_pointer_focus, note_used_text_field,
    watch_pointer,
};
pub use popup_kit::{
    CalendarDate, ContextMenuFieldKind, InlineBarEvent, InlineBarHost, ListChooser,
    ListChooserCallback, ListChooserRow, ListChooserSpec, MAX_VISIBLE_TOAST_STACK,
    MESSAGE_BOX_DETAILS_MAX_HEIGHT_PX, MIN_TOOLTIP_TIMEOUT_MS, MessageBoxCallback, MessageBoxEvent,
    MessageBoxOutcome, MessageBoxSpec, MessageBoxView, MessageChoice, MessageChoiceRole,
    MessageHost, MessageHostCallback, NoticeSeverity, PopoverEvent, PopoverHost, PopoverMode,
    StackedToast, ToastLogRecord, ToastStackEvent, ToastStackHost, ToolTipTiming, ask_message,
    days_in_month, field_opens_context_menu, is_leap_year, is_question_open,
};
pub use popup_window::{
    PopupHold, PopupSide, PopupWindowSpec, close_on_focus_loss, hold_popups_open,
    open_popup_window, popup_needs_window, popup_window_bounds, resize_popup_window,
};
pub use preferences::{DEFAULT_TAB_TEXT_MAX_CHARS, ShellPreferences, effective_tab_text_max_chars};
pub use projects::{
    OpenProject, ProjectChanged, ProjectValueSource, ProjectValues, ProjectWriteError,
    ProjectsEntity, ProjectsHandle, active_project, active_settings_window, document_project,
    document_settings_window, load_project_tier, project_overrides, project_values,
    put_project_setting, set_project_trusted, tell_unreadable_settings, window_project,
};
pub use questions::{
    ask_hidable, ask_question, ask_until_withdrawn, question_layer, withdraw_question,
};
pub use quick_input::{
    InputCheck, InputRequest, PickRequest, QuickInputHost, QuickPickItem, ask_for, dismiss_from,
    pick_from,
};
pub use run_card::{BackgroundRun, RunCard, run_line};
pub use save_request::{SaveAnswer, SaveDocument, save_document_then, set_save_document};
pub use seams_adapters::{
    EditorFocusEntity, EditorFocusHandle, I18nHandle, InlineOverlayHandle, MediaSessionChanged,
    MediaSessionEntity, MediaSessionHandle, OverlayOcclusionHandle, ProblemsChanged,
    ProblemsEntity, ProblemsHandle, QcMarks, ServiceRegistryGlobal, SettingsHandle,
    SharedSessionHandle, TapTimingOn, TaskPoolGlobal, ToastHandle, VideoRequest, WorkspaceHandle,
};
pub use search_hits::{SearchHits, SearchHitsGlobal, set_search_hits};
pub use settings_file_sync::install_settings_file_sync;
pub use settings_page::{
    GrammarRuleGroup, SectionTops, SettingRowClick, SettingRowExtra, SettingsPageId,
    SettingsPageMeta, SettingsPageRegistration, SettingsPageRegistry, SettingsPageState,
    SettingsSectionMeta, SettingsTab, SpellingChoices, SpellingChoicesFn, SpellingChoicesSource,
    register_setting_row_extra, setting_row_extra, spelling_choices,
};
pub use shell_windows::{
    ActiveShellWindow, active_shell_window, adopt_window, command_window, is_shell_window_open,
    media_session_in, media_sessions, next_shell_window, note_window_panel, open_shell_windows,
    other_shell_windows, panel_in, panel_window, register_shell_window, shared_session,
    shell_window_handle, shell_window_of, window_of_panel,
};
pub use shown_lines::{ShownLines, shown_lines, shown_lines_changed};
pub use slow_lines::{
    IGNORE_SLOW_LINES, SlowLinesChanged, SlowLinesStore, SlowSources, TRY_QUICKER_LINES,
    TriedLinesChanged, quicker_change_text, slow_line, slow_line_choices, slow_line_label,
    slow_line_menu, slow_sources, tried_lines,
};
pub use status_actions::StatusAction;
pub use status_bar::{
    AspectPair, CancelCallback, PluginStatusItem, PluginStatusTone, ProgressClock, ProgressSlot,
    STATUS_BAR_FIELD_COUNT, STATUS_BAR_TOGGLE_ITEM, SourceGeometry, StatusAlignment,
    StatusBarController, StatusBarEvent, StatusBarField, StatusBarFields, StatusBarHost,
    StatusBarInputs, StatusBarProgress, StatusSegment, StopPlugin, WorkingPlugin,
    format_plugins_busy, format_selection_status, hide_status_items, install_status_bar,
    set_plugin_status_items, set_review_waiting, set_status_text, set_status_text_in,
    set_working_plugins, show_status_message, show_status_message_in, source_aspect, status_bar_in,
    status_bars, toggle_status_bar_item_visibility,
};
pub use text_menu::{
    TEXT_MENU_ROW, TextMenu, TextMenuAction, TextMenuCapabilities, TextMenuInput, TextMenuRow,
    build_text_menu_rows, clipboard_has_text, text_menu_action, text_menu_items, text_menu_spec,
    with_text_menu,
};
pub use theme_bridge::{
    active_theme, builtin_theme_title, colour_to_rgba, ensure_theme_initialized, set_active_theme,
    theme_pair_setting,
};
pub use timing_keys::{TimingKeys, run_timing_key};
pub use typed_document::{shows_typing, take_typed_karaoke, typed_document};
pub use typing_history::{TypingStep, register_typing_history, step_typing};
pub use unapplied_work::{
    UnappliedWork, apply_unapplied_work, discard_unapplied_work, has_unapplied_work,
    register_unapplied_work,
};
pub use user_interaction::{
    ManualInputHook, ManualInputObserver, ManualInputSurface, note_manual_user_input,
    register_manual_user_input_observer,
};
pub use video_cover::{CompareKey, VideoCover, VideoCoverHandle};
pub use video_overlay::{
    FullscreenTypesettingChrome, PointPickCallback, PointPickRequest, VideoFullscreenControl,
    VideoFullscreenRequest, VideoFullscreenState, VideoOverlay, VideoOverlayOutcome,
    VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, VideoToolChrome,
    VideoToolChromeFactory, VideoWheelEvent, VisualTool,
};
pub use video_preview::{
    PreviewSource, VideoChange, document_on_video, document_on_video_without_makers,
    hide_from_video, maker_is_on_video, show_on_video,
};
pub use wheel_scroll::{
    ScrollAxis, ScrollRoom, ScrollTarget, WHEEL_DELTAS_PER_STEP, WheelInput, WheelScrollRouter,
    WheelSource, wheel_scroll_pixels,
};
pub use widgets::{
    BODY_TEXT_SIZE, InlineBarParts, InlineBarSeverity, OnBarClose, PushButtonKind, ToolButtonState,
    dialog_text_size, icon_tool_button, inline_bar, text_tooltip, tool_button_frame,
    type_role_size,
};
pub use window_frame::{
    AltTapTracker, Desktop, DesktopEnvironment, FrameMode, FrameVisibility, TitleBarHit,
    TitleBarLayout, TitleBarRegion, WindowFrameController, WindowFrameEvent, WindowFrameHints,
    classify_desktop, current_desktop, frame_mode, granted_frame, resize_edges,
    system_title_bar_by_default, uses_system_title_bar,
};
pub use window_grammar::{
    GrammarMark, IgnoreGrammarGroupFn, LineGrammarFn, WindowGrammar, grammar_changed,
    ignore_grammar_group, line_grammar,
};
pub use window_spelling::{
    WindowSpelling, add_spelling_word, dictionary_tier, remember_dictionary_tier, spelling_changed,
    window_spell_checker,
};
pub use window_values::{
    PlayingWindow, drop_window_values, is_playback_taken, set_window_value, shown_session,
    take_playback, window_or_app_value, window_value, window_value_mut, window_value_or_default,
    windows_with_value,
};

use gpui::AppContext as _;

/// Registers default L2 shell globals on `cx` when not already installed.
pub fn install_shell_globals(cx: &mut gpui::App) {
    fonts::register_bundled_ui_fonts(cx);
    hikari_dock::init(cx);
    focus::install_panel_cycle_keys(cx);
    ensure_theme_initialized(cx);
    if !cx.has_global::<CommandRegistry>() {
        cx.set_global(CommandRegistry::with_builtin_actions());
    }
    if !cx.has_global::<PanelRegistrationStore>() {
        cx.set_global(PanelRegistrationStore::new());
    }
    if !cx.has_global::<SettingsPageRegistry>() {
        cx.set_global(SettingsPageRegistry::new());
    }
    if !cx.has_global::<VideoOverlayRegistry>() {
        cx.set_global(VideoOverlayRegistry::new());
    }
    if !cx.has_global::<ServiceRegistryGlobal>() {
        cx.set_global(ServiceRegistryGlobal::default());
    }
    if !cx.has_global::<OverlayOcclusionHandle>() {
        let occlusion = cx.new(|_| OverlayOcclusion::new());
        cx.set_global(OverlayOcclusionHandle(occlusion));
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
    if !cx.has_global::<ShellPreferences>() {
        cx.set_global(ShellPreferences::default());
    }
    if !cx.has_global::<DialogMemoryStore>() {
        cx.set_global(DialogMemoryStore::new());
    }
    if !cx.has_global::<ProjectsHandle>() {
        let projects = cx.new(|_| ProjectsEntity::new());
        cx.set_global(ProjectsHandle(projects));
    }
    if !cx.has_global::<controls::ControlKeysBound>() {
        controls::bind_control_keys(cx);
        hikari_dock::set_tab_focus_marker(controls::mark_focused_as_tab, cx);
        hikari_dock::set_dock_tooltip(controls::HkTooltip::hk_tooltip, cx);
        cx.set_global(controls::ControlKeysBound);
        popup_kit::install_prompt_builder(cx);
        if cfg!(debug_assertions) && std::env::var_os(controls::CONTROL_GALLERY_ENV).is_some() {
            cx.defer(controls::open_control_gallery);
        }
    }
    if !cx.has_global::<KeymapHandle>() {
        let keymap = cx.new(|_| KeymapEntity::with_defaults());
        cx.set_global(KeymapHandle(keymap));
    }
    if !cx.has_global::<HotkeyCaptureHandle>() {
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        let capture = cx.new(|cx| HotkeyCapturePopup::new(i18n, cx));
        cx.set_global(HotkeyCaptureHandle(capture));
    }
}
