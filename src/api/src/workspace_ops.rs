use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

use hikari_document::{DocumentId, DocumentSession, SubtitleDocument, atomic_write};
use hikari_fonts::is_font_extension;
use hikari_hss::IncludeError;
use hikari_hss_compile::export::{ExportFormat, ExportLoss, ExportOptions, export_document};
use hikari_hss_compile::{
    CompileFailure, ProblemKind, compile_source_with_resolver, document_for_export,
};
use hikari_hss_session::HssBinding;
use hikari_override_tags::{TagName, TokenKind, tokenize_bytes};
use hikari_subtitle::{
    AttachmentKind, LineId, SharedLine, SubtitleFormat, attachments, decode_styles,
    style_raw_fields,
};
use hikari_tools::export_steps::fix_unknown_styles;
use hikari_tools::matrix_conversion::MatrixConversion;
use hikari_tools::resample::{
    Edges, ResampleOptions, change_resolution, fitting_edges, script_resolution,
};
use hikari_tools::script_resolution::Resolution;
use hikari_workspace::is_video_extension;
use serde_json::{Map, Value, json};

use crate::effects_ops::refusal_error;
use crate::file_ops::{
    KeptInFolder, check_write_place, granted_folder, may_read, open_in_a_tab, project_folder,
};
use crate::folder::{path_inside, reserved_on_windows, weakly_canonical};
use crate::host::{ApiHost, OpenDocumentOutcome, ProjectState, ReloadDocumentOutcome, StagedFile};
use crate::hss_patch_ops::{ConfinedIncludeResolver, DenyIncludeResolver};
use crate::operations::{can_see_document, resolve_document};
use crate::registry::{
    Api, ApiError, ApiResult, Caller, GrantedFolder, PROJECT_FOLDER_HANDLE, err_with, errors, fail,
    fail_with,
};

const DEFAULT_LIST_DEPTH: usize = 3;
const MAX_LIST_DEPTH: usize = 8;
const DEFAULT_LIST_LIMIT: usize = 200;
const MAX_LIST_LIMIT: usize = 500;
const MAX_SCAN_VISITS: usize = 4096;
const MAX_EXPORT_BYTES: usize = 32 * 1024 * 1024;
const MAX_RESAMPLE_SAMPLES: usize = 10;

const SUBTITLE_EXTENSIONS: [&str; 14] = [
    "hss", "ass", "ssa", "srt", "vtt", "sub", "txt", "mpl", "lrc", "krc", "qrc", "ttml", "ytt",
    "srv3",
];

const AUDIO_EXTENSIONS: [&str; 13] = [
    "wav", "mp3", "flac", "ogg", "opus", "m4a", "aac", "ac3", "eac3", "dts", "wma", "mka", "aiff",
];

fn bad_param(pointer: &str, why: &str) -> Box<ApiError> {
    err_with(
        errors::INVALID_PARAMS,
        format!("Parameter {pointer}: {why}."),
        json!({ "pointer": pointer }),
    )
}

fn format_name(format: SubtitleFormat) -> &'static str {
    match format {
        SubtitleFormat::Ass => "ass",
        SubtitleFormat::Srt => "srt",
        SubtitleFormat::TmPlayer => "tmplayer",
        SubtitleFormat::MicroDvd => "microdvd",
        SubtitleFormat::Mpl2 => "mpl2",
        SubtitleFormat::PlainText => "text",
    }
}

fn document_kind(session: &DocumentSession, plugin_format: Option<&str>) -> String {
    if HssBinding::of(session.document()).is_some() {
        return "hss".to_owned();
    }
    plugin_format
        .map(str::to_owned)
        .unwrap_or_else(|| format_name(session.document().parts().format).to_owned())
}

fn is_always_hidden_segment(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    lower == ".git"
        || lower == ".hikari"
        || lower == ".env"
        || lower.starts_with(".env.")
        || lower.ends_with(".key")
}

pub(crate) fn validate_relative_path(
    pointer: &str,
    raw: &str,
    allow_empty: bool,
    forbid_leading_dash: bool,
) -> Result<String, Box<ApiError>> {
    if raw.is_empty() {
        return if allow_empty {
            Ok(String::new())
        } else {
            Err(bad_param(pointer, "path must not be empty"))
        };
    }
    if forbid_leading_dash && raw.starts_with('-') {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{raw}\" starts with '-', which is refused to prevent option injection."),
            json!({ "path": raw, "reason": "option_injection" }),
        ));
    }
    if raw.starts_with('/')
        || raw.ends_with('/')
        || raw.starts_with('\\')
        || raw.contains('\\')
        || raw.contains('\0')
        || raw.chars().any(char::is_control)
        || (raw.len() >= 2 && raw.as_bytes()[0].is_ascii_alphabetic() && raw.as_bytes()[1] == b':')
    {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("\"{raw}\" must be a relative path inside the confined folder."),
            json!({ "path": raw, "reason": "outside_workspace" }),
        ));
    }
    for seg in raw.split('/') {
        if seg.is_empty()
            || seg == "."
            || seg == ".."
            || seg.ends_with('.')
            || seg.ends_with(' ')
            || reserved_on_windows(seg)
            || is_always_hidden_segment(seg)
        {
            return Err(err_with(
                errors::NOT_GRANTED,
                format!("\"{raw}\" contains a disallowed path segment."),
                json!({ "path": raw, "reason": "path_traversal" }),
            ));
        }
    }
    Ok(raw.to_owned())
}

pub(crate) fn reject_symlink_components(root: &Path, relative: &str) -> Result<(), Box<ApiError>> {
    let canon_root = fs::canonicalize(root).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            "The workspace folder does not exist.",
            json!({ "reason": "missing_folder" }),
        )
    })?;
    let mut cursor = canon_root;
    for seg in relative.split('/').filter(|s| !s.is_empty()) {
        cursor.push(seg);
        match fs::symlink_metadata(&cursor) {
            Ok(meta) if meta.file_type().is_symlink() => {
                return Err(err_with(
                    errors::NOT_GRANTED,
                    format!("\"{relative}\" traverses a symbolic link, which is refused."),
                    json!({ "path": relative, "reason": "symlink" }),
                ));
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => break,
            Err(_) => {
                return Err(err_with(
                    errors::NOT_GRANTED,
                    format!("\"{relative}\" could not be verified safely."),
                    json!({ "path": relative, "reason": "unverifiable" }),
                ));
            }
        }
    }
    Ok(())
}

