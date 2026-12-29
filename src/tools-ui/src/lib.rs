#![forbid(unsafe_code)]

pub mod attachments_window;
pub mod cloud_styles;
pub mod dialog_window;
pub mod export_dialog;
pub mod external_problems;
mod file_data_form;
mod file_problems;
mod find_files;
mod find_questions;
pub mod find_replace_panel;
pub mod hss_export;
mod minor_dialogs;
mod original_text_tools;
pub mod problems_panel;
mod qc_notes_panel;
pub mod qt_controls;
pub mod resample_dialog;
pub mod resample_interpolate;
mod resolution_change;
pub mod script_properties_dialog;
pub mod select_lines_dialog;
pub mod shared_problems;
mod shift_parts;
pub mod shift_times_panel;
mod shift_times_state;
mod style_catalogue_actions;
mod style_catalogues;
mod style_choice;
mod style_direction;
mod style_edit_request;
mod style_following;
mod style_included;
mod style_list_actions;
pub mod style_manager_panel;
pub mod style_manager_window;
pub(crate) mod style_row;
mod style_rows;
mod style_still;
mod style_use;
pub mod styles_panel;
mod styles_panel_actions;
mod time_field;
pub mod timing_assistant;
mod timing_postprocessor_panel;
pub mod translation_matching;
pub mod translation_panel;

use std::cell::OnceCell;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use crate::hss_export::HssExport;
use gpui::{App, BorrowAppContext as _};
use hikari_document::{DocumentId, DocumentSession, DraftProblem, LineId};
use hikari_export::{ExportFormat, ExportOptions, export_document};
use hikari_hss::{has_changed_generated_lines, without_source_stamp};
use hikari_i18n::I18n;
use hikari_seams::{NoopRegexEngine, RegexEngine};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, HotkeyWindow,
    I18nHandle, Need, PanelRegistrationStore, ServiceRegistryGlobal, WorkspaceHandle,
    commit_pending_edits, needs_met,
};
use hikari_subtitle::SubtitleFormat;
use hikari_tools::export_steps::{
    ExportStepState, ExportStepsContext, available_steps, new_step_list, run_export_steps,
};
use hikari_tools::find_replace::{
    FileWrite, FindAnswer, FindField, FindInText, FindLines, FindLog, FindLogKind, FindQuestion,
    FindQuestionInfo, FindReplace, FindReplaceHost, FindReplaceSettings, FindScope,
};
use serde_json::{Value, json};

thread_local! {
    static BUNDLED_I18N: OnceCell<I18n> = const { OnceCell::new() };
}

pub(crate) fn with_bundled_i18n<R>(f: impl FnOnce(&I18n) -> R) -> R {
    BUNDLED_I18N.with(|cell| f(cell.get_or_init(I18n::bundled)))
}

pub(crate) fn with_app_i18n<R>(cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    if let Some(handle) = cx.try_global::<I18nHandle>() {
        f(handle.0.read(cx).runtime())
    } else {
        with_bundled_i18n(f)
    }
}

pub(crate) fn refused_edit_key(session: &DocumentSession) -> Option<&'static str> {
    if session.is_protected() || session.is_read_only() {
        return Some("hss-generated-read-only");
    }
    session.draft_problem().map(|problem| match problem {
        DraftProblem::EndBeforeStart => "editor-end-time-is-before-start",
        DraftProblem::MarginOutOfRange => "editor-margins-must-be-between-0",
    })
}

