pub mod accounts;
mod checks;
pub mod client;
mod committer;
pub mod discussion;
pub mod flows;
pub mod overview;
mod read;
pub mod repositories;
pub mod review;
pub mod shared;
pub mod sign_in;
pub mod transport;
mod verified;
pub mod words;

use std::collections::BTreeMap;
use std::fmt;
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::discussion::{Discussion, Thread};
use crate::hosts::overview::PullRequestRow;
use crate::hosts::review::{NewReview, Unsent};

/// Supported Git hosting platforms per ADR 0035 (Q832).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HostKind {
    GitHub,
    GitLab,
    Forgejo,
}

impl HostKind {
    /// Its name in the `hosts.instances` setting.
    fn saved_name(self) -> &'static str {
        match self {
            Self::GitHub => "github",
            Self::GitLab => "gitlab",
            Self::Forgejo => "forgejo",
        }
    }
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
            client_id: registered_client_id("github.com"),
        }
    }

    pub fn gitlab_com() -> Self {
        Self {
            host: "gitlab.com".to_owned(),
            kind: HostKind::GitLab,
            api_url: "https://gitlab.com/api/v4".to_owned(),
            client_id: registered_client_id("gitlab.com"),
        }
    }

    pub fn codeberg_org() -> Self {
        Self {
            host: "codeberg.org".to_owned(),
            kind: HostKind::Forgejo,
            api_url: "https://codeberg.org/api/v1".to_owned(),
            client_id: registered_client_id("codeberg.org"),
        }
    }
}

impl HostInstance {
    /// The sites that HikariSub knows from the start.
    pub fn built_in() -> [Self; 3] {
        [Self::github_com(), Self::gitlab_com(), Self::codeberg_org()]
    }

    /// Reads what [`Self::saved`] wrote.
    pub fn read_saved(text: &str) -> Option<Self> {
        let mut parts = text.split_whitespace();
        let (kind, api_url, client_id) = (parts.next()?, parts.next()?, parts.next());
        let kinds = [HostKind::GitHub, HostKind::GitLab, HostKind::Forgejo];
        let kind = kinds.into_iter().find(|it| it.saved_name() == kind)?;
        let is_whole = parts.next().is_none();
        is_whole.then(|| Self::at(kind, api_url, client_id))?
    }

    /// A site that the user describes. Without the client ID of an app registered there, it takes
    /// a token only.
    pub fn at(kind: HostKind, api_url: &str, client_id: Option<&str>) -> Option<Self> {
        let client_id = client_id.map(str::trim).filter(|id| !id.is_empty());
        if client_id.is_some_and(|id| !is_client_id(id)) {
            return None;
        }
        let api_url = api_url.trim().trim_end_matches('/');
        let rest = validate_https_url(api_url).ok()?.strip_prefix("https://")?;
        let (_, host) = normalize_https_origin(rest.split('/').next()?).ok()?;
        Some(Self {
            host,
            kind,
            api_url: api_url.to_owned(),
            client_id: client_id.map(str::to_owned),
        })
    }

    /// This site as one entry of the `hosts.instances` setting.
    pub fn saved(&self) -> String {
        let parts = [
            Some(self.kind.saved_name()),
            Some(&*self.api_url),
            self.client_id.as_deref(),
        ];
        parts.into_iter().flatten().collect::<Vec<_>>().join(" ")
    }

    /// Whether a sign-in made at `before` is still good here.
    pub fn keeps_sign_in_of(&self, before: &Self) -> bool {
        let is_same_app = before.client_id.is_none() || before.client_id == self.client_id;
        self.kind == before.kind && self.api_url == before.api_url && is_same_app
    }

    pub(crate) fn device_code_url(&self) -> Option<String> {
        let path = match self.kind {
            HostKind::GitHub => "/login/device/code",
            HostKind::GitLab => "/oauth/authorize_device",
            HostKind::Forgejo => return None,
        };
        Some(format!("{}{path}", self.web_url()))
    }

    pub(crate) fn authorize_url(&self) -> Option<String> {
        let path = match self.kind {
            HostKind::GitHub => return None,
            HostKind::GitLab => "/oauth/authorize",
            HostKind::Forgejo => "/login/oauth/authorize",
        };
        Some(format!("{}{path}", self.web_url()))
    }

