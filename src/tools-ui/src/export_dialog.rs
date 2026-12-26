mod before_export;
mod failed_steps;
mod line_counts;
mod plugin_formats;
mod recipes;
mod report;
mod run;
mod srv3_table;
mod step_settings;
mod versions;

use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use encoding_rs::Encoding;
use gpui::{
    AnyView, App, AppContext as _, Context, Entity, EventEmitter, FocusHandle, Focusable, Global,
    IntoElement, ParentElement as _, Pixels, Render, ScrollHandle, SharedString, Styled as _,
    Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};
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
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, FieldAlign, FieldError, Segment, SegmentedButtons, TextField,
};
use hikari_shell::{
    BackgroundRun, CommandRegistry, DocumentSessionEntity, EditorFocusEntity, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, I18nEntity, I18nHandle, LocaleChanged,
    LocaleDirectionExt as _, MessageBoxOutcome, MessageBoxSpec, MessageChoice, MessageChoiceRole,
    MessageHost, NoticeSeverity, RunCard, SaveFileRequest, SettingsEntity, TypeRole, UiFont,
    WorkspaceEntity, active_theme, all_files_filter, colour_to_rgba, commit_pending_edits,
    program_direction, run_line, show_line_in_grid, shown_lines, waiting_hss_lua,
};

use crate::dialog_window::{DialogLayout, DialogWindowSpec, is_dialog_open, open_dialog_view};
use crate::hss_export::{
    AskAboutLua, HssExport, HssNotExported, HssVersion, remember_finished_ass, srv3_options_to_save,
};
use crate::qt_controls::{role_px, text_width, text_width_at};
use hikari_subtitle::SubtitleFormat;
use hikari_tools::AegisubFrameTimes;
use hikari_tools::export_steps::{
    ExportFilterError, ExportFilterRunner, ExportRecipe, ExportScriptInfo, ExportStepSettings,
    ExportStepState, export_filters_line,
};
use hikari_workspace::nearest_project_root;
use hikari_workspace::project_file::{ProjectFile, current_export_format};
use serde_json::{Map, Value, json};

pub use before_export::BeforeExportState;
use before_export::StepsUi;
use line_counts::LineCounts;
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

pub const EXPORT_COMMAND_ID: &str = "GLOBAL_EXPORT_SUBS_AS";
const DIALOG_ID: &str = "export";
const MUX_COMMAND: &str = "GLOBAL_MUX_TO_MKV";

#[derive(Default)]
struct ExportFiltersToSave(HashMap<DocumentId, String>);

impl Global for ExportFiltersToSave {}

/// The export whose window was closed while it ran; the next Export shows it again.
#[derive(Default)]
struct RunsOn(Option<Entity<ExportDialogView>>);

impl Global for RunsOn {}

const RUN_CARD_PLACE: u32 = 20;

struct ExportRunCard(Entity<RunCard>);

impl Global for ExportRunCard {}

fn run_without_window(cx: &App) -> Option<BackgroundRun> {
    let view = cx.try_global::<RunsOn>()?.0.as_ref()?.read(cx);
    let has_window = view.visible && is_dialog_open(DIALOG_ID, cx);
    if has_window || !view.exporting() {
        return None;
    }
    let (doing, progress) = view.run_progress(cx);
    let title = crate::with_app_i18n(cx, |i| i.get("export-exporting").into_owned());
    Some(BackgroundRun {
        title: title.into(),
        doing: doing.into(),
        progress,
        can_stop: view.plugin_format.is_none(),
    })
}

fn stop_run_without_window(cx: &mut App) {
    let running = cx.try_global::<RunsOn>().and_then(|runs| runs.0.clone());
    if let Some(view) = running {
        view.update(cx, |view, cx| view.stop_export(cx));
    }
}

fn refresh_run_card(cx: &mut App) {
    let run = run_without_window(cx);
    let pinned = cx.try_global::<ExportRunCard>().map(|card| card.0.clone());
    let card = match pinned {
        Some(card) => card,
        None if run.is_none() => return,
        None => {
            let open = |window: &mut Window, cx: &mut App| {
                let _ = open_export_window(Some(window), cx);
            };
            let card = RunCard::pin(
                RUN_CARD_PLACE,
                "exportRunCard",
                "export",
                stop_run_without_window,
                open,
                cx,
            );
            cx.set_global(ExportRunCard(card.clone()));
            card
        }
    };
    card.update(cx, |card, cx| card.show(run, cx));
}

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
const MAX_REMEMBERED_EXPORTS: usize = 100;
pub const NOTHING_LOST_BANNER_HEIGHT_PX: f32 = 30.0;
pub const BASE_DIALOG_HEIGHT_PX: f32 = 420.0;
pub const REPORT_EXTRA_HEIGHT_PX: f32 = 220.0;
pub const FOOTER_BUTTON_GAP_PX: f32 = 8.0;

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

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TextEncodingEntry {
    pub name: &'static str,
    pub iana_name: &'static str,
}

