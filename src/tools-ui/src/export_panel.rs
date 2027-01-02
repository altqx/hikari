mod before_export;
mod failed_steps;
mod layout;
mod line_counts;
mod notices;
mod panel;
mod plugin_formats;
mod recipes;
mod report;
mod run;
mod srv3_table;
mod step_settings;
mod versions;
mod written;

use std::cell::Cell;
use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, Context, Entity, FocusHandle, Global,
    ScrollHandle, Subscription,
};
use hikari_document::{
    Command, DocumentId, LineId, SaveError, Selection, SharedLine, SubtitleDocument, atomic_write,
};
use hikari_export::{
    ExportFormat, ExportLoss, ExportOptions, Srv3StyleOptions, TtmlProfile, set_srv3_style_options,
    srv3_style_options,
};
use hikari_hss_session::{HSS_EXTENSION, HssBinding};
use hikari_i18n::{FluentArgs, FluentValue, I18n};
use hikari_seams::{EditorField, TextOffsetSpace};
use hikari_settings::{SettingValue, SettingsStorage as _, WindowId, find_setting, ids};
use hikari_shell::{
    CommandRegistry, DocumentSessionChanged, DocumentSessionEntity, EditorFocusEntity,
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, I18nEntity, I18nHandle,
    LocaleChanged, SaveFileRequest, SettingsEntity, WorkspaceChanged, WorkspaceEntity,
    all_files_filter, commit_pending_edits, show_line_in_grid, shown_lines, waiting_hss_lua,
};

use crate::hss_export::{
    AskAboutLua, HssExport, HssNotExported, HssVersion, remember_finished_ass, srv3_options_to_save,
};
use hikari_subtitle::SubtitleFormat;
use hikari_text_encoding::{Encoded, encode_utf8, reopen_encodings};
use hikari_tools::AegisubFrameTimes;
use hikari_tools::export_steps::{
    ExportFilterError, ExportFilterRunner, ExportRecipe, ExportScriptInfo, ExportStepSettings,
    ExportStepState, export_filters_line,
};
use hikari_workspace::nearest_project_root;
use hikari_workspace::project_file::{ProjectFile, current_export_format};
use serde_json::{Map, Value, json};

pub use before_export::BeforeExportState;
use before_export::{StepsUi, text as t};
use layout::ExportWidgets;
use line_counts::LineCounts;
pub use panel::{EXPORT_PANEL_NAME, ExportPanel, ExportPanelRegistration, open_export_panel};
use panel::{forget_run, move_form, refresh_run_card, remember_run};
use plugin_formats::plugin_formats;
pub use plugin_formats::{
    PluginExport, PluginExportDone, PluginExportFormat, PluginExported, PluginExports,
};
use recipes::RecipeStore;
use report::ReportList;
pub use report::{ExportLossGroup, ExportReport};
use run::{ExportJob, ExportOutcome, PROGRESS_INTERVAL, RunSignals, RunningExport, WrittenExport};
use srv3_table::Srv3Colours;
use versions::HssChoices;
use written::{WrittenFile, WrittenFiles};

pub const EXPORT_COMMAND_ID: &str = "GLOBAL_EXPORT_SUBS_AS";
const MUX_COMMAND: &str = "GLOBAL_MUX_TO_MKV";

#[derive(Default)]
struct ExportFiltersToSave(HashMap<DocumentId, String>);

impl Global for ExportFiltersToSave {}

/// The `[Aegisub Project Garbage]` `Export Filters` value qt-final writes when `document` is saved:
/// the Before Export steps that were on in its last successful export, `|`-separated in Aegisub's
/// filter names. `None` until an export since it opened ran steps.
pub fn export_filters_to_save(document: DocumentId, cx: &App) -> Option<Vec<u8>> {
    let line = cx.try_global::<ExportFiltersToSave>()?.0.get(&document)?;
    Some(line.clone().into_bytes())
}

/// The active video's frame times, or the open timecodes file's, for steps that need them.
pub struct ExportFrameTimes(pub fn(&App) -> Option<AegisubFrameTimes>);

impl Global for ExportFrameTimes {}

/// The active video's frame rate.
pub struct ExportVideoFps(pub fn(&App) -> Option<f64>);

impl Global for ExportVideoFps {}

fn video_fps(cx: &App) -> Option<f64> {
    (cx.try_global::<ExportVideoFps>())
        .and_then(|fps| (fps.0)(cx))
        .filter(|fps| *fps > 0.0)
}

/// The loaded scripts whose export filters can run before an export.
#[derive(Default)]
pub struct LoadedExportScripts {
    pub scripts: Vec<ExportScriptInfo>,
    pub runner: Option<Arc<dyn ExportFilterRunner>>,
}

pub type StepSettingsHandler = Rc<dyn Fn(ExportStepSettings, &mut App)>;
pub type StepSettingsAnswer = Result<AnyView, ExportFilterError>;
pub type StepSettingsReady = Box<dyn FnOnce(StepSettingsAnswer, &mut App)>;
pub type StepSettingsNow = Box<dyn FnOnce(&App) -> Option<ExportStepSettings>>;

/// Asks a script for the settings its export filter offers.
pub struct ScriptSettingsRequest {
    pub script_file: String,
    pub filter_name: String,
    pub document: SubtitleDocument,
    /// Set once nobody waits for the answer.
    pub cancel: Arc<AtomicBool>,
    /// The step's settings when the script has answered; `None` when nobody waits any more.
    pub settings: StepSettingsNow,
    /// Gets the settings when the controls are ready and after every change.
    pub on_change: StepSettingsHandler,
    pub on_ready: StepSettingsReady,
}

pub struct ExportScripts {
    pub loaded: fn(&App) -> LoadedExportScripts,
    pub ask_settings: fn(ScriptSettingsRequest, &mut App),
}

impl Global for ExportScripts {}

fn loaded_scripts(cx: &App) -> LoadedExportScripts {
    (cx.try_global::<ExportScripts>())
        .map(|scripts| (scripts.loaded)(cx))
        .unwrap_or_default()
}

pub(crate) fn export_frame_times(cx: &App) -> Option<AegisubFrameTimes> {
    cx.try_global::<ExportFrameTimes>()
        .and_then(|times| (times.0)(cx))
}

const EXPORT_FPS: RangeInclusive<f64> = 1.0..=1000.0;
const DEFAULT_FPS: f64 = 23.976;
const MAX_REMEMBERED_EXPORTS: usize = 100;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExportFormatMeta {
    pub id: &'static str,
    pub format: ExportFormat,
    pub extension: &'static str,
    pub display_name: &'static str,
}

/// Where the choice for other files keeps the format last used for a `.hss`, apart from `format` of all other files.
const FORMAT_OF_HSS: &str = "hssFormat";

pub const EXPORT_FORMATS: [ExportFormatMeta; 11] = [
    ExportFormatMeta {
        id: "ass",
        format: ExportFormat::Ass,
        extension: "ass",
        display_name: "ASS",
    },
    ExportFormatMeta {
        id: "srt",
        format: ExportFormat::Srt,
        extension: "srt",
        display_name: "SRT",
    },
    ExportFormatMeta {
        id: "vtt",
        format: ExportFormat::WebVtt,
        extension: "vtt",
        display_name: "WebVTT",
    },
    ExportFormatMeta {
        id: "sbv",
        format: ExportFormat::Sbv,
        extension: "sbv",
        display_name: "SBV",
    },
    ExportFormatMeta {
        id: "text",
        format: ExportFormat::PlainText,
        extension: "txt",
        display_name: "Plain text",
    },
    ExportFormatMeta {
        id: "microdvd",
        format: ExportFormat::MicroDvd,
        extension: "sub",
        display_name: "MicroDVD",
    },
    ExportFormatMeta {
        id: "mpl2",
        format: ExportFormat::Mpl2,
        extension: "txt",
        display_name: "MPL2",
    },
    ExportFormatMeta {
        id: "tmplayer",
        format: ExportFormat::TMPlayer,
        extension: "txt",
        display_name: "TMPlayer",
    },
    ExportFormatMeta {
        id: "ttml",
        format: ExportFormat::Ttml,
        extension: "ttml",
        display_name: "TTML",
    },
    ExportFormatMeta {
        id: "dfxp",
        format: ExportFormat::Dfxp,
        extension: "dfxp",
        display_name: "DFXP",
    },
    ExportFormatMeta {
        id: "srv3",
        format: ExportFormat::Srv3,
        extension: "ytt",
        display_name: "srv3",
    },
];