fn canonical_or_raw(path: &str) -> PathBuf {
    let p = Path::new(path);
    weakly_canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

fn visible_project_state(host: &ApiHost<'_>, caller: &Caller) -> Option<ProjectState> {
    if !caller.project.is_empty() {
        let caller_canon = canonical_or_raw(&caller.project);
        if let Some(state) = host.project.and_then(|p| p.project())
            && canonical_or_raw(&state.root) == caller_canon
        {
            return Some(state);
        }
        let name = Path::new(&caller.project)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| caller.project.clone());
        return Some(ProjectState {
            name,
            root: caller.project.clone(),
            trusted: false,
        });
    }
    if caller.reviewed {
        return None;
    }
    host.project.and_then(|p| p.project())
}

fn can_view_tab(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    id: DocumentId,
    path: Option<&str>,
) -> bool {
    let Some(docs) = host.documents.as_deref() else {
        return false;
    };
    if can_see_document(caller, docs, id) {
        return true;
    }
    let Some(path) = path else {
        return false;
    };
    may_read(api, host, caller, Path::new(path))
}

fn file_category(path: &Path) -> &'static str {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return "other";
    };
    let lower = ext.to_ascii_lowercase();
    if SUBTITLE_EXTENSIONS.contains(&lower.as_str()) {
        "subtitle"
    } else if is_video_extension(&lower) {
        "video"
    } else if AUDIO_EXTENSIONS.contains(&lower.as_str()) {
        "audio"
    } else if is_font_extension(&lower) {
        "font"
    } else {
        "other"
    }
}

fn is_subtitle_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| SUBTITLE_EXTENSIONS.contains(&ext.to_ascii_lowercase().as_str()))
}

fn safe_media_path(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    path: Option<String>,
) -> Option<String> {
    let path = path?;
    if !caller.reviewed {
        return Some(path);
    }
    let p = Path::new(&path);
    if !p.is_absolute() || may_read(api, host, caller, p) {
        return Some(path);
    }
    p.file_name().map(|n| n.to_string_lossy().into_owned())
}

pub(crate) fn op_project_status(api: &Api, host: &ApiHost<'_>, caller: &Caller) -> ApiResult {
    let project = visible_project_state(host, caller);
    let project_json = project.as_ref().map(|p| {
        json!({
            "name": p.name,
            "root": p.root,
            "trusted": p.trusted,
        })
    });

    let mut tabs = Vec::new();
    let mut active_doc: Option<DocumentId> = None;
    if let Some(docs) = host.documents.as_deref() {
        let target_id = docs.editing_target();
        for doc in docs.documents() {
            if !can_view_tab(api, host, caller, doc.id, doc.path.as_deref()) {
                continue;
            }
            let Some(session) = docs.session(doc.id) else {
                continue;
            };
            let is_active = target_id == Some(doc.id);
            if is_active {
                active_doc = Some(doc.id);
            }
            let is_ref = session.is_protected() || docs.reference() == Some(doc.id);
            tabs.push(json!({
                "id": doc.id.0,
                "title": doc.title,
                "path": doc.path.map(Value::from).unwrap_or(Value::Null),
                "kind": document_kind(session, doc.plugin_format.as_deref()),
                "dirty": session.is_dirty(),
                "active": is_active,
                "reference": is_ref,
                "readOnly": session.is_read_only() || is_ref,
                "revision": session.revision(),
            }));
        }
    }

    let mut video_obj = Map::new();
    let mut audio_obj = Map::new();
    let mut keyframes_count: Option<usize> = None;
    if let Some(media) = host.media.as_deref() {
        let video_open = media.video_open();
        video_obj.insert("open".to_owned(), Value::Bool(video_open));
        if video_open {
            if let Some(path) = safe_media_path(api, host, caller, media.video_path()) {
                video_obj.insert("path".to_owned(), Value::String(path));
            }
            let (w, h) = media.video_size();
            if w > 0 && h > 0 {
                video_obj.insert("width".to_owned(), Value::from(w));
                video_obj.insert("height".to_owned(), Value::from(h));
            }
            if let Some(fps) = media.video_fps() {
                video_obj.insert("fps".to_owned(), json!(fps));
            }
            if let Some(frames) = media.video_frame_count() {
                video_obj.insert("frameCount".to_owned(), Value::from(frames));
            }
            if let Some(dur) = media.video_duration_ms().filter(|&d| d >= 0) {
                video_obj.insert("durationMs".to_owned(), Value::from(dur));
            }
        }
        let audio_open = media.audio_open();
        audio_obj.insert("open".to_owned(), Value::Bool(audio_open));
        if audio_open {
            if let Some(path) = safe_media_path(api, host, caller, media.audio_path()) {
                audio_obj.insert("path".to_owned(), Value::String(path));
            }
            if let Some(info) = media.audio_info() {
                audio_obj.insert("ready".to_owned(), Value::Bool(info.ready));
                audio_obj.insert("sampleRate".to_owned(), Value::from(info.sample_rate));
                audio_obj.insert("channels".to_owned(), Value::from(info.channels));
                if info.duration_ms >= 0 {
                    audio_obj.insert("durationMs".to_owned(), Value::from(info.duration_ms));
                }
            }
        }
        if let Some(kf) = media.keyframes() {
            keyframes_count = Some(kf.len());
        }
    } else {
        video_obj.insert("open".to_owned(), Value::Bool(false));
        audio_obj.insert("open".to_owned(), Value::Bool(false));
    }
    let mut media_obj = Map::new();
    media_obj.insert("video".to_owned(), Value::Object(video_obj));
    media_obj.insert("audio".to_owned(), Value::Object(audio_obj));
    if let Some(count) = keyframes_count {
        media_obj.insert("keyframesCount".to_owned(), Value::from(count as u64));
    }

    let mut project_font_folders = Vec::new();
    if let (Some(fonts), Some(proj)) = (host.fonts, project.as_ref())
        && let Ok(canon_root) = fs::canonicalize(&proj.root)
    {
        let folder = GrantedFolder {
            handle: PROJECT_FOLDER_HANDLE.to_owned(),
            name: proj.name.clone(),
            path: proj.root.clone(),
            writable: false,
        };
        let kept = KeptInFolder::new(host, caller, &folder);
        for dir in fonts.project_font_folders(active_doc) {
            if let Ok(canon_dir) = fs::canonicalize(&dir)
                && let Ok(rel) = canon_dir.strip_prefix(&canon_root)
            {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                let allowed = !rel_str.is_empty()
                    && !rel_str.split('/').any(is_always_hidden_segment)
                    && kept
                        .as_ref()
                        .is_none_or(|k| k.check(&rel_str, &canon_dir, true).is_ok());
                if allowed {
                    project_font_folders.push(rel_str);
                }
            }
        }
    }

    let mut attached_fonts = Vec::new();
    if let (Some(docs), Some(id)) = (host.documents.as_deref(), active_doc)
        && let Some(session) = docs.session(id)
    {
        for item in attachments(session.document().parts()) {
            if item.kind == AttachmentKind::Font {
                attached_fonts.push(String::from_utf8_lossy(&item.name).into_owned());
            }
        }
    }

    let granted_folders: Vec<Value> = api
        .caller_grants(&caller.id)
        .into_iter()
        .flat_map(|g| g.folders.iter().cloned())
        .chain(project_folder(host, caller))
        .map(|folder| {
            json!({
                "folder": folder.handle,
                "name": folder.name,
                "access": if folder.writable { "write" } else { "read" },
            })
        })
        .collect();

    Ok(json!({
        "project": project_json,
        "activeDocument": active_doc.map(|d| Value::from(d.0)).unwrap_or(Value::Null),
        "tabs": tabs,
        "media": Value::Object(media_obj),
        "fonts": {
            "projectFolders": project_font_folders,
            "attached": attached_fonts,
        },
        "grantedFolders": granted_folders,
    }))
}

