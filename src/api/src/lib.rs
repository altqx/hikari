#![forbid(unsafe_code)]

pub mod events;
pub mod folder;
pub mod folder_skills;
pub mod formats;
pub mod host;
pub mod operations;
pub mod ordered_json;
pub mod problems;
pub mod reference;
pub mod registry;
pub mod schema;
pub mod skill_check;
pub mod undo_groups;

pub use events::{ApiEvent, EventBus, EventCallback};
pub use folder::{
    AI_EXCLUDE_DEFAULTS, FolderEntries, FolderEntry, MAX_FOLDER_ENTRIES, excluded_path,
    folder_entries, glob_matches, path_inside, reserved_on_windows, weakly_canonical,
};
pub use folder_skills::{
    FolderSkills, MAX_SKILL_DEPTH, MAX_SKILL_FILES, MAX_SKILL_MD_BYTES, MAX_SKILLS, SKILL_FILE,
    SkillFolder, SkillHost, SkillOrigin, SkillReport, SkillTiers, is_skill_name,
};
pub use formats::{all_formats, built_in_formats, document_from_import};
pub use host::{
    AiReviewHost, ApiHost, AutomationHost, CommandHost, CommandState, DialogAnswer,
    DialogControlInfo, DocumentHost, FileHost, FormatInfo, KeyframesHost, LuaRun, LuaScript,
    LuaStart, MacroInfo, MacroRequest, MacroStart, MediaHost, OperationDelegate, PanelHost,
    PanelState, PluginCommandInfo, PluginFile, PluginHost, PluginReview, PluginRun, PluginState,
    PresenceHost, ProgramCall, ProgramFile, ProgramHost, ProjectHost, ProjectState,
    ScaffoldedPlugin, SettingInfo, SettingsHost, StatusItemChange, StatusItemSet, TranslationHost,
    VcsHost, VcsRef, VideoFrameData, VideoFrameRequest, WorkspaceDocument,
};
pub use ordered_json::OrderedJson;
pub use problems::{
    ListedProblem, Problem, ProblemEdit, ProblemField, ProblemFilter, ProblemFix, ProblemSeverity,
    ProblemStore, StoredProblemRef,
};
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
