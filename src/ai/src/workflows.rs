use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{AI_EXCLUDE_DEFAULTS, excluded_path};
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value, json};

use crate::thread::WorkflowMode;

pub const WORKFLOW_SCHEMA_VERSION: u32 = 1;
pub const MAX_WORKFLOW_FILE_BYTES: u64 = 64 * 1024;
pub const MAX_WORKFLOW_SLUG_LEN: usize = 64;
pub const MAX_WORKFLOW_NAME_LEN: usize = 120;
pub const MAX_WORKFLOW_DESC_LEN: usize = 500;
pub const MAX_WORKFLOW_PROMPT_LEN: usize = 16_000;
pub const MAX_WORKFLOW_MODEL_LEN: usize = 128;
pub const MAX_WORKFLOW_SKILL_REFS: usize = 16;
pub const MAX_WORKFLOW_SKILL_REF_LEN: usize = 96;
pub const PROJECT_WORKFLOWS_REL: [&str; 2] = [".hikari", "workflows"];
pub const USER_WORKFLOWS_REL: [&str; 2] = ["presets", "ai-workflows"];

static ATOMIC_TEMP_COUNTER: AtomicU64 = AtomicU64::new(1);

#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum WorkflowScope {
    BuiltIn,
    #[default]
    User,
    Project,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WorkflowTemplate {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub workflow_mode: WorkflowMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preferred_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub skill_refs: Vec<String>,
    pub prompt_template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm_preset: Option<String>,
    #[serde(default)]
    pub built_in: bool,
    #[serde(skip)]
    pub scope: WorkflowScope,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WorkflowStoreError {
    InvalidSlug(String),
    InvalidTemplate(String),
    BuiltInProtected(String),
    ScopeUnavailable(WorkflowScope),
    NotFound(String),
    SymlinkRefused(PathBuf),
    NotRegularFile(PathBuf),
    OversizedFile { path: PathBuf, limit: u64 },
    ExcludedPath(PathBuf),
    Io(String),
    Parse(String),
}

impl std::fmt::Display for WorkflowStoreError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::InvalidSlug(s) => write!(f, "invalid workflow slug: {s}"),
            Self::InvalidTemplate(msg) => write!(f, "invalid workflow template: {msg}"),
            Self::BuiltInProtected(id) => write!(f, "built-in workflow cannot be modified: {id}"),
            Self::ScopeUnavailable(scope) => write!(f, "workflow scope unavailable: {scope:?}"),
            Self::NotFound(id) => write!(f, "workflow template not found: {id}"),
            Self::SymlinkRefused(p) => write!(f, "refused symlink path: {}", p.display()),
            Self::NotRegularFile(p) => write!(f, "refused non-regular file: {}", p.display()),
            Self::OversizedFile { path, limit } => {
                write!(f, "workflow file exceeds {limit} bytes: {}", path.display())
            }
            Self::ExcludedPath(p) => write!(f, "refused excluded path: {}", p.display()),
            Self::Io(msg) => write!(f, "workflow storage I/O error: {msg}"),
            Self::Parse(msg) => write!(f, "workflow template JSON error: {msg}"),
        }
    }
}

impl std::error::Error for WorkflowStoreError {}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct WorkflowFileEnvelope {
    #[serde(default = "default_schema_version")]
    schema_version: u32,
    id: String,
    name: String,
    #[serde(default)]
    description: String,
    #[serde(default)]
    workflow_mode: WorkflowMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preferred_model: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    skill_refs: Vec<String>,
    prompt_template: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    swarm_preset: Option<String>,
}

const fn default_schema_version() -> u32 {
    WORKFLOW_SCHEMA_VERSION
}

pub const BUILTIN_FULL_EPISODE_SWARM_ID: &str = "full-episode-honya-typeset-swarm";
pub const BUILTIN_QC_CPS_OVERLAPS_ID: &str = "qc-fix-cps-overlaps";
pub const BUILTIN_TYPESET_SIGNS_SCENE_ID: &str = "typeset-signs-active-scene";
pub const BUILTIN_AUDIT_MISSING_FONTS_ID: &str = "audit-fix-missing-fonts";
pub const BUILTIN_CUT_BURN_PREVIEW_ID: &str = "cut-burn-15s-preview-clip";

pub const BUILTIN_WORKFLOW_IDS: [&str; 5] = [
    BUILTIN_FULL_EPISODE_SWARM_ID,
    BUILTIN_QC_CPS_OVERLAPS_ID,
    BUILTIN_TYPESET_SIGNS_SCENE_ID,
    BUILTIN_AUDIT_MISSING_FONTS_ID,
    BUILTIN_CUT_BURN_PREVIEW_ID,
];

pub fn is_builtin_workflow_id(id: &str) -> bool {
    BUILTIN_WORKFLOW_IDS.contains(&id)
}