struct ListScan<'a, 'h> {
    api: &'a Api,
    host: &'a ApiHost<'h>,
    caller: &'a Caller,
    canon_root: &'a Path,
    kept: Option<&'a KeptInFolder<'a>>,
    extensions: Option<&'a HashSet<String>>,
    include_directories: bool,
    max_depth: usize,
    limit: usize,
    visits: usize,
    truncated: bool,
    entries: Vec<Value>,
}

impl ListScan<'_, '_> {
    fn walk(&mut self, dir: &Path, rel_prefix: &str, depth: usize) {
        if self.truncated || depth > self.max_depth {
            return;
        }
        let Ok(read_dir) = fs::read_dir(dir) else {
            return;
        };
        let mut children: Vec<(String, PathBuf, fs::FileType)> = Vec::new();
        for entry_res in read_dir {
            let Ok(entry) = entry_res else {
                continue;
            };
            let Ok(name) = entry.file_name().into_string() else {
                continue;
            };
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            children.push((name, entry.path(), ft));
        }
        children.sort_by(|a, b| a.0.cmp(&b.0));

        for (name, child_path, ft) in children {
            if self.truncated {
                return;
            }
            if self.visits >= MAX_SCAN_VISITS {
                self.truncated = true;
                return;
            }
            self.visits += 1;
            if is_always_hidden_segment(&name) || ft.is_symlink() {
                continue;
            }
            let entry_rel = if rel_prefix.is_empty() {
                name
            } else {
                format!("{rel_prefix}/{name}")
            };
            let is_dir = ft.is_dir();
            if !is_dir && !ft.is_file() {
                continue;
            }
            let Ok(canon_child) = fs::canonicalize(&child_path) else {
                continue;
            };
            if !canon_child.starts_with(self.canon_root) {
                continue;
            }
            if let Some(kept) = self.kept
                && kept.check(&entry_rel, &canon_child, is_dir).is_err()
            {
                continue;
            }
            if is_dir {
                if self.include_directories && self.extensions.is_none() {
                    if self.entries.len() >= self.limit {
                        self.truncated = true;
                        return;
                    }
                    self.entries.push(json!({
                        "path": entry_rel,
                        "kind": "directory",
                    }));
                }
                if depth < self.max_depth {
                    self.walk(&canon_child, &entry_rel, depth + 1);
                }
                continue;
            }
            if !may_read(self.api, self.host, self.caller, &canon_child) {
                continue;
            }
            if let Some(exts) = self.extensions {
                let matches = canon_child
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| exts.contains(&e.to_ascii_lowercase()));
                if !matches {
                    continue;
                }
            }
            if self.entries.len() >= self.limit {
                self.truncated = true;
                return;
            }
            let size = fs::symlink_metadata(&canon_child)
                .map(|m| m.len())
                .unwrap_or(0);
            self.entries.push(json!({
                "path": entry_rel,
                "kind": "file",
                "category": file_category(&canon_child),
                "size": size,
            }));
        }
    }
}

pub(crate) fn op_project_list_files(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if params.get("folder").is_none()
        && host.project.is_none()
        && caller.project.is_empty()
        && api
            .caller_grants(&caller.id)
            .is_none_or(|g| g.folders.is_empty())
    {
        return fail(
            errors::UNAVAILABLE,
            "No project or granted folder is available on this host.",
        );
    }
    let folder_handle = params
        .get("folder")
        .and_then(Value::as_str)
        .unwrap_or(PROJECT_FOLDER_HANDLE);
    let folder = granted_folder(api, host, caller, folder_handle)?;
    let raw_path = params.get("path").and_then(Value::as_str).unwrap_or("");
    let clean_rel = validate_relative_path("/path", raw_path, true, false)?;
    let root = Path::new(&folder.path);
    reject_symlink_components(root, &clean_rel)?;
    let start_real = path_inside(root, &clean_rel).map_err(|why| {
        err_with(
            errors::NOT_GRANTED,
            format!("\"{clean_rel}\": {why}."),
            json!({ "path": clean_rel }),
        )
    })?;
    let canon_root = fs::canonicalize(root).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            "The workspace folder does not exist.",
            json!({ "folder": folder_handle }),
        )
    })?;
    let kept = KeptInFolder::new(host, caller, &folder);
    if let Some(kept) = &kept {
        kept.check(&clean_rel, &start_real, true)?;
    }
    let meta = fs::symlink_metadata(&start_real).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{clean_rel}\" does not exist."),
            json!({ "path": clean_rel }),
        )
    })?;
    if meta.file_type().is_symlink() || !meta.is_dir() {
        return fail_with(
            errors::NOT_FOUND,
            format!("\"{clean_rel}\" is not a directory."),
            json!({ "path": clean_rel }),
        );
    }

    let max_depth = params
        .get("maxDepth")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, MAX_LIST_DEPTH))
        .unwrap_or(DEFAULT_LIST_DEPTH);
    let limit = params
        .get("limit")
        .and_then(Value::as_u64)
        .map(|v| (v as usize).clamp(1, MAX_LIST_LIMIT))
        .unwrap_or(DEFAULT_LIST_LIMIT);
    let include_directories = params
        .get("includeDirectories")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let extensions = params
        .get("extensions")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(|s| s.trim().trim_start_matches('.').to_ascii_lowercase())
                .filter(|s| !s.is_empty())
                .collect::<HashSet<String>>()
        })
        .filter(|set| !set.is_empty());

    let mut scan = ListScan {
        api,
        host,
        caller,
        canon_root: &canon_root,
        kept: kept.as_ref(),
        extensions: extensions.as_ref(),
        include_directories,
        max_depth,
        limit,
        visits: 0,
        truncated: false,
        entries: Vec::new(),
    };
    scan.walk(&start_real, &clean_rel, 1);

    Ok(json!({
        "folder": folder.handle,
        "path": clean_rel,
        "entries": scan.entries,
        "truncated": scan.truncated,
    }))
}

