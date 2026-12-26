use std::collections::{BTreeSet, HashMap, VecDeque};
use std::path::{Path, PathBuf};

use hikari_document::{Command, DocumentId, SubtitleDocument};
use hikari_hss::{
    HssBlock, IncludeError, IncludeResolver, MAX_INCLUDED_FILES, MAX_TOTAL_INCLUDED_BYTES,
    ReadOnlyReason, is_absolute_path, parse_hss,
};
use hikari_hss_compile::{CheckDiagnostic, CheckReport, check_source_with_resolver};
use hikari_hss_session::{FsIncludeResolver, HssBinding, IncludeSource, open_hss};
use hikari_subtitle::SourceSpan;
use serde_json::{Map, Value, json};

use crate::effects_ops::refusal_error;
use crate::file_ops::may_read;
use crate::host::ApiHost;
use crate::operations::{resolve_document, target};
use crate::registry::{Api, ApiError, ApiResult, Caller, err_with, errors, fail, fail_with};

const MAX_HSS_SOURCE_BYTES: usize = 16 * 1024 * 1024;

fn diagnostic_to_json(diag: &CheckDiagnostic) -> Value {
    let mut obj = Map::new();
    obj.insert("line".to_owned(), Value::from(diag.line as u64));
    obj.insert("column".to_owned(), Value::from(diag.column as u64));
    obj.insert(
        "severity".to_owned(),
        Value::String(diag.severity.as_str().to_owned()),
    );
    obj.insert("code".to_owned(), Value::String(diag.code.clone()));
    obj.insert("message".to_owned(), Value::String(diag.message.clone()));
    if let Some(excerpt) = &diag.excerpt {
        obj.insert("excerpt".to_owned(), Value::String(excerpt.clone()));
    }
    Value::Object(obj)
}

fn diagnostics_to_json(report: &CheckReport) -> Value {
    Value::Array(report.diagnostics.iter().map(diagnostic_to_json).collect())
}

fn document_paths(
    host: &ApiHost<'_>,
    id: Option<DocumentId>,
) -> (Option<PathBuf>, Option<PathBuf>) {
    let file = id
        .and_then(|doc_id| host.documents.as_deref().and_then(|docs| docs.path(doc_id)))
        .map(PathBuf::from);
    let project = id
        .and_then(|doc_id| host.project.and_then(|proj| proj.project_of(doc_id)))
        .map(|state| PathBuf::from(state.root));
    (file, project)
}

pub(crate) struct DenyIncludeResolver;

impl IncludeResolver for DenyIncludeResolver {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        Err(IncludeError::OutsideProject(rel_path.to_owned()))
    }
}

fn resolve_relative_include(base_file: &str, rel: &str) -> String {
    let mut parts: Vec<&str> = match base_file.rsplit_once(['/', '\\']) {
        Some((dir, _)) if !dir.is_empty() => dir.split(['/', '\\']).collect(),
        _ => Vec::new(),
    };
    for seg in rel.split(['/', '\\']) {
        match seg {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|p| *p != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            s => parts.push(s),
        }
    }
    parts.join("/")
}

fn has_symlink_component(base: &Path, rel: &str) -> bool {
    let mut cursor = std::fs::canonicalize(base).unwrap_or_else(|_| base.to_path_buf());
    for seg in rel.split(['/', '\\']) {
        if seg.is_empty() || seg == "." {
            continue;
        }
        if seg == ".." {
            cursor.pop();
            continue;
        }
        cursor.push(seg);
        if std::fs::symlink_metadata(&cursor).is_ok_and(|meta| meta.file_type().is_symlink()) {
            return true;
        }
    }
    false
}

pub(crate) struct ConfinedIncludeResolver {
    files: HashMap<String, Result<Vec<u8>, IncludeError>>,
}

impl ConfinedIncludeResolver {
    pub(crate) fn build(
        api: &Api,
        host: &ApiHost<'_>,
        caller: &Caller,
        source: &[u8],
        file: &Path,
        project: Option<&Path>,
    ) -> Self {
        let mut files = HashMap::new();
        let Some(folder) = file.parent().filter(|p| !p.as_os_str().is_empty()) else {
            return Self { files };
        };
        let fs_resolver = FsIncludeResolver::new(file, project);
        let root_name = file
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or_default()
            .to_owned();
        let parsed = parse_hss(source);
        let mut queue: VecDeque<(String, String, bool)> = VecDeque::new();
        for inc in &parsed.document.header.includes {
            queue.push_back((root_name.clone(), inc.path.clone(), true));
        }
        for asset in parsed
            .document
            .header
            .font_files
            .iter()
            .chain(&parsed.document.header.graphic_files)
        {
            queue.push_back((root_name.clone(), asset.path.clone(), false));
        }
        let mut loaded_count = 0usize;
        let mut total_bytes = 0usize;
        while let Some((current_path, raw_rel, recurse)) = queue.pop_front() {
            if raw_rel.contains('\0') || is_absolute_path(&raw_rel) {
                continue;
            }
            let target = resolve_relative_include(&current_path, &raw_rel);
            if files.contains_key(&target) {
                continue;
            }
            let candidate = folder.join(&target);
            if has_symlink_component(folder, &target) || !may_read(api, host, caller, &candidate) {
                files.insert(target.clone(), Err(IncludeError::OutsideProject(target)));
                continue;
            }
            if loaded_count >= MAX_INCLUDED_FILES {
                files.insert(
                    target,
                    Err(IncludeError::FileLimitExceeded {
                        limit: MAX_INCLUDED_FILES,
                    }),
                );
                continue;
            }
            match fs_resolver.load(&target) {
                Ok(bytes) => {
                    loaded_count += 1;
                    total_bytes = total_bytes.saturating_add(bytes.len());
                    if total_bytes > MAX_TOTAL_INCLUDED_BYTES {
                        files.insert(
                            target,
                            Err(IncludeError::ByteLimitExceeded {
                                limit: MAX_TOTAL_INCLUDED_BYTES,
                            }),
                        );
                        continue;
                    }
                    if recurse {
                        let nested = parse_hss(&bytes);
                        for inc in &nested.document.header.includes {
                            queue.push_back((target.clone(), inc.path.clone(), true));
                        }
                    }
                    files.insert(target, Ok(bytes));
                }
                Err(err) => {
                    files.insert(target, Err(err));
                }
            }
        }
        Self { files }
    }
}

