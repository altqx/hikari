use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use hikari_document::{DocumentId, SubtitleDocument};
use hikari_subtitle::LineId;
use hikari_vcs::{
    AskedGit, GitWork, VcsFailure, VcsPort, VcsProblem, VcsRef, VcsRefs, without_credentials,
};
use serde_json::{Value, json};

use crate::host::{ApiHost, ProjectHost, ProjectState};
use crate::operations::{resolve_document, target};
use crate::registry::{ApiError, ApiResult, Caller, err, err_with, errors};

const DEFAULT_COMMITS: usize = 50;

fn is_safe_vcs_ref(r: &str) -> bool {
    !r.is_empty()
        && !r.starts_with('-')
        && !r.contains("..")
        && !r.contains('\0')
        && !r.contains('\\')
        && !r.starts_with('/')
        && !r.chars().any(|c| c.is_whitespace() || c.is_control())
}

pub fn git_failure(failure: VcsFailure) -> Box<ApiError> {
    let (code, reason) = match failure.problem {
        VcsProblem::NoGit => (errors::UNAVAILABLE, "no_git"),
        VcsProblem::GitTooOld => (errors::UNAVAILABLE, "git_too_old"),
        VcsProblem::TimedOut => (errors::UNAVAILABLE, "timed_out"),
        VcsProblem::Cancelled => (errors::UNAVAILABLE, "cancelled"),
        VcsProblem::NoRepository => (errors::NOT_FOUND, "no_repository"),
        VcsProblem::UnsafeRepository => (errors::REFUSED, "unsafe_repository"),
        VcsProblem::Untrusted => (errors::REFUSED, "untrusted"),
        VcsProblem::NoRef => (errors::NOT_FOUND, "no_ref"),
        VcsProblem::NoFile => (errors::NOT_FOUND, "no_file"),
        VcsProblem::TooLarge => (errors::REFUSED, "too_large"),
        VcsProblem::NotText => (errors::REFUSED, "not_text"),
        VcsProblem::Conflict => (errors::REFUSED, "conflict"),
        VcsProblem::Locked => (errors::BUSY, "locked"),
        VcsProblem::ChangedMeanwhile => (errors::REFUSED, "changed_meanwhile"),
        VcsProblem::TooManyRequests => (errors::UNAVAILABLE, "too_many_requests"),
        VcsProblem::NotInParts => (errors::REFUSED, "not_in_parts"),
        VcsProblem::UnsavedEdits => (errors::REFUSED, "unsaved_edits"),
        VcsProblem::SignInNeeded => (errors::REFUSED, "sign_in_needed"),
        VcsProblem::NoCommitter => (errors::REFUSED, "no_committer"),
        VcsProblem::NoCredentialStore => (errors::UNAVAILABLE, "no_credential_store"),
        VcsProblem::Unreachable => (errors::UNAVAILABLE, "unreachable"),
        VcsProblem::PushRejected => (errors::REFUSED, "push_rejected"),
        VcsProblem::HostNotTrusted => (errors::REFUSED, "host_not_trusted"),
        VcsProblem::Failed => (errors::UNAVAILABLE, "failed"),
    };
    Box::new(ApiError::with_data(
        code,
        without_credentials(&failure.message),
        json!({ "reason": reason }),
    ))
}

fn vcs_for<'a>(host: &ApiHost<'a>, caller: &Caller) -> Result<&'a dyn VcsPort, Box<ApiError>> {
    if !caller.is_plugin() || !caller.vcs_read {
        return Err(err(
            errors::NOT_GRANTED,
            "Only a plugin whose manifest asks for vcs.read may read git.",
        ));
    }
    host.vcs
        .ok_or_else(|| err(errors::UNAVAILABLE, "Git isn't available here."))
}

fn no_path() -> Box<ApiError> {
    err_with(
        errors::NOT_FOUND,
        "The Document was never saved, so it isn't in a repository.",
        json!({ "reason": "no_path" }),
    )
}

