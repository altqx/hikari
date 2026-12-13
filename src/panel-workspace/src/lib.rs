#![forbid(unsafe_code)]

pub mod guide_ui;
pub mod history;
pub mod log;
pub mod popups;
pub mod project_tiers;
pub mod project_windows;
pub mod tab_layouts;
pub mod windows;

pub use guide_ui::{
    DialogTitleBarHelp, UserGuideController, UserGuideMenuAction, dialog_help_button,
    user_guide_menu_action,
};
pub use history::{
    HistoryFocusTarget, HistoryKey, HistoryPanelController, HistoryPanelView, HistoryRow,
    HistoryTabDocument, PANEL_HISTORY, format_touched_lines, history_touched_label_colour,
    resolved_history_theme,
};
pub use log::{
    LogClock, LogController, LogEntry, LogEvent, LogNotice, LogPanelRegistration, LogPanelView,
    LogSender, LogSeverity, MAX_LOG_ENTRIES, MAX_UNSHOWN_NOTICES, PANEL_LOG,
};
pub use popups::{
    CloseQuestionAnswer, CloseQuestionState, ComparisonLineEntry, ContinueCardMode,
    DiskChangeBarState, DiskComparisonState, DiskSaveAnswer, DiskSaveQuestionState,
    EncodingBarState, EncodingChooserRow, EncodingChooserState, FileSessionPopupsController,
    HomeContinueCardState, InlineBannerBarView, InlineBarSeverity, MkvLoadState,
    MkvSaveContinuation, PopupNotice, ReadOnlyAnswer, ReadOnlyPromptState, RestoreFileKind,
    SaveContinuationToken, SaveRoute, StartupBarState, StartupOfferKind, StartupOfferState,
    UnresolvedBarState, UnresolvedRestoreEntry,
};
pub use project_tiers::{
    FontCollectorCheckReport, FontResolutionResult, InstalledPluginManifest, PluginManifestSetting,
    PluginSettingKind, ProjectAiKeyRow, ProjectAiKeysPageState, ProjectKeyValuesBarState,
    ProjectPluginSettingRow, ProjectPluginsSummary, ProjectShapePreset, ProjectTagPreset,
    ProjectTrustBarState, RecentProjectRow, ScriptInfoChangeRow, ScriptInfoOnSaveAction,
    ScriptInfoOnSaveDialogState, ShiftPresetUiState, StyleManagerSnapshot, TierClashRow,
    TierMenuDialogState, TierMenuKey, document_style_names,
};
pub use project_windows::{
    BuiltinSkill, ExportResult, ExportSetup, ExportStepConfig, ExportStepResult,
    MAX_PROJECT_ROOT_DEPTH, MisspellingMark, PROJECT_FOLDER_NAME, ProjectLastTabs,
    ProjectOfferBarState, ProjectOpenOutcome, ProjectSessionFile, ProjectSessionTab,
    ProjectSessionWindow, ProjectWindowState, ProjectWindowsCoordinator, RecentProjectEntry,
    SessionParseFailure, SkillCheck, SkillGroup, SkillProblem, SkillRow, SkillRowStatus,
    builtin_skills, canonical_existing_dir, canonical_existing_path, check_skill,
    extension_for_export_format, is_folder_trusted, nearest_project_root,
    normalize_legacy_export_format, project_display_name, read_project_session_json,
    write_project_session_json,
};
pub use tab_layouts::{
    PRESET_EDITING, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING, PanelPlacementState,
    SessionTabLayoutRecord, TabLayoutSessionController, TabLayoutsBar, TabRestoreReport,
    UnusableTabLayoutReason,
};
pub use windows::{
    ApiPanelState, CloseKind, FontCheckReport, FontCheckRow, MultiWindowSessionFile, OverlayMark,
    ProjectWindowHost, ResolutionMismatchQuestion, SHELL_PANEL_NAMES, SessionTabRecord,
    SessionWindowRecord, ShellWindowChromeView, ShellWindowId, ShellWindowState, TabDropOutcome,
    TabMediaBinding, WindowAudioState, WindowControllerIds, WindowFocusOwner, WindowQuestion,
    WindowToast, WindowToolPanelsState, WindowVideoState,
};
