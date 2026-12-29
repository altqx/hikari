use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::{Read as _, Write as _};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_api::{AI_EXCLUDE_DEFAULTS, excluded_path};
use hikari_settings::owned_file::replace_file;
use serde::{Deserialize, Serialize};
use serde_json::{Map as JsonMap, Value, json};
use sha2::{Digest as _, Sha256};

use crate::thread::WorkflowMode;

pub const WORKFLOW_SCHEMA_VERSION: u32 = 1;
pub const MAX_WORKFLOW_FILE_BYTES: u64 = 64 * 1024;
pub const MAX_WORKFLOW_TEMPLATES: usize = 128;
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
    AlreadyExists(String),
    LimitReached(usize),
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
            Self::AlreadyExists(id) => write!(f, "workflow template already exists: {id}"),
            Self::LimitReached(cap) => {
                write!(f, "workflow template limit reached ({cap})")
            }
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

pub fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_owned()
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
        || slug.starts_with(['.', '-', '_'])
        || slug.ends_with(['.', '-', '_'])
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
    let trimmed = out.trim_matches(['-', '_']);
    let usable = !trimmed.is_empty() && !is_windows_reserved_name(trimmed);
    if usable && slug_represents_name(name) && !is_builtin_workflow_id(trimmed) {
        return trimmed.to_owned();
    }
    let digest = Sha256::digest(name.as_bytes());
    let tail = format!(
        "-{:02x}{:02x}{:02x}{:02x}",
        digest[0], digest[1], digest[2], digest[3]
    );
    slug_with_tail(if usable { trimmed } else { "custom-workflow" }, &tail)
}

fn slug_represents_name(name: &str) -> bool {
    name.len() <= MAX_WORKFLOW_SLUG_LEN
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c.is_whitespace() || matches!(c, '-' | '_'))
}

fn slug_with_tail(base: &str, tail: &str) -> String {
    let max_prefix = MAX_WORKFLOW_SLUG_LEN.saturating_sub(tail.len());
    let prefix = truncate_utf8_bytes(base, max_prefix);
    format!("{}{tail}", prefix.trim_end_matches(['-', '_']))
}

pub fn is_safe_skill_ref(skill: &str) -> bool {
    let trimmed = skill.trim();
    if trimmed.is_empty()
        || trimmed.len() > MAX_WORKFLOW_SKILL_REF_LEN
        || trimmed.starts_with(['/', '\\', '~'])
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

fn strip_wrappers(token: &str) -> &str {
    token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';'
        )
    })
}

fn is_secret_key_name(key: &str) -> bool {
    let k = strip_wrappers(key).to_ascii_lowercase();
    matches!(
        k.as_str(),
        "api_key"
            | "apikey"
            | "key"
            | "secret"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "auth_token"
            | "client_secret"
            | "private_key"
            | "password"
            | "passwd"
            | "pwd"
            | "bearer"
            | "authorization"
            | "sig"
            | "signature"
            | "credential"
            | "credentials"
    ) || k.ends_with("_api_key")
        || k.ends_with("_apikey")
        || k.ends_with("_token")
        || k.ends_with("_secret")
        || k.ends_with("_password")
        || k.ends_with("_passwd")
        || k.ends_with("_private_key")
}

fn has_url_secret(token: &str) -> bool {
    let t = strip_wrappers(token);
    if let Some(idx) = t.find("://") {
        let rest = &t[idx + 3..];
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.contains('@') {
            return true;
        }
    }
    if let Some((_, query)) = t.split_once('?') {
        let query = query.split('#').next().unwrap_or(query);
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && is_secret_key_name(k)
                && !v.is_empty()
            {
                return true;
            }
        }
    }
    false
}

fn has_pem_or_pgp_private_key(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("-----begin ") && lower.contains("private key")
}

fn contains_cloud_key_id(text: &str) -> bool {
    let has_key = |prefix: &str, min_len: usize, in_key: fn(u8) -> bool| {
        text.match_indices(prefix).any(|(at, _)| {
            text.as_bytes()[at + prefix.len()..]
                .iter()
                .take_while(|b| in_key(**b))
                .count()
                >= min_len
        })
    };
    let in_aws_key = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
    let in_google_key = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    has_key("AKIA", 16, in_aws_key)
        || has_key("ASIA", 16, in_aws_key)
        || has_key("AIza", 15, in_google_key)
}