pub(crate) fn op_project_open_document(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let doc_param = params.get("document").and_then(Value::as_u64);
    let path_param = params.get("path").and_then(Value::as_str);
    match (doc_param, path_param) {
        (Some(raw_id), None) => {
            if params.get("folder").is_some() {
                return Err(bad_param("/folder", "cannot be combined with document"));
            }
            let id = DocumentId(raw_id);
            let tab_path = {
                let Some(docs) = host.documents.as_deref() else {
                    return fail(errors::UNAVAILABLE, "No documents are available.");
                };
                if docs.session(id).is_none() {
                    return fail_with(
                        errors::NOT_FOUND,
                        format!("No open Document has id {raw_id}."),
                        json!({ "document": raw_id }),
                    );
                }
                let path = docs.path(id);
                if !can_view_tab(api, host, caller, id, path.as_deref()) {
                    return fail_with(
                        errors::NOT_GRANTED,
                        "Only the active Document, attached Documents, or Documents inside the granted project may be activated.",
                        json!({ "document": raw_id }),
                    );
                }
                path
            };
            let Some(workspace) = host.workspace.as_deref_mut() else {
                return fail(
                    errors::UNAVAILABLE,
                    "Workspace tab control is not available.",
                );
            };
            if !workspace.activate_document(id) {
                return fail_with(
                    errors::REFUSED,
                    format!("Could not activate Document {raw_id}."),
                    json!({ "document": raw_id }),
                );
            }
            Ok(json!({
                "opened": true,
                "alreadyOpen": true,
                "queued": false,
                "document": id.0,
                "path": tab_path.map(Value::from).unwrap_or(Value::Null),
            }))
        }
        (None, Some(raw_path)) => {
            let folder_handle = params
                .get("folder")
                .and_then(Value::as_str)
                .unwrap_or(PROJECT_FOLDER_HANDLE);
            let folder = granted_folder(api, host, caller, folder_handle)?;
            let clean_rel = validate_relative_path("/path", raw_path, false, false)?;
            let root = Path::new(&folder.path);
            reject_symlink_components(root, &clean_rel)?;
            let real = path_inside(root, &clean_rel).map_err(|why| {
                err_with(
                    errors::NOT_GRANTED,
                    format!("\"{clean_rel}\": {why}."),
                    json!({ "path": clean_rel }),
                )
            })?;
            let meta = fs::symlink_metadata(&real).map_err(|_| {
                err_with(
                    errors::NOT_FOUND,
                    format!("\"{clean_rel}\" does not exist."),
                    json!({ "path": clean_rel }),
                )
            })?;
            if meta.file_type().is_symlink() {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!("\"{clean_rel}\" is a symbolic link, which is refused."),
                    json!({ "path": clean_rel, "reason": "symlink" }),
                );
            }
            if !meta.file_type().is_file() {
                return fail_with(
                    errors::REFUSED,
                    format!("\"{clean_rel}\" is not a regular file."),
                    json!({ "path": clean_rel, "reason": "not_regular_file" }),
                );
            }
            if let Some(kept) = KeptInFolder::new(host, caller, &folder) {
                kept.check(&clean_rel, &real, false)?;
            }
            if !may_read(api, host, caller, &real) {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!("\"{clean_rel}\" is not readable by this caller."),
                    json!({ "path": clean_rel }),
                );
            }
            if !is_subtitle_path(&real) {
                return fail_with(
                    errors::REFUSED,
                    format!("\"{clean_rel}\" does not have a supported subtitle file extension."),
                    json!({ "path": clean_rel, "reason": "unsupported_extension" }),
                );
            }

            let existing_id = host.documents.as_deref().and_then(|docs| {
                docs.documents().into_iter().find_map(|doc| {
                    let open_path = doc.path.as_deref()?;
                    (canonical_or_raw(open_path) == real).then_some(doc.id)
                })
            });
            let Some(workspace) = host.workspace.as_deref_mut() else {
                return fail(
                    errors::UNAVAILABLE,
                    "Workspace document opening is not available.",
                );
            };
            if let Some(existing) = existing_id {
                if !workspace.activate_document(existing) {
                    return fail_with(
                        errors::REFUSED,
                        format!("Could not activate already-open Document {}.", existing.0),
                        json!({ "document": existing.0 }),
                    );
                }
                return Ok(json!({
                    "opened": true,
                    "alreadyOpen": true,
                    "queued": false,
                    "document": existing.0,
                    "path": clean_rel,
                }));
            }
            match workspace.open_file(&real) {
                OpenDocumentOutcome::Opened {
                    document,
                    already_open,
                } => Ok(json!({
                    "opened": true,
                    "alreadyOpen": already_open,
                    "queued": false,
                    "document": document.0,
                    "path": clean_rel,
                })),
                OpenDocumentOutcome::Queued { .. } => Ok(json!({
                    "opened": false,
                    "alreadyOpen": false,
                    "queued": true,
                    "document": Value::Null,
                    "path": clean_rel,
                })),
                OpenDocumentOutcome::Failed(reason) => fail_with(
                    errors::REFUSED,
                    reason,
                    json!({ "path": clean_rel, "reason": "open_failed" }),
                ),
            }
        }
        _ => Err(bad_param(
            "",
            "provide either document (already open) or path (relative subtitle file), not both",
        )),
    }
}

