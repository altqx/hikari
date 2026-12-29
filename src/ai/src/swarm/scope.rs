use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

use hikari_api::{AI_EXCLUDE_DEFAULTS, excluded_path, path_inside};
use hikari_document::{DocumentId, LineId};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::policy::{AgentMode, agent_mode_rank, asks_permission, string_at};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum LineField {
    Text,
    Translation,
    Style,
    Start,
    End,
    Tags,
    Layer,
    Actor,
    Effect,
    Comment,
    Margins,
    Unconfirmed,
}

impl LineField {
    const fn bit(self) -> u16 {
        match self {
            Self::Text => 1 << 0,
            Self::Translation => 1 << 1,
            Self::Style => 1 << 2,
            Self::Start => 1 << 3,
            Self::End => 1 << 4,
            Self::Tags => 1 << 5,
            Self::Layer => 1 << 6,
            Self::Actor => 1 << 7,
            Self::Effect => 1 << 8,
            Self::Comment => 1 << 9,
            Self::Margins => 1 << 10,
            Self::Unconfirmed => 1 << 11,
        }
    }

    pub const ALL: [Self; 12] = [
        Self::Text,
        Self::Translation,
        Self::Style,
        Self::Start,
        Self::End,
        Self::Tags,
        Self::Layer,
        Self::Actor,
        Self::Effect,
        Self::Comment,
        Self::Margins,
        Self::Unconfirmed,
    ];

    pub fn from_api_key(key: &str) -> Option<Self> {
        match key {
            "text" => Some(Self::Text),
            "translation" => Some(Self::Translation),
            "style" => Some(Self::Style),
            "start" => Some(Self::Start),
            "end" => Some(Self::End),
            "tags" => Some(Self::Tags),
            "layer" => Some(Self::Layer),
            "actor" => Some(Self::Actor),
            "effect" => Some(Self::Effect),
            "comment" => Some(Self::Comment),
            "marginL" | "marginR" | "marginV" => Some(Self::Margins),
            "unconfirmed" => Some(Self::Unconfirmed),
            _ => None,
        }
    }
}

/// Bitset of subtitle `Line` fields leased by a [`LineFieldScope`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub struct LineFieldMask(u16);

impl LineFieldMask {
    pub const EMPTY: Self = Self(0);
    pub const TEXT: Self = Self(LineField::Text.bit());
    pub const TRANSLATION: Self = Self(LineField::Translation.bit());
    pub const STYLE: Self = Self(LineField::Style.bit());
    pub const START: Self = Self(LineField::Start.bit());
    pub const END: Self = Self(LineField::End.bit());
    pub const TAGS: Self = Self(LineField::Tags.bit());
    pub const LAYER: Self = Self(LineField::Layer.bit());
    pub const ACTOR: Self = Self(LineField::Actor.bit());
    pub const EFFECT: Self = Self(LineField::Effect.bit());
    pub const COMMENT: Self = Self(LineField::Comment.bit());
    pub const MARGINS: Self = Self(LineField::Margins.bit());
    pub const UNCONFIRMED: Self = Self(LineField::Unconfirmed.bit());
    pub const ALL: Self = Self((1 << 12) - 1);

    pub const fn from_field(field: LineField) -> Self {
        Self(field.bit())
    }

    pub fn from_fields(fields: impl IntoIterator<Item = LineField>) -> Self {
        let mut bits = 0u16;
        for field in fields {
            bits |= field.bit();
        }
        Self(bits)
    }

    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }

    pub const fn contains(self, field: LineField) -> bool {
        (self.0 & field.bit()) != 0
    }

    pub const fn contains_all(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    pub const fn intersects(self, other: Self) -> bool {
        (self.0 & other.0) != 0
    }

    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    pub fn to_fields(self) -> Vec<LineField> {
        LineField::ALL
            .into_iter()
            .filter(|&field| self.contains(field))
            .collect()
    }
}