pub use export_dialog::{
    BASE_DIALOG_HEIGHT_PX, BeforeExportState, EXPORT_COMMAND_ID, EXPORT_ENCODINGS, EXPORT_FORMATS,
    EncodedBytes, ExportDialogEvent, ExportDialogView, ExportFormatMeta, ExportFrameTimes,
    ExportLineScope, ExportLossGroup, ExportQuestion, ExportQuestionKind, ExportReport,
    ExportScripts, ExportVideoFps, FOOTER_BUTTON_GAP_PX, LoadedExportScripts,
    NOTHING_LOST_BANNER_HEIGHT_PX, PluginExport, PluginExportDone, PluginExportFormat,
    PluginExported, PluginExports, REPORT_EXTRA_HEIGHT_PX, ScriptSettingsRequest, Srv3ColourSlot,
    Srv3StyleRowState, Srv3StyleUse, TextEncodingEntry, encode_text_for_export,
    export_filters_to_save, format_meta, format_meta_by_id, format_takes_encoding,
    format_uses_frames, is_ttml_format, is_valid_language_tag, loss_description,
    loss_description_with, loss_kind_label, loss_kind_label_with, open_export_window,
};
pub use external_problems::{
    ExternalProblems, ExternalProblemsChanged, ExternalSet, ExternalSetKey, external_problems,
    external_sources,
};
pub use file_problems::{diagnostic_text, file_text, generator_text, problem_text, read_only_text};
pub use find_replace_panel::{
    FIND_NEXT_COMMAND_ID, FIND_PANEL_NAME, FIND_PREVIOUS_COMMAND_ID, FIND_REPLACE_COMMAND_ID,
    FindReplacePanelRegistration, FindReplacePanelView, OpenFoundFile, OpenedFound,
    SEARCH_COMMAND_ID,
};
pub use hikari_shell::{ShownLines, shown_lines};
pub use minor_dialogs::{
    MediaHelperPath, begin_mkv_import, lyrics_problem_text, register_minor_dialogs,
};
pub use problems_panel::{
    ADD_QC_NOTE_COMMAND_ID, CaretQuickFix, EFFECTS_SOURCE, EffectsProblemsSource,
    PROBLEMS_PANEL_NAME, ProblemEntryKind, ProblemListEntry, ProblemsPanelRegistration,
    ProblemsPanelView, QC_DELETE_ALL_COMMAND_ID, QC_EXPORT_COMMAND_ID,
    QC_IMPORT_CLIPBOARD_COMMAND_ID, QC_IMPORT_COMMAND_ID, QC_MARK_ALL_NOT_DONE_COMMAND_ID,
    QC_NOTES_COMMAND_ID, QC_UNSUPPORTED_REASON, READING_SOURCE, ReadingProblemsSettings,
    ReadingProblemsSource, SHOW_PROBLEMS_COMMAND_ID, SeverityCountChip, SourceCountChip,
    TURN_INTO_NOTE_COMMAND_ID, apply_problem_fix, compute_graph_line_problems,
    compute_graph_line_problems_with, compute_reading_problems, compute_reading_problems_with,
    problem_markers, qc_notes_menu_rows, qc_notes_panel, quick_fixes_at_caret, seam_severity,
    severity_from_id, severity_id,
};
pub use resample_dialog::{
    Aspect, RESAMPLE_COMMAND_ID, ResampleDialogEvent, ResampleDialogView, ResampleVideoMatrix,
    open_resample_window,
};
pub use resample_interpolate::{ComparisonController, ResolutionMismatchPrompt};
pub use resolution_change::change_resolution_with_notices;
pub use script_properties_dialog::{
    SCRIPT_PROPERTIES_COMMAND_ID, ScriptPropertiesDialogView, ScriptPropertiesEvent,
    open_script_properties_window, wrap_style_labels,
};
pub use select_lines_dialog::{
    SELECT_LINES_COMMAND_ID, SelectLinesDialogEvent, SelectLinesDialogView,
    open_select_lines_window, select_line_from_video, select_lines_visible_on_video,
    select_lines_with_style,
};
pub use shared_problems::{SharedProblems, SharedProblemsChanged, shared_problems};
pub use shift_times_panel::{
    SHIFT_TIMES_HOTKEY_COMMAND_ID, SHIFT_TIMES_PANEL_NAME, SHOW_SHIFT_TIMES_COMMAND_ID,
    SHOW_TIMING_POSTPROCESSOR_COMMAND_ID, ShiftTimesPanel, ShiftTimesPanelRegistration,
    TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID, run_shift_times,
};
pub use shift_times_state::{apply_timing_layout_preset, set_audio_mark};
pub use style_list_actions::CLEAN_STYLES_COMMAND_ID;
pub use style_manager_panel::{
    BORDER_STYLES, BorderStyleOption, CatalogRowInfo, STYLE_ENCODINGS, STYLE_MANAGER_COMMAND_ID,
    STYLE_MANAGER_PANEL_NAME, StyleColourPopover, StyleColourSlot, StyleEditorLayoutReport,
    StyleEditorState, StyleEncodingOption, StyleManagerPanelRegistration, StyleManagerView,
};
pub use style_manager_window::{CopyTarget, StyleStep};
pub use styles_panel::StylesPanelView;
pub use timing_assistant::{
    TIMING_ASSISTANT_ACCEPT_COMMAND_ID, TIMING_ASSISTANT_COMMAND_ID, TimingAssistantView,
    register_timing_helper_commands,
};
pub use timing_postprocessor_panel::{
    TIMING_POSTPROCESSOR_PANEL_NAME, TimingPostprocessorPanel,
    TimingPostprocessorPanelRegistration, open_timing_assistant, run_timing_postprocessor,
};
pub use translation_matching::{
    PASTE_TRANSLATION_COMMAND_ID, TRANSLATION_MATCHING_COMMAND_ID, TranslationMatchingView,
    can_shift_translation, paste_translation_file, shift_translation,
};
pub use translation_panel::{
    ORIGINAL_PANEL_NAME, OriginalTextPanelRegistration, OriginalTextPanelView,
    TRANSLATION_MODE_COMMAND_ID, TranslationModeChange, TranslationModeHook,
    translation_mode_available, translation_mode_available_for, translation_mode_on,
    turn_off_translation_mode_now, turn_off_translation_mode_of, turn_on_translation_mode,
};