pub const EXPORT_ENCODINGS: [TextEncodingEntry; 17] = [
    TextEncodingEntry {
        name: "UTF-8",
        iana_name: "UTF-8",
    },
    TextEncodingEntry {
        name: "UTF-16LE",
        iana_name: "UTF-16 LE",
    },
    TextEncodingEntry {
        name: "UTF-16BE",
        iana_name: "UTF-16 BE",
    },
    TextEncodingEntry {
        name: "Shift_JIS",
        iana_name: "Shift-JIS",
    },
    TextEncodingEntry {
        name: "GB18030",
        iana_name: "GB18030",
    },
    TextEncodingEntry {
        name: "Big5",
        iana_name: "Big5",
    },
    TextEncodingEntry {
        name: "EUC-KR",
        iana_name: "EUC-KR",
    },
    TextEncodingEntry {
        name: "windows-1250",
        iana_name: "Windows-1250",
    },
    TextEncodingEntry {
        name: "windows-1251",
        iana_name: "Windows-1251",
    },
    TextEncodingEntry {
        name: "windows-1252",
        iana_name: "Windows-1252",
    },
    TextEncodingEntry {
        name: "windows-1253",
        iana_name: "Windows-1253",
    },
    TextEncodingEntry {
        name: "windows-1254",
        iana_name: "Windows-1254",
    },
    TextEncodingEntry {
        name: "windows-1257",
        iana_name: "Windows-1257",
    },
    TextEncodingEntry {
        name: "ISO-8859-1",
        iana_name: "ISO-8859-1",
    },
    TextEncodingEntry {
        name: "ISO-8859-2",
        iana_name: "ISO-8859-2",
    },
    TextEncodingEntry {
        name: "ISO-8859-15",
        iana_name: "ISO-8859-15",
    },
    TextEncodingEntry {
        name: "KOI8-R",
        iana_name: "KOI8-R",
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EncodedBytes {
    pub bytes: Vec<u8>,
    pub unencodable: Vec<char>,
}

/// Encodes UTF-8 `text` into one of [`EXPORT_ENCODINGS`], tracking any characters that cannot be represented.
pub fn encode_text_for_export(utf8_bytes: &[u8], encoding_name: &str) -> EncodedBytes {
    let text = String::from_utf8_lossy(utf8_bytes);
    match encoding_name {
        "" | "UTF-8" => EncodedBytes {
            bytes: utf8_bytes.to_vec(),
            unencodable: Vec::new(),
        },
        "UTF-16LE" => {
            let mut out = Vec::with_capacity(text.len() * 2);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_le_bytes());
            }
            EncodedBytes {
                bytes: out,
                unencodable: Vec::new(),
            }
        }
        "UTF-16BE" => {
            let mut out = Vec::with_capacity(text.len() * 2);
            for unit in text.encode_utf16() {
                out.extend_from_slice(&unit.to_be_bytes());
            }
            EncodedBytes {
                bytes: out,
                unencodable: Vec::new(),
            }
        }
        other => {
            let Some(enc) = Encoding::for_label(other.as_bytes()) else {
                return EncodedBytes {
                    bytes: utf8_bytes.to_vec(),
                    unencodable: Vec::new(),
                };
            };
            let mut out = Vec::with_capacity(utf8_bytes.len());
            let mut unencodable = Vec::new();
            let mut seen = BTreeSet::new();
            let mut buf = [0u8; 4];
            for ch in text.chars() {
                let s = ch.encode_utf8(&mut buf);
                let (encoded, _, had_errors) = enc.encode(s);
                if had_errors {
                    out.push(b'?');
                    if seen.insert(ch) {
                        unencodable.push(ch);
                    }
                } else {
                    out.extend_from_slice(&encoded);
                }
            }
            EncodedBytes {
                bytes: out,
                unencodable,
            }
        }
    }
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

pub fn loss_description(loss: ExportLoss, format: ExportFormat) -> &'static str {
    match loss {
        ExportLoss::Drawing => "Drawing removed",
        ExportLoss::Clip => "Clip removed",
        ExportLoss::Transform => "Animation (\\t) removed",
        ExportLoss::Movement => {
            if format == ExportFormat::WebVtt {
                "Movement kept as its start position"
            } else {
                "Movement removed"
            }
        }
        ExportLoss::Fade => "Fade removed",
        ExportLoss::Rotation => "Rotation or shearing removed",
        ExportLoss::Font => {
            if format == ExportFormat::Srv3 {
                "Scale or spacing tags removed"
            } else {
                "Font, size, scale or spacing tags removed"
            }
        }
        ExportLoss::Outline => {
            if format == ExportFormat::Srv3 {
                "Border, shadow or blur tags removed"
            } else {
                "Border, shadow, blur, transparency or other colours removed"
            }
        }
        ExportLoss::Colour => "Text colour removed",
        ExportLoss::Formatting => {
            if format == ExportFormat::Srv3 {
                "Strikeout removed"
            } else {
                "Some bold, italic, underline or strikeout removed"
            }
        }
        ExportLoss::Position => {
            if is_ttml_format(format) {
                "Position approximated by the nearest region"
            } else {
                "Position or alignment removed"
            }
        }
        ExportLoss::Karaoke => "Karaoke timing removed",
        ExportLoss::Effect => "Scrolling effect removed",
        ExportLoss::Merged => "Merged with overlapping lines",
    }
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

pub fn loss_kind_label(loss: ExportLoss) -> &'static str {
    match loss {
        ExportLoss::Drawing => "Drawing",
        ExportLoss::Clip => "Clip",
        ExportLoss::Transform => "Transform",
        ExportLoss::Movement => "Movement",
        ExportLoss::Fade => "Fade",
        ExportLoss::Rotation => "Rotation",
        ExportLoss::Font => "Font",
        ExportLoss::Outline => "Outline",
        ExportLoss::Colour => "Colour",
        ExportLoss::Formatting => "Formatting",
        ExportLoss::Position => "Position",
        ExportLoss::Karaoke => "Karaoke",
        ExportLoss::Effect => "Effect",
        ExportLoss::Merged => "Merged",
    }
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
    replaced: Vec<PathBuf>,
    consent: ExportConsent,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct ExportConsent {
    replace: Vec<PathBuf>,
    write_unencodable: bool,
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

    pub fn shadows_enabled(&self) -> bool {
        self.has_shadow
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

    pub fn colour_enabled(&self, slot: Srv3ColourSlot) -> bool {
        match slot {
            Srv3ColourSlot::Text | Srv3ColourSlot::Outline | Srv3ColourSlot::Shadow => {
                self.options.karaoke
            }
        }
    }
}

#[derive(Clone, Debug)]
pub enum ExportDialogEvent {
    Exported(PathBuf),
    Closed,
}

/// Interactive L3 Export As dialog covering all 11 subtitle formats, text encodings,
/// SRV3 style options, Before Export step recipes, and loss reporting.
pub struct ExportDialogView {
    focus_handle: FocusHandle,
    workspace: Entity<WorkspaceEntity>,
    settings: Entity<SettingsEntity>,
    editor_focus: Entity<EditorFocusEntity>,

    visible: bool,
    document_id: Option<DocumentId>,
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
    language_text: String,
    encoding_index: usize,

    srv3_rows: Vec<Srv3StyleRowState>,
    srv3_focus: Vec<srv3_table::Srv3RowFocus>,
    srv3_show_all: bool,
    srv3_colours: Srv3Colours,
    before_export: BeforeExportState,
    recipes: RecipeStore,
    steps_ui: StepsUi,
    scroll: ScrollHandle,
    mux: bool,
    is_hss: bool,
    hss_language: Option<String>,
    saved_before_failure: Vec<PathBuf>,
    hss_choices: HssChoices,
    shown_file: PathBuf,

    question: Option<ExportQuestion>,
    messages: Entity<MessageHost>,
    problem: String,
    show_problems: bool,
    write_failed: bool,
    write_failed_text: String,
    problem_details: String,
    reported: bool,
    report: ExportReport,
    report_list: ReportList,
    running: Option<RunningExport>,
    stopped: bool,

    dialog_height_px: f32,
    form_top_px: f32,
    widgets: Option<ExportWidgets>,
    widget_subs: Vec<Subscription>,
    _i18n_sub: Subscription,
}

impl EventEmitter<ExportDialogEvent> for ExportDialogView {}

impl Focusable for ExportDialogView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus_handle.clone()
    }
}

