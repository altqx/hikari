use std::fs;
use std::path::{Path, PathBuf};

use hikari_ass::load_subtitle;
use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_document::SubtitleDocument;
use hikari_hss_session::{IncludeSource, open_hss};
use hikari_workspace::is_video_extension;
use serde_json::{Value, json};

use crate::folder::{AI_EXCLUDE_DEFAULTS, folder_entries, path_inside, weakly_canonical};
use crate::guarded_places::{GuardedPath, guarded_path};
use crate::host::{ApiHost, FileHost, ProjectHost, StagedFile};
use crate::hss_patch_ops::ConfinedIncludeResolver;
use crate::kept_files::{Kept, KeptFiles, ProjectList};
use crate::registry::{
    Api, ApiError, ApiResult, Caller, GrantedFile, GrantedFolder, PROJECT_FOLDER_HANDLE, err,
    err_with, errors, fail, fail_with,
};

const MAX_FILE_BYTES: usize = 16 * 1024 * 1024;

const AUDIO_EXTENSIONS: [&str; 13] = [
    "wav", "mp3", "flac", "ogg", "opus", "m4a", "aac", "ac3", "eac3", "dts", "wma", "mka", "aiff",
];

fn access_name(writable: bool) -> &'static str {
    if writable { "write" } else { "read" }
}

pub(crate) fn project_folder(host: &ApiHost<'_>, caller: &Caller) -> Option<GrantedFolder> {
    if !caller.reviewed || caller.project.is_empty() {
        return None;
    }
    let root = &caller.project;
    Some(GrantedFolder {
        handle: PROJECT_FOLDER_HANDLE.to_owned(),
        name: root.rsplit(['/', '\\']).next().unwrap_or(root).to_owned(),
        path: root.clone(),
        writable: host.review.is_some(),
    })
}

pub(crate) fn granted_folder(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    handle: &str,
) -> Result<GrantedFolder, Box<ApiError>> {
    api.caller_grants(&caller.id)
        .and_then(|grants| grants.find_folder(handle).cloned())
        .or_else(|| project_folder(host, caller).filter(|folder| folder.handle == handle))
        .ok_or_else(|| {
            err_with(
                errors::NOT_GRANTED,
                format!("No folder \"{handle}\" was granted to this caller; see files.list."),
                json!({ "folder": handle }),
            )
        })
}

fn inside(folder: &GrantedFolder, path: &str) -> Result<PathBuf, Box<ApiError>> {
    path_inside(Path::new(&folder.path), path).map_err(|why| {
        err_with(
            errors::NOT_GRANTED,
            format!("\"{path}\": {why}."),
            json!({ "path": path }),
        )
    })
}

type ReadList<'a> = Box<dyn Fn(&Path) -> ProjectList + 'a>;

pub(crate) struct KeptInFolder<'a> {
    kept: KeptFiles<ReadList<'a>>,
    project: Option<&'a dyn ProjectHost>,
    root: PathBuf,
}

impl<'a> KeptInFolder<'a> {
    /// `None` when the caller isn't an AI.
    pub(crate) fn new(
        host: &'a ApiHost<'_>,
        caller: &Caller,
        folder: &GrantedFolder,
    ) -> Option<Self> {
        if !caller.reviewed {
            return None;
        }
        let mut globs: Vec<String> = AI_EXCLUDE_DEFAULTS
            .iter()
            .map(|glob| (*glob).to_owned())
            .collect();
        if let Some(setting) = host
            .settings
            .as_deref()
            .and_then(|settings| settings.find("ai.exclude"))
        {
            let listed = setting.value.as_array().into_iter().flatten();
            globs.extend(listed.filter_map(Value::as_str).map(str::to_owned));
        }
        let root = PathBuf::from(&folder.path);
        let real_root = std::fs::canonicalize(&root).unwrap_or_else(|_| root.clone());
        let project = host.project;
        let read = move |folder: &Path| {
            project.map_or(ProjectList::NoProject, |project| {
                project.kept_from_ai(folder)
            })
        };
        Some(Self {
            kept: KeptFiles::new(globs, vec![root.clone(), real_root], Box::new(read)),
            project,
            root,
        })
    }

