use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

use hikari_document::{DocumentId, DocumentSession, Selection};
use hikari_plugin_protocol::PluginRpcError;
use serde_json::{Map, Value, json};

use crate::events::{ApiEvent, EventBus, EventCallback};
use crate::host::{
    ApiHost, DialogAnswer, DialogControlInfo, PanelState, ProjectHost, ProjectState,
};
use crate::operations::dispatch_operation;
use crate::reference::FROZEN_REFERENCE_JSON;
use crate::schema::{check_schema, validate};
use crate::undo_groups::UndoGroups;

pub const API_VERSION: i64 = 1;
pub const PROJECT_FOLDER_HANDLE: &str = "project";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

pub mod errors {
    pub const UNKNOWN_OPERATION: &str = "unknown_operation";
    pub const INVALID_PARAMS: &str = "invalid_params";
    pub const NOT_FOUND: &str = "not_found";
    pub const NOT_GRANTED: &str = "not_granted";
    pub const UNAVAILABLE: &str = "unavailable";
    pub const STALE_REVISION: &str = "stale_revision";
    pub const READ_ONLY: &str = "read_only";
    pub const PROTECTED: &str = "protected";
    pub const REFUSED: &str = "refused";
    pub const BUSY: &str = "busy";
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub data: Value,
}

impl ApiError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: Value::Null,
        }
    }

    pub fn with_data(code: impl Into<String>, message: impl Into<String>, data: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data,
        }
    }

    pub fn to_rpc_error(&self) -> PluginRpcError {
        let code = match self.code.as_str() {
            errors::UNKNOWN_OPERATION => -32601,
            errors::INVALID_PARAMS => -32602,
            errors::NOT_GRANTED => -32001,
            errors::NOT_FOUND => -32004,
            errors::STALE_REVISION => -32009,
            errors::BUSY => -32010,
            _ => -32000,
        };
        PluginRpcError {
            code,
            kind: self.code.clone(),
            message: self.message.clone(),
            data: match &self.data {
                Value::Null => None,
                Value::Object(fields) if fields.is_empty() => None,
                data => Some(Box::new(data.clone())),
            },
        }
    }
}

pub type ApiResult = Result<Value, Box<ApiError>>;

#[inline]
pub fn err(code: &str, message: impl Into<String>) -> Box<ApiError> {
    Box::new(ApiError::new(code, message))
}

#[inline]
pub fn fail(code: &str, message: impl Into<String>) -> ApiResult {
    Err(Box::new(ApiError::new(code, message)))
}

#[inline]
pub(crate) fn err_with(code: &str, message: impl Into<String>, data: Value) -> Box<ApiError> {
    Box::new(ApiError::with_data(code, message, data))
}

#[inline]
pub fn fail_with(code: &str, message: impl Into<String>, data: Value) -> ApiResult {
    Err(Box::new(ApiError::with_data(code, message, data)))
}

#[derive(Clone, Debug, Default)]
pub struct Caller {
    pub id: String,
    pub label: String,
    pub all_documents: bool,
    pub attached: Vec<DocumentId>,
    pub reviewed: bool,
    pub skills: bool,
    pub project: String,
    pub script_approved: bool,
    pub programs: bool,
    pub vcs_read: bool,
    pub vcs_write: bool,
    pub hosts: bool,
    pub presence: bool,
    pub approved_package: String,
}

impl Caller {
    #[inline]
    pub fn is_plugin(&self) -> bool {
        self.id.starts_with("plugin:")
    }

    #[inline]
    pub fn plugin_id(&self) -> Option<&str> {
        self.id.strip_prefix("plugin:")
    }