impl ExportDialogView {
    pub fn new(
        workspace: Entity<WorkspaceEntity>,
        settings: Entity<SettingsEntity>,
        editor_focus: Entity<EditorFocusEntity>,
        cx: &mut Context<Self>,
    ) -> Self {
        let i18n = cx
            .try_global::<I18nHandle>()
            .map(|h| h.0.clone())
            .unwrap_or_else(|| cx.new(|_| I18nEntity::bundled()));
        let _i18n_sub = cx.subscribe(&i18n, |_, _, _: &LocaleChanged, cx| cx.notify());
        cx.observe_self(|_, cx| cx.defer(refresh_run_card)).detach();
        Self {
            focus_handle: cx.focus_handle().tab_stop(true),
            workspace,
            settings,
            editor_focus,
            visible: false,
            document_id: None,
            document_key: String::new(),
            formats: Vec::new(),
            format: ExportFormat::Srt,
            plugin_format: None,
            destination: String::new(),
            line_scope: ExportLineScope::All,
            shown_lines: None,
            line_counts: LineCounts::new(cx),
            options: ExportOptions::default(),
            fps_text: "23.976".to_owned(),
            language_text: String::new(),
            encoding_index: 0,
            srv3_rows: Vec::new(),
            srv3_focus: Vec::new(),
            srv3_show_all: false,
            srv3_colours: Srv3Colours::default(),
            before_export: BeforeExportState::default(),
            recipes: RecipeStore::default(),
            steps_ui: StepsUi::default(),
            scroll: ScrollHandle::new(),
            mux: false,
            is_hss: false,
            hss_language: None,
            saved_before_failure: Vec::new(),
            hss_choices: HssChoices::default(),
            shown_file: PathBuf::new(),
            question: None,
            messages: cx.new(|cx| MessageHost::new(i18n, cx)),
            problem: String::new(),
            show_problems: false,
            write_failed: false,
            write_failed_text: String::new(),
            problem_details: String::new(),
            reported: false,
            report: ExportReport::default(),
            report_list: ReportList::new(cx),
            running: None,
            stopped: false,
            dialog_height_px: BASE_DIALOG_HEIGHT_PX,
            form_top_px: 0.0,
            widgets: None,
            widget_subs: Vec::new(),
            _i18n_sub,
        }
    }

    pub fn is_visible(&self) -> bool {
        self.visible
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

    fn writes_ttml(&self) -> bool {
        self.plugin_format.is_none() && is_ttml_format(self.format)
    }

    pub fn destination(&self) -> &str {
        &self.destination
    }

    pub fn fps_text(&self) -> &str {
        &self.fps_text
    }

    pub fn language_text(&self) -> &str {
        &self.language_text
    }

    pub fn encoding_index(&self) -> usize {
        self.encoding_index
    }

    pub fn encoding_name(&self) -> &'static str {
        EXPORT_ENCODINGS
            .get(self.encoding_index)
            .map_or("UTF-8", |e| e.name)
    }

    pub fn encoding_visible(&self) -> bool {
        self.plugin_format.is_none() && format_takes_encoding(self.format)
    }

    pub fn ttml_netflix_visible(&self) -> bool {
        self.writes_ttml()
    }

    pub fn ttml_frames_visible(&self) -> bool {
        self.writes_ttml() && self.options.ttml_profile != TtmlProfile::Netflix
    }