    pub(crate) fn check(
        &self,
        path: &str,
        real: &Path,
        is_folder: bool,
    ) -> Result<(), Box<ApiError>> {
        let named = self.root.join(path);
        let looks = [named.as_path(), real].map(|path| self.kept.look_at(path, is_folder));
        let listed = || format!("\"{path}\" matches ai.exclude, so it is never sent to AI.");
        let why = match looks {
            [Kept::No, Kept::No] => return Ok(()),
            [Kept::Listed, _] | [_, Kept::Listed] => listed(),
            [Kept::Unreadable(file), _] | [_, Kept::Unreadable(file)] => self
                .project
                .map_or_else(listed, |project| project.unreadable_settings(&file)),
        };
        Err(err_with(
            errors::REFUSED,
            why,
            json!({ "path": path, "reason": "excluded" }),
        ))
    }
}

/// Whether the caller could read `file` with files.read.
pub(crate) fn may_read(api: &Api, host: &ApiHost<'_>, caller: &Caller, file: &Path) -> bool {
    let Ok(real) = std::fs::canonicalize(file) else {
        return false;
    };
    let grants = api.caller_grants(&caller.id);
    let is_it = |path: &str| std::fs::canonicalize(path).is_ok_and(|path| path == real);
    if (grants.into_iter().flat_map(|grants| &grants.files)).any(|granted| is_it(&granted.path)) {
        return true;
    }
    let folders = grants.into_iter().flat_map(|grants| grants.folders.clone());
    folders.chain(project_folder(host, caller)).any(|folder| {
        std::fs::canonicalize(&folder.path).is_ok_and(|root| real.starts_with(root))
            && KeptInFolder::new(host, caller, &folder).is_none_or(|kept| {
                let named = file
                    .parent()
                    .and_then(|parent| std::fs::canonicalize(parent).ok());
                let named = named
                    .zip(file.file_name())
                    .map(|(parent, name)| parent.join(name));
                let named = named.unwrap_or_else(|| real.clone());
                kept.check(&named.to_string_lossy(), &real, false).is_ok()
            })
    })
}

fn is_media_file(path: &str) -> bool {
    let Some((_, extension)) = path
        .rfind(['.', '/', '\\'])
        .map(|at| path.split_at(at))
        .filter(|(_, tail)| tail.starts_with('.'))
    else {
        return false;
    };
    let extension = extension[1..].to_ascii_lowercase();
    is_video_extension(&extension) || AUDIO_EXTENSIONS.contains(&extension.as_str())
}

/// The file a call names: a granted `file`, or a `path` inside a granted `folder`, which grants it.
fn named(
    api: &mut Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<GrantedFile, Box<ApiError>> {
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    let (handle, path) = match (text("file"), text("folder"), text("path")) {
        (Some(handle), None, None) => {
            return api
                .caller_grants(&caller.id)
                .and_then(|grants| grants.find_file(handle).cloned())
                .ok_or_else(|| {
                    err_with(
                        errors::NOT_GRANTED,
                        format!("No file \"{handle}\" was granted to this caller; see files.list."),
                        json!({ "file": handle }),
                    )
                });
        }
        (None, Some(folder), Some(path)) => (folder, path),
        _ => {
            return Err(err_with(
                errors::INVALID_PARAMS,
                "Name a file, or a folder and a path.",
                json!({ "pointer": "" }),
            ));
        }
    };
    let folder = granted_folder(api, host, caller, handle)?;
    if path.is_empty() {
        return Err(err_with(
            errors::INVALID_PARAMS,
            "Parameter /path: name a file inside the folder.",
            json!({ "pointer": "/path" }),
        ));
    }
    let real = inside(&folder, path)?;
    if real.is_dir() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{path}\" is a folder."),
            json!({ "reason": "folder" }),
        ));
    }
    if let Some(kept) = KeptInFolder::new(host, caller, &folder) {
        kept.check(path, &real, false)?;
    }
    let resolved = real.to_string_lossy().into_owned();
    Ok(GrantedFile {
        handle: api.grant_file(&caller.id, &resolved, folder.writable),
        name: path.to_owned(),
        path: resolved,
        writable: folder.writable,
    })
}