fn diff_resample_documents(
    before: &SubtitleDocument,
    after: &SubtitleDocument,
) -> (usize, usize, Vec<Value>) {
    let before_styles = decode_styles(before);
    let after_styles = decode_styles(after);
    let styles_changed = before_styles
        .iter()
        .zip(after_styles.iter())
        .filter(|(a, b)| style_raw_fields(a) != style_raw_fields(b))
        .count();

    let mut lines_changed = 0usize;
    let mut samples = Vec::new();
    for (idx, (a, b)) in before.lines().zip(after.lines()).enumerate() {
        let changed = a.text != b.text
            || a.translation() != b.translation()
            || a.margin_left.value != b.margin_left.value
            || a.margin_right.value != b.margin_right.value
            || a.margin_vertical.value != b.margin_vertical.value;
        if !changed {
            continue;
        }
        lines_changed += 1;
        if samples.len() < MAX_RESAMPLE_SAMPLES {
            let (before_text, after_text) = if !a.translation().is_empty() {
                (
                    String::from_utf8_lossy(a.translation()).into_owned(),
                    String::from_utf8_lossy(b.translation()).into_owned(),
                )
            } else {
                (
                    String::from_utf8_lossy(&a.text).into_owned(),
                    String::from_utf8_lossy(&b.text).into_owned(),
                )
            };
            samples.push(json!({
                "line": a.id.0,
                "row": (idx + 1) as u64,
                "beforeText": before_text,
                "afterText": after_text,
            }));
        }
    }
    (styles_changed, lines_changed, samples)
}

pub(crate) fn op_document_resample(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let target_width = params["width"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| bad_param("/width", "must be a positive integer"))?;
    let target_height = params["height"]
        .as_i64()
        .and_then(|v| i32::try_from(v).ok())
        .ok_or_else(|| bad_param("/height", "must be a positive integer"))?;
    let to = Resolution {
        width: target_width,
        height: target_height,
    };

    let do_resample = params
        .get("resample")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let adjust_rotations = params
        .get("adjustRotations")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let step_name = params
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Resample resolution")
        .to_owned();

    let layout = match (
        params.get("layoutWidth").and_then(Value::as_i64),
        params.get("layoutHeight").and_then(Value::as_i64),
    ) {
        (Some(w), Some(h)) => Some(Resolution {
            width: w as i32,
            height: h as i32,
        }),
        (None, None) => None,
        _ => {
            return Err(bad_param(
                "/layoutWidth",
                "layoutWidth and layoutHeight must be provided together",
            ));
        }
    };

    let frame_height = host
        .media
        .as_deref()
        .filter(|m| m.video_open())
        .map(|m| m.video_size().1 as i32)
        .unwrap_or(0);

    let (id, current_rev, before_doc, is_reference) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        let session = docs.session(id).unwrap();
        let rev = session.revision();
        if let Some(expected) = params.get("revision").and_then(Value::as_u64)
            && expected != rev
        {
            return fail_with(
                errors::STALE_REVISION,
                format!("Document revision is {rev}, not {expected}."),
                json!({ "expected": expected, "actual": rev }),
            );
        }
        (
            id,
            rev,
            session.document().clone(),
            session.is_protected() || docs.reference() == Some(id),
        )
    };
    if !dry_run && is_reference {
        return fail_with(
            errors::PROTECTED,
            "The reference Document is read-only.",
            json!({ "document": id.0 }),
        );
    }

    let detected_from = script_resolution(&before_doc);
    let from = Resolution {
        width: params
            .get("fromWidth")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or(detected_from.width),
        height: params
            .get("fromHeight")
            .and_then(Value::as_i64)
            .map(|v| v as i32)
            .unwrap_or(detected_from.height),
    };

    let aspect_mode = params.get("aspectMode").and_then(Value::as_str);
    let mut stretch = params
        .get("stretch")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let edges = if let Some(b) = params.get("borders").and_then(Value::as_object) {
        Edges {
            left: b.get("left").and_then(Value::as_i64).unwrap_or(0) as i32,
            right: b.get("right").and_then(Value::as_i64).unwrap_or(0) as i32,
            top: b.get("top").and_then(Value::as_i64).unwrap_or(0) as i32,
            bottom: b.get("bottom").and_then(Value::as_i64).unwrap_or(0) as i32,
        }
    } else {
        match aspect_mode {
            Some("add_borders") => fitting_edges(from, to, false),
            Some("crop") => fitting_edges(from, to, true),
            Some("stretch") => {
                stretch = true;
                Edges::default()
            }
            _ => Edges::default(),
        }
    };

    let edged_w = i64::from(from.width) + i64::from(edges.left) + i64::from(edges.right);
    let edged_h = i64::from(from.height) + i64::from(edges.top) + i64::from(edges.bottom);
    if edged_w < 1 || edged_h < 1 || edged_w > i64::from(i32::MAX) || edged_h > i64::from(i32::MAX)
    {
        return Err(bad_param(
            "/borders",
            "effective source resolution after borders must be within valid 1..=i32::MAX bounds",
        ));
    }

    let current_matrix = before_doc
        .script_info(b"YCbCr Matrix")
        .and_then(|w| std::str::from_utf8(w).ok())
        .map(str::to_owned);
    let requested_matrix = params.get("matrix").and_then(Value::as_str).unwrap_or("");
    let effective_matrix = if do_resample && !requested_matrix.is_empty() {
        let Some(cur) = current_matrix.as_deref() else {
            return fail_with(
                errors::REFUSED,
                "Document has no YCbCr Matrix header to convert from.",
                json!({ "reason": "missing_matrix" }),
            );
        };
        if cur == requested_matrix {
            String::new()
        } else {
            if MatrixConversion::between(cur, requested_matrix).is_none() {
                return fail_with(
                    errors::REFUSED,
                    format!(
                        "Cannot convert YCbCr Matrix from \"{cur}\" to \"{requested_matrix}\"."
                    ),
                    json!({ "reason": "unsupported_matrix" }),
                );
            }
            requested_matrix.to_owned()
        }
    } else {
        String::new()
    };

    let mut preview_session = DocumentSession::new(before_doc.clone(), false);
    let mut unscaled_warnings: Vec<Value> = Vec::new();
    let mut unadjusted_rotations: Vec<u64> = Vec::new();
    {
        let mut on_unscaled = |row: i32, value: &str, tag: &str| {
            unscaled_warnings.push(json!({
                "row": row as u64,
                "value": value,
                "tag": tag,
            }));
        };
        let mut on_unadjusted = |row: i32| {
            unadjusted_rotations.push(row as u64);
        };
        let opts = ResampleOptions {
            stretch,
            edges,
            matrix: effective_matrix.clone(),
            adjust_rotations,
            frame_height,
            unscaled: Some(&mut on_unscaled),
            unadjusted: Some(&mut on_unadjusted),
            layout,
            ..ResampleOptions::default()
        };
        if let Err(refusal) = change_resolution(&mut preview_session, from, to, do_resample, opts) {
            return refusal_error(refusal, &preview_session);
        }
    }

    let (styles_changed, lines_changed, sample_changes) =
        diff_resample_documents(&before_doc, preview_session.document());
    let scale_x = to.width as f64 / edged_w as f64;
    let scale_y = to.height as f64 / edged_h as f64;

    let to_matrix = if !effective_matrix.is_empty() {
        Some(effective_matrix.clone())
    } else {
        current_matrix.clone()
    };

    let build_result = |revision: u64, applied: bool| -> Value {
        let mut from_obj = json!({ "width": from.width, "height": from.height });
        if let Some(m) = &current_matrix {
            from_obj["matrix"] = json!(m);
        }
        let mut to_obj = json!({ "width": to.width, "height": to.height });
        if let Some(m) = &to_matrix {
            to_obj["matrix"] = json!(m);
        }
        json!({
            "document": id.0,
            "revision": revision,
            "applied": applied,
            "dryRun": dry_run,
            "from": from_obj,
            "to": to_obj,
            "scaleX": scale_x,
            "scaleY": scale_y,
            "borders": {
                "left": edges.left,
                "right": edges.right,
                "top": edges.top,
                "bottom": edges.bottom,
            },
            "stylesChanged": styles_changed,
            "linesChanged": lines_changed,
            "sampleChanges": sample_changes,
            "unscaledWarnings": unscaled_warnings,
            "unadjustedRotations": unadjusted_rotations,
        })
    };

    if dry_run {
        return Ok(build_result(current_rev, false));
    }

    let new_rev = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(id) else {
            return fail(errors::NOT_FOUND, "The Document was closed.");
        };
        let before_for_review = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        let opts = ResampleOptions {
            stretch,
            edges,
            matrix: effective_matrix,
            adjust_rotations,
            frame_height,
            layout,
            ..ResampleOptions::default()
        };
        if let Err(refusal) = change_resolution(session, from, to, do_resample, opts) {
            return refusal_error(refusal, session);
        }
        if caller.reviewed
            && let (Some(review), Some(before_ref)) =
                (host.review.as_deref_mut(), before_for_review.as_ref())
        {
            review.record_document_edit(
                id,
                &caller.id,
                &caller.label,
                &step_name,
                before_ref,
                previous,
                session,
            );
        }
        let rev = session.revision();
        docs.committed(id);
        rev
    };

    api.document_changed(host, id);
    Ok(build_result(new_rev, true))
}