pub fn format_meta_by_id(id: &str) -> Option<&'static ExportFormatMeta> {
    EXPORT_FORMATS.iter().find(|f| f.id == id)
}

fn formats_for(document: SubtitleFormat) -> Vec<&'static ExportFormatMeta> {
    EXPORT_FORMATS
        .iter()
        .filter(|meta| meta.format != ExportFormat::Ass || document == SubtitleFormat::Ass)
        .collect()
}

pub fn format_meta(format: ExportFormat) -> &'static ExportFormatMeta {
    EXPORT_FORMATS
        .iter()
        .find(|f| f.format == format)
        .unwrap_or(&EXPORT_FORMATS[0])
}

pub const fn format_takes_encoding(format: ExportFormat) -> bool {
    matches!(
        format,
        ExportFormat::Srt
            | ExportFormat::Sbv
            | ExportFormat::PlainText
            | ExportFormat::MicroDvd
            | ExportFormat::Mpl2
            | ExportFormat::TMPlayer
    )
}

pub const fn is_ttml_format(format: ExportFormat) -> bool {
    matches!(format, ExportFormat::Ttml | ExportFormat::Dfxp)
}

pub fn format_uses_frames(format: ExportFormat, options: &ExportOptions) -> bool {
    format == ExportFormat::MicroDvd
        || (is_ttml_format(format)
            && (options.ttml_frames || options.ttml_profile == TtmlProfile::Netflix))
}

pub fn is_valid_language_tag(tag: &str) -> bool {
    if tag.is_empty() {
        return true;
    }
    let mut parts = tag.split('-');
    let Some(first) = parts.next() else {
        return false;
    };
    if first.is_empty() || first.len() > 8 || !first.bytes().all(|b| b.is_ascii_alphabetic()) {
        return false;
    }
    for part in parts {
        if part.is_empty() || part.len() > 8 || !part.bytes().all(|b| b.is_ascii_alphanumeric()) {
            return false;
        }
    }
    true
}

/// Encodes UTF-8 `text` into one of [`reopen_encodings`], tracking any characters that cannot be represented.
pub fn encode_text_for_export(utf8_bytes: &[u8], encoding_name: &str) -> Encoded {
    let unchanged = || Encoded {
        bytes: utf8_bytes.to_vec(),
        unencodable: Vec::new(),
    };
    if matches!(encoding_name, "" | "UTF-8") {
        return unchanged();
    }
    let text = String::from_utf8_lossy(utf8_bytes);
    let Some(mut encoded) = encode_utf8(text.as_bytes(), encoding_name) else {
        return unchanged();
    };
    if !encoded.unencodable.is_empty() {
        let substituted = text.replace(encoded.unencodable.as_slice(), "?");
        if let Some(it) = encode_utf8(substituted.as_bytes(), encoding_name) {
            encoded.bytes = it.bytes;
        }
    }
    encoded
}

const ALL_LOSSES: [ExportLoss; 14] = [
    ExportLoss::Drawing,
    ExportLoss::Clip,
    ExportLoss::Transform,
    ExportLoss::Movement,
    ExportLoss::Fade,
    ExportLoss::Rotation,
    ExportLoss::Font,
    ExportLoss::Outline,
    ExportLoss::Colour,
    ExportLoss::Formatting,
    ExportLoss::Position,
    ExportLoss::Karaoke,
    ExportLoss::Effect,
    ExportLoss::Merged,
];

fn loss_description_id(loss: ExportLoss, format: ExportFormat) -> &'static str {
    match loss {
        ExportLoss::Drawing => "export-drawing-removed",
        ExportLoss::Clip => "export-clip-removed",
        ExportLoss::Transform => "export-animation-t-removed",
        ExportLoss::Movement => {
            if format == ExportFormat::WebVtt {
                "export-movement-kept-as-its-start"
            } else {
                "export-movement-removed"
            }
        }
        ExportLoss::Fade => "export-fade-removed",
        ExportLoss::Rotation => "export-rotation-or-shearing-removed",
        ExportLoss::Font => {
            if format == ExportFormat::Srv3 {
                "export-scale-or-spacing-tags-removed"
            } else {
                "export-font-size-scale-or-spacing"
            }
        }
        ExportLoss::Outline => {
            if format == ExportFormat::Srv3 {
                "export-border-shadow-or-blur-tags"
            } else {
                "export-border-shadow-blur-transparency-or"
            }
        }
        ExportLoss::Colour => "export-text-colour-removed",
        ExportLoss::Formatting => {
            if format == ExportFormat::Srv3 {
                "export-strikeout-removed"
            } else {
                "export-some-bold-italic-underline-or"
            }
        }
        ExportLoss::Position => {
            if is_ttml_format(format) {
                "export-position-approximated-by-the-nearest"
            } else {
                "export-position-or-alignment-removed"
            }
        }
        ExportLoss::Karaoke => "export-karaoke-timing-removed",
        ExportLoss::Effect => "export-scrolling-effect-removed",
        ExportLoss::Merged => "export-merged-with-overlapping-lines",
    }
}

pub fn loss_description_with(loss: ExportLoss, format: ExportFormat, i18n: &I18n) -> String {
    i18n.get(loss_description_id(loss, format)).into_owned()
}

fn loss_kind_label_id(loss: ExportLoss) -> &'static str {
    match loss {
        ExportLoss::Drawing => "export-drawing",
        ExportLoss::Clip => "export-clip",
        ExportLoss::Transform => "export-transform",
        ExportLoss::Movement => "export-movement",
        ExportLoss::Fade => "export-fade",
        ExportLoss::Rotation => "export-rotation",
        ExportLoss::Font => "export-font",
        ExportLoss::Outline => "export-outline",
        ExportLoss::Colour => "export-colour",
        ExportLoss::Formatting => "export-formatting",
        ExportLoss::Position => "export-position",
        ExportLoss::Karaoke => "export-karaoke",
        ExportLoss::Effect => "export-effect",
        ExportLoss::Merged => "export-merged",
    }
}