fn list_folder(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    handle: &str,
    path: &str,
) -> Result<(Vec<Value>, bool), Box<ApiError>> {
    let folder = granted_folder(api, host, caller, handle)?;
    let real = inside(&folder, path)?;
    let kept = KeptInFolder::new(host, caller, &folder);
    if let Some(kept) = &kept {
        kept.check(path, &real, true)?;
    }
    let Some(listed) = folder_entries(Path::new(&folder.path), &real) else {
        return Err(err_with(
            errors::NOT_FOUND,
            format!("\"{path}\" isn't a folder."),
            json!({ "path": path }),
        ));
    };
    let mut entries = Vec::with_capacity(listed.entries.len());
    for entry in listed.entries {
        let inner = if path.is_empty() {
            entry.name
        } else {
            format!("{path}/{}", entry.name)
        };
        let allowed = kept.as_ref().is_none_or(|kept| {
            inside(&folder, &inner)
                .is_ok_and(|real| kept.check(&inner, &real, entry.folder).is_ok())
        });
        if allowed {
            entries.push(json!({ "path": inner, "folder": entry.folder }));
        }
    }
    Ok((entries, listed.truncated))
}

pub(crate) fn op_files_list(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let grants = api.caller_grants(&caller.id);
    let files: Vec<Value> = grants
        .into_iter()
        .flat_map(|grants| &grants.files)
        .map(|file| {
            json!({
                "file": file.handle,
                "name": file.name,
                "access": access_name(file.writable),
            })
        })
        .collect();
    let folders: Vec<Value> = grants
        .into_iter()
        .flat_map(|grants| grants.folders.iter().cloned())
        .chain(project_folder(host, caller))
        .map(|folder| {
            json!({
                "folder": folder.handle,
                "name": folder.name,
                "access": access_name(folder.writable),
            })
        })
        .collect();
    let mut out = json!({ "files": files, "folders": folders });
    let path = params.get("path").and_then(Value::as_str);
    let Some(folder) = params.get("folder").and_then(Value::as_str) else {
        if path.is_some() {
            return fail_with(
                errors::INVALID_PARAMS,
                "Parameter /path: name the folder too.",
                json!({ "pointer": "/path" }),
            );
        }
        return Ok(out);
    };
    let (entries, truncated) = list_folder(api, host, caller, folder, path.unwrap_or_default())?;
    out["entries"] = Value::Array(entries);
    if truncated {
        out["truncated"] = json!(true);
    }
    Ok(out)
}

fn is_base64(params: &Value) -> bool {
    params.get("encoding").and_then(Value::as_str) == Some("base64")
}

pub(crate) fn op_files_read(
    api: &mut Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(files) = host.files.as_deref() else {
        return fail(errors::UNAVAILABLE, "Files are not available.");
    };
    let file = named(api, host, caller, params)?;
    if caller.reviewed && is_media_file(&file.path) {
        return fail_with(
            errors::REFUSED,
            format!(
                "\"{}\" is a media file; read it through video.frame or audio.peaks.",
                file.name
            ),
            json!({ "reason": "media" }),
        );
    }
    let staged = host
        .review
        .as_deref()
        .filter(|_| caller.reviewed)
        .and_then(|review| review.staged(&file.path));
    let Some(bytes) = staged.or_else(|| files.read(&file.path, MAX_FILE_BYTES + 1)) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("\"{}\" cannot be read.", file.name),
            json!({ "file": file.handle }),
        );
    };
    if bytes.len() > MAX_FILE_BYTES {
        return fail_with(
            errors::REFUSED,
            format!("\"{}\" is larger than 16 MiB.", file.name),
            json!({ "reason": "too_large" }),
        );
    }
    let size = bytes.len();
    let (encoding, data) = if is_base64(params) {
        ("base64", b64_encode(&bytes))
    } else {
        match String::from_utf8(bytes) {
            Ok(text) => ("utf8", text),
            Err(_) => {
                return fail_with(
                    errors::REFUSED,
                    format!("\"{}\" is not UTF-8 text; read it as base64.", file.name),
                    json!({ "reason": "not_text" }),
                );
            }
        }
    };
    Ok(json!({
        "file": file.handle,
        "size": size,
        "encoding": encoding,
        "data": data,
    }))
}