    pub fn language_visible(&self) -> bool {
        self.writes_ttml()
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

    pub fn srv3_hint_visible(&self) -> bool {
        self.writes(ExportFormat::Srv3)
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

    pub fn srv3_rows(&self) -> &[Srv3StyleRowState] {
        &self.srv3_rows
    }

    pub fn srv3_row_visible(&self, index: usize) -> bool {
        self.srv3_rows
            .get(index)
            .is_some_and(|row| self.srv3_show_all || row.used.in_scope(self.line_scope))
    }

    pub fn options(&self) -> &ExportOptions {
        &self.options
    }

    pub fn options_mut(&mut self) -> &mut ExportOptions {
        &mut self.options
    }

    pub fn before_export(&self) -> &BeforeExportState {
        &self.before_export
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

    pub fn problem_details(&self) -> &str {
        &self.problem_details
    }

    pub fn reported(&self) -> bool {
        self.reported
    }

    pub fn report(&self) -> &ExportReport {
        &self.report
    }

    pub fn dialog_height_px(&self) -> f32 {
        self.dialog_height_px
    }

    pub fn form_top_px(&self) -> f32 {
        self.form_top_px
    }

    pub fn run_visible(&self) -> bool {
        !self.reported
    }

    pub fn cancel_visible(&self) -> bool {
        !self.reported
    }

    pub fn close_visible(&self) -> bool {
        self.reported
    }

    pub fn show_file_visible(&self) -> bool {
        self.reported && self.report.nothing_lost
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

    /// Opens the dialog for the currently active workspace document, restoring its remembered choice
    /// and resetting report/layout geometry back to the top.
    pub fn open_for_active_document(&mut self, cx: &mut Context<Self>) -> bool {
        let ws = self.workspace.read(cx);
        let Some(doc_id) = ws.active_document() else {
            return false;
        };
        let Some(session_entity) = ws.active_session_entity() else {
            return false;
        };
        let doc_path = ws.destination(doc_id).map(Path::to_path_buf);
        let doc_key = doc_path
            .as_ref()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default();

        self.document_id = Some(doc_id);
        self.document_key = doc_key.clone();
        self.visible = true;
        self.reported = false;
        self.report = ExportReport::default();
        self.stopped = false;
        self.question = None;
        self.problem.clear();
        self.show_problems = false;
        self.write_failed = false;
        self.write_failed_text.clear();
        self.problem_details.clear();
        self.dialog_height_px = BASE_DIALOG_HEIGHT_PX;
        self.form_top_px = 0.0;
        self.line_scope = ExportLineScope::All;
        self.options = ExportOptions::default();
        self.fps_text = fps_text(video_fps(cx).filter(|fps| *fps >= 1.0).unwrap_or(23.976));
        self.language_text.clear();
        self.encoding_index = 0;
        self.srv3_show_all = false;
        self.srv3_colours = Srv3Colours::default();
        self.load_before_export(doc_id, cx);
        self.mux = false;
        self.hss_choices = HssChoices::default();
        let hss_language = {
            let binding = HssBinding::of(session_entity.read(cx).document());
            self.is_hss = binding.is_some();
            binding.and_then(|binding| binding.hss().header.language.clone())
        };
        self.hss_language.clone_from(&hss_language);
        self.saved_before_failure.clear();
        self.formats = formats_for(session_entity.read(cx).document().parts().format);

        let remembered = self.load_remembered_choice(&doc_key, cx);
        self.format = match self.is_hss {
            true => ExportFormat::Ass,
            false => ExportFormat::Srt,
        };
        self.plugin_format = None;
        if let Some(obj) = remembered.as_object() {
            self.hss_choices = HssChoices::remembered(obj);
            if let Some(id) = obj.get("format").and_then(Value::as_str)
                && self.offers(id)
            {
                self.choose_format(id, cx);
            }
            if let Some(v) = obj.get("mergeOverlaps").and_then(Value::as_bool) {
                self.options.merge_overlaps = v;
            }
            if let Some(v) = obj.get("srtFontColour").and_then(Value::as_bool) {
                self.options.srt_font_colour = v;
            }
            if let Some(v) = obj.get("srtAlignmentTags").and_then(Value::as_bool) {
                self.options.srt_alignment_tags = v;
            }
            if let Some(v) = obj.get("vttPositions").and_then(Value::as_bool) {
                self.options.vtt_positions = v;
            }
            if let Some(v) = obj.get("vttStyles").and_then(Value::as_bool) {
                self.options.vtt_styles = v;
            }
            if let Some(v) = obj.get("vttKaraoke").and_then(Value::as_bool) {
                self.options.vtt_karaoke = v;
            }
            if let Some(v) = obj.get("textTimes").and_then(Value::as_bool) {
                self.options.text_times = v;
            }
            if let Some(v) = obj.get("textActors").and_then(Value::as_bool) {
                self.options.text_actors = v;
            }
            if let Some(v) = obj.get("ttmlFrames").and_then(Value::as_bool) {
                self.options.ttml_frames = v;
            }
            if let Some(v) = obj.get("mux").and_then(Value::as_bool) {
                self.mux = v;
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
                self.options.fps = fps;
            }
            if let Some(enc) = obj.get("encoding").and_then(Value::as_str)
                && let Some(idx) = EXPORT_ENCODINGS.iter().position(|e| e.name == enc)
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
        self.srv3_rows = {
            let session = session_entity.read(cx);
            srv3_table::rows_of(
                session.document(),
                &session.selection().selected,
                self.shown_lines.as_ref(),
            )
        };
        self.srv3_focus = self
            .srv3_rows
            .iter()
            .map(|row| srv3_table::Srv3RowFocus::new(row, cx))
            .collect();
        cx.notify();
        true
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

    pub fn close(&mut self, cx: &mut Context<Self>) {
        self.visible = false;
        self.question = None;
        self.srv3_colours = Srv3Colours::default();
        cx.emit(ExportDialogEvent::Closed);
        cx.notify();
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

    pub fn set_ttml_frames(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.options.ttml_frames = enabled;
        cx.notify();
    }

    pub fn set_ttml_netflix(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.options.ttml_profile = if enabled {
            TtmlProfile::Netflix
        } else {
            TtmlProfile::Generic
        };
        if enabled {
            self.options.ttml_frames = false;
        }
        cx.notify();
    }

    pub fn set_vtt_styles(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.options.vtt_styles = enabled;
        cx.notify();
    }

    pub fn set_merge_overlaps(&mut self, enabled: bool, cx: &mut Context<Self>) {
        self.options.merge_overlaps = enabled;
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
        if index < EXPORT_ENCODINGS.len() {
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

    fn ask(&mut self, question: ExportQuestion, spec: MessageBoxSpec, cx: &mut Context<Self>) {
        self.question = Some(question);
        let this = cx.entity().downgrade();
        self.messages.update(cx, |messages, cx| {
            let answered = move |answer: MessageBoxOutcome,
                                 _: &mut MessageHost,
                                 cx: &mut Context<MessageHost>| {
                cx.defer(move |cx| {
                    let _ = this.update(cx, |this, cx| this.answer_question(&answer.choice_id, cx));
                });
            };
            messages.ask(spec, Some(Box::new(answered)), cx);
        });
    }

    fn ask_to_replace(
        &mut self,
        replaced: Vec<PathBuf>,
        consent: ExportConsent,
        cx: &mut Context<Self>,
    ) {
        let is_one = replaced.len() == 1;
        let key = if is_one {
            "export-replace-19ff6690"
        } else {
            "export-replace-these-files"
        };
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(file_names(&replaced)));
        let spec = crate::with_app_i18n(cx, |i| MessageBoxSpec {
            title: i.get("export-export-as").into_owned(),
            text: i.format(key, &args),
            detail: is_one.then(|| i.get("export-a-file-with-this-name").into_owned()),
            severity: NoticeSeverity::Warning,
            choices: yes_or_cancel("replace", "export-replace-6b87991e", i),
            ..MessageBoxSpec::default()
        });
        let question = ExportQuestion {
            kind: ExportQuestionKind::ReplaceExisting,
            replaced,
            consent,
        };
        self.ask(question, spec, cx);
    }

    fn ask_about_characters(
        &mut self,
        encoding: &str,
        characters: &[char],
        consent: ExportConsent,
        cx: &mut Context<Self>,
    ) {
        let shown = characters.iter().take(SHOWN_CHARACTERS);
        let mut sample = shown.map(char::to_string).collect::<Vec<_>>().join(" ");
        if characters.len() > SHOWN_CHARACTERS {
            sample.push_str(" …");
        }
        let mut head = FluentArgs::new();
        head.set("arg1", FluentValue::from(encoding));
        let mut body = FluentArgs::new();
        body.set("arg1", FluentValue::from(sample));
        let spec = crate::with_app_i18n(cx, |i| MessageBoxSpec {
            title: i.get("export-export-as").into_owned(),
            text: i.format("export-can-t-hold-every-character", &head),
            detail: Some(i.format("export-these-are-written-as-a", &body)),
            severity: NoticeSeverity::Warning,
            choices: yes_or_cancel("write", "export-write-anyway", i),
            ..MessageBoxSpec::default()
        });
        let question = ExportQuestion {
            kind: ExportQuestionKind::UnencodableChars,
            replaced: Vec::new(),
            consent,
        };
        self.ask(question, spec, cx);
    }

    fn show_problem_details(&mut self, cx: &mut Context<Self>) {
        let spec = MessageBoxSpec {
            title: crate::with_app_i18n(cx, |i| i.get("export-export-as").into_owned()),
            text: self.write_failed_text.clone(),
            details: Some(self.problem_details.clone()),
            severity: NoticeSeverity::Error,
            ..MessageBoxSpec::default()
        };
        self.messages
            .update(cx, |messages, cx| messages.ask(spec, None, cx));
    }

    pub fn answer_question(&mut self, answer: &str, cx: &mut Context<Self>) {
        let Some(q) = self.question.take() else {
            return;
        };
        let mut consent = q.consent;
        match (q.kind, answer) {
            (ExportQuestionKind::ReplaceExisting, "replace") => {
                consent.replace.extend(q.replaced);
            }
            (ExportQuestionKind::UnencodableChars, "write") => consent.write_unencodable = true,
            _ => {
                cx.notify();
                return;
            }
        }
        self.export_with(consent, cx);
    }

    pub fn click_loss_row(&mut self, row_index: usize, cx: &mut Context<Self>) -> bool {
        let Some((line_id, _)) = self.report.line(row_index) else {
            return false;
        };
        let Some(session_entity) = self.target_session(cx) else {
            return false;
        };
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
        if let Some(document) = self.document_id {
            show_line_in_grid(document, line_id, cx);
        }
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

    fn target_session(&self, cx: &App) -> Option<Entity<DocumentSessionEntity>> {
        let ws = self.workspace.read(cx);
        self.document_id
            .and_then(|id| ws.session_entity(id))
            .or_else(|| ws.active_session_entity())
    }

    /// Starts an export of the document as it is now; it runs in the background.
    pub fn run_export(&mut self, cx: &mut Context<Self>) {
        let consent = ExportConsent {
            replace: self.saved_before_failure.clone(),
            ..ExportConsent::default()
        };
        let waiting = self.document_id.filter(|_| self.run_enabled());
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
        let ends = (self.running.as_ref()).is_some_and(|running| running.signals.stop());
        if ends {
            self.end_run(cx);
            self.stopped = true;
            cx.notify();
        }
    }

    fn end_run(&mut self, cx: &mut Context<Self>) {
        self.running = None;
        if is_dialog_open(DIALOG_ID, cx) {
            cx.default_global::<RunsOn>().0 = None;
        }
    }

    fn export_with(&mut self, consent: ExportConsent, cx: &mut Context<Self>) {
        if !self.run_enabled() {
            return;
        }
        self.stopped = false;
        self.question = None;
        self.problem.clear();
        self.show_problems = false;
        self.write_failed = false;
        self.write_failed_text.clear();
        self.problem_details.clear();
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
        let hss = self
            .document_id
            .and_then(|id| HssExport::of(id, cx))
            .map(|hss| hss.with_contents(contents));
        let versions = match &hss {
            Some(_) => self.versions().to_vec(),
            None => vec![HssVersion::Everything],
        };
        let own = (self.document_id)
            .filter(|_| self.format == ExportFormat::Ass || hss.is_some())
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
        cx.default_global::<RunsOn>().0 = Some(this.clone());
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
                self.ask_about_characters(job.encoding, &characters, job.consent, cx);
            }
            ExportOutcome::AskReplace(replaced) => {
                self.ask_to_replace(replaced, job.consent, cx);
            }
            ExportOutcome::WriteFailed {
                file,
                error,
                written,
            } => {
                self.show_write_error(&file, error, &written, cx);
                for file in &written {
                    cx.emit(ExportDialogEvent::Exported(file.clone()));
                }
                self.saved_before_failure.extend(written);
            }
            ExportOutcome::Written(written) => self.show_report(&job, &written, cx),
        }
        cx.notify();
    }

    fn show_report(&mut self, job: &ExportJob, written: &[WrittenExport], cx: &mut Context<Self>) {
        let Some(first) = written.first() else {
            return;
        };
        let session = self
            .document_id
            .and_then(|id| self.workspace.read(cx).session_entity(id));
        let srv3_saved = match (&job.srv3_changed, session) {
            (Some(changed), Some(session)) => save_srv3_options(changed, &session, cx),
            _ => 0,
        };
        self.save_remembered_choice(cx);
        self.saved_before_failure.clear();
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
        self.reported = true;
        self.dialog_height_px = if self.report.nothing_lost {
            BASE_DIALOG_HEIGHT_PX
        } else {
            BASE_DIALOG_HEIGHT_PX + REPORT_EXTRA_HEIGHT_PX
        };
        for export in written {
            if let Some(hss) = job.hss.as_ref().filter(|_| export.is_finished_ass) {
                remember_finished_ass(hss, &export.file, cx);
            }
            cx.emit(ExportDialogEvent::Exported(export.file.clone()));
        }
        if job.mux {
            self.open_mux_window(&first.file, cx);
        }
    }

    fn open_mux_window(&mut self, subtitles: &Path, cx: &mut Context<Self>) {
        let args = json!({ "subtitles": subtitles });
        if CommandRegistry::dispatch_global(MUX_COMMAND, &args, None, cx).is_err() {
            self.problem = crate::with_app_i18n(cx, |i| {
                i.get("export-couldn-t-open-mux-to-mkv").into_owned()
            });
            self.show_problems = false;
        } else {
            self.close(cx);
        }
    }

    fn open_problems(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let args = self
            .document_id
            .map_or(Value::Null, |id| json!({ "document": id.0 }));
        self.close(cx);
        window.remove_window();
        cx.defer(move |cx| {
            let _ =
                CommandRegistry::dispatch_global(crate::SHOW_PROBLEMS_COMMAND_ID, &args, None, cx);
        });
    }

    fn record_export_filters(&self, recipe: &ExportRecipe, cx: &mut Context<Self>) {
        let Some(document) = self.document_id else {
            return;
        };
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

fn yes_or_cancel(id: &str, label: &str, i18n: &I18n) -> Vec<MessageChoice> {
    let text = |key: &str| i18n.get(key).into_owned();
    vec![
        MessageChoice::new(id, text(label), MessageChoiceRole::Destructive, false),
        MessageChoice::new(
            "cancel",
            text("export-cancel"),
            MessageChoiceRole::Reject,
            true,
        ),
    ]
}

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
        match err {
            SaveError::Io(message) => Self::from_message(&message),
            SaveError::Refused(_) => Self::Other,
        }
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
    cx: &mut Context<ExportDialogView>,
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
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(file_name.as_str()));
        i18n.format("export-saved-file", &args)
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
        lines_written: exported.lines_written,
        nothing_lost,
    }
}

pub(crate) struct ExportWidgets {
    destination: Entity<InputState>,
    fps: Entity<InputState>,
    language: Entity<InputState>,
}

impl ExportWidgets {
    fn new(
        subs: &mut Vec<Subscription>,
        window: &mut Window,
        cx: &mut Context<ExportDialogView>,
    ) -> Self {
        let destination = cx.new(|cx| InputState::new(window, cx));
        let fps = cx.new(|cx| InputState::new(window, cx));
        let language = cx.new(|cx| InputState::new(window, cx).placeholder("en"));
        subs.push(cx.subscribe_in(
            &destination,
            window,
            |this, field, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    this.set_destination(text, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &fps,
            window,
            |this, field, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    this.set_fps_text(text, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &language,
            window,
            |this, field, event: &InputEvent, _window, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = field.read(cx).value().to_string();
                    this.set_language(text, cx);
                }
            },
        ));
        Self {
            destination,
            fps,
            language,
        }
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

fn export_hint(text: impl Into<SharedString>, cx: &App) -> gpui::Div {
    let roles = active_theme(cx).roles;
    div()
        .w_full()
        .text_size(role_px(TypeRole::SMALL, cx))
        .line_height(UiFont::current(cx).role_line_height(TypeRole::SMALL))
        .text_color(colour_to_rgba(roles.muted()))
        .child(text.into())
}

impl ExportDialogView {
    fn widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) -> &ExportWidgets {
        if self.widgets.is_none() {
            let mut subs = Vec::new();
            let widgets = ExportWidgets::new(&mut subs, window, cx);
            self.widget_subs = subs;
            self.widgets = Some(widgets);
            self.sync_text_widgets(window, cx);
        }
        self.widgets.as_ref().expect("widgets built above")
    }

    fn sync_text_widgets(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(w) = self.widgets.as_ref() else {
            return;
        };
        let (destination, fps, language) =
            (w.destination.clone(), w.fps.clone(), w.language.clone());
        if destination.read(cx).value().as_ref() != self.destination.as_str() {
            let path = self.destination.clone();
            destination.update(cx, |f, cx| {
                f.set_value(path, window, cx);
                f.set_scroll_offset(gpui::point(px(-FAR_RIGHT), px(0.0)), cx);
            });
        }
        for (field, text) in [
            (fps, self.fps_text.clone()),
            (language, self.language_text.clone()),
        ] {
            if field.read(cx).value().as_ref() != text.as_str() {
                field.update(cx, |f, cx| f.set_value(text, window, cx));
            }
        }
    }

    fn take_shown_lines_while_active(&mut self, cx: &App) {
        if self.document_id == self.workspace.read(cx).active_document() {
            self.shown_lines = shown_lines(cx).map(|lines| lines.into_iter().collect());
        }
    }

    pub fn browse(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
            initial_dir: Some(folder.clone()),
        };
        let title = crate::with_app_i18n(cx, |i| i.get("export-export-as").into_owned());
        let view = cx.entity().downgrade();
        let host = window.window_handle();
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
                let _ = host.update(cx, |_, window, cx| {
                    view.update(cx, |this, cx| {
                        this.set_destination(path.to_string_lossy().into_owned(), cx);
                        this.sync_text_widgets(window, cx);
                        this.export_with(
                            ExportConsent {
                                replace: vec![path],
                                ..ExportConsent::default()
                            },
                            cx,
                        );
                    })
                });
            }),
        );
    }

    fn options_column(&mut self, window: &mut Window, cx: &mut Context<Self>) -> gpui::Div {
        let dir = program_direction(cx);
        let t = |key: &str, cx: &App| {
            SharedString::from(crate::with_app_i18n(cx, |i| i.get(key).into_owned()))
        };
        let weak = cx.entity().downgrade();
        let reported = self.reported;
        let check =
            |id: &'static str, label: SharedString, on: bool, set: fn(&mut ExportOptions, bool)| {
                let weak = weak.clone();
                CheckBox::new(id, label)
                    .checked(on)
                    .disabled(reported)
                    .on_toggle(move |on, _, cx| {
                        let _ = weak.update(cx, |this, cx| {
                            set(&mut this.options, on);
                            cx.notify();
                        });
                    })
            };
        let o = self.options.clone();
        let mut col = div()
            .debug_selector(|| "exportOptions".into())
            .flex_1()
            .min_w(px(0.0))
            .min_h(px(24.0))
            .justify_center()
            .flex()
            .flex_col()
            .gap(px(8.0));
        if self.plugin_format.is_some() {
            return col;
        }
        if self.srv3_styles_visible() {
            col = col.child(self.srv3_table(window, cx));
            if self.srv3_show_all_visible() {
                col = col.child(self.srv3_show_all_box(cx));
            }
        }
        match self.format {
            ExportFormat::Srt => {
                let mut args = FluentArgs::new();
                args.set("arg1", FluentValue::from("{\\an}"));
                let align =
                    crate::with_app_i18n(cx, |i| i.format("export-alignment-as-tags", &args));
                col = col
                    .child(check(
                        "exportSrtAlignment",
                        align.into(),
                        o.srt_alignment_tags,
                        |o, v| o.srt_alignment_tags = v,
                    ))
                    .child(check(
                        "exportSrtColour",
                        t("export-text-colours-as-font-tags", cx),
                        o.srt_font_colour,
                        |o, v| o.srt_font_colour = v,
                    ));
            }
            ExportFormat::WebVtt => {
                col = col
                    .child(check(
                        "exportVttPositions",
                        t("export-positions-and-alignment", cx),
                        o.vtt_positions,
                        |o, v| o.vtt_positions = v,
                    ))
                    .child(check(
                        "exportVttStyles",
                        t("export-styles-and-colours", cx),
                        o.vtt_styles,
                        |o, v| o.vtt_styles = v,
                    ))
                    .child(check(
                        "exportVttKaraoke",
                        t("export-karaoke-timing", cx),
                        o.vtt_karaoke,
                        |o, v| o.vtt_karaoke = v,
                    ));
            }
            ExportFormat::PlainText => {
                col = col
                    .child(check(
                        "exportTextTimes",
                        t("export-start-and-end-times", cx),
                        o.text_times,
                        |o, v| o.text_times = v,
                    ))
                    .child(check(
                        "exportTextActors",
                        t("export-actor-names", cx),
                        o.text_actors,
                        |o, v| o.text_actors = v,
                    ));
            }
            _ => {}
        }
        if is_ttml_format(self.format) {
            let netflix = o.ttml_profile == TtmlProfile::Netflix;
            col = col.child(check(
                "exportTtmlNetflix",
                t("export-netflix-timed-text-style", cx),
                netflix,
                |o, v| {
                    o.ttml_profile = if v {
                        TtmlProfile::Netflix
                    } else {
                        TtmlProfile::Generic
                    }
                },
            ));
            if !netflix {
                col = col.child(check(
                    "exportTtmlFrames",
                    t("export-times-in-frames", cx),
                    o.ttml_frames,
                    |o, v| o.ttml_frames = v,
                ));
            }
            let language = self.widgets(window, cx).language.clone();
            let language_label = t("export-language", cx);
            col = col.child(
                div()
                    .ps_for(dir, px(20.0))
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(export_hint(language_label.clone(), cx).w_auto())
                    .child(
                        div().w(px(80.0)).child(
                            TextField::new("exportLanguage", &language)
                                .disabled(reported)
                                .aria_label(language_label),
                        ),
                    ),
            );
        }
        if self.merge_visible() {
            col = col.child(check(
                "exportMerge",
                t("export-merge-overlapping-lines-into-one", cx),
                o.merge_overlaps,
                |o, v| o.merge_overlaps = v,
            ));
        }
        if self.fps_visible() {
            let fps = self.widgets(window, cx).fps.clone();
            let fps_label = t("export-frame-rate", cx);
            col = col.child(
                div()
                    .ps_for(dir, px(20.0))
                    .flex()
                    .flex_row_for(dir)
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .child(export_hint(fps_label.clone(), cx).w_auto())
                    .child(
                        div().w(px(80.0)).child(
                            TextField::new("exportFps", &fps)
                                .disabled(reported)
                                .align(FieldAlign::Right)
                                .filter(step_settings::rate_input)
                                .aria_label(fps_label),
                        ),
                    )
                    .child(export_hint(t("export-fps", cx), cx).w_auto())
                    .children(video_fps(cx).map(|rate| {
                        Button::new("exportFpsFromVideo", t("export-use-video-frame-rate", cx))
                            .icon("fps-from-video")
                            .disabled(reported)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.set_fps_text(fps_text(rate), cx);
                                this.sync_text_widgets(window, cx);
                            }))
                    })),
            );
        }
        if is_ttml_format(self.format) && o.ttml_profile == TtmlProfile::Netflix {
            col = col.child(export_hint(
                t("export-text-stays-white-and-centred", cx),
                cx,
            ));
        }
        if self.format == ExportFormat::TMPlayer {
            col = col.child(export_hint(t("export-tmplayer-has-no-end-times", cx), cx));
        }
        if self.format == ExportFormat::Srv3 {
            col = col.child(export_hint(
                t("export-converted-as-ytsubconverter-1-6", cx),
                cx,
            ));
            if !self.srv3_rows.is_empty() {
                col = col.child(export_hint(
                    t("export-changed-options-are-saved-in", cx),
                    cx,
                ));
            }
        }
        col = col.children(self.ass_contents_rows(cx));
        if self.mux_visible() {
            col = col
                .child(
                    CheckBox::new("exportMux", t("export-mux-into-the-video", cx))
                        .checked(self.mux)
                        .disabled(reported)
                        .on_toggle({
                            let weak = weak.clone();
                            move |on, _, cx| {
                                let _ = weak.update(cx, |this, cx| this.set_mux(on, cx));
                            }
                        }),
                )
                .child(export_hint(t("export-opens-mux-to-mkv-with", cx), cx));
        }
        if matches!(self.format, ExportFormat::Sbv | ExportFormat::PlainText) {
            col = col.child(export_hint(
                t("export-formatting-colours-and-positions-are", cx),
                cx,
            ));
        }
        col
    }
}

