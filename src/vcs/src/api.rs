use std::path::Path;

use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::types::{VcsPort, VcsRefs};

const DEFAULT_COMMITS: usize = 50;

/// Caller identity and grants passed to `vcs.*` API operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcsApiCaller {
    pub id: String,
    pub vcs_read: bool,
    pub all_documents: bool,
}

/// Document lookup seam used by `vcs.refs` and `vcs.show`.
pub trait VcsApiDocumentHost {
    fn active_document_id(&self) -> Option<u64>;
    fn document_path(&self, id: u64) -> Option<String>;
    fn has_document(&self, id: u64) -> bool;
}

/// Project folder lookup seam used by `vcs.refs` when the active document is unsaved.
pub trait VcsApiProjectHost {
    fn project_root(&self) -> Option<String>;
}

/// Host services passed to [`handle_vcs_refs`] and [`handle_vcs_show`].
pub struct VcsApiHost<'a> {
    pub documents: &'a dyn VcsApiDocumentHost,
    pub project: Option<&'a dyn VcsApiProjectHost>,
    pub vcs: Option<&'a dyn VcsPort>,
}

/// API v1 error payload returned by `vcs.*` operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VcsApiError {
    pub code: &'static str,
    pub message: String,
    pub reason: Option<&'static str>,
}

impl VcsApiError {
    pub fn reason_key(&self) -> String {
        format!("{}/{}", self.code, self.reason.unwrap_or(""))
    }
}

pub type VcsApiResult = Result<Value, VcsApiError>;

/// Validates a `vcs.show` `ref` parameter against the API v1 schema pattern.
pub fn is_valid_api_ref(r: &str) -> bool {
    if r.is_empty() || r.len() > 256 {
        return false;
    }
    let bytes = r.as_bytes();
    let is_lead = |b: u8| {
        b.is_ascii_alphanumeric()
            || matches!(b, b'.' | b'_' | b'/' | b'@' | b'{' | b'}' | b'~' | b'^')
    };
    let is_tail = |b: u8| is_lead(b) || b == b'-';
    is_lead(bytes[0]) && bytes[1..].iter().all(|&b| is_tail(b))
}

fn map_failure(f: VcsFailure) -> VcsApiError {
    let (code, reason) = match f.problem {
        VcsProblem::NoGit => ("unavailable", "no_git"),
        VcsProblem::GitTooOld => ("unavailable", "git_too_old"),
        VcsProblem::TimedOut => ("unavailable", "timed_out"),
        VcsProblem::Cancelled => ("unavailable", "cancelled"),
        VcsProblem::NoRepository => ("not_found", "no_repository"),
        VcsProblem::UnsafeRepository => ("refused", "unsafe_repository"),
        VcsProblem::Untrusted => ("refused", "untrusted"),
        VcsProblem::NoRef => ("not_found", "no_ref"),
        VcsProblem::NoFile => ("not_found", "no_file"),
        VcsProblem::TooLarge => ("refused", "too_large"),
        VcsProblem::NotText => ("refused", "not_text"),
        VcsProblem::Conflict => ("refused", "conflict"),
        VcsProblem::Locked => ("busy", "locked"),
        VcsProblem::PushRejected => ("refused", "push_rejected"),
        VcsProblem::SignInNeeded => ("refused", "sign_in_needed"),
        VcsProblem::NoCommitter => ("refused", "no_committer"),
        VcsProblem::NoCredentialStore => ("unavailable", "no_credential_store"),
        VcsProblem::HostNotTrusted => ("refused", "host_not_trusted"),
        VcsProblem::ChangedMeanwhile => ("refused", "changed_meanwhile"),
        VcsProblem::TooManyRequests => ("unavailable", "too_many_requests"),
        VcsProblem::NotInParts => ("refused", "not_in_parts"),
        VcsProblem::UnsavedEdits => ("refused", "unsaved_edits"),
        VcsProblem::Failed => ("unavailable", "failed"),
        VcsProblem::Unreachable => ("unavailable", "unreachable"),
    };
    VcsApiError {
        code,
        message: f.message,
        reason: Some(reason),
    }
}

fn check_access(host: &VcsApiHost<'_>, caller: &VcsApiCaller) -> Result<(), VcsApiError> {
    if !caller.id.starts_with("plugin:") || !caller.vcs_read {
        return Err(VcsApiError {
            code: "not_granted",
            message: "Only a plugin whose manifest asks for vcs.read may read git.".to_owned(),
            reason: None,
        });
    }
    if host.vcs.is_none() {
        return Err(VcsApiError {
            code: "unavailable",
            message: "Git isn't available here.".to_owned(),
            reason: None,
        });
    }
    Ok(())
}

fn no_path() -> VcsApiError {
    VcsApiError {
        code: "not_found",
        message: "The Document was never saved, so it isn't in a repository.".to_owned(),
        reason: Some("no_path"),
    }
}