pub fn loss_kind_label_with(loss: ExportLoss, i18n: &I18n) -> String {
    i18n.get(loss_kind_label_id(loss)).into_owned()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportLineScope {
    All,
    Selected,
    Shown,
}

impl ExportLineScope {
    pub(crate) fn from_id(id: &str) -> Option<Self> {
        Some(match id {
            "all" => Self::All,
            "selected" => Self::Selected,
            "shown" => Self::Shown,
            _ => return None,
        })
    }

    /// The lines this choice writes; `None` writes every line.
    pub(crate) fn lines(
        self,
        session: &Entity<DocumentSessionEntity>,
        cx: &App,
    ) -> Option<BTreeSet<LineId>> {
        match self {
            Self::All => None,
            Self::Selected => Some(session.read(cx).selection().selected.clone()),
            Self::Shown => shown_lines(cx).map(|lines| lines.into_iter().collect()),
        }
    }
}

/// Adds the lines export steps created to a limited choice, so a step's output is always written.
pub(crate) fn keep_step_lines(
    lines: &mut Option<BTreeSet<LineId>>,
    before: &SubtitleDocument,
    after: &SubtitleDocument,
) {
    if let Some(lines) = lines {
        let known: BTreeSet<LineId> = before.lines().map(|line| line.id).collect();
        lines.extend(
            after
                .lines()
                .map(|line| line.id)
                .filter(|id| !known.contains(id)),
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExportQuestionKind {
    ReplaceExisting,
    UnencodableChars,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportQuestion {
    pub kind: ExportQuestionKind,
    text: String,
    detail: String,
    replaced: Vec<PathBuf>,
    consent: ExportConsent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ExportConsent {
    replace: Vec<PathBuf>,
    written: WrittenFiles,
    write_unencodable: bool,
}

impl ExportConsent {
    fn must_ask_about(&self, file: &Path) -> bool {
        file.exists()
            && !self.written.is_as_written(file)
            && !self.replace.iter().any(|f| f == file)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Srv3ColourSlot {
    Text,
    Outline,
    Shadow,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Srv3StyleUse {
    pub all: bool,
    pub selected: bool,
    pub shown: bool,
}

impl Srv3StyleUse {
    pub fn in_scope(self, scope: ExportLineScope) -> bool {
        match scope {
            ExportLineScope::All => self.all,
            ExportLineScope::Selected => self.selected,
            ExportLineScope::Shown => self.shown,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Srv3StyleRowState {
    pub style_name: String,
    pub used: Srv3StyleUse,
    pub built_in: bool,
    pub has_shadow: bool,
    pub options: Srv3StyleOptions,
    pub defaults: Srv3StyleOptions,
}

impl Srv3StyleRowState {
    pub fn is_custom(&self) -> bool {
        self.options != self.defaults
    }

    pub fn colour(&self, slot: Srv3ColourSlot) -> Option<u32> {
        match slot {
            Srv3ColourSlot::Text => self.options.current_word_text,
            Srv3ColourSlot::Outline => self.options.current_word_outline,
            Srv3ColourSlot::Shadow => self.options.current_word_shadow,
        }
    }

    fn set_colour(&mut self, slot: Srv3ColourSlot, colour: Option<u32>) {
        match slot {
            Srv3ColourSlot::Text => self.options.current_word_text = colour,
            Srv3ColourSlot::Outline => self.options.current_word_outline = colour,
            Srv3ColourSlot::Shadow => self.options.current_word_shadow = colour,
        }
    }
}

/// What to export from one document, and how its last export went.
pub struct ExportForm {
    panel_focus: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    editor_focus: Entity<EditorFocusEntity>,

    shown_in: Option<AnyWindowHandle>,
    document_id: DocumentId,
    document_key: String,
    formats: Vec<&'static ExportFormatMeta>,
    format: ExportFormat,
    plugin_format: Option<PluginExportFormat>,
    destination: String,
    line_scope: ExportLineScope,
    shown_lines: Option<BTreeSet<LineId>>,
    line_counts: LineCounts,
    options: ExportOptions,
    fps_text: String,
    follows_video_rate: bool,
    language_text: String,
    encoding_index: usize,

    srv3_rows: Vec<Srv3StyleRowState>,
    srv3_focus: Vec<srv3_table::Srv3RowFocus>,
    styles_changed: bool,
    srv3_show_all: bool,
    srv3_colours: Srv3Colours,
    before_export: BeforeExportState,
    recipes: RecipeStore,
    steps_ui: StepsUi,
    scroll: ScrollHandle,
    width: Rc<Cell<f32>>,
    mux: bool,
    is_hss: bool,
    hss_language: Option<String>,
    written: WrittenFiles,
    hss_choices: HssChoices,
    shown_file: PathBuf,

    question: Option<ExportQuestion>,
    asked_job: Option<Box<ExportJob>>,
    question_focus: FocusHandle,
    question_takes_focus: bool,
    problem: String,
    show_problems: bool,
    write_failed: bool,
    write_failed_text: String,
    problem_details: String,
    details_shown: bool,
    reported: bool,
    report: ExportReport,
    report_list: ReportList,
    running: Option<RunningExport>,
    stopped: bool,

    widgets: Option<ExportWidgets>,
    session_sub: Option<Subscription>,
    _subs: [Subscription; 2],
}

impl ExportForm {
    pub fn new(
        document: DocumentId,
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        editor_focus: Entity<EditorFocusEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        let i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify());
        let workspace_sub = cx.subscribe(&workspace, |this, _, event: &WorkspaceChanged, cx| {
            this.on_workspace(event, cx);
        });
        cx.observe_self(|_, cx| cx.defer(refresh_run_card)).detach();
        let mut this = Self {
            panel_focus: cx.focus_handle(),
            workspace,
            settings,
            editor_focus,
            shown_in: None,
            document_id: document,
            document_key: String::new(),
            formats: Vec::new(),
            format: ExportFormat::Srt,
            plugin_format: None,
            destination: String::new(),
            line_scope: ExportLineScope::All,
            shown_lines: None,
            line_counts: LineCounts::new(cx),
            options: ExportOptions::default(),
            fps_text: fps_text(DEFAULT_FPS),
            follows_video_rate: true,
            language_text: String::new(),
            encoding_index: 0,
            srv3_rows: Vec::new(),
            srv3_focus: Vec::new(),
            styles_changed: false,
            srv3_show_all: false,
            srv3_colours: Srv3Colours::default(),
            before_export: BeforeExportState::default(),
            recipes: RecipeStore::default(),
            steps_ui: StepsUi::default(),
            scroll: ScrollHandle::new(),
            width: Rc::default(),
            mux: false,
            is_hss: false,
            hss_language: None,
            written: WrittenFiles::default(),
            hss_choices: HssChoices::default(),
            shown_file: PathBuf::new(),
            question: None,
            asked_job: None,
            question_focus: cx.focus_handle(),
            question_takes_focus: false,
            problem: String::new(),
            show_problems: false,
            write_failed: false,
            write_failed_text: String::new(),
            problem_details: String::new(),
            details_shown: false,
            reported: false,
            report: ExportReport::default(),
            report_list: ReportList::new(cx),
            running: None,
            stopped: false,
            widgets: None,
            session_sub: None,
            _subs: [i18n_sub, workspace_sub],
        };
        this.load_choices(cx);
        this
    }

    pub fn format(&self) -> ExportFormat {
        self.format
    }

    pub fn format_id(&self) -> &str {
        match &self.plugin_format {
            Some(plugin) => &plugin.id,
            None => format_meta(self.format).id,
        }
    }

    fn extension(&self) -> &str {
        match &self.plugin_format {
            Some(plugin) => &plugin.extension,
            None => format_meta(self.format).extension,
        }
    }

    fn format_name(&self, cx: &App) -> String {
        match &self.plugin_format {
            Some(plugin) => plugin.name.clone(),
            None => format_choice_label(format_meta(self.format), cx),
        }
    }

    fn writes(&self, format: ExportFormat) -> bool {
        self.plugin_format.is_none() && self.format == format
    }

    pub fn destination(&self) -> &str {
        &self.destination
    }

    pub fn encoding_name(&self) -> &'static str {
        reopen_encodings()
            .get(self.encoding_index)
            .map_or("UTF-8", |e| e.name)
    }

    pub fn encoding_visible(&self) -> bool {
        self.plugin_format.is_none() && format_takes_encoding(self.format)
    }

    pub fn fps_visible(&self) -> bool {
        self.plugin_format.is_none() && format_uses_frames(self.format, &self.options)
    }

    pub fn merge_visible(&self) -> bool {
        self.plugin_format.is_none()
            && matches!(
                self.format,
                ExportFormat::Srt | ExportFormat::Sbv | ExportFormat::MicroDvd | ExportFormat::Mpl2
            )
    }

    pub fn srv3_styles_visible(&self) -> bool {
        self.writes(ExportFormat::Srv3) && !self.srv3_rows.is_empty()
    }

    pub fn srv3_show_all_visible(&self) -> bool {
        self.writes(ExportFormat::Srv3)
            && self
                .srv3_rows
                .iter()
                .any(|r| !r.used.in_scope(self.line_scope))
    }

    pub fn srv3_row_visible(&self, index: usize) -> bool {
        self.srv3_rows
            .get(index)
            .is_some_and(|row| self.srv3_show_all || row.used.in_scope(self.line_scope))
    }

    pub fn before_export_mut(&mut self) -> &mut BeforeExportState {
        &mut self.before_export
    }

    pub fn question(&self) -> Option<&ExportQuestion> {
        self.question.as_ref()
    }

    pub fn problem(&self) -> &str {
        &self.problem
    }

    pub fn show_problems_visible(&self) -> bool {
        self.show_problems && !self.problem.is_empty() && !self.write_failed
    }

    pub fn write_failed(&self) -> bool {
        self.write_failed
    }

    pub fn write_failed_text(&self) -> &str {
        &self.write_failed_text
    }

    pub fn reported(&self) -> bool {
        self.reported
    }

    pub fn report(&self) -> &ExportReport {
        &self.report
    }

    pub fn exporting(&self) -> bool {
        self.running.is_some()
    }

    pub fn run_enabled(&self) -> bool {
        if self.exporting() || self.destination.trim().is_empty() || self.versions().is_empty() {
            return false;
        }
        if self.fps_visible() {
            return self
                .parsed_fps()
                .is_some_and(|fps| EXPORT_FPS.contains(&fps));
        }
        true
    }

    fn parsed_fps(&self) -> Option<f64> {
        self.fps_text.trim().replace(',', ".").parse::<f64>().ok()
    }

    fn load_choices(&mut self, cx: &mut Context<Self>) {
        let Some(session_entity) = self.target_session(cx) else {
            return;
        };
        let doc_key = self.document_file(cx);
        self.document_key.clone_from(&doc_key);
        self.watch_session(cx);
        self.follow_video_rate(cx);
        self.refresh_steps(cx);
        let hss_language = {
            let binding = HssBinding::of(session_entity.read(cx).document());
            self.is_hss = binding.is_some();
            binding.and_then(|binding| binding.hss().header.language.clone())
        };
        self.hss_language.clone_from(&hss_language);
        self.formats = formats_for(session_entity.read(cx).document().parts().format);

        let remembered = self.load_remembered_choice(&doc_key, cx);
        self.format = match self.is_hss {
            true => ExportFormat::Ass,
            false => ExportFormat::Srt,
        };
        if let Some(obj) = remembered.as_object() {
            self.hss_choices = HssChoices::remembered(obj);
            if let Some(id) = (obj.get("format").and_then(Value::as_str)).map(current_export_format)
                && self.offers(id)
            {
                self.choose_format(id, cx);
            }
            for (key, choice) in [
                ("mergeOverlaps", &mut self.options.merge_overlaps),
                ("srtFontColour", &mut self.options.srt_font_colour),
                ("srtAlignmentTags", &mut self.options.srt_alignment_tags),
                ("vttPositions", &mut self.options.vtt_positions),
                ("vttStyles", &mut self.options.vtt_styles),
                ("vttKaraoke", &mut self.options.vtt_karaoke),
                ("textTimes", &mut self.options.text_times),
                ("textActors", &mut self.options.text_actors),
                ("ttmlFrames", &mut self.options.ttml_frames),
                ("mux", &mut self.mux),
            ] {
                if let Some(remembered) = obj.get(key).and_then(Value::as_bool) {
                    *choice = remembered;
                }
            }
            if let Some(netflix) = remembered_netflix(obj) {
                self.options.ttml_profile = if netflix {
                    TtmlProfile::Netflix
                } else {
                    TtmlProfile::Generic
                };
            }
            self.line_scope = obj
                .get("lines")
                .and_then(Value::as_str)
                .and_then(ExportLineScope::from_id)
                .unwrap_or(ExportLineScope::All);
            if let Some(lang) = obj.get("language").and_then(Value::as_str) {
                self.language_text = lang.to_owned();
                self.options.language = lang.as_bytes().to_vec();
            }
            if let Some(fps) = remembered_fps(obj) {
                self.fps_text = fps_text(fps);
                self.follows_video_rate = false;
                self.options.fps = fps;
            }
            if let Some(enc) = obj.get("encoding").and_then(Value::as_str)
                && let Some(idx) = reopen_encodings().iter().position(|e| e.name == enc)
            {
                self.encoding_index = idx;
            }
        }
        if let Some(language) = hss_language {
            self.options.language = language.as_bytes().to_vec();
            self.language_text = language;
        }
        self.destination = self.suggested_destination(self.extension());

        self.take_shown_lines_while_active(cx);
        self.follow_styles(cx);
        cx.notify();
    }

    fn document_file(&self, cx: &App) -> String {
        let file = self.workspace.read(cx).destination(self.document_id);
        file.map(|file| file.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    fn watch_session(&mut self, cx: &mut Context<Self>) {
        let session = self.target_session(cx);
        self.session_sub = session.map(|session| {
            cx.subscribe(&session, |this, _, _: &DocumentSessionChanged, cx| {
                this.styles_changed = true;
                cx.notify();
            })
        });
    }

    /// Takes up what Save as or a conversion changed about the document.
    fn follow_document(&mut self, cx: &mut Context<Self>) {
        let Some(session) = self.target_session(cx) else {
            return;
        };
        let (is_hss, language, format) = {
            let document = session.read(cx).document();
            let binding = HssBinding::of(document);
            let language = binding.and_then(|binding| binding.hss().header.language.clone());
            (binding.is_some(), language, document.parts().format)
        };
        if language != self.hss_language {
            if self.language_text == self.hss_language.as_deref().unwrap_or_default() {
                self.language_text = language.clone().unwrap_or_default();
            }
            self.hss_language = language;
        }
        let suggested = self.suggested_destination(self.extension());
        let follows_suggestion = self.destination == suggested;
        self.is_hss = is_hss;
        self.formats = formats_for(format);
        self.document_key = self.document_file(cx);
        if self.plugin_format.is_none() && !self.offers(format_meta(self.format).id) {
            self.format = ExportFormat::Srt;
            if !follows_suggestion {
                self.destination = with_extension(&self.destination, self.extension());
            }
        }
        if follows_suggestion {
            self.destination = self.suggested_destination(self.extension());
        }
    }

    fn follow_reload(&mut self, document: DocumentId, cx: &mut Context<Self>) {
        let reloaded = (self.workspace.read(cx).destination(document))
            .is_some_and(|file| file.to_string_lossy() == self.document_key);
        if !reloaded {
            return;
        }
        let before = std::mem::replace(&mut self.document_id, document);
        move_form(before, document, cx);
        self.reported = false;
        self.question = None;
        self.asked_job = None;
        self.before_export.outcome.clear();
        self.watch_session(cx);
        self.take_shown_lines_while_active(cx);
        self.follow_styles(cx);
        cx.notify();
    }

    fn follow_video_rate(&mut self, cx: &App) {
        if !self.follows_video_rate || !self.is_active(cx) {
            return;
        }
        if let Some(fps) = video_fps(cx).filter(|fps| *fps >= 1.0) {
            self.fps_text = fps_text(fps);
        }
    }

    fn is_active(&self, cx: &App) -> bool {
        self.workspace.read(cx).active_document() == Some(self.document_id)
    }

    /// Whether the document can be exported as `id`; a plugin's format always can.
    fn offers(&self, id: &str) -> bool {
        format_meta_by_id(id).is_none() || self.formats.iter().any(|meta| meta.id == id)
    }

    fn suggested_destination(&self, extension: &str) -> String {
        if self.document_key.is_empty() {
            return format!("subtitles.{extension}");
        }
        let document = Path::new(&self.document_key);
        let is_own_extension = document
            .extension()
            .is_some_and(|own| own.eq_ignore_ascii_case(extension));
        let suggested = if is_own_extension {
            document.with_extension(format!("export.{extension}"))
        } else {
            document.with_extension(extension)
        };
        suggested.to_string_lossy().into_owned()
    }

    fn switch_format(&mut self, id: &str, extension: &str, cx: &mut Context<Self>) {
        let destination = if self.destination == self.suggested_destination(self.extension()) {
            self.suggested_destination(extension)
        } else {
            with_extension(&self.destination, extension)
        };
        self.choose(id, destination, cx);
    }

    fn load_remembered_choice(&self, key: &str, cx: &App) -> Value {
        let settings = self.settings.read(cx);
        let rows = settings.list("export.choices", WindowId(0));
        let user_format = users_own_format(settings);
        let mut base = remembered_row(&rows, "").unwrap_or_else(|| json!({}));
        if let Some(obj) = base.as_object_mut() {
            if self.is_hss {
                let last = obj.remove(FORMAT_OF_HSS).unwrap_or_default();
                obj.insert("format".to_owned(), last);
            }
            if !user_format.is_empty() {
                obj.insert("format".to_owned(), Value::String(user_format));
            }
        }
        let project = project_export_choice(Path::new(key));
        let exact = (!key.is_empty())
            .then(|| remembered_row(&rows, key))
            .flatten();
        for layer in [project, exact].into_iter().flatten() {
            if let (Some(base_obj), Some(layer_obj)) = (base.as_object_mut(), layer.as_object()) {
                for (k, v) in layer_obj {
                    base_obj.insert(k.clone(), v.clone());
                }
            }
        }
        base
    }

    fn save_remembered_choice(&self, cx: &mut Context<Self>) {
        let mut choice = json!({
            "format": self.format_id(),
            "mergeOverlaps": self.options.merge_overlaps,
            "srtFontColour": self.options.srt_font_colour,
            "srtAlignmentTags": self.options.srt_alignment_tags,
            "vttPositions": self.options.vtt_positions,
            "vttStyles": self.options.vtt_styles,
            "vttKaraoke": self.options.vtt_karaoke,
            "textTimes": self.options.text_times,
            "textActors": self.options.text_actors,
            "ttmlFrames": self.options.ttml_frames,
            "ttmlNetflix": self.options.ttml_profile == TtmlProfile::Netflix,
            "lines": match self.line_scope {
                ExportLineScope::All => "all",
                ExportLineScope::Selected => "selected",
                ExportLineScope::Shown => "shown",
            },
            "fps": self.parsed_fps().unwrap_or(self.options.fps),
            "encoding": self.encoding_name(),
            "mux": self.mux,
        });
        if self.hss_language.as_ref() != Some(&self.language_text) {
            choice["language"] = json!(self.language_text);
        }
        self.hss_choices.remember_in(&mut choice);
        let rows = self.settings.read(cx).list("export.choices", WindowId(0));
        let last = remembered_row(&rows, "").unwrap_or_default();
        let mut for_other_files = choice.clone();
        if self.is_hss {
            for_other_files[FORMAT_OF_HSS] = choice["format"].clone();
            for_other_files["format"] = last["format"].clone();
        } else {
            for_other_files[FORMAT_OF_HSS] = last[FORMAT_OF_HSS].clone();
        }
        self.hss_choices.remember_versions_in(&mut choice);
        let mut out = Vec::new();
        if !self.document_key.is_empty() {
            out.push(format!("{}\t{choice}", self.document_key));
        }
        out.push(format!("\t{for_other_files}"));
        for row in rows {
            if out.len() >= MAX_REMEMBERED_EXPORTS {
                break;
            }
            let row_key = row.split('\t').next().unwrap_or("");
            if !row_key.is_empty() && row_key != self.document_key {
                out.push(row);
            }
        }
        let _ = self
            .settings
            .update(cx, |s, cx| s.set("export.choices", out, cx));
    }

    pub fn choose(
        &mut self,
        format_id: &str,
        destination: impl Into<String>,
        cx: &mut Context<Self>,
    ) {
        self.choose_format(format_id, cx);
        self.destination = destination.into();
        self.question = None;
        self.problem.clear();
        self.show_problems = false;
        self.write_failed = false;
        cx.notify();
    }

    fn choose_format(&mut self, id: &str, cx: &App) {
        if let Some(meta) = format_meta_by_id(id) {
            self.format = meta.format;
            self.plugin_format = None;
        } else if let Some(plugin) = plugin_formats(cx).into_iter().find(|known| known.id == id) {
            self.plugin_format = Some(plugin);
        }
    }

    pub fn set_destination(&mut self, destination: impl Into<String>, cx: &mut Context<Self>) {
        let destination = destination.into();
        if destination == self.destination {
            return;
        }
        self.destination = destination;
        self.question = None;
        self.problem.clear();
        self.show_problems = false;
        self.write_failed = false;
        cx.notify();
    }

    pub fn set_fps_text(&mut self, fps: impl Into<String>, cx: &mut Context<Self>) {
        self.fps_text = fps.into();
        self.follows_video_rate = false;
        if let Some(parsed) = self.parsed_fps() {
            self.options.fps = parsed;
        }
        cx.notify();
    }

    pub fn set_language(&mut self, lang: impl Into<String>, cx: &mut Context<Self>) {
        self.language_text = lang.into();
        self.options.language = self.language_text.as_bytes().to_vec();
        self.problem.clear();
        self.show_problems = false;
        cx.notify();
    }

    pub fn set_line_scope(&mut self, scope: ExportLineScope, cx: &mut Context<Self>) {
        self.line_scope = scope;
        cx.notify();
    }

    pub fn mux_visible(&self) -> bool {
        self.format == ExportFormat::Ass
    }

    pub fn set_mux(&mut self, on: bool, cx: &mut Context<Self>) {
        self.mux = on;
        cx.notify();
    }

    pub fn set_encoding_index(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < reopen_encodings().len() {
            self.encoding_index = index;
            self.question = None;
            cx.notify();
        }
    }

    pub fn set_srv3_show_all(&mut self, show_all: bool, cx: &mut Context<Self>) {
        self.srv3_show_all = show_all;
        cx.notify();
    }

    pub fn toggle_srv3_shadow(&mut self, row_index: usize, mask: u8, cx: &mut Context<Self>) {
        let Some(row) = self.srv3_rows.get_mut(row_index) else {
            return;
        };
        if !row.has_shadow {
            return;
        }
        row.options.shadows ^= mask;
        cx.notify();
    }

    pub fn toggle_srv3_karaoke(&mut self, row_index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.srv3_rows.get_mut(row_index) else {
            return;
        };
        row.options.karaoke = !row.options.karaoke;
        cx.notify();
    }

    pub fn reset_srv3_row(&mut self, row_index: usize, cx: &mut Context<Self>) {
        let Some(row) = self.srv3_rows.get_mut(row_index) else {
            return;
        };
        row.options = row.defaults.clone();
        cx.notify();
    }

    fn ask(&mut self, question: ExportQuestion) {
        self.question = Some(question);
        self.question_takes_focus = true;
    }

    fn ask_to_replace(&mut self, replaced: Vec<PathBuf>, consent: ExportConsent, cx: &App) {
        let is_one = replaced.len() == 1;
        let key = if is_one {
            "export-replace-19ff6690"
        } else {
            "export-replace-these-files"
        };
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(file_names(&replaced)));
        let text = crate::with_app_i18n(cx, |i| i.format(key, &args));
        self.ask(ExportQuestion {
            kind: ExportQuestionKind::ReplaceExisting,
            text,
            detail: match is_one {
                true => t("export-a-file-with-this-name", cx).to_string(),
                false => String::new(),
            },
            replaced,
            consent,
        });
    }

    fn ask_about_characters(
        &mut self,
        encoding: &str,
        characters: &[char],
        consent: ExportConsent,
        cx: &App,
    ) {
        let shown = characters.iter().take(SHOWN_CHARACTERS);
        let mut sample = shown.map(char::to_string).collect::<Vec<_>>().join(" ");
        if characters.len() > SHOWN_CHARACTERS {
            sample.push_str(" …");
        }
        let text = |key: &str, value: &str| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(value));
            crate::with_app_i18n(cx, |i| i.format(key, &args))
        };
        self.ask(ExportQuestion {
            kind: ExportQuestionKind::UnencodableChars,
            text: text("export-can-t-hold-every-character", encoding),
            detail: text("export-these-are-written-as-a", &sample),
            replaced: Vec::new(),
            consent,
        });
    }

    pub fn answer_question(&mut self, answer: &str, cx: &mut Context<Self>) {
        let Some(q) = self.question.take() else {
            self.asked_job = None;
            return;
        };
        let mut consent = q.consent;
        match (q.kind, answer) {
            (ExportQuestionKind::ReplaceExisting, "replace") => {
                consent.replace.extend(q.replaced);
            }
            (ExportQuestionKind::UnencodableChars, "write") => consent.write_unencodable = true,
            _ => {
                self.asked_job = None;
                cx.notify();
                return;
            }
        }
        match self.asked_job.take() {
            Some(mut job) => {
                job.consent = consent;
                self.start(*job, cx);
                cx.notify();
            }
            None => self.export_with(consent, cx),
        }
    }

    pub fn click_loss_row(&mut self, row_index: usize, cx: &mut Context<Self>) -> bool {
        let Some((line_id, _)) = self.report.line(row_index) else {
            return false;
        };
        let session = self.target_session(cx);
        let Some(session_entity) =
            session.filter(|session| session.read(cx).document().line(line_id).is_some())
        else {
            return false;
        };
        let document = self.document_id;
        self.workspace
            .update(cx, |workspace, cx| workspace.set_active(document, cx));
        session_entity.update(cx, |doc, cx| {
            let mut selected = BTreeSet::new();
            selected.insert(line_id);
            doc.set_selection(
                Selection {
                    active: Some(line_id),
                    selected,
                    anchor: Some(line_id),
                    extent: Some(line_id),
                },
                cx,
            );
        });
        show_line_in_grid(document, line_id, cx);
        self.editor_focus.update(cx, |focus, cx| {
            focus.request(
                Some(line_id),
                EditorField::Text,
                None,
                TextOffsetSpace::RawUtf16,
                false,
                true,
                cx,
            );
        });
        true
    }

    fn take_shown_lines_while_active(&mut self, cx: &App) {
        if self.is_active(cx) {
            self.shown_lines = shown_lines(cx).map(|lines| lines.into_iter().collect());
        }
    }

    pub fn browse(&mut self, cx: &mut Context<Self>) {
        let Some(backend) = cx
            .try_global::<FileDialogService>()
            .map(|service| Arc::clone(service.backend()))
        else {
            return;
        };
        let path = PathBuf::from(&self.destination);
        let folder = path.parent().map(Path::to_path_buf).unwrap_or_default();
        let extension = self.extension().to_owned();
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(self.format_name(cx)));
        args.set("arg2", FluentValue::from(extension.as_str()));
        let files = crate::with_app_i18n(cx, |i| i.format("export-files", &args));
        let request = SaveFileRequest {
            role: FileDialogRole::Export,
            prompt_ftl: "export-export-as".into(),
            filters: vec![
                FileFilter::labelled(files, [extension.clone()]),
                all_files_filter(),
            ],
            suggested_name: path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned()),
            default_extension: Some(extension),
        };
        let title = crate::with_app_i18n(cx, |i| i.get("export-export-as").into_owned());
        let view = cx.entity().downgrade();
        backend.save_file(
            request,
            folder,
            title.into(),
            cx,
            Box::new(move |outcome, cx| {
                let FileDialogOutcome::Selected(paths) = outcome else {
                    return;
                };
                let Some(path) = paths.into_iter().next() else {
                    return;
                };
                let _ = view.update(cx, |this, cx| {
                    this.set_destination(path.to_string_lossy().into_owned(), cx);
                    let consent = ExportConsent {
                        replace: vec![path],
                        ..ExportConsent::default()
                    };
                    this.export_with(consent, cx);
                });
            }),
        );
    }

    fn target_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        self.workspace.read(cx).session_entity(self.document_id)
    }

    /// Starts an export of the document as it is now; it runs in the background.
    pub fn run_export(&mut self, cx: &mut Context<Self>) {
        if self.question.is_some() {
            return;
        }
        let consent = ExportConsent::default();
        let waiting = self.run_enabled().then_some(self.document_id);
        let waiting = waiting.filter(|id| waiting_hss_lua(*id, cx).is_some());
        let Some((id, ask)) = waiting.zip(cx.try_global::<AskAboutLua>().map(|ask| ask.0)) else {
            self.export_with(consent, cx);
            return;
        };
        let this = cx.weak_entity();
        let answered = move |may_run: bool, cx: &mut App| {
            if may_run {
                let _ = this.update(cx, |this, cx| this.export_with(consent, cx));
            }
        };
        cx.defer(move |cx| ask(id, Box::new(answered), cx));
    }

    /// Ends the running export at once, unless it already writes its file.
    pub fn stop_export(&mut self, cx: &mut Context<Self>) {
        let ends =
            (self.running.as_ref()).is_some_and(|running| running.signals.stop_unless_writing());
        if ends {
            self.end_run(cx);
            self.stopped = true;
            cx.notify();
        }
    }

    fn end_run(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        forget_run(&cx.entity(), cx);
    }

    fn export_with(&mut self, mut consent: ExportConsent, cx: &mut Context<Self>) {
        self.follow_document(cx);
        self.follow_video_rate(cx);
        if !self.run_enabled() {
            return;
        }
        consent.written.clone_from(&self.written);
        self.reported = false;
        self.stopped = false;
        self.question = None;
        self.asked_job = None;
        self.problem.clear();
        self.show_problems = false;
        self.write_failed = false;
        self.write_failed_text.clear();
        self.problem_details.clear();
        self.details_shown = false;
        self.before_export.outcome.clear();
        match self.plugin_format.clone() {
            Some(format) => self.export_with_plugin(format, consent, cx),
            None => match self.export_job(consent, cx) {
                Ok(job) => self.start(job, cx),
                Err(problem) => self.problem = problem,
            },
        }
        cx.notify();
    }

    /// The file named in Save to, with the format's extension when it has none.
    fn typed_destination(&self, cx: &App) -> Result<PathBuf, String> {
        let mut destination = PathBuf::from(self.destination.trim());
        if !destination.is_absolute() {
            return Err(crate::with_app_i18n(cx, |i| {
                i.get("export-enter-the-file-s-full").into_owned()
            }));
        }
        if destination.extension().is_none() {
            destination.set_extension(self.extension());
        }
        Ok(destination)
    }

    fn export_job(
        &mut self,
        consent: ExportConsent,
        cx: &mut Context<Self>,
    ) -> Result<ExportJob, String> {
        let text = |key: &str, cx: &App| crate::with_app_i18n(cx, |rt| rt.get(key).into_owned());
        let destination = self.typed_destination(cx)?;
        if is_ttml_format(self.format) && !is_valid_language_tag(&self.language_text) {
            return Err(text("export-enter-a-language-code-such", cx));
        }
        let Some(session_entity) = self.target_session(cx) else {
            return Err(text("export-there-is-nothing-to-export", cx));
        };
        let contents = self.hss_choices.contents;
        let hss = HssExport::of(self.document_id, cx).map(|hss| hss.with_contents(contents));
        let versions = match &hss {
            Some(_) => self.versions().to_vec(),
            None => vec![HssVersion::Everything],
        };
        let own = (self.format == ExportFormat::Ass || hss.is_some())
            .then_some(self.document_id)
            .and_then(|id| self.workspace.read(cx).destination(id));
        for version in &versions {
            let file = version.file(&destination);
            if let Some(problem) = folder_text(&file, cx).or_else(|| kept_file_text(&file, own, cx))
            {
                return Err(problem);
            }
        }
        let scripts = loaded_scripts(cx);
        self.before_export.update_scripts(&scripts.scripts);
        let with_steps = self.before_export.steps.iter().any(|step| step.on);
        if with_steps {
            commit_pending_edits(cx);
        }

        let mut options = self.options.clone();
        if let Some(fps) = self.parsed_fps() {
            options.fps = fps;
        }
        options.language = self.language_text.as_bytes().to_vec();
        self.take_shown_lines_while_active(cx);
        self.follow_styles(cx);
        options.lines = match self.line_scope {
            ExportLineScope::Shown => self.shown_lines.clone(),
            scope => scope.lines(&session_entity, cx),
        };

        let mut document = document_with_draft(session_entity.read(cx));
        let srv3_changed = self.changed_srv3_options(&document);
        if hss.is_none()
            && let Some(changed) = &srv3_changed
            && !set_srv3_style_options(&mut document, changed)
        {
            return Err(text("export-the-style-options-can-t", cx));
        }
        Ok(ExportJob {
            document,
            hss,
            versions,
            destination,
            format: self.format,
            encoding: self.encoding_name(),
            options,
            recipe: ExportRecipe {
                steps: self.before_export.steps.clone(),
            },
            available: self.before_export.available.clone(),
            frame_times: with_steps.then(|| export_frame_times(cx)).flatten(),
            filters: scripts.runner.filter(|_| with_steps),
            srv3_changed,
            consent,
            mux: self.mux && self.mux_visible(),
        })
    }

    fn show_running(&mut self, cx: &mut Context<Self>) -> Arc<RunSignals> {
        let signals = Arc::new(RunSignals::default());
        let progress = cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(PROGRESS_INTERVAL).await;
                let shown = this.update(cx, |this, cx| {
                    if let Some(running) = &mut this.running {
                        running.progress_shown = true;
                    }
                    cx.notify();
                });
                if shown.is_err() {
                    return;
                }
            }
        });
        self.running = Some(RunningExport {
            signals: Arc::clone(&signals),
            progress_shown: false,
            _progress: progress,
        });
        signals
    }

    fn start(&mut self, job: ExportJob, cx: &mut Context<Self>) {
        let signals = self.show_running(cx);
        let this = cx.entity();
        remember_run(&this, cx);
        let run_signals = Arc::clone(&signals);
        let ran = cx
            .background_executor()
            .spawn(async move { (job.run(&run_signals), job) });
        cx.spawn(async move |_, cx| {
            let (outcome, job) = ran.await;
            if !signals.stopped() {
                this.update(cx, |this, cx| this.finish(job, outcome, cx));
            }
        })
        .detach();
    }

    fn finish(&mut self, job: ExportJob, outcome: ExportOutcome, cx: &mut Context<Self>) {
        self.end_run(cx);
        match outcome {
            ExportOutcome::NotCompiled(why) => {
                self.problem = why.text(cx);
                self.show_problems = matches!(why, HssNotExported::NotCompiled(_));
            }
            ExportOutcome::StepsFailed(steps) => self.before_export.outcome = steps,
            ExportOutcome::Stopped => self.stopped = true,
            ExportOutcome::Refused(reason) => {
                self.problem = refusal_text(&reason, cx);
                self.show_problems = false;
            }
            ExportOutcome::Unencodable(characters) => {
                self.ask_about_characters(job.encoding, &characters, job.consent.clone(), cx);
                self.asked_job = Some(Box::new(job));
            }
            ExportOutcome::AskReplace(replaced) => {
                self.ask_to_replace(replaced, job.consent.clone(), cx);
                self.asked_job = Some(Box::new(job));
            }
            ExportOutcome::WriteFailed {
                file,
                error,
                written,
            } => {
                let saved: Vec<_> = written.iter().map(|it| it.file.clone()).collect();
                self.show_write_error(&file, error, &saved, cx);
                self.written.add(written);
            }
            ExportOutcome::Written(written) => self.show_report(&job, &written, cx),
        }
        self.tell_unless_seen(cx);
        cx.notify();
    }

    fn show_report(&mut self, job: &ExportJob, written: &[WrittenExport], cx: &mut Context<Self>) {
        let Some(first) = written.first() else {
            return;
        };
        let session = self.target_session(cx);
        let srv3_saved = match (&job.srv3_changed, session) {
            (Some(changed), Some(session)) => save_srv3_options(changed, &session, cx),
            _ => 0,
        };
        self.save_remembered_choice(cx);
        self.written
            .add(written.iter().filter_map(|it| it.written.clone()));
        self.shown_file.clone_from(&first.file);
        let skipped = |id: &str| {
            (first.steps.iter()).any(|step| step.id == id && step.state == ExportStepState::Skipped)
        };
        let ran = job.recipe.steps.iter().filter(|step| !skipped(&step.id));
        let recipe = ExportRecipe {
            steps: ran.cloned().collect(),
        };
        self.record_export_filters(&recipe, cx);
        self.report_list.show_from_start();
        let mut numbered: Vec<_> = written.iter().map(|it| &it.document).collect();
        numbered.extend(job.hss.is_some().then_some(&job.document));
        self.report = crate::with_app_i18n(cx, |rt| {
            build_export_report(&numbered, written, job.format, srv3_saved, rt)
        });
        for export in written {
            if let Some(hss) = job.hss.as_ref().filter(|_| export.is_finished_ass) {
                remember_finished_ass(hss, &export.file, cx);
            }
        }
        self.show_reported(cx);
        if job.mux {
            self.open_mux_window(&first.file, cx);
        }
    }

    fn show_reported(&mut self, cx: &mut Context<Self>) {
        self.reported = true;
        self.scroll.scroll_to_bottom();
        self.tell_written(cx);
    }

    fn open_mux_window(&mut self, subtitles: &Path, cx: &mut Context<Self>) {
        let args = json!({ "subtitles": subtitles });
        if CommandRegistry::dispatch_global(MUX_COMMAND, &args, None, cx).is_err() {
            self.problem = crate::with_app_i18n(cx, |i| {
                i.get("export-couldn-t-open-mux-to-mkv").into_owned()
            });
            self.show_problems = false;
        }
    }

    fn open_problems(&mut self, cx: &mut Context<Self>) {
        let args = json!({ "document": self.document_id.0 });
        cx.defer(move |cx| {
            let _ =
                CommandRegistry::dispatch_global(crate::SHOW_PROBLEMS_COMMAND_ID, &args, None, cx);
        });
    }

    fn record_export_filters(&self, recipe: &ExportRecipe, cx: &mut Context<Self>) {
        let document = self.document_id;
        if !recipe.steps.iter().any(|step| step.on) {
            return;
        }
        let line = export_filters_line(recipe, &self.before_export.available);
        let open = self.workspace.read(cx).open_documents().to_vec();
        let saved = cx.default_global::<ExportFiltersToSave>();
        saved.0.retain(|id, _| open.contains(id));
        saved.0.insert(document, line);
    }

    fn changed_srv3_options(&self, document: &SubtitleDocument) -> Option<Vec<Srv3StyleOptions>> {
        if self.format != ExportFormat::Srv3 {
            return None;
        }
        let custom: Vec<Srv3StyleOptions> = self
            .srv3_rows
            .iter()
            .filter(|row| row.is_custom())
            .map(|row| row.options.clone())
            .collect();
        (srv3_style_options(document) != custom).then_some(custom)
    }
}

fn is_own_file(own: &Path, destination: &Path) -> bool {
    own == destination
        || fs::canonicalize(own)
            .is_ok_and(|own| fs::canonicalize(destination).is_ok_and(|other| own == other))
}

fn is_named_hss(file: &Path) -> bool {
    let extension = file.extension();
    extension.is_some_and(|e| e.eq_ignore_ascii_case(HSS_EXTENSION))
}

const SHOWN_CHARACTERS: usize = 40;

fn folder_text(destination: &Path, cx: &App) -> Option<String> {
    if !destination.is_dir() {
        return None;
    }
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(destination.display().to_string()));
    Some(crate::with_app_i18n(cx, |i| {
        i.format("export-is-a-folder", &args)
    }))
}

pub(crate) fn kept_file_text(destination: &Path, own: Option<&Path>, cx: &App) -> Option<String> {
    let key = if own.is_some_and(|own| is_own_file(own, destination)) {
        "export-is-the-open-file"
    } else if is_named_hss(destination) {
        "export-is-named-hss"
    } else if fs::canonicalize(destination).is_ok_and(|file| is_named_hss(&file)) {
        "export-is-a-link-to-hss"
    } else {
        return None;
    };
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(file_names(&[destination])));
    Some(crate::with_app_i18n(cx, |i| i.format(key, &args)))
}

fn file_names(files: &[impl AsRef<Path>]) -> String {
    let names = files.iter().map(|file| {
        let file = file.as_ref();
        file.file_name()
            .unwrap_or(file.as_os_str())
            .to_string_lossy()
    });
    names.collect::<Vec<_>>().join(", ")
}

pub(crate) fn document_with_draft(session: &DocumentSessionEntity) -> SubtitleDocument {
    let mut document = session.document().clone();
    if let Some(line) = session.draft_record() {
        document.replace_line(SharedLine::new(line));
    }
    document
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum ExportWriteError {
    /// The operating system's own message.
    System(String),
    Other,
}

impl ExportWriteError {
    fn from_message(message: &str) -> Self {
        message
            .rsplit_once(" (os error ")
            .map_or(Self::Other, |(reason, _)| Self::System(reason.to_owned()))
    }

    pub(crate) fn text(&self, destination: &Path, cx: &App) -> String {
        let name = destination.file_name().unwrap_or(destination.as_os_str());
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(name.to_string_lossy()));
        let key = match self {
            Self::System(reason) => {
                args.set("arg2", FluentValue::from(reason.as_str()));
                "export-couldn-t-write"
            }
            Self::Other => "export-couldn-t-write-try-again",
        };
        crate::with_app_i18n(cx, |rt| rt.format(key, &args))
    }
}

impl From<std::io::Error> for ExportWriteError {
    fn from(err: std::io::Error) -> Self {
        Self::from_message(&err.to_string())
    }
}

impl From<SaveError> for ExportWriteError {
    fn from(err: SaveError) -> Self {
        let SaveError::Io(message) = err;
        Self::from_message(&message)
    }
}

pub(crate) fn write_export(dest: &Path, bytes: &[u8]) -> Result<(), ExportWriteError> {
    if let Some(folder) = dest.parent() {
        fs::metadata(folder)?;
    }
    let target = if dest.is_symlink() {
        fs::canonicalize(dest)?
    } else {
        dest.to_path_buf()
    };
    atomic_write(&target, bytes, None)?;
    Ok(())
}

fn save_srv3_options(
    options: &[Srv3StyleOptions],
    session_entity: &Entity<DocumentSessionEntity>,
    cx: &mut Context<ExportForm>,
) -> usize {
    let document = session_entity.read(cx).document();
    let options = srv3_options_to_save(document, options);
    if options == srv3_style_options(document) {
        return 0;
    }
    let step_name = crate::with_app_i18n(cx, |rt| rt.get("export-srv3-style-options").into_owned());
    let saved = session_entity.update(cx, |entity, cx| {
        entity.update_session(cx, |session| {
            session
                .run(Command::new(
                    step_name.as_bytes(),
                    session.revision(),
                    BTreeSet::new(),
                    false,
                    |doc| set_srv3_style_options(doc, &options),
                ))
                .is_ok()
        })
    });
    if saved { options.len() } else { 0 }
}

fn format_hex_rgb(rgb: Option<u32>) -> String {
    match rgb {
        Some(v) => format!("#{:06X}", v & 0x00FF_FFFF),
        None => String::new(),
    }
}

/// The Project's `[export]` table for a document saved inside a project folder.
pub fn project_export_choice(document: &Path) -> Option<Value> {
    if document.as_os_str().is_empty() {
        return None;
    }
    let root = nearest_project_root(document)?;
    let text = ProjectFile::open(root).export_json();
    serde_json::from_str::<Value>(&text)
        .ok()
        .filter(Value::is_object)
}

fn remembered_netflix(choice: &Map<String, Value>) -> Option<bool> {
    let netflix = choice.get("ttmlNetflix").and_then(Value::as_bool);
    netflix.or_else(|| Some(choice.get("ttmlProfile")?.as_str()? == "netflix"))
}

fn remembered_fps(choice: &Map<String, Value>) -> Option<f64> {
    let fps = choice.get("fps")?;
    fps.as_f64()
        .or_else(|| fps.as_str()?.trim().replace(',', ".").parse().ok())
        .filter(|fps| *fps >= 1.0)
}

fn fps_text(fps: f64) -> String {
    let text = format!("{fps:.3}");
    text.trim_end_matches('0').trim_end_matches('.').to_owned()
}

fn users_own_format(settings: &SettingsEntity) -> String {
    match find_setting(ids::EXPORT_FORMAT).and_then(|s| settings.hub().user().read(s)) {
        Some(SettingValue::Text(format)) => current_export_format(&format).to_owned(),
        _ => String::new(),
    }
}

fn remembered_row(rows: &[String], key: &str) -> Option<Value> {
    for row in rows {
        let (row_key, payload) = row.split_once('\t')?;
        if row_key == key {
            return serde_json::from_str(payload).ok();
        }
    }
    None
}

fn build_export_report(
    numbered: &[&SubtitleDocument],
    written: &[WrittenExport],
    format: ExportFormat,
    srv3_saved_count: usize,
    i18n: &I18n,
) -> ExportReport {
    let line_numbers: HashMap<LineId, usize> = (numbered.iter())
        .flat_map(|document| document.lines().enumerate())
        .map(|(at, line)| (line.id, at + 1))
        .collect();
    let Some((first, others)) = written.split_first() else {
        return ExportReport::default();
    };
    let (dest, exported, steps) = (&first.file, &first.result, &first.steps);
    let mut notes = exported.notes.clone();
    let lines = notes.iter().enumerate();
    let mut known: HashMap<LineId, usize> = lines.map(|(at, note)| (note.line, at)).collect();
    for note in others.iter().flat_map(|other| &other.result.notes) {
        match known.get(&note.line) {
            Some(&at) => notes[at].losses |= note.losses,
            None => {
                known.insert(note.line, notes.len());
                notes.push(*note);
            }
        }
    }
    let mut lost = Vec::new();
    for loss in ALL_LOSSES {
        let lines: Vec<(LineId, usize)> = (notes.iter())
            .filter(|note| note.has(loss))
            .filter_map(|note| Some((note.line, *line_numbers.get(&note.line)?)))
            .collect();
        if !lines.is_empty() {
            let kind = loss_kind_label_with(loss, i18n);
            lost.push(ExportLossGroup {
                heading: format!("{kind} · {}", lines.len()).into(),
                text: loss_description_with(loss, format, i18n).into(),
                lines,
            });
        }
    }
    let lost_lines = if lost.is_empty() { 0 } else { notes.len() };

    let format_name = if format == ExportFormat::PlainText {
        i18n.get("export-plain-text-9a04a9b5").into_owned()
    } else {
        format_meta(format).display_name.to_owned()
    };
    let nothing_lost = lost.is_empty();
    let file_name = dest
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();

    let summary = if nothing_lost {
        String::new()
    } else {
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(lost_lines as i64));
        args.set("arg1", FluentValue::from(format_name.as_str()));
        i18n.format("export-saved-line-s-lost-something", &args)
    };

    let skipped = [
        (exported.comments_skipped, "export-comment-line-s-skipped"),
        (exported.empty_skipped, "export-line-s-with-nothing-to"),
    ]
    .into_iter()
    .filter(|(count, _)| *count > 0)
    .map(|(count, key)| {
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(count as i64));
        i18n.format(key, &args)
    })
    .collect::<Vec<_>>()
    .join(" ");

    let nothing_lost_text = if nothing_lost {
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(file_name.as_str()));
        args.set("count", FluentValue::from(exported.lines_written as i64));
        i18n.format("export-saved-line-s-nothing-lost", &args)
    } else {
        String::new()
    };

    let ran_before = [
        (ExportStepState::Done, "export-ran-before-export"),
        (ExportStepState::Skipped, "export-steps-not-run"),
    ]
    .into_iter()
    .filter_map(|(state, key)| {
        let names: Vec<_> = (steps.iter())
            .filter(|step| step.state == state)
            .map(|step| failed_steps::ran_name(step, i18n))
            .collect();
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(names.join(", ")));
        (!names.is_empty()).then(|| i18n.format(key, &args))
    })
    .collect::<Vec<_>>()
    .join(" ");

    let srv3_saved = if srv3_saved_count == 0 {
        String::new()
    } else {
        let mut args = FluentArgs::new();
        args.set("count", FluentValue::from(srv3_saved_count as i64));
        i18n.format("export-style-options-for-style-s", &args)
    };

    let also_saved = others.iter().map(|other| {
        let name = other.file.file_name().unwrap_or_default();
        let mut args = FluentArgs::new();
        args.set("file", FluentValue::from(name.to_string_lossy()));
        args.set(
            "count",
            FluentValue::from(other.result.lines_written as i64),
        );
        i18n.format("export-also-saved", &args)
    });
    let also_saved = also_saved.collect();

    ExportReport {
        summary,
        also_saved,
        skipped,
        nothing_lost_text,
        ran_before,
        srv3_saved,
        lost,
        nothing_lost,
    }
}