    /// The ways to sign in here, the best one first.
    pub fn sign_in_methods(&self) -> Vec<SignInMethod> {
        let has_app = self.client_id.is_some();
        let by_code = self.device_code_url().filter(|_| has_app);
        let in_browser = self.authorize_url().filter(|_| has_app);
        let methods = [
            by_code.map(|_| SignInMethod::DeviceCode),
            in_browser.map(|_| SignInMethod::BrowserPkce),
            Some(SignInMethod::Token),
        ];
        methods.into_iter().flatten().collect()
    }

    /// The address of the site itself, where people sign in.
    pub fn web_url(&self) -> &str {
        let api = self.api_url.trim_end_matches('/');
        if api == "https://api.github.com" {
            return "https://github.com";
        }
        ["/api/v4", "/api/v3", "/api/v1"]
            .iter()
            .find_map(|end| api.strip_suffix(end))
            .unwrap_or(api)
    }

    /// The page where the user makes a repository.
    pub fn new_repository_page(&self) -> String {
        let page = match self.kind {
            HostKind::GitHub => "new",
            HostKind::GitLab => "projects/new",
            HostKind::Forgejo => "repo/create",
        };
        format!("{}/{page}", self.web_url())
    }

    /// The page of `repo`.
    pub fn repository_page(&self, repo: &RemoteRepoRef) -> String {
        format!("{}/{}", self.web_url(), repo.full_path)
    }

    /// Whether Git may get this Host's token for `address`: over HTTPS, and for the same host and
    /// port only.
    pub fn is_at(&self, address: &str) -> bool {
        let origin = |url: &str| {
            let rest = url.strip_prefix("https://")?;
            let authority = rest.split('/').next()?.to_ascii_lowercase();
            let authority = authority.strip_suffix(":443").unwrap_or(&authority);
            parse_authority(authority).ok()?;
            Some(authority.to_owned())
        };
        origin(address).is_some_and(|asked| origin(self.web_url()) == Some(asked))
    }

    pub(crate) fn token_url(&self) -> String {
        let path = match self.kind {
            HostKind::GitHub | HostKind::Forgejo => "/login/oauth/access_token",
            HostKind::GitLab => "/oauth/token",
        };
        format!("{}{path}", self.web_url())
    }

    /// The rights a sign-in asks for. Forgejo reads an empty list as every right.
    pub fn scopes(&self) -> &'static str {
        match self.kind {
            HostKind::GitHub => "repo workflow read:org",
            HostKind::GitLab => "api",
            HostKind::Forgejo => "write:repository write:issue read:user read:organization",
        }
    }
}

fn is_client_id(text: &str) -> bool {
    const LONGEST: usize = 200;
    text.len() <= LONGEST && text.bytes().all(|byte| byte.is_ascii_graphic())
}

fn registered_client_id(host: &str) -> Option<String> {
    let ids: BTreeMap<String, Option<String>> =
        serde_json::from_str(include_str!("client_ids.json")).expect("client_ids.json is valid");
    ids.get(host).cloned().flatten()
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
    if url.chars().any(char::is_control) {
        return None;
    }
    let trimmed = url.trim_matches(' ').trim_end_matches('/');
    if trimmed.is_empty()
        || trimmed
            .chars()
            .any(|c| c.is_whitespace() || matches!(c, '?' | '#' | '\\'))
    {
        return None;
    }
    let (host_part, path_part) = if let Some(rest) = trimmed
        .strip_prefix("https://")
        .or_else(|| trimmed.strip_prefix("http://"))
        .or_else(|| trimmed.strip_prefix("ssh://"))
    {
        let slash = rest.find('/')?;
        let authority = &rest[..slash];
        let host_with_port = authority.rsplit('@').next().unwrap_or(authority);
        let host = parse_authority(host_with_port).ok()?;
        (host, &rest[slash + 1..])
    } else if let Some((left, right)) = trimmed.split_once(':') {
        if left.contains('/') {
            return None;
        }
        let host_raw = left.rsplit('@').next().unwrap_or(left);
        let host = parse_authority(host_raw).ok()?;
        (host, right)
    } else {
        return None;
    };

    let raw_path = path_part.trim_start_matches('/');
    let clean_path = raw_path
        .strip_suffix(".git")
        .unwrap_or(raw_path)
        .trim_end_matches('/');
    let segments: Vec<&str> = clean_path.split('/').collect();
    if segments.len() < 2 {
        return None;
    }
    for seg in &segments {
        if validate_path_segment("remote path segment", seg).is_err() {
            return None;
        }
    }
    let (owner, repo) = clean_path.rsplit_once('/')?;
    Some(RemoteRepoRef {
        host: host_part.to_ascii_lowercase(),
        owner: owner.to_owned(),
        repo: repo.to_owned(),
        full_path: clean_path.to_owned(),
    })
}

