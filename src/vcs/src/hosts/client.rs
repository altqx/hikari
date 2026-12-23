use std::sync::Arc;

use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::sign_in::{HostSignIn, HostSignIns};
use crate::hosts::{
    CheckItem, CheckStatus, CreatePullRequest, GitHostClient, HostInstance, HostKind, HttpRequest,
    HttpResponse, HttpTransport, MergeMethod, NewComment, PullRequest, PullRequestComment,
    PullRequestState, RemoteRepoRef, ReviewEvent, ReviewThread, percent_encode, validate_https_url,
    validate_path_segment,
};

/// Unified GitHub / GitLab / Forgejo client over an [`HttpTransport`], signed in with [`HostSignIns`].
pub struct RestHostClient<T: HttpTransport> {
    instance: HostInstance,
    transport: T,
    sign_ins: Arc<HostSignIns>,
}

impl<T: HttpTransport> RestHostClient<T> {
    pub fn new(instance: HostInstance, transport: T, sign_ins: Arc<HostSignIns>) -> Self {
        Self {
            instance,
            transport,
            sign_ins,
        }
    }

    pub fn instance(&self) -> &HostInstance {
        &self.instance
    }

    pub(super) fn base_url(&self) -> Result<&str, VcsFailure> {
        Ok(validate_https_url(&self.instance.api_url)?.trim_end_matches('/'))
    }

    fn verify_repo_host(&self, repo: &RemoteRepoRef) -> Result<(), VcsFailure> {
        if !repo.host.eq_ignore_ascii_case(&self.instance.host) {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                format!(
                    "Repository host '{}' does not match configured host '{}'.",
                    repo.host, self.instance.host
                ),
            ));
        }
        Ok(())
    }

    fn encoded_owner_repo(&self, repo: &RemoteRepoRef) -> Result<(String, String), VcsFailure> {
        self.verify_repo_host(repo)?;
        let owner = validate_path_segment("repository owner", &repo.owner)?;
        let name = validate_path_segment("repository name", &repo.repo)?;
        Ok((percent_encode(owner), percent_encode(name)))
    }

    fn encoded_gitlab_project(&self, repo: &RemoteRepoRef) -> Result<String, VcsFailure> {
        self.verify_repo_host(repo)?;
        let segments: Vec<&str> = repo.full_path.split('/').collect();
        if segments.len() < 2 {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                "Invalid GitLab project path for host API request.",
            ));
        }
        for seg in &segments {
            let _ = validate_path_segment("GitLab project segment", seg)?;
        }
        let _ = validate_path_segment("repository name", &repo.repo)?;
        for seg in repo.owner.split('/') {
            let _ = validate_path_segment("repository owner segment", seg)?;
        }
        Ok(percent_encode(&repo.full_path))
    }

    fn headers(&self, sign_in: Option<&HostSignIn>) -> Vec<(String, String)> {
        let mut headers = vec![
            ("Accept".to_owned(), "application/json".to_owned()),
            ("User-Agent".to_owned(), "HikariSub".to_owned()),
        ];
        if self.instance.kind == HostKind::GitHub {
            headers.push(("X-GitHub-Api-Version".to_owned(), "2022-11-28".to_owned()));
        }
        headers.extend(sign_in.map(|sign_in| sign_in.header(self.instance.kind)));
        headers
    }

    pub(super) fn request_json(
        &self,
        method: &str,
        url: String,
        body: Option<Value>,
    ) -> Result<Value, VcsFailure> {
        let resp = self.request_raw(method, url, body)?;
        if resp.body.is_empty() {
            return Ok(Value::Null);
        }
        serde_json::from_slice(&resp.body).map_err(|e| {
            VcsFailure::new(
                VcsProblem::Failed,
                format!("Host returned invalid JSON: {e}"),
            )
        })
    }

    fn request_raw(
        &self,
        method: &str,
        url: String,
        body: Option<Value>,
    ) -> Result<HttpResponse, VcsFailure> {
        let _ = validate_https_url(&self.instance.api_url)?;
        let body = body.map(|v| v.to_string().into_bytes());
        let send = |sign_in: Option<&HostSignIn>| {
            let mut headers = self.headers(sign_in);
            if body.is_some() {
                headers.push(("Content-Type".to_owned(), "application/json".to_owned()));
            }
            self.transport.send(HttpRequest {
                method: method.to_owned(),
                url: url.clone(),
                headers,
                body: body.clone(),
            })
        };
        let mut sign_in = self.sign_ins.current(&self.transport, &self.instance)?;
        let mut resp = send(sign_in.as_ref())?;
        if resp.status == 401
            && let Some(refused) = sign_in
        {
            let next = self
                .sign_ins
                .replace(&self.transport, &self.instance, &refused)?;
            resp = send(Some(&next))?;
            sign_in = Some(next);
        }
        if resp.status < 200 || resp.status >= 300 {
            let excerpt = String::from_utf8_lossy(&resp.body);
            let scrubbed = match &sign_in {
                Some(sign_in) => excerpt.replace(sign_in.access_token(), "[redacted]"),
                None => excerpt.into_owned(),
            };
            let short: String = scrubbed.chars().take(240).collect();
            let problem = match resp.status {
                401 => VcsProblem::SignInNeeded,
                404 => VcsProblem::NoFile,
                _ => VcsProblem::Failed,
            };
            return Err(VcsFailure::new(
                problem,
                format!("Host API error HTTP {}: {}", resp.status, short.trim()),
            ));
        }
        Ok(resp)
    }

    fn github_graphql_url(&self) -> Result<String, VcsFailure> {
        let base = self.base_url()?;
        if let Some(root) = base.strip_suffix("/api/v3") {
            Ok(format!("{root}/api/graphql"))
        } else {
            Ok(format!("{base}/graphql"))
        }
    }
}