    /// Whether the caller may subscribe to `event`.
    pub fn may_hear(&self, event: &str) -> bool {
        match event {
            "vcs.changed" => self.vcs_read,
            "hosts.pull_requests_changed" => self.hosts,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedFile {
    pub handle: String,
    pub name: String,
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedFolder {
    pub handle: String,
    pub name: String,
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum OpKind {
    ApiVersion,
    DocumentsList,
    DocumentsGet,
    LinesList,
    LinesGet,
    LinesFind,
    BlocksList,
    HssInspect,
    HssCheck,
    HssPatch,
    HssConvert,
    GeneratedBake,
    GeneratedRemove,
    GeneratedReroll,
    GeneratedUpdateRules,
    StylesList,
    InfoList,
    SelectionGet,
    SelectionSet,
    DocumentApply,
    GroupBegin,
    GroupEnd,
    FilesList,
    FilesRead,
    FilesWrite,
    SkillsList,
    SkillsRead,
    ProblemsList,
    ProblemsSet,
    ProblemsClear,
    ProblemsFix,
    MarksSet,
    MarksClear,
    MarksList,
    PresenceSetText,
    VcsRefs,
    VcsShow,
    /// The Git operations of AI threads.
    Git,
    PluginsList,
    PluginsManifest,
    PluginsScaffold,
    PluginsReview,
    PluginsInstall,
    PluginsRun,
    StatusItemsSet,
    FormatsList,
    ProjectInfo,
    ProjectStatus,
    ProjectListFiles,
    ProjectOpenDocument,
    DocumentResample,
    DocumentExport,
    DocumentReload,
    CommandsList,
    CommandsRun,
    PanelsList,
    PanelsOpen,
    PanelsClose,
    PanelsFocus,
    SettingsList,
    SettingsGet,
    SettingsSet,
    SettingsOpen,
    TranslationProject,
    TranslationProjectWrite,
    ProgramsRun,
    ProgramsStart,
    ProgramsSend,
    ProgramsStop,
    AutomationMacros,
    AutomationRunMacro,
    AutomationRun,
    VideoInfo,
    VideoFrameAtTime,
    VideoTimeOfFrame,
    VideoFrame,
    VideoInkBounds,
    VideoColours,
    VideoKeyframes,
    VideoFrames,
    VideoSetKeyframes,
    AudioInfo,
    AudioPeaks,
    AudioSilenceSegments,
    MediaActive,
    MediaInspect,
    MediaExtractAudio,
    MuxPlan,
    MuxCut,
    MuxRun,
    MediaBurnClip,
    ClipsList,
    ClipsRead,
    NodesCatalogue,
    NodesValidate,
    EffectsGraphs,
    EffectsGraph,
    EffectsEdit,
    EffectsPreview,
    EffectsSave,
    EffectsApply,
    TypesetPerspective,
    TypesetClip,
    TypesetDrawing,
    TypesetShift,
    TypesetHydra,
    TypesetCheck,
    TypesetApply,
    KaraokeSyllables,
    KaraokeSplit,
    KaraokeTime,
    KaraokeOnsets,
    KaraokeSnap,
    KaraokeKanji,
    KaraokeFurigana,
    KaraokeCheck,
    KaraokeTemplatePreview,
    KaraokeApplyTemplate,
    KaraokeAlign,
    FontsList,
    FontsAudit,
    FontsCheckCoverage,
    FontsSearch,
    FontsCollect,
    FontsAttach,
    TimingSnapToKeyframes,
    TimingFixOverlaps,
    TimingApplyLead,
    AlignRun,
    QcAudit,
    SpellingCheck,
    GrammarCheck,
    JapaneseTokenize,
    DocumentCompare,
    VisualSampleFrameColor,
    VisualMeasureTextBbox,
    VisualSolvePerspective,
    MotionInspect,
    MotionApplyTracking,
    NodeTraceImage,
    Delegate,
}

impl OpKind {
    fn from_name(name: &str) -> Self {
        match name {
            "api.version" => Self::ApiVersion,
            "documents.list" => Self::DocumentsList,
            "documents.get" => Self::DocumentsGet,
            "lines.list" => Self::LinesList,
            "lines.get" => Self::LinesGet,
            "lines.find" => Self::LinesFind,
            "blocks.list" => Self::BlocksList,
            "hss.inspect" => Self::HssInspect,
            "hss.check" => Self::HssCheck,
            "hss.patch" => Self::HssPatch,
            "hss.convert" => Self::HssConvert,
            "generated.bake" => Self::GeneratedBake,
            "generated.remove" => Self::GeneratedRemove,
            "generated.reroll" => Self::GeneratedReroll,
            "generated.update_rules" => Self::GeneratedUpdateRules,
            "styles.list" => Self::StylesList,
            "info.list" => Self::InfoList,
            "selection.get" => Self::SelectionGet,
            "selection.set" => Self::SelectionSet,
            "document.apply" => Self::DocumentApply,
            "document.group_begin" => Self::GroupBegin,
            "document.group_end" => Self::GroupEnd,
            "files.list" => Self::FilesList,
            "files.read" => Self::FilesRead,
            "files.write" => Self::FilesWrite,
            "skills.list" => Self::SkillsList,
            "skills.read" => Self::SkillsRead,
            "problems.list" => Self::ProblemsList,
            "problems.set" => Self::ProblemsSet,
            "problems.clear" => Self::ProblemsClear,
            "problems.fix" => Self::ProblemsFix,
            "marks.set" => Self::MarksSet,
            "marks.clear" => Self::MarksClear,
            "marks.list" => Self::MarksList,
            "presence.set_text" => Self::PresenceSetText,
            "vcs.refs" => Self::VcsRefs,
            "vcs.show" => Self::VcsShow,
            "vcs.status"
            | "vcs.diff"
            | "vcs.log"
            | "vcs.line_history"
            | "vcs.stage"
            | "vcs.unstage"
            | "vcs.discard"
            | "vcs.commit"
            | "vcs.branch_create"
            | "vcs.switch"
            | "vcs.stash_push"
            | "vcs.stash_apply"
            | "vcs.fetch"
            | "vcs.pull"
            | "vcs.push"
            | "hosts.pull_requests"
            | "hosts.pull_request"
            | "hosts.pull_request_create"
            | "vcs.repositories"
            | "vcs.stashes"
            | "vcs.remotes"
            | "vcs.branch_delete"
            | "vcs.stash_drop"
            | "vcs.init"
            | "vcs.clone"
            | "vcs.merge_resolve"
            | "hosts.instances"
            | "hosts.comment"
            | "hosts.review_submit"
            | "hosts.thread_resolve"
            | "hosts.merge"
            | "hosts.checks"
            | "hosts.checks_rerun" => Self::Git,
            "plugins.list" => Self::PluginsList,
            "plugins.manifest" => Self::PluginsManifest,
            "plugins.scaffold" => Self::PluginsScaffold,
            "plugins.review" => Self::PluginsReview,
            "plugins.install" => Self::PluginsInstall,
            "plugins.run" => Self::PluginsRun,
            "status_items.set" => Self::StatusItemsSet,
            "formats.list" => Self::FormatsList,
            "project.info" => Self::ProjectInfo,
            "project.status" => Self::ProjectStatus,
            "project.list_files" => Self::ProjectListFiles,
            "project.open_document" => Self::ProjectOpenDocument,
            "document.resample" => Self::DocumentResample,
            "document.export" => Self::DocumentExport,
            "document.reload" => Self::DocumentReload,
            "commands.list" => Self::CommandsList,
            "commands.run" => Self::CommandsRun,
            "panels.list" => Self::PanelsList,
            "panels.open" => Self::PanelsOpen,
            "panels.close" => Self::PanelsClose,
            "panels.focus" => Self::PanelsFocus,
            "settings.list" => Self::SettingsList,
            "settings.get" => Self::SettingsGet,
            "settings.set" => Self::SettingsSet,
            "settings.open" => Self::SettingsOpen,
            "translation.project" => Self::TranslationProject,
            "translation.project_write" => Self::TranslationProjectWrite,
            "programs.run" => Self::ProgramsRun,
            "programs.start" => Self::ProgramsStart,
            "programs.send" => Self::ProgramsSend,
            "programs.stop" => Self::ProgramsStop,
            "automation.macros" => Self::AutomationMacros,
            "automation.run_macro" => Self::AutomationRunMacro,
            "automation.run" => Self::AutomationRun,
            "video.info" => Self::VideoInfo,
            "video.frame_at_time" => Self::VideoFrameAtTime,
            "video.time_of_frame" => Self::VideoTimeOfFrame,
            "video.frame" => Self::VideoFrame,
            "video.ink_bounds" => Self::VideoInkBounds,
            "video.colours" => Self::VideoColours,
            "video.keyframes" => Self::VideoKeyframes,
            "video.frames" => Self::VideoFrames,
            "video.set_keyframes" => Self::VideoSetKeyframes,
            "audio.info" => Self::AudioInfo,
            "audio.peaks" => Self::AudioPeaks,
            "audio.silence_segments" => Self::AudioSilenceSegments,
            "media.active" => Self::MediaActive,
            "media.inspect" => Self::MediaInspect,
            "media.extract_audio" => Self::MediaExtractAudio,
            "mux.plan" => Self::MuxPlan,
            "mux.cut" => Self::MuxCut,
            "mux.run" => Self::MuxRun,
            "media.burn_clip" => Self::MediaBurnClip,
            "clips.list" => Self::ClipsList,
            "clips.read" => Self::ClipsRead,
            "nodes.catalogue" => Self::NodesCatalogue,
            "nodes.validate" => Self::NodesValidate,
            "effects.graphs" => Self::EffectsGraphs,
            "effects.graph" => Self::EffectsGraph,
            "effects.edit" => Self::EffectsEdit,
            "effects.preview" => Self::EffectsPreview,
            "effects.save" => Self::EffectsSave,
            "effects.apply" => Self::EffectsApply,
            "typeset.perspective" => Self::TypesetPerspective,
            "typeset.clip" => Self::TypesetClip,
            "typeset.drawing" => Self::TypesetDrawing,
            "typeset.shift" => Self::TypesetShift,
            "typeset.hydra" => Self::TypesetHydra,
            "typeset.check" => Self::TypesetCheck,
            "typeset.apply" => Self::TypesetApply,
            "karaoke.syllables" => Self::KaraokeSyllables,
            "karaoke.split" => Self::KaraokeSplit,
            "karaoke.time" => Self::KaraokeTime,
            "karaoke.onsets" => Self::KaraokeOnsets,
            "karaoke.snap" => Self::KaraokeSnap,
            "karaoke.kanji" => Self::KaraokeKanji,
            "karaoke.furigana" => Self::KaraokeFurigana,
            "karaoke.check" => Self::KaraokeCheck,
            "karaoke.template_preview" => Self::KaraokeTemplatePreview,
            "karaoke.apply_template" => Self::KaraokeApplyTemplate,
            "karaoke.align" => Self::KaraokeAlign,
            "fonts.list" => Self::FontsList,
            "fonts.audit" => Self::FontsAudit,
            "fonts.check_coverage" => Self::FontsCheckCoverage,
            "fonts.search" => Self::FontsSearch,
            "fonts.collect" => Self::FontsCollect,
            "fonts.attach" => Self::FontsAttach,
            "timing.snap_to_keyframes" => Self::TimingSnapToKeyframes,
            "timing.fix_overlaps" => Self::TimingFixOverlaps,
            "timing.apply_lead" => Self::TimingApplyLead,
            "align.run" => Self::AlignRun,
            "qc.audit" => Self::QcAudit,
            "spelling.check" => Self::SpellingCheck,
            "grammar.check" => Self::GrammarCheck,
            "japanese.tokenize" => Self::JapaneseTokenize,
            "document.compare" => Self::DocumentCompare,
            "visual.sample_frame_color" => Self::VisualSampleFrameColor,
            "visual.measure_text_bbox" => Self::VisualMeasureTextBbox,
            "visual.solve_perspective" => Self::VisualSolvePerspective,
            "motion.inspect" => Self::MotionInspect,
            "motion.apply_tracking" => Self::MotionApplyTracking,
            "node.trace_image" => Self::NodeTraceImage,
            _ => Self::Delegate,
        }
    }
}

#[derive(Clone, Debug)]
pub struct OperationSpec {
    pub name: String,
    pub access: Access,
    pub summary: String,
    pub since: i64,
    pub deprecated_in: Option<i64>,
    pub params: Value,
    pub result: Value,
    pub fast_empty_params: bool,
    pub(crate) kind: OpKind,
}

#[derive(Clone, Debug)]
pub struct EventSpec {
    pub name: String,
    pub summary: String,
    pub since: i64,
    pub data: Value,
}

/// Frozen API v1 schema registry loaded once from `reference-v1.json`.
pub struct Registry {
    defs: Map<String, Value>,
    operations: Vec<OperationSpec>,
    events: Vec<EventSpec>,
    event_index: HashMap<String, usize>,
}

#[inline]
fn find_builtin_index(name: &str) -> Option<usize> {
    match name {
        "documents.list" => Some(0),
        "documents.get" => Some(1),
        "lines.list" => Some(2),
        "lines.get" => Some(3),
        "lines.find" => Some(4),
        "styles.list" => Some(5),
        "info.list" => Some(6),
        "selection.get" => Some(7),
        "api.version" => Some(8),
        "commands.list" => Some(9),
        "panels.list" => Some(10),
        "settings.list" => Some(11),
        "settings.get" => Some(12),
        "commands.run" => Some(13),
        "panels.open" => Some(14),
        "panels.close" => Some(15),
        "panels.focus" => Some(16),
        "settings.open" => Some(17),
        "settings.set" => Some(18),
        "document.apply" => Some(19),
        "selection.set" => Some(20),
        "document.group_begin" => Some(21),
        "document.group_end" => Some(22),
        "video.info" => Some(23),
        "video.frame_at_time" => Some(24),
        "video.time_of_frame" => Some(25),
        "video.frame" => Some(26),
        "video.ink_bounds" => Some(27),
        "video.colours" => Some(28),
        "video.keyframes" => Some(29),
        "video.frames" => Some(30),
        "video.set_keyframes" => Some(31),
        "audio.info" => Some(32),
        "audio.peaks" => Some(33),
        "files.list" => Some(34),
        "files.read" => Some(35),
        "files.write" => Some(36),
        "skills.list" => Some(37),
        "skills.read" => Some(38),
        "automation.macros" => Some(39),
        "automation.run_macro" => Some(40),
        "automation.run" => Some(41),
        "translation.project" => Some(42),
        "translation.project_write" => Some(43),
        "nodes.catalogue" => Some(44),
        "nodes.validate" => Some(45),
        "effects.graphs" => Some(46),
        "effects.graph" => Some(47),
        "effects.edit" => Some(48),
        "effects.preview" => Some(49),
        "effects.save" => Some(50),
        "effects.apply" => Some(51),
        "plugins.list" => Some(52),
        "plugins.manifest" => Some(53),
        "plugins.scaffold" => Some(54),
        "plugins.review" => Some(55),
        "plugins.install" => Some(56),
        "plugins.run" => Some(57),
        "status_items.set" => Some(58),
        "formats.list" => Some(59),
        "typeset.perspective" => Some(60),
        "typeset.clip" => Some(61),
        "typeset.drawing" => Some(62),
        "typeset.shift" => Some(63),
        "typeset.hydra" => Some(64),
        "typeset.check" => Some(65),
        "typeset.apply" => Some(66),
        "project.info" => Some(67),
        "vcs.refs" => Some(68),
        "vcs.show" => Some(69),
        "presence.set_text" => Some(70),
        "karaoke.syllables" => Some(71),
        "karaoke.split" => Some(72),
        "karaoke.time" => Some(73),
        "karaoke.onsets" => Some(74),
        "karaoke.snap" => Some(75),
        "karaoke.kanji" => Some(76),
        "karaoke.furigana" => Some(77),
        "karaoke.check" => Some(78),
        "karaoke.template_preview" => Some(79),
        "karaoke.apply_template" => Some(80),
        "karaoke.align" => Some(81),
        "marks.set" => Some(82),
        "marks.clear" => Some(83),
        "marks.list" => Some(84),
        "problems.list" => Some(85),
        "problems.set" => Some(86),
        "problems.clear" => Some(87),
        "problems.fix" => Some(88),
        "programs.run" => Some(89),
        "programs.start" => Some(90),
        "programs.send" => Some(91),
        "programs.stop" => Some(92),
        "vcs.status" => Some(93),
        "vcs.diff" => Some(94),
        "vcs.log" => Some(95),
        "vcs.line_history" => Some(96),
        "vcs.stage" => Some(97),
        "vcs.unstage" => Some(98),
        "vcs.discard" => Some(99),
        "vcs.commit" => Some(100),
        "vcs.branch_create" => Some(101),
        "vcs.switch" => Some(102),
        "vcs.stash_push" => Some(103),
        "vcs.stash_apply" => Some(104),
        "vcs.fetch" => Some(105),
        "vcs.pull" => Some(106),
        "vcs.push" => Some(107),
        "hosts.pull_requests" => Some(108),
        "hosts.pull_request" => Some(109),
        "hosts.pull_request_create" => Some(110),
        "vcs.repositories" => Some(111),
        "vcs.stashes" => Some(112),
        "vcs.remotes" => Some(113),
        "vcs.branch_delete" => Some(114),
        "vcs.stash_drop" => Some(115),
        "vcs.init" => Some(116),
        "vcs.clone" => Some(117),
        "vcs.merge_resolve" => Some(118),
        "hosts.instances" => Some(119),
        "hosts.comment" => Some(120),
        "hosts.review_submit" => Some(121),
        "hosts.thread_resolve" => Some(122),
        "hosts.merge" => Some(123),
        "hosts.checks" => Some(124),
        "hosts.checks_rerun" => Some(125),
        "blocks.list" => Some(126),
        "generated.bake" => Some(127),
        "generated.remove" => Some(128),
        "generated.reroll" => Some(129),
        "generated.update_rules" => Some(130),
        "fonts.list" => Some(131),
        "fonts.audit" => Some(132),
        "fonts.check_coverage" => Some(133),
        "fonts.search" => Some(134),
        "fonts.collect" => Some(135),
        "fonts.attach" => Some(136),
        "hss.inspect" => Some(137),
        "media.active" => Some(138),
        "hss.check" => Some(139),
        "hss.patch" => Some(140),
        "media.inspect" => Some(141),
        "media.extract_audio" => Some(142),
        "mux.plan" => Some(143),
        "mux.cut" => Some(144),
        "mux.run" => Some(145),
        "media.burn_clip" => Some(146),
        "clips.list" => Some(147),
        "clips.read" => Some(148),
        "audio.silence_segments" => Some(149),
        "timing.snap_to_keyframes" => Some(150),
        "timing.fix_overlaps" => Some(151),
        "timing.apply_lead" => Some(152),
        "align.run" => Some(153),
        "qc.audit" => Some(154),
        "spelling.check" => Some(155),
        "grammar.check" => Some(156),
        "japanese.tokenize" => Some(157),
        "document.compare" => Some(158),
        "visual.sample_frame_color" => Some(159),
        "visual.measure_text_bbox" => Some(160),
        "visual.solve_perspective" => Some(161),
        "motion.inspect" => Some(162),
        "motion.apply_tracking" => Some(163),
        "node.trace_image" => Some(164),
        "project.status" => Some(165),
        "project.list_files" => Some(166),
        "project.open_document" => Some(167),
        "document.resample" => Some(168),
        "document.export" => Some(169),
        "hss.convert" => Some(170),
        "document.reload" => Some(171),
        _ => None,
    }
}

impl Registry {
    pub fn global() -> &'static Self {
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        REGISTRY.get_or_init(Self::load_v1)
    }

    fn load_v1() -> Self {
        let root: Value =
            serde_json::from_str(FROZEN_REFERENCE_JSON).expect("embedded reference-v1.json valid");
        let defs = root
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let mut operations = Vec::new();
        if let Some(ops) = root.get("operations").and_then(Value::as_array) {
            for op in ops {
                let name = op["name"].as_str().unwrap_or("").to_owned();
                let access = if op["access"].as_str() == Some("write") {
                    Access::Write
                } else {
                    Access::Read
                };
                let summary = op["summary"].as_str().unwrap_or("").to_owned();
                let since = op["since"].as_i64().unwrap_or(1);
                let deprecated_in = op.get("deprecatedIn").and_then(Value::as_i64);
                let params = op["params"].clone();
                let result = op["result"].clone();
                let fast_empty_params = accepts_empty_object(&params);
                let kind = OpKind::from_name(&name);
                operations.push(OperationSpec {
                    name,
                    access,
                    summary,
                    since,
                    deprecated_in,
                    params,
                    result,
                    fast_empty_params,
                    kind,
                });
            }
        }

        let mut events = Vec::new();
        let mut event_index = HashMap::new();
        if let Some(evs) = root.get("events").and_then(Value::as_array) {
            for ev in evs {
                let name = ev["name"].as_str().unwrap_or("").to_owned();
                let summary = ev["summary"].as_str().unwrap_or("").to_owned();
                let since = ev["since"].as_i64().unwrap_or(1);
                let data = ev["data"].clone();
                let idx = events.len();
                event_index.insert(name.clone(), idx);
                events.push(EventSpec {
                    name,
                    summary,
                    since,
                    data,
                });
            }
        }

        Self {
            defs,
            operations,
            events,
            event_index,
        }
    }

    pub fn defs(&self) -> &Map<String, Value> {
        &self.defs
    }

    pub fn operations(&self) -> &[OperationSpec] {
        &self.operations
    }

    pub fn events(&self) -> &[EventSpec] {
        &self.events
    }

    #[inline]
    pub fn find(&self, name: &str) -> Option<&OperationSpec> {
        find_builtin_index(name).and_then(|i| self.operations.get(i))
    }

    /// Fails with what is wrong with the parameters of a call.
    pub fn check_params(&self, op: &OperationSpec, params: &Value) -> Result<(), Box<ApiError>> {
        let empty = Value::Object(Map::new());
        let given = if params.is_null() { &empty } else { params };
        if op.fast_empty_params && given.as_object().is_some_and(Map::is_empty) {
            return Ok(());
        }
        let Some(failure) = validate(&op.params, given, &self.defs) else {
            return Ok(());
        };
        let place = if failure.path.is_empty() {
            "object"
        } else {
            &failure.path
        };
        Err(Box::new(ApiError::with_data(
            errors::INVALID_PARAMS,
            format!("Parameter {place}: {}.", failure.message),
            serde_json::json!({ "pointer": failure.path }),
        )))
    }

    #[inline]
    pub fn find_event(&self, name: &str) -> Option<&EventSpec> {
        self.event_index.get(name).map(|&i| &self.events[i])
    }

    pub fn check_all(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, schema) in &self.defs {
            if let Some(err) = check_schema(schema, &self.defs) {
                problems.push(format!("$defs/{name}: {err}"));
            }
        }
        for op in &self.operations {
            if let Some(err) = check_schema(&op.params, &self.defs) {
                problems.push(format!("{} params: {err}", op.name));
            }
            if let Some(err) = check_schema(&op.result, &self.defs) {
                problems.push(format!("{} result: {err}", op.name));
            }
        }
        for ev in &self.events {
            if let Some(err) = check_schema(&ev.data, &self.defs) {
                problems.push(format!("{} data: {err}", ev.name));
            }
        }
        problems
    }
}

fn accepts_empty_object(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else {
        return schema.as_bool() == Some(true);
    };
    if obj.contains_key("$ref")
        || obj.contains_key("oneOf")
        || obj.contains_key("anyOf")
        || obj.contains_key("const")
        || obj.contains_key("enum")
    {
        return false;
    }
    if let Some(ty) = obj.get("type") {
        let ok = ty.as_str() == Some("object")
            || ty
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("object")));
        if !ok {
            return false;
        }
    }
    obj.get("required")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
}

#[derive(Default)]
pub(crate) struct CallerGrants {
    pub files: Vec<GrantedFile>,
    pub file_by_path: HashMap<String, usize>,
    pub file_by_handle: HashMap<String, usize>,
    pub folders: Vec<GrantedFolder>,
    pub folder_by_path: HashMap<String, usize>,
    pub folder_by_handle: HashMap<String, usize>,
}

impl CallerGrants {
    #[inline]
    pub fn find_file(&self, handle: &str) -> Option<&GrantedFile> {
        self.file_by_handle.get(handle).map(|&i| &self.files[i])
    }