impl IncludeResolver for ConfinedIncludeResolver {
    fn load(&self, rel_path: &str) -> Result<Vec<u8>, IncludeError> {
        match self.files.get(rel_path) {
            Some(result) => result.clone(),
            None => Err(IncludeError::OutsideProject(rel_path.to_owned())),
        }
    }
}

fn check_hss_confined(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    source: &[u8],
    doc_path: Option<&Path>,
    project: Option<&Path>,
) -> (CheckReport, Option<ConfinedIncludeResolver>) {
    match doc_path {
        Some(path) => {
            let resolver = ConfinedIncludeResolver::build(api, host, caller, source, path, project);
            let report = check_source_with_resolver(source, path, Some(&resolver));
            (report, Some(resolver))
        }
        None => {
            let report = check_source_with_resolver(
                source,
                Path::new("untitled.hss"),
                Some(&DenyIncludeResolver),
            );
            (report, None)
        }
    }
}

fn live_hss_source(
    session: &hikari_document::DocumentSession,
    id: DocumentId,
    allow_read_only_raw: bool,
) -> Result<String, Box<ApiError>> {
    let Some(binding) = HssBinding::of(session.document()) else {
        return Err(err_with(
            errors::UNAVAILABLE,
            "The Document is not a .hss file.",
            json!({ "document": id.0, "reason": "not_hss" }),
        ));
    };
    let bytes = if binding.hss().is_read_only() && allow_read_only_raw {
        binding.hss().source.to_vec()
    } else {
        binding
            .encode(session.document())
            .map_err(|_| {
                err_with(
                    errors::REFUSED,
                    "The .hss can't hold a change in this Document. The user sees which one when they save.",
                    json!({ "document": id.0, "reason": "not_saveable" }),
                )
            })?
            .bytes
    };
    String::from_utf8(bytes).map_err(|_| {
        err_with(
            errors::REFUSED,
            "The .hss source is not valid UTF-8.",
            json!({ "document": id.0, "reason": "invalid_utf8" }),
        )
    })
}

fn block_matches_id(block: &HssBlock, id: &str) -> bool {
    if block.id().is_some_and(|block_id| block_id.as_str() == id) {
        return true;
    }
    if let Some(style_name) = id.strip_prefix("style:")
        && let HssBlock::Style(style) = block
    {
        return style.name == style_name;
    }
    false
}

fn find_block_span(source: &str, id: &str) -> Option<SourceSpan> {
    let parsed = parse_hss(source.as_bytes());
    let block = parsed
        .document
        .blocks
        .iter()
        .find(|block| block_matches_id(block, id))?;
    let span = block.meta()?.span;
    (span.length > 0
        && span.end() <= source.len()
        && source.is_char_boundary(span.offset)
        && source.is_char_boundary(span.end()))
    .then_some(span)
}

fn inferred_block_id(block_source: &str) -> Option<String> {
    let wrapped = format!("HikariSub Source 1\n\n{block_source}\n");
    let parsed = parse_hss(wrapped.as_bytes());
    let block = parsed.document.blocks.first()?;
    if let Some(id) = block.id() {
        return Some(id.as_str().to_owned());
    }
    if let HssBlock::Style(style) = block {
        return Some(format!("style:{}", style.name));
    }
    None
}

fn edit_error(
    edit_idx: usize,
    code: &str,
    message: impl Into<String>,
    mut data: Map<String, Value>,
) -> Box<ApiError> {
    data.insert("edit".to_owned(), Value::from(edit_idx as u64));
    let message = message.into();
    Box::new(ApiError::with_data(
        code,
        format!("Edit {edit_idx}: {message}"),
        Value::Object(data),
    ))
}

fn replace_span(source: &str, span: SourceSpan, replacement: &str) -> String {
    let trimmed = replacement.trim_end_matches(['\r', '\n']);
    let mut out = String::with_capacity(source.len() + trimmed.len());
    out.push_str(&source[..span.offset]);
    out.push_str(trimmed);
    out.push_str(&source[span.end()..]);
    out
}