impl<T: HttpTransport> GitHostClient for RestHostClient<T> {
    fn list_pull_requests(&self, repo: &RemoteRepoRef) -> Result<Vec<PullRequest>, VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let url = format!("{base}/repos/{owner}/{name}/pulls?state=open");
                let arr = self.request_json("GET", url, None)?;
                Ok(arr
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(parse_github_pr)
                    .collect())
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let url = format!("{base}/projects/{path}/merge_requests?state=opened");
                let arr = self.request_json("GET", url, None)?;
                Ok(arr
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(parse_gitlab_mr)
                    .collect())
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let url = format!("{base}/repos/{owner}/{name}/pulls?state=open");
                let arr = self.request_json("GET", url, None)?;
                Ok(arr
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(parse_forgejo_pr)
                    .collect())
            }
        }
    }

    fn get_pull_request(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
    ) -> Result<(PullRequest, Vec<ReviewThread>), VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let pr_json = self.request_json(
                    "GET",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}"),
                    None,
                )?;
                let pr = parse_github_pr(&pr_json);
                let comments_json = self.request_json(
                    "GET",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}/comments"),
                    None,
                )?;
                let threads = group_github_comments(&comments_json);
                Ok((pr, threads))
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let mr_json = self.request_json(
                    "GET",
                    format!("{base}/projects/{path}/merge_requests/{number}"),
                    None,
                )?;
                let pr = parse_gitlab_mr(&mr_json);
                let disc_json = self.request_json(
                    "GET",
                    format!("{base}/projects/{path}/merge_requests/{number}/discussions"),
                    None,
                )?;
                let threads = parse_gitlab_discussions(&disc_json);
                Ok((pr, threads))
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let pr_json = self.request_json(
                    "GET",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}"),
                    None,
                )?;
                let pr = parse_forgejo_pr(&pr_json);
                let comments_json = self.request_json(
                    "GET",
                    format!("{base}/repos/{owner}/{name}/issues/{number}/comments"),
                    None,
                )?;
                let threads = parse_forgejo_comments(&comments_json);
                Ok((pr, threads))
            }
        }
    }

    fn create_pull_request(
        &self,
        repo: &RemoteRepoRef,
        req: &CreatePullRequest,
    ) -> Result<PullRequest, VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let v = self.request_json(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/pulls"),
                    Some(json!({
                        "title": req.title,
                        "body": req.body,
                        "head": req.head_branch,
                        "base": req.base_branch,
                        "draft": req.draft,
                    })),
                )?;
                Ok(parse_github_pr(&v))
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let title = if req.draft && !req.title.starts_with("Draft: ") {
                    format!("Draft: {}", req.title)
                } else {
                    req.title.clone()
                };
                let v = self.request_json(
                    "POST",
                    format!("{base}/projects/{path}/merge_requests"),
                    Some(json!({
                        "title": title,
                        "description": req.body,
                        "source_branch": req.head_branch,
                        "target_branch": req.base_branch,
                    })),
                )?;
                Ok(parse_gitlab_mr(&v))
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let title = if req.draft && !req.title.starts_with("WIP:") {
                    format!("WIP: {}", req.title)
                } else {
                    req.title.clone()
                };
                let v = self.request_json(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/pulls"),
                    Some(json!({
                        "title": title,
                        "body": req.body,
                        "head": req.head_branch,
                        "base": req.base_branch,
                    })),
                )?;
                Ok(parse_forgejo_pr(&v))
            }
        }
    }

    fn add_comment(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        comment: &NewComment,
    ) -> Result<PullRequestComment, VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let (url, body) = if let Some(reply_id) = &comment.reply_to {
                    let reply = encode_segment("reply_to", reply_id)?;
                    (
                        format!(
                            "{base}/repos/{owner}/{name}/pulls/{number}/comments/{reply}/replies"
                        ),
                        json!({"body": comment.body}),
                    )
                } else if let (Some(path), Some(line)) = (&comment.path, comment.line) {
                    (
                        format!("{base}/repos/{owner}/{name}/pulls/{number}/comments"),
                        json!({
                            "body": comment.body,
                            "path": path,
                            "line": line,
                            "commit_id": comment.commit_id.as_deref().unwrap_or(""),
                        }),
                    )
                } else {
                    (
                        format!("{base}/repos/{owner}/{name}/issues/{number}/comments"),
                        json!({"body": comment.body}),
                    )
                };
                let v = self.request_json("POST", url, Some(body))?;
                Ok(parse_github_comment(&v))
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let (url, body) = if let Some(disc_id) = &comment.reply_to {
                    let disc = encode_segment("reply_to", disc_id)?;
                    (
                        format!(
                            "{base}/projects/{path}/merge_requests/{number}/discussions/{disc}/notes"
                        ),
                        json!({"body": comment.body}),
                    )
                } else if let (Some(file), Some(line)) = (&comment.path, comment.line) {
                    (
                        format!("{base}/projects/{path}/merge_requests/{number}/discussions"),
                        json!({
                            "body": comment.body,
                            "position": {
                                "position_type": "text",
                                "new_path": file,
                                "new_line": line,
                                "head_sha": comment.commit_id.as_deref().unwrap_or(""),
                            }
                        }),
                    )
                } else {
                    (
                        format!("{base}/projects/{path}/merge_requests/{number}/notes"),
                        json!({"body": comment.body}),
                    )
                };
                let v = self.request_json("POST", url, Some(body))?;
                Ok(PullRequestComment {
                    id: id_string(&v["id"]),
                    author: v["author"]["username"]
                        .as_str()
                        .unwrap_or_default()
                        .to_owned(),
                    body: v["body"].as_str().unwrap_or(&comment.body).to_owned(),
                    path: comment.path.clone(),
                    line: comment.line,
                    commit_id: comment.commit_id.clone(),
                    outdated: false,
                })
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let v = self.request_json(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/issues/{number}/comments"),
                    Some(json!({"body": comment.body})),
                )?;
                Ok(PullRequestComment {
                    id: id_string(&v["id"]),
                    author: v["user"]["login"].as_str().unwrap_or_default().to_owned(),
                    body: v["body"].as_str().unwrap_or(&comment.body).to_owned(),
                    path: comment.path.clone(),
                    line: comment.line,
                    commit_id: comment.commit_id.clone(),
                    outdated: false,
                })
            }
        }
    }

    fn submit_review(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        event: ReviewEvent,
        body: &str,
    ) -> Result<(), VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let ev = match event {
                    ReviewEvent::Comment => "COMMENT",
                    ReviewEvent::Approve => "APPROVE",
                    ReviewEvent::RequestChanges => "REQUEST_CHANGES",
                };
                let _ = self.request_json(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}/reviews"),
                    Some(json!({"event": ev, "body": body})),
                )?;
                Ok(())
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                match event {
                    ReviewEvent::Approve => {
                        let _ = self.request_json(
                            "POST",
                            format!("{base}/projects/{path}/merge_requests/{number}/approve"),
                            None,
                        )?;
                    }
                    ReviewEvent::Comment | ReviewEvent::RequestChanges => {
                        if !body.is_empty() {
                            let _ = self.request_json(
                                "POST",
                                format!("{base}/projects/{path}/merge_requests/{number}/notes"),
                                Some(json!({"body": body})),
                            )?;
                        }
                    }
                }
                Ok(())
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let ev = match event {
                    ReviewEvent::Comment => "COMMENT",
                    ReviewEvent::Approve => "APPROVED",
                    ReviewEvent::RequestChanges => "REQUEST_CHANGES",
                };
                let _ = self.request_json(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}/reviews"),
                    Some(json!({"event": ev, "body": body})),
                )?;
                Ok(())
            }
        }
    }

    fn set_thread_resolved(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread_id: &str,
        resolved: bool,
    ) -> Result<(), VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let _ = self.encoded_owner_repo(repo)?;
                let thread = validate_path_segment("thread_id", thread_id)?;
                let mutation = if resolved {
                    "mutation($id: ID!) { resolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }"
                } else {
                    "mutation($id: ID!) { unresolveReviewThread(input: {threadId: $id}) { thread { isResolved } } }"
                };
                let _ = self.request_json(
                    "POST",
                    self.github_graphql_url()?,
                    Some(json!({"query": mutation, "variables": {"id": thread}})),
                )?;
                Ok(())
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let thread = encode_segment("thread_id", thread_id)?;
                let _ = self.request_json(
                    "PUT",
                    format!("{base}/projects/{path}/merge_requests/{number}/discussions/{thread}"),
                    Some(json!({"resolved": resolved})),
                )?;
                Ok(())
            }
            HostKind::Forgejo => {
                let _ = self.encoded_owner_repo(repo)?;
                Err(VcsFailure::new(
                    VcsProblem::Failed,
                    "Forgejo does not expose a thread resolution endpoint on this API version.",
                ))
            }
        }
    }

    fn merge_pull_request(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        method: MergeMethod,
        commit_title: Option<&str>,
    ) -> Result<(), VcsFailure> {
        let base = self.base_url()?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let m = match method {
                    MergeMethod::Merge => "merge",
                    MergeMethod::Squash => "squash",
                    MergeMethod::Rebase => "rebase",
                };
                let mut payload = json!({"merge_method": m});
                if let Some(title) = commit_title {
                    payload["commit_title"] = Value::from(title);
                }
                let _ = self.request_json(
                    "PUT",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}/merge"),
                    Some(payload),
                )?;
                Ok(())
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let mut payload = json!({"squash": method == MergeMethod::Squash});
                if let Some(title) = commit_title {
                    payload["merge_commit_message"] = Value::from(title);
                }
                let _ = self.request_json(
                    "PUT",
                    format!("{base}/projects/{path}/merge_requests/{number}/merge"),
                    Some(payload),
                )?;
                Ok(())
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let m = match method {
                    MergeMethod::Merge => "merge",
                    MergeMethod::Squash => "squash",
                    MergeMethod::Rebase => "rebase",
                };
                let mut payload = json!({"Do": m});
                if let Some(title) = commit_title {
                    payload["MergeTitleField"] = Value::from(title);
                }
                let _ = self.request_json(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/pulls/{number}/merge"),
                    Some(payload),
                )?;
                Ok(())
            }
        }
    }

    fn list_checks(
        &self,
        repo: &RemoteRepoRef,
        git_ref: &str,
    ) -> Result<Vec<CheckItem>, VcsFailure> {
        let base = self.base_url()?;
        let encoded_ref = encode_segment("git_ref", git_ref)?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let mut items = Vec::new();
                let runs = self.request_json(
                    "GET",
                    format!("{base}/repos/{owner}/{name}/commits/{encoded_ref}/check-runs"),
                    None,
                )?;
                for run in runs["check_runs"].as_array().into_iter().flatten() {
                    let status = match (
                        run["status"].as_str().unwrap_or(""),
                        run["conclusion"].as_str().unwrap_or(""),
                    ) {
                        ("completed", "success") => CheckStatus::Passed,
                        ("completed", "failure" | "timed_out" | "cancelled") => CheckStatus::Failed,
                        ("completed", _) => CheckStatus::Neutral,
                        _ => CheckStatus::Running,
                    };
                    items.push(CheckItem {
                        id: id_string(&run["id"]),
                        name: run["name"].as_str().unwrap_or_default().to_owned(),
                        status,
                        details_url: run["html_url"].as_str().map(str::to_owned),
                        can_rerun: status == CheckStatus::Failed,
                    });
                }
                Ok(items)
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let jobs = self.request_json(
                    "GET",
                    format!("{base}/projects/{path}/pipelines/{encoded_ref}/jobs"),
                    None,
                )?;
                Ok(jobs
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|j| {
                        let status = match j["status"].as_str().unwrap_or("") {
                            "success" => CheckStatus::Passed,
                            "failed" | "canceled" => CheckStatus::Failed,
                            "running" | "pending" | "created" => CheckStatus::Running,
                            _ => CheckStatus::Neutral,
                        };
                        CheckItem {
                            id: id_string(&j["id"]),
                            name: j["name"].as_str().unwrap_or_default().to_owned(),
                            status,
                            details_url: j["web_url"].as_str().map(str::to_owned),
                            can_rerun: status == CheckStatus::Failed,
                        }
                    })
                    .collect())
            }
            HostKind::Forgejo => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let statuses = self.request_json(
                    "GET",
                    format!("{base}/repos/{owner}/{name}/commits/{encoded_ref}/statuses"),
                    None,
                )?;
                Ok(statuses
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|s| {
                        let status = match s["status"].as_str().unwrap_or("") {
                            "success" => CheckStatus::Passed,
                            "failure" | "error" => CheckStatus::Failed,
                            "pending" => CheckStatus::Running,
                            _ => CheckStatus::Neutral,
                        };
                        CheckItem {
                            id: id_string(&s["id"]),
                            name: s["context"].as_str().unwrap_or_default().to_owned(),
                            status,
                            details_url: s["target_url"].as_str().map(str::to_owned),
                            can_rerun: false,
                        }
                    })
                    .collect())
            }
        }
    }

    fn rerun_failed_check(&self, repo: &RemoteRepoRef, check_id: &str) -> Result<(), VcsFailure> {
        let base = self.base_url()?;
        let check = encode_segment("check_id", check_id)?;
        match self.instance.kind {
            HostKind::GitHub => {
                let (owner, name) = self.encoded_owner_repo(repo)?;
                let _ = self.request_raw(
                    "POST",
                    format!("{base}/repos/{owner}/{name}/actions/runs/{check}/rerun-failed-jobs"),
                    None,
                )?;
                Ok(())
            }
            HostKind::GitLab => {
                let path = self.encoded_gitlab_project(repo)?;
                let _ = self.request_raw(
                    "POST",
                    format!("{base}/projects/{path}/jobs/{check}/retry"),
                    None,
                )?;
                Ok(())
            }
            HostKind::Forgejo => {
                let _ = self.encoded_owner_repo(repo)?;
                Err(VcsFailure::new(
                    VcsProblem::Failed,
                    "Forgejo check re-run is not supported for commit statuses.",
                ))
            }
        }
    }
}