fn canonical_or_raw(path: &str) -> PathBuf {
    let path = Path::new(path);
    weakly_canonical(path).unwrap_or_else(|_| path.to_path_buf())
}

pub(crate) fn open_in_a_tab(host: &ApiHost<'_>, path: &str) -> bool {
    let target = canonical_or_raw(path);
    host.documents.as_deref().is_some_and(|documents| {
        documents
            .documents()
            .into_iter()
            .filter_map(|document| document.path)
            .any(|open| canonical_or_raw(&open) == target)
    })
}

fn given_bytes(params: &Value) -> Result<Vec<u8>, Box<ApiError>> {
    let data = params["data"].as_str().unwrap_or_default().as_bytes();
    if !is_base64(params) {
        return Ok(data.to_vec());
    }
    b64_decode(data).ok_or_else(|| {
        err_with(
            errors::INVALID_PARAMS,
            "Parameter /data: not base64.",
            json!({ "pointer": "/data" }),
        )
    })
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Written {
    ToDisk,
    Staged,
}

fn open_place(
    host: &ApiHost<'_>,
    caller: &Caller,
    path: &str,
    name: &str,
) -> Result<Option<GuardedPath>, Box<ApiError>> {
    let places = host
        .files
        .as_deref()
        .map(FileHost::app_places)
        .unwrap_or_default();
    let guarded = guarded_path(Path::new(path), &places);
    if guarded
        .as_ref()
        .is_some_and(|place| place.trusts_lua || !caller.reviewed)
    {
        return Err(err_with(
            errors::REFUSED,
            format!(
                "\"{name}\" is where HikariSub keeps settings or code; only the user can change it."
            ),
            json!({ "path": name, "reason": "user_only" }),
        ));
    }
    Ok(guarded)
}

/// Refuses `path` when `caller` may not change anything there. Services outside the registry ask
/// this before they create a file or folder; operations write with `write_or_stage`.
pub fn check_write_place(
    host: &ApiHost<'_>,
    caller: &Caller,
    path: &str,
    name: &str,
) -> Result<(), Box<ApiError>> {
    open_place(host, caller, path, name).map(|_| ())
}

/// Resolves an optional media input file named by `file_key` or (`folder_key`, `path_key`),
/// strictly confined to granted files/folders and respecting `ai.exclude`.
pub(crate) fn resolve_granted_media_input(
    api: &mut Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    file_key: &str,
    folder_key: &str,
    path_key: &str,
    params: &Value,
) -> Result<Option<(PathBuf, String)>, Box<ApiError>> {
    let text = |key: &str| params.get(key).and_then(Value::as_str);
    match (text(file_key), text(folder_key), text(path_key)) {
        (None, None, None) => Ok(None),
        (Some(handle), None, None) => {
            let granted = api
                .caller_grants(&caller.id)
                .and_then(|grants| grants.find_file(handle).cloned())
                .ok_or_else(|| {
                    err_with(
                        errors::NOT_GRANTED,
                        format!("No file \"{handle}\" was granted to this caller; see files.list."),
                        json!({ "file": handle }),
                    )
                })?;
            Ok(Some((PathBuf::from(&granted.path), granted.name)))
        }
        (None, Some(folder_handle), Some(rel_path)) => {
            if rel_path.is_empty() {
                return Err(err_with(
                    errors::INVALID_PARAMS,
                    format!("Parameter /{path_key}: name a file inside the folder."),
                    json!({ "pointer": format!("/{path_key}") }),
                ));
            }
            let folder = granted_folder(api, host, caller, folder_handle)?;
            let real = inside(&folder, rel_path)?;
            if real.is_dir() {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{rel_path}\" is a folder."),
                    json!({ "reason": "folder" }),
                ));
            }
            if let Some(kept) = KeptInFolder::new(host, caller, &folder) {
                kept.check(rel_path, &real, false)?;
            }
            Ok(Some((real, rel_path.to_owned())))
        }
        _ => Err(err_with(
            errors::INVALID_PARAMS,
            format!("Name {file_key}, or both {folder_key} and {path_key}."),
            json!({ "pointer": "" }),
        )),
    }
}