impl Serialize for LineFieldMask {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.to_fields().serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for LineFieldMask {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let fields = Vec::<LineField>::deserialize(deserializer)?;
        Ok(Self::from_fields(fields))
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LineFieldScope {
    pub document: u64,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub lines: BTreeSet<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub line_range: Option<(u64, u64)>,
    pub fields: LineFieldMask,
}

impl LineFieldScope {
    pub fn document_id(&self) -> DocumentId {
        DocumentId(self.document)
    }

    pub fn covers_line(&self, line: LineId) -> bool {
        if self.lines.is_empty() && self.line_range.is_none() {
            return true;
        }
        if self.lines.contains(&line.0) {
            return true;
        }
        self.line_range
            .is_some_and(|(start, end)| line.0 >= start && line.0 <= end)
    }

    pub fn covers_field(&self, field: LineField) -> bool {
        self.fields.contains(field)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignBlockScope {
    pub document: u64,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub blocks: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub allowed_styles: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_range: Option<(i64, i64)>,
    #[serde(default = "default_true")]
    pub may_insert: bool,
    #[serde(default = "default_true")]
    pub may_edit_own_lines: bool,
}

fn default_true() -> bool {
    true
}

impl SignBlockScope {
    pub fn document_id(&self) -> DocumentId {
        DocumentId(self.document)
    }

    pub fn allows_block(&self, block_id: &str) -> bool {
        self.blocks.is_empty() || self.blocks.contains(block_id)
    }

    pub fn allows_style(&self, style: &str) -> bool {
        self.allowed_styles.is_empty()
            || self
                .allowed_styles
                .iter()
                .any(|s| s.eq_ignore_ascii_case(style))
    }

    pub fn allows_time(&self, start_ms: i64, end_ms: i64) -> bool {
        match self.time_range {
            None => true,
            Some((lo, hi)) => start_ms >= lo && end_ms <= hi,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HonyaFilesScope {
    pub project_dir: String,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub allowed_paths: BTreeSet<String>,
}

const DEFAULT_HONYA_FILES: &[&str] = &["PROJECT.md", "GLOSSARY.md", "CHARACTERS.md", "STYLE.md"];

impl HonyaFilesScope {
    /// Confines `relative_path` inside `project_dir`, rejecting symlink escapes (including dangling symlinks), traversal, and `ai.exclude` matches.
    pub fn validate_write_path(
        &self,
        relative_path: &str,
        extra_exclude_globs: &[String],
    ) -> Result<PathBuf, ScopeViolation> {
        if relative_path.is_empty() {
            return Err(ScopeViolation::new(
                "invalid_path",
                "HonyaFilesScope requires a non-empty relative path.",
            ));
        }
        let normalized = normalize_rel_path(relative_path);
        let root = std::fs::canonicalize(Path::new(&self.project_dir)).map_err(|_| {
            ScopeViolation::new(
                "path_confined",
                "HonyaFilesScope project_dir does not exist.",
            )
        })?;
        let real = path_inside(&root, &normalized)
            .map_err(|why| ScopeViolation::new("path_confined", why))?;

        let mut globs: Vec<String> = AI_EXCLUDE_DEFAULTS
            .iter()
            .map(|g| (*g).to_owned())
            .collect();
        globs.extend(extra_exclude_globs.iter().cloned());

        let mut cursor = root.clone();
        for segment in normalized.split('/') {
            cursor.push(segment);
            match std::fs::symlink_metadata(&cursor) {
                Ok(meta) if meta.file_type().is_symlink() => {
                    let resolved = std::fs::canonicalize(&cursor).map_err(|_| {
                        ScopeViolation::new(
                            "symlink_escape",
                            format!("\"{relative_path}\" traverses a dangling symlink."),
                        )
                    })?;
                    if !resolved.starts_with(&root) {
                        return Err(ScopeViolation::new(
                            "symlink_escape",
                            format!("\"{relative_path}\" resolves outside project_dir."),
                        ));
                    }
                    if let Ok(rel_resolved) = resolved.strip_prefix(&root) {
                        let rel_str = rel_resolved.to_string_lossy().replace('\\', "/");
                        if excluded_path(&rel_str, resolved.is_dir(), &globs) {
                            return Err(ScopeViolation::new(
                                "excluded",
                                format!("\"{relative_path}\" resolves to an ai.exclude path."),
                            ));
                        }
                    }
                    cursor = resolved;
                }
                Ok(_) => {}
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => {
                    return Err(ScopeViolation::new(
                        "path_confined",
                        format!("\"{relative_path}\" cannot be inspected."),
                    ));
                }
            }
        }

        if excluded_path(&normalized, false, &globs) {
            return Err(ScopeViolation::new(
                "excluded",
                format!("\"{relative_path}\" matches ai.exclude."),
            ));
        }
        if let Ok(rel_real) = real.strip_prefix(&root) {
            let real_rel_str = rel_real.to_string_lossy().replace('\\', "/");
            if excluded_path(&real_rel_str, false, &globs) {
                return Err(ScopeViolation::new(
                    "excluded",
                    format!("\"{relative_path}\" resolves to an ai.exclude path."),
                ));
            }
        }

        let allowed = if self.allowed_paths.is_empty() {
            DEFAULT_HONYA_FILES
                .iter()
                .any(|f| f.eq_ignore_ascii_case(&normalized))
        } else {
            self.allowed_paths
                .iter()
                .any(|p| normalize_rel_path(p).eq_ignore_ascii_case(&normalized))
        };
        if !allowed {
            return Err(ScopeViolation::new(
                "outside_honya_scope",
                format!("\"{relative_path}\" is outside this worker's HonyaFilesScope."),
            ));
        }
        Ok(cursor)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MuxOutputScope {
    pub output_paths: BTreeSet<String>,
}

impl MuxOutputScope {
    pub fn allows_output(&self, output: &str) -> bool {
        let target = normalize_rel_path(output);
        self.output_paths
            .iter()
            .any(|p| normalize_rel_path(p).eq_ignore_ascii_case(&target))
    }
}

/// Typed write-ownership lease held by one `$swarm` worker.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum SwarmScope {
    LineField(LineFieldScope),
    SignBlock(SignBlockScope),
    HonyaFiles(HonyaFilesScope),
    ReadOnly,
    MuxOutput(MuxOutputScope),
}

impl SwarmScope {
    pub fn label(&self) -> String {
        match self {
            Self::ReadOnly => "read-only".to_owned(),
            Self::LineField(s) => {
                let mut out = format!("doc {} ", s.document);
                if let Some((a, b)) = s.line_range {
                    let _ = write!(out, "L{a}..{b}");
                } else if !s.lines.is_empty() {
                    let shown: Vec<String> =
                        s.lines.iter().take(4).map(|id| id.to_string()).collect();
                    let suffix = if s.lines.len() > 4 { ",..." } else { "" };
                    let _ = write!(out, "L[{}{suffix}]", shown.join(","));
                } else {
                    out.push_str("all lines");
                }
                let fields: Vec<&str> = s
                    .fields
                    .to_fields()
                    .into_iter()
                    .map(field_short_name)
                    .collect();
                let _ = write!(out, " ({})", fields.join(","));
                out
            }
            Self::SignBlock(s) => {
                let mut parts = vec![format!("doc {}", s.document)];
                if !s.blocks.is_empty() {
                    parts.push(format!(
                        "blocks:{}",
                        s.blocks.iter().cloned().collect::<Vec<_>>().join(",")
                    ));
                }
                if !s.allowed_styles.is_empty() {
                    parts.push(format!(
                        "styles:{}",
                        s.allowed_styles
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(",")
                    ));
                }
                if let Some((a, b)) = s.time_range {
                    parts.push(format!("{a}..{b}ms"));
                }
                format!("signs {}", parts.join(" "))
            }
            Self::HonyaFiles(s) => {
                if s.allowed_paths.is_empty() {
                    format!("honya:{}", s.project_dir)
                } else {
                    format!(
                        "honya:{}",
                        s.allowed_paths
                            .iter()
                            .cloned()
                            .collect::<Vec<_>>()
                            .join(",")
                    )
                }
            }
            Self::MuxOutput(s) => format!(
                "mux:{}",
                s.output_paths.iter().cloned().collect::<Vec<_>>().join(",")
            ),
        }
    }
}

fn field_short_name(field: LineField) -> &'static str {
    match field {
        LineField::Text => "text",
        LineField::Translation => "translation",
        LineField::Style => "style",
        LineField::Start => "start",
        LineField::End => "end",
        LineField::Tags => "tags",
        LineField::Layer => "layer",
        LineField::Actor => "actor",
        LineField::Effect => "effect",
        LineField::Comment => "comment",
        LineField::Margins => "margins",
        LineField::Unconfirmed => "unconfirmed",
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScopeViolation {
    pub code: String,
    pub message: String,
}

impl ScopeViolation {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
        }
    }
}

fn normalize_rel_path(path: &str) -> String {
    path.replace('\\', "/").trim_start_matches('/').to_owned()
}

fn line_sets_overlap(a: &LineFieldScope, b: &LineFieldScope) -> bool {
    let a_all = a.lines.is_empty() && a.line_range.is_none();
    let b_all = b.lines.is_empty() && b.line_range.is_none();
    if a_all || b_all {
        return true;
    }
    if let (Some((a0, a1)), Some((b0, b1))) = (a.line_range, b.line_range)
        && a0 <= b1
        && b0 <= a1
    {
        return true;
    }
    if a.lines.iter().any(|id| b.lines.contains(id)) {
        return true;
    }
    if let Some((b0, b1)) = b.line_range
        && a.lines.iter().any(|&id| id >= b0 && id <= b1)
    {
        return true;
    }
    if let Some((a0, a1)) = a.line_range
        && b.lines.iter().any(|&id| id >= a0 && id <= a1)
    {
        return true;
    }
    false
}

/// Returns whether two [`SwarmScope`] leases overlap on any writable target.
pub fn swarm_scopes_overlap(a: &SwarmScope, b: &SwarmScope) -> bool {
    match (a, b) {
        (SwarmScope::ReadOnly, _) | (_, SwarmScope::ReadOnly) => false,
        (SwarmScope::LineField(a), SwarmScope::LineField(b)) => {
            a.document == b.document && a.fields.intersects(b.fields) && line_sets_overlap(a, b)
        }
        (SwarmScope::SignBlock(a), SwarmScope::SignBlock(b)) => {
            if a.document != b.document {
                return false;
            }
            if !a.blocks.is_empty() && !b.blocks.is_empty() {
                return a.blocks.iter().any(|id| b.blocks.contains(id));
            }
            if !a.blocks.is_empty() || !b.blocks.is_empty() {
                return true;
            }
            if !a.allowed_styles.is_empty()
                && !b.allowed_styles.is_empty()
                && !a
                    .allowed_styles
                    .iter()
                    .any(|s| b.allowed_styles.iter().any(|o| o.eq_ignore_ascii_case(s)))
            {
                return false;
            }
            if let (Some((a0, a1)), Some((b0, b1))) = (a.time_range, b.time_range) {
                return a0 < b1 && b0 < a1;
            }
            true
        }
        (SwarmScope::HonyaFiles(a), SwarmScope::HonyaFiles(b)) => {
            if !normalize_rel_path(&a.project_dir)
                .eq_ignore_ascii_case(&normalize_rel_path(&b.project_dir))
            {
                return false;
            }
            if a.allowed_paths.is_empty() || b.allowed_paths.is_empty() {
                return true;
            }
            a.allowed_paths.iter().any(|p| {
                let np = normalize_rel_path(p);
                b.allowed_paths
                    .iter()
                    .any(|q| normalize_rel_path(q).eq_ignore_ascii_case(&np))
            })
        }
        (SwarmScope::MuxOutput(a), SwarmScope::MuxOutput(b)) => a.output_paths.iter().any(|p| {
            let np = normalize_rel_path(p);
            b.output_paths
                .iter()
                .any(|q| normalize_rel_path(q).eq_ignore_ascii_case(&np))
        }),
        _ => false,
    }
}

/// Enforces the strict mode ceiling `worker.mode <= coordinator.mode`.
pub fn check_worker_mode(
    coordinator: AgentMode,
    requested: Option<AgentMode>,
) -> Result<AgentMode, ScopeViolation> {
    let mode = requested.unwrap_or(coordinator);
    if agent_mode_rank(mode) > agent_mode_rank(coordinator) {
        return Err(ScopeViolation::new(
            "mode_escalation_denied",
            "Worker mode cannot exceed coordinator mode.",
        ));
    }
    Ok(mode)
}

fn lines_changed_by(operation: &str, params: &Value) -> Result<Vec<LineId>, ScopeViolation> {
    let id = |value: &Value| value.as_u64().map(LineId);
    let list = |key: &str| params.get(key).and_then(Value::as_array);
    let lines = match operation {
        "typeset.apply" => list("lines").and_then(|lines| {
            let named = lines.iter().map(|entry| entry.get("line").and_then(id));
            named.collect()
        }),
        "effects.apply" => list("sources").and_then(|sources| {
            let named = params.get("line").into_iter().chain(sources).map(id);
            named.collect()
        }),
        "effects.save" => params.get("line").into_iter().map(id).collect(),
        "karaoke.apply_template" => list("lines").and_then(|lines| lines.iter().map(id).collect()),
        _ => Some(Vec::new()),
    };
    lines.ok_or_else(|| {
        ScopeViolation::new(
            "invalid_params",
            format!("Name every Line that {operation} changes."),
        )
    })
}

/// Checks whether an HA1 operation and params fit inside a worker's [`SwarmScope`].
pub fn check_operation_in_scope(
    scope: &SwarmScope,
    operation: &str,
    params: &Value,
    editing_target: Option<DocumentId>,
    extra_excludes: &[String],
) -> Result<(), ScopeViolation> {
    check_operation_in_scope_with_owned(
        scope,
        operation,
        params,
        editing_target,
        extra_excludes,
        None,
    )
}

/// Like [`check_operation_in_scope`], with optional worker-owned `(DocumentId, LineId)` tracking for `SignBlockScope`.
pub fn check_operation_in_scope_with_owned(
    scope: &SwarmScope,
    operation: &str,
    params: &Value,
    editing_target: Option<DocumentId>,
    extra_excludes: &[String],
    owned_lines: Option<&BTreeSet<(DocumentId, LineId)>>,
) -> Result<(), ScopeViolation> {
    if !asks_permission(operation) {
        return Ok(());
    }
    let doc_param = params
        .get("document")
        .and_then(Value::as_u64)
        .map(DocumentId)
        .or(editing_target);

    match scope {
        SwarmScope::ReadOnly => Err(ScopeViolation::new(
            "read_only_scope",
            format!("ReadOnly worker cannot invoke write operation \"{operation}\"."),
        )),
        SwarmScope::LineField(lf) => {
            if operation != "document.apply" {
                return Err(ScopeViolation::new(
                    "outside_scope",
                    format!("LineFieldScope only permits document.apply, not \"{operation}\"."),
                ));
            }
            if doc_param != Some(lf.document_id()) {
                return Err(ScopeViolation::new(
                    "wrong_document",
                    "Edit targets a document outside this worker's LineFieldScope.",
                ));
            }
            let Some(edits) = params.get("edits").and_then(Value::as_array) else {
                return Err(ScopeViolation::new(
                    "invalid_params",
                    "document.apply requires an edits array.",
                ));
            };
            for edit in edits {
                let op = string_at(edit, "op");
                if op != "set_line" {
                    return Err(ScopeViolation::new(
                        "outside_scope",
                        format!("LineFieldScope does not allow \"{op}\" edits."),
                    ));
                }
                let Some(line_id) = edit.get("line").and_then(Value::as_u64).map(LineId) else {
                    return Err(ScopeViolation::new(
                        "invalid_params",
                        "set_line edit requires a line id.",
                    ));
                };
                if !lf.covers_line(line_id) {
                    return Err(ScopeViolation::new(
                        "outside_line_slice",
                        format!(
                            "Line {} is outside this worker's LineFieldScope.",
                            line_id.0
                        ),
                    ));
                }
                let Some(fields) = edit.get("fields").and_then(Value::as_object) else {
                    return Err(ScopeViolation::new(
                        "invalid_params",
                        "set_line edit requires a fields object.",
                    ));
                };
                for key in fields.keys() {
                    let Some(field) = LineField::from_api_key(key) else {
                        return Err(ScopeViolation::new(
                            "outside_field_mask",
                            format!("Unknown field \"{key}\" in LineFieldScope."),
                        ));
                    };
                    if !lf.covers_field(field) {
                        return Err(ScopeViolation::new(
                            "outside_field_mask",
                            format!("Field \"{key}\" is outside this worker's LineFieldScope."),
                        ));
                    }
                }
            }
            Ok(())
        }
        SwarmScope::SignBlock(sb) => {
            let allowed_op = matches!(
                operation,
                "document.apply"
                    | "typeset.apply"
                    | "effects.save"
                    | "effects.apply"
                    | "hss.patch"
                    | "karaoke.apply_template"
            );
            if !allowed_op {
                return Err(ScopeViolation::new(
                    "outside_scope",
                    format!("SignBlockScope does not permit \"{operation}\"."),
                ));
            }
            if doc_param != Some(sb.document_id()) {
                return Err(ScopeViolation::new(
                    "wrong_document",
                    "Edit targets a document outside this worker's SignBlockScope.",
                ));
            }
            if operation == "hss.patch" {
                let Some(edits) = params.get("edits").and_then(Value::as_array) else {
                    return Err(ScopeViolation::new(
                        "invalid_params",
                        "hss.patch requires an edits array.",
                    ));
                };
                if edits.is_empty() {
                    return Err(ScopeViolation::new(
                        "invalid_params",
                        "hss.patch requires at least one edit.",
                    ));
                }
                for edit in edits {
                    let op = string_at(edit, "op");
                    match op {
                        "replace_block" | "delete_block" => {
                            let id = string_at(edit, "id");
                            if id.is_empty() {
                                return Err(ScopeViolation::new(
                                    "invalid_params",
                                    format!("hss.patch \"{op}\" requires a block id."),
                                ));
                            }
                            if !sb.allows_block(id) {
                                return Err(ScopeViolation::new(
                                    "outside_block_slice",
                                    format!(
                                        "Block \"{id}\" is outside this worker's SignBlockScope."
                                    ),
                                ));
                            }
                        }
                        "upsert_block" => {
                            let id = string_at(edit, "id");
                            if !sb.blocks.is_empty() && (id.is_empty() || !sb.allows_block(id)) {
                                return Err(ScopeViolation::new(
                                    "outside_block_slice",
                                    format!(
                                        "upsert_block id \"{id}\" is outside this worker's SignBlockScope."
                                    ),
                                ));
                            }
                        }
                        "replace_lines" | "replace_text" => {
                            return Err(ScopeViolation::new(
                                "outside_block_slice",
                                format!("SignBlockScope edits blocks, not hss.patch \"{op}\"."),
                            ));
                        }
                        _ => {
                            return Err(ScopeViolation::new(
                                "outside_scope",
                                format!("SignBlockScope does not allow hss.patch op \"{op}\"."),
                            ));
                        }
                    }
                }
            }
            let owns = |line: LineId| {
                sb.may_edit_own_lines
                    && owned_lines.is_some_and(|set| set.contains(&(sb.document_id(), line)))
            };
            if !lines_changed_by(operation, params)?.into_iter().all(owns) {
                return Err(ScopeViolation::new(
                    "outside_scope",
                    format!("SignBlockScope only runs {operation} on Lines this worker inserted."),
                ));
            }
            if operation == "effects.save"
                && let Some(style) = params.get("style").and_then(Value::as_str)
                && !sb.allows_style(style)
            {
                return Err(ScopeViolation::new(
                    "outside_style_slice",
                    format!("Style \"{style}\" is outside this worker's SignBlockScope."),
                ));
            }
            if operation == "document.apply" {
                let Some(edits) = params.get("edits").and_then(Value::as_array) else {
                    return Err(ScopeViolation::new(
                        "invalid_params",
                        "document.apply requires an edits array.",
                    ));
                };
                for edit in edits {
                    let op = string_at(edit, "op");
                    match op {
                        "insert_line" => {
                            if !sb.may_insert {
                                return Err(ScopeViolation::new(
                                    "outside_scope",
                                    "SignBlockScope does not permit insert_line.",
                                ));
                            }
                            let fields = edit.get("fields").and_then(Value::as_object);
                            if !sb.allowed_styles.is_empty() {
                                let style = fields
                                    .and_then(|f| f.get("style"))
                                    .and_then(Value::as_str)
                                    .unwrap_or("");
                                if style.is_empty() || !sb.allows_style(style) {
                                    return Err(ScopeViolation::new(
                                        "outside_style_slice",
                                        format!(
                                            "Inserted style \"{style}\" is outside this worker's SignBlockScope."
                                        ),
                                    ));
                                }
                            }
                            if sb.time_range.is_some() {
                                let start =
                                    fields.and_then(|f| f.get("start")).and_then(Value::as_i64);
                                let end = fields.and_then(|f| f.get("end")).and_then(Value::as_i64);
                                match (start, end) {
                                    (Some(s), Some(e)) if sb.allows_time(s, e) => {}
                                    _ => {
                                        return Err(ScopeViolation::new(
                                            "outside_time_range",
                                            "Inserted line timing is outside this worker's SignBlockScope.",
                                        ));
                                    }
                                }
                            }
                        }
                        "set_line" | "delete_line" => {
                            let Some(line_id) =
                                edit.get("line").and_then(Value::as_u64).map(LineId)
                            else {
                                return Err(ScopeViolation::new(
                                    "invalid_params",
                                    format!("{op} edit requires a line id."),
                                ));
                            };
                            if !owns(line_id) {
                                return Err(ScopeViolation::new(
                                    "outside_scope",
                                    format!(
                                        "SignBlockScope cannot {op} unowned line {}.",
                                        line_id.0
                                    ),
                                ));
                            }
                            if op == "set_line"
                                && let Some(fields) = edit.get("fields").and_then(Value::as_object)
                                && let Some(style) = fields.get("style").and_then(Value::as_str)
                                && !sb.allows_style(style)
                            {
                                return Err(ScopeViolation::new(
                                    "outside_style_slice",
                                    format!(
                                        "Style \"{style}\" is outside this worker's SignBlockScope."
                                    ),
                                ));
                            }
                        }
                        _ => {
                            return Err(ScopeViolation::new(
                                "outside_scope",
                                format!("SignBlockScope does not allow \"{op}\" edits."),
                            ));
                        }
                    }
                }
            }
            Ok(())
        }
        SwarmScope::HonyaFiles(hf) => {
            if !matches!(operation, "files.write" | "translation.project_write") {
                return Err(ScopeViolation::new(
                    "outside_scope",
                    format!("HonyaFilesScope does not permit \"{operation}\"."),
                ));
            }
            let rel = if operation == "translation.project_write" {
                string_at(params, "file")
            } else {
                if params.get("file").is_some() && params.get("path").is_none() {
                    return Err(ScopeViolation::new(
                        "outside_scope",
                        "HonyaFilesScope requires a folder+path write rather than an opaque file handle.",
                    ));
                }
                string_at(params, "path")
            };
            hf.validate_write_path(rel, extra_excludes)?;
            Ok(())
        }
        SwarmScope::MuxOutput(mo) => {
            if !matches!(operation, "mux.run" | "mux.cut") {
                return Err(ScopeViolation::new(
                    "outside_scope",
                    format!("MuxOutput scope does not permit \"{operation}\"."),
                ));
            }
            if params.get("split").is_some_and(|split| !split.is_null()) {
                return Err(ScopeViolation::new(
                    "outside_mux_output",
                    "A MuxOutput worker can't split its output: the parts get names outside its scope.",
                ));
            }
            let output = string_at(params, "path");
            if output.is_empty() || !mo.allows_output(output) {
                return Err(ScopeViolation::new(
                    "outside_mux_output",
                    format!("Output \"{output}\" is outside this worker's MuxOutput scope."),
                ));
            }
            Ok(())
        }
    }
}