fn strip_override_blocks(input: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len());
    let mut i = 0;
    while i < input.len() {
        if input[i] == b'{'
            && let Some(close) = input[i + 1..].iter().position(|&b| b == b'}')
        {
            i = i + 1 + close + 1;
            continue;
        }
        out.push(input[i]);
        i += 1;
    }
    out
}

fn starts_drawing(scale: &[u8]) -> bool {
    scale
        .iter()
        .find(|b| !matches!(b, b' ' | b'\t' | b'+' | b'0'))
        .is_some_and(u8::is_ascii_digit)
}

fn strip_tags_and_drawings(text: &[u8]) -> (Vec<u8>, bool) {
    let mut out = Vec::with_capacity(text.len());
    let (mut drawing, mut had_drawing) = (false, false);
    for token in tokenize_bytes(text) {
        match token.kind {
            TokenKind::Tag {
                name: TagName::P,
                value_span,
                ..
            } => {
                drawing = starts_drawing(value_span.as_bytes(text));
                had_drawing |= drawing;
            }
            TokenKind::PlainText if !drawing => out.extend_from_slice(token.span.as_bytes(text)),
            _ => {}
        }
    }
    (out, had_drawing)
}

fn is_blank_bytes(bytes: &[u8]) -> bool {
    bytes.iter().all(|b| b.is_ascii_whitespace())
}

fn format_matches_extension(format: ExportFormat, path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    match format {
        ExportFormat::Ass => lower == "ass",
        ExportFormat::Srt => lower == "srt",
        ExportFormat::WebVtt => lower == "vtt",
        ExportFormat::Ttml => lower == "ttml",
        ExportFormat::Srv3 => matches!(lower.as_str(), "srv3" | "ytt"),
        _ => false,
    }
}

fn loss_names(bits: u32) -> Vec<&'static str> {
    const ALL: [(ExportLoss, &str); 14] = [
        (ExportLoss::Drawing, "drawing"),
        (ExportLoss::Clip, "clip"),
        (ExportLoss::Transform, "transform"),
        (ExportLoss::Movement, "movement"),
        (ExportLoss::Fade, "fade"),
        (ExportLoss::Rotation, "rotation"),
        (ExportLoss::Font, "font"),
        (ExportLoss::Outline, "outline"),
        (ExportLoss::Colour, "colour"),
        (ExportLoss::Formatting, "formatting"),
        (ExportLoss::Position, "position"),
        (ExportLoss::Karaoke, "karaoke"),
        (ExportLoss::Effect, "effect"),
        (ExportLoss::Merged, "merged"),
    ];
    ALL.iter()
        .filter(|(loss, _)| (bits & loss.bit()) != 0)
        .map(|(_, name)| *name)
        .collect()
}