/// Resolves an output file inside a granted folder, enforcing writability, confinement,
/// `ai.exclude`, symlink safety, and guarded app/project places.
pub(crate) fn resolve_confined_output(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    folder_handle: &str,
    rel_path: &str,
    require_writable: bool,
) -> Result<(PathBuf, String), Box<ApiError>> {
    if rel_path.is_empty() {
        return Err(err_with(
            errors::INVALID_PARAMS,
            "Parameter /path: name an output file inside the folder.",
            json!({ "pointer": "/path" }),
        ));
    }
    if rel_path.starts_with('-') {
        return Err(err_with(
            errors::INVALID_PARAMS,
            "Parameter /path: filename cannot start with '-'.",
            json!({ "pointer": "/path" }),
        ));
    }
    let folder = granted_folder(api, host, caller, folder_handle)?;
    if require_writable && !folder.writable {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("Folder \"{}\" was granted for reading only.", folder.name),
            json!({ "folder": folder_handle }),
        ));
    }
    let real = inside(&folder, rel_path)?;
    if real.is_dir() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{rel_path}\" is a folder."),
            json!({ "reason": "folder" }),
        ));
    }
    if std::fs::symlink_metadata(&real).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{rel_path}\" is a symbolic link."),
            json!({ "reason": "symlink" }),
        ));
    }
    if let Some(kept) = KeptInFolder::new(host, caller, &folder) {
        kept.check(rel_path, &real, false)?;
    }
    let unreviewed = Caller {
        reviewed: false,
        ..caller.clone()
    };
    check_write_place(host, &unreviewed, &real.to_string_lossy(), rel_path)?;
    Ok((real, rel_path.to_owned()))
}

/// Refuses `path` to an operation that writes it without a review. An AI caller can't replace what a
/// file already holds that way.
pub(crate) fn check_unreviewed_write(
    host: &ApiHost<'_>,
    caller: &Caller,
    path: &str,
    name: &str,
) -> Result<(), Box<ApiError>> {
    let unreviewed = Caller {
        reviewed: false,
        ..caller.clone()
    };
    open_place(host, &unreviewed, path, name)?;
    let holds_something = host
        .files
        .as_deref()
        .and_then(|files| files.read(path, 1))
        .is_some_and(|bytes| !bytes.is_empty());
    if caller.reviewed && holds_something {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{name}\" isn't empty, and an AI write that replaces it needs a review."),
            json!({ "path": name, "reason": "not_reviewed" }),
        ));
    }
    Ok(())
}

