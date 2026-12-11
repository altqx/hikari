pub mod accounts;
pub mod api;
pub mod client;

use serde::{Deserialize, Serialize};

use crate::error::VcsFailure;

/// Supported Git hosting platforms per ADR 0035 (Q832).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostKind {
    GitHub,
    GitLab,
    Forgejo,
}

/// How an Account authenticated against a Host instance.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SignInMethod {
    DeviceCode,
    BrowserPkce,
    Token,
}

/// Saved Host instance configuration (never stores credentials).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostInstance {
    pub host: String,
    pub kind: HostKind,
    pub api_url: String,
    pub client_id: Option<String>,
}

impl HostInstance {
    pub fn github_com() -> Self {
        Self {
            host: "github.com".to_owned(),
            kind: HostKind::GitHub,
            api_url: "https://api.github.com".to_owned(),
            client_id: None,
        }
    }

    pub fn gitlab_com() -> Self {
        Self {
            host: "gitlab.com".to_owned(),
            kind: HostKind::GitLab,
            api_url: "https://gitlab.com/api/v4".to_owned(),
            client_id: None,
        }
    }

    pub fn codeberg_org() -> Self {
        Self {
            host: "codeberg.org".to_owned(),
            kind: HostKind::Forgejo,
            api_url: "https://codeberg.org/api/v1".to_owned(),
            client_id: None,
        }
    }
}

/// Public Account metadata exposed to UI and plugins (deliberately holds no secret token).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostAccount {
    pub host: String,
    pub kind: HostKind,
    pub api_url: String,
    pub username: String,
    pub sign_in_method: SignInMethod,
    pub scopes: Vec<String>,
}

/// Parsed repository coordinates from a Git remote URL.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RemoteRepoRef {
    pub host: String,
    pub owner: String,
    pub repo: String,
    pub full_path: String,
}

/// Parses an HTTPS, SSH (`ssh://`), or SCP-style (`git@host:owner/repo.git`) Git remote URL.
pub fn parse_remote_url(url: &str) -> Option<RemoteRepoRef> {
    let trimmed = url.trim().trim_end_matches('/');
    let (host_part, path_part) = if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("ssh://"))
    {
        let slash = rest.find('/')?;
        let authority = &rest[..slash];
        let host_with_port = authority.rsplit('@').next().unwrap_or(authority);
        let host = host_with_port.split(':').next().unwrap_or(host_with_port);
        (host, &rest[slash + 1..])
    } else if let Some((left, right)) = trimmed.split_once(':') {
        if left.contains('/') {
            return None;
        }
        let host = left.rsplit('@').next().unwrap_or(left);
        (host, right)
    } else {
        return None;
    };

    if host_part.is_empty() {
        return None;
    }
    let clean_path = path_part
        .trim_start_matches('/')
        .strip_suffix(".git")
        .unwrap_or(path_part.trim_start_matches('/'))
        .trim_end_matches('/');
    let (owner, repo) = clean_path.rsplit_once('/')?;
    if owner.is_empty() || repo.is_empty() {
        return None;
    }
    Some(RemoteRepoRef {
        host: host_part.to_ascii_lowercase(),
        owner: owner.to_owned(),
        repo: repo.to_owned(),
        full_path: clean_path.to_owned(),
    })
}

/// Lifecycle state of a pull request / merge request.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum PullRequestState {
    Open,
    Draft,
    Merged,
    Closed,
}

/// Pull request / merge request summary and metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequest {
    pub number: u64,
    pub title: String,
    pub body: String,
    pub state: PullRequestState,
    pub author: String,
    pub head_branch: String,
    pub head_sha: String,
    pub base_branch: String,
    pub url: String,
    pub mergeable: bool,
    pub merge_blocked_reason: Option<String>,
    pub review_requested: bool,
}

/// One comment inside a pull request conversation or inline review thread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct PullRequestComment {
    pub id: String,
    pub author: String,
    pub body: String,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub commit_id: Option<String>,
    pub outdated: bool,
}

/// Inline review thread anchored to a file and text line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReviewThread {
    pub id: String,
    pub path: String,
    pub line: Option<u32>,
    pub resolved: bool,
    pub outdated: bool,
    pub comments: Vec<PullRequestComment>,
}

/// Review submission verdict.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ReviewEvent {
    Comment,
    Approve,
    RequestChanges,
}

/// Pull request merge strategy.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum MergeMethod {
    Merge,
    Squash,
    Rebase,
}

/// Normalized CI Check status across GitHub, GitLab, and Forgejo (Q857).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum CheckStatus {
    Passed,
    Failed,
    Running,
    Neutral,
}

/// One CI Check run, commit status, or pipeline job.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CheckItem {
    pub id: String,
    pub name: String,
    pub status: CheckStatus,
    pub details_url: Option<String>,
    pub can_rerun: bool,
}

/// Parameters for creating a pull request / merge request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePullRequest {
    pub title: String,
    pub body: String,
    pub head_branch: String,
    pub base_branch: String,
    pub draft: bool,
}

/// Parameters for posting a PR conversation or inline review comment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NewComment {
    pub body: String,
    pub path: Option<String>,
    pub line: Option<u32>,
    pub commit_id: Option<String>,
    pub reply_to: Option<String>,
}

/// Outbound HTTP request executed by [`HttpTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

/// HTTP response returned by [`HttpTransport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Pluggable HTTP transport (implemented with `ureq` in production and loopback TCP in tests).
pub trait HttpTransport: Send + Sync {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure>;
}

/// Unified pull-request and CI-checks client across GitHub, GitLab, and Forgejo.
pub trait GitHostClient: Send + Sync {
    fn list_pull_requests(&self, repo: &RemoteRepoRef) -> Result<Vec<PullRequest>, VcsFailure>;
    fn get_pull_request(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
    ) -> Result<(PullRequest, Vec<ReviewThread>), VcsFailure>;
    fn create_pull_request(
        &self,
        repo: &RemoteRepoRef,
        req: &CreatePullRequest,
    ) -> Result<PullRequest, VcsFailure>;
    fn add_comment(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        comment: &NewComment,
    ) -> Result<PullRequestComment, VcsFailure>;
    fn submit_review(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        event: ReviewEvent,
        body: &str,
    ) -> Result<(), VcsFailure>;
    fn set_thread_resolved(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread_id: &str,
        resolved: bool,
    ) -> Result<(), VcsFailure>;
    fn merge_pull_request(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        method: MergeMethod,
        commit_title: Option<&str>,
    ) -> Result<(), VcsFailure>;
    fn list_checks(
        &self,
        repo: &RemoteRepoRef,
        git_ref: &str,
    ) -> Result<Vec<CheckItem>, VcsFailure>;
    fn rerun_failed_check(&self, repo: &RemoteRepoRef, check_id: &str) -> Result<(), VcsFailure>;
}