    #[inline]
    pub fn find_folder(&self, handle: &str) -> Option<&GrantedFolder> {
        self.folder_by_handle.get(handle).map(|&i| &self.folders[i])
    }
}

struct WriteGuard(Arc<AtomicBool>);

impl Drop for WriteGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

struct SeenDocument {
    revision: u64,
    selection: Selection,
}

/// What subscribers were last told, so that each change is announced once.
#[derive(Default)]
struct Seen {
    documents: Vec<DocumentId>,
    editing_target: Option<DocumentId>,
    project: Option<ProjectState>,
    sessions: HashMap<DocumentId, SeenDocument>,
}

impl SeenDocument {
    fn of(session: &DocumentSession) -> Self {
        Self {
            revision: session.revision(),
            selection: session.selection().clone(),
        }
    }
}

pub struct Api {
    registry: &'static Registry,
    grants: HashMap<String, CallerGrants>,
    next_grant: u64,
    groups: UndoGroups,
    seen: Seen,
    events: EventBus,
    writing: Arc<AtomicBool>,
    writing_caller: Option<String>,
}

impl Default for Api {
    fn default() -> Self {
        Self::new()
    }
}

impl Api {
    pub fn new() -> Self {
        Self {
            registry: Registry::global(),
            grants: HashMap::new(),
            next_grant: 1,
            groups: UndoGroups::new(),
            seen: Seen::default(),
            events: EventBus::new(),
            writing: Arc::new(AtomicBool::new(false)),
            writing_caller: None,
        }
    }