pub fn contains_secret_token(text: &str) -> bool {
    if has_pem_or_pgp_private_key(text) || contains_cloud_key_id(text) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    const PREFIXES: [&str; 15] = [
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-test-",
        "sk-or-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "glpat-",
        "npm_",
    ];
    if PREFIXES.iter().any(|p| {
        lower.match_indices(*p).any(|(at, _)| {
            !p.starts_with("sk-") || !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric())
        })
    }) {
        return true;
    }
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        let t = strip_wrappers(raw);
        if t.is_empty() {
            continue;
        }
        if has_url_secret(t) {
            return true;
        }
        let tl = t.to_ascii_lowercase();
        if tl.starts_with("sk-")
            && t.len() >= 15
            && t[3..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return true;
        }
        if tl.starts_with("eyj") && t.matches('.').count() == 2 && t.len() >= 24 {
            return true;
        }
        if let Some((k, v)) = t.split_once('=') {
            let v_clean = strip_wrappers(v);
            if is_secret_key_name(k) && v_clean.len() >= 4 {
                return true;
            }
            if !v_clean.is_empty()
                && (has_url_secret(v_clean)
                    || (v_clean.to_ascii_lowercase().starts_with("sk-") && v_clean.len() >= 15))
            {
                return true;
            }
        }
    }
    for scheme in ["bearer ", "basic "] {
        if lower.contains(scheme) {
            for part in lower.split(scheme).skip(1) {
                let tok = strip_wrappers(part.split_whitespace().next().unwrap_or(""));
                if tok.len() >= 8 {
                    return true;
                }
            }
        }
    }
    false
}

fn raw_path_looks_local(t: &str) -> bool {
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("/home/")
        || lower.starts_with("/users/")
        || lower.starts_with("/root/")
        || lower.starts_with("/etc/")
        || lower.starts_with("/var/")
        || lower.starts_with("/tmp/")
        || lower.starts_with("/opt/")
        || lower.starts_with("/mnt/")
        || lower.starts_with("/volumes/")
        || lower.starts_with("/private/")
        || t.starts_with("~/")
        || t.starts_with("\\\\")
        || lower.starts_with("file://")
    {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

pub fn looks_like_local_absolute_path(token: &str) -> bool {
    let t = strip_wrappers(token);
    if raw_path_looks_local(t) {
        return true;
    }
    if let Some((_, rhs)) = t.split_once('=') {
        let rhs_clean = strip_wrappers(rhs);
        if raw_path_looks_local(rhs_clean) {
            return true;
        }
    }
    false
}

fn looks_like_auth_credential(token: &str, is_bearer: bool) -> bool {
    let t = strip_wrappers(token);
    if t.len() < 8 {
        return false;
    }
    if contains_secret_token(token) {
        return true;
    }
    if !t.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_' | b'.' | b':')
    }) {
        return false;
    }
    let has_digit = t.bytes().any(|b| b.is_ascii_digit());
    let has_cred_symbol = t
        .bytes()
        .any(|b| matches!(b, b'+' | b'/' | b'=' | b'_' | b':'));
    let has_lower = t.bytes().any(|b| b.is_ascii_lowercase());
    let has_inner_upper = t.as_bytes()[1..].iter().any(u8::is_ascii_uppercase);
    has_digit || has_cred_symbol || (has_lower && has_inner_upper) || (is_bearer && t.len() >= 16)
}

fn split_words_with_gaps(line: &str) -> (Vec<(&str, &str)>, &str) {
    let mut words = Vec::new();
    let mut rest = line;
    loop {
        let tail = rest.trim_start();
        let gap = &rest[..rest.len() - tail.len()];
        if tail.is_empty() {
            return (words, gap);
        }
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        words.push((gap, &tail[..end]));
        rest = &tail[end..];
    }
}