fn target_document_path(
    host: &VcsApiHost<'_>,
    caller: &VcsApiCaller,
    params: &Value,
) -> Result<Option<String>, VcsApiError> {
    let id = match params.get("document") {
        Some(v) => {
            let Some(doc_id) = v.as_u64() else {
                return Err(VcsApiError {
                    code: "invalid_params",
                    message: "document must be an integer id".to_owned(),
                    reason: None,
                });
            };
            let active = host.documents.active_document_id();
            if Some(doc_id) != active && !caller.all_documents {
                return Err(VcsApiError {
                    code: "not_granted",
                    message: "Reading another document requires all_documents.".to_owned(),
                    reason: None,
                });
            }
            if !host.documents.has_document(doc_id) {
                return Err(VcsApiError {
                    code: "not_found",
                    message: "Document not found.".to_owned(),
                    reason: None,
                });
            }
            doc_id
        }
        None => host
            .documents
            .active_document_id()
            .ok_or_else(|| VcsApiError {
                code: "not_found",
                message: "No active document.".to_owned(),
                reason: None,
            })?,
    };
    Ok(host.documents.document_path(id))
}

fn refs_json(refs: &VcsRefs, file: Option<&str>) -> Value {
    let branches: Vec<Value> = refs
        .branches
        .iter()
        .map(|b| json!({"name": b.name, "commit": b.commit, "current": b.current}))
        .collect();
    let tags: Vec<Value> = refs
        .tags
        .iter()
        .map(|t| json!({"name": t.name, "commit": t.commit}))
        .collect();
    let commits: Vec<Value> = refs
        .commits
        .iter()
        .map(|c| json!({"commit": c.commit, "summary": c.summary, "author": c.author, "time": c.time}))
        .collect();
    let head = if refs.head_commit.is_empty() {
        Value::Null
    } else {
        json!({
            "ref": refs.head.as_deref().map(Value::from).unwrap_or(Value::Null),
            "commit": refs.head_commit,
        })
    };
    let path = file.map(|name| format!("{}{name}", refs.prefix));
    json!({
        "root": refs.root,
        "path": path,
        "head": head,
        "branches": branches,
        "tags": tags,
        "commits": commits,
    })
}

/// Executes API v1 `vcs.refs`.
pub fn handle_vcs_refs(
    host: &VcsApiHost<'_>,
    caller: &VcsApiCaller,
    params: &Value,
) -> VcsApiResult {
    check_access(host, caller)?;
    let Some(obj) = params.as_object() else {
        return Err(VcsApiError {
            code: "invalid_params",
            message: "params must be an object".to_owned(),
            reason: None,
        });
    };
    for key in obj.keys() {
        if key != "limit" && key != "document" {
            return Err(VcsApiError {
                code: "invalid_params",
                message: format!("unknown parameter: {key}"),
                reason: None,
            });
        }
    }
    let limit = match obj.get("limit") {
        Some(v) => {
            let Some(n) = v.as_u64() else {
                return Err(VcsApiError {
                    code: "invalid_params",
                    message: "limit must be a positive integer".to_owned(),
                    reason: None,
                });
            };
            n.clamp(1, 500) as usize
        }
        None => DEFAULT_COMMITS,
    };

    let doc_res = target_document_path(host, caller, params);
    let doc_path = match doc_res {
        Ok(p) => p,
        Err(err) if obj.contains_key("document") => return Err(err),
        Err(err) => {
            if let Some(root) = host.project.and_then(|p| p.project_root()) {
                let found = host.vcs.unwrap().refs(&root, limit).map_err(map_failure)?;
                return Ok(refs_json(&found, None));
            }
            return Err(err);
        }
    };

    let (at, file) = if let Some(path) = doc_path {
        let p = Path::new(&path);
        let dir = p
            .parent()
            .map(|d| d.to_string_lossy().into_owned())
            .unwrap_or_default();
        let name = p.file_name().map(|n| n.to_string_lossy().into_owned());
        (dir, name)
    } else if let Some(root) = host.project.and_then(|p| p.project_root()) {
        (root, None)
    } else {
        return Err(no_path());
    };

    let found = host.vcs.unwrap().refs(&at, limit).map_err(map_failure)?;
    Ok(refs_json(&found, file.as_deref()))
}

/// Executes API v1 `vcs.show`.
pub fn handle_vcs_show(
    host: &VcsApiHost<'_>,
    caller: &VcsApiCaller,
    params: &Value,
) -> VcsApiResult {
    check_access(host, caller)?;
    let Some(obj) = params.as_object() else {
        return Err(VcsApiError {
            code: "invalid_params",
            message: "params must be an object".to_owned(),
            reason: None,
        });
    };
    for key in obj.keys() {
        if key != "ref" && key != "document" {
            return Err(VcsApiError {
                code: "invalid_params",
                message: format!("unknown parameter: {key}"),
                reason: None,
            });
        }
    }
    let Some(reference) = obj.get("ref").and_then(Value::as_str) else {
        return Err(VcsApiError {
            code: "invalid_params",
            message: "ref is required".to_owned(),
            reason: None,
        });
    };
    if !is_valid_api_ref(reference) {
        return Err(VcsApiError {
            code: "invalid_params",
            message: format!("invalid ref: {reference:?}"),
            reason: None,
        });
    }
    let Some(path) = target_document_path(host, caller, params)? else {
        return Err(no_path());
    };
    let shown = host
        .vcs
        .unwrap()
        .show(&path, reference)
        .map_err(map_failure)?;
    Ok(json!({
        "ref": reference,
        "commit": shown.commit,
        "path": shown.path,
        "text": shown.text,
    }))
}