    pub fn registry() -> &'static Registry {
        Registry::global()
    }

    pub fn event_bus(&self) -> EventBus {
        self.events.clone()
    }

    /// Creates a handle sharing the write-serialization lock and event bus for re-entrant calls.
    pub fn share_write_and_events(&self) -> Self {
        Self {
            registry: self.registry,
            grants: HashMap::new(),
            next_grant: 1,
            groups: UndoGroups::new(),
            seen: Seen::default(),
            events: self.events.clone(),
            writing: Arc::clone(&self.writing),
            writing_caller: None,
        }
    }

    #[inline]
    pub fn call(
        &mut self,
        host: &mut ApiHost<'_>,
        caller: &Caller,
        operation_name: &str,
        params: &Value,
    ) -> ApiResult {
        let Some(op) = self.registry.find(operation_name) else {
            return fail_with(
                errors::UNKNOWN_OPERATION,
                format!("No operation is named \"{operation_name}\"."),
                serde_json::json!({ "operation": operation_name }),
            );
        };

        self.registry.check_params(op, params)?;

        if op.access == Access::Read {
            return dispatch_operation(self, host, caller, op.kind, operation_name, params);
        }

        if self
            .writing
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Acquire)
            .is_err()
        {
            return fail_with(
                errors::BUSY,
                "Another write is applying; try again after it.",
                json!({}),
            );
        }
        let _guard = WriteGuard(Arc::clone(&self.writing));
        self.writing_caller = Some(caller.id.clone());
        let result = dispatch_operation(self, host, caller, op.kind, operation_name, params);
        self.writing_caller = None;
        if let Some(docs) = host.documents.as_deref() {
            self.groups.wrote(&caller.id, docs);
        }
        result
    }

    pub fn has_open_group(&self, caller_id: &str) -> bool {
        self.groups.is_open(caller_id)
    }

    pub fn end_group(&mut self, caller_id: &str, host: &mut ApiHost<'_>) {
        if let Some(docs) = host.documents.as_deref_mut() {
            self.groups.end(caller_id, docs);
        }
    }

    pub fn grant_file(&mut self, caller_id: &str, path: &str, writable: bool) -> String {
        let grants = self.grants.entry(caller_id.to_owned()).or_default();
        if let Some(&idx) = grants.file_by_path.get(path) {
            let file = &mut grants.files[idx];
            file.writable = writable;
            return file.handle.clone();
        }
        let handle = format!("f{}", self.next_grant);
        self.next_grant += 1;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let idx = grants.files.len();
        grants.file_by_path.insert(path.to_owned(), idx);
        grants.file_by_handle.insert(handle.clone(), idx);
        grants.files.push(GrantedFile {
            handle: handle.clone(),
            name,
            path: path.to_owned(),
            writable,
        });
        handle
    }

    pub fn grant_folder(&mut self, caller_id: &str, path: &str, writable: bool) -> String {
        let grants = self.grants.entry(caller_id.to_owned()).or_default();
        if let Some(&idx) = grants.folder_by_path.get(path) {
            let folder = &mut grants.folders[idx];
            folder.writable = writable;
            return folder.handle.clone();
        }
        let handle = format!("d{}", self.next_grant);
        self.next_grant += 1;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let idx = grants.folders.len();
        grants.folder_by_path.insert(path.to_owned(), idx);
        grants.folder_by_handle.insert(handle.clone(), idx);
        grants.folders.push(GrantedFolder {
            handle: handle.clone(),
            name,
            path: path.to_owned(),
            writable,
        });
        handle
    }

    pub fn revoke_files(&mut self, caller_id: &str) {
        self.grants.remove(caller_id);
    }

    #[inline]
    pub fn granted_path(&self, caller_id: &str, handle: &str) -> Option<&str> {
        self.grants
            .get(caller_id)?
            .find_file(handle)
            .map(|f| f.path.as_str())
    }

    pub fn write_target(&self, caller: &Caller, params: &Value) -> Option<String> {
        if let Some(file) = params.get("file").and_then(Value::as_str) {
            return self.granted_path(&caller.id, file).map(str::to_owned);
        }
        let rel = params.get("path").and_then(Value::as_str)?;
        let folder = params
            .get("folder")
            .and_then(Value::as_str)
            .unwrap_or(PROJECT_FOLDER_HANDLE);
        let mut root: Option<&str> = None;
        if caller.reviewed && !caller.project.is_empty() && folder == PROJECT_FOLDER_HANDLE {
            root = Some(caller.project.as_str());
        }
        if let Some(grants) = self.grants.get(&caller.id)
            && let Some(found) = grants.find_folder(folder)
        {
            root = Some(found.path.as_str());
        }
        let root = root?;
        Some(lexical_join(root, rel))
    }

    pub(crate) fn caller_grants(&self, caller_id: &str) -> Option<&CallerGrants> {
        self.grants.get(caller_id)
    }

    pub(crate) fn groups_mut(&mut self) -> &mut UndoGroups {
        &mut self.groups
    }

    pub fn macro_ran(
        &mut self,
        host: &ApiHost<'_>,
        document: DocumentId,
        file: &str,
        macro_name: &str,
        outcome: &str,
        dialogs: &[DialogAnswer],
    ) {
        if !self.events.has_listener("macro.ran") {
            return;
        }
        let editing_target = host
            .documents
            .as_deref()
            .and_then(|d| d.editing_target())
            .map(|d| d.0);
        let dialogs_json: Vec<Value> = dialogs.iter().map(dialog_answer_to_json).collect();
        let event = ApiEvent::new(
            "macro.ran",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "file": file,
                "macro": macro_name,
                "outcome": outcome,
                "ok": outcome == "applied",
                "dialogs": dialogs_json,
            }),
        );
        self.events.emit(&event, editing_target);
    }

    pub fn subscribe(
        &mut self,
        caller: &Caller,
        events: impl IntoIterator<Item = String>,
        callback: EventCallback,
    ) -> u64 {
        let mut names: Vec<String> = events.into_iter().collect();
        if names.is_empty() {
            names = self
                .registry
                .events()
                .iter()
                .map(|ev| ev.name.clone())
                .filter(|name| caller.may_hear(name))
                .collect();
        } else {
            for name in &names {
                if self.registry.find_event(name).is_none() || !caller.may_hear(name) {
                    return 0;
                }
            }
        }
        let attached = caller.attached.iter().map(|d| d.0).collect();
        self.events.subscribe(
            caller.id.clone(),
            caller.all_documents,
            attached,
            names,
            callback,
        )
    }

    pub fn unsubscribe(&mut self, id: u64) {
        self.events.unsubscribe(id);
    }

    pub fn unsubscribe_caller(&mut self, caller_id: &str) {
        self.events.unsubscribe_caller(caller_id);
    }

    /// Announces every change of the open Documents, the active one, their selections and the
    /// Project since the last announcement.
    pub fn observe(&mut self, host: &mut ApiHost<'_>) {
        let Some(docs) = host.documents.as_deref() else {
            return;
        };
        let open: Vec<DocumentId> = docs.documents().into_iter().map(|d| d.id).collect();
        let target = docs.editing_target();
        let moved = open != self.seen.documents || target != self.seen.editing_target;
        self.seen.sessions.retain(|id, _| open.contains(id));
        let mut changed = Vec::new();
        for &id in &open {
            let Some(session) = docs.session(id) else {
                continue;
            };
            match self.seen.sessions.entry(id) {
                Entry::Vacant(slot) => {
                    slot.insert(SeenDocument::of(session));
                }
                Entry::Occupied(slot) => {
                    let seen = slot.get();
                    changed.push((
                        id,
                        seen.revision != session.revision(),
                        seen.selection != *session.selection(),
                    ));
                }
            }
        }
        self.seen.documents = open;
        self.seen.editing_target = target;
        if moved {
            self.documents_changed(host);
        }
        let project = host.project.and_then(ProjectHost::project);
        if project != self.seen.project {
            self.seen.project = project;
            self.project_changed(host);
        }
        for (id, content, selection) in changed {
            if content {
                self.document_changed(host, id);
            }
            if selection {
                self.selection_changed(host, id);
            }
        }
    }

    pub fn document_changed(&mut self, host: &mut ApiHost<'_>, document: DocumentId) {
        let Some(docs) = host.documents.as_deref_mut() else {
            return;
        };
        if docs.session(document).is_none() {
            return;
        }
        self.groups
            .changed(document, self.writing_caller.as_deref(), docs);
        let editing_target = docs.editing_target().map(|d| d.0);
        let Some(session) = docs.session(document) else {
            return;
        };
        self.seen
            .sessions
            .entry(document)
            .and_modify(|seen| seen.revision = session.revision())
            .or_insert_with(|| SeenDocument::of(session));
        if self.events.has_listener("document.changed") {
            let step_bytes = session.step_name(session.history_cursor()).unwrap_or(&[]);
            let step = String::from_utf8_lossy(step_bytes).into_owned();
            let event = ApiEvent::document_changed(document.0, session.revision(), step);
            self.events.emit(&event, editing_target);
        }
        if let Some(problems) = host.problems.as_deref_mut() {
            problems.refresh(document.0, session.document());
        }
    }

    pub fn problems_changed(
        &mut self,
        editing_target: Option<DocumentId>,
        document: DocumentId,
        sources: &[String],
    ) {
        if !self.events.has_listener("problems.changed") {
            return;
        }
        let event = ApiEvent::new(
            "problems.changed",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "sources": sources,
            }),
        );
        self.events.emit(&event, editing_target.map(|d| d.0));
    }

    pub fn selection_changed(&mut self, host: &ApiHost<'_>, document: DocumentId) {
        let Some(docs) = host.documents.as_deref() else {
            return;
        };
        let Some(session) = docs.session(document) else {
            return;
        };
        if let Some(seen) = self.seen.sessions.get_mut(&document) {
            seen.selection = session.selection().clone();
        }
        if !self.events.has_listener("selection.changed") {
            return;
        }
        let sel = session.selection();
        let selected: Vec<u64> = session
            .document()
            .lines()
            .filter(|l| sel.selected.contains(&l.id))
            .map(|l| l.id.0)
            .collect();
        let active = sel.active.map(|id| id.0);
        let event = ApiEvent::new(
            "selection.changed",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "revision": session.revision(),
                "active": active,
                "selected": selected,
            }),
        );
        self.events.emit(&event, docs.editing_target().map(|d| d.0));
    }

    pub fn documents_changed(&mut self, host: &ApiHost<'_>) {
        if !self.events.has_listener("documents.changed") {
            return;
        }
        let Some(docs) = host.documents.as_deref() else {
            return;
        };
        let all_ids: Vec<u64> = docs.documents().into_iter().map(|d| d.id.0).collect();
        let target = docs.editing_target().map(|d| d.0);
        let full = ApiEvent::new(
            "documents.changed",
            None,
            serde_json::json!({
                "documents": all_ids,
                "editingTarget": target,
            }),
        );
        self.events.emit_narrowed(&full, |attached| {
            let visible: Vec<u64> = all_ids
                .iter()
                .copied()
                .filter(|&id| target == Some(id) || attached.contains(&id))
                .collect();
            ApiEvent::new(
                "documents.changed",
                None,
                serde_json::json!({
                    "documents": visible,
                    "editingTarget": target,
                }),
            )
        });
    }

    pub fn command_ran(&mut self, command: &str, ok: bool) {
        self.events.command_ran(command, ok);
    }

    fn project_changed(&mut self, host: &ApiHost<'_>) {
        if !self.events.has_listener("project.changed") {
            return;
        }
        let event = ApiEvent::new(
            "project.changed",
            None,
            serde_json::json!({ "project": project_json(host) }),
        );
        self.events.emit(&event, None);
    }

    pub fn panel_changed(&mut self, host: &ApiHost<'_>, panel: &str) {
        if !self.events.has_listener("panel.changed") {
            return;
        }
        let Some(panels) = host.panels.as_deref() else {
            return;
        };
        for state in panels.panels() {
            if state.id == panel {
                let event = ApiEvent::new("panel.changed", None, panel_json(&state));
                self.events.emit(&event, None);
            }
        }
    }

    pub fn document_saved(
        &mut self,
        editing_target: Option<DocumentId>,
        document: DocumentId,
        path: &str,
        revision: u64,
    ) {
        if !self.events.has_listener("document.saved") {
            return;
        }
        let event = ApiEvent::new(
            "document.saved",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "path": path,
                "revision": revision,
            }),
        );
        self.events.emit(&event, editing_target.map(|d| d.0));
    }

    pub fn program_output(
        &mut self,
        caller_id: &str,
        process: &str,
        stream: &str,
        data: &str,
        encoding: &str,
    ) {
        if !self.events.has_listener("program.output") {
            return;
        }
        let event = ApiEvent::new(
            "program.output",
            None,
            serde_json::json!({
                "process": process,
                "stream": stream,
                "data": data,
                "encoding": encoding,
            }),
        );
        self.events.emit_for_caller(caller_id, &event);
    }

    pub fn program_exited(
        &mut self,
        caller_id: &str,
        process: &str,
        exit_code: i32,
        stopped: bool,
    ) {
        if !self.events.has_listener("program.exited") {
            return;
        }
        let event = ApiEvent::new(
            "program.exited",
            None,
            serde_json::json!({
                "process": process,
                "exitCode": exit_code,
                "stopped": stopped,
            }),
        );
        self.events.emit_for_caller(caller_id, &event);
    }
}