fn encode_segment(label: &str, value: &str) -> Result<String, VcsFailure> {
    Ok(percent_encode(validate_path_segment(label, value)?))
}

fn id_string(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        _ => String::new(),
    }
}

fn parse_github_pr(v: &Value) -> PullRequest {
    let state = if v["merged_at"].is_string() {
        PullRequestState::Merged
    } else if v["state"].as_str() == Some("closed") {
        PullRequestState::Closed
    } else if v["draft"].as_bool() == Some(true) {
        PullRequestState::Draft
    } else {
        PullRequestState::Open
    };
    PullRequest {
        number: v["number"].as_u64().unwrap_or(0),
        title: v["title"].as_str().unwrap_or_default().to_owned(),
        body: v["body"].as_str().unwrap_or_default().to_owned(),
        state,
        author: v["user"]["login"].as_str().unwrap_or_default().to_owned(),
        head_branch: v["head"]["ref"].as_str().unwrap_or_default().to_owned(),
        head_sha: v["head"]["sha"].as_str().unwrap_or_default().to_owned(),
        base_branch: v["base"]["ref"].as_str().unwrap_or_default().to_owned(),
        url: v["html_url"].as_str().unwrap_or_default().to_owned(),
        mergeable: v["mergeable"].as_bool().unwrap_or(true),
        merge_blocked_reason: v["mergeable_state"]
            .as_str()
            .filter(|s| *s != "clean" && *s != "unstable")
            .map(str::to_owned),
        review_requested: !v["requested_reviewers"]
            .as_array()
            .is_none_or(Vec::is_empty),
    }
}