fn delete_span(source: &str, span: SourceSpan) -> String {
    let mut start = span.offset;
    let mut end = (span.end() + usize::from(span.terminator_length)).min(source.len());
    let bytes = source.as_bytes();
    if end + 1 < bytes.len() && bytes[end] == b'\r' && bytes[end + 1] == b'\n' {
        end += 2;
    } else if end < bytes.len() && bytes[end] == b'\n' {
        end += 1;
    }
    if end == bytes.len() {
        if start >= 4 && &bytes[start - 4..start] == b"\r\n\r\n" {
            start -= 2;
        } else if start >= 2 && &bytes[start - 2..start] == b"\n\n" {
            start -= 1;
        }
    }
    let mut out = String::with_capacity(source.len().saturating_sub(end - start));
    out.push_str(&source[..start]);
    out.push_str(&source[end..]);
    out
}

fn insert_after_span(source: &str, span: SourceSpan, block_source: &str) -> String {
    let trimmed = block_source.trim_matches(['\r', '\n']);
    let mut out = String::with_capacity(source.len() + trimmed.len() + 4);
    out.push_str(&source[..span.end()]);
    out.push_str("\n\n");
    out.push_str(trimmed);
    out.push_str(&source[span.end()..]);
    out
}

fn append_block(source: &str, block_source: &str) -> String {
    let trimmed = block_source.trim_matches(['\r', '\n']);
    let mut out = source.trim_end_matches(['\r', '\n']).to_owned();
    if !out.is_empty() {
        out.push_str("\n\n");
    }
    out.push_str(trimmed);
    out.push('\n');
    out
}

fn split_source_lines(source: &str) -> Vec<&str> {
    if source.is_empty() {
        return Vec::new();
    }
    let stripped = source.strip_suffix('\n').unwrap_or(source);
    stripped
        .split('\n')
        .map(|line| line.strip_suffix('\r').unwrap_or(line))
        .collect()
}

fn apply_edit(source: &str, edit_idx: usize, edit: &Value) -> Result<String, Box<ApiError>> {
    let op = edit.get("op").and_then(Value::as_str).unwrap_or("");
    let next = match op {
        "replace_block" => {
            let id = edit.get("id").and_then(Value::as_str).unwrap_or("");
            let block_source = edit.get("source").and_then(Value::as_str).unwrap_or("");
            let Some(span) = find_block_span(source, id) else {
                let mut data = Map::new();
                data.insert("block".to_owned(), Value::String(id.to_owned()));
                return Err(edit_error(
                    edit_idx,
                    errors::NOT_FOUND,
                    format!("no block has id `{id}`."),
                    data,
                ));
            };
            replace_span(source, span, block_source)
        }
        "upsert_block" => {
            let block_source = edit.get("source").and_then(Value::as_str).unwrap_or("");
            let explicit_id = edit.get("id").and_then(Value::as_str);
            let target_id = explicit_id
                .map(str::to_owned)
                .or_else(|| inferred_block_id(block_source));
            if let Some(id) = target_id.as_deref()
                && let Some(span) = find_block_span(source, id)
            {
                replace_span(source, span, block_source)
            } else if let Some(after_id) = edit.get("afterId").and_then(Value::as_str) {
                let Some(span) = find_block_span(source, after_id) else {
                    let mut data = Map::new();
                    data.insert("block".to_owned(), Value::String(after_id.to_owned()));
                    return Err(edit_error(
                        edit_idx,
                        errors::NOT_FOUND,
                        format!("no block has id `{after_id}`."),
                        data,
                    ));
                };
                insert_after_span(source, span, block_source)
            } else {
                append_block(source, block_source)
            }
        }
        "delete_block" => {
            let id = edit.get("id").and_then(Value::as_str).unwrap_or("");
            let Some(span) = find_block_span(source, id) else {
                let mut data = Map::new();
                data.insert("block".to_owned(), Value::String(id.to_owned()));
                return Err(edit_error(
                    edit_idx,
                    errors::NOT_FOUND,
                    format!("no block has id `{id}`."),
                    data,
                ));
            };
            delete_span(source, span)
        }
        "replace_lines" => {
            let text = edit.get("text").and_then(Value::as_str).unwrap_or("");
            let lines = split_source_lines(source);
            let Some(start_line) = edit
                .get("startLine")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .filter(|&v| v >= 1 && v <= lines.len() + 1)
            else {
                return Err(edit_error(
                    edit_idx,
                    errors::INVALID_PARAMS,
                    format!("startLine is out of bounds (1..={}).", lines.len() + 1),
                    Map::new(),
                ));
            };
            let Some(end_line) = edit
                .get("endLine")
                .and_then(Value::as_u64)
                .and_then(|v| usize::try_from(v).ok())
                .filter(|&v| v >= start_line - 1 && v <= lines.len())
            else {
                return Err(edit_error(
                    edit_idx,
                    errors::INVALID_PARAMS,
                    format!(
                        "endLine is out of bounds for startLine {start_line} (file has {} lines).",
                        lines.len()
                    ),
                    Map::new(),
                ));
            };
            let prefix = &lines[..start_line - 1];
            let suffix = &lines[end_line..];
            let replacement_lines: Vec<&str> = if text.is_empty() {
                Vec::new()
            } else {
                split_source_lines(text)
            };
            let mut merged =
                Vec::with_capacity(prefix.len() + replacement_lines.len() + suffix.len());
            merged.extend_from_slice(prefix);
            merged.extend_from_slice(&replacement_lines);
            merged.extend_from_slice(suffix);
            let mut out = merged.join("\n");
            if !out.is_empty() {
                out.push('\n');
            }
            out
        }
        "replace_text" => {
            let search = edit.get("search").and_then(Value::as_str).unwrap_or("");
            let replace = edit.get("replace").and_then(Value::as_str).unwrap_or("");
            let all = edit.get("all").and_then(Value::as_bool).unwrap_or(false);
            if search.is_empty() {
                return Err(edit_error(
                    edit_idx,
                    errors::INVALID_PARAMS,
                    "search text must not be empty.",
                    Map::new(),
                ));
            }
            let matches = source.matches(search).count();
            if matches == 0 {
                return Err(edit_error(
                    edit_idx,
                    errors::NOT_FOUND,
                    "search text was not found in the .hss source.",
                    Map::new(),
                ));
            }
            if matches > 1 && !all {
                let mut data = Map::new();
                data.insert(
                    "reason".to_owned(),
                    Value::String("ambiguous_match".to_owned()),
                );
                data.insert("matches".to_owned(), Value::from(matches as u64));
                return Err(edit_error(
                    edit_idx,
                    errors::REFUSED,
                    format!(
                        "search text matched {matches} places; pass all: true or include more context."
                    ),
                    data,
                ));
            }
            if all {
                source.replace(search, replace)
            } else {
                source.replacen(search, replace, 1)
            }
        }
        _ => {
            return Err(edit_error(
                edit_idx,
                errors::INVALID_PARAMS,
                format!("unknown edit op `{op}`."),
                Map::new(),
            ));
        }
    };
    if next.len() > MAX_HSS_SOURCE_BYTES {
        let mut data = Map::new();
        data.insert(
            "reason".to_owned(),
            Value::String("source_too_large".to_owned()),
        );
        return Err(edit_error(
            edit_idx,
            errors::REFUSED,
            format!("resulting .hss source exceeds {MAX_HSS_SOURCE_BYTES} bytes."),
            data,
        ));
    }
    Ok(next)
}