pub(crate) fn project_json(host: &ApiHost<'_>) -> Value {
    match host.project.and_then(ProjectHost::project) {
        Some(project) => {
            serde_json::json!({ "name": project.name, "trusted": project.trusted })
        }
        None => Value::Null,
    }
}

pub(crate) fn panel_json(panel: &PanelState) -> Value {
    serde_json::json!({
        "panel": panel.id,
        "title": panel.title,
        "open": panel.open,
        "floating": panel.floating,
        "focused": panel.focused,
    })
}

pub(crate) fn dialog_control_to_json(ctrl: &DialogControlInfo) -> Value {
    let mut obj = Map::new();
    obj.insert("name".to_owned(), Value::from(ctrl.name.as_str()));
    obj.insert("kind".to_owned(), Value::from(ctrl.kind.as_str()));
    if !ctrl.label.is_empty() {
        obj.insert("label".to_owned(), Value::from(ctrl.label.as_str()));
    }
    if !ctrl.hint.is_empty() {
        obj.insert("hint".to_owned(), Value::from(ctrl.hint.as_str()));
    }
    if ctrl.kind == "dropdown" {
        obj.insert(
            "items".to_owned(),
            Value::Array(ctrl.items.iter().map(|s| Value::from(s.as_str())).collect()),
        );
    }
    if let Some(min) = ctrl.min {
        obj.insert("min".to_owned(), serde_json::json!(min));
    }
    if let Some(max) = ctrl.max {
        obj.insert("max".to_owned(), serde_json::json!(max));
    }
    if let Some(step) = ctrl.step {
        obj.insert("step".to_owned(), serde_json::json!(step));
    }
    Value::Object(obj)
}