pub(crate) fn percent_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

pub(crate) fn validate_path_segment<'a>(
    label: &str,
    value: &'a str,
) -> Result<&'a str, VcsFailure> {
    if value.is_empty()
        || value == "."
        || value == ".."
        || value
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\' | '?' | '#'))
    {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            format!("Invalid {label} for host API request."),
        ));
    }
    Ok(value)
}

pub(crate) fn normalize_https_origin(input: &str) -> Result<(String, String), VcsFailure> {
    if input.chars().any(char::is_control) {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host origin contains control characters.",
        ));
    }
    let trimmed = input.trim_matches(' ').trim_end_matches('/');
    if trimmed.is_empty() || trimmed.chars().any(char::is_whitespace) {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host origin must be a non-empty HTTPS host without whitespace.",
        ));
    }
    let authority = if let Some(rest) = trimmed.strip_prefix("https://") {
        rest
    } else if trimmed.contains("://") {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host origin must use https://.",
        ));
    } else {
        trimmed
    };
    if authority
        .chars()
        .any(|c| matches!(c, '/' | '\\' | '@' | '?' | '#'))
    {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host origin must not include userinfo, path, query, or fragment.",
        ));
    }
    let host = parse_authority(authority)?;
    Ok((format!("https://{authority}"), host.to_ascii_lowercase()))
}

pub(crate) fn validate_https_url(url: &str) -> Result<&str, VcsFailure> {
    if url.is_empty()
        || url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '?' | '#' | '\\'))
    {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host URL must be a valid https:// URL without whitespace, query, or fragment.",
        ));
    }
    let Some(rest) = url.strip_prefix("https://") else {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host URL must use https://.",
        ));
    };
    let (authority, path) = match rest.find('/') {
        Some(idx) => (&rest[..idx], &rest[idx + 1..]),
        None => (rest, ""),
    };
    if authority.contains('@') {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Host URL must not contain userinfo.",
        ));
    }
    let _ = parse_authority(authority)?;
    if !path.is_empty() {
        for seg in path.trim_end_matches('/').split('/') {
            if seg == "." || seg == ".." {
                return Err(VcsFailure::new(
                    VcsProblem::Failed,
                    "Host URL path must not contain dot segments.",
                ));
            }
        }
    }
    Ok(url)
}

fn parse_authority(authority: &str) -> Result<&str, VcsFailure> {
    if authority.is_empty()
        || authority.chars().any(|c| {
            c.is_control() || c.is_whitespace() || matches!(c, '/' | '\\' | '@' | '?' | '#')
        })
    {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "Invalid host authority.",
        ));
    }
    let (host, port_opt) = if let Some(rest) = authority.strip_prefix('[') {
        let Some((ipv6, after)) = rest.split_once(']') else {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                "Invalid IPv6 host authority.",
            ));
        };
        if ipv6.is_empty()
            || !ipv6
                .bytes()
                .all(|b| b.is_ascii_hexdigit() || matches!(b, b':' | b'.'))
        {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                "Invalid IPv6 host authority.",
            ));
        }
        let port_opt = if after.is_empty() {
            None
        } else if let Some(p) = after.strip_prefix(':') {
            Some(p)
        } else {
            return Err(VcsFailure::new(
                VcsProblem::Failed,
                "Invalid host port suffix.",
            ));
        };
        (ipv6, port_opt)
    } else if let Some((h, p)) = authority.split_once(':') {
        (h, Some(p))
    } else {
        (authority, None)
    };

    if host.is_empty()
        || host == "."
        || host == ".."
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'-' | b':'))
    {
        return Err(VcsFailure::new(VcsProblem::Failed, "Invalid hostname."));
    }
    if let Some(port_str) = port_opt {
        let port: u16 = port_str
            .parse()
            .map_err(|_| VcsFailure::new(VcsProblem::Failed, "Invalid host port."))?;
        if port == 0 {
            return Err(VcsFailure::new(VcsProblem::Failed, "Invalid host port."));
        }
    }
    Ok(host)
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