/// Why YouTube Timed Text can't hold a Document, from an export's refusal.
pub fn refusal_text(reason: &str, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", FluentValue::from(reason));
    crate::with_app_i18n(cx, |i| {
        i.format("export-youtube-timed-text-couldn-t", &args)
    })
}

const FAR_RIGHT: f32 = 1_000_000.0;

fn label_cell(text: SharedString, width: Pixels, top: bool, cx: &App) -> gpui::Div {
    export_hint(text, cx)
        .w(width)
        .flex_none()
        .whitespace_nowrap()
        .when(top, |d| {
            d.h(px(24.0))
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
        })
}

impl ExportDialogView {
    fn progress_shown(&self) -> bool {
        self.running
            .as_ref()
            .is_some_and(|running| running.progress_shown)
    }

    /// What the run does now and how far it is, once it is known.
    fn run_progress(&self, cx: &App) -> (String, Option<f32>) {
        let started = (self.running.as_ref()).and_then(|running| running.signals.started());
        let Some(step) = started else {
            let exporting = crate::with_app_i18n(cx, |i| i.get("export-exporting").into_owned());
            return (exporting, None);
        };
        let mut args = FluentArgs::new();
        args.set("arg1", FluentValue::from(step.name.as_str()));
        args.set("arg2", FluentValue::from(step.step as i64));
        args.set("arg3", FluentValue::from(step.count as i64));
        let doing = crate::with_app_i18n(cx, |i| i.format("export-before-export-step-of", &args));
        (doing, Some((step.step - 1) as f32 / step.count as f32))
    }