fn parse_github_comment(v: &Value) -> PullRequestComment {
    PullRequestComment {
        id: id_string(&v["id"]),
        author: v["user"]["login"].as_str().unwrap_or_default().to_owned(),
        body: v["body"].as_str().unwrap_or_default().to_owned(),
        path: v["path"].as_str().map(str::to_owned),
        line: v["line"].as_u64().map(|n| n as u32),
        commit_id: v["commit_id"].as_str().map(str::to_owned),
        outdated: v["position"].is_null() && v["original_line"].is_u64(),
    }
}

fn group_github_comments(v: &Value) -> Vec<ReviewThread> {
    let mut threads: Vec<ReviewThread> = Vec::new();
    for item in v.as_array().into_iter().flatten() {
        let comment = parse_github_comment(item);
        let root_id = item
            .get("in_reply_to_id")
            .filter(|id| !id.is_null())
            .map(id_string)
            .unwrap_or_else(|| comment.id.clone());
        if let Some(existing) = threads.iter_mut().find(|t| t.id == root_id) {
            existing.comments.push(comment);
        } else {
            threads.push(ReviewThread {
                id: root_id,
                path: comment.path.clone().unwrap_or_default(),
                line: comment.line,
                resolved: false,
                outdated: comment.outdated,
                comments: vec![comment],
            });
        }
    }
    threads
}