/// A pull request that was just made.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CreatedPullRequest {
    pub number: u64,
    pub url: String,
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct CheckItem {
    pub name: String,
    pub status: CheckStatus,
    /// Its page at the site, or where the reporter keeps the log.
    pub url: Option<String>,
    /// Seconds since 1970.
    pub started: Option<i64>,
    pub ended: Option<i64>,
    /// What the site runs again for it, if the user may do that.
    #[serde(skip)]
    pub(crate) run: Option<String>,
}

impl CheckItem {
    pub fn can_run_again(&self) -> bool {
        self.status == CheckStatus::Failed && self.run.is_some()
    }
}

/// Parameters for creating a pull request / merge request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CreatePullRequest {
    pub title: String,
    pub body: String,
    pub head_branch: String,
    /// The owner and name of the repository that has the head branch, if it is another one.
    #[serde(default)]
    pub head_repository: Option<String>,
    pub base_branch: String,
    pub draft: bool,
}

/// Outbound HTTP request executed by [`HttpTransport`].
#[derive(Clone, PartialEq, Eq)]
pub struct HttpRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: Option<Vec<u8>>,
}

impl fmt::Debug for HttpRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let redacted_headers: Vec<(&str, &str)> = self
            .headers
            .iter()
            .map(|(k, v)| {
                if k.eq_ignore_ascii_case("authorization")
                    || k.eq_ignore_ascii_case("private-token")
                {
                    (k.as_str(), "[redacted]")
                } else {
                    (k.as_str(), v.as_str())
                }
            })
            .collect();
        f.debug_struct("HttpRequest")
            .field("method", &self.method)
            .field("url", &self.url)
            .field("headers", &redacted_headers)
            .field("body_len", &self.body.as_ref().map(Vec::len))
            .finish()
    }
}

/// HTTP response returned by [`HttpTransport`].
///
/// Its body can hold tokens, so `Debug` leaves it out.
#[derive(Clone, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
}

impl fmt::Debug for HttpResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HttpResponse")
            .field("status", &self.status)
            .field("body_len", &self.body.len())
            .finish_non_exhaustive()
    }
}

impl HttpResponse {
    pub fn header(&self, name: &str) -> Option<&str> {
        self.headers
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }
}

/// Sends one request and returns the answer, a redirect too: following one could carry a token to
/// another site.
pub trait HttpTransport: Send + Sync {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure>;
}

impl<T: HttpTransport + ?Sized> HttpTransport for Arc<T> {
    fn send(&self, request: HttpRequest) -> Result<HttpResponse, VcsFailure> {
        (**self).send(request)
    }
}

/// Unified pull-request and CI-checks client across GitHub, GitLab, and Forgejo.
pub trait GitHostClient: Send + Sync {
    fn open_pull_requests(&self, repo: &RemoteRepoRef) -> Result<Vec<PullRequestRow>, VcsFailure>;
    fn create_pull_request(
        &self,
        repo: &RemoteRepoRef,
        req: &CreatePullRequest,
    ) -> Result<CreatedPullRequest, VcsFailure>;
    fn discussion(&self, repo: &RemoteRepoRef, number: u64) -> Result<Discussion, VcsFailure>;
    fn comment(&self, repo: &RemoteRepoRef, number: u64, body: &str) -> Result<(), VcsFailure>;
    fn reply(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread: &Thread,
        body: &str,
    ) -> Result<(), VcsFailure>;
    fn set_resolved(
        &self,
        repo: &RemoteRepoRef,
        number: u64,
        thread: &str,
        is_resolved: bool,
    ) -> Result<(), VcsFailure>;
    fn submit_review(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        review: &NewReview,
    ) -> Result<Option<Unsent>, VcsFailure>;
    fn merge(
        &self,
        repo: &RemoteRepoRef,
        about: &Discussion,
        method: MergeMethod,
    ) -> Result<(), VcsFailure>;
    fn checks_of(&self, repo: &RemoteRepoRef, commit: &str) -> Result<Vec<CheckItem>, VcsFailure>;
    fn run_failed_checks_again(&self, repo: &RemoteRepoRef, commit: &str)
    -> Result<(), VcsFailure>;
}