pub(crate) fn dialog_answer_to_json(ans: &DialogAnswer) -> Value {
    let values: Map<String, Value> = ans
        .values
        .iter()
        .filter(|(_, value)| !value.is_null())
        .map(|(name, value)| (name.clone(), value.clone()))
        .collect();
    let controls: Vec<Value> = ans.controls.iter().map(dialog_control_to_json).collect();
    serde_json::json!({
        "key": ans.key,
        "values": values,
        "button": ans.button,
        "controls": controls,
    })
}

fn is_windows_drive(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

fn lexical_join(root: &str, rel: &str) -> String {
    let rel_norm = rel.replace('\\', "/");
    let combined = if rel_norm.starts_with('/') || is_windows_drive(&rel_norm) {
        rel_norm
    } else {
        let root_norm = root.replace('\\', "/");
        if root_norm.is_empty() || root_norm.ends_with('/') {
            format!("{root_norm}{rel_norm}")
        } else {
            format!("{root_norm}/{rel_norm}")
        }
    };

    let (prefix, is_abs, tail) = if let Some(rest) = combined.strip_prefix("//") {
        ("//", true, rest)
    } else if is_windows_drive(&combined) {
        let rest = &combined[2..];
        if let Some(after_slash) = rest.strip_prefix('/') {
            (&combined[..3], true, after_slash)
        } else {
            (&combined[..2], false, rest)
        }
    } else if let Some(rest) = combined.strip_prefix('/') {
        ("/", true, rest)
    } else {
        ("", false, combined.as_str())
    };

    let mut parts: Vec<&str> = Vec::new();
    for segment in tail.split('/') {
        match segment {
            "" | "." => {}
            ".." => {
                if let Some(&last) = parts.last()
                    && last != ".."
                {
                    parts.pop();
                } else if !is_abs {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }

    let mut out = String::from(prefix);
    out.push_str(&parts.join("/"));
    if out.is_empty() {
        out.push('.');
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_operation_is_well_formed() {
        let reg = Api::registry();
        assert_eq!(reg.check_all(), Vec::<String>::new());
        assert_eq!(reg.operations().len(), 172);
        let mut names = std::collections::HashSet::new();
        for op in reg.operations() {
            assert!(names.insert(op.name.as_str()), "duplicate op {}", op.name);
            assert_eq!(
                reg.find(&op.name).map(|o| o.name.as_str()),
                Some(op.name.as_str())
            );
            assert!(!op.summary.is_empty(), "empty summary for {}", op.name);
            assert!(op.since >= 1, "bad since for {}", op.name);
        }
    }

    #[test]
    fn reads_are_marked_read() {
        let reg = Api::registry();
        for name in [
            "api.version",
            "documents.list",
            "documents.get",
            "lines.list",
            "lines.get",
            "lines.find",
            "blocks.list",
            "styles.list",
            "info.list",
            "selection.get",
            "files.list",
            "files.read",
            "skills.list",
            "skills.read",
            "problems.list",
            "marks.list",
            "plugins.list",
            "plugins.manifest",
            "project.info",
            "vcs.refs",
            "vcs.show",
            "vcs.status",
            "vcs.diff",
            "vcs.log",
            "vcs.line_history",
            "hosts.pull_requests",
            "hosts.pull_request",
            "vcs.repositories",
            "vcs.stashes",
            "vcs.remotes",
            "hosts.instances",
            "hosts.checks",
            "fonts.list",
            "fonts.audit",
            "fonts.check_coverage",
            "fonts.search",
        ] {
            let op = reg.find(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(op.access, Access::Read, "{name} should be read");
        }
    }

    #[test]
    fn a_plugin_hears_of_repositories_and_pull_requests_only_with_the_permission() {
        let mut api = Api::new();
        let mut plugin = Caller {
            id: "plugin:org.example.git".to_owned(),
            ..Caller::default()
        };
        let mut hears = |caller: &Caller, event: &str| {
            let silent = Box::new(|_: &crate::ApiEvent| {});
            api.subscribe(caller, [event.to_owned()], silent) != 0
        };
        assert!(!hears(&plugin, "vcs.changed"));
        assert!(!hears(&plugin, "hosts.pull_requests_changed"));
        plugin.vcs_read = true;
        assert!(hears(&plugin, "vcs.changed"));
        assert!(!hears(&plugin, "hosts.pull_requests_changed"));
        plugin.hosts = true;
        assert!(hears(&plugin, "hosts.pull_requests_changed"));
    }

    #[test]
    fn write_target_joins_and_normalizes_paths_cross_platform() {
        assert_eq!(lexical_join("/bob/dir", "x.txt"), "/bob/dir/x.txt");
        assert_eq!(lexical_join("/bob/dir/", "sub/../x.txt"), "/bob/dir/x.txt");
        assert_eq!(lexical_join("/bob/dir", "../../etc/passwd"), "/etc/passwd");
        assert_eq!(
            lexical_join(r"C:\Users\bob\dir", r"sub\..\x.txt"),
            "C:/Users/bob/dir/x.txt"
        );
        assert_eq!(
            lexical_join(r"\\server\share\dir", "x.txt"),
            "//server/share/dir/x.txt"
        );
        assert_eq!(lexical_join("/bob/dir", "/abs/y.txt"), "/abs/y.txt");

        let mut api = Api::new();
        let caller = Caller {
            id: "ai:t".to_owned(),
            reviewed: true,
            project: "/home/u/show".to_owned(),
            ..Caller::default()
        };
        assert_eq!(
            api.write_target(&caller, &json!({ "path": "out/ep01.srt" })),
            Some("/home/u/show/out/ep01.srt".to_owned())
        );
        let ext = api.grant_folder(&caller.id, "/tmp/external", true);
        assert_eq!(
            api.write_target(&caller, &json!({ "folder": ext, "path": "out.srt" })),
            Some("/tmp/external/out.srt".to_owned())
        );
    }
}