fn document_path(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<Option<String>, Box<ApiError>> {
    let Some(documents) = host.documents.as_deref() else {
        return Err(err(errors::UNAVAILABLE, "No documents are available."));
    };
    let id = resolve_document(documents, caller, params)?;
    Ok(documents.path(id))
}

fn folder_and_name(path: &str) -> (String, String) {
    let path = Path::new(path);
    let text = |part: &OsStr| part.to_string_lossy().into_owned();
    (
        path.parent()
            .map(|p| text(p.as_os_str()))
            .unwrap_or_default(),
        path.file_name().map(text).unwrap_or_default(),
    )
}

fn refs_json(refs: &VcsRefs, file: Option<&str>) -> Value {
    let branch = |b: &VcsRef| json!({ "name": b.name, "commit": b.commit, "current": b.current });
    let tag = |t: &VcsRef| json!({ "name": t.name, "commit": t.commit });
    let commits: Vec<Value> = refs
        .commits
        .iter()
        .map(|c| json!({ "commit": c.commit, "summary": c.summary, "author": c.author, "time": c.time }))
        .collect();
    let head = (!refs.head_commit.is_empty())
        .then(|| json!({ "ref": refs.head, "commit": refs.head_commit }));
    json!({
        "root": refs.root,
        "path": file.map(|file| format!("{}{file}", refs.prefix)),
        "head": head,
        "branches": refs.branches.iter().map(branch).collect::<Vec<_>>(),
        "tags": refs.tags.iter().map(tag).collect::<Vec<_>>(),
        "commits": commits,
    })
}

/// The Project a git call is about: its document's, or the one of the window used last.
pub fn project_of_call(projects: &dyn ProjectHost, params: &Value) -> Option<ProjectState> {
    match params.get("document").and_then(Value::as_u64) {
        Some(document) => projects.project_of(DocumentId(document)),
        None => projects.project(),
    }
}

pub(crate) fn op_vcs_refs(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let vcs = vcs_for(host, caller)?;
    let path = document_path(host, caller, params);
    if params.get("document").is_some()
        && let Err(error) = path
    {
        return Err(error);
    }
    let (at, file) = match path {
        Ok(Some(path)) => {
            let (folder, name) = folder_and_name(&path);
            (folder, Some(name))
        }
        unsaved => match host
            .project
            .and_then(|projects| project_of_call(projects, params))
        {
            Some(project) => (project.root, None),
            None => {
                unsaved?;
                return Err(no_path());
            }
        },
    };
    let limit = params["limit"]
        .as_u64()
        .map_or(DEFAULT_COMMITS, |limit| limit as usize);
    let refs = vcs.refs(&at, limit).map_err(git_failure)?;
    Ok(refs_json(&refs, file.as_deref()))
}

pub(crate) fn op_vcs_show(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let vcs = vcs_for(host, caller)?;
    let Some(path) = document_path(host, caller, params)? else {
        return Err(no_path());
    };
    let reference = params["ref"].as_str().unwrap_or("");
    if !is_safe_vcs_ref(reference) {
        return Err(git_failure(VcsFailure::new(
            VcsProblem::NoRef,
            format!("No commit is named \"{reference}\"."),
        )));
    }
    let shown = vcs.show(&path, reference).map_err(git_failure)?;
    Ok(json!({
        "ref": reference,
        "commit": shown.commit,
        "path": shown.path,
        "text": shown.text,
    }))
}

/// The Git operations of AI threads and plugins. What has to be asked was asked before this.
pub(crate) fn op_git(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    operation: &str,
    params: &Value,
) -> ApiResult {
    let asked = asked_git(host, caller, operation, params)?;
    let git = host.git.as_deref_mut();
    let done = git
        .ok_or_else(|| err(errors::UNAVAILABLE, "Git isn't available here."))?
        .work(asked);
    done.unwrap_or_else(|| Err(VcsFailure::new(VcsProblem::Cancelled, "Git was stopped.")))
        .map_err(git_failure)
}

/// Reads what a call of one of these operations is about.
pub fn asked_git(
    host: &ApiHost<'_>,
    caller: &Caller,
    operation: &str,
    params: &Value,
) -> Result<AskedGit, Box<ApiError>> {
    let Some(work) = GitWork::read(operation, params) else {
        return Err(err(
            errors::INVALID_PARAMS,
            "The parameters don't fit together.",
        ));
    };
    require_right(caller, &work)?;
    let is_line_history = matches!(work, GitWork::LineHistory { .. });
    let line = if is_line_history {
        Some(asked_line(host, caller, params)?)
    } else {
        None
    };
    let file = if is_line_history {
        let path = document_path(host, caller, params)?;
        let path = path.ok_or_else(no_path)?;
        Some(path)
    } else {
        document_path(host, caller, params).ok().flatten()
    };
    Ok(AskedGit {
        work,
        repository: params["repository"].as_str().map(PathBuf::from),
        project: project_root(host, caller, params),
        file: file.map(PathBuf::from),
        line,
        by_plugin: caller.is_plugin(),
    })
}

fn require_right(caller: &Caller, work: &GitWork) -> Result<(), Box<ApiError>> {
    if !caller.is_plugin() {
        if !work.is_for_plugins() {
            return Ok(());
        }
        let message = "Only a plugin may do this.";
        return Err(err(errors::NOT_GRANTED, message));
    }
    let (is_granted, right) = if work.is_at_site() {
        (caller.hosts, "hosts")
    } else if work.only_reads() {
        (caller.vcs_read, "vcs.read")
    } else {
        (caller.vcs_write, "vcs.write")
    };
    if is_granted {
        return Ok(());
    }
    let message = format!("Only a plugin whose manifest asks for {right} may do this.");
    Err(err(errors::NOT_GRANTED, message))
}

fn project_root(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> Option<PathBuf> {
    let root = if caller.is_plugin() {
        let projects = host.project?;
        project_of_call(projects, params)?.root
    } else {
        caller.project.clone()
    };
    (!root.is_empty()).then(|| PathBuf::from(root))
}

fn asked_line(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<(SubtitleDocument, usize), Box<ApiError>> {
    let (_, session) = target(host, caller, params)?;
    let id = LineId(params["line"].as_u64().unwrap_or_default());
    let document = session.document();
    match document.row(id) {
        Some(index) => Ok((document.clone(), index)),
        None => Err(err_with(
            errors::NOT_FOUND,
            format!("The Document has no Line {}.", id.0),
            json!({ "line": id.0 }),
        )),
    }
}
