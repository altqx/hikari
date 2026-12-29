#![forbid(unsafe_code)]
#![deny(clippy::disallowed_methods)]

pub mod automation_reset;
pub mod compile_cache;
pub mod decode_path;
pub mod depctrl;
pub mod document_scripts;
pub mod export_filter_runner;
pub mod extents_cache;
pub mod filter_values;
pub mod folders;
pub mod frame_times;
pub mod frequency_peaks;
pub mod generated_runs;
pub mod hotkeys;
pub mod karaoke_layout;
pub mod karaoke_presets;
pub mod karaoke_preview_runner;
pub mod karaoke_report;
pub mod karaoke_syllables;
pub mod karaoke_templates;
pub mod language_servers;
pub mod lsp_connection;
pub mod lua_node_helper;
pub mod lua_trust;
pub mod macro_runner;
pub mod macro_transaction;
pub mod manager;
pub mod project_automation;
pub mod registry;
pub mod runs;
pub mod script_approval;
pub mod script_host;
pub mod script_resolution;
pub mod services;
pub mod template_preview;
pub mod validation;

pub use automation_reset::{
    AUTOMATION_RESET_VERSION, AutomationReset, AutomationResetOutcome, BackupScript,
    NATIVE_SCRIPTS, NativeScript, RECOMMENDED_SCRIPT_SPECS, RecommendedScriptSpec, ReinstallPlan,
    ResetDate, automation_reset_due, native_scripts, recommended_script_specs, reinstall_plan,
    reset_automation_folder,
};
pub use compile_cache::{CompileCache, CompiledSource};
pub use decode_path::{AutomationPathContext, decode_automation_path};
pub use depctrl::{ModuleNeed, dependency_control_needs};
pub use document_scripts::{
    AUTOMATION_SCRIPTS_KEY, DocumentScripts, document_scripts_value, script_info_path_for,
    script_info_script_paths, script_info_with_script, set_document_scripts_value,
};
pub use export_filter_runner::{
    AutomationExportFilterRunner, export_scripts_info, settings_dialog,
};
pub use extents_cache::{
    ExtentsCache, ExtentsCacheResult, SeamTextMeasureAdapter, SeamTextMeasurePort, TextExtents,
    TextMeasurePort, TextMeasureStyle, parse_text_measure_style,
};
pub use folders::{
    AutomationFolders, BehindDrive, automation_folders, choose_autoload_scripts, folder_holding,
    script_in_folder,
};
pub use frame_times::{AegisubFrameTimes, TIMECODES_DENOMINATOR, Timecodes};
pub use frequency_peaks::{
    AudioPcmSource, FrequencyPeaks, SPECTRUM_DOUBLE_LENGTH, SPECTRUM_LINE_LENGTH, SpectrumLine,
    legacy_fft, legacy_frequency_peaks, legacy_spectrum_line,
};
pub use generated_runs::{GeneratedRun, generated_runs, is_foldable_generated_line, is_graph_name};
pub use hikari_node_effects::InsertOrigin;
pub use hotkeys::{
    MacroBinding, alias_of_legacy_name, legacy_name_of, parse_legacy_script_hotkeys, portable_keys,
};
pub use karaoke_presets::{KaraokePreset, KaraokePresetLine, read_karaoke_preset};
pub use karaoke_preview_runner::{
    KaraokePreviewRunner, LogHandler, PreviewDone, ProgressHandler, ReadyChangedHandler,
    TemplaterDone, TemplaterRun,
};
pub use karaoke_report::{
    KaraokeReport, KaraokeReportIssue, KaraokeReportTemplate, read_karaoke_report,
};
pub use karaoke_syllables::{KaraokeSyllable, karaoke_syllables};
pub use language_servers::{
    CompletionItem, DiagnosticSeverity, HeldLanguageProblem, HoverText, LanguageField,
    LanguageProblem, LanguageProblemFix, LanguageProblemsSink, LanguageProblemsStore,
    LanguageRequest, LanguageServerConfig, LanguageServerLimits, LanguageServerState,
    LanguageServers, LanguageServersWiring, OpenDocument, ProblemEdit, RegisteredLanguageServer,
    ServerScope, ServerText, StoppedLanguageServer, TagHandling, blank_tags, blanked_ranges,
    diagnostic_problems, line_server_text, quick_fix, server_completions, server_hover,
    server_text, utf16_len, utf16_range_to_byte_range,
};
pub use lsp_connection::{
    GONE as LSP_GONE, LspAnswer, LspCallbacks, LspConnection, LspFailure, LspHandler, LspLimits,
    METHOD_NOT_FOUND as LSP_METHOD_NOT_FOUND,
};
pub use lua_node_helper::{LuaNodeHelper, LuaNodeHelperOptions};
pub use lua_trust::{LuaTrust, SharedLuaTrust, lua_of_graph, template_holds_lua};
pub use macro_runner::{
    AutomationMacroExecutor, MacroRunError, MacroRunSummary, MacroSelector, measure_service_handler,
};
pub use macro_transaction::{
    MacroApplyError, MacroApplyFailure, apply_macro_result, extradata_by_key, line_of_macro,
    macro_line_of, macro_snapshot_of, mark_generated_lines, mark_generated_lines_with,
    random_kara_token, snapshot_for_macro,
};
pub use manager::{
    AutomationManager, IncludesFor, LogHook, MAX_TRACE_LEVEL, MIN_TRACE_LEVEL, ManagerObserver,
    RunFinishedHook,
};
pub use project_automation::{
    AutoloadPlan, FolderListing, WindowProject, WindowScripts, include_folders_for, plan_autoload,
    project_autoload_folder, project_include_folder,
};
pub use registry::{
    AliasProblem, AliasResolution, AutomationRegistry, BUILTIN_KARAOKE_TEMPLATER, MacroIdentity,
    RegisteredScript, is_builtin_script, script_file_name,
};
pub use runs::{
    AutomationRun, AutomationRunLine, AutomationRunLines, AutomationRuns, RunCutNotes,
    RunLineLevel, RunTimestamp,
};
pub use script_approval::{
    AskedFile, LoadPermission, ScriptApprovals, content_sha256, guard_allows, guard_allows_native,
    script_files_under,
};
pub use script_host::{
    DialogHandler, DialogReply, EventListener, LuaScriptHost, RunOutcome, ScriptHostEvent,
    ScriptHostState, ServiceHandler, ServiceReply,
};
pub use script_resolution::{
    Resolution, SCRIPT_RESOLUTION_STEP, auto_script_resolution,
    auto_script_resolution_from_settings, lacks_script_resolution, layout_resolution,
    layout_staged_resolution, legacy_script_resolution, players_script_resolution,
    script_resolution, set_script_resolution, set_staged_script_info, set_staged_script_resolution,
    stamp_script_resolution, suggested_script_resolution, written_script_resolution,
    written_staged_script_resolution,
};
pub use services::{
    AutomationServiceRouter, ClipboardPort, EditorPort, FilePickerMode, FilePickerPort,
    FilePickerRequest, GlyphOutline, GlyphOutlinePort, GlyphStyle, HelperTransport, MacroMediaPort,
    PeakAudio, PeakWork, ProjectProperties, RouterMemory, ScriptResolutionPort,
    ScriptResolutionRequest, VideoFrame, VideoSetup, VideoSize,
};
pub use template_preview::{
    KaraokeTemplaterPort, PreviewRun, TemplateKind, TemplatePreviewWindow, is_generated_line,
    is_karaoke_line, is_preview_service, template_kind_of, template_owners,
    template_owners_snapshot, template_placeholder, template_preview_document,
    template_preview_line_of, template_preview_lines, template_preview_snapshot,
    template_preview_source, template_preview_styles, template_preview_window,
};
pub use validation::{MacroRef, dependency_validations};