fn check_response(report: &CheckReport, revision: Option<u64>) -> Value {
    let mut obj = Map::new();
    if let Some(rev) = revision {
        obj.insert("revision".to_owned(), Value::from(rev));
    }
    obj.insert("valid".to_owned(), Value::Bool(report.valid));
    obj.insert("diagnostics".to_owned(), diagnostics_to_json(report));
    obj.insert(
        "blockCount".to_owned(),
        Value::from(report.block_count as u64),
    );
    if let Some(lines) = report.compiled_lines {
        obj.insert("compiledLines".to_owned(), Value::from(lines as u64));
    }
    Value::Object(obj)
}

pub(crate) fn op_hss_check(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if let Some(source) = params.get("source").and_then(Value::as_str) {
        if source.len() > MAX_HSS_SOURCE_BYTES {
            return fail_with(
                errors::INVALID_PARAMS,
                format!("source exceeds {MAX_HSS_SOURCE_BYTES} bytes."),
                json!({ "pointer": "/source" }),
            );
        }
        let doc_ctx = if params.get("document").is_some() {
            let (id, session) = target(host, caller, params)?;
            Some((id, session.revision()))
        } else {
            host.documents
                .as_deref()
                .and_then(|docs| docs.editing_target().map(|id| (id, docs.session(id))))
                .and_then(|(id, session)| Some((id, session?.revision())))
        };
        let (doc_path, project) = document_paths(host, doc_ctx.map(|(id, _)| id));
        let (report, _) = check_hss_confined(
            api,
            host,
            caller,
            source.as_bytes(),
            doc_path.as_deref(),
            project.as_deref(),
        );
        return Ok(check_response(&report, doc_ctx.map(|(_, rev)| rev)));
    }

    let (id, session) = target(host, caller, params)?;
    let source = live_hss_source(session, id, true)?;
    let (doc_path, project) = document_paths(host, Some(id));
    let (report, _) = check_hss_confined(
        api,
        host,
        caller,
        source.as_bytes(),
        doc_path.as_deref(),
        project.as_deref(),
    );
    Ok(check_response(&report, Some(session.revision())))
}