    fn running_row(&self, cx: &mut Context<Self>) -> gpui::Div {
        let dir = program_direction(cx);
        let roles = active_theme(cx).roles;
        let t = |key: &str, cx: &App| crate::with_app_i18n(cx, |i| i.get(key).into_owned());
        let (doing, progress) = self.run_progress(cx);
        let closing = t("export-closing-the-window-keeps-it", cx);
        div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        export_hint(doing, cx)
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_color(colour_to_rgba(roles.text())),
                    )
                    .child(export_hint(closing, cx).w_auto().flex_none())
                    .when(self.plugin_format.is_none(), |row| {
                        row.child(
                            Button::new("exportStop", t("export-stop", cx))
                                .flat()
                                .on_click(cx.listener(|this, _, _, cx| this.stop_export(cx))),
                        )
                    }),
            )
            .child(run_line(Some(progress.unwrap_or_default()), cx))
    }

    fn show_again(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.visible = true;
        self.widgets = None;
        self.widgets(window, cx);
    }
}

impl Render for ExportDialogView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let dir = program_direction(cx);
        if !self.visible {
            window.defer(cx, |window, _| window.remove_window());
        }
        let t = |key: &str, cx: &App| {
            SharedString::from(crate::with_app_i18n(cx, |i| i.get(key).into_owned()))
        };
        let tf = |key: &str, n: usize, cx: &App| {
            let mut args = FluentArgs::new();
            args.set("arg1", FluentValue::from(n as i64));
            SharedString::from(crate::with_app_i18n(cx, |i| i.format(key, &args)))
        };
        let roles = active_theme(cx).roles;
        let w = self.widgets(window, cx);
        let destination_box = w.destination.clone();
        let counts = self.count_lines(cx);
        let (all, selected, shown) = counts;
        let version_counts = self.count_versions(counts, cx);
        let labels = [
            t("export-format", cx),
            t("export-encoding", cx),
            t("export-lines", cx),
            t("export-save-to", cx),
            t("export-options", cx),
            t("export-before-export-d72ce99d", cx),
            t("export-versions", cx),
        ];
        let small_px = role_px(TypeRole::SMALL, cx);
        let label_w = labels
            .iter()
            .map(|l| text_width_at(l, gpui::FontWeight::NORMAL, small_px, window, cx))
            .fold(px(0.0), Pixels::max)
            .ceil();
        let widest = |items: &[SharedString], window: &mut Window, cx: &mut App| {
            items
                .iter()
                .map(|s| text_width(s, gpui::FontWeight::SEMIBOLD, window, cx))
                .fold(px(0.0), Pixels::max)
                .ceil()
                + px(36.0)
        };
        let plugins = plugin_formats(cx);
        let format_items: Vec<SharedString> = self
            .formats
            .iter()
            .map(|m| SharedString::from(format_choice_label(m, cx)))
            .chain(plugins.iter().map(|plugin| plugin.name.clone().into()))
            .collect();
        let format_w = widest(&format_items, window, cx);
        let encoding_items: Vec<SharedString> = EXPORT_ENCODINGS
            .iter()
            .map(|e| SharedString::from(e.name))
            .collect();
        let encoding_w = widest(&encoding_items, window, cx);
        let weak = cx.entity().downgrade();
        let choices: Vec<(String, String)> = self
            .formats
            .iter()
            .map(|m| (m.id.to_owned(), m.extension.to_owned()))
            .chain(plugins.into_iter().map(|p| (p.id, p.extension)))
            .collect();
        let format_index = choices.iter().position(|(id, _)| id == self.format_id());
        let format_box = ComboBox::new("exportFormat", format_items, format_index)
            .aria_label(labels[0].clone())
            .disabled(self.reported)
            .when(!self.reported, |format| {
                format.track_focus(&self.focus_handle)
            })
            .on_select({
                let weak = weak.clone();
                move |i, window, cx| {
                    let _ = weak.update(cx, |this, cx| {
                        if let Some((id, extension)) = choices.get(i) {
                            this.switch_format(id, extension, cx);
                            this.sync_text_widgets(window, cx);
                        }
                    });
                }
            });
        let encoding_box =
            ComboBox::new("exportEncoding", encoding_items, Some(self.encoding_index))
                .aria_label(labels[1].clone())
                .disabled(self.reported)
                .on_select({
                    let weak = weak.clone();
                    move |i, _, cx| {
                        let _ = weak.update(cx, |this, cx| this.set_encoding_index(i, cx));
                    }
                });
        let scope_index = match self.line_scope {
            ExportLineScope::All => 0,
            ExportLineScope::Selected => 1,
            ExportLineScope::Shown => 2,
        };
        let lines = SegmentedButtons::new(
            "exportLines",
            vec![
                Segment::new(tf("export-all", all, cx)),
                Segment::new(tf("export-selected", selected, cx)),
                Segment::new(tf("export-shown", shown, cx)),
            ],
            scope_index,
        )
        .disabled(self.reported)
        .on_activate({
            let weak = weak.clone();
            move |i, _, cx| {
                let scope = [
                    ExportLineScope::All,
                    ExportLineScope::Selected,
                    ExportLineScope::Shown,
                ][i];
                let _ = weak.update(cx, |this, cx| this.set_line_scope(scope, cx));
            }
        });
        let save_to = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(8.0))
            .child(
                div().flex_1().min_w(px(0.0)).child(
                    TextField::new("exportDestination", &destination_box)
                        .aria_label(labels[3].clone())
                        .disabled(self.reported)
                        .font(crate::qt_controls::mono_font_family(cx), small_px.into()),
                ),
            )
            .child(
                Button::new("exportBrowse", t("export-browse", cx))
                    .flat()
                    .disabled(self.reported)
                    .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
            );
        let row = |label: SharedString, top: bool, content: gpui::AnyElement, cx: &App| {
            div()
                .flex()
                .flex_row_for(dir)
                .when(!top, |d| d.items_center())
                .gap(px(12.0))
                .child(label_cell(label, label_w, top, cx))
                .child(content)
        };
        let mut form = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w(px(712.0))
            .child(row(
                labels[0].clone(),
                false,
                div().w(format_w).child(format_box).into_any_element(),
                cx,
            ))
            .when(self.encoding_visible(), |d| {
                d.child(row(
                    labels[1].clone(),
                    false,
                    div().w(encoding_w).child(encoding_box).into_any_element(),
                    cx,
                ))
            })
            .child(row(labels[2].clone(), false, lines.into_any_element(), cx))
            .child(row(
                labels[3].clone(),
                false,
                save_to.into_any_element(),
                cx,
            ))
            .when(self.versions_visible(), |form| {
                let versions = self.versions_column(version_counts, cx);
                form.child(row(
                    labels[6].clone(),
                    true,
                    versions.into_any_element(),
                    cx,
                ))
            })
            .child(row(
                labels[4].clone(),
                true,
                self.options_column(window, cx).into_any_element(),
                cx,
            ));
        if self.plugin_format.is_none() {
            form = form.child(row(
                labels[5].clone(),
                true,
                self.before_export_column(window, cx).into_any_element(),
                cx,
            ));
        }
        let mut layout = DialogLayout::new(760.0).scrolls(&self.scroll);
        layout = if self.exporting() {
            layout.child(
                div()
                    .relative()
                    .child(form.when(self.progress_shown(), |form| form.opacity(0.5)))
                    .child(div().absolute().inset_0().occlude()),
            )
        } else {
            layout.child(form)
        };
        if self.progress_shown() {
            layout = layout.child(self.running_row(cx));
        }
        if self.stopped {
            layout = layout.child(export_hint(t("export-stopped-nothing-was-written", cx), cx));
        }
        if !self.problem.is_empty() && !self.write_failed {
            if self.show_problems {
                layout = layout.child(
                    div()
                        .flex()
                        .flex_row_for(dir)
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(FieldError::new("exportProblem", self.problem.clone())),
                        )
                        .child(
                            Button::new("exportShowProblems", t("hss-bar-show-problems", cx))
                                .flat()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    this.open_problems(window, cx);
                                })),
                        ),
                );
            } else {
                layout = layout.child(FieldError::new("exportProblem", self.problem.clone()));
            }
        }
        if self.write_failed {
            layout = layout.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(crate::qt_controls::icon(
                        "notice-warning",
                        16.0,
                        roles.danger(),
                    ))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_color(colour_to_rgba(roles.danger()))
                            .child(self.write_failed_text.clone()),
                    )
                    .child(
                        Button::new("exportChooseFolder", t("export-choose-another-folder", cx))
                            .flat()
                            .on_click(cx.listener(|this, _, window, cx| this.browse(window, cx))),
                    )
                    .child(
                        Button::new("exportProblemDetails", t("export-details", cx))
                            .flat()
                            .on_click(cx.listener(|this, _, _, cx| this.show_problem_details(cx))),
                    ),
            );
        }
        if self.reported {
            layout = layout.child(self.report_panel(window, cx));
            if !self.report.lost.is_empty() {
                layout = layout.leading(
                    div()
                        .text_size(role_px(TypeRole::SMALL, cx))
                        .text_color(colour_to_rgba(roles.muted()))
                        .child(t("export-choose-a-line-to-select", cx)),
                );
            }
        }
        layout = layout.child(self.messages.read(cx).box_view().clone());
        if self.reported {
            layout = layout
                .button(
                    Button::new("exportShowFile", t("export-show-the-file", cx))
                        .flat()
                        .on_click(cx.listener(|this, _, _, cx| {
                            cx.reveal_path(&this.shown_file);
                        })),
                )
                .button(
                    Button::new("exportClose", t("export-close", cx))
                        .primary()
                        .track_focus(&self.focus_handle)
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.close(cx);
                            window.remove_window();
                        })),
                );
        } else {
            layout = layout
                .button(
                    Button::new("exportRun", t("export-export", cx))
                        .primary()
                        .disabled(!self.run_enabled())
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.run_export(cx);
                        })),
                )
                .button(
                    Button::new("exportCancel", t("export-cancel", cx)).on_click(cx.listener(
                        |this, _, window, cx| {
                            this.close(cx);
                            window.remove_window();
                        },
                    )),
                );
        }
        layout.render(
            t("export-export-as", cx),
            window,
            cx,
            |this, window, cx| {
                this.close(cx);
                window.remove_window();
            },
            |this, window, cx| {
                if this.reported {
                    this.close(cx);
                    window.remove_window();
                } else if this.question.is_none() && !this.srv3_colours.picking(cx) {
                    this.run_export(cx);
                }
            },
        )
    }
}