pub fn builtin_workflow_templates() -> Vec<WorkflowTemplate> {
    vec![
        WorkflowTemplate {
            id: BUILTIN_FULL_EPISODE_SWARM_ID.to_owned(),
            name: "Full episode Honya and typeset swarm".to_owned(),
            description: "Run an episode-wide Honya translation, TLC, sign typesetting, and QC swarm across scenes.".to_owned(),
            workflow_mode: WorkflowMode::Swarm,
            preferred_model: None,
            skill_refs: vec!["episode-swarm".to_owned()],
            prompt_template: "Run the full episode Honya and typesetting swarm on the active script: inspect scenes and styles, build or update the Honya bible, translate and polish dialogue, typeset signs, and run final CPS, overlap, and font QC.".to_owned(),
            swarm_preset: Some("episode-swarm".to_owned()),
            built_in: true,
            scope: WorkflowScope::BuiltIn,
        },
        WorkflowTemplate {
            id: BUILTIN_QC_CPS_OVERLAPS_ID.to_owned(),
            name: "QC and fix CPS and overlaps".to_owned(),
            description: "Audit the active script for high CPS, timing overlaps, and short flashes, then tighten and re-time offending lines.".to_owned(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: None,
            skill_refs: Vec::new(),
            prompt_template: "Run a QC audit on the active subtitle script for CPS violations, dialogue timing overlaps, and unreadable flash durations, then fix the flagged lines while preserving meaning and voice.".to_owned(),
            swarm_preset: None,
            built_in: true,
            scope: WorkflowScope::BuiltIn,
        },
        WorkflowTemplate {
            id: BUILTIN_TYPESET_SIGNS_SCENE_ID.to_owned(),
            name: "Typeset signs in active scene".to_owned(),
            description: "Inspect video frames around the current playhead and typeset visible on-screen signs to match font, colour, and placement.".to_owned(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: None,
            skill_refs: Vec::new(),
            prompt_template: "Inspect the active scene around the current video playhead, identify on-screen signs, sample matching colours and positions, and create cleanly timed ASS/HSS typeset lines for each sign.".to_owned(),
            swarm_preset: None,
            built_in: true,
            scope: WorkflowScope::BuiltIn,
        },
        WorkflowTemplate {
            id: BUILTIN_AUDIT_MISSING_FONTS_ID.to_owned(),
            name: "Audit and fix missing fonts".to_owned(),
            description: "Check every style and override font against installed and attached fonts, resolve missing glyphs, and suggest clean replacements.".to_owned(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: None,
            skill_refs: Vec::new(),
            prompt_template: "Audit all fonts referenced by styles and inline \\fn tags in the active document, flag missing fonts or missing glyphs, attach available fonts, and propose safe replacements where needed.".to_owned(),
            swarm_preset: None,
            built_in: true,
            scope: WorkflowScope::BuiltIn,
        },
        WorkflowTemplate {
            id: BUILTIN_CUT_BURN_PREVIEW_ID.to_owned(),
            name: "Cut and burn 15 s preview clip".to_owned(),
            description: "Render a 15-second hardsubbed preview clip centred on the active playhead for quick visual QC.".to_owned(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: None,
            skill_refs: Vec::new(),
            prompt_template: "Cut and burn a 15-second hardsubbed preview clip around the current video playhead with the active subtitle track rendered so I can inspect timing and typesetting visually.".to_owned(),
            swarm_preset: None,
            built_in: true,
            scope: WorkflowScope::BuiltIn,
        },
    ]
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum QuickActionPresetId {
    TranslateSelection,
    PolishWithHonya,
    FixTimingAndCps,
    TypesetSignAtPlayhead,
    InspectAndExplainTags,
    CustomInstruction,
}

impl QuickActionPresetId {
    pub const ALL: [Self; 6] = [
        Self::TranslateSelection,
        Self::PolishWithHonya,
        Self::FixTimingAndCps,
        Self::TypesetSignAtPlayhead,
        Self::InspectAndExplainTags,
        Self::CustomInstruction,
    ];

    pub const fn id(self) -> &'static str {
        match self {
            Self::TranslateSelection => "translate-selection",
            Self::PolishWithHonya => "polish-with-honya",
            Self::FixTimingAndCps => "fix-timing-cps",
            Self::TypesetSignAtPlayhead => "typeset-sign-playhead",
            Self::InspectAndExplainTags => "inspect-explain-tags",
            Self::CustomInstruction => "custom-instruction",
        }
    }

    pub fn from_id(id: &str) -> Option<Self> {
        match id {
            "translate-selection" => Some(Self::TranslateSelection),
            "polish-with-honya" => Some(Self::PolishWithHonya),
            "fix-timing-cps" => Some(Self::FixTimingAndCps),
            "typeset-sign-playhead" => Some(Self::TypesetSignAtPlayhead),
            "inspect-explain-tags" => Some(Self::InspectAndExplainTags),
            "custom-instruction" => Some(Self::CustomInstruction),
            _ => None,
        }
    }

    pub const fn icon(self) -> &'static str {
        match self {
            Self::TranslateSelection => "language",
            Self::PolishWithHonya => "dictionary",
            Self::FixTimingAndCps => "compact",
            Self::TypesetSignAtPlayhead => "frame-snapshot",
            Self::InspectAndExplainTags => "line-history",
            Self::CustomInstruction => "edit",
        }
    }

    pub const fn workflow_mode(self) -> Option<WorkflowMode> {
        match self {
            Self::TranslateSelection => Some(WorkflowMode::Edit),
            Self::PolishWithHonya => Some(WorkflowMode::Honya),
            Self::FixTimingAndCps => Some(WorkflowMode::Edit),
            Self::TypesetSignAtPlayhead => Some(WorkflowMode::Edit),
            Self::InspectAndExplainTags => Some(WorkflowMode::Ask),
            Self::CustomInstruction => None,
        }
    }

    pub const fn default_prompt(self) -> &'static str {
        match self {
            Self::TranslateSelection => {
                "Translate the selected subtitle lines naturally while preserving ASS tags, line breaks, and speaker tone."
            }
            Self::PolishWithHonya => {
                "Polish the selected subtitle lines using the project Honya glossary and character voice guidelines."
            }
            Self::FixTimingAndCps => {
                "Inspect and fix timing overlaps, keyframe snapping, and high CPS on the selected subtitle lines."
            }
            Self::TypesetSignAtPlayhead => {
                "Inspect the video frame at the current playhead and typeset the on-screen sign for the selected line."
            }
            Self::InspectAndExplainTags => {
                "Inspect and explain every ASS/HSS override tag and style interaction in the selected subtitle lines without editing them."
            }
            Self::CustomInstruction => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QuickActionDispatch {
    pub preset: QuickActionPresetId,
    pub custom_instruction: String,
    pub document_id: Option<u64>,
    pub selected_line_ids: Vec<i64>,
    pub selected_lines_preview: Vec<(i64, String)>,
    pub playhead_ms: Option<i64>,
    pub new_side_thread: bool,
}

fn is_windows_reserved_name(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    let upper = base.to_ascii_uppercase();
    matches!(
        upper.as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn validate_workflow_slug(slug: &str) -> Result<(), WorkflowStoreError> {
    if slug.is_empty()
        || slug.len() > MAX_WORKFLOW_SLUG_LEN
        || slug == "."
        || slug == ".."
        || slug.starts_with('.')
        || slug.ends_with('.')
        || slug.starts_with('-')
        || slug.ends_with('-')
        || slug.starts_with('_')
        || slug.ends_with('_')
        || !slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
    {
        return Err(WorkflowStoreError::InvalidSlug(slug.to_owned()));
    }
    if is_windows_reserved_name(slug) {
        return Err(WorkflowStoreError::InvalidSlug(slug.to_owned()));
    }
    let mut comps = Path::new(slug).components();
    if !(matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()) {
        return Err(WorkflowStoreError::InvalidSlug(slug.to_owned()));
    }
    Ok(())
}

pub fn slugify_workflow_id(name: &str) -> String {
    let mut out = String::new();
    let mut prev_dash = true;
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() {
            out.push(ch.to_ascii_lowercase());
            prev_dash = false;
        } else if !prev_dash && !out.is_empty() {
            out.push('-');
            prev_dash = true;
        }
        if out.len() >= MAX_WORKFLOW_SLUG_LEN {
            break;
        }
    }
    let trimmed = out.trim_matches(['-', '_']).to_owned();
    if trimmed.is_empty() || is_windows_reserved_name(&trimmed) {
        "custom-workflow".to_owned()
    } else {
        trimmed
    }
}

pub fn is_safe_skill_ref(skill: &str) -> bool {
    let trimmed = skill.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_WORKFLOW_SKILL_REF_LEN
        || trimmed.starts_with('/')
        || trimmed.starts_with('\\')
        || trimmed.starts_with('~')
        || trimmed.contains("..")
        || trimmed.contains(':')
        || trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || matches!(b, b'/' | b'\\'))
    {
        return false;
    }
    !contains_secret_token(trimmed)
}

pub fn contains_secret_token(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("-----begin ") && lower.contains("private key-----") {
        return true;
    }
    const PREFIXES: [&str; 12] = [
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-test-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "akia",
        "aiza",
    ];
    if PREFIXES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';')) {
        let t = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '{' | '}'));
        if t.starts_with("sk-")
            && t.len() >= 16
            && t[3..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return true;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key_l = k.to_ascii_lowercase();
            if matches!(
                key_l.as_str(),
                "api_key"
                    | "apikey"
                    | "secret"
                    | "token"
                    | "access_token"
                    | "refresh_token"
                    | "password"
                    | "bearer"
                    | "authorization"
            ) && v.len() >= 8
            {
                return true;
            }
        }
    }
    if lower.contains("bearer ") {
        for part in lower.split("bearer ").skip(1) {
            let tok = part.split_whitespace().next().unwrap_or("");
            if tok.len() >= 12 {
                return true;
            }
        }
    }
    false
}

pub fn looks_like_local_absolute_path(token: &str) -> bool {
    let t = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | ','));
    if t.starts_with("/home/")
        || t.starts_with("/Users/")
        || t.starts_with("/root/")
        || t.starts_with("/etc/")
        || t.starts_with("/var/")
        || t.starts_with("/tmp/")
        || t.starts_with("~/")
        || t.starts_with("\\\\")
        || t.starts_with("file://")
    {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

pub fn scrub_sync_text(input: &str) -> String {
    if input.contains("-----BEGIN ") && input.contains("PRIVATE KEY-----") {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    let mut first_line = true;
    for line in input.lines() {
        if !first_line {
            out.push('\n');
        }
        first_line = false;
        let mut words = Vec::new();
        let mut skip_next_bearer = false;
        for word in line.split_whitespace() {
            if skip_next_bearer {
                skip_next_bearer = false;
                continue;
            }
            if word.eq_ignore_ascii_case("bearer") {
                skip_next_bearer = true;
                continue;
            }
            if contains_secret_token(word) || looks_like_local_absolute_path(word) {
                continue;
            }
            words.push(word);
        }
        out.push_str(&words.join(" "));
    }
    out
}

/// Serializes a workflow template into the strict allowlisted JSON schema used for account sync,
/// scrubbing credentials, tokens, and local absolute paths.
pub fn to_synced_workflow_json(template: &WorkflowTemplate) -> Result<Value, WorkflowStoreError> {
    validate_workflow_slug(&template.id)?;
    let name = scrub_sync_text(template.name.trim());
    if name.is_empty() || name.len() > MAX_WORKFLOW_NAME_LEN {
        return Err(WorkflowStoreError::InvalidTemplate(
            "name must be 1..=120 characters after sanitization".to_owned(),
        ));
    }
    let prompt = scrub_sync_text(template.prompt_template.trim());
    if prompt.is_empty() || prompt.len() > MAX_WORKFLOW_PROMPT_LEN {
        return Err(WorkflowStoreError::InvalidTemplate(
            "prompt_template must be non-empty and bounded".to_owned(),
        ));
    }
    let description = scrub_sync_text(template.description.trim());
    let description = if description.len() > MAX_WORKFLOW_DESC_LEN {
        description.chars().take(MAX_WORKFLOW_DESC_LEN).collect()
    } else {
        description
    };
    let preferred_model = template
        .preferred_model
        .as_deref()
        .map(str::trim)
        .filter(|m| {
            !m.is_empty()
                && m.len() <= MAX_WORKFLOW_MODEL_LEN
                && !m.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
                && !contains_secret_token(m)
                && !looks_like_local_absolute_path(m)
        })
        .map(str::to_owned);
    let skill_refs: Vec<String> = template
        .skill_refs
        .iter()
        .map(|s| s.trim())
        .filter(|s| is_safe_skill_ref(s))
        .take(MAX_WORKFLOW_SKILL_REFS)
        .map(str::to_owned)
        .collect();
    let swarm_preset = template
        .swarm_preset
        .as_deref()
        .map(str::trim)
        .filter(|p| validate_workflow_slug(p).is_ok())
        .map(str::to_owned);

    let mut obj = JsonMap::new();
    obj.insert("schemaVersion".to_owned(), json!(WORKFLOW_SCHEMA_VERSION));
    obj.insert("id".to_owned(), json!(template.id));
    obj.insert("name".to_owned(), json!(name));
    obj.insert("description".to_owned(), json!(description));
    obj.insert(
        "workflowMode".to_owned(),
        json!(template.workflow_mode.as_str()),
    );
    if let Some(model) = preferred_model {
        obj.insert("preferredModel".to_owned(), json!(model));
    }
    if !skill_refs.is_empty() {
        obj.insert("skillRefs".to_owned(), json!(skill_refs));
    }
    obj.insert("promptTemplate".to_owned(), json!(prompt));
    if let Some(preset) = swarm_preset {
        obj.insert("swarmPreset".to_owned(), json!(preset));
    }
    Ok(Value::Object(obj))
}

fn validate_template_fields(template: &WorkflowTemplate) -> Result<(), WorkflowStoreError> {
    validate_workflow_slug(&template.id)?;
    let name = template.name.trim();
    if name.is_empty() || name.len() > MAX_WORKFLOW_NAME_LEN {
        return Err(WorkflowStoreError::InvalidTemplate(
            "name must be between 1 and 120 bytes".to_owned(),
        ));
    }
    if template.description.len() > MAX_WORKFLOW_DESC_LEN {
        return Err(WorkflowStoreError::InvalidTemplate(
            "description exceeds 500 bytes".to_owned(),
        ));
    }
    let prompt = template.prompt_template.trim();
    if prompt.is_empty() || prompt.len() > MAX_WORKFLOW_PROMPT_LEN {
        return Err(WorkflowStoreError::InvalidTemplate(
            "prompt template must be between 1 and 16000 bytes".to_owned(),
        ));
    }
    if let Some(model) = &template.preferred_model {
        let m = model.trim();
        if m.len() > MAX_WORKFLOW_MODEL_LEN
            || m.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
        {
            return Err(WorkflowStoreError::InvalidTemplate(
                "preferred model is invalid".to_owned(),
            ));
        }
    }
    if template.skill_refs.len() > MAX_WORKFLOW_SKILL_REFS {
        return Err(WorkflowStoreError::InvalidTemplate(
            "too many skill references".to_owned(),
        ));
    }
    for skill in &template.skill_refs {
        if !is_safe_skill_ref(skill) {
            return Err(WorkflowStoreError::InvalidTemplate(format!(
                "unsafe skill reference: {skill}"
            )));
        }
    }
    if let Some(preset) = &template.swarm_preset {
        let p = preset.trim();
        if !p.is_empty() {
            validate_workflow_slug(p)?;
        }
    }
    Ok(())
}

fn check_no_symlinks_under(root: &Path, rel_parts: &[&str]) -> Result<PathBuf, WorkflowStoreError> {
    if let Ok(meta) = fs::symlink_metadata(root)
        && meta.file_type().is_symlink()
    {
        return Err(WorkflowStoreError::SymlinkRefused(root.to_path_buf()));
    }
    let mut cur = root.to_path_buf();
    for part in rel_parts {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(WorkflowStoreError::SymlinkRefused(cur));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(err) => return Err(WorkflowStoreError::Io(err.to_string())),
        }
    }
    Ok(cur)
}

fn ensure_confined_dir(root: &Path, rel_parts: &[&str]) -> Result<PathBuf, WorkflowStoreError> {
    let target = check_no_symlinks_under(root, rel_parts)?;
    if !root.exists() {
        fs::create_dir_all(root).map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    }
    let mut cur = root.to_path_buf();
    for part in rel_parts {
        cur.push(part);
        match fs::symlink_metadata(&cur) {
            Ok(meta) => {
                if meta.file_type().is_symlink() {
                    return Err(WorkflowStoreError::SymlinkRefused(cur));
                }
                if !meta.file_type().is_dir() {
                    return Err(WorkflowStoreError::NotRegularFile(cur));
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                fs::create_dir(&cur).map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
            }
            Err(err) => return Err(WorkflowStoreError::Io(err.to_string())),
        }
    }
    Ok(target)
}

fn read_confined_workflow_file(
    root: &Path,
    rel_dir: &[&str],
    file_name: &str,
    scope: WorkflowScope,
) -> Result<WorkflowTemplate, WorkflowStoreError> {
    let dir = check_no_symlinks_under(root, rel_dir)?;
    let path = dir.join(file_name);
    let default_excludes: Vec<String> = AI_EXCLUDE_DEFAULTS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    let rel_path = format!("{}/{file_name}", rel_dir.join("/"));
    if excluded_path(&rel_path, false, &default_excludes)
        || excluded_path(file_name, false, &default_excludes)
    {
        return Err(WorkflowStoreError::ExcludedPath(path));
    }
    let Some(stem) = path.file_stem().and_then(|s| s.to_str()) else {
        return Err(WorkflowStoreError::InvalidSlug(file_name.to_owned()));
    };
    if path.extension().and_then(|e| e.to_str()) != Some("json") {
        return Err(WorkflowStoreError::InvalidSlug(file_name.to_owned()));
    }
    validate_workflow_slug(stem)?;

    let sym = fs::symlink_metadata(&path).map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    if sym.file_type().is_symlink() {
        return Err(WorkflowStoreError::SymlinkRefused(path));
    }
    if !sym.file_type().is_file() {
        return Err(WorkflowStoreError::NotRegularFile(path));
    }
    if sym.len() > MAX_WORKFLOW_FILE_BYTES {
        return Err(WorkflowStoreError::OversizedFile {
            path,
            limit: MAX_WORKFLOW_FILE_BYTES,
        });
    }

    let file = File::open(&path).map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    let meta = file
        .metadata()
        .map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    if !meta.file_type().is_file() {
        return Err(WorkflowStoreError::NotRegularFile(path));
    }

    let mut buf = Vec::new();
    file.take(MAX_WORKFLOW_FILE_BYTES + 1)
        .read_to_end(&mut buf)
        .map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    if (buf.len() as u64) > MAX_WORKFLOW_FILE_BYTES {
        return Err(WorkflowStoreError::OversizedFile {
            path,
            limit: MAX_WORKFLOW_FILE_BYTES,
        });
    }

    let envelope: WorkflowFileEnvelope =
        serde_json::from_slice(&buf).map_err(|e| WorkflowStoreError::Parse(e.to_string()))?;
    if envelope.schema_version != WORKFLOW_SCHEMA_VERSION {
        return Err(WorkflowStoreError::Parse(format!(
            "unsupported schema version {}",
            envelope.schema_version
        )));
    }
    let id = if envelope.id.is_empty() {
        stem.to_owned()
    } else {
        envelope.id
    };
    if id != stem {
        return Err(WorkflowStoreError::InvalidSlug(id));
    }
    let template = WorkflowTemplate {
        id,
        name: envelope.name.trim().to_owned(),
        description: envelope.description.trim().to_owned(),
        workflow_mode: envelope.workflow_mode,
        preferred_model: envelope
            .preferred_model
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty()),
        skill_refs: envelope
            .skill_refs
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect(),
        prompt_template: envelope.prompt_template.trim().to_owned(),
        swarm_preset: envelope
            .swarm_preset
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty()),
        built_in: false,
        scope,
    };
    validate_template_fields(&template)?;
    if is_builtin_workflow_id(&template.id) {
        return Err(WorkflowStoreError::BuiltInProtected(template.id));
    }
    Ok(template)
}