pub(crate) fn op_hss_patch(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let allow_errors = params
        .get("allow_errors")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dry_run = params
        .get("dry_run")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let raw_name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Patch .hss");
    let step_name = if caller.label.is_empty() {
        raw_name.to_owned()
    } else {
        format!("{}: {raw_name}", caller.label)
    };
    let edits = params["edits"].as_array().cloned().unwrap_or_default();

    let (id, expected_rev, original, doc_path, project, only_parse_errors) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        let session = docs.session(id).unwrap();
        if session.is_protected() || docs.reference() == Some(id) {
            return fail(
                errors::PROTECTED,
                "The comparison reference cannot be changed.",
            );
        }
        let only_parse_errors = HssBinding::of(session.document()).is_some_and(|binding| {
            !binding.hss().read_only.is_empty()
                && binding
                    .hss()
                    .read_only
                    .iter()
                    .all(|reason| matches!(reason, ReadOnlyReason::ParseErrors))
        });
        if session.is_session_read_only() || (session.is_read_only() && !only_parse_errors) {
            return fail(
                errors::READ_ONLY,
                "The Document is read-only: a macro is running on it, or HikariSub can't write its file again.",
            );
        }
        let current_rev = session.revision();
        let expected_rev = params
            .get("revision")
            .and_then(Value::as_u64)
            .unwrap_or(current_rev);
        if expected_rev != current_rev {
            return fail_with(
                errors::STALE_REVISION,
                "The Document changed since that revision; read it again.",
                json!({ "current": current_rev }),
            );
        }
        let original = live_hss_source(session, id, only_parse_errors)?;
        let (doc_path, project) = document_paths(host, Some(id));
        (
            id,
            expected_rev,
            original,
            doc_path,
            project,
            only_parse_errors,
        )
    };

    let mut candidate = original.clone();
    for (idx, edit) in edits.iter().enumerate() {
        candidate = apply_edit(&candidate, idx, edit)?;
    }

    let (report, resolver) = check_hss_confined(
        api,
        host,
        caller,
        candidate.as_bytes(),
        doc_path.as_deref(),
        project.as_deref(),
    );
    let modified = candidate != original;

    let build_result = |revision: u64, applied: bool, changed: bool| {
        let mut obj = Map::new();
        obj.insert("revision".to_owned(), Value::from(revision));
        obj.insert("applied".to_owned(), Value::Bool(applied));
        obj.insert("changed".to_owned(), Value::Bool(changed));
        obj.insert("valid".to_owned(), Value::Bool(report.valid));
        obj.insert("diagnostics".to_owned(), diagnostics_to_json(&report));
        obj.insert(
            "blockCount".to_owned(),
            Value::from(report.block_count as u64),
        );
        if let Some(lines) = report.compiled_lines {
            obj.insert("compiledLines".to_owned(), Value::from(lines as u64));
        }
        Value::Object(obj)
    };

    if dry_run {
        return Ok(build_result(expected_rev, false, modified));
    }

    if !report.valid && !allow_errors {
        return Ok(build_result(expected_rev, false, false));
    }

    if !modified {
        return Ok(build_result(expected_rev, true, false));
    }

    let loaded = match (doc_path.as_deref(), resolver.as_ref()) {
        (Some(path), Some(resolver)) => {
            let root = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            open_hss(
                candidate.as_bytes(),
                Some(IncludeSource {
                    root_path: &root,
                    resolver,
                    unsaved: false,
                    folder: path.parent(),
                }),
            )
        }
        _ => open_hss(candidate.as_bytes(), None),
    };

    let new_revision = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(id) else {
            return fail(errors::NOT_FOUND, "The Document was closed.");
        };
        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        let next_doc = SubtitleDocument::new(loaded.document);
        let cmd = Command::new(
            step_name.into_bytes(),
            expected_rev,
            BTreeSet::new(),
            false,
            move |doc: &mut SubtitleDocument| {
                *doc = next_doc;
                true
            },
        );
        let run_result = if only_parse_errors {
            session.run_native_source_edit(cmd)
        } else {
            session.run(cmd)
        };
        if let Err(refusal) = run_result {
            return refusal_error(refusal, session);
        }
        if caller.reviewed
            && let (Some(review), Some(before_doc)) = (host.review.as_deref_mut(), before.as_ref())
        {
            review.record_document_edit(
                id,
                &caller.id,
                &caller.label,
                raw_name,
                before_doc,
                previous,
                session,
            );
        }
        let rev = session.revision();
        docs.committed(id);
        rev
    };

    api.document_changed(host, id);
    Ok(build_result(new_revision, true, true))
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use hikari_ass::load_ass;
    use hikari_document::{ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument};
    use hikari_hss_session::{open_hss, open_hss_file};
    use serde_json::{Value, json};

    use crate::host::{
        AiReviewHost, ApiHost, DocumentHost, ProjectHost, ProjectState, SettingInfo,
        SettingRefusal, SettingsHost, StagedFile, WorkspaceDocument,
    };
    use crate::kept_files::ProjectList;
    use crate::registry::{Api, Caller, errors};

    const SAMPLE_HSS: &str = "\
HikariSub Source 1
title: Episode 1
playres: 1920 1080

[style Default]
font: 48 Arial

@k3m5x2qa 0 2
style: Default
> First line