pub(crate) fn op_document_export(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let format_str = params["format"].as_str().unwrap_or_default();
    let export_format = match format_str {
        "ass" => ExportFormat::Ass,
        "srt" => ExportFormat::Srt,
        "vtt" => ExportFormat::WebVtt,
        "ttml" => ExportFormat::Ttml,
        "srv3" => ExportFormat::Srv3,
        _ => {
            return Err(bad_param(
                "/format",
                "expected one of ass, srt, vtt, ttml, srv3",
            ));
        }
    };
    let raw_path = params["path"].as_str().unwrap_or_default();
    let clean_rel = validate_relative_path("/path", raw_path, false, false)?;
    let folder_handle = params
        .get("folder")
        .and_then(Value::as_str)
        .unwrap_or(PROJECT_FOLDER_HANDLE);
    let overwrite = params
        .get("overwrite")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let folder = granted_folder(api, host, caller, folder_handle)?;
    if !dry_run && !folder.writable {
        return fail_with(
            errors::NOT_GRANTED,
            format!("Folder \"{}\" was granted for reading only.", folder.handle),
            json!({ "folder": folder.handle }),
        );
    }
    let root = Path::new(&folder.path);
    reject_symlink_components(root, &clean_rel)?;
    let real = path_inside(root, &clean_rel).map_err(|why| {
        err_with(
            errors::NOT_GRANTED,
            format!("\"{clean_rel}\": {why}."),
            json!({ "path": clean_rel }),
        )
    })?;
    if !format_matches_extension(export_format, &real) {
        return Err(bad_param(
            "/path",
            &format!("output file extension must match format \"{format_str}\""),
        ));
    }
    if let Some(kept) = KeptInFolder::new(host, caller, &folder) {
        kept.check(&clean_rel, &real, false)?;
    }
    let real_str = real.to_string_lossy().into_owned();
    check_write_place(host, caller, &real_str, &clean_rel)?;
    if !dry_run && open_in_a_tab(host, &real_str) {
        return fail_with(
            errors::REFUSED,
            format!("\"{clean_rel}\" is open in a tab; save or close it before exporting over it."),
            json!({ "path": clean_rel, "reason": "open_document" }),
        );
    }

    let mut exists_on_disk = false;
    match fs::symlink_metadata(&real) {
        Ok(meta) => {
            if meta.file_type().is_symlink() {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!("\"{clean_rel}\" is a symbolic link, which is refused."),
                    json!({ "path": clean_rel, "reason": "symlink" }),
                );
            }
            if meta.is_dir() {
                return fail_with(
                    errors::REFUSED,
                    format!("\"{clean_rel}\" is a directory."),
                    json!({ "path": clean_rel, "reason": "folder" }),
                );
            }
            if !meta.file_type().is_file() {
                return fail_with(
                    errors::REFUSED,
                    format!("\"{clean_rel}\" is not a regular file."),
                    json!({ "path": clean_rel, "reason": "not_regular_file" }),
                );
            }
            exists_on_disk = true;
        }
        Err(e) if e.kind() == ErrorKind::NotFound => {}
        Err(_) => {
            return fail_with(
                errors::REFUSED,
                format!("\"{clean_rel}\" could not be inspected."),
                json!({ "path": clean_rel }),
            );
        }
    }
    let exists_staged = host
        .review
        .as_deref()
        .filter(|_| caller.reviewed)
        .and_then(|r| r.staged(&real_str))
        .is_some();
    let exists = exists_on_disk || exists_staged;
    if !dry_run && exists && !overwrite {
        return fail_with(
            errors::REFUSED,
            format!("\"{clean_rel}\" already exists; pass overwrite: true to replace it."),
            json!({ "path": clean_rel, "reason": "exists" }),
        );
    }

    let filters = params.get("filters").and_then(Value::as_object);
    let filter_bool = |key: &str, default: bool| -> bool {
        filters
            .and_then(|f| f.get(key))
            .and_then(Value::as_bool)
            .unwrap_or(default)
    };
    let strip_comments = filter_bool("stripComments", false);
    let strip_empty = filter_bool("stripEmpty", false);
    let strip_tags = filter_bool("stripTags", false);
    let fix_styles = filter_bool("fixStyles", false);
    let forced_only = filter_bool("forcedOnly", false);
    let no_sdh = filter_bool("noSdh", false);

    let line_ids = filters
        .and_then(|f| f.get("lineIds"))
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_u64)
                .map(LineId)
                .collect::<BTreeSet<LineId>>()
        });

    let mut export_opts = ExportOptions {
        lines: line_ids,
        merge_overlaps: filter_bool("mergeOverlaps", false),
        srt_font_colour: filter_bool("srtFontColour", false),
        srt_alignment_tags: filter_bool("srtAlignmentTags", true),
        vtt_positions: filter_bool("vttPositions", true),
        vtt_styles: filter_bool("vttStyles", true),
        vtt_karaoke: filter_bool("vttKaraoke", false),
        vtt_notes: filter_bool("vttNotes", false),
        ..ExportOptions::default()
    };

    let (id, doc_snapshot, doc_path, project_root) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        let session = docs.session(id).unwrap();
        let path = docs.path(id).map(PathBuf::from);
        let proj = visible_project_state(host, caller).map(|p| PathBuf::from(p.root));
        (id, session.document().clone(), path, proj)
    };

    let mut warnings: Vec<String> = Vec::new();
    let mut working_doc = if let Some(binding) = HssBinding::of(&doc_snapshot) {
        let encoded = binding.encode(&doc_snapshot).map_err(|_| {
            err_with(
                errors::REFUSED,
                "The .hss document cannot be encoded in its current state.",
                json!({ "document": id.0, "reason": "not_saveable" }),
            )
        })?;
        let compiled = match doc_path.as_deref() {
            Some(path) => {
                let resolver = ConfinedIncludeResolver::build(
                    api,
                    host,
                    caller,
                    &encoded.bytes,
                    path,
                    project_root.as_deref(),
                );
                compile_source_with_resolver(
                    &encoded.bytes,
                    path,
                    &real,
                    Some(&resolver),
                    forced_only,
                    no_sdh,
                    env!("CARGO_PKG_VERSION"),
                )
            }
            None => compile_source_with_resolver(
                &encoded.bytes,
                Path::new("untitled.hss"),
                &real,
                Some(&DenyIncludeResolver),
                forced_only,
                no_sdh,
                env!("CARGO_PKG_VERSION"),
            ),
        };
        let compiled = match compiled {
            Ok(c) => c,
            Err(CompileFailure::Refused { problems, .. }) => {
                let include_blocked = problems
                    .iter()
                    .any(|p| matches!(p.kind, ProblemKind::File(IncludeError::OutsideProject(_))));
                let reason = if include_blocked {
                    "include_refused"
                } else {
                    "compile_failed"
                };
                let msg = if include_blocked {
                    "Export refused: .hss include references a path outside confinement or excluded by ai.exclude."
                } else {
                    "Failed to compile .hss document for export."
                };
                return fail_with(errors::REFUSED, msg, json!({ "reason": reason }));
            }
            Err(_) => {
                return fail_with(
                    errors::REFUSED,
                    "Failed to compile .hss document for export.",
                    json!({ "reason": "compile_failed" }),
                );
            }
        };
        if !compiled.ass.not_run.is_empty() {
            warnings.push(format!(
                "{} generator block(s) were not executed during export.",
                compiled.ass.not_run.len()
            ));
        }
        export_opts.text_layouts = compiled.text_layouts.clone();
        if let Some(lang) = &compiled.language
            && !lang.is_empty()
        {
            export_opts.language = lang.as_bytes().to_vec();
        }
        let (compiled_doc, mapped_lines) =
            document_for_export(&compiled, &doc_snapshot, export_opts.lines.as_ref());
        export_opts.lines = mapped_lines;
        compiled_doc
    } else {
        doc_snapshot
    };

    let mut filter_comments_removed = 0usize;
    if strip_comments {
        let before_count = working_doc.lines().count();
        working_doc.remove_lines_if(|line| line.comment);
        filter_comments_removed = before_count.saturating_sub(working_doc.lines().count());
    }
    let mut drawings_removed = 0usize;
    if strip_tags {
        let exported_lines = export_opts.lines.as_ref();
        working_doc.update_lines(|line| {
            let (stripped, had_drawing) = strip_tags_and_drawings(&line.text);
            if had_drawing
                && !line.comment
                && exported_lines.is_none_or(|lines| lines.contains(&line.id))
            {
                drawings_removed += 1;
            }
            if stripped == line.text {
                return None;
            }
            let mut next = (**line).clone();
            next.text = stripped;
            Some(SharedLine::new(next))
        });
    }
    let mut filter_empty_removed = 0usize;
    if strip_empty {
        let before_count = working_doc.lines().count();
        working_doc.remove_lines_if(|line| {
            let visible = strip_override_blocks(&line.text);
            is_blank_bytes(&visible)
        });
        filter_empty_removed = before_count.saturating_sub(working_doc.lines().count());
    }
    if fix_styles {
        fix_unknown_styles(&mut working_doc);
    }

    let exported = export_document(&working_doc, export_format, &export_opts);
    if !exported.refusal.is_empty() {
        return fail_with(
            errors::REFUSED,
            exported.refusal,
            json!({ "reason": "export_refused" }),
        );
    }
    if exported.bytes.len() > MAX_EXPORT_BYTES {
        return fail_with(
            errors::REFUSED,
            "Exported subtitle exceeds the 32 MiB size limit.",
            json!({ "reason": "too_large" }),
        );
    }

    let mut loss_bits = exported.notes.iter().fold(0u32, |acc, n| acc | n.losses);
    if drawings_removed > 0 {
        loss_bits |= ExportLoss::Drawing.bit();
    }
    let losses = loss_names(loss_bits);
    let comments_skipped = exported.comments_skipped + filter_comments_removed;
    let empty_skipped = exported.empty_skipped + filter_empty_removed;

    let (written, staged) = if dry_run {
        (false, false)
    } else if caller.reviewed {
        let Some(review) = host.review.as_deref_mut() else {
            return fail(errors::READ_ONLY, "AI writes require a review host.");
        };
        let before = host
            .files
            .as_deref()
            .and_then(|files| files.read(&real_str, MAX_EXPORT_BYTES + 1));
        review.stage_file(StagedFile {
            caller_id: &caller.id,
            caller_label: &caller.label,
            path: &real_str,
            name: &clean_rel,
            before,
            after: &exported.bytes,
        });
        (false, true)
    } else {
        reject_symlink_components(root, &clean_rel)?;
        atomic_write(&real, &exported.bytes, None).map_err(|_| {
            err_with(
                errors::REFUSED,
                format!("\"{clean_rel}\" could not be written atomically."),
                json!({ "path": clean_rel, "reason": "not_written" }),
            )
        })?;
        (true, false)
    };

    Ok(json!({
        "document": id.0,
        "format": format_str,
        "path": clean_rel,
        "bytes": exported.bytes.len(),
        "linesWritten": exported.lines_written,
        "commentsSkipped": comments_skipped,
        "emptySkipped": empty_skipped,
        "lossCount": exported.notes.len() + drawings_removed,
        "losses": losses,
        "warnings": warnings,
        "exists": exists,
        "written": written,
        "staged": staged,
        "dryRun": dry_run,
    }))
}