fn write_atomic_confined(target: &Path, payload: &[u8]) -> Result<(), WorkflowStoreError> {
    let parent = target
        .parent()
        .ok_or_else(|| WorkflowStoreError::Io("missing parent directory".to_owned()))?;
    if let Ok(meta) = fs::symlink_metadata(target) {
        if meta.file_type().is_symlink() {
            return Err(WorkflowStoreError::SymlinkRefused(target.to_path_buf()));
        }
        if !meta.file_type().is_file() {
            return Err(WorkflowStoreError::NotRegularFile(target.to_path_buf()));
        }
    }

    let pid = std::process::id();
    let seq = ATOMIC_TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
    let tmp_name = format!(".workflow-tmp-{pid}-{seq}.json");
    let tmp_path = parent.join(tmp_name);

    let mut file = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&tmp_path)
        .map_err(|e| WorkflowStoreError::Io(e.to_string()))?;

    let write_res = file
        .write_all(payload)
        .and_then(|()| file.flush())
        .and_then(|()| file.sync_all());
    drop(file);

    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        return Err(WorkflowStoreError::Io(err.to_string()));
    }

    if let Err(err) = fs::rename(&tmp_path, target) {
        #[cfg(windows)]
        {
            let _ = fs::remove_file(target);
            if let Err(err2) = fs::rename(&tmp_path, target) {
                let _ = fs::remove_file(&tmp_path);
                return Err(WorkflowStoreError::Io(err2.to_string()));
            }
            return Ok(());
        }
        #[cfg(not(windows))]
        {
            let _ = fs::remove_file(&tmp_path);
            return Err(WorkflowStoreError::Io(err.to_string()));
        }
    }
    Ok(())
}

