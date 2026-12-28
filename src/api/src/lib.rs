#![forbid(unsafe_code)]

mod application_ops;
mod automation_ops;
mod block_ops;
pub mod clip_store;
mod document_ops;
mod effects_ops;
pub mod events;
mod file_ops;
pub mod folder;
pub mod folder_skills;
mod font_ops;
pub mod formats;
mod generated_ops;
pub mod guarded_places;
pub mod host;
mod hss_patch_ops;
mod karaoke_ops;
mod kept_files;
mod mark_ops;
pub mod marks;
pub mod media_mux_ops;
mod media_ops;
pub mod nodes;
pub mod operations;
pub mod ordered_json;
mod plugin_ops;
mod presence_ops;
mod problem_ops;
mod program_ops;
mod qc_ops;
pub mod reference;
pub mod registry;
pub mod schema;
pub mod skill_check;
mod skill_ops;
mod timing_ops;
mod translation_ops;
mod typeset_ops;
pub mod undo_groups;
mod vcs_ops;
mod visual_ops;
mod workspace_ops;
mod write_ops;

pub use clip_store::{
    ALLOWED_CLIP_EXTENSIONS, CLIP_URI_PREFIX, ClipCommit, ClipMetadata, ClipStore, ClipStoreError,
    DEFAULT_MAX_TOTAL_BYTES, MAX_SINGLE_CLIP_BYTES, generate_clip_id, is_valid_clip_id,
};
pub use events::{ApiEvent, EventBus, EventCallback};
pub use file_ops::{
    RegularReadError, check_write_place, read_regular_file_bounded, read_regular_file_prefix,
};
pub use folder::{
    AI_EXCLUDE_DEFAULTS, FolderEntries, FolderEntry, MAX_FOLDER_ENTRIES, excluded_path,
    folder_entries, glob_matches, path_inside, reserved_on_windows, weakly_canonical,
};
pub use folder_skills::{
    FolderSkills, MAX_SKILL_DEPTH, MAX_SKILL_FILES, MAX_SKILL_MD_BYTES, MAX_SKILLS, SKILL_FILE,
    SkillFolder, SkillHost, SkillOrigin, SkillReport, SkillTiers, is_skill_name,
};
pub use formats::{DocumentCopy, all_formats, built_in_formats, document_from_import};
pub use guarded_places::AppPlaces;
pub use hikari_grammar::GrammarFinding;
pub use hikari_node_effects::NODE_GRAPH_FOLDER;
pub use hikari_tools::problems::{
    Problem, ProblemEdit, ProblemField, ProblemFix, ProblemSeverity, Problems,
};
pub use hikari_vcs::{
    AskedGit, VcsCommit, VcsFailure, VcsFile, VcsPort, VcsProblem, VcsRef, VcsRefs,
};
pub use host::{
    APP_SETTINGS, AiReviewHost, AlignHost, AlignRequest, AlignResult, AlignedWord, ApiHost,
    AttachedMotionTrack, AudioInfo, AudioPeaks, AudioPeaksError, AutomationHost, BurnClipRequest,
    BurnModeChoice, BurnRendererChoice, CollectedMuxFont, CollectedMuxFonts, CommandHost,
    CommandState, DialogAnswer, DialogControlInfo, DocumentHost, EffectsHost, ExtractAudioRequest,
    FileHost, FontHost, FormatInfo, GitHost, GrammarHost, GrammarHostError, HssTemplateEvalOutcome,
    HssTemplateEvalRequest, HssTemplateHost, HssTemplatePreviewOutcome, KaraokeHost,
    KaraokeTemplaterHost, KeyframesHost, LuaRun, LuaScript, LuaStart, MacroInfo, MacroRequest,
    MacroStart, MediaHost, MediaInspectRequest, MediaMuxHost, MediaStreamInfo, MotionHost,
    MotionTrackKind, MuxJobSpec, OpenDocumentOutcome, OperationDelegate, OverlayFrame, PanelHost,
    PanelState, PixelRect, PluginCommandInfo, PluginFile, PluginHost, PluginReview, PluginRun,
    PluginState, PresenceHost, ProgramCall, ProgramFile, ProgramHost, ProjectHost, ProjectState,
    ReloadDocumentOutcome, RenderHost, SettingInfo, SettingRefusal, SettingsHost, SmallFrames,
    SpellingHost, SpellingHostError, StagedFile, StatusItemChange, StatusItemSet,
    TemplatePreviewOutcome, TranslationHost, TypesetHost, VideoFrameData, VideoFrameRequest,
    WorkspaceDocument, WorkspaceHost,
};
pub use kept_files::{Kept, KeptFiles, ProjectList};
pub use marks::{MOST_MARKS_PER_DOCUMENT, RowMark, RowMarks, ShownMark};
pub use media_ops::composite_overlay;
pub use nodes::{NodeCatalogue, NodePort, NodeType, node_catalogue};
pub use ordered_json::OrderedJson;
pub use reference::{
    FROZEN_REFERENCE_JSON, api_reference, lua_annotations, reference_markdown, typescript_types,
};
pub use registry::{
    API_VERSION, Access, Api, ApiError, ApiResult, Caller, EventSpec, GrantedFile, GrantedFolder,
    OperationSpec, PROJECT_FOLDER_HANDLE, Registry, errors, fail, fail_with,
};
pub use schema::{
    JsonParseError, MAX_JSON_DEPTH, SchemaFailure, check_schema, json_eq, parse_strict_json,
    validate,
};
pub use skill_check::{
    MAX_SKILL_DESCRIPTION, SkillCheck, SkillProblem, SkillText, check_skill, parse_skill,
};
pub use undo_groups::{UndoGroupBegin, UndoGroups};
pub use vcs_ops::{asked_git, git_failure, project_of_call};