pub fn open_export_window(
    opener: Option<&mut Window>,
    cx: &mut App,
) -> Result<(), hikari_shell::CommandError> {
    use hikari_shell::{CommandError, EditorFocusHandle, SettingsHandle, WorkspaceHandle};
    let workspace = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("workspace unavailable".into()))?;
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("settings unavailable".into()))?;
    let editor_focus = cx
        .try_global::<EditorFocusHandle>()
        .map(|h| h.0.clone())
        .unwrap_or_else(|| cx.new(|_| EditorFocusEntity::new()));
    let title = crate::with_app_i18n(cx, |i| i.get("export-export-as").into_owned());
    let spec = DialogWindowSpec {
        id: DIALOG_ID,
        title: title.into(),
        size: gpui::size(px(760.0), px(396.0)),
        modal: true,
        resizable: false,
        flush: false,
        plain_initial_focus: false,
    };
    open_dialog_view(spec, opener, cx, move |window, cx| {
        if let Some(view) = cx.default_global::<RunsOn>().0.clone() {
            if !view.read(cx).exporting() {
                cx.default_global::<RunsOn>().0 = None;
            }
            view.update(cx, |view, cx| view.show_again(window, cx));
            return view;
        }
        cx.new(|cx| {
            let mut view = ExportDialogView::new(workspace, settings, editor_focus, cx);
            view.open_for_active_document(cx);
            view.widgets(window, cx);
            view
        })
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use hikari_document::{SaveError, SaveRefusal};

    use super::{ExportWriteError, fps_text, remembered_fps, remembered_netflix};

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
            (
                SaveError::Refused(SaveRefusal::WriteInProgress),
                ExportWriteError::Other,
            ),
        ] {
            assert_eq!(ExportWriteError::from(error), shown);
        }
    }
}
