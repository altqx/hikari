use std::sync::Arc;

use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::overview::PullRequestRow;
use crate::hosts::sign_in::{HostSignIn, HostSignIns};
use crate::hosts::{
    CheckItem, CreatePullRequest, GitHostClient, HostInstance, HostKind, HttpRequest, HttpResponse,
    HttpTransport, MergeMethod, NewComment, PullRequest, PullRequestComment, PullRequestState,
    RemoteRepoRef, ReviewEvent, ReviewThread, percent_encode, validate_https_url,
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

    pub(super) fn request_raw(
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
            let problem = match resp.status {
                401 => VcsProblem::SignInNeeded,
                404 => VcsProblem::NoFile,
                _ => VcsProblem::Failed,
            };
            return Err(VcsFailure::new(problem, refusal(resp.status, &scrubbed)));
        }
        Ok(resp)
    }

    /// Where the REST API has this repository.
    pub(super) fn repo_url(&self, repo: &RemoteRepoRef) -> Result<String, VcsFailure> {
        let base = self.base_url()?;
        if self.instance.kind == HostKind::GitLab {
            return Ok(format!(
                "{base}/projects/{}",
                self.encoded_gitlab_project(repo)?
            ));
        }
        let (owner, name) = self.encoded_owner_repo(repo)?;
        Ok(format!("{base}/repos/{owner}/{name}"))
    }

    /// The pages of a list, `most` at the most. `url` ends where the page number goes.
    pub(super) fn pages(
        &self,
        url: &str,
        page_size: usize,
        most: usize,
    ) -> Result<Vec<Value>, VcsFailure> {
        let mut all = Vec::new();
        for page in 1..=most {
            let answer = self.request_json("GET", format!("{url}{page}"), None)?;
            let Value::Array(items) = answer else {
                break;
            };
            let is_last = items.len() < page_size;
            all.extend(items);
            if is_last {
                break;
            }
        }
        Ok(all)
    }

    /// The name of the user's account.
    pub(super) fn user_name(&self) -> Result<String, VcsFailure> {
        let sign_in = self.sign_ins.read(&self.instance.host)?;
        let sign_in = sign_in.ok_or_else(|| {
            VcsFailure::new(
                VcsProblem::SignInNeeded,
                "Nobody is signed in to this site.",
            )
        })?;
        Ok(sign_in.username)
    }

    /// The answer's data. A site can leave out what the token may not see and answer the rest, so
    /// only a missing `needed` counts as a failure.
    pub(super) fn graphql(
        &self,
        query: &str,
        variables: Value,
        needed: &str,
    ) -> Result<Value, VcsFailure> {
        let base = self.base_url()?;
        let mut roots = ["/api/v3", "/api/v4"].into_iter();
        let url = match roots.find_map(|end| base.strip_suffix(end)) {
            Some(root) => format!("{root}/api/graphql"),
            None => format!("{base}/graphql"),
        };
        let body = json!({"query": query, "variables": variables});
        let mut answer = self.request_json("POST", url, Some(body))?;
        if !answer["data"][needed].is_null() {
            return Ok(answer["data"].take());
        }
        let error = &answer["errors"][0];
        let problem = match error["type"].as_str() {
            Some("NOT_FOUND") => VcsProblem::NoFile,
            None if error.is_null() => VcsProblem::NoFile,
            _ => VcsProblem::Failed,
        };
        let message = error["message"].as_str();
        let message = message.unwrap_or("The site doesn't show this repository to your account.");
        Err(VcsFailure::new(problem, message))
    }
}

/// What the site says about a refused request, in its own words.
fn refusal(status: u16, body: &str) -> String {
    let answer: Value = serde_json::from_str(body).unwrap_or_default();
    let mut said = Vec::new();
    for reason in [
        &answer["message"],
        &answer["error"],
        &answer["error_description"],
    ] {
        match reason {
            Value::String(reason) => said.push(reason.clone()),
            Value::Array(reasons) => {
                said.extend(reasons.iter().filter_map(Value::as_str).map(str::to_owned));
            }
            Value::Object(fields) => said.extend(
                fields
                    .iter()
                    .map(|(field, reasons)| format!("{field}: {reasons}")),
            ),
            _ => {}
        }
    }
    let errors = answer["errors"].as_array().into_iter().flatten();
    said.extend(errors.filter_map(|error| {
        let reason = error["message"].as_str().or_else(|| error.as_str());
        reason.map(str::to_owned)
    }));
    let said = if said.is_empty() {
        body.trim()
    } else {
        &said.join(" ")
    };
    let short: String = said.chars().take(300).collect();
    format!("{short} (HTTP {status})")
}

impl<T: HttpTransport> GitHostClient for RestHostClient<T> {
    fn open_pull_requests(&self, repo: &RemoteRepoRef) -> Result<Vec<PullRequestRow>, VcsFailure> {
        let overview = self.overview(repo, None, 1)?;
        Ok(overview.rows(&overview.open).cloned().collect())
    }

    fn checks_of(&self, repo: &RemoteRepoRef, commit: &str) -> Result<Vec<CheckItem>, VcsFailure> {
        self.checks(repo, commit, None)
    }

    fn run_failed_checks_again(
        &self,
        repo: &RemoteRepoRef,
        commit: &str,
    ) -> Result<(), VcsFailure> {
        self.run_failed_again(repo, &self.checks(repo, commit, None)?)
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
        let at = self.repo_url(repo)?;
        let is_other = |from: &&String| !from.eq_ignore_ascii_case(&repo.full_path);
        let from = req.head_repository.as_ref().filter(is_other);
        let draft_title = |mark: &str| {
            if req.draft && !req.title.starts_with(mark) {
                format!("{mark} {}", req.title)
            } else {
                req.title.clone()
            }
        };
        if self.instance.kind == HostKind::GitLab {
            let mut body = json!({
                "title": draft_title("Draft:"),
                "description": req.body,
                "source_branch": req.head_branch,
                "target_branch": req.base_branch,
            });
            let mut source = at.clone();
            if let Some(from) = from {
                body["target_project_id"] = self.request_json("GET", at, None)?["id"].take();
                source = format!("{}/projects/{}", self.base_url()?, percent_encode(from));
            }
            let url = format!("{source}/merge_requests");
            let made = self.request_json("POST", url, Some(body))?;
            return Ok(parse_gitlab_mr(&made));
        }
        let owner = from.and_then(|from| from.split_once('/'));
        let head = match owner {
            Some((owner, _)) => format!("{owner}:{}", req.head_branch),
            None => req.head_branch.clone(),
        };
        let mut body = json!({
            "title": req.title,
            "body": req.body,
            "head": head,
            "base": req.base_branch,
        });
        let url = format!("{at}/pulls");
        if self.instance.kind == HostKind::GitHub {
            body["draft"] = json!(req.draft);
            Ok(parse_github_pr(&self.request_json(
                "POST",
                url,
                Some(body),
            )?))
        } else {
            body["title"] = json!(draft_title("WIP:"));
            Ok(parse_forgejo_pr(&self.request_json(
                "POST",
                url,
                Some(body),
            )?))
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
                let needed = if resolved {
                    "resolveReviewThread"
                } else {
                    "unresolveReviewThread"
                };
                self.graphql(mutation, json!({"id": thread}), needed)?;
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
}

pub(super) fn encode_segment(label: &str, value: &str) -> Result<String, VcsFailure> {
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
