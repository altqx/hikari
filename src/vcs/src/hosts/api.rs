use serde_json::{Value, json};

use crate::api::{VcsApiError, VcsApiResult};
use crate::error::VcsFailure;
use crate::hosts::discussion::{Discussion, TextLine};
use crate::hosts::review::{LineComment, NewReview};
use crate::hosts::{
    CreatePullRequest, GitHostClient, HostAccount, MergeMethod, RemoteRepoRef, ReviewEvent,
    parse_remote_url, validate_path_segment,
};

/// Caller grants for `hosts.*` API v1 operations.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostsApiCaller {
    pub id: String,
    pub hosts: bool,
}

/// Host services exposed to `hosts.*` API v1 handlers (never exposes secret tokens).
pub struct HostsApiContext<'a> {
    pub accounts: &'a [HostAccount],
    pub client: Option<&'a dyn GitHostClient>,
    pub default_repo: Option<&'a RemoteRepoRef>,
}

/// Dispatches ADR 0035 `hosts.*` API v1 operations with permission gating and token redaction.
pub fn handle_hosts_operation(
    ctx: &HostsApiContext<'_>,
    caller: &HostsApiCaller,
    op: &str,
    params: &Value,
) -> VcsApiResult {
    if !caller.hosts {
        return Err(VcsApiError {
            code: "not_granted",
            message: "Calling hosts.* operations requires the hosts permission.".to_owned(),
            reason: None,
        });
    }

    if op == "hosts.instances" {
        let list: Vec<Value> = ctx
            .accounts
            .iter()
            .map(|a| {
                json!({
                    "host": a.host,
                    "kind": a.kind,
                    "api_url": a.api_url,
                    "username": a.username,
                    "sign_in_method": a.sign_in_method,
                    "scopes": a.scopes,
                })
            })
            .collect();
        return Ok(json!({"instances": list}));
    }

    let Some(client) = ctx.client else {
        return Err(VcsApiError {
            code: "unavailable",
            message: "No signed-in Git host client is configured for this repository.".to_owned(),
            reason: None,
        });
    };

    let repo = resolve_repo(ctx, params)?;
    match op {
        "hosts.pull_requests" => {
            let prs = client.open_pull_requests(&repo).map_err(map_host_err)?;
            Ok(json!({"pull_requests": prs}))
        }
        "hosts.pull_request" => {
            let number = req_u64(params, "number")?;
            let read = client.discussion(&repo, number).map_err(map_host_err)?;
            Ok(json!(read))
        }
        "hosts.pull_request_create" => {
            let req = CreatePullRequest {
                title: req_str(params, "title")?.to_owned(),
                body: params
                    .get("body")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned(),
                head_branch: req_str(params, "head")?.to_owned(),
                head_repository: None,
                base_branch: req_str(params, "base")?.to_owned(),
                draft: params
                    .get("draft")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
            };
            let pr = client
                .create_pull_request(&repo, &req)
                .map_err(map_host_err)?;
            Ok(json!({"pull_request": pr}))
        }
        "hosts.comment" => {
            let number = req_u64(params, "number")?;
            let body = req_str(params, "body")?;
            if let Some(thread) = params.get("thread_id").and_then(Value::as_str) {
                let read = client.discussion(&repo, number).map_err(map_host_err)?;
                let thread = read.threads.iter().find(|known| known.id == thread);
                let thread = thread.ok_or_else(|| VcsApiError {
                    code: "not_found",
                    message: "The pull request has no such thread.".to_owned(),
                    reason: None,
                })?;
                client
                    .reply(&repo, number, thread, body)
                    .map_err(map_host_err)?;
            } else if let Some(path) = params.get("path").and_then(Value::as_str) {
                let line = |key: &str| params.get(key)?.as_u64()?.try_into().ok();
                let comment = LineComment {
                    path: path.to_owned(),
                    old_path: params
                        .get("old_path")
                        .and_then(Value::as_str)
                        .map(str::to_owned),
                    line: TextLine {
                        old: line("old_line"),
                        new: line("line"),
                    },
                    body: body.to_owned(),
                };
                if comment.line.old.is_none() && comment.line.new.is_none() {
                    return Err(VcsApiError {
                        code: "invalid_params",
                        message: "line or old_line is required with path".to_owned(),
                        reason: None,
                    });
                }
                let review = NewReview {
                    event: ReviewEvent::Comment,
                    body: String::new(),
                    comments: vec![comment],
                };
                let read = client.discussion(&repo, number).map_err(map_host_err)?;
                submit(client, &repo, &read, &review)?;
            } else {
                client.comment(&repo, number, body).map_err(map_host_err)?;
            }
            Ok(json!({"ok": true}))
        }
        "hosts.review_submit" => {
            let number = req_u64(params, "number")?;
            let event = match req_str(params, "event")? {
                "comment" => ReviewEvent::Comment,
                "approve" => ReviewEvent::Approve,
                "request_changes" => ReviewEvent::RequestChanges,
                other => {
                    return Err(VcsApiError {
                        code: "invalid_params",
                        message: format!("unknown review event: {other}"),
                        reason: None,
                    });
                }
            };
            let body = params
                .get("body")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let review = NewReview {
                event,
                body: body.to_owned(),
                comments: Vec::new(),
            };
            let read = client.discussion(&repo, number).map_err(map_host_err)?;
            submit(client, &repo, &read, &review)?;
            Ok(json!({"ok": true}))
        }
        "hosts.thread_resolve" => {
            let number = req_u64(params, "number")?;
            let thread_id = validate_path_segment("thread_id", req_str(params, "thread_id")?)
                .map_err(invalid_param_err)?;
            let resolved = params
                .get("resolved")
                .and_then(Value::as_bool)
                .unwrap_or(true);
            client
                .set_resolved(&repo, number, thread_id, resolved)
                .map_err(map_host_err)?;
            Ok(json!({"ok": true}))
        }
        "hosts.merge" => {
            let number = req_u64(params, "number")?;
            let method = match params
                .get("method")
                .and_then(Value::as_str)
                .unwrap_or("merge")
            {
                "merge" => MergeMethod::Merge,
                "squash" => MergeMethod::Squash,
                "rebase" => MergeMethod::Rebase,
                other => {
                    return Err(VcsApiError {
                        code: "invalid_params",
                        message: format!("unknown merge method: {other}"),
                        reason: None,
                    });
                }
            };
            let read = client.discussion(&repo, number).map_err(map_host_err)?;
            client.merge(&repo, &read, method).map_err(map_host_err)?;
            Ok(json!({"ok": true}))
        }
        "hosts.checks" => {
            let git_ref =
                validate_path_segment("ref", req_str(params, "ref")?).map_err(invalid_param_err)?;
            let checks = client.checks_of(&repo, git_ref).map_err(map_host_err)?;
            Ok(json!({"checks": checks}))
        }
        "hosts.checks_rerun" => {
            let git_ref =
                validate_path_segment("ref", req_str(params, "ref")?).map_err(invalid_param_err)?;
            client
                .run_failed_checks_again(&repo, git_ref)
                .map_err(map_host_err)?;
            Ok(json!({"ok": true}))
        }
        _ => Err(VcsApiError {
            code: "not_found",
            message: format!("unknown hosts operation: {op}"),
            reason: None,
        }),
    }
}

