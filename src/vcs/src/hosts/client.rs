use std::sync::Arc;

use serde_json::{Value, json};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::discussion::{Discussion, Thread};
use crate::hosts::overview::PullRequestRow;
use crate::hosts::read::{missing, text};
use crate::hosts::review::NewReview;
use crate::hosts::sign_in::{HostSignIn, HostSignIns};
use crate::hosts::{
    CheckItem, CreatePullRequest, CreatedPullRequest, GitHostClient, HostInstance, HostKind,
    HttpRequest, HttpResponse, HttpTransport, MergeMethod, RemoteRepoRef, percent_encode,
    validate_https_url, validate_path_segment,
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

    pub(super) fn sign_in(&self) -> Result<HostSignIn, VcsFailure> {
        let sign_in = self.sign_ins.read(&self.instance.host)?;
        let nobody = "Nobody is signed in to this site.";
        sign_in.ok_or_else(|| VcsFailure::new(VcsProblem::SignInNeeded, nobody))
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
            _ => VcsProblem::Failed,
        };
        let message = error["message"].as_str();
        Err(message.map_or_else(missing, |message| VcsFailure::new(problem, message)))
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
        Ok(overview.open_rows().cloned().collect())
    }

    fn discussion(&self, repo: &RemoteRepoRef, number: u64) -> Result<Discussion, VcsFailure> {
        self.read_discussion(repo, number)
    }

    fn comment(&self, repo: &RemoteRepoRef, number: u64, body: &str) -> Result<(), VcsFailure> {
        self.send_comment(repo, number, body)
    }

    fn reply(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread: &Thread,
        body: &str,
    ) -> Result<(), VcsFailure> {
        self.send_reply(repo, number, thread, body)
    }

    fn set_resolved(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread: &str,
        is_resolved: bool,
    ) -> Result<(), VcsFailure> {
        self.resolve_thread(repo, number, thread, is_resolved)
    }

    fn submit_review(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        review: &NewReview,
    ) -> Result<(), VcsFailure> {
        self.send_review(repo, about, review)
    }

    fn merge(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        method: MergeMethod,
    ) -> Result<(), VcsFailure> {
        self.merge_request(repo, about, method)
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

    fn create_pull_request(
        &self,
        repo: &RemoteRepoRef,
        req: &CreatePullRequest,
    ) -> Result<CreatedPullRequest, VcsFailure> {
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
            return created(&made, "iid", "web_url");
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
        } else {
            body["title"] = json!(draft_title("WIP:"));
        }
        let made = self.request_json("POST", url, Some(body))?;
        created(&made, "number", "html_url")
    }
}

fn created(made: &Value, number: &str, url: &str) -> Result<CreatedPullRequest, VcsFailure> {
    Ok(CreatedPullRequest {
        number: made[number].as_u64().ok_or_else(missing)?,
        url: text(made, url),
    })
}

pub(super) fn encode_segment(label: &str, value: &str) -> Result<String, VcsFailure> {
    Ok(percent_encode(validate_path_segment(label, value)?))
}