/// Manages built-in, user-scoped (`<user_root>/presets/ai-workflows/`), and project-scoped
/// (`<project_root>/.hikari/workflows/`) AI workflow templates with strict confinement and atomic I/O.
#[derive(Debug, Clone, Default)]
pub struct WorkflowTemplateStore {
    user_root: Option<PathBuf>,
    project_root: Option<PathBuf>,
    cached: Vec<WorkflowTemplate>,
}

impl WorkflowTemplateStore {
    pub fn new(user_root: Option<PathBuf>, project_root: Option<PathBuf>) -> Self {
        let mut store = Self {
            user_root,
            project_root,
            cached: Vec::new(),
        };
        store.reload();
        store
    }

    pub fn set_roots(&mut self, user_root: Option<PathBuf>, project_root: Option<PathBuf>) {
        self.user_root = user_root;
        self.project_root = project_root;
        self.reload();
    }

    pub fn set_project_root(&mut self, project_root: Option<PathBuf>) {
        if self.project_root != project_root {
            self.project_root = project_root;
            self.reload();
        }
    }

    pub fn user_workflows_dir(&self) -> Option<PathBuf> {
        self.user_root
            .as_ref()
            .map(|r| r.join(USER_WORKFLOWS_REL[0]).join(USER_WORKFLOWS_REL[1]))
    }