fn resolve_repo(ctx: &HostsApiContext<'_>, params: &Value) -> Result<RemoteRepoRef, VcsApiError> {
    if let Some(url) = params.get("remote_url").and_then(Value::as_str) {
        let parsed = parse_remote_url(url).ok_or_else(|| VcsApiError {
            code: "invalid_params",
            message: format!("invalid remote_url: {url}"),
            reason: None,
        })?;
        if let Some(default) = ctx.default_repo
            && !parsed.host.eq_ignore_ascii_case(&default.host)
        {
            return Err(VcsApiError {
                code: "invalid_params",
                message: "remote_url host does not match the active repository host.".to_owned(),
                reason: None,
            });
        }
        return Ok(parsed);
    }
    ctx.default_repo.cloned().ok_or_else(|| VcsApiError {
        code: "not_found",
        message: "No repository remote is available.".to_owned(),
        reason: None,
    })
}

fn invalid_param_err(f: VcsFailure) -> VcsApiError {
    VcsApiError {
        code: "invalid_params",
        message: f.message,
        reason: None,
    }
}

fn req_str<'a>(params: &'a Value, key: &str) -> Result<&'a str, VcsApiError> {
    params
        .get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| VcsApiError {
            code: "invalid_params",
            message: format!("{key} is required"),
            reason: None,
        })
}

fn req_u64(params: &Value, key: &str) -> Result<u64, VcsApiError> {
    params
        .get(key)
        .and_then(Value::as_u64)
        .ok_or_else(|| VcsApiError {
            code: "invalid_params",
            message: format!("{key} must be an integer"),
            reason: None,
        })
}

fn map_host_err(f: VcsFailure) -> VcsApiError {
    VcsApiError {
        code: "unavailable",
        message: f.message,
        reason: Some("host_error"),
    }
}

fn submit(
    client: &dyn GitHostClient,
    repo: &RemoteRepoRef,
    about: &Discussion,
    review: &NewReview,
) -> Result<(), VcsApiError> {
    let sent = client.submit_review(repo, about, review);
    match sent.map_err(map_host_err)? {
        Some(unsent) => Err(map_host_err(unsent.failure)),
        None => Ok(()),
    }
}