pub fn scrub_sync_text(input: &str) -> String {
    if has_pem_or_pgp_private_key(input) {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    let mut first_line = true;
    for line in input.lines() {
        if !first_line {
            out.push('\n');
        }
        first_line = false;
        let (tokens, trailing) = split_words_with_gaps(line);
        let indent = tokens.first().map_or("", |(gap, _)| *gap);
        let mut first_word = true;
        let mut i = 0usize;
        while i < tokens.len() {
            let (gap, word) = tokens[i];
            let clean = strip_wrappers(word);
            let clean_lower = clean.to_ascii_lowercase();
            if clean_lower == "authorization:"
                && i + 1 < tokens.len()
                && matches!(
                    strip_wrappers(tokens[i + 1].1)
                        .to_ascii_lowercase()
                        .as_str(),
                    "bearer" | "basic"
                )
            {
                i += 3;
                continue;
            }
            if matches!(clean_lower.as_str(), "bearer" | "basic")
                && i + 1 < tokens.len()
                && looks_like_auth_credential(tokens[i + 1].1, clean_lower == "bearer")
            {
                i += 2;
                continue;
            }
            if contains_secret_token(word) || looks_like_local_absolute_path(word) {
                i += 1;
                continue;
            }
            out.push_str(if first_word { indent } else { gap });
            out.push_str(word);
            first_word = false;
            i += 1;
        }
        out.push_str(trailing);
    }
    out
}

/// Serializes a workflow template into the strict allowlisted JSON schema used for account sync,
/// scrubbing credentials, tokens, and local absolute paths.
pub fn to_synced_workflow_json(template: &WorkflowTemplate) -> Result<Value, WorkflowStoreError> {
    let persisted = sanitize_template_for_persistence(template)?;
    let mut obj = JsonMap::new();
    obj.insert("schemaVersion".to_owned(), json!(WORKFLOW_SCHEMA_VERSION));
    obj.insert("id".to_owned(), json!(persisted.id));
    obj.insert("name".to_owned(), json!(persisted.name));
    obj.insert("description".to_owned(), json!(persisted.description));
    obj.insert(
        "workflowMode".to_owned(),
        json!(persisted.workflow_mode.as_str()),
    );
    if let Some(model) = persisted.preferred_model {
        obj.insert("preferredModel".to_owned(), json!(model));
    }
    if !persisted.skill_refs.is_empty() {
        obj.insert("skillRefs".to_owned(), json!(persisted.skill_refs));
    }
    obj.insert(
        "promptTemplate".to_owned(),
        json!(persisted.prompt_template),
    );
    if let Some(preset) = persisted.swarm_preset {
        obj.insert("swarmPreset".to_owned(), json!(preset));
    }
    Ok(Value::Object(obj))
}

fn sanitize_template_for_persistence(
    template: &WorkflowTemplate,
) -> Result<WorkflowTemplate, WorkflowStoreError> {
    validate_workflow_slug(&template.id)?;
    let name = truncate_utf8_bytes(
        scrub_sync_text(template.name.trim()).trim(),
        MAX_WORKFLOW_NAME_LEN,
    );
    if name.is_empty() {
        return Err(WorkflowStoreError::InvalidTemplate(
            "name must be 1..=120 bytes after sanitization".to_owned(),
        ));
    }
    let prompt_template = truncate_utf8_bytes(
        scrub_sync_text(template.prompt_template.trim()).trim(),
        MAX_WORKFLOW_PROMPT_LEN,
    );
    if prompt_template.is_empty() {
        return Err(WorkflowStoreError::InvalidTemplate(
            "prompt_template must be non-empty and bounded".to_owned(),
        ));
    }
    let description = truncate_utf8_bytes(
        scrub_sync_text(template.description.trim()).trim(),
        MAX_WORKFLOW_DESC_LEN,
    );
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
    Ok(WorkflowTemplate {
        id: template.id.clone(),
        name,
        description,
        workflow_mode: template.workflow_mode,
        preferred_model,
        skill_refs,
        prompt_template,
        swarm_preset,
        built_in: false,
        scope: template.scope,
    })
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

fn open_regular_nofollow(path: &Path) -> Result<File, WorkflowStoreError> {
    let sym = fs::symlink_metadata(path).map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    if sym.file_type().is_symlink() {
        return Err(WorkflowStoreError::SymlinkRefused(path.to_path_buf()));
    }
    if !sym.file_type().is_file() {
        return Err(WorkflowStoreError::NotRegularFile(path.to_path_buf()));
    }
    if sym.len() > MAX_WORKFLOW_FILE_BYTES {
        return Err(WorkflowStoreError::OversizedFile {
            path: path.to_path_buf(),
            limit: MAX_WORKFLOW_FILE_BYTES,
        });
    }

    let mut opts = OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        #[cfg(all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64",
                target_arch = "s390x"
            )
        ))]
        const NOFOLLOW_NONBLOCK: i32 = 0x20000 | 0x800;
        #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
        const NOFOLLOW_NONBLOCK: i32 = 0x8000 | 0x800;
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        const NOFOLLOW_NONBLOCK: i32 = 0x0100 | 0x0004;
        #[cfg(not(any(
            all(
                target_os = "linux",
                any(
                    target_arch = "x86_64",
                    target_arch = "x86",
                    target_arch = "riscv64",
                    target_arch = "s390x",
                    target_arch = "aarch64",
                    target_arch = "arm"
                )
            ),
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd"
        )))]
        const NOFOLLOW_NONBLOCK: i32 = 0;

        if NOFOLLOW_NONBLOCK != 0 {
            opts.custom_flags(NOFOLLOW_NONBLOCK);
        }
    }

    let file = opts
        .open(path)
        .map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    let meta = file
        .metadata()
        .map_err(|e| WorkflowStoreError::Io(e.to_string()))?;
    if !meta.file_type().is_file() {
        return Err(WorkflowStoreError::NotRegularFile(path.to_path_buf()));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if (meta.dev(), meta.ino()) != (sym.dev(), sym.ino()) {
            return Err(WorkflowStoreError::SymlinkRefused(path.to_path_buf()));
        }
    }
    Ok(file)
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

    let file = open_regular_nofollow(&path)?;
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

    replace_file(&tmp_path, target).map_err(|err| {
        let _ = fs::remove_file(&tmp_path);
        WorkflowStoreError::Io(err.to_string())
    })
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

    fn scope_root_and_rel(
        &self,
        scope: WorkflowScope,
    ) -> Result<(&Path, &'static [&'static str]), WorkflowStoreError> {
        match scope {
            WorkflowScope::User => Ok((
                self.user_root
                    .as_deref()
                    .ok_or(WorkflowStoreError::ScopeUnavailable(scope))?,
                &USER_WORKFLOWS_REL,
            )),
            WorkflowScope::Project => Ok((
                self.project_root
                    .as_deref()
                    .ok_or(WorkflowStoreError::ScopeUnavailable(scope))?,
                &PROJECT_WORKFLOWS_REL,
            )),
            WorkflowScope::BuiltIn => {
                Err(WorkflowStoreError::BuiltInProtected("built-in".to_owned()))
            }
        }
    }

    pub fn create(
        &mut self,
        scope: WorkflowScope,
        template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        if scope == WorkflowScope::BuiltIn || template.built_in {
            return Err(WorkflowStoreError::BuiltInProtected(template.id));
        }
        validate_workflow_slug(&template.id)?;
        if is_builtin_workflow_id(&template.id) {
            return Err(WorkflowStoreError::BuiltInProtected(template.id));
        }
        let (root, rel) = self.scope_root_and_rel(scope)?;
        let dir = check_no_symlinks_under(root, rel)?;
        let target = dir.join(format!("{}.json", template.id));
        if fs::symlink_metadata(&target).is_ok() {
            return Err(WorkflowStoreError::AlreadyExists(template.id));
        }
        self.save(scope, template)
    }

    pub fn save(
        &mut self,
        scope: WorkflowScope,
        mut template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        if scope == WorkflowScope::BuiltIn || template.built_in {
            return Err(WorkflowStoreError::BuiltInProtected(template.id));
        }
        validate_workflow_slug(&template.id)?;
        if is_builtin_workflow_id(&template.id) {
            return Err(WorkflowStoreError::BuiltInProtected(template.id));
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
        if let Some(preset) = &template.swarm_preset {
            let p = preset.trim();
            if !p.is_empty() {
                validate_workflow_slug(p)?;
            }
        }
        template.built_in = false;
        template.scope = scope;

        let persisted = sanitize_template_for_persistence(&template)?;
        validate_template_fields(&persisted)?;
        let (root, rel) = self.scope_root_and_rel(scope)?;
        let dir = ensure_confined_dir(root, rel)?;
        let target = dir.join(format!("{}.json", persisted.id));
        let is_new = fs::symlink_metadata(&target).is_err();
        if is_new {
            let existing_in_scope = load_scope_dir(root, rel, scope).len();
            if existing_in_scope >= MAX_WORKFLOW_TEMPLATES {
                return Err(WorkflowStoreError::LimitReached(MAX_WORKFLOW_TEMPLATES));
            }
        }
        let payload_value = to_synced_workflow_json(&persisted)?;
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
        Ok(persisted)
    }

    pub fn update(
        &mut self,
        old_scope: WorkflowScope,
        old_id: &str,
        new_scope: WorkflowScope,
        template: WorkflowTemplate,
    ) -> Result<WorkflowTemplate, WorkflowStoreError> {
        if old_scope == WorkflowScope::BuiltIn
            || new_scope == WorkflowScope::BuiltIn
            || is_builtin_workflow_id(old_id)
            || is_builtin_workflow_id(&template.id)
        {
            return Err(WorkflowStoreError::BuiltInProtected(old_id.to_owned()));
        }
        validate_workflow_slug(old_id)?;
        let moved = old_scope != new_scope || old_id != template.id;
        let saved = if moved {
            self.create(new_scope, template)?
        } else {
            self.save(new_scope, template)?
        };
        if moved {
            let _ = self.delete(old_scope, old_id);
        }
        Ok(saved)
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
            candidate = slug_with_tail(&base_slug, &format!("-{suffix}"));
            suffix = suffix.saturating_add(1);
        }
        let mut copy = source;
        copy.id = candidate;
        copy.name = truncate_utf8_bytes(&format!("{} (copy)", copy.name), MAX_WORKFLOW_NAME_LEN);
        copy.built_in = false;
        copy.scope = target_scope;
        self.save(target_scope, copy)
    }

    pub fn delete(&mut self, scope: WorkflowScope, id: &str) -> Result<(), WorkflowStoreError> {
        if scope == WorkflowScope::BuiltIn || is_builtin_workflow_id(id) {
            return Err(WorkflowStoreError::BuiltInProtected(id.to_owned()));
        }
        validate_workflow_slug(id)?;
        let (root, rel) = self.scope_root_and_rel(scope)?;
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
    let mut names: Vec<String> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().map(str::to_owned))
        .filter(|name| name.ends_with(".json") && !name.starts_with('.'))
        .collect();
    names.sort();

    let mut out = Vec::new();
    for name in names {
        if out.len() >= MAX_WORKFLOW_TEMPLATES {
            break;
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
            name: "Sign QC pass sk-ant-secret1234567890".to_owned(),
            description: "Check signs and fonts".to_owned(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: Some("openai\tgpt-4.1".to_owned()),
            skill_refs: vec!["episode-swarm".to_owned()],
            prompt_template: "Audit all signs in the script.".to_owned(),
            swarm_preset: None,
            built_in: false,
            scope: WorkflowScope::Project,
        };
        let saved = store
            .create(WorkflowScope::Project, custom.clone())
            .unwrap();
        assert_eq!(saved.id, "sign-qc-pass");
        assert!(
            !saved.name.contains("sk-ant-"),
            "save/create must return persisted scrubbed template"
        );
        assert!(
            project
                .join(".hikari/workflows/sign-qc-pass.json")
                .is_file()
        );

        assert!(matches!(
            store.create(WorkflowScope::Project, custom.clone()),
            Err(WorkflowStoreError::AlreadyExists(_))
        ));

        let mut edited = saved;
        edited.name = "Sign QC pass v2".to_owned();
        store
            .update(
                WorkflowScope::Project,
                "sign-qc-pass",
                WorkflowScope::User,
                edited,
            )
            .unwrap();
        assert!(!project.join(".hikari/workflows/sign-qc-pass.json").exists());
        assert!(
            user.join("presets/ai-workflows/sign-qc-pass.json")
                .is_file()
        );
        assert_eq!(
            store.get("sign-qc-pass").unwrap().scope,
            WorkflowScope::User
        );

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

        let cjk_tpl = WorkflowTemplate {
            id: "cjk-name".to_owned(),
            name: "翻訳テスト".repeat(8),
            description: "字幕チェック".repeat(40),
            workflow_mode: WorkflowMode::Honya,
            preferred_model: None,
            skill_refs: Vec::new(),
            prompt_template: "翻訳を確認してください。".to_owned(),
            swarm_preset: None,
            built_in: false,
            scope: WorkflowScope::User,
        };
        let cjk_saved = store.create(WorkflowScope::User, cjk_tpl).unwrap();
        assert!(cjk_saved.name.len() <= MAX_WORKFLOW_NAME_LEN);
        let cjk_dup = store.duplicate("cjk-name", WorkflowScope::User).unwrap();
        assert!(cjk_dup.name.len() <= MAX_WORKFLOW_NAME_LEN);

        for name in [
            "翻訳チェック",
            "看板",
            "翻訳 v2",
            "看板 v2",
            "v2",
            "Con",
            "Audit fix missing fonts",
            "C++ pass",
            "C# pass",
            &format!("{} a", "x".repeat(80)),
            &format!("{} b", "x".repeat(80)),
        ] {
            let mut named = custom.clone();
            named.id = slugify_workflow_id(name);
            named.name = name.to_owned();
            store.create(WorkflowScope::Project, named).unwrap();
        }

        store.delete(WorkflowScope::User, "sign-qc-pass").unwrap();
        assert!(store.get("sign-qc-pass").is_none());

        let _ = fs::remove_dir_all(&user);
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn workflow_store_refuses_traversal_reserved_names_oversized_symlinks_fifos_and_cap() {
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

            let fifo_path = wf_dir.join("fifo-trap.json");
            let _ = std::process::Command::new("mkfifo")
                .arg(&fifo_path)
                .status();

            store.reload();
            assert!(store.get("linked").is_none());
            assert!(store.get("fifo-trap").is_none());
            assert!(store.get("oversized").is_none());
            assert!(matches!(
                store.delete(WorkflowScope::Project, "linked"),
                Err(WorkflowStoreError::SymlinkRefused(_))
            ));
            if fifo_path.exists() {
                assert!(matches!(
                    open_regular_nofollow(&fifo_path),
                    Err(WorkflowStoreError::NotRegularFile(_))
                ));
            }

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

        let cap_root = temp_root("sec-cap");
        let cap_dir = cap_root.join(".hikari/workflows");
        fs::create_dir_all(&cap_dir).unwrap();
        for i in 0..(MAX_WORKFLOW_TEMPLATES + 5) {
            let slug = format!("wf-{i:03}");
            let body = json!({
                "schemaVersion": 1,
                "id": slug,
                "name": format!("Flow {i}"),
                "promptTemplate": "Run QC"
            });
            fs::write(
                cap_dir.join(format!("wf-{i:03}.json")),
                serde_json::to_vec(&body).unwrap(),
            )
            .unwrap();
        }
        let mut cap_store = WorkflowTemplateStore::new(None, Some(cap_root.clone()));
        assert_eq!(cap_store.templates().len(), 5 + MAX_WORKFLOW_TEMPLATES);
        let extra = WorkflowTemplate {
            id: "overflow-flow".to_owned(),
            name: "Overflow".to_owned(),
            description: String::new(),
            workflow_mode: WorkflowMode::Edit,
            preferred_model: None,
            skill_refs: Vec::new(),
            prompt_template: "Run QC".to_owned(),
            swarm_preset: None,
            built_in: false,
            scope: WorkflowScope::Project,
        };
        assert!(matches!(
            cap_store.create(WorkflowScope::Project, extra),
            Err(WorkflowStoreError::LimitReached(MAX_WORKFLOW_TEMPLATES))
        ));

        let _ = fs::remove_dir_all(&cap_root);
        let _ = fs::remove_dir_all(&user);
        let _ = fs::remove_dir_all(&project);
    }

    #[test]
    fn workflow_sync_serialization_scrubs_secrets_urls_headers_and_local_paths() {
        let tpl = WorkflowTemplate {
            id: "clean-me".to_owned(),
            name: "Honya pass SK-ANT-SECRET1234567890".to_owned(),
            description: concat!(
                "Check `/home/alice/secret/file.ass` path=/Users/bob/ep1.ass ",
                "`C:\\Users\\alice\\ep.ass` /opt/tools/a /mnt/disk/b /Volumes/SSD/c /private/var/d ",
                "\\\\fileserver\\share\\sub.ass and GHP_1234567890abcdef"
            )
            .to_owned(),
            workflow_mode: WorkflowMode::Honya,
            preferred_model: Some("sk-proj-leakedkey123456789".to_owned()),
            skill_refs: vec![
                "episode-swarm".to_owned(),
                "/home/alice/skills/local.md".to_owned(),
                "../traversal".to_owned(),
                "C:\\Users\\alice\\skill".to_owned(),
            ],
            prompt_template: concat!(
                "Translate dialogue https://alice:s3cr3t@api.example.com/v1 ",
                "https://api.example.com/run?api_key=urlsecret1&token=urltok2&key=urlk3 ",
                "OPENAI_API_KEY=envsecret123 MY_TOKEN=envtok456 PASSWORD=mypw1234 ",
                "Authorization: Basic dXNlcjpwYXNz \"Bearer quotebearer12345\" ",
                "'Bearer singlequote6789' AIzaSyDummyKeyValue12345 cleanly."
            )
            .to_owned(),
            swarm_preset: Some("episode-swarm".to_owned()),
            built_in: false,
            scope: WorkflowScope::User,
        };

        let val = to_synced_workflow_json(&tpl).unwrap();
        let text = serde_json::to_string(&val).unwrap();
        for leaked in [
            "SK-ANT-",
            "sk-proj-",
            "GHP_",
            "s3cr3t",
            "urlsecret1",
            "urltok2",
            "urlk3",
            "envsecret123",
            "envtok456",
            "mypw1234",
            "dXNlcjpwYXNz",
            "quotebearer12345",
            "singlequote6789",
            "AIzaSy",
            "/home/alice",
            "/Users/bob",
            "C:\\Users",
            "/opt/tools",
            "/mnt/disk",
            "/Volumes/SSD",
            "/private/var",
            "fileserver",
        ] {
            assert!(
                !text.contains(leaked),
                "secret or path leaked ({leaked}) in {text}"
            );
        }
        assert!(val.get("preferredModel").is_none());
        assert_eq!(val["skillRefs"], json!(["episode-swarm"]));
        assert!(val.get("builtIn").is_none());
        assert!(val.get("scope").is_none());
        assert!(text.contains("Translate dialogue"));
        assert!(text.contains("cleanly."));

        let pem_scrubbed = scrub_sync_text(
            "-----begin rsa private key-----\nABCDEF\n-----end rsa private key-----",
        );
        assert!(pem_scrubbed.is_empty());

        for kept in [
            "Follow East Asian line breaking for the Slovakian dub by Aizawa",
            "ASIA, SLOVAKIAN and Caucasian accents",
            "A risk-or-reward scene, mode=ask-or-answer",
            "Steps:\n  - check  signs\n\t- check fonts  \n\nDone",
        ] {
            assert_eq!(scrub_sync_text(kept), kept);
        }
        assert_eq!(
            scrub_sync_text("  AKIAIOSFODNN7EXAMPLE - a\n  - b key=ASIAIOSFODNN7EXAMPLE  c"),
            "  - a\n  - b  c"
        );

        assert_eq!(scrub_sync_text("Basic QC"), "Basic QC");
        assert_eq!(
            scrub_sync_text("Run basic checks on the dialogue"),
            "Run basic checks on the dialogue"
        );
        assert_eq!(
            scrub_sync_text("Basic formatting and Basic Settings"),
            "Basic formatting and Basic Settings"
        );
        let auth_scrubbed = scrub_sync_text(
            "Keep Basic QC; drop Authorization: Basic dXNlcjpwYXNz Basic dXNlcjpwYXNz Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig",
        );
        assert!(auth_scrubbed.contains("Keep Basic QC;"));
        assert!(!auth_scrubbed.contains("dXNlcjpwYXNz"));
        assert!(!auth_scrubbed.contains("eyJhbGci"));
    }
}