/// How every operation writes a file: AI callers' bytes wait in the review, and plugins never reach
/// a place the app reads settings or runs code from.
pub(crate) fn write_or_stage(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    path: &str,
    name: &str,
    bytes: &[u8],
) -> Result<Written, Box<ApiError>> {
    let guarded = open_place(host, caller, path, name)?;
    if caller.reviewed {
        let Some(review) = host.review.as_deref_mut() else {
            return Err(err(errors::READ_ONLY, "AI writes require a review host."));
        };
        let before = host
            .files
            .as_deref()
            .and_then(|files| files.read(path, MAX_FILE_BYTES + 1));
        review.stage_file(StagedFile {
            caller_id: &caller.id,
            caller_label: &caller.label,
            path,
            name: guarded.as_ref().map_or(name, |place| &place.real),
            before,
            after: bytes,
        });
        return Ok(Written::Staged);
    }
    if host
        .files
        .as_deref_mut()
        .is_some_and(|files| files.write(path, bytes))
    {
        return Ok(Written::ToDisk);
    }
    Err(err_with(
        errors::REFUSED,
        format!("\"{name}\" could not be written."),
        json!({ "reason": "not_written" }),
    ))
}

pub(crate) fn op_files_write(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.files.is_none() {
        return fail(errors::UNAVAILABLE, "Files are not available.");
    }
    let file = named(api, host, caller, params)?;
    if !file.writable {
        return fail_with(
            errors::NOT_GRANTED,
            format!("\"{}\" was granted for reading only.", file.name),
            json!({ "file": file.handle }),
        );
    }
    let bytes = given_bytes(params)?;
    if bytes.len() > MAX_FILE_BYTES {
        return fail_with(
            errors::REFUSED,
            "The data is larger than 16 MiB.",
            json!({ "reason": "too_large" }),
        );
    }
    if caller.reviewed && host.review.is_some() && open_in_a_tab(host, &file.path) {
        return fail_with(
            errors::REFUSED,
            format!(
                "\"{}\" is open in a tab; change it with document.apply.",
                file.name
            ),
            json!({ "reason": "open_document" }),
        );
    }
    let mut written = json!({ "file": file.handle, "size": bytes.len() });
    if write_or_stage(host, caller, &file.path, &file.name, &bytes)? == Written::Staged {
        written["staged"] = json!(true);
    }
    Ok(written)
}

pub(crate) struct ConfinedFile {
    pub(crate) real: PathBuf,
    pub(crate) display_path: String,
    pub(crate) bytes: Vec<u8>,
    pub(crate) project_root: Option<PathBuf>,
}

fn reject_symlink_chain_confined(root: &Path, relative: &str) -> Result<(), Box<ApiError>> {
    let mut cur = fs::canonicalize(root).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            "The granted folder is not accessible.",
            json!({ "path": relative }),
        )
    })?;
    for part in relative.split('/').filter(|p| !p.is_empty()) {
        cur.push(part);
        let meta = fs::symlink_metadata(&cur).map_err(|_| {
            err_with(
                errors::NOT_FOUND,
                format!("\"{relative}\" was not found."),
                json!({ "path": relative }),
            )
        })?;
        if meta.file_type().is_symlink() {
            return Err(err_with(
                errors::REFUSED,
                format!("\"{relative}\" traverses a symbolic link, which is refused."),
                json!({ "path": relative, "reason": "symlink" }),
            ));
        }
    }
    Ok(())
}