    pub fn project_workflows_dir(&self) -> Option<PathBuf> {
        self.project_root.as_ref().map(|r| {
            r.join(PROJECT_WORKFLOWS_REL[0])
                .join(PROJECT_WORKFLOWS_REL[1])
        })
    }

    pub fn templates(&self) -> &[WorkflowTemplate] {
        &self.cached
    }

    pub fn get(&self, id: &str) -> Option<&WorkflowTemplate> {
        self.cached.iter().find(|t| t.id == id)
    }

    pub fn reload(&mut self) {
        let mut by_id: BTreeMap<String, WorkflowTemplate> = BTreeMap::new();
        let builtins = builtin_workflow_templates();
        if let Some(root) = &self.user_root {
            for tpl in load_scope_dir(root, &USER_WORKFLOWS_REL, WorkflowScope::User) {
                by_id.insert(tpl.id.clone(), tpl);
            }
        }
        if let Some(root) = &self.project_root {
            for tpl in load_scope_dir(root, &PROJECT_WORKFLOWS_REL, WorkflowScope::Project) {
                by_id.insert(tpl.id.clone(), tpl);
            }
        }
        let mut ordered = Vec::with_capacity(builtins.len() + by_id.len());
        ordered.extend(builtins);
        ordered.extend(by_id.into_values());
        self.cached = ordered;
    }

