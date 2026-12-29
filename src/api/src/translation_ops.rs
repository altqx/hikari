use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use crate::file_ops::write_or_stage;
use crate::folder::path_inside;
use crate::host::ApiHost;
use crate::operations::target;
use crate::registry::{ApiError, ApiResult, Caller, err, errors, fail, fail_with};

const MAX_PROJECT_FILE_BYTES: usize = 16 * 1024 * 1024;
const PROJECT_FILES: [&str; 4] = ["PROJECT.md", "GLOSSARY.md", "CHARACTERS.md", "STYLE.md"];

fn folder_of(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<Option<PathBuf>, Box<ApiError>> {
    let (id, session) = target(host, caller, params)?;
    let Some(translation) = host.translation.filter(|_| host.files.is_some()) else {
        return Err(err(
            errors::UNAVAILABLE,
            "Project folders are not available.",
        ));
    };
    Ok(translation
        .project_folder(id, session.document())
        .map(PathBuf::from))
}

fn file_in(folder: &Path, name: &str) -> Option<String> {
    let path = path_inside(folder, name).ok()?;
    Some(path.to_string_lossy().into_owned())
}

fn decoded(bytes: Vec<u8>) -> Option<String> {
    if bytes.len() > MAX_PROJECT_FILE_BYTES {
        return None;
    }
    String::from_utf8(bytes).ok()
}

pub(crate) fn op_translation_project(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(folder) = folder_of(host, caller, params)? else {
        return Ok(json!({ "folder": null, "files": [] }));
    };
    let read = |name: &str| {
        let path = file_in(&folder, name)?;
        decoded(
            host.files
                .as_deref()?
                .read(&path, MAX_PROJECT_FILE_BYTES + 1)?,
        )
    };
    let files: Vec<Value> = PROJECT_FILES
        .into_iter()
        .filter_map(|name| Some(json!({ "name": name, "data": read(name)? })))
        .collect();
    let name = folder.file_name().unwrap_or_default().to_string_lossy();
    Ok(json!({ "folder": name, "files": files }))
}

pub(crate) fn op_translation_project_write(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(folder) = folder_of(host, caller, params)? else {
        return fail(errors::NOT_FOUND, "This Document has no project folder.");
    };
    let name = params["file"].as_str().unwrap_or_default();
    let data = params["data"].as_str().unwrap_or_default();
    if data.len() > MAX_PROJECT_FILE_BYTES {
        return fail_with(
            errors::REFUSED,
            "The data is larger than 16 MiB.",
            json!({ "reason": "too_large" }),
        );
    }
    if caller.reviewed && host.review.is_none() {
        return fail(errors::READ_ONLY, "AI writes require a review host.");
    }
    let Some(path) = file_in(&folder, name) else {
        return fail_with(
            errors::REFUSED,
            format!("\"{name}\" could not be written."),
            json!({ "reason": "not_written" }),
        );
    };
    let unreadable = host
        .files
        .as_deref()
        .and_then(|files| files.read(&path, MAX_PROJECT_FILE_BYTES + 1))
        .is_some_and(|bytes| decoded(bytes).is_none());
    if unreadable {
        return fail_with(
            errors::REFUSED,
            format!("\"{name}\" is larger than 16 MiB or isn't UTF-8, so it was left as it is."),
            json!({ "reason": "not_written" }),
        );
    }
    write_or_stage(host, caller, &path, name, data.as_bytes())?;
    Ok(json!({ "file": name, "size": data.len() }))
}