@m7p4r2zb 2 5
style: Default
> Second line
";

    struct SingleDocHost {
        id: DocumentId,
        path: Option<String>,
        session: DocumentSession,
    }

    impl SingleDocHost {
        fn hss(source: &str) -> Self {
            let loaded = open_hss(source.as_bytes(), None);
            Self {
                id: DocumentId(1),
                path: None,
                session: DocumentSession::new(SubtitleDocument::new(loaded.document), false),
            }
        }

        fn hss_at(source: &str, path: &Path, project: Option<&Path>) -> Self {
            let loaded = open_hss_file(source.as_bytes(), path, project);
            Self {
                id: DocumentId(1),
                path: Some(path.to_string_lossy().into_owned()),
                session: DocumentSession::new(SubtitleDocument::new(loaded.document), false),
            }
        }

        fn ass() -> Self {
            let loaded =
                load_ass(b"[Events]\nDialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Hi\n");
            Self {
                id: DocumentId(1),
                path: None,
                session: DocumentSession::new(SubtitleDocument::new(loaded.document), false),
            }
        }
    }

    impl DocumentHost for SingleDocHost {
        fn documents(&self) -> Vec<WorkspaceDocument> {
            vec![WorkspaceDocument {
                id: self.id,
                title: "ep01.hss".to_owned(),
                path: self.path.clone(),
                plugin_format: None,
            }]
        }

        fn editing_target(&self) -> Option<DocumentId> {
            Some(self.id)
        }

        fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
            (document == self.id).then_some(&self.session)
        }

        fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
            (document == self.id).then_some(&mut self.session)
        }

        fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
            document == self.id && self.session.set_selection(selection)
        }

        fn committed(&mut self, _document: DocumentId) {}
    }

    struct StaticProjectHost {
        root: PathBuf,
    }

    impl ProjectHost for StaticProjectHost {
        fn project(&self) -> Option<ProjectState> {
            Some(ProjectState {
                name: "test".to_owned(),
                root: self.root.to_string_lossy().into_owned(),
                trusted: true,
            })
        }

        fn project_of(&self, _document: DocumentId) -> Option<ProjectState> {
            self.project()
        }

        fn kept_from_ai(&self, _folder: &Path) -> ProjectList {
            ProjectList::NoProject
        }

        fn unreadable_settings(&self, _settings_file: &Path) -> String {
            "unreadable".to_owned()
        }
    }

    struct StaticExcludeSettings {
        patterns: Vec<String>,
    }

    impl SettingsHost for StaticExcludeSettings {
        fn list(&self) -> Vec<SettingInfo> {
            vec![SettingInfo {
                key: "ai.exclude".to_owned(),
                value: Value::Array(
                    self.patterns
                        .iter()
                        .map(|p| Value::String(p.clone()))
                        .collect(),
                ),
                ..SettingInfo::default()
            }]
        }

        fn set(&mut self, _key: &str, _value: &Value) -> Result<(), SettingRefusal> {
            Err(SettingRefusal::Refused)
        }

        fn open(&mut self, _setting: &str, _project: bool) {}
    }

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(tag: &str) -> Self {
            static COUNTER: AtomicU64 = AtomicU64::new(0);
            let n = COUNTER.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir()
                .join(format!("hikari-hss-patch-{tag}-{}-{n}", std::process::id()));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[derive(Default)]
    struct RecordingReview {
        records: Vec<(DocumentId, String, String)>,
    }

    impl AiReviewHost for RecordingReview {
        fn stage_file(&mut self, _file: StagedFile<'_>) {}
        fn staged(&self, _path: &str) -> Option<Vec<u8>> {
            None
        }
        fn record_document_edit(
            &mut self,
            document: DocumentId,
            caller_id: &str,
            _caller_label: &str,
            name: &str,
            _before: &SubtitleDocument,
            _previous: ContentId,
            _session: &DocumentSession,
        ) {
            self.records
                .push((document, caller_id.to_owned(), name.to_owned()));
        }
    }

    fn reviewed_caller() -> Caller {
        Caller {
            id: "ai:test".to_owned(),
            label: "AI".to_owned(),
            reviewed: true,
            ..Caller::default()
        }
    }

    #[test]
    fn hss_check_reports_exact_line_and_column_diagnostics() {
        let mut api = Api::new();
        let mut docs = SingleDocHost::hss(SAMPLE_HSS);
        let mut host = ApiHost {
            documents: Some(&mut docs),
            ..ApiHost::default()
        };
        let caller = reviewed_caller();

        let valid = api
            .call(&mut host, &caller, "hss.check", &json!({}))
            .unwrap();
        assert_eq!(valid["valid"], json!(true));
        assert_eq!(valid["diagnostics"], json!([]));
        assert_eq!(valid["compiledLines"], json!(2));

        let broken = "\
HikariSub Source 1

[style Default]
font: 48 Arial

@k3m5x2qa badtime 2
style: Default
> Broken time
";
        let checked = api
            .call(
                &mut host,
                &caller,
                "hss.check",
                &json!({ "source": broken }),
            )
            .unwrap();
        assert_eq!(checked["valid"], json!(false));
        let diags = checked["diagnostics"].as_array().unwrap();
        assert!(!diags.is_empty());
        assert_eq!(diags[0]["line"], json!(6));
        assert!(diags[0]["column"].as_u64().unwrap() >= 1);
        assert_eq!(diags[0]["severity"], json!("error"));
        assert_eq!(diags[0]["code"], json!("invalid_time"));
    }

    #[test]
    fn hss_patch_applies_valid_edits_atomically_with_single_undo_and_ai_review() {
        let mut api = Api::new();
        let mut docs = SingleDocHost::hss(SAMPLE_HSS);
        let mut review = RecordingReview::default();
        let caller = reviewed_caller();

        let original_lines: Vec<String> = docs
            .session
            .document()
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect();
        assert_eq!(original_lines, vec!["First line", "Second line"]);

        let res = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                review: Some(&mut review),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "name": "Update dialogue blocks",
                    "edits": [
                        {
                            "op": "replace_block",
                            "id": "k3m5x2qa",
                            "source": "@k3m5x2qa 0 2.5\nstyle: Default\n> Patched first"
                        },
                        {
                            "op": "upsert_block",
                            "afterId": "m7p4r2zb",
                            "source": "@n2q5v3wc 5 7\nstyle: Default\n> Added third"
                        },
                        {
                            "op": "replace_lines",
                            "startLine": 2,
                            "endLine": 2,
                            "text": "title: Episode 1 Patched"
                        },
                        {
                            "op": "replace_text",
                            "search": "> Second line",
                            "replace": "> Patched second"
                        }
                    ]
                }),
            )
            .unwrap()
        };

        assert_eq!(res["applied"], json!(true));
        assert_eq!(res["changed"], json!(true));
        assert_eq!(res["valid"], json!(true));
        assert_eq!(res["diagnostics"], json!([]));
        assert_eq!(res["compiledLines"], json!(3));
        assert_eq!(review.records.len(), 1);
        assert_eq!(review.records[0].2, "Update dialogue blocks");

        let patched_lines: Vec<String> = docs
            .session
            .document()
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect();
        assert_eq!(
            patched_lines,
            vec!["Patched first", "Patched second", "Added third"]
        );

        assert!(docs.session.undo());
        let reverted_lines: Vec<String> = docs
            .session
            .document()
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect();
        assert_eq!(reverted_lines, original_lines);
    }

    #[test]
    fn hss_patch_rolls_back_on_syntax_error_and_supports_dry_run_and_guards() {
        let mut api = Api::new();
        let mut docs = SingleDocHost::hss(SAMPLE_HSS);
        let mut review = RecordingReview::default();
        let caller = reviewed_caller();
        let rev_before = docs.session.revision();
        let history_before = docs.session.history_size();

        let rejected = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                review: Some(&mut review),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "edits": [
                        {
                            "op": "replace_block",
                            "id": "k3m5x2qa",
                            "source": "@k3m5x2qa not_a_time 2\nstyle: Default\n> Bad"
                        }
                    ]
                }),
            )
            .unwrap()
        };

        assert_eq!(rejected["applied"], json!(false));
        assert_eq!(rejected["changed"], json!(false));
        assert_eq!(rejected["valid"], json!(false));
        assert_eq!(rejected["revision"], json!(rev_before));
        let diags = rejected["diagnostics"].as_array().unwrap();
        assert!(!diags.is_empty());
        assert_eq!(diags[0]["code"], json!("invalid_time"));
        assert!(diags[0]["line"].as_u64().unwrap() >= 1);
        assert!(diags[0]["column"].as_u64().unwrap() >= 1);
        assert_eq!(docs.session.revision(), rev_before);
        assert_eq!(docs.session.history_size(), history_before);
        assert!(review.records.is_empty());
        assert_eq!(
            String::from_utf8_lossy(&docs.session.document().lines().next().unwrap().text),
            "First line"
        );

        let dry = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                review: Some(&mut review),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "dry_run": true,
                    "edits": [{ "op": "delete_block", "id": "m7p4r2zb" }]
                }),
            )
            .unwrap()
        };
        assert_eq!(dry["applied"], json!(false));
        assert_eq!(dry["changed"], json!(true));
        assert_eq!(dry["valid"], json!(true));
        assert_eq!(docs.session.document().lines().count(), 2);

        let stale = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "revision": rev_before + 99,
                    "edits": [{ "op": "replace_text", "search": "First line", "replace": "X" }]
                }),
            )
            .unwrap_err()
        };
        assert_eq!(stale.code, errors::STALE_REVISION);

        let ambiguous = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "edits": [{ "op": "replace_text", "search": "style: Default", "replace": "style: Alt" }]
                }),
            )
            .unwrap_err()
        };
        assert_eq!(ambiguous.code, errors::REFUSED);
        assert_eq!(ambiguous.data["reason"], json!("ambiguous_match"));

        let mut ass_docs = SingleDocHost::ass();
        let mut ass_host = ApiHost {
            documents: Some(&mut ass_docs),
            ..ApiHost::default()
        };
        let not_hss = api
            .call(
                &mut ass_host,
                &caller,
                "hss.patch",
                &json!({ "edits": [{ "op": "replace_text", "search": "Hi", "replace": "Bye" }] }),
            )
            .unwrap_err();
        assert_eq!(not_hss.code, errors::UNAVAILABLE);
        assert_eq!(not_hss.data["reason"], json!("not_hss"));
    }

    #[test]
    fn hss_check_and_patch_confine_includes_against_cwd_ai_exclude_and_traversal() {
        let mut api = Api::new();
        let caller = reviewed_caller();

        let mut unsaved = SingleDocHost::hss(SAMPLE_HSS);
        let mut unsaved_host = ApiHost {
            documents: Some(&mut unsaved),
            ..ApiHost::default()
        };
        let cwd_probe = api
            .call(
                &mut unsaved_host,
                &caller,
                "hss.check",
                &json!({
                    "source": "HikariSub Source 1\ninclude: Cargo.toml\n\n[style Default]\nfont: 48 Arial\n"
                }),
            )
            .unwrap();
        assert_eq!(cwd_probe["valid"], json!(false));
        assert_eq!(
            cwd_probe["diagnostics"][0]["code"],
            json!("include_outside_project")
        );

        let root = TempDir::new("confinement");
        let project_dir = root.0.join("project");
        fs::create_dir_all(&project_dir).unwrap();
        let ep_path = project_dir.join("ep01.hss");
        let allowed_path = project_dir.join("shared.hss");
        let secret_path = project_dir.join("secret.hss");
        let outside_path = root.0.join("outside.hss");

        fs::write(&ep_path, SAMPLE_HSS).unwrap();
        fs::write(
            &allowed_path,
            "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n\n@x2n4k6ma 10 12\nstyle: Default\n> Allowed line\n",
        )
        .unwrap();
        fs::write(
            &secret_path,
            "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n\n@y3p5m7nb 12 14\nstyle: Default\n> TOP_SECRET_LINE\n",
        )
        .unwrap();
        fs::write(
            &outside_path,
            "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n\n@z4q6n8pc 14 16\nstyle: Default\n> OUTSIDE_LINE\n",
        )
        .unwrap();

        let mut docs = SingleDocHost::hss_at(SAMPLE_HSS, &ep_path, Some(&project_dir));
        let project = StaticProjectHost {
            root: project_dir.clone(),
        };
        let mut settings = StaticExcludeSettings {
            patterns: vec!["secret*.hss".to_owned()],
        };
        let mut ai_caller = reviewed_caller();
        ai_caller.project = project_dir.to_string_lossy().into_owned();

        let mut host = ApiHost {
            documents: Some(&mut docs),
            project: Some(&project),
            settings: Some(&mut settings),
            ..ApiHost::default()
        };

        let allowed = api
            .call(
                &mut host,
                &ai_caller,
                "hss.check",
                &json!({
                    "source": "HikariSub Source 1\ninclude: shared.hss\n\n[style Default]\nfont: 48 Arial\n\n@k3m5x2qa 0 2\nstyle: Default\n> First\n"
                }),
            )
            .unwrap();
        assert_eq!(allowed["valid"], json!(true));
        assert_eq!(allowed["compiledLines"], json!(2));

        let excluded_check = api
            .call(
                &mut host,
                &ai_caller,
                "hss.check",
                &json!({
                    "source": "HikariSub Source 1\ninclude: secret.hss\n\n[style Default]\nfont: 48 Arial\n"
                }),
            )
            .unwrap();
        assert_eq!(excluded_check["valid"], json!(false));
        assert_eq!(
            excluded_check["diagnostics"][0]["code"],
            json!("include_outside_project")
        );

        let outside_check = api
            .call(
                &mut host,
                &ai_caller,
                "hss.check",
                &json!({
                    "source": "HikariSub Source 1\ninclude: ../outside.hss\n\n[style Default]\nfont: 48 Arial\n"
                }),
            )
            .unwrap();
        assert_eq!(outside_check["valid"], json!(false));
        assert_eq!(
            outside_check["diagnostics"][0]["code"],
            json!("include_outside_project")
        );

        let excluded_patch = api
            .call(
                &mut host,
                &ai_caller,
                "hss.patch",
                &json!({
                    "allow_errors": true,
                    "edits": [{
                        "op": "replace_text",
                        "search": "HikariSub Source 1",
                        "replace": "HikariSub Source 1\ninclude: secret.hss"
                    }]
                }),
            )
            .unwrap();
        assert_eq!(excluded_patch["valid"], json!(false));
        let texts: Vec<String> = docs
            .session
            .document()
            .lines()
            .map(|l| String::from_utf8_lossy(&l.text).into_owned())
            .collect();
        assert!(!texts.iter().any(|t| t.contains("TOP_SECRET_LINE")));
    }

    #[test]
    fn hss_patch_handles_endline_u64_max_crlf_delete_and_allow_errors_repatch() {
        let mut api = Api::new();
        let caller = reviewed_caller();

        let crlf_hss = SAMPLE_HSS.replace('\n', "\r\n");
        let mut docs = SingleDocHost::hss(&crlf_hss);

        let overflow_err = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "edits": [{
                        "op": "replace_lines",
                        "startLine": 1,
                        "endLine": u64::MAX,
                        "text": "x"
                    }]
                }),
            )
            .unwrap_err()
        };
        assert_eq!(overflow_err.code, errors::INVALID_PARAMS);

        let deleted = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "edits": [{ "op": "delete_block", "id": "m7p4r2zb" }]
                }),
            )
            .unwrap()
        };
        assert_eq!(deleted["applied"], json!(true));
        assert_eq!(deleted["valid"], json!(true));
        assert_eq!(deleted["compiledLines"], json!(1));
        let after_crlf = super::live_hss_source(&docs.session, docs.id, true).unwrap();
        assert!(!after_crlf.ends_with("\r\n\r\n"));

        let broken = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "allow_errors": true,
                    "edits": [{
                        "op": "replace_block",
                        "id": "k3m5x2qa",
                        "source": "@k3m5x2qa badtime 2\nstyle: Default\n> Broken"
                    }]
                }),
            )
            .unwrap()
        };
        assert_eq!(broken["applied"], json!(true));
        assert_eq!(broken["valid"], json!(false));
        assert!(docs.session.is_read_only());

        let repaired = {
            let mut host = ApiHost {
                documents: Some(&mut docs),
                ..ApiHost::default()
            };
            api.call(
                &mut host,
                &caller,
                "hss.patch",
                &json!({
                    "edits": [{
                        "op": "replace_text",
                        "search": "@k3m5x2qa badtime 2",
                        "replace": "@k3m5x2qa 0 2"
                    }]
                }),
            )
            .unwrap()
        };
        assert_eq!(repaired["applied"], json!(true));
        assert_eq!(repaired["valid"], json!(true));
        assert!(!docs.session.is_read_only());
        assert_eq!(
            String::from_utf8_lossy(&docs.session.document().lines().next().unwrap().text),
            "Broken"
        );
        assert!(docs.session.undo());
        assert!(docs.session.is_read_only());
    }
}