struct ActiveDocReadHost<'a> {
    id: DocumentId,
    name: Vec<u8>,
    session: &'a DocumentSession,
    error: Option<String>,
}

impl FindReplaceHost for ActiveDocReadHost<'_> {
    fn current_id(&self) -> Option<DocumentId> {
        Some(self.id)
    }

    fn tab_ids(&self) -> Vec<DocumentId> {
        vec![self.id]
    }

    fn tab_name(&self, id: DocumentId) -> Option<Vec<u8>> {
        (id == self.id).then(|| self.name.clone())
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        (id == self.id).then_some(self.session)
    }

    fn session_mut(&mut self, _id: DocumentId) -> Option<&mut DocumentSession> {
        None
    }

    fn ask(&mut self, _question: FindQuestion, expects_answer: bool) -> Option<FindAnswer> {
        expects_answer.then_some(FindAnswer::Ok)
    }

    fn log_line(&mut self, line: FindLog) {
        if matches!(
            line.kind,
            FindLogKind::InvalidRegex | FindLogKind::MatchError
        ) && self.error.is_none()
        {
            self.error = Some(String::from_utf8_lossy(&line.text).into_owned());
        }
    }

    fn show_line(
        &mut self,
        _document: DocumentId,
        _line: LineId,
        _keep_selection: bool,
        _role: i32,
        _start: usize,
        _end: usize,
    ) {
    }

    fn list_files(
        &mut self,
        _folder: &[u8],
        _filter: &[u8],
        _subfolders: bool,
        _hidden: bool,
    ) -> Option<Vec<Vec<u8>>> {
        None
    }

    fn read_file(&mut self, _path: &[u8]) -> Option<Vec<u16>> {
        None
    }

    fn file_exists(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn backup_file(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn write_file(&mut self, _path: &[u8], _text: &[u16]) -> FileWrite {
        FileWrite::Failed
    }

    fn rewriting_damages(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn open_file(&mut self, _path: &[u8]) -> Option<Option<DocumentId>> {
        None
    }
}

struct ActiveDocMutHost<'a> {
    id: DocumentId,
    name: Vec<u8>,
    session: &'a mut DocumentSession,
    replaced: usize,
    error: Option<String>,
}

impl FindReplaceHost for ActiveDocMutHost<'_> {
    fn current_id(&self) -> Option<DocumentId> {
        Some(self.id)
    }

    fn tab_ids(&self) -> Vec<DocumentId> {
        vec![self.id]
    }

    fn tab_name(&self, id: DocumentId) -> Option<Vec<u8>> {
        (id == self.id).then(|| self.name.clone())
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        (id == self.id).then_some(&*self.session)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        (id == self.id).then_some(&mut *self.session)
    }

    fn ask(&mut self, question: FindQuestion, expects_answer: bool) -> Option<FindAnswer> {
        if question.info == FindQuestionInfo::Replaced
            && let Ok(text) = std::str::from_utf8(&question.argument)
            && let Ok(count) = text.parse::<usize>()
        {
            self.replaced = count;
        }
        expects_answer.then_some(FindAnswer::Ok)
    }

    fn log_line(&mut self, line: FindLog) {
        if matches!(
            line.kind,
            FindLogKind::InvalidRegex | FindLogKind::MatchError
        ) && self.error.is_none()
        {
            self.error = Some(String::from_utf8_lossy(&line.text).into_owned());
        }
    }

    fn show_line(
        &mut self,
        _document: DocumentId,
        _line: LineId,
        _keep_selection: bool,
        _role: i32,
        _start: usize,
        _end: usize,
    ) {
    }

    fn list_files(
        &mut self,
        _folder: &[u8],
        _filter: &[u8],
        _subfolders: bool,
        _hidden: bool,
    ) -> Option<Vec<Vec<u8>>> {
        None
    }

    fn read_file(&mut self, _path: &[u8]) -> Option<Vec<u16>> {
        None
    }

    fn file_exists(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn backup_file(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn write_file(&mut self, _path: &[u8], _text: &[u16]) -> FileWrite {
        FileWrite::Failed
    }

    fn rewriting_damages(&mut self, _path: &[u8]) -> bool {
        false
    }

    fn open_file(&mut self, _path: &[u8]) -> Option<Option<DocumentId>> {
        None
    }
}

pub fn is_empty_command_args(args: &Value) -> bool {
    match args {
        Value::Null => true,
        Value::Object(map) => map.is_empty(),
        _ => false,
    }
}

pub fn run_find_replace_command(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    if is_empty_command_args(args) {
        return if hikari_shell::show_panel(FIND_PANEL_NAME, cx) {
            Ok(json!({ "panel": FIND_PANEL_NAME }))
        } else {
            Err(CommandError::Execution("the Find panel is not here".into()))
        };
    }
    let Some(map) = args.as_object() else {
        return Err(CommandError::Execution(
            "GLOBAL_FIND_REPLACE expects a JSON object".into(),
        ));
    };
    let find = map
        .get("find")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CommandError::Execution("GLOBAL_FIND_REPLACE requires non-empty string `find`".into())
        })?;
    let replace = map.get("replace").and_then(Value::as_str).unwrap_or("");
    let regex = map.get("regex").and_then(Value::as_bool).unwrap_or(false);
    let match_case = map
        .get("match_case")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let replace_all = map
        .get("replace_all")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let include_comments = map
        .get("include_comments")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let styles = map.get("styles").and_then(Value::as_str).unwrap_or("");

    let (doc_id, name, session_entity) = {
        let Some(ws_handle) = cx.try_global::<WorkspaceHandle>() else {
            return Err(CommandError::Execution("workspace unavailable".into()));
        };
        let ws = ws_handle.0.read(cx);
        let Some(doc_id) = ws.active_document() else {
            return Err(CommandError::Execution("no open document".into()));
        };
        let Some(session_entity) = ws.session_entity(doc_id) else {
            return Err(CommandError::Execution("active session unavailable".into()));
        };
        let name = ws
            .destination(doc_id)
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned().into_bytes())
            .unwrap_or_else(|| format!("Untitled {}", doc_id.0).into_bytes());
        (doc_id, name, session_entity)
    };

    let regex_engine: Arc<dyn RegexEngine> = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|s| s.regex_engine().clone())
        .unwrap_or_else(|| Arc::new(NoopRegexEngine));

    let opts = FindReplaceSettings {
        scope: FindScope::Document,
        replace_shown: replace_all,
        find: find.as_bytes().to_vec(),
        replace: replace.as_bytes().to_vec(),
        styles: styles.as_bytes().to_vec(),
        field: FindField::Text,
        lines: FindLines::All,
        match_case,
        regex,
        in_text: FindInText::All,
        include_comments,
        ..FindReplaceSettings::default()
    };

    if replace_all {
        let (replaced, revision, err) = session_entity.update(cx, |doc, cx| {
            doc.update_session(cx, |session| {
                let mut engine = FindReplace::new(regex_engine);
                let mut host = ActiveDocMutHost {
                    id: doc_id,
                    name,
                    session,
                    replaced: 0,
                    error: None,
                };
                engine.replace_all(&mut host, &opts);
                let rev = host.session.revision();
                (host.replaced, rev, host.error)
            })
        });
        if let Some(err) = err {
            return Err(CommandError::Execution(err));
        }
        Ok(json!({
            "matches": replaced,
            "replaced": replaced,
            "revision": revision,
        }))
    } else {
        let (matches, revision, err) = {
            let doc = session_entity.read(cx);
            let mut engine = FindReplace::new(regex_engine);
            let mut host = ActiveDocReadHost {
                id: doc_id,
                name,
                session: doc.session(),
                error: None,
            };
            engine.find_all_in_current(&mut host, &opts);
            let matches = engine.results().iter().filter(|r| !r.header).count();
            (matches, doc.session().revision(), host.error)
        };
        if let Some(err) = err {
            return Err(CommandError::Execution(err));
        }
        Ok(json!({
            "matches": matches,
            "replaced": 0,
            "revision": revision,
        }))
    }
}

