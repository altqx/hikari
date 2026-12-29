use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_ass::{SaveOptions, encode_ass};
use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_fonts::{FontAttachment, FontServicePort};
use hikari_grammar::GrammarFinding;
use hikari_hss_session::GeneratedView;
use hikari_matroska::ffmpeg::{AudioClipFormat, FfmpegTools, VideoClipFormat, find_ffmpeg};
use hikari_matroska::mux::{ChapterSourceChoice, MkvToolNixTools, find_mkvtoolnix};
use hikari_seams::{MorphAnalyzer, RegexEngine, SpellChecker};
use hikari_tools::problems::Problems;
use hikari_vcs::{AskedGit, VcsFailure, VcsPort};
use serde_json::Value;

use crate::folder_skills::SkillHost;
use crate::guarded_places::AppPlaces;
use crate::kept_files::ProjectList;
use crate::marks::RowMarks;
use crate::registry::{ApiResult, Caller};

/// Minimal workspace view exposed to API operations.
#[derive(Clone, Debug)]
pub struct WorkspaceDocument {
    pub id: DocumentId,
    pub title: String,
    pub path: Option<String>,
    pub plugin_format: Option<String>,
}

pub trait DocumentHost {
    fn documents(&self) -> Vec<WorkspaceDocument>;
    fn editing_target(&self) -> Option<DocumentId>;
    fn reference(&self) -> Option<DocumentId> {
        None
    }
    fn session(&self, document: DocumentId) -> Option<&DocumentSession>;
    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession>;
    fn path(&self, document: DocumentId) -> Option<String> {
        self.documents()
            .into_iter()
            .find(|d| d.id == document)
            .and_then(|d| d.path)
    }
    fn plugin_format(&self, document: DocumentId) -> Option<String> {
        self.documents()
            .into_iter()
            .find(|d| d.id == document)
            .and_then(|d| d.plugin_format)
    }
    /// What the blocks of an open `.hss` made; `None` when nothing in it makes Lines.
    fn generated(&self, _document: DocumentId) -> Option<GeneratedView> {
        None
    }
    fn select(&mut self, document: DocumentId, selection: Selection) -> bool;
    fn committed(&mut self, document: DocumentId);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandState {
    pub enabled: bool,
    pub disabled_reason: String,
    pub keys: Vec<String>,
}

pub trait CommandHost {
    fn state(&self, command: &str) -> Option<CommandState>;
    fn run(&mut self, command: &str) -> bool;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PanelState {
    pub id: String,
    pub title: String,
    pub open: bool,
    pub floating: bool,
    pub focused: bool,
}

pub trait PanelHost {
    fn panels(&self) -> Vec<PanelState>;
    fn set_open(&mut self, panel: &str, open: bool) -> bool;
    fn focus(&mut self, panel: &str) -> bool;
}

pub trait FileHost {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>>;
    fn write(&mut self, path: &str, bytes: &[u8]) -> bool;
    /// Where plugins can't write, whatever folders they were granted.
    fn app_places(&self) -> AppPlaces;
}

/// A file an AI caller wants to write, waiting for the user's review.
pub struct StagedFile<'a> {
    pub caller_id: &'a str,
    pub caller_label: &'a str,
    pub path: &'a str,
    pub name: &'a str,
    pub before: Option<Vec<u8>>,
    pub after: &'a [u8],
}

/// Holds AI file writes for user review instead of touching disk immediately.
pub trait AiReviewHost {
    fn stage_file(&mut self, file: StagedFile<'_>);
    /// The content a file has in the review, when a write to it waits there.
    fn staged(&self, path: &str) -> Option<Vec<u8>>;
    /// Whether `document` currently has unaccepted AI edits awaiting user review.
    fn has_pending_document_edits(
        &self,
        _document: DocumentId,
        _session: &DocumentSession,
    ) -> bool {
        false
    }
    #[allow(clippy::too_many_arguments)]
    fn record_document_edit(
        &mut self,
        _document: DocumentId,
        _caller_id: &str,
        _caller_label: &str,
        _name: &str,
        _before: &SubtitleDocument,
        _previous: ContentId,
        _session: &DocumentSession,
    ) {
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectState {
    pub name: String,
    pub root: String,
    pub trusted: bool,
}

pub trait ProjectHost {
    /// The Project of the main window used last.
    fn project(&self) -> Option<ProjectState>;
    /// The Project of the main window that has `document` open.
    fn project_of(&self, document: DocumentId) -> Option<ProjectState>;
    /// What the Project in `folder` keeps from AI, if there is one.
    fn kept_from_ai(&self, folder: &Path) -> ProjectList;
    /// Tells the user that `settings_file` can't be read and what that keeps from AI.
    fn unreadable_settings(&self, settings_file: &Path) -> String;
}

pub trait TranslationHost {
    fn project_folder(&self, id: DocumentId, document: &SubtitleDocument) -> Option<String>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginCommandInfo {
    pub id: String,
    pub title: String,
    pub enabled: bool,
    pub disabled_reason: String,
    pub keys: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginState {
    pub id: String,
    pub name: String,
    pub version: String,
    pub description: String,
    /// `file` or `marketplace`.
    pub source: String,
    pub signed: bool,
    pub enabled: bool,
    pub full_trust: bool,
    pub revoked: bool,
    /// Only while the plugin runs.
    pub commands: Vec<PluginCommandInfo>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FormatInfo {
    pub id: String,
    pub plugin: String,
    pub name: String,
    pub extensions: Vec<String>,
    pub can_import: bool,
    pub can_export: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PluginRun {
    Ran,
    NotInstalled,
    NotRunning,
    UnknownCommand,
    Disabled,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StatusItemChange {
    pub id: String,
    pub text: Option<String>,
    pub icon: Option<String>,
    pub tooltip: Option<String>,
    pub tone: Option<String>,
    pub visible: Option<bool>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusItemSet {
    Set,
    NotRunning,
    UnknownItem,
    Empty,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginFile {
    pub path: String,
    pub content: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginReview {
    pub id: String,
    pub name: String,
    pub version: String,
    pub change: String,
    pub installed_version: String,
    pub full_trust: bool,
    pub needs_retrust: bool,
    pub key_id: String,
    pub pinned_key_id: String,
    pub permissions: Vec<String>,
    pub commands: Vec<String>,
    pub files: Vec<PluginFile>,
    pub digest: String,
}

pub trait PluginHost {
    fn plugins(&self) -> Vec<PluginState>;
    fn formats(&self) -> Vec<FormatInfo> {
        Vec::new()
    }
    fn manifest(&self, plugin: &str) -> Option<String>;
    fn run(&mut self, plugin: &str, command: &str, via: &str) -> PluginRun;
    /// `plugin` is the plugin's id, without the caller id's `plugin:`.
    fn set_status_item(&mut self, plugin: &str, change: &StatusItemChange) -> StatusItemSet;
    fn review(&mut self, package: &str) -> Result<PluginReview, String>;
    fn install(&mut self, package: &str, digest: &str) -> Result<PluginReview, String>;
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct SettingInfo {
    pub key: String,
    pub title: String,
    pub value: Value,
    pub default_value: Value,
    pub setting_type: String,
    pub scope: String,
    pub source: String,
    pub projectable: bool,
    pub secret: bool,
    /// Only the user changes it; every caller is refused.
    pub user_only: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SettingRefusal {
    /// The value doesn't fit the setting, and why (English).
    Invalid(String),
    Refused,
}

/// The settings callers see: the app's, with `source` [`APP_SETTINGS`], and plugins' as
/// `plugin.<plugin id>.<setting id>`.
pub trait SettingsHost {
    fn list(&self) -> Vec<SettingInfo>;
    fn find(&self, key: &str) -> Option<SettingInfo> {
        self.list().into_iter().find(|setting| setting.key == key)
    }
    fn set(&mut self, key: &str, value: &Value) -> Result<(), SettingRefusal>;
    fn open(&mut self, setting: &str, project: bool);
}

pub const APP_SETTINGS: &str = "app";

pub trait PresenceHost {
    /// `plugin` is the plugin's id, without the caller id's `plugin:`.
    fn set_plugin_text(&mut self, plugin: &str, text: &str);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramFile {
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProgramCall {
    pub program: String,
    pub args: Vec<String>,
    pub files: Vec<ProgramFile>,
    pub input: Vec<u8>,
    pub base64: bool,
    pub timeout_ms: i32,
}

pub trait ProgramHost {
    fn run(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult;
    fn start(&mut self, caller: &Caller, call: ProgramCall) -> ApiResult;
    fn send(&mut self, caller: &Caller, process: &str, data: &str, close: bool) -> ApiResult;
    fn stop(&mut self, caller: &Caller, process: &str) -> ApiResult;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MacroInfo {
    pub script: String,
    pub file: String,
    pub macro_name: String,
    pub ordinal: usize,
    pub description: String,
    pub enabled: bool,
    pub disabled_reason: String,
    pub keys: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DialogControlInfo {
    pub name: String,
    pub kind: String,
    pub label: String,
    pub hint: String,
    pub items: Vec<String>,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: Option<f64>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct DialogAnswer {
    pub key: String,
    pub values: serde_json::Map<String, Value>,
    pub button: String,
    pub controls: Vec<DialogControlInfo>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct MacroRequest {
    pub file: String,
    pub macro_name: String,
    pub show_answered: bool,
    pub answers: Vec<DialogAnswer>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MacroStart {
    Busy,
    NotFound,
    NoDocument,
    Ambiguous,
    Disabled,
    /// The script's file changed since the user let it run.
    NotApproved,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct LuaScript {
    pub name: String,
    pub text: String,
    pub macro_name: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LuaStart {
    Started,
    Busy,
    NoDocument,
    NotSaved,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct LuaRun {
    pub outcome: String,
    pub message: String,
    pub log: String,
    pub file: String,
    pub document: Option<DocumentId>,
    pub dialogs: Vec<DialogAnswer>,
}

pub trait AutomationHost {
    fn macros(&self) -> Vec<MacroInfo>;
    /// Runs a macro to its end.
    fn run_macro(&mut self, request: MacroRequest) -> Result<LuaRun, MacroStart>;
    /// Starts a macro without waiting for its end.
    fn start_macro(&mut self, request: MacroRequest) -> Result<(), MacroStart> {
        self.run_macro(request).map(|_| ())
    }
    /// Whether this call's macro ran already, so that only its answer is left to give.
    fn has_run_macro(&self) -> bool {
        false
    }
    fn run_script(&mut self, _script: LuaScript) -> Result<LuaRun, LuaStart> {
        Err(LuaStart::NotSaved)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoFrameRequest {
    pub from: u64,
    pub to: u64,
    pub stride: u64,
    pub max_edge: u32,
    pub luma: bool,
}

impl VideoFrameRequest {
    pub fn frames(self) -> impl Iterator<Item = u64> {
        let step = usize::try_from(self.stride.max(1)).unwrap_or(usize::MAX);
        (self.from..=self.to).step_by(step)
    }
}

/// A decoded picture: `width * 4` BGRA bytes per row, top row first.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrameData {
    pub width: u32,
    pub height: u32,
    pub bgra: Vec<u8>,
}

/// Every picture a [`VideoFrameRequest`] asked for, in order, as `hikari_media_helper::shrink` makes it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SmallFrames {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<Vec<u8>>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AudioInfo {
    pub ready: bool,
    pub duration_ms: i64,
    pub sample_rate: i64,
    pub channels: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AudioPeaks {
    pub min: Vec<i16>,
    pub max: Vec<i16>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AudioPeaksError {
    Unavailable,
    Loading,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct OverlayFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub pixels: Vec<u8>,
    pub empty: bool,
    pub bounds: Option<PixelRect>,
}

pub trait RenderHost {
    fn render(
        &mut self,
        document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame>;

    fn render_at_time(
        &mut self,
        _document: DocumentId,
        _subtitle_doc: &SubtitleDocument,
        _time_ms: i64,
        _width: u32,
        _height: u32,
    ) -> Option<OverlayFrame> {
        None
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MediaStreamInfo {
    pub index: u32,
    pub kind: String,
    pub codec: Option<String>,
    pub language: Option<String>,
    pub title: Option<String>,
}

pub trait MediaHost {
    fn video_open(&self) -> bool;
    fn video_size(&self) -> (u32, u32);
    fn video_aspect(&self) -> (u32, u32) {
        let (w, h) = self.video_size();
        if w == 0 || h == 0 { (1, 1) } else { (w, h) }
    }
    fn video_path(&self) -> Option<String> {
        None
    }
    fn video_fps(&self) -> Option<f64> {
        None
    }
    fn video_frame_count(&self) -> Option<u64> {
        None
    }
    fn video_duration_ms(&self) -> Option<i64> {
        None
    }
    fn subtitle_renderer(&self) -> Option<String> {
        None
    }
    fn media_streams(&self) -> Vec<MediaStreamInfo> {
        Vec::new()
    }
    fn audio_path(&self) -> Option<String> {
        None
    }
    fn frame_shown(&self) -> u64 {
        0
    }
    fn frame_from_ms(&self, _ms: i64) -> Option<u64> {
        None
    }
    fn ms_from_frame(&self, _frame: u64) -> Option<i64> {
        None
    }
    fn keyframes(&self) -> Option<Vec<i64>> {
        None
    }
    fn keyframe_type(&self, _frame: i64) -> &'static str {
        "keyframe"
    }
    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<VideoFrameData>;
    /// Frames shrunk where they are decoded, or the first frame that couldn't be; `None` when not offered.
    fn small_frames(
        &mut self,
        _request: VideoFrameRequest,
        _with_subtitles: bool,
    ) -> Option<Result<SmallFrames, u64>> {
        None
    }
    fn audio_open(&self) -> bool {
        false
    }
    fn audio_info(&self) -> Option<AudioInfo> {
        None
    }
    fn audio_peaks(
        &self,
        _start_ms: i64,
        _end_ms: i64,
        _buckets: usize,
    ) -> Result<AudioPeaks, AudioPeaksError> {
        Err(AudioPeaksError::Unavailable)
    }
    fn audio_rms_db(&self, _start_ms: i64, _end_ms: i64, _buckets: usize) -> Option<Vec<f64>> {
        None
    }
}

pub trait KeyframesHost {
    /// Replaces the keyframes as Open keyframes does; with `file`, writes them there first and opens that file.
    fn set_keyframes(&mut self, frames: &[i64], file: Option<&str>) -> Result<(), String>;
}

pub trait EffectsHost {
    fn options(&self) -> hikari_node_effects::NodeEffectOptions<'_>;
}

pub trait TypesetHost {
    fn measure(&self) -> hikari_visual_tools::PerspectiveTextMeasure<'_>;
}

/// Payload of an attached motion track exposed to `motion.*` operations.
#[derive(Clone, Debug, PartialEq)]
pub enum MotionTrackKind {
    AfterEffects(hikari_motion_data::Track),
    PowerPin(hikari_visual_tools::PowerPin),
}

/// A motion track attached to a document or confined workspace folder.
#[derive(Clone, Debug, PartialEq)]
pub struct AttachedMotionTrack {
    pub id: String,
    pub name: String,
    pub source: String,
    pub first_frame: Option<i64>,
    pub kind: MotionTrackKind,
}

/// Host-provided motion tracks for `motion.inspect` and `motion.apply_tracking`.
pub trait MotionHost {
    fn tracks(
        &self,
        _document: DocumentId,
        _authorized_project: Option<&Path>,
    ) -> Vec<AttachedMotionTrack> {
        Vec::new()
    }
}

/// Host-provided font discovery and confined project font directories for `fonts.*` operations.
pub trait FontHost {
    fn service(&self) -> Option<&dyn FontServicePort> {
        None
    }

    fn project_font_folders(&self, _document: Option<DocumentId>) -> Vec<PathBuf> {
        Vec::new()
    }

    fn project_fonts(&self, _document: Option<DocumentId>) -> Vec<FontAttachment> {
        Vec::new()
    }
}

/// Failure loading or selecting a spell-checking dictionary for `spelling.check`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpellingHostError {
    Unavailable(String),
    UnknownLanguage {
        requested: String,
        available: Vec<String>,
    },
}

/// Host-provided Hunspell / spelling checker access for `spelling.check`.
pub trait SpellingHost {
    fn active_language(&self) -> Option<String>;

    fn available_languages(&self) -> Vec<String>;

    fn checker_for(
        &self,
        language: Option<&str>,
    ) -> Result<Arc<dyn SpellChecker>, SpellingHostError>;
}

/// Failure running grammar analysis for `grammar.check`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum GrammarHostError {
    Unavailable(String),
    Disabled(String),
    Failed(String),
}

/// Host-provided Harper grammar checking access for `grammar.check`.
pub trait GrammarHost {
    fn dialect(&self) -> Option<String> {
        None
    }

    /// Checks a batch of tag-stripped plain texts for grammar diagnostics.
    /// Returns `Ok(None)` when async slow work has been scheduled and the host will retry.
    fn check_texts(
        &mut self,
        texts: &[String],
        dialect: Option<&str>,
    ) -> Result<Option<Vec<Vec<GrammarFinding>>>, GrammarHostError>;
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlignRequest {
    pub program: String,
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    pub language: String,
    pub dictionary: String,
    pub acoustic_model: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlignedWord {
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AlignResult {
    pub outcome: String,
    pub message: String,
    pub words: Vec<AlignedWord>,
}

#[derive(Clone, Debug, Default)]
pub struct TemplatePreviewOutcome {
    pub result: Option<hikari_lua_protocol::MacroResult>,
    pub error: String,
}

pub trait KaraokeTemplaterHost {
    fn available(&self) -> bool;
    fn preview(&mut self, snapshot: &hikari_lua_protocol::MacroSnapshot) -> TemplatePreviewOutcome;
}

/// Host-provided external forced-alignment service for `align.run`.
pub trait AlignHost {
    fn available_programs(&self) -> Vec<String> {
        Vec::new()
    }
    fn align(&mut self, _request: &AlignRequest) -> AlignResult {
        AlignResult {
            outcome: "missing".to_owned(),
            message: "No external aligner is configured.".to_owned(),
            words: Vec::new(),
        }
    }
}

pub trait KaraokeHost {
    fn classes(&self) -> hikari_audio_core::KaraokeCharClass {
        hikari_audio_core::KaraokeCharClass::ascii()
    }
    fn hyphenation(&self) -> Option<&hikari_audio_core::Hyphenation> {
        None
    }
    fn readings(&self) -> Option<hikari_audio_core::ReadingAnalyzer<'_>> {
        None
    }
    fn onsets(&mut self) -> Option<Vec<i32>> {
        None
    }
    fn templater(&mut self) -> Option<&mut dyn KaraokeTemplaterHost> {
        None
    }
    /// The record the editors keep of which documents may run their Lua. Without one no document
    /// is trusted.
    fn lua_trust(&self) -> hikari_automation::SharedLuaTrust {
        hikari_automation::SharedLuaTrust::default()
    }
    fn align(&mut self, _request: &AlignRequest) -> AlignResult {
        AlignResult {
            outcome: "missing".to_owned(),
            message: "No aligner is configured.".to_owned(),
            words: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectedMuxFont {
    pub name: String,
    pub path: Option<PathBuf>,
    pub bytes: Option<Vec<u8>>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CollectedMuxFonts {
    /// The ASS script the fonts were collected for.
    pub script: Vec<u8>,
    pub fonts: Vec<CollectedMuxFont>,
    pub missing: Vec<String>,
    pub warnings: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaInspectRequest {
    pub source: PathBuf,
    pub display_name: String,
    pub include_keyframes: bool,
    pub include_chapters: bool,
    pub is_active_video: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExtractAudioRequest {
    pub source: PathBuf,
    pub start_ms: i64,
    pub end_ms: i64,
    pub format: AudioClipFormat,
    pub audio_track: Option<u32>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u8>,
    pub inline_audio: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MuxJobSpec {
    pub video_path: PathBuf,
    pub output_path: PathBuf,
    pub display_output: String,
    pub subtitle_ass: Option<Vec<u8>>,
    pub subtitle_language: Option<String>,
    pub subtitle_name: Option<String>,
    pub title: Option<String>,
    pub fonts: Vec<CollectedMuxFont>,
    pub missing_fonts: Vec<String>,
    pub warnings: Vec<String>,
    pub chapters: ChapterSourceChoice,
    pub split: Option<String>,
    pub cut_range_ms: Option<(i64, i64)>,
    pub duration_ms: Option<i64>,
    pub keep_source_subtitles: bool,
    pub track_ids: Option<Vec<u64>>,
    pub overwrite: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BurnRendererChoice {
    Active,
    Libass,
    VsFilterMod,
    FfmpegLibass,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BurnModeChoice {
    Exact,
    Fast,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct BurnClipRequest {
    pub video_path: PathBuf,
    pub document: Option<DocumentId>,
    pub ass_bytes: Vec<u8>,
    pub fonts: Vec<CollectedMuxFont>,
    pub start_ms: i64,
    pub end_ms: i64,
    pub max_duration_ms: i64,
    pub renderer: BurnRendererChoice,
    pub mode: BurnModeChoice,
    pub format: VideoClipFormat,
    pub max_height: Option<u32>,
    pub include_audio: bool,
}

pub trait MediaMuxHost {
    fn active_video_path(&self) -> Option<PathBuf> {
        None
    }
    fn active_renderer_name(&self) -> Option<String> {
        None
    }
    fn clips_dir(&self) -> Option<PathBuf> {
        None
    }
    fn mkvtoolnix(&self) -> Result<MkvToolNixTools, String> {
        find_mkvtoolnix(None, None).map_err(|e| format!("{e:?}"))
    }
    fn ffmpeg(&self) -> Result<FfmpegTools, String> {
        find_ffmpeg(None, None).map_err(|e| e.to_string())
    }
    /// `None` while off-UI-thread work still runs; the host invokes the call again once done.
    fn collect_fonts(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        _source_video: Option<&Path>,
    ) -> Option<CollectedMuxFonts> {
        Some(CollectedMuxFonts {
            script: encode_ass(subtitle_doc.parts(), SaveOptions::default()),
            ..CollectedMuxFonts::default()
        })
    }
    /// `None` while off-UI-thread work still runs; the host invokes the call again once done.
    fn inspect_media(&mut self, _request: MediaInspectRequest) -> Option<ApiResult> {
        None
    }
    /// `None` while off-UI-thread work still runs; the host invokes the call again once done.
    fn extract_audio(&mut self, _request: ExtractAudioRequest) -> Option<ApiResult> {
        None
    }
    /// `None` while off-UI-thread work still runs; the host invokes the call again once done.
    fn plan_mux(&mut self, _spec: MuxJobSpec) -> Option<ApiResult> {
        None
    }
    /// `None` while off-UI-thread work still runs; the host invokes the call again once done.
    fn run_mux(&mut self, _spec: MuxJobSpec) -> Option<ApiResult> {
        None
    }
    /// `None` while off-UI-thread work still runs; the host invokes the call again once done.
    fn burn_clip(&mut self, _request: BurnClipRequest) -> Option<ApiResult> {
        None
    }
}

/// Extension handler for domain-specific operation groups wired by L4/domain crates
/// (video/audio media, automation/macros, karaoke, typeset, node effects).
pub trait OperationDelegate {
    fn handle(&mut self, operation: &str, caller: &Caller, params: &Value) -> Option<ApiResult>;
}

/// Outcome of asking the host workspace to open a confined subtitle file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum OpenDocumentOutcome {
    /// Tab is open and active (either newly opened or already open).
    Opened {
        document: DocumentId,
        already_open: bool,
    },
    /// Opening was queued asynchronously on the host UI.
    Queued { path: String },
    /// Opening failed or was refused by the host.
    Failed(String),
}

/// Outcome of asking the host workspace to reload an open document from disk.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReloadDocumentOutcome {
    Reloaded {
        document: DocumentId,
        revision: u64,
        lines: usize,
    },
    Unchanged {
        document: DocumentId,
        revision: u64,
    },
    Dirty,
    PendingReview,
    NoFileOnDisk,
    Saving,
    TooLarge,
    UnsupportedFormat,
    NotFound,
    Failed(String),
}

/// Host port for switching tabs, opening confined subtitle documents, and reloading from disk.
pub trait WorkspaceHost {
    fn activate_document(&mut self, document: DocumentId) -> bool;
    fn open_file(&mut self, path: &Path) -> OpenDocumentOutcome;
    /// Reloads `document` from disk; returns `None` while async slow work runs.
    fn reload_document(
        &mut self,
        _document: DocumentId,
        _force: bool,
    ) -> Option<ReloadDocumentOutcome> {
        Some(ReloadDocumentOutcome::Failed(
            "Document reload is not available on this host.".to_owned(),
        ))
    }
}

/// Request to evaluate `.hss` generator blocks when trusted.
pub struct HssTemplateEvalRequest<'a> {
    pub document: Option<DocumentId>,
    pub source: &'a [u8],
    pub file_path: Option<&'a Path>,
    pub project_root: Option<&'a Path>,
    pub resolver: &'a dyn hikari_hss::IncludeResolver,
}

/// Outcome of trusted `.hss` template/generator evaluation for `hss.check`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HssTemplateEvalOutcome {
    Evaluated {
        compiled_lines: usize,
        diagnostics: Vec<hikari_hss_compile::CheckDiagnostic>,
        not_run_blocks: Vec<String>,
        valid: bool,
    },
    Untrusted,
}

/// Outcome of previewing `.hss` `[template]` output for one karaoke source line.
#[derive(Clone, Debug)]
pub enum HssTemplatePreviewOutcome {
    Lines(Vec<hikari_subtitle::Line>),
    Untrusted,
    Failed(String),
}

/// Host port for trusted `.hss` `[template]` and generator evaluation.
pub trait HssTemplateHost {
    /// Evaluates `.hss` generator blocks when trusted; returns `None` while slow work runs.
    fn evaluate_templates(
        &mut self,
        request: HssTemplateEvalRequest<'_>,
    ) -> Option<HssTemplateEvalOutcome>;

    /// Evaluates a batch of `.hss` files in one background job; returns `None` while slow work runs.
    fn evaluate_templates_batch(
        &mut self,
        requests: &[HssTemplateEvalRequest<'_>],
    ) -> Option<Vec<HssTemplateEvalOutcome>> {
        let mut outcomes = Vec::with_capacity(requests.len());
        for req in requests {
            let outcome = self.evaluate_templates(HssTemplateEvalRequest {
                document: req.document,
                source: req.source,
                file_path: req.file_path,
                project_root: req.project_root,
                resolver: req.resolver,
            })?;
            outcomes.push(outcome);
        }
        Some(outcomes)
    }

    /// Previews `.hss` `[template]` output for `block_id`; returns `None` while slow work runs.
    fn preview_karaoke_line(
        &mut self,
        _document: DocumentId,
        _source: &[u8],
        _file_path: Option<&Path>,
        _project_root: Option<&Path>,
        _resolver: &dyn hikari_hss::IncludeResolver,
        _block_id: Option<&hikari_hss::HssId>,
    ) -> Option<HssTemplatePreviewOutcome> {
        Some(HssTemplatePreviewOutcome::Failed(
            "No karaoke templater is loaded.".to_owned(),
        ))
    }
}

pub trait GitHost {
    /// `None` while it still runs. The host makes the call again when it is done.
    fn work(&mut self, asked: AskedGit) -> Option<Result<Value, VcsFailure>>;
}

/// Aggregate L0 host ports; any missing port causes its operations to answer `unavailable`.
#[derive(Default)]
pub struct ApiHost<'a> {
    pub documents: Option<&'a mut dyn DocumentHost>,
    pub commands: Option<&'a mut dyn CommandHost>,
    pub panels: Option<&'a mut dyn PanelHost>,
    pub settings: Option<&'a mut dyn SettingsHost>,
    pub files: Option<&'a mut dyn FileHost>,
    pub review: Option<&'a mut dyn AiReviewHost>,
    pub skills: Option<&'a dyn SkillHost>,
    pub project: Option<&'a dyn ProjectHost>,
    pub workspace: Option<&'a mut dyn WorkspaceHost>,
    pub translation: Option<&'a dyn TranslationHost>,
    pub plugins: Option<&'a mut dyn PluginHost>,
    pub vcs: Option<&'a dyn VcsPort>,
    pub git: Option<&'a mut dyn GitHost>,
    pub presence: Option<&'a mut dyn PresenceHost>,
    pub programs: Option<&'a mut dyn ProgramHost>,
    pub automation: Option<&'a mut dyn AutomationHost>,
    pub media: Option<&'a mut dyn MediaHost>,
    pub media_mux: Option<&'a mut dyn MediaMuxHost>,
    pub render: Option<&'a mut dyn RenderHost>,
    pub keyframes: Option<&'a mut dyn KeyframesHost>,
    pub effects: Option<&'a dyn EffectsHost>,
    pub typeset: Option<&'a dyn TypesetHost>,
    pub motion: Option<&'a dyn MotionHost>,
    pub fonts: Option<&'a dyn FontHost>,
    pub align: Option<&'a mut dyn AlignHost>,
    pub spelling: Option<&'a dyn SpellingHost>,
    pub grammar: Option<&'a mut dyn GrammarHost>,
    pub morph: Option<&'a dyn MorphAnalyzer>,
    pub karaoke: Option<&'a mut dyn KaraokeHost>,
    pub hss_templates: Option<&'a mut dyn HssTemplateHost>,
    pub problems: Option<&'a mut Problems>,
    pub marks: Option<&'a mut RowMarks>,
    pub regex: Option<&'a dyn RegexEngine>,
    pub delegate: Option<&'a mut dyn OperationDelegate>,
}