pub(crate) fn resolve_confined_read_path(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    raw_path: &str,
    folder_handle: Option<&str>,
    path_pointer: &str,
) -> Result<(PathBuf, String, Option<PathBuf>), Box<ApiError>> {
    if raw_path.is_empty() || raw_path.bytes().any(|b| b == 0 || b < 0x20 || b == 0x7F) {
        return Err(err_with(
            errors::INVALID_PARAMS,
            format!("Parameter {path_pointer}: path contains invalid characters."),
            json!({ "pointer": path_pointer }),
        ));
    }

    let resolve_in_folder = |folder: &GrantedFolder,
                             rel: &str|
     -> Result<(PathBuf, String, Option<PathBuf>), Box<ApiError>> {
        let normalized = rel.replace('\\', "/");
        if normalized.starts_with('/') {
            return Err(err_with(
                errors::NOT_GRANTED,
                format!("\"{rel}\" must be a relative path inside the folder."),
                json!({ "path": rel }),
            ));
        }
        let real = path_inside(Path::new(&folder.path), &normalized).map_err(|why| {
            err_with(
                errors::NOT_GRANTED,
                format!("\"{rel}\": {why}."),
                json!({ "path": rel }),
            )
        })?;
        reject_symlink_chain_confined(Path::new(&folder.path), &normalized)?;
        if let Some(kept) = KeptInFolder::new(host, caller, folder) {
            kept.check(&normalized, &real, false)?;
        }
        let root = fs::canonicalize(&folder.path)
            .ok()
            .or_else(|| Some(PathBuf::from(&folder.path)));
        Ok((real, normalized, root))
    };

    if let Some(handle) = folder_handle {
        let folder = granted_folder(api, host, caller, handle)?;
        return resolve_in_folder(&folder, raw_path);
    }

    let mut folders: Vec<GrantedFolder> = Vec::new();
    if let Some(proj) = project_folder(host, caller) {
        folders.push(proj);
    }
    if let Some(grants) = api.caller_grants(&caller.id) {
        folders.extend(grants.folders.iter().cloned());
    }
    if !caller.reviewed
        && folders.is_empty()
        && let Some(proj) = host.project.and_then(|p| p.project())
        && !proj.root.is_empty()
    {
        folders.push(GrantedFolder {
            handle: PROJECT_FOLDER_HANDLE.to_owned(),
            name: proj.name,
            path: proj.root,
            writable: false,
        });
    }

    let candidate = Path::new(raw_path);
    if !candidate.is_absolute() {
        if folders.is_empty() {
            return Err(err_with(
                errors::NOT_GRANTED,
                format!(
                    "No project or granted folder is available to resolve {}.",
                    path_pointer.trim_start_matches('/')
                ),
                json!({ "path": raw_path }),
            ));
        }
        let mut last_err = None;
        for folder in &folders {
            match resolve_in_folder(folder, raw_path) {
                Ok(found) => return Ok(found),
                Err(e) => {
                    if e.code == errors::REFUSED {
                        return Err(e);
                    }
                    last_err = Some(e);
                }
            }
        }
        return Err(last_err.unwrap_or_else(|| {
            err_with(
                errors::NOT_GRANTED,
                format!("\"{raw_path}\" is not accessible."),
                json!({ "path": raw_path }),
            )
        }));
    }

    if candidate
        .components()
        .any(|c| matches!(c, std::path::Component::ParentDir))
    {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("\"{raw_path}\" must not contain parent-directory traversal."),
            json!({ "path": raw_path }),
        ));
    }

    for folder in &folders {
        let raw_root = Path::new(&folder.path);
        let canon_root = fs::canonicalize(raw_root).ok();
        let rel = candidate.strip_prefix(raw_root).ok().or_else(|| {
            canon_root
                .as_deref()
                .and_then(|root| candidate.strip_prefix(root).ok())
        });
        if let Some(rel_path) = rel {
            let rel_str = rel_path.to_string_lossy().replace('\\', "/");
            if rel_str.is_empty() {
                return Err(err_with(
                    errors::REFUSED,
                    format!("\"{raw_path}\" is not a regular file."),
                    json!({ "path": raw_path, "reason": "not_regular_file" }),
                ));
            }
            let (real, _, root) = resolve_in_folder(folder, &rel_str)?;
            return Ok((real, raw_path.to_owned(), root));
        }
    }

    let granted_match = api
        .caller_grants(&caller.id)
        .and_then(|grants| {
            grants
                .files
                .iter()
                .find(|granted| Path::new(&granted.path) == candidate)
        })
        .map(|granted| granted.path.clone());
    let Some(granted_path) = granted_match else {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("\"{raw_path}\" is outside granted folders or excluded by ai.exclude."),
            json!({ "path": raw_path }),
        ));
    };

    let sym = fs::symlink_metadata(candidate).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{raw_path}\" was not found."),
            json!({ "path": raw_path }),
        )
    })?;
    if sym.file_type().is_symlink() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{raw_path}\" is a symbolic link, which is refused."),
            json!({ "path": raw_path, "reason": "symlink" }),
        ));
    }
    let real = fs::canonicalize(candidate).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{raw_path}\" was not found."),
            json!({ "path": raw_path }),
        )
    })?;
    if !fs::canonicalize(&granted_path).is_ok_and(|p| p == real)
        || !may_read(api, host, caller, candidate)
    {
        return Err(err_with(
            errors::NOT_GRANTED,
            format!("\"{raw_path}\" is outside granted folders or excluded by ai.exclude."),
            json!({ "path": raw_path }),
        ));
    }
    Ok((real, raw_path.to_owned(), None))
}