    pub fn save(
        &mut self,
        scope: WorkflowScope,
        mut template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        if scope == WorkflowScope::BuiltIn || template.built_in {
            return Err(WorkflowStoreError::BuiltInProtected(template.id));
        }
        validate_template_fields(&template)?;
        if is_builtin_workflow_id(&template.id) {
            return Err(WorkflowStoreError::BuiltInProtected(template.id));
        }

        template.built_in = false;
        template.scope = scope;
        template.name = template.name.trim().to_owned();
        template.description = template.description.trim().to_owned();
        template.prompt_template = template.prompt_template.trim().to_owned();
        template.preferred_model = template
            .preferred_model
            .map(|m| m.trim().to_owned())
            .filter(|m| !m.is_empty());
        template.swarm_preset = template
            .swarm_preset
            .map(|p| p.trim().to_owned())
            .filter(|p| !p.is_empty());
        template.skill_refs = template
            .skill_refs
            .into_iter()
            .map(|s| s.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();

        let (root, rel): (&Path, &[&str]) = match scope {
            WorkflowScope::User => (
                self.user_root
                    .as_deref()
                    .ok_or(WorkflowStoreError::ScopeUnavailable(scope))?,
                &USER_WORKFLOWS_REL,
            ),
            WorkflowScope::Project => (
                self.project_root
                    .as_deref()
                    .ok_or(WorkflowStoreError::ScopeUnavailable(scope))?,
                &PROJECT_WORKFLOWS_REL,
            ),
            WorkflowScope::BuiltIn => {
                return Err(WorkflowStoreError::BuiltInProtected(template.id));
            }
        };

        let dir = ensure_confined_dir(root, rel)?;
        let target = dir.join(format!("{}.json", template.id));
        let payload_value = to_synced_workflow_json(&template)?;
        let bytes = serde_json::to_vec_pretty(&payload_value)
            .map_err(|e| WorkflowStoreError::Parse(e.to_string()))?;
        if (bytes.len() as u64) > MAX_WORKFLOW_FILE_BYTES {
            return Err(WorkflowStoreError::OversizedFile {
                path: target,
                limit: MAX_WORKFLOW_FILE_BYTES,
            });
        }
        write_atomic_confined(&target, &bytes)?;
        self.reload();
        Ok(template)
    }

    pub fn duplicate(
        &mut self,
        source_id: &str,
        target_scope: WorkflowScope,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        let source = self
            .get(source_id)
            .cloned()
            .ok_or_else(|| WorkflowStoreError::NotFound(source_id.to_owned()))?;
        let base_slug = slugify_workflow_id(&format!("{}-copy", source.id));
        let mut candidate = base_slug.clone();
        let mut suffix = 2u32;
        while self.get(&candidate).is_some() || is_builtin_workflow_id(&candidate) {
            let tail = format!("-{suffix}");
            let max_prefix = MAX_WORKFLOW_SLUG_LEN.saturating_sub(tail.len());
            let prefix = base_slug
                .get(..max_prefix.min(base_slug.len()))
                .unwrap_or(&base_slug)
                .trim_end_matches(['-', '_']);
            candidate = format!("{prefix}{tail}");
            suffix = suffix.saturating_add(1);
        }
        let mut copy = source;
        copy.id = candidate;
        copy.name = format!("{} (copy)", copy.name)
            .chars()
            .take(MAX_WORKFLOW_NAME_LEN)
            .collect();
        copy.built_in = false;
        copy.scope = target_scope;
        self.save(target_scope, copy)
    }

    pub fn delete(&mut self, scope: WorkflowScope, id: &str) -> Result<(), WorkflowStoreError> {
        if scope == WorkflowScope::BuiltIn || is_builtin_workflow_id(id) {
            return Err(WorkflowStoreError::BuiltInProtected(id.to_owned()));
        }
        validate_workflow_slug(id)?;
        let (root, rel): (&Path, &[&str]) = match scope {
            WorkflowScope::User => (
                self.user_root
                    .as_deref()
                    .ok_or(WorkflowStoreError::ScopeUnavailable(scope))?,
                &USER_WORKFLOWS_REL,
            ),
            WorkflowScope::Project => (
                self.project_root
                    .as_deref()
                    .ok_or(WorkflowStoreError::ScopeUnavailable(scope))?,
                &PROJECT_WORKFLOWS_REL,
            ),
            WorkflowScope::BuiltIn => {
                return Err(WorkflowStoreError::BuiltInProtected(id.to_owned()));
            }
        };
        let dir = check_no_symlinks_under(root, rel)?;
        let target = dir.join(format!("{id}.json"));
        let meta = match fs::symlink_metadata(&target) {
            Ok(m) => m,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return Err(WorkflowStoreError::NotFound(id.to_owned()));
            }
            Err(err) => return Err(WorkflowStoreError::Io(err.to_string())),
        };
        if meta.file_type().is_symlink() {
            return Err(WorkflowStoreError::SymlinkRefused(target));
        }
        if !meta.file_type().is_file() {
            return Err(WorkflowStoreError::NotRegularFile(target));
        }
        fs::remove_file(&target).map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
        self.reload();
        Ok(())
    }
}