fn parse_gitlab_mr(v: &Value) -> PullRequest {
    let state = match v["state"].as_str().unwrap_or("") {
        "merged" => PullRequestState::Merged,
        "closed" => PullRequestState::Closed,
        _ if v["draft"].as_bool() == Some(true)
            || v["work_in_progress"].as_bool() == Some(true) =>
        {
            PullRequestState::Draft
        }
        _ => PullRequestState::Open,
    };
    let status = v["detailed_merge_status"].as_str().unwrap_or("mergeable");
    PullRequest {
        number: v["iid"].as_u64().unwrap_or(0),
        title: v["title"].as_str().unwrap_or_default().to_owned(),
        body: v["description"].as_str().unwrap_or_default().to_owned(),
        state,
        author: v["author"]["username"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        head_branch: v["source_branch"].as_str().unwrap_or_default().to_owned(),
        head_sha: v["sha"].as_str().unwrap_or_default().to_owned(),
        base_branch: v["target_branch"].as_str().unwrap_or_default().to_owned(),
        url: v["web_url"].as_str().unwrap_or_default().to_owned(),
        mergeable: status == "mergeable",
        merge_blocked_reason: (status != "mergeable").then(|| status.to_owned()),
        review_requested: !v["reviewers"].as_array().is_none_or(Vec::is_empty),
    }
}

fn parse_gitlab_discussions(v: &Value) -> Vec<ReviewThread> {
    let mut threads = Vec::new();
    for disc in v.as_array().into_iter().flatten() {
        let notes = disc["notes"].as_array().cloned().unwrap_or_default();
        if notes.is_empty() {
            continue;
        }
        let first = &notes[0];
        let path = first["position"]["new_path"]
            .as_str()
            .unwrap_or_default()
            .to_owned();
        let line = first["position"]["new_line"].as_u64().map(|n| n as u32);
        let resolved = first["resolved"].as_bool().unwrap_or(false);
        let comments = notes
            .iter()
            .map(|n| PullRequestComment {
                id: id_string(&n["id"]),
                author: n["author"]["username"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned(),
                body: n["body"].as_str().unwrap_or_default().to_owned(),
                path: n["position"]["new_path"].as_str().map(str::to_owned),
                line: n["position"]["new_line"].as_u64().map(|l| l as u32),
                commit_id: n["position"]["head_sha"].as_str().map(str::to_owned),
                outdated: false,
            })
            .collect();
        threads.push(ReviewThread {
            id: id_string(&disc["id"]),
            path,
            line,
            resolved,
            outdated: false,
            comments,
        });
    }
    threads
}

fn parse_forgejo_pr(v: &Value) -> PullRequest {
    let state = if v["merged"].as_bool() == Some(true) {
        PullRequestState::Merged
    } else if v["state"].as_str() == Some("closed") {
        PullRequestState::Closed
    } else if v["draft"].as_bool() == Some(true) {
        PullRequestState::Draft
    } else {
        PullRequestState::Open
    };
    PullRequest {
        number: v["number"].as_u64().unwrap_or(0),
        title: v["title"].as_str().unwrap_or_default().to_owned(),
        body: v["body"].as_str().unwrap_or_default().to_owned(),
        state,
        author: v["user"]["login"].as_str().unwrap_or_default().to_owned(),
        head_branch: v["head"]["ref"].as_str().unwrap_or_default().to_owned(),
        head_sha: v["head"]["sha"].as_str().unwrap_or_default().to_owned(),
        base_branch: v["base"]["ref"].as_str().unwrap_or_default().to_owned(),
        url: v["html_url"].as_str().unwrap_or_default().to_owned(),
        mergeable: v["mergeable"].as_bool().unwrap_or(true),
        merge_blocked_reason: None,
        review_requested: !v["requested_reviewers"]
            .as_array()
            .is_none_or(Vec::is_empty),
    }
}

fn parse_forgejo_comments(v: &Value) -> Vec<ReviewThread> {
    v.as_array()
        .into_iter()
        .flatten()
        .map(|c| {
            let comment = PullRequestComment {
                id: id_string(&c["id"]),
                author: c["user"]["login"].as_str().unwrap_or_default().to_owned(),
                body: c["body"].as_str().unwrap_or_default().to_owned(),
                path: None,
                line: None,
                commit_id: None,
                outdated: false,
            };
            ReviewThread {
                id: comment.id.clone(),
                path: String::new(),
                line: None,
                resolved: false,
                outdated: false,
                comments: vec![comment],
            }
        })
        .collect()
}