fn is_symlink_path(path: &Path) -> bool {
    fs::symlink_metadata(path)
        .ok()
        .is_some_and(|meta| meta.file_type().is_symlink())
}

fn run_export_command(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let Some(map) = args.as_object() else {
        return Err(CommandError::Execution(
            "GLOBAL_EXPORT_SUBS_AS expects a JSON object".into(),
        ));
    };
    let path_str = map
        .get("path")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| {
            CommandError::Execution("GLOBAL_EXPORT_SUBS_AS requires non-empty `path`".into())
        })?;
    let dest = PathBuf::from(path_str);
    if !dest.is_absolute() {
        return Err(CommandError::Execution(
            "GLOBAL_EXPORT_SUBS_AS requires an absolute `path`".into(),
        ));
    }
    if is_symlink_path(&dest) || dest.parent().is_some_and(is_symlink_path) {
        return Err(CommandError::Execution(
            "refusing to export through symlink path".into(),
        ));
    }
    if fs::symlink_metadata(&dest)
        .ok()
        .is_some_and(|meta| meta.is_dir())
    {
        return Err(CommandError::Execution(
            "refusing to export over existing directory".into(),
        ));
    }

    let format_id = map.get("format").and_then(Value::as_str).unwrap_or("ass");
    let target = format_meta_by_id(&format_id.to_ascii_lowercase())
        .ok_or_else(|| CommandError::Execution(format!("unknown export format `{format_id}`")))?;

    let scope = match map.get("lines") {
        None => ExportLineScope::All,
        Some(value) => value
            .as_str()
            .and_then(ExportLineScope::from_id)
            .ok_or_else(|| {
                CommandError::Execution("`lines` must be `all`, `selected` or `shown`".into())
            })?,
    };

    let mut requested_filters = Vec::new();
    if let Some(filters_val) = map.get("filters") {
        let Some(arr) = filters_val.as_array() else {
            return Err(CommandError::Execution(
                "`filters` must be an array of filter names".into(),
            ));
        };
        for item in arr {
            let Some(name) = item.as_str() else {
                return Err(CommandError::Execution(
                    "every filter entry must be a string".into(),
                ));
            };
            requested_filters.push(name.to_owned());
        }
    }

    if !requested_filters.is_empty() {
        commit_pending_edits(cx);
    }
    let (mut working_doc, mut options, is_ass_of_hss) = {
        let Some(ws_handle) = cx.try_global::<WorkspaceHandle>() else {
            return Err(CommandError::Execution("workspace unavailable".into()));
        };
        let ws = ws_handle.0.read(cx);
        let Some(session_entity) = ws.active_session_entity() else {
            return Err(CommandError::Execution("no open document".into()));
        };
        let hss = ws.active_document().and_then(|id| HssExport::of(id, cx));
        if target.format == ExportFormat::Ass
            && session_entity.read(cx).document().parts().format != SubtitleFormat::Ass
        {
            let reason = with_app_i18n(cx, |i| i.get("export-only-an-ass-file-can").into_owned());
            return Err(CommandError::Execution(reason));
        }
        let own = (ws.active_document())
            .filter(|_| target.format == ExportFormat::Ass || hss.is_some())
            .and_then(|id| ws.destination(id));
        if let Some(reason) = export_dialog::kept_file_text(&dest, own, cx) {
            return Err(CommandError::Execution(reason));
        }
        let document = export_dialog::document_with_draft(session_entity.read(cx));
        let options = ExportOptions {
            lines: scope.lines(&session_entity, cx),
            ..Default::default()
        };
        let is_ass_of_hss = hss.is_some() && target.format == ExportFormat::Ass;
        let (document, options) = match hss {
            Some(hss) => hss
                .compile(&document, &dest, target.format, &options)
                .map_err(|why| CommandError::Execution(why.text(cx)))?,
            None => (document, options),
        };
        (document, options, is_ass_of_hss)
    };

    let mut ran_steps = Vec::new();
    if !requested_filters.is_empty() {
        let available = available_steps(&[]);
        let mut recipe = new_step_list(&available);
        for req in &requested_filters {
            let matched = available
                .iter()
                .find(|s| s.id == *req || s.aegisub_name.eq_ignore_ascii_case(req))
                .ok_or_else(|| CommandError::Execution(format!("unknown export filter `{req}`")))?;
            if let Some(step) = recipe.steps.iter_mut().find(|s| s.id == matched.id) {
                step.on = true;
            }
        }
        let cancel = AtomicBool::new(false);
        let ctx = ExportStepsContext {
            timecodes: export_dialog::export_frame_times(cx),
            filters: None,
            started: None,
        };
        let before = working_doc.clone();
        let steps_result = run_export_steps(working_doc, &recipe, &available, ctx, &cancel);
        if steps_result.failed {
            let failed = steps_result
                .steps
                .iter()
                .find(|s| s.state == ExportStepState::Failed)
                .map(|s| s.name.as_str())
                .unwrap_or("export filter");
            return Err(CommandError::Execution(format!(
                "export filter `{failed}` failed"
            )));
        }
        for step in &steps_result.steps {
            if step.state == ExportStepState::Done {
                ran_steps.push(step.name.clone());
            }
        }
        export_dialog::keep_step_lines(&mut options.lines, &before, &steps_result.document);
        working_doc = steps_result.document;
    }

    let exported = export_document(&working_doc, target.format, &options);
    if !exported.refusal.is_empty() {
        let reason = export_dialog::refusal_text(&exported.refusal, cx);
        return Err(CommandError::Execution(reason));
    }
    let mut bytes = exported.bytes;
    if is_ass_of_hss && has_changed_generated_lines(&bytes) {
        bytes = without_source_stamp(&bytes);
    }
    export_dialog::write_export(&dest, &bytes)
        .map_err(|err| CommandError::Execution(err.text(&dest, cx)))?;

    Ok(json!({
        "path": path_str,
        "format": target.id,
        "bytes": bytes.len(),
        "steps": ran_steps,
    }))
}