fn format_choice_label(meta: &ExportFormatMeta, cx: &App) -> String {
    match meta.id {
        "ass" => "Advanced SubStation Alpha (ASS)".to_owned(),
        "srt" => "SubRip (SRT)".to_owned(),
        "vtt" => "WebVTT".to_owned(),
        "sbv" => "YouTube SBV".to_owned(),
        "text" => crate::with_app_i18n(cx, |i| i.get("export-plain-text-9a04a9b5").into_owned()),
        "microdvd" => "MicroDVD".to_owned(),
        "mpl2" => "MPL2".to_owned(),
        "tmplayer" => "TMPlayer".to_owned(),
        "ttml" => "TTML (IMSC1)".to_owned(),
        "dfxp" => "DFXP".to_owned(),
        "srv3" => {
            crate::with_app_i18n(cx, |i| i.get("export-youtube-timed-text-srv3").into_owned())
        }
        other => other.to_owned(),
    }
}

fn with_extension(path: &str, extension: &str) -> String {
    let slash = path.rfind(['/', '\\']).map_or(0, |i| i + 1);
    let stem = match path[slash..].rfind('.') {
        Some(dot) => &path[..slash + dot],
        None => path,
    };
    format!("{stem}.{extension}")
}

/// Why YouTube Timed Text can't hold a Document, from an export's refusal.
pub fn refusal_text(reason: &str, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(reason));
    crate::with_app_i18n(cx, |i| {
        i.format("export-youtube-timed-text-couldn-t", &args)
    })
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use hikari_document::SaveError;

    use super::{
        ExportWriteError, encode_text_for_export, fps_text, remembered_fps, remembered_netflix,
    };

    #[test]
    fn an_export_takes_the_exact_encoding_it_names() {
        let cases: [(&str, &str, &[u8], &[char]); 4] = [
            ("UTF-16LE", "é", b"\xff\xfe\xe9\x00", &[]),
            ("UTF-16BE", "é", b"\xfe\xff\x00\xe9", &[]),
            ("ISO-8859-1", "é€…€", b"\xe9???", &['€', '…']),
            ("windows-1252", "é€", b"\xe9\x80", &[]),
        ];
        for (encoding, text, bytes, unencodable) in cases {
            let encoded = encode_text_for_export(text.as_bytes(), encoding);
            assert_eq!(encoded.bytes, bytes, "{encoding}");
            assert_eq!(encoded.unencodable, unencodable, "{encoding}");
        }
    }

    #[test]
    fn remembered_choices_from_qt_and_from_earlier_betas_both_read() {
        for choice in [
            json!({ "ttmlNetflix": true, "fps": 29.97 }),
            json!({ "ttmlProfile": "netflix", "fps": "29,97" }),
        ] {
            let choice = choice.as_object().expect("object");
            assert_eq!(remembered_netflix(choice), Some(true));
            assert_eq!(remembered_fps(choice), Some(29.97));
        }
        assert_eq!(fps_text(24_000.0 / 1_001.0), "23.976");
        assert_eq!(fps_text(25.0), "25");
    }

    #[test]
    fn a_write_error_shows_the_systems_words_and_never_rusts() {
        for (error, shown) in [
            (
                SaveError::Io("Permission denied (os error 13)".into()),
                ExportWriteError::System("Permission denied".into()),
            ),
            (
                SaveError::Io("failed to write whole buffer".into()),
                ExportWriteError::Other,
            ),
        ] {
            assert_eq!(ExportWriteError::from(error), shown);
        }
    }
}