pub(crate) fn op_document_reload(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let force = params
        .get("force")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (id, doc_path) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        (id, docs.path(id))
    };
    let Some(workspace) = host.workspace.as_deref_mut() else {
        return fail(
            errors::UNAVAILABLE,
            "Workspace document reload is not available.",
        );
    };
    let Some(outcome) = workspace.reload_document(id, force) else {
        return fail(
            errors::UNAVAILABLE,
            "Document reload is waiting for the workspace.",
        );
    };
    match outcome {
        ReloadDocumentOutcome::Reloaded {
            document,
            revision,
            lines,
        } => {
            api.document_changed(host, document);
            let mut out = json!({
                "document": document.0,
                "reloaded": true,
                "unchanged": false,
                "revision": revision,
                "lines": lines as u64,
            });
            if let Some(path) = doc_path
                && let Some(obj) = out.as_object_mut()
            {
                obj.insert("path".to_owned(), Value::String(path));
            }
            Ok(out)
        }
        ReloadDocumentOutcome::Unchanged { document, revision } => {
            let mut out = json!({
                "document": document.0,
                "reloaded": false,
                "unchanged": true,
                "revision": revision,
            });
            if let Some(path) = doc_path
                && let Some(obj) = out.as_object_mut()
            {
                obj.insert("path".to_owned(), Value::String(path));
            }
            Ok(out)
        }
        ReloadDocumentOutcome::Dirty => fail_with(
            errors::REFUSED,
            "The Document has unsaved edits; save it or pass force: true to discard them.",
            json!({ "document": id.0, "reason": "dirty" }),
        ),
        ReloadDocumentOutcome::PendingReview => fail_with(
            errors::REFUSED,
            "The Document has pending AI review changes; resolve them or pass force: true.",
            json!({ "document": id.0, "reason": "pending_review" }),
        ),
        ReloadDocumentOutcome::NoFileOnDisk => fail_with(
            errors::REFUSED,
            "The Document has no file on disk to reload from.",
            json!({ "document": id.0, "reason": "no_file" }),
        ),
        ReloadDocumentOutcome::Saving => fail_with(
            errors::BUSY,
            "The Document is currently saving; try again shortly.",
            json!({ "document": id.0, "reason": "saving" }),
        ),
        ReloadDocumentOutcome::TooLarge => fail_with(
            errors::REFUSED,
            "The file on disk exceeds the maximum supported subtitle size.",
            json!({ "document": id.0, "reason": "too_large" }),
        ),
        ReloadDocumentOutcome::UnsupportedFormat => fail_with(
            errors::REFUSED,
            "Plugin-managed document formats cannot be reloaded in place.",
            json!({ "document": id.0, "reason": "unsupported_format" }),
        ),
        ReloadDocumentOutcome::NotFound => fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        ),
        ReloadDocumentOutcome::Failed(reason) => fail_with(
            errors::REFUSED,
            reason,
            json!({ "document": id.0, "reason": "reload_failed" }),
        ),
    }
}