fn require_open_document(cx: &App) -> CommandAvailability {
    if needs_met(&[Need::Document], cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

type QcMenuCommand = (
    &'static str,
    fn(&mut ProblemsPanelView, &mut gpui::Context<ProblemsPanelView>),
    fn(&App) -> CommandAvailability,
);

/// Registers all B6a/B6b L3 tool panels (`PanelRegistrationStore`) and global commands
/// (`CommandRegistry`, including `GLOBAL_SHIFT_TIMES`, `GLOBAL_TIMING_POSTPROCESSOR`, and
/// `GLOBAL_EXPORT_SUBS_AS`) on `cx`.
pub fn register_tools_ui(cx: &mut App, style_catalog_dir: PathBuf) {
    cx.set_global(style_manager_window::StyleCatalogDir(style_catalog_dir));
    cx.set_global(hikari_shell::NewFileStylesSource(
        style_catalogues::new_file_styles,
    ));
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(FindReplacePanelRegistration);
            store.register(ShiftTimesPanelRegistration);
            store.register(TimingPostprocessorPanelRegistration);
            store.register(StyleManagerPanelRegistration);
            store.register(ProblemsPanelRegistration);
            store.register(OriginalTextPanelRegistration);
        });
    }

    problems_panel::ensure_qc_notes_panel(cx);
    hikari_shell::register_panel_menu(cx, PROBLEMS_PANEL_NAME, |_| qc_notes_menu_rows());

    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(SHIFT_TIMES_HOTKEY_COMMAND_ID, |_args, _window, cx| {
                let outcome = run_shift_times(cx)
                    .map_err(|problem| CommandError::Execution(problem.to_string()))?;
                Ok(json!({
                    "end_correction_skipped": outcome.end_correction_skipped,
                    "centering_skipped": outcome.centering_skipped,
                }))
            });
            reg.set_needs(SHIFT_TIMES_HOTKEY_COMMAND_ID, &[Need::Document]);

            reg.register_handler(
                TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID,
                |_args, _window, cx| {
                    let outcome = run_timing_postprocessor(cx)
                        .map_err(|problem| CommandError::Execution(problem.to_string()))?;
                    Ok(json!({
                        "end_correction_skipped": outcome.end_correction_skipped,
                        "centering_skipped": outcome.centering_skipped,
                    }))
                },
            );
            reg.set_needs(TIMING_POSTPROCESSOR_HOTKEY_COMMAND_ID, &[Need::Document]);

            register_timing_helper_commands(reg);
            translation_panel::register_translation_mode_state(reg);
            translation_matching::register_translation_matching_commands(reg);

            reg.register_handler(EXPORT_COMMAND_ID, |args, window, cx| {
                if is_empty_command_args(args) {
                    open_export_window(window, cx)?;
                    return Ok(json!({ "dialog": "export" }));
                }
                run_export_command(args, cx)
            });
            reg.set_needs(EXPORT_COMMAND_ID, &[Need::Document]);

            if reg.descriptor(FIND_REPLACE_COMMAND_ID).is_none() {
                reg.register(CommandDescriptor::custom(
                    FIND_REPLACE_COMMAND_ID,
                    HotkeyWindow::Global,
                ));
            }
            reg.register_handler(FIND_REPLACE_COMMAND_ID, |args, _window, cx| {
                run_find_replace_command(args, cx)
            });

            if reg.descriptor(ADD_QC_NOTE_COMMAND_ID).is_none() {
                reg.register(CommandDescriptor::custom(
                    ADD_QC_NOTE_COMMAND_ID,
                    HotkeyWindow::Global,
                ));
            }
            reg.register_handler(ADD_QC_NOTE_COMMAND_ID, |args, _window, cx| {
                let ms = args.get("ms").and_then(Value::as_i64);
                problems_panel::in_shown_qc_notes_panel(cx, move |panel, window, cx| {
                    panel.start_adding(ms, window, cx);
                });
                Ok(json!({ "panel": PROBLEMS_PANEL_NAME, "addQcNote": true }))
            });
            reg.register(CommandDescriptor::custom(
                SHOW_PROBLEMS_COMMAND_ID,
                HotkeyWindow::Global,
            ));
            reg.register_handler(SHOW_PROBLEMS_COMMAND_ID, |args, _window, cx| {
                if let Some(id) = args.get("document").and_then(Value::as_u64).map(DocumentId)
                    && let Some(workspace) = cx
                        .try_global::<WorkspaceHandle>()
                        .map(|handle| handle.0.clone())
                {
                    workspace.update(cx, |workspace, cx| {
                        workspace.set_active(id, cx);
                    });
                }
                let line = args.get("line").and_then(Value::as_u64).map(LineId);
                let block = args.get("block").and_then(Value::as_str).map(str::to_owned);
                problems_panel::in_shown_qc_notes_panel(cx, move |panel, window, cx| {
                    panel.show_problems(line, block.as_deref(), window, cx);
                });
                Ok(json!({ "panel": PROBLEMS_PANEL_NAME }))
            });
            reg.register(CommandDescriptor::custom(
                TURN_INTO_NOTE_COMMAND_ID,
                HotkeyWindow::Global,
            ));
            reg.register_handler(TURN_INTO_NOTE_COMMAND_ID, |_args, _window, cx| {
                Ok(json!({ "turned": problems_panel::turn_comment_into_note(cx) }))
            });
            reg.set_availability(
                TURN_INTO_NOTE_COMMAND_ID,
                problems_panel::turn_into_note_availability,
            );
            for (cmd, forward) in [
                (problems_panel::NEXT_QC_NOTE_COMMAND_ID, true),
                (problems_panel::PREVIOUS_QC_NOTE_COMMAND_ID, false),
            ] {
                if reg.descriptor(cmd).is_none() {
                    reg.register(CommandDescriptor::custom(cmd, HotkeyWindow::Global));
                }
                reg.register_handler(cmd, move |_args, _window, cx| {
                    let moved = problems_panel::step_qc_note(forward, cx);
                    Ok(json!({ "moved": moved }))
                });
                reg.set_availability(cmd, require_open_document);
            }
            if reg
                .descriptor(problems_panel::QUICK_FIX_COMMAND_ID)
                .is_none()
            {
                reg.register(CommandDescriptor::custom(
                    problems_panel::QUICK_FIX_COMMAND_ID,
                    HotkeyWindow::Global,
                ));
            }
            reg.register_handler(problems_panel::QUICK_FIX_COMMAND_ID, |_args, window, cx| {
                let Some(window) = window else {
                    return Err(CommandError::WindowRequired(
                        problems_panel::QUICK_FIX_COMMAND_ID.into(),
                    ));
                };
                if !problems_panel::quick_fix_in_panel(window, cx) {
                    problems_panel::quick_fix_at_caret(window, cx);
                }
                Ok(json!({ "handled": true }))
            });
            reg.set_availability(
                ADD_QC_NOTE_COMMAND_ID,
                problems_panel::add_qc_note_availability,
            );

            let qc_menu_commands: [QcMenuCommand; 5] = [
                (
                    QC_IMPORT_COMMAND_ID,
                    ProblemsPanelView::open_qc_import,
                    problems_panel::add_qc_note_availability,
                ),
                (
                    QC_IMPORT_CLIPBOARD_COMMAND_ID,
                    ProblemsPanelView::import_qc_clipboard,
                    problems_panel::qc_import_clipboard_availability,
                ),
                (
                    QC_EXPORT_COMMAND_ID,
                    ProblemsPanelView::open_qc_export,
                    problems_panel::qc_export_availability,
                ),
                (
                    QC_MARK_ALL_NOT_DONE_COMMAND_ID,
                    |p, cx| {
                        p.mark_all_qc_notes_not_done(cx);
                    },
                    problems_panel::qc_mark_all_not_done_availability,
                ),
                (
                    QC_DELETE_ALL_COMMAND_ID,
                    ProblemsPanelView::delete_all_qc_notes,
                    problems_panel::qc_delete_all_availability,
                ),
            ];
            for (cmd, run, availability) in qc_menu_commands {
                if reg.descriptor(cmd).is_none() {
                    reg.register(CommandDescriptor::custom(cmd, HotkeyWindow::Global));
                }
                reg.register_handler(cmd, move |_args, _window, cx| {
                    problems_panel::in_shown_qc_notes_panel(cx, move |panel, _window, cx| {
                        run(panel, cx);
                    });
                    Ok(json!({ "panel": PROBLEMS_PANEL_NAME, "command": cmd }))
                });
                reg.set_availability(cmd, availability);
            }

            type DialogOpener = fn(Option<&mut gpui::Window>, &mut App) -> Result<(), CommandError>;
            let dialogs: [(&str, &str, &'static [Need], DialogOpener); 3] = [
                (
                    SELECT_LINES_COMMAND_ID,
                    "select_lines",
                    &[Need::ActiveLine],
                    open_select_lines_window,
                ),
                (
                    SCRIPT_PROPERTIES_COMMAND_ID,
                    "script_properties",
                    &[Need::Document],
                    open_script_properties_window,
                ),
                (
                    RESAMPLE_COMMAND_ID,
                    "resample",
                    &[Need::Document],
                    open_resample_window,
                ),
            ];
            for (cmd, dialog, needs, open) in dialogs {
                if reg.descriptor(cmd).is_none() {
                    reg.register(CommandDescriptor::custom(cmd, HotkeyWindow::Global));
                }
                reg.register_handler(cmd, move |_args, window, cx| {
                    open(window, cx)?;
                    Ok(json!({ "dialog": dialog }))
                });
                reg.set_needs(cmd, needs);
            }

            if reg.descriptor(STYLE_MANAGER_COMMAND_ID).is_none() {
                reg.register(CommandDescriptor::custom(
                    STYLE_MANAGER_COMMAND_ID,
                    HotkeyWindow::Global,
                ));
            }
            reg.register_handler(STYLE_MANAGER_COMMAND_ID, |args, window, cx| {
                let request = if args.get("tier").and_then(Value::as_str) == Some("cloud") {
                    style_manager_window::StyleManagerRequest::ShowCloudTier
                } else {
                    style_manager_window::StyleManagerRequest::ShowActiveLineStyle
                };
                style_manager_window::request_style_manager(request, window, cx)?;
                Ok(json!({ "dialog": "style_manager" }))
            });
            reg.set_needs(STYLE_MANAGER_COMMAND_ID, &[Need::Document]);

            style_edit_request::register(reg);
            reg.register_handler(CLEAN_STYLES_COMMAND_ID, |_args, _window, cx| {
                cx.defer(style_list_actions::run_clean_styles);
                Ok(Value::Null)
            });
            reg.set_needs(CLEAN_STYLES_COMMAND_ID, &[Need::Document]);
        });
        attachments_window::register_attachments_command(cx);
    }
}