pub(crate) fn read_confined_file(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    raw_path: &str,
    folder_handle: Option<&str>,
    path_pointer: &str,
) -> Result<ConfinedFile, Box<ApiError>> {
    let Some(files) = host.files.as_deref() else {
        return Err(err(errors::UNAVAILABLE, "Files are not available."));
    };
    let (real, display_path, project_root) =
        resolve_confined_read_path(api, host, caller, raw_path, folder_handle, path_pointer)?;
    let meta = fs::symlink_metadata(&real).map_err(|_| {
        err_with(
            errors::NOT_FOUND,
            format!("\"{display_path}\" cannot be read."),
            json!({ "path": display_path }),
        )
    })?;
    if meta.file_type().is_symlink() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{display_path}\" is a symbolic link, which is refused."),
            json!({ "path": display_path, "reason": "symlink" }),
        ));
    }
    if !meta.is_file() {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{display_path}\" is not a regular file."),
            json!({ "path": display_path, "reason": "not_regular_file" }),
        ));
    }
    if meta.len() > MAX_FILE_BYTES as u64 {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{display_path}\" is larger than 16 MiB."),
            json!({ "path": display_path, "reason": "too_large" }),
        ));
    }
    let real_str = real.to_string_lossy().into_owned();
    let staged = host
        .review
        .as_deref()
        .filter(|_| caller.reviewed)
        .and_then(|review| review.staged(&real_str));
    let Some(bytes) = staged.or_else(|| files.read(&real_str, MAX_FILE_BYTES + 1)) else {
        return Err(err_with(
            errors::NOT_FOUND,
            format!("\"{display_path}\" cannot be read."),
            json!({ "path": display_path }),
        ));
    };
    if bytes.len() > MAX_FILE_BYTES {
        return Err(err_with(
            errors::REFUSED,
            format!("\"{display_path}\" is larger than 16 MiB."),
            json!({ "path": display_path, "reason": "too_large" }),
        ));
    }
    Ok(ConfinedFile {
        real,
        display_path,
        bytes,
        project_root,
    })
}

pub(crate) fn load_confined_subtitle_document(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    raw_path: &str,
    folder_handle: Option<&str>,
    path_pointer: &str,
) -> Result<(SubtitleDocument, ConfinedFile), Box<ApiError>> {
    let file = read_confined_file(api, host, caller, raw_path, folder_handle, path_pointer)?;
    let ext = file
        .real
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("ass");
    let doc = if ext.eq_ignore_ascii_case("hss") {
        let resolver = ConfinedIncludeResolver::build(
            api,
            host,
            caller,
            &file.bytes,
            &file.real,
            file.project_root.as_deref(),
        );
        let root_name = file
            .real
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        SubtitleDocument::new(
            open_hss(
                &file.bytes,
                Some(IncludeSource {
                    root_path: &root_name,
                    resolver: &resolver,
                    unsaved: false,
                    folder: file.real.parent(),
                }),
            )
            .document,
        )
    } else {
        let Some(loaded) = load_subtitle(&file.bytes, ext) else {
            return Err(err_with(
                errors::REFUSED,
                format!(
                    "\"{}\" could not be parsed as a subtitle script.",
                    file.display_path
                ),
                json!({ "path": file.display_path, "reason": "parse_failed" }),
            ));
        };
        SubtitleDocument::new(loaded.document)
    };
    Ok((doc, file))
}
