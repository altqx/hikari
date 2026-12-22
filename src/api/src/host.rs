use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_seams::RowMarksStore;
use serde_json::Value;

use crate::folder_skills::SkillHost;
use crate::problems::ProblemStore;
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
    fn select(&mut self, document: DocumentId, selection: Selection) -> bool;
    fn committed(&mut self, document: DocumentId);
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandState {
    pub name: String,
    pub window: String,
    pub enabled: bool,
    pub disabled_reason: String,
    pub keys: Vec<String>,
}

pub trait CommandHost {
    fn list_commands(&self) -> Vec<String>;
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
}

/// Stages AI file writes for user review instead of touching disk immediately.
pub trait AiReviewHost {
    fn stage_file_write(&mut self, path: &str, bytes: &[u8]) -> Result<Value, String>;
    fn stage_document_edit(
        &mut self,
        document: DocumentId,
        edits: &Value,
        summary: &str,
    ) -> Result<Value, String>;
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
    pub has_project_file: bool,
}

pub trait ProjectHost {
    fn project(&self) -> Option<ProjectState>;
    fn ai_exclude(&self, project_root: &str) -> Vec<String>;
}

pub trait TranslationHost {
    fn project_folder(&self, document: DocumentId) -> Option<String>;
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
    pub tier: String,
    pub enabled: bool,
    pub running: bool,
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

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PluginRun {
    pub ok: bool,
    pub reason: Option<String>,
    pub message: String,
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
pub struct ScaffoldedPlugin {
    pub id: String,
    pub package: String,
    pub digest: String,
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
    fn set_status_item(&mut self, plugin: &str, change: &StatusItemChange) -> StatusItemSet;
    fn scaffold(&mut self, plugin: &str, files: &[PluginFile]) -> Result<ScaffoldedPlugin, String>;
    fn scaffolded_package(&self, plugin: &str) -> Option<String>;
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
}

pub trait SettingsHost {
    fn list(&self, include_private: bool) -> Vec<SettingInfo>;
    fn get(&self, key: &str, include_private: bool) -> Option<Value>;
    fn set(&mut self, key: &str, value: &Value) -> Result<(), String>;
    fn open(&mut self, setting: &str, project: bool);
    fn is_secret(&self, _key: &str) -> bool {
        false
    }
    fn has_setting(&self, key: &str) -> bool {
        self.list(true).iter().any(|s| s.key == key) || self.get(key, true).is_some()
    }
    fn setting_type(&self, key: &str) -> Option<String> {
        self.list(true)
            .into_iter()
            .find(|s| s.key == key)
            .map(|s| s.setting_type)
    }
    fn can_open_window(&self) -> bool {
        true
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VcsRef {
    pub name: String,
    pub commit: String,
    pub kind: String,
}

pub trait VcsHost {
    fn refs(&self, project_root: &str) -> Result<Vec<VcsRef>, String>;
    fn show(&self, project_root: &str, rev: &str, path: &str) -> Result<Vec<u8>, String>;
}

pub trait PresenceHost {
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
    fn run_macro(&mut self, request: MacroRequest) -> Result<LuaRun, MacroStart>;
    fn run_script(&mut self, _script: LuaScript) -> Result<LuaRun, LuaStart> {
        Err(LuaStart::NotSaved)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoFrameRequest {
    pub from: u64,
    pub to: u64,
    pub stride: u64,
    pub width: u32,
    pub height: u32,
    pub luma: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFrameData {
    pub frame: u64,
    pub bytes: Vec<u8>,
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
}

pub trait MediaHost {
    fn video_open(&self) -> bool;
    fn video_size(&self) -> (u32, u32);
    fn video_aspect(&self) -> (u32, u32) {
        let (w, h) = self.video_size();
        if w == 0 || h == 0 { (1, 1) } else { (w, h) }
    }
    fn frame_shown(&self) -> u64 {
        0
    }
    fn frame_count(&self) -> u64;
    fn frame_from_ms(&self, _ms: i64) -> Option<u64> {
        None
    }
    fn ms_from_frame(&self, _frame: u64) -> Option<i64> {
        None
    }
    fn keyframes(&self) -> Option<Vec<i64>> {
        None
    }
    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<Vec<u8>>;
    fn small_frames(&mut self, _req: VideoFrameRequest) -> Option<Vec<VideoFrameData>> {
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
}

pub trait KeyframesHost {
    fn set_keyframes(&mut self, frames: &[i64]) -> Result<(), String>;
    fn write_keyframes(&mut self, path: &str, frames: &[i64]) -> Result<(), String>;
}

pub trait EffectsHost {
    fn options(&self) -> hikari_node_effects::NodeEffectOptions<'_>;
}

pub trait TypesetHost {
    fn measure(&self) -> hikari_visual_tools::PerspectiveTextMeasure<'_>;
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

/// Extension handler for domain-specific operation groups wired by L4/domain crates
/// (video/audio media, automation/macros, karaoke, typeset, node effects).
pub trait OperationDelegate {
    fn handle(&mut self, operation: &str, caller: &Caller, params: &Value) -> Option<ApiResult>;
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
    pub translation: Option<&'a dyn TranslationHost>,
    pub plugins: Option<&'a mut dyn PluginHost>,
    pub vcs: Option<&'a dyn VcsHost>,
    pub presence: Option<&'a mut dyn PresenceHost>,
    pub programs: Option<&'a mut dyn ProgramHost>,
    pub automation: Option<&'a mut dyn AutomationHost>,
    pub media: Option<&'a mut dyn MediaHost>,
    pub render: Option<&'a mut dyn RenderHost>,
    pub keyframes: Option<&'a mut dyn KeyframesHost>,
    pub effects: Option<&'a dyn EffectsHost>,
    pub typeset: Option<&'a dyn TypesetHost>,
    pub karaoke: Option<&'a mut dyn KaraokeHost>,
    pub problems: Option<&'a mut ProblemStore>,
    pub marks: Option<&'a mut RowMarksStore>,
    pub delegate: Option<&'a mut dyn OperationDelegate>,
}