fn load_scope_dir(root: &Path, rel: &[&str], scope: WorkflowScope) -> Vec<WorkflowTemplate> {
    let Ok(dir) = check_no_symlinks_under(root, rel) else {
        return Vec::new();
    };
    let Ok(dir_meta) = fs::symlink_metadata(&dir) else {
        return Vec::new();
    };
    if dir_meta.file_type().is_symlink() || !dir_meta.file_type().is_dir() {
        return Vec::new();
    }
    let Ok(entries) = fs::read_dir(&dir) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let Some(name) = entry.file_name().to_str().map(str::to_owned) else {
            continue;
        };
        if !name.ends_with(".json") || name.starts_with('.') {
            continue;
        }
        if let Ok(tpl) = read_confined_workflow_file(root, rel, &name, scope) {
            out.push(tpl);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hikari-workflows-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn workflow_store_atomic_crud_duplicate_and_builtin_protection() {
        let user = temp_root("crud-user");
        let project = temp_root("crud-proj");
        let mut store = WorkflowTemplateStore::new(Some(user.clone()), Some(project.clone()));

        assert_eq!(store.templates().len(), 5);
        assert!(store.get(BUILTIN_FULL_EPISODE_SWARM_ID).unwrap().built_in);
        assert_eq!(
            store
                .get(BUILTIN_FULL_EPISODE_SWARM_ID)
                .unwrap()
                .swarm_preset
                .as_deref(),
            Some("episode-swarm")
        );

        assert!(matches!(
            store.delete(WorkflowScope::BuiltIn, BUILTIN_QC_CPS_OVERLAPS_ID),
            Err(WorkflowStoreError::BuiltInProtected(_))
        ));
        assert!(matches!(
            store.delete(WorkflowScope::User, BUILTIN_QC_CPS_OVERLAPS_ID),
            Err(WorkflowStoreError::BuiltInProtected(_))
        ));

        let custom = WorkflowTemplate {
            id: "sign-qc-pass".to_owned(),
            name: "Sign QC pass".to_owned(),
            description: "Check signs and fonts".to_owned(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: Some("openai\tgpt-4.1".to_owned()),
            skill_refs: vec!["episode-swarm".to_owned()],
            prompt_template: "Audit all signs in the script.".to_owned(),
            swarm_preset: None,
            built_in: false,
            scope: WorkflowScope::Project,
        };
        let saved = store.save(WorkflowScope::Project, custom.clone()).unwrap();
        assert_eq!(saved.id, "sign-qc-pass");
        assert!(
            project
                .join(".hikari/workflows/sign-qc-pass.json")
                .is_file()
        );

        let mut edited = saved;
        edited.name = "Sign QC pass v2".to_owned();
        store.save(WorkflowScope::Project, edited).unwrap();
        assert_eq!(store.get("sign-qc-pass").unwrap().name, "Sign QC pass v2");

        let dup = store
            .duplicate(BUILTIN_FULL_EPISODE_SWARM_ID, WorkflowScope::User)
            .unwrap();
        assert!(!dup.built_in);
        assert_eq!(dup.scope, WorkflowScope::User);
        assert_eq!(dup.swarm_preset.as_deref(), Some("episode-swarm"));
        assert!(
            user.join("presets/ai-workflows")
                .join(format!("{}.json", dup.id))
                .is_file()
        );

        let reloaded = WorkflowTemplateStore::new(Some(user.clone()), Some(project.clone()));
        assert_eq!(reloaded.templates().len(), 7);
        assert_eq!(
            reloaded.get("sign-qc-pass").unwrap().name,
            "Sign QC pass v2"
        );

        store
            .delete(WorkflowScope::Project, "sign-qc-pass")
            .unwrap();
        assert!(store.get("sign-qc-pass").is_none());
        assert!(!project.join(".hikari/workflows/sign-qc-pass.json").exists());

        let _ = fs::remove_dir_all(&user);
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn workflow_store_refuses_traversal_reserved_names_oversized_and_symlinks() {
        let user = temp_root("sec-user");
        let project = temp_root("sec-proj");
        let mut store = WorkflowTemplateStore::new(Some(user.clone()), Some(project.clone()));

        for bad_slug in [
            "",
            ".",
            "..",
            "../escape",
            "a/b",
            "a\\b",
            ".env",
            "CON",
            "nul",
            "UpperCase",
            "-leading",
            "trailing-",
            &"a".repeat(MAX_WORKFLOW_SLUG_LEN + 1),
        ] {
            assert!(
                validate_workflow_slug(bad_slug).is_err(),
                "expected invalid slug: {bad_slug}"
            );
            assert!(store.delete(WorkflowScope::Project, bad_slug).is_err());
        }

        let wf_dir = project.join(".hikari/workflows");
        fs::create_dir_all(&wf_dir).unwrap();
        let huge = vec![b' '; (MAX_WORKFLOW_FILE_BYTES as usize) + 64];
        fs::write(wf_dir.join("oversized.json"), huge).unwrap();
        fs::write(wf_dir.join(".env"), b"API_KEY=secret").unwrap();

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = temp_root("sec-outside");
            let secret_json = outside.join("secret.json");
            fs::write(
                &secret_json,
                r#"{"schemaVersion":1,"id":"linked","name":"Linked","promptTemplate":"hi"}"#,
            )
            .unwrap();
            symlink(&secret_json, wf_dir.join("linked.json")).unwrap();

            store.reload();
            assert!(store.get("linked").is_none());
            assert!(store.get("oversized").is_none());
            assert!(matches!(
                store.delete(WorkflowScope::Project, "linked"),
                Err(WorkflowStoreError::SymlinkRefused(_))
            ));

            let sym_root = temp_root("sec-symdir");
            let real_dir = outside.join("real-workflows");
            fs::create_dir_all(&real_dir).unwrap();
            fs::create_dir_all(sym_root.join(".hikari")).unwrap();
            symlink(&real_dir, sym_root.join(".hikari/workflows")).unwrap();
            let mut sym_store = WorkflowTemplateStore::new(None, Some(sym_root.clone()));
            let tpl = WorkflowTemplate {
                id: "blocked".to_owned(),
                name: "Blocked".to_owned(),
                description: String::new(),
                workflow_mode: WorkflowMode::Edit,
                preferred_model: None,
                skill_refs: Vec::new(),
                prompt_template: "Test".to_owned(),
                swarm_preset: None,
                built_in: false,
                scope: WorkflowScope::Project,
            };
            assert!(matches!(
                sym_store.save(WorkflowScope::Project, tpl),
                Err(WorkflowStoreError::SymlinkRefused(_))
            ));

            let _ = fs::remove_dir_all(&outside);
            let _ = fs::remove_dir_all(&sym_root);
        }

        let _ = fs::remove_dir_all(&user);
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn workflow_sync_serialization_scrubs_secrets_and_local_paths() {
        let tpl = WorkflowTemplate {
            id: "clean-me".to_owned(),
            name: "Honya pass sk-ant-secret1234567890".to_owned(),
            description: "Uses /home/alice/secret/file.ass and ghp_1234567890abcdef".to_owned(),
            workflow_mode: WorkflowMode::Honya,
            preferred_model: Some("sk-proj-leakedkey123456789".to_owned()),
            skill_refs: vec![
                "episode-swarm".to_owned(),
                "/home/alice/skills/local.md".to_owned(),
                "../traversal".to_owned(),
                "C:\\Users\\alice\\skill".to_owned(),
            ],
            prompt_template: "Translate dialogue Bearer eyJhbGciOiJIUzI1NiJ9.payload.sig api_key=supersecretvalue123 /Users/bob/private.ass cleanly.".to_owned(),
            swarm_preset: Some("episode-swarm".to_owned()),
            built_in: false,
            scope: WorkflowScope::User,
        };

        let val = to_synced_workflow_json(&tpl).unwrap();
        let text = serde_json::to_string(&val).unwrap();
        assert!(!text.contains("sk-ant-"));
        assert!(!text.contains("sk-proj-"));
        assert!(!text.contains("ghp_"));
        assert!(!text.contains("supersecretvalue123"));
        assert!(!text.contains("eyJhbGciOiJIUzI1NiJ9"));
        assert!(!text.contains("/home/alice"));
        assert!(!text.contains("/Users/bob"));
        assert!(!text.contains("C:\\Users"));
        assert!(val.get("preferredModel").is_none());
        assert_eq!(val["skillRefs"], json!(["episode-swarm"]));
        assert!(val.get("builtIn").is_none());
        assert!(val.get("scope").is_none());
    }
}
