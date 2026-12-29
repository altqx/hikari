use std::collections::HashSet;
use std::fmt;
use std::io::Read as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hikari_net_sys::{client_config, send_through, system_proxy_for};
use serde::{Deserialize, Serialize};
use url::Url;

use crate::auth::{AuthCallback, LoopbackAuthSession};
use crate::client::AccountClient;
use crate::error::AccountError;
use crate::store::{GITHUB_APP_CREDENTIAL_ACCOUNT, unix_now, zeroize_string};

/// Start path on `accounts.hikarisub.org` for installing the read-only GitHub Clone App.
pub const GITHUB_APP_INSTALL_START_PATH: &str = "/v1/github-app/install/start";
/// Authenticated exchange path returning a single-use GitHub App grant.
pub const GITHUB_APP_EXCHANGE_PATH: &str = "/v1/github-app/exchange";
/// Authenticated refresh path rotating an expiring GitHub App user-to-server token.
pub const GITHUB_APP_REFRESH_PATH: &str = "/v1/github-app/refresh";
/// Production GitHub REST API base URL.
pub const DEFAULT_GITHUB_API_BASE_URL: &str = "https://api.github.com";
/// Canonical HTTPS origin permitted to receive the GitHub Clone App token via `AskpassBridge`.
pub const GITHUB_CLONE_ORIGIN: &str = "https://github.com";
/// Canonical GitHub host permitted to receive the GitHub Clone App token.
pub const GITHUB_CLONE_HOST: &str = "github.com";
/// Git HTTPS username paired with an expiring GitHub App `ghu_` token.
pub const GITHUB_CLONE_USERNAME: &str = "x-access-token";

const GITHUB_REFRESH_LEEWAY_SECS: u64 = 60;
const DEFAULT_GITHUB_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_GITHUB_RESPONSE_BYTES: u64 = 16 << 20;
const MAX_GITHUB_PAGES: usize = 5;
const GITHUB_PAGE_SIZE: usize = 100;

/// Stored read-only GitHub Clone App token pair (`ghu_`/`ghr_`).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubAppGrant {
    access_token: String,
    refresh_token: String,
    access_expires_at: u64,
    #[serde(default)]
    refresh_expires_at: Option<u64>,
}

impl GitHubAppGrant {
    pub fn new(
        access_token: String,
        expires_in_secs: u64,
        refresh_token: String,
        refresh_expires_in_secs: Option<u64>,
    ) -> Self {
        let now = unix_now();
        Self {
            access_token,
            refresh_token,
            access_expires_at: now.saturating_add(expires_in_secs),
            refresh_expires_at: refresh_expires_in_secs.map(|s| now.saturating_add(s)),
        }
    }

    pub fn with_expiry(
        access_token: String,
        access_expires_at: u64,
        refresh_token: String,
        refresh_expires_at: Option<u64>,
    ) -> Self {
        Self {
            access_token,
            refresh_token,
            access_expires_at,
            refresh_expires_at,
        }
    }

    pub fn access_token(&self) -> &str {
        &self.access_token
    }

    pub fn refresh_token(&self) -> &str {
        &self.refresh_token
    }

    pub fn access_expires_at(&self) -> u64 {
        self.access_expires_at
    }

    pub fn refresh_expires_at(&self) -> Option<u64> {
        self.refresh_expires_at
    }

    /// Whether the `ghu_` token is expired or within the 60-second refresh window.
    pub fn is_expiring_soon(&self) -> bool {
        self.access_expires_at <= unix_now().saturating_add(GITHUB_REFRESH_LEEWAY_SECS)
    }

    pub fn is_refresh_expired(&self) -> bool {
        self.refresh_expires_at.is_some_and(|exp| exp <= unix_now())
    }
}

impl fmt::Debug for GitHubAppGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubAppGrant")
            .field("access_token", &"[redacted]")
            .field("refresh_token", &"[redacted]")
            .field("access_expires_at", &self.access_expires_at)
            .field("refresh_expires_at", &self.refresh_expires_at)
            .finish()
    }
}

impl Drop for GitHubAppGrant {
    fn drop(&mut self) {
        zeroize_string(&mut self.access_token);
        zeroize_string(&mut self.refresh_token);
    }
}

/// Short-lived wrapper for a GitHub App `ghu_` token that redacts in `Debug` and zeroizes on `Drop`.
#[derive(Clone, PartialEq, Eq)]
pub struct GitHubAccessToken(String);

impl GitHubAccessToken {
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Debug for GitHubAccessToken {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("GitHubAccessToken([redacted])")
    }
}

impl Drop for GitHubAccessToken {
    fn drop(&mut self) {
        zeroize_string(&mut self.0);
    }
}

/// A GitHub repository listed for cloning.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitHubRepository {
    pub full_name: String,
    #[serde(default)]
    pub description: String,
    pub clone_url: String,
    #[serde(default)]
    pub private: bool,
    #[serde(default)]
    pub pushed_at: Option<String>,
}

/// Result of listing the signed-in user's GitHub repositories.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GitHubRepoList {
    pub repositories: Vec<GitHubRepository>,
    pub includes_private: bool,
    pub public_error: Option<AccountError>,
}

/// Validation error for a repository clone URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneUrlError {
    Empty,
    OptionInjection,
    ControlCharacters,
    DisallowedProtocol,
    InvalidFormat,
}

impl fmt::Display for CloneUrlError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => f.write_str("repository URL is empty"),
            Self::OptionInjection => f.write_str("repository URL must not start with '-'"),
            Self::ControlCharacters => {
                f.write_str("repository URL must not contain whitespace or control characters")
            }
            Self::DisallowedProtocol => {
                f.write_str("only https://, ssh://, and git@ repository URLs are allowed")
            }
            Self::InvalidFormat => f.write_str("repository URL is not well-formed"),
        }
    }
}

impl std::error::Error for CloneUrlError {}

/// Transport classification of a validated clone URL.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CloneUrlKind {
    Https { is_github_origin: bool },
    Ssh,
    ScpGit,
}

/// Validated repository URL safe to pass after `--` to `git clone`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValidatedCloneUrl {
    url: String,
    kind: CloneUrlKind,
}

impl ValidatedCloneUrl {
    pub fn as_str(&self) -> &str {
        &self.url
    }

    pub fn kind(&self) -> CloneUrlKind {
        self.kind
    }

    pub fn is_github_https(&self) -> bool {
        matches!(
            self.kind,
            CloneUrlKind::Https {
                is_github_origin: true
            }
        )
    }
}

/// Validates a clone URL (`https://`, `ssh://`, or `git@`), rejecting option injection (`-`),
/// `file://`, `ext::`, embedded HTTPS credentials, and other disallowed protocols.
pub fn validate_clone_url(raw: &str) -> Result<ValidatedCloneUrl, CloneUrlError> {
    if raw.chars().any(char::is_control) {
        return Err(CloneUrlError::ControlCharacters);
    }
    let trimmed = raw.trim_matches(' ');
    if trimmed.is_empty() {
        return Err(CloneUrlError::Empty);
    }
    if trimmed.starts_with('-') {
        return Err(CloneUrlError::OptionInjection);
    }
    if contains_git_remote_helper_syntax(trimmed) {
        return Err(CloneUrlError::DisallowedProtocol);
    }
    if trimmed.chars().any(char::is_whitespace) {
        return Err(CloneUrlError::ControlCharacters);
    }

    let lower = trimmed.to_ascii_lowercase();
    if lower.starts_with("https://") {
        return validate_https_url(trimmed);
    }
    if lower.starts_with("ssh://") {
        return validate_ssh_url(trimmed);
    }
    if trimmed.starts_with("git@") {
        return validate_scp_git_url(trimmed);
    }
    Err(CloneUrlError::DisallowedProtocol)
}

/// Whether `raw` is a validated HTTPS clone URL pointing strictly at `https://github.com`.
pub fn is_github_https_clone_url(raw: &str) -> bool {
    validate_clone_url(raw).is_ok_and(|url| url.is_github_https())
}

/// Whether an askpass prompt origin strictly matches `https://github.com` (default HTTPS port).
pub fn is_github_https_origin(address: &str) -> bool {
    matches_origin_url(address, GITHUB_CLONE_ORIGIN)
}

/// Filters repositories by case-insensitive whitespace-separated query tokens against
/// `full_name` and `description`, ranking name matches ahead of description-only matches.
pub fn filter_repositories<'a>(
    repos: &'a [GitHubRepository],
    query: &str,
) -> Vec<&'a GitHubRepository> {
    let tokens: Vec<String> = query
        .split_whitespace()
        .map(str::to_ascii_lowercase)
        .collect();
    if tokens.is_empty() {
        return repos.iter().collect();
    }
    let mut primary = Vec::new();
    let mut secondary = Vec::new();
    for repo in repos {
        let name_lc = repo.full_name.to_ascii_lowercase();
        let desc_lc = repo.description.to_ascii_lowercase();
        let all_match = tokens
            .iter()
            .all(|token| name_lc.contains(token) || desc_lc.contains(token));
        if !all_match {
            continue;
        }
        let all_in_name = tokens.iter().all(|token| name_lc.contains(token));
        if all_in_name {
            primary.push(repo);
        } else {
            secondary.push(repo);
        }
    }
    primary.extend(secondary);
    primary
}

fn contains_git_remote_helper_syntax(url: &str) -> bool {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("ext::") || lower.starts_with("fd::") {
        return true;
    }
    let before_scheme = url.split_once("://").map_or(url, |(prefix, _)| prefix);
    before_scheme.contains("::")
}

fn validate_https_url(trimmed: &str) -> Result<ValidatedCloneUrl, CloneUrlError> {
    if has_at_in_authority(trimmed) {
        return Err(CloneUrlError::InvalidFormat);
    }
    let parsed = Url::parse(trimmed).map_err(|_| CloneUrlError::InvalidFormat)?;
    if parsed.scheme() != "https" {
        return Err(CloneUrlError::DisallowedProtocol);
    }
    if !parsed.username().is_empty() || parsed.password().is_some() {
        return Err(CloneUrlError::InvalidFormat);
    }
    let host = parsed.host_str().ok_or(CloneUrlError::InvalidFormat)?;
    if host.is_empty() || host.starts_with('-') {
        return Err(CloneUrlError::InvalidFormat);
    }
    if !has_non_empty_path(&parsed) {
        return Err(CloneUrlError::InvalidFormat);
    }
    let is_github_origin =
        host.eq_ignore_ascii_case(GITHUB_CLONE_HOST) && parsed.port().is_none_or(|p| p == 443);
    Ok(ValidatedCloneUrl {
        url: parsed.into(),
        kind: CloneUrlKind::Https { is_github_origin },
    })
}

fn has_at_in_authority(url: &str) -> bool {
    let Some((_, rest)) = url.split_once("://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.contains('@')
}

fn validate_ssh_url(trimmed: &str) -> Result<ValidatedCloneUrl, CloneUrlError> {
    let mut parsed = Url::parse(trimmed).map_err(|_| CloneUrlError::InvalidFormat)?;
    if parsed.scheme() != "ssh" {
        return Err(CloneUrlError::DisallowedProtocol);
    }
    let host = parsed.host_str().ok_or(CloneUrlError::InvalidFormat)?;
    if host.is_empty() || host.starts_with('-') || parsed.username().starts_with('-') {
        return Err(CloneUrlError::InvalidFormat);
    }
    if !has_non_empty_path(&parsed) {
        return Err(CloneUrlError::InvalidFormat);
    }
    let _ = parsed.set_password(None);
    Ok(ValidatedCloneUrl {
        url: parsed.into(),
        kind: CloneUrlKind::Ssh,
    })
}

fn validate_scp_git_url(trimmed: &str) -> Result<ValidatedCloneUrl, CloneUrlError> {
    let rest = trimmed
        .strip_prefix("git@")
        .ok_or(CloneUrlError::DisallowedProtocol)?;
    let (host, path) = rest.split_once(':').ok_or(CloneUrlError::InvalidFormat)?;
    if host.is_empty()
        || host.starts_with('-')
        || host.starts_with('.')
        || host.ends_with('.')
        || !host
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'.' || b == b'-')
    {
        return Err(CloneUrlError::InvalidFormat);
    }
    if path.is_empty() || path.starts_with('-') || path.starts_with("//") || path.contains("::") {
        return Err(CloneUrlError::InvalidFormat);
    }
    Ok(ValidatedCloneUrl {
        url: trimmed.to_owned(),
        kind: CloneUrlKind::ScpGit,
    })
}

fn has_non_empty_path(parsed: &Url) -> bool {
    parsed
        .path_segments()
        .is_some_and(|mut segments| segments.any(|seg| !seg.is_empty()))
}

fn matches_origin_url(candidate: &str, allowed_origin: &str) -> bool {
    let Ok(expected) = Url::parse(allowed_origin) else {
        return false;
    };
    let Ok(actual) = Url::parse(candidate.trim()) else {
        return false;
    };
    if actual.scheme() != expected.scheme()
        || !actual.username().is_empty()
        || actual.password().is_some()
        || actual.query().is_some()
        || actual.fragment().is_some()
    {
        return false;
    }
    let Some(expected_host) = expected.host_str() else {
        return false;
    };
    let Some(actual_host) = actual.host_str() else {
        return false;
    };
    actual_host.eq_ignore_ascii_case(expected_host)
        && actual.port_or_known_default() == expected.port_or_known_default()
}

#[derive(Serialize)]
struct GitHubAppExchangeRequest<'a> {
    code: &'a str,
    code_verifier: &'a str,
    redirect_port: u16,
}

#[derive(Serialize)]
struct GitHubAppRefreshRequest<'a> {
    refresh_token: &'a str,
}

#[derive(Deserialize)]
struct GitHubAppTokenResponse {
    access_token: String,
    expires_in: u64,
    refresh_token: String,
    #[serde(default)]
    refresh_token_expires_in: Option<u64>,
}

#[derive(Deserialize)]
struct GitHubRepoPayload {
    #[serde(default)]
    full_name: String,
    #[serde(default)]
    description: Option<String>,
    #[serde(default)]
    clone_url: String,
    #[serde(default)]
    private: bool,
    #[serde(default)]
    pushed_at: Option<String>,
}

#[derive(Deserialize)]
struct InstallationsPayload {
    #[serde(default)]
    installations: Vec<InstallationEntry>,
}

#[derive(Deserialize)]
struct InstallationEntry {
    id: u64,
}

#[derive(Deserialize)]
struct InstallationReposPayload {
    #[serde(default)]
    repositories: Vec<GitHubRepoPayload>,
}

/// Client for the read-only GitHub Clone App flow (`/v1/github-app/*`) and GitHub repository listing.
pub struct GitHubCloneClient {
    accounts: Arc<AccountClient>,
    github_api_base_url: String,
    is_loopback_api: bool,
    agent: ureq::Agent,
    refresh_lock: Mutex<()>,
    write_lock: Mutex<()>,
    grant_epoch: AtomicU64,
}

impl fmt::Debug for GitHubCloneClient {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubCloneClient")
            .field("github_api_base_url", &self.github_api_base_url)
            .finish_non_exhaustive()
    }
}

impl GitHubCloneClient {
    /// Creates a client targeting production `https://api.github.com` and `accounts`.
    pub fn new(accounts: Arc<AccountClient>) -> Self {
        Self::with_github_api_base_url(accounts, DEFAULT_GITHUB_API_BASE_URL)
            .expect("DEFAULT_GITHUB_API_BASE_URL is valid https")
    }

    /// Creates a client targeting a custom GitHub API base URL (loopback HTTP allowed for tests).
    pub fn with_github_api_base_url(
        accounts: Arc<AccountClient>,
        github_api_base_url: impl Into<String>,
    ) -> Result<Self, AccountError> {
        let base_trimmed = github_api_base_url
            .into()
            .trim()
            .trim_end_matches('/')
            .to_owned();
        let parsed = Url::parse(&base_trimmed).map_err(|e| {
            AccountError::InvalidConfig(format!("invalid GitHub API base URL: {e}"))
        })?;
        let is_loopback_api = is_loopback_host(parsed.host_str());
        match parsed.scheme() {
            "https" => {}
            "http" if is_loopback_api => {}
            other => {
                return Err(AccountError::InvalidConfig(format!(
                    "GitHub API base URL must use https (got {other})"
                )));
            }
        }
        let ureq_cfg = client_config(|cfg| {
            cfg.https_only(!is_loopback_api)
                .timeout_global(Some(DEFAULT_GITHUB_TIMEOUT))
        });
        Ok(Self {
            accounts,
            github_api_base_url: base_trimmed,
            is_loopback_api,
            agent: ureq::Agent::new_with_config(ureq_cfg),
            refresh_lock: Mutex::new(()),
            write_lock: Mutex::new(()),
            grant_epoch: AtomicU64::new(0),
        })
    }

    pub fn accounts(&self) -> &Arc<AccountClient> {
        &self.accounts
    }

    /// Starts the RFC 8252 loopback + PKCE S256 installation flow at `/v1/github-app/install/start`.
    pub fn begin_install(&self) -> Result<LoopbackAuthSession, AccountError> {
        LoopbackAuthSession::bind_for_path(self.accounts.base_url(), GITHUB_APP_INSTALL_START_PATH)
    }

    /// Redeems a verified loopback callback via `POST /v1/github-app/exchange` and stores the
    /// `ghu_`/`ghr_` grant in the local non-roaming keychain unless the flow is cancelled first.
    pub fn exchange_install_code(
        &self,
        callback: &AuthCallback,
    ) -> Result<GitHubAppGrant, AccountError> {
        callback.ensure_not_cancelled()?;
        let session_epoch_before = self.accounts.session_epoch();
        let grant_epoch_before = self.grant_epoch.load(Ordering::Acquire);
        let resp: GitHubAppTokenResponse = self.accounts.post_json_authed(
            GITHUB_APP_EXCHANGE_PATH,
            &GitHubAppExchangeRequest {
                code: callback.code(),
                code_verifier: callback.code_verifier(),
                redirect_port: callback.redirect_port(),
            },
        )?;
        let grant = grant_from_response(resp)?;
        callback.ensure_not_cancelled()?;
        self.save_grant_if_current(session_epoch_before, grant_epoch_before, &grant)?;
        if let Err(cancelled) = callback.ensure_not_cancelled() {
            self.clear_grant_if_current(grant_epoch_before);
            return Err(cancelled);
        }
        Ok(grant)
    }

    /// Loads the stored GitHub Clone App grant from the local non-roaming keychain.
    pub fn load_grant(&self) -> Result<Option<GitHubAppGrant>, AccountError> {
        let Some(mut raw) = self
            .accounts
            .store()
            .read_secret(GITHUB_APP_CREDENTIAL_ACCOUNT)?
        else {
            return Ok(None);
        };
        let parsed = serde_json::from_str::<GitHubAppGrant>(&raw).map_err(|e| {
            AccountError::CredentialStore(format!("corrupt GitHub Clone App grant: {e}"))
        });
        zeroize_string(&mut raw);
        parsed.map(Some)
    }

    /// Whether a GitHub Clone App grant is currently stored locally.
    pub fn is_connected(&self) -> Result<bool, AccountError> {
        Ok(self.load_grant()?.is_some())
    }

    /// Deletes the stored GitHub Clone App grant from the local non-roaming keychain.
    pub fn disconnect(&self) -> Result<bool, AccountError> {
        self.grant_epoch.fetch_add(1, Ordering::AcqRel);
        let _guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.grant_epoch.fetch_add(1, Ordering::AcqRel);
        self.accounts
            .store()
            .remove_secret(GITHUB_APP_CREDENTIAL_ACCOUNT)
    }

    /// Rotates the stored `ghr_` token via `POST /v1/github-app/refresh` and persists the new grant.
    pub fn refresh_grant(&self) -> Result<GitHubAppGrant, AccountError> {
        let current = self.load_grant()?.ok_or_else(|| {
            AccountError::NotFound("GitHub Clone App is not connected".to_owned())
        })?;
        self.refresh_grant_locked(current.access_token())
    }

    /// Returns a fresh `ghu_` token, refreshing via `/v1/github-app/refresh` if expiring soon.
    pub fn fresh_access_token(&self) -> Result<Option<GitHubAccessToken>, AccountError> {
        let Some(grant) = self.load_grant()? else {
            return Ok(None);
        };
        let grant = if grant.is_expiring_soon() {
            self.refresh_grant_locked(grant.access_token())?
        } else {
            grant
        };
        Ok(Some(GitHubAccessToken(grant.access_token().to_owned())))
    }

    /// Lists the user's public repositories on GitHub (requires no GitHub App installation).
    pub fn list_public_repositories(
        &self,
        github_login: &str,
    ) -> Result<Vec<GitHubRepository>, AccountError> {
        let login = validate_github_login(github_login)?;
        let mut out = Vec::new();
        for page in 1..=MAX_GITHUB_PAGES {
            let path = format!(
                "/users/{login}/repos?type=owner&sort=pushed&per_page={GITHUB_PAGE_SIZE}&page={page}"
            );
            let body = self.github_get(&path, None)?;
            let batch: Vec<GitHubRepoPayload> = serde_json::from_slice(&body).map_err(|e| {
                AccountError::InvalidResponse(format!("invalid GitHub repositories JSON: {e}"))
            })?;
            let batch_len = batch.len();
            for item in batch {
                if let Some(repo) = to_repository(item, self.is_loopback_api) {
                    out.push(repo);
                }
            }
            if batch_len < GITHUB_PAGE_SIZE {
                break;
            }
        }
        Ok(out)
    }

    /// Lists repositories accessible through the user's installed read-only GitHub Clone App.
    pub fn list_installation_repositories(&self) -> Result<Vec<GitHubRepository>, AccountError> {
        let token = self.fresh_access_token()?.ok_or_else(|| {
            AccountError::NotFound("GitHub Clone App is not connected".to_owned())
        })?;
        match self.fetch_installation_repos_with_token(token.as_str()) {
            Ok(repos) => Ok(repos),
            Err(AccountError::Unauthorized) => {
                let refreshed = self.refresh_grant_locked(token.as_str())?;
                self.fetch_installation_repos_with_token(refreshed.access_token())
            }
            Err(err) => Err(err),
        }
    }

    /// Lists the signed-in user's accessible GitHub repositories: includes private installation
    /// repos when the GitHub Clone App is connected, or public repos immediately otherwise.
    pub fn list_repositories(&self, github_login: &str) -> Result<GitHubRepoList, AccountError> {
        if self.is_connected()? {
            let private_repos = self.list_installation_repositories()?;
            let (public_repos, public_error) = match self.list_public_repositories(github_login) {
                Ok(repos) => (repos, None),
                Err(err) => (Vec::new(), Some(err)),
            };
            Ok(GitHubRepoList {
                repositories: merge_repositories(private_repos, public_repos),
                includes_private: true,
                public_error,
            })
        } else {
            let repositories = self.list_public_repositories(github_login)?;
            Ok(GitHubRepoList {
                repositories,
                includes_private: false,
                public_error: None,
            })
        }
    }

    /// Lists and filters accessible repositories by `query`.
    pub fn search_repositories(
        &self,
        github_login: &str,
        query: &str,
    ) -> Result<GitHubRepoList, AccountError> {
        let mut list = self.list_repositories(github_login)?;
        let matched: Vec<GitHubRepository> = filter_repositories(&list.repositories, query)
            .into_iter()
            .cloned()
            .collect();
        list.repositories = matched;
        Ok(list)
    }

    fn save_grant(&self, grant: &GitHubAppGrant) -> Result<(), AccountError> {
        let mut encoded = serde_json::to_string(grant).map_err(|e| {
            AccountError::CredentialStore(format!("failed to encode GitHub App grant: {e}"))
        })?;
        let res = self
            .accounts
            .store()
            .write_secret(GITHUB_APP_CREDENTIAL_ACCOUNT, &encoded);
        zeroize_string(&mut encoded);
        res
    }

    fn save_grant_if_current(
        &self,
        session_epoch_before: u64,
        grant_epoch_before: u64,
        grant: &GitHubAppGrant,
    ) -> Result<(), AccountError> {
        let _write_guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.grant_epoch.load(Ordering::Acquire) != grant_epoch_before {
            return Err(AccountError::Cancelled);
        }
        self.accounts
            .with_session_write_guard(session_epoch_before, || self.save_grant(grant))
    }

    fn clear_grant_if_current(&self, grant_epoch_before: u64) {
        let _write_guard = self
            .write_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.grant_epoch.load(Ordering::Acquire) == grant_epoch_before {
            let _ = self
                .accounts
                .store()
                .remove_secret(GITHUB_APP_CREDENTIAL_ACCOUNT);
        }
    }

    fn refresh_grant_locked(
        &self,
        stale_access_token: &str,
    ) -> Result<GitHubAppGrant, AccountError> {
        let _guard = self
            .refresh_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let session_epoch_before = self.accounts.session_epoch();
        let grant_epoch_before = self.grant_epoch.load(Ordering::Acquire);
        let latest = self.load_grant()?.ok_or_else(|| {
            AccountError::NotFound("GitHub Clone App is not connected".to_owned())
        })?;
        if latest.access_token() != stale_access_token && !latest.is_expiring_soon() {
            return Ok(latest);
        }
        if latest.is_refresh_expired() {
            self.clear_grant_if_current(grant_epoch_before);
            return Err(AccountError::Unauthorized);
        }
        let result: Result<GitHubAppTokenResponse, AccountError> = self.accounts.post_json_authed(
            GITHUB_APP_REFRESH_PATH,
            &GitHubAppRefreshRequest {
                refresh_token: latest.refresh_token(),
            },
        );
        match result {
            Ok(resp) => {
                let next = grant_from_response(resp)?;
                self.save_grant_if_current(session_epoch_before, grant_epoch_before, &next)?;
                Ok(next)
            }
            Err(err @ AccountError::BadRequest { .. }) => {
                self.clear_grant_if_current(grant_epoch_before);
                Err(err)
            }
            Err(err) => Err(err),
        }
    }

    fn fetch_installation_repos_with_token(
        &self,
        access_token: &str,
    ) -> Result<Vec<GitHubRepository>, AccountError> {
        let mut installation_ids = Vec::new();
        for page in 1..=MAX_GITHUB_PAGES {
            let path = format!("/user/installations?per_page={GITHUB_PAGE_SIZE}&page={page}");
            let body = self.github_get(&path, Some(access_token))?;
            let payload: InstallationsPayload = serde_json::from_slice(&body).map_err(|e| {
                AccountError::InvalidResponse(format!("invalid GitHub installations JSON: {e}"))
            })?;
            let count = payload.installations.len();
            installation_ids.extend(payload.installations.into_iter().map(|it| it.id));
            if count < GITHUB_PAGE_SIZE {
                break;
            }
        }
        let mut repos = Vec::new();
        for id in installation_ids {
            for page in 1..=MAX_GITHUB_PAGES {
                let path = format!(
                    "/user/installations/{id}/repositories?per_page={GITHUB_PAGE_SIZE}&page={page}"
                );
                let body = self.github_get(&path, Some(access_token))?;
                let payload: InstallationReposPayload =
                    serde_json::from_slice(&body).map_err(|e| {
                        AccountError::InvalidResponse(format!(
                            "invalid installation repositories JSON: {e}"
                        ))
                    })?;
                let count = payload.repositories.len();
                for item in payload.repositories {
                    if let Some(repo) = to_repository(item, self.is_loopback_api) {
                        repos.push(repo);
                    }
                }
                if count < GITHUB_PAGE_SIZE {
                    break;
                }
            }
        }
        Ok(repos)
    }

    fn github_get(&self, path: &str, bearer: Option<&str>) -> Result<Vec<u8>, AccountError> {
        let url_str = format!("{}{path}", self.github_api_base_url);
        let parsed = Url::parse(&url_str)
            .map_err(|e| AccountError::InvalidConfig(format!("invalid GitHub API URL: {e}")))?;
        let mut builder = ureq::http::Request::builder()
            .method("GET")
            .uri(&url_str)
            .header("User-Agent", self.accounts.user_agent())
            .header("Accept", "application/vnd.github+json")
            .header("X-GitHub-Api-Version", "2022-11-28");
        if let Some(token) = bearer {
            builder = builder.header("Authorization", format!("Bearer {token}"));
        }
        let req = builder
            .body(Vec::new())
            .map_err(|e| AccountError::InvalidConfig(e.to_string()))?;
        let proxy = (!self.is_loopback_api)
            .then(|| system_proxy_for(&parsed))
            .flatten();
        let resp = send_through(&self.agent, proxy.as_ref(), req).map_err(|err| match err {
            ureq::Error::Timeout(_) => AccountError::Timeout,
            other => AccountError::Network(other.to_string()),
        })?;
        let status = resp.status().as_u16();
        let retry_after = resp
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let body = read_bounded(resp, MAX_GITHUB_RESPONSE_BYTES)?;
        match status {
            200..=299 => Ok(body),
            401 => Err(AccountError::Unauthorized),
            403 => Err(AccountError::Forbidden(github_error_message(&body, status))),
            404 => Err(AccountError::NotFound(github_error_message(&body, status))),
            429 => Err(AccountError::RateLimited {
                retry_after_secs: retry_after,
                message: github_error_message(&body, status),
            }),
            _ => Err(AccountError::Server {
                status,
                message: github_error_message(&body, status),
            }),
        }
    }
}

/// Askpass credential responder scoped strictly to `https://github.com` for interactive clones.
#[derive(Clone)]
pub struct GitHubCloneAskpass {
    client: Arc<GitHubCloneClient>,
    allowed_origin: String,
}

impl fmt::Debug for GitHubCloneAskpass {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("GitHubCloneAskpass")
            .field("allowed_origin", &self.allowed_origin)
            .finish_non_exhaustive()
    }
}

impl GitHubCloneAskpass {
    /// Creates an askpass responder strictly scoped to `https://github.com`.
    pub fn new(client: Arc<GitHubCloneClient>) -> Self {
        Self {
            client,
            allowed_origin: GITHUB_CLONE_ORIGIN.to_owned(),
        }
    }

    #[cfg(all(test, unix))]
    fn with_allowed_origin(client: Arc<GitHubCloneClient>, origin: impl Into<String>) -> Self {
        Self {
            client,
            allowed_origin: origin.into(),
        }
    }

    pub fn allowed_origin(&self) -> &str {
        &self.allowed_origin
    }

    pub fn is_connected(&self) -> bool {
        self.client.is_connected().unwrap_or(false)
    }

    /// Answers a Git HTTPS username (`requested_user == None`) or password (`Some(user)`) prompt
    /// ONLY when `prompt_address` strictly matches `https://github.com`.
    pub fn answer_https_prompt(
        &self,
        prompt_address: &str,
        requested_user: Option<&str>,
    ) -> Option<String> {
        if !matches_origin_url(prompt_address, &self.allowed_origin) {
            return None;
        }
        match requested_user {
            None => self
                .is_connected()
                .then(|| GITHUB_CLONE_USERNAME.to_owned()),
            Some(user) if user == GITHUB_CLONE_USERNAME => self
                .client
                .fresh_access_token()
                .ok()
                .flatten()
                .map(|token| token.as_str().to_owned()),
            Some(_) => None,
        }
    }
}

fn grant_from_response(resp: GitHubAppTokenResponse) -> Result<GitHubAppGrant, AccountError> {
    if resp.access_token.trim().is_empty() || resp.refresh_token.trim().is_empty() {
        return Err(AccountError::InvalidResponse(
            "GitHub Clone App token response omitted access_token or refresh_token".to_owned(),
        ));
    }
    Ok(GitHubAppGrant::new(
        resp.access_token,
        resp.expires_in,
        resp.refresh_token,
        resp.refresh_token_expires_in,
    ))
}

fn validate_github_login(login: &str) -> Result<&str, AccountError> {
    let trimmed = login.trim();
    if trimmed.is_empty()
        || !trimmed
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return Err(AccountError::InvalidConfig(
            "invalid GitHub username".to_owned(),
        ));
    }
    Ok(trimmed)
}

fn to_repository(payload: GitHubRepoPayload, allow_any_https: bool) -> Option<GitHubRepository> {
    let full_name = payload.full_name.trim().to_owned();
    if full_name.is_empty() {
        return None;
    }
    let validated = validate_clone_url(&payload.clone_url).ok()?;
    if !validated.is_github_https()
        && !(allow_any_https && matches!(validated.kind(), CloneUrlKind::Https { .. }))
    {
        return None;
    }
    Some(GitHubRepository {
        full_name,
        description: payload.description.unwrap_or_default().trim().to_owned(),
        clone_url: validated.as_str().to_owned(),
        private: payload.private,
        pushed_at: payload.pushed_at,
    })
}

fn merge_repositories(
    primary: Vec<GitHubRepository>,
    secondary: Vec<GitHubRepository>,
) -> Vec<GitHubRepository> {
    let mut seen = HashSet::new();
    let mut merged = Vec::with_capacity(primary.len() + secondary.len());
    for repo in primary.into_iter().chain(secondary) {
        if seen.insert(repo.full_name.to_ascii_lowercase()) {
            merged.push(repo);
        }
    }
    merged.sort_by(|a, b| {
        b.pushed_at.cmp(&a.pushed_at).then_with(|| {
            a.full_name
                .to_ascii_lowercase()
                .cmp(&b.full_name.to_ascii_lowercase())
        })
    });
    merged
}

fn read_bounded(
    response: ureq::http::Response<ureq::Body>,
    max_bytes: u64,
) -> Result<Vec<u8>, AccountError> {
    let mut body = Vec::new();
    response
        .into_body()
        .into_reader()
        .take(max_bytes.saturating_add(1))
        .read_to_end(&mut body)
        .map_err(|e| AccountError::Network(e.to_string()))?;
    if body.len() as u64 > max_bytes {
        return Err(AccountError::PayloadTooLarge(
            "GitHub API response exceeds size limit".to_owned(),
        ));
    }
    Ok(body)
}

#[derive(Deserialize)]
struct GitHubErrorPayload {
    #[serde(default)]
    message: String,
}

fn github_error_message(body: &[u8], status: u16) -> String {
    serde_json::from_slice::<GitHubErrorPayload>(body)
        .ok()
        .map(|err| err.message)
        .filter(|msg| !msg.trim().is_empty())
        .unwrap_or_else(|| format!("GitHub API HTTP {status}"))
}

fn is_loopback_host(host: Option<&str>) -> bool {
    matches!(host, Some("127.0.0.1" | "localhost" | "[::1]" | "::1"))
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    #[cfg(unix)]
    use std::fs;
    use std::io::Write as _;
    #[cfg(unix)]
    use std::io::{BufRead as _, BufReader};
    use std::net::{TcpListener, TcpStream};
    #[cfg(unix)]
    use std::path::{Path, PathBuf};
    #[cfg(unix)]
    use std::process::Command;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use hikari_seams::{CredentialStore, ServiceError};
    #[cfg(unix)]
    use hikari_vcs::{AskpassBridge, GitEngine, SignInPrompt, TrustMode};
    use serde_json::{Value, json};
    use url::Url;

    use super::*;
    use crate::auth::s256_challenge;
    use crate::client::AccountClientConfig;
    use crate::state::AccountProfile;
    use crate::store::{LocalAccountStore, SessionTokens};

    #[derive(Default)]
    struct MemoryKeyring {
        entries: Mutex<HashMap<(String, String), String>>,
    }

    impl CredentialStore for MemoryKeyring {
        fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .get(&(service.to_owned(), account.to_owned()))
                .cloned())
        }

        fn write(&self, service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
            self.entries
                .lock()
                .unwrap()
                .insert((service.to_owned(), account.to_owned()), secret.to_owned());
            Ok(())
        }

        fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
            Ok(self
                .entries
                .lock()
                .unwrap()
                .remove(&(service.to_owned(), account.to_owned()))
                .is_some())
        }
    }

    struct CapturedRequest {
        method: String,
        path: String,
        headers: HashMap<String, String>,
        body: Vec<u8>,
    }

    struct MockHttpServer {
        base_url: String,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockHttpServer {
        fn spawn(
            expected_requests: usize,
            handler: impl Fn(CapturedRequest) -> (u16, Vec<u8>) + Send + 'static,
        ) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let handle = thread::spawn(move || {
                for _ in 0..expected_requests {
                    let (mut stream, _) = listener.accept().unwrap();
                    let req = read_http_request(&mut stream);
                    let (status, body) = handler(req);
                    let head = format!(
                        "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        body.len()
                    );
                    stream.write_all(head.as_bytes()).unwrap();
                    stream.write_all(&body).unwrap();
                    stream.flush().unwrap();
                }
            });
            Self {
                base_url: format!("http://{addr}"),
                handle: Some(handle),
            }
        }

        fn finish(mut self) {
            if let Some(handle) = self.handle.take() {
                handle.join().unwrap();
            }
        }
    }

    fn read_http_request(stream: &mut TcpStream) -> CapturedRequest {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 1024];
        let head_end = loop {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0);
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let mut parsed_headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut parsed_headers);
        assert!(matches!(
            req.parse(&buf[..head_end]).unwrap(),
            httparse::Status::Complete(_)
        ));
        let method = req.method.unwrap().to_owned();
        let path = req.path.unwrap().to_owned();
        let mut headers = HashMap::new();
        for h in req.headers.iter() {
            headers.insert(
                h.name.to_ascii_lowercase(),
                String::from_utf8_lossy(h.value).into_owned(),
            );
        }
        let content_len = headers
            .get("content-length")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(0);
        let mut body = buf[head_end..].to_vec();
        while body.len() < content_len {
            let n = stream.read(&mut tmp).unwrap();
            assert!(n > 0);
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_len);
        CapturedRequest {
            method,
            path,
            headers,
            body,
        }
    }

    fn send_loopback_get(port: u16, path_and_query: &str) -> String {
        let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
        let req = format!(
            "GET {path_and_query} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n"
        );
        stream.write_all(req.as_bytes()).unwrap();
        stream.flush().unwrap();
        let mut resp = String::new();
        stream.read_to_string(&mut resp).unwrap();
        resp
    }

    fn signed_in_account_client(base_url: &str) -> (Arc<AccountClient>, Arc<LocalAccountStore>) {
        let store = Arc::new(LocalAccountStore::new(Arc::new(MemoryKeyring::default())));
        let profile = AccountProfile {
            id: "acc-clone-1".to_owned(),
            github_login: "octocat".to_owned(),
            display_name: Some("The Octocat".to_owned()),
            avatar_url: None,
            created_at: 1766678400,
        };
        store
            .save_session(&SessionTokens::new(
                "hka_session_live".to_owned(),
                "hkr_session_live".to_owned(),
                3600,
                profile,
            ))
            .unwrap();
        let client = Arc::new(
            AccountClient::new(
                AccountClientConfig::with_base_url(base_url, "0.1.0"),
                Arc::clone(&store),
            )
            .unwrap(),
        );
        (client, store)
    }

    #[test]
    fn github_app_loopback_exchange_refresh_repo_search_and_signout_clear() {
        let accounts_step = Arc::new(Mutex::new(0usize));
        let accounts_step_ref = Arc::clone(&accounts_step);
        let accounts_server = MockHttpServer::spawn(3, move |req| {
            let mut n = accounts_step_ref.lock().unwrap();
            *n += 1;
            match (*n, req.method.as_str(), req.path.as_str()) {
                (1, "POST", "/v1/github-app/exchange") => {
                    assert_eq!(
                        req.headers.get("authorization").map(String::as_str),
                        Some("Bearer hka_session_live")
                    );
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["code"], "ghapp-code-1");
                    assert_eq!(body["code_verifier"].as_str().unwrap().len(), 43);
                    (
                        200,
                        serde_json::to_vec(&json!({
                            "access_token": "ghu_initial_secret_token",
                            "expires_in": 30,
                            "refresh_token": "ghr_initial_secret_refresh",
                            "refresh_token_expires_in": 15811200
                        }))
                        .unwrap(),
                    )
                }
                (2, "POST", "/v1/github-app/refresh") => {
                    let body: Value = serde_json::from_slice(&req.body).unwrap();
                    assert_eq!(body["refresh_token"], "ghr_initial_secret_refresh");
                    (
                        200,
                        serde_json::to_vec(&json!({
                            "access_token": "ghu_refreshed_secret_token",
                            "expires_in": 28800,
                            "refresh_token": "ghr_refreshed_secret_refresh",
                            "refresh_token_expires_in": 15811200
                        }))
                        .unwrap(),
                    )
                }
                (3, "POST", "/v1/auth/sign-out") => (204, Vec::new()),
                other => panic!("unexpected accounts request: {other:?}"),
            }
        });

        let gh_step = Arc::new(Mutex::new(0usize));
        let gh_step_ref = Arc::clone(&gh_step);
        let github_server = MockHttpServer::spawn(3, move |req| {
            let mut n = gh_step_ref.lock().unwrap();
            *n += 1;
            match (*n, req.method.as_str(), req.path.as_str()) {
                (1, "GET", "/user/installations?per_page=100&page=1") => {
                    assert_eq!(
                        req.headers.get("authorization").map(String::as_str),
                        Some("Bearer ghu_refreshed_secret_token")
                    );
                    (
                        200,
                        serde_json::to_vec(&json!({
                            "installations": [{ "id": 42 }]
                        }))
                        .unwrap(),
                    )
                }
                (2, "GET", "/user/installations/42/repositories?per_page=100&page=1") => {
                    assert_eq!(
                        req.headers.get("authorization").map(String::as_str),
                        Some("Bearer ghu_refreshed_secret_token")
                    );
                    (
                        200,
                        serde_json::to_vec(&json!({
                            "repositories": [
                                {
                                    "full_name": "octocat/secret-subs",
                                    "description": "Private fansub timing scripts",
                                    "clone_url": "https://github.com/octocat/secret-subs.git",
                                    "private": true,
                                    "pushed_at": "2026-12-20T12:00:00Z"
                                },
                                {
                                    "full_name": "evil/ext-injected",
                                    "description": "Should be dropped",
                                    "clone_url": "ext::sh -c id",
                                    "private": true,
                                    "pushed_at": "2026-12-25T12:00:00Z"
                                }
                            ]
                        }))
                        .unwrap(),
                    )
                }
                (3, "GET", "/users/octocat/repos?type=owner&sort=pushed&per_page=100&page=1") => {
                    assert!(!req.headers.contains_key("authorization"));
                    (
                        200,
                        serde_json::to_vec(&json!([
                            {
                                "full_name": "octocat/public-signs",
                                "description": "ASS sign templates",
                                "clone_url": "https://github.com/octocat/public-signs.git",
                                "private": false,
                                "pushed_at": "2026-12-24T10:00:00Z"
                            },
                            {
                                "full_name": "octocat/secret-subs",
                                "description": "Duplicate ignored",
                                "clone_url": "https://github.com/octocat/secret-subs.git",
                                "private": true,
                                "pushed_at": "2026-12-20T12:00:00Z"
                            }
                        ]))
                        .unwrap(),
                    )
                }
                other => panic!("unexpected GitHub API request: {other:?}"),
            }
        });

        let (account_client, store) = signed_in_account_client(&accounts_server.base_url);
        let clone_client = GitHubCloneClient::with_github_api_base_url(
            Arc::clone(&account_client),
            &github_server.base_url,
        )
        .unwrap();

        let session = clone_client.begin_install().unwrap();
        let port = session.port();
        let auth_url = Url::parse(session.authorize_url()).unwrap();
        assert_eq!(auth_url.path(), GITHUB_APP_INSTALL_START_PATH);
        let params: HashMap<String, String> = auth_url.query_pairs().into_owned().collect();
        assert_eq!(
            params.get("code_challenge").map(String::as_str),
            Some(s256_challenge(session.pkce().verifier()).as_str())
        );
        let state = params.get("state").unwrap().clone();
        let browser = thread::spawn(move || {
            send_loopback_get(port, &format!("/callback?code=ghapp-code-1&state={state}"))
        });
        let callback = session.wait_for_callback(Duration::from_secs(5)).unwrap();
        assert!(browser.join().unwrap().starts_with("HTTP/1.1 302 "));

        let grant = clone_client.exchange_install_code(&callback).unwrap();
        assert_eq!(grant.access_token(), "ghu_initial_secret_token");
        assert!(grant.is_expiring_soon());

        let grant_dbg = format!("{grant:?}");
        assert!(!grant_dbg.contains("ghu_initial_secret_token"));
        assert!(!grant_dbg.contains("ghr_initial_secret_refresh"));
        assert!(grant_dbg.contains("[redacted]"));

        let list = clone_client.list_repositories("octocat").unwrap();
        assert!(list.includes_private);
        assert_eq!(list.repositories.len(), 2);
        assert_eq!(list.repositories[0].full_name, "octocat/public-signs");
        assert_eq!(list.repositories[1].full_name, "octocat/secret-subs");
        assert!(list.repositories[1].private);

        let token = clone_client.fresh_access_token().unwrap().unwrap();
        assert_eq!(token.as_str(), "ghu_refreshed_secret_token");
        let tok_dbg = format!("{token:?}");
        assert!(!tok_dbg.contains("ghu_refreshed_secret_token"));
        assert!(tok_dbg.contains("[redacted]"));

        let filtered = filter_repositories(&list.repositories, "timing secret");
        assert_eq!(filtered.len(), 1);
        assert_eq!(filtered[0].full_name, "octocat/secret-subs");

        account_client.sign_out().unwrap();
        assert_eq!(store.load_session().unwrap(), None);
        assert_eq!(clone_client.load_grant().unwrap(), None);

        accounts_server.finish();
        github_server.finish();
    }

    #[test]
    fn refused_public_listing_keeps_installation_repositories_and_reports_the_error() {
        let server = MockHttpServer::spawn(3, |req| {
            let path = req.path.split('?').next().unwrap();
            match path {
                "/user/installations" => (200, br#"{"installations":[{"id":42}]}"#.to_vec()),
                "/user/installations/42/repositories" => (
                    200,
                    serde_json::to_vec(&json!({
                        "repositories": [{
                            "full_name": "octocat/secret-subs",
                            "clone_url": "https://github.com/octocat/secret-subs.git",
                            "private": true
                        }]
                    }))
                    .unwrap(),
                ),
                "/users/octocat/repos" => (403, br#"{"message":"rate limited"}"#.to_vec()),
                other => panic!("unexpected GitHub API request: {other}"),
            }
        });
        let (account_client, _) = signed_in_account_client("http://127.0.0.1:9");
        let clone_client =
            GitHubCloneClient::with_github_api_base_url(account_client, &server.base_url).unwrap();
        clone_client
            .save_grant(&GitHubAppGrant::new(
                "ghu_live".to_owned(),
                3600,
                "ghr_live".to_owned(),
                None,
            ))
            .unwrap();

        let list = clone_client.list_repositories("octocat").unwrap();
        assert_eq!(list.repositories.len(), 1);
        assert!(list.includes_private);
        assert!(list.public_error.is_some());
        server.finish();
    }

    #[test]
    fn sign_out_and_disconnect_during_in_flight_github_app_calls_never_resurrect_grants() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let (refresh_entered_tx, refresh_entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_refresh_tx, release_refresh_rx) = std::sync::mpsc::channel::<()>();
        let (exchange_entered_tx, exchange_entered_rx) = std::sync::mpsc::channel::<()>();
        let (release_exchange_tx, release_exchange_rx) = std::sync::mpsc::channel::<()>();

        let server = thread::spawn(move || {
            let (mut refresh_stream, _) = listener.accept().unwrap();
            let req = read_http_request(&mut refresh_stream);
            assert_eq!(req.path, GITHUB_APP_REFRESH_PATH);
            refresh_entered_tx.send(()).unwrap();

            let (mut signout_stream, _) = listener.accept().unwrap();
            let signout_req = read_http_request(&mut signout_stream);
            assert_eq!(signout_req.path, "/v1/auth/sign-out");
            let signout_resp =
                "HTTP/1.1 204 No Content\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            signout_stream.write_all(signout_resp.as_bytes()).unwrap();
            signout_stream.flush().unwrap();

            release_refresh_rx.recv().unwrap();
            let refresh_body = serde_json::to_vec(&json!({
                "access_token": "ghu_resurrected_after_signout",
                "expires_in": 28800,
                "refresh_token": "ghr_resurrected_after_signout"
            }))
            .unwrap();
            let refresh_head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                refresh_body.len()
            );
            refresh_stream.write_all(refresh_head.as_bytes()).unwrap();
            refresh_stream.write_all(&refresh_body).unwrap();
            refresh_stream.flush().unwrap();

            let (mut exchange_stream, _) = listener.accept().unwrap();
            let exchange_req = read_http_request(&mut exchange_stream);
            assert_eq!(exchange_req.path, GITHUB_APP_EXCHANGE_PATH);
            exchange_entered_tx.send(()).unwrap();
            release_exchange_rx.recv().unwrap();
            let exchange_body = serde_json::to_vec(&json!({
                "access_token": "ghu_resurrected_after_disconnect",
                "expires_in": 28800,
                "refresh_token": "ghr_resurrected_after_disconnect"
            }))
            .unwrap();
            let exchange_head = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                exchange_body.len()
            );
            exchange_stream.write_all(exchange_head.as_bytes()).unwrap();
            exchange_stream.write_all(&exchange_body).unwrap();
            exchange_stream.flush().unwrap();
        });

        let (account_client, store) = signed_in_account_client(&format!("http://{addr}"));
        let clone_client = Arc::new(GitHubCloneClient::new(Arc::clone(&account_client)));
        clone_client
            .save_grant(&GitHubAppGrant::new(
                "ghu_stale".to_owned(),
                10,
                "ghr_stale".to_owned(),
                None,
            ))
            .unwrap();

        let refresh_client = Arc::clone(&clone_client);
        let refresh_handle = thread::spawn(move || refresh_client.refresh_grant());
        refresh_entered_rx.recv().unwrap();

        account_client.sign_out().unwrap();
        release_refresh_tx.send(()).unwrap();
        assert_eq!(
            refresh_handle.join().unwrap(),
            Err(AccountError::Unauthorized)
        );
        assert_eq!(store.load_session().unwrap(), None);
        assert_eq!(clone_client.load_grant().unwrap(), None);

        let profile = AccountProfile {
            id: "acc-clone-2".to_owned(),
            github_login: "octocat".to_owned(),
            display_name: None,
            avatar_url: None,
            created_at: 1766678400,
        };
        store
            .save_session(&SessionTokens::new(
                "hka_session_2".to_owned(),
                "hkr_session_2".to_owned(),
                3600,
                profile,
            ))
            .unwrap();

        let exchange_client = Arc::clone(&clone_client);
        let callback = AuthCallback::new("ghapp-code-2".to_owned(), "v".repeat(43), 51234);
        let exchange_handle =
            thread::spawn(move || exchange_client.exchange_install_code(&callback));
        exchange_entered_rx.recv().unwrap();

        clone_client.disconnect().unwrap();
        release_exchange_tx.send(()).unwrap();
        assert_eq!(
            exchange_handle.join().unwrap(),
            Err(AccountError::Cancelled)
        );
        assert_eq!(clone_client.load_grant().unwrap(), None);

        server.join().unwrap();

        struct FailingSessionKeyring {
            entries: Mutex<HashMap<(String, String), String>>,
        }

        impl CredentialStore for FailingSessionKeyring {
            fn read(&self, service: &str, account: &str) -> Result<Option<String>, ServiceError> {
                Ok(self
                    .entries
                    .lock()
                    .unwrap()
                    .get(&(service.to_owned(), account.to_owned()))
                    .cloned())
            }

            fn write(
                &self,
                service: &str,
                account: &str,
                secret: &str,
            ) -> Result<(), ServiceError> {
                self.entries
                    .lock()
                    .unwrap()
                    .insert((service.to_owned(), account.to_owned()), secret.to_owned());
                Ok(())
            }

            fn remove(&self, service: &str, account: &str) -> Result<bool, ServiceError> {
                if account == crate::store::SESSION_CREDENTIAL_ACCOUNT {
                    return Err(ServiceError::Failed("keychain locked".to_owned()));
                }
                Ok(self
                    .entries
                    .lock()
                    .unwrap()
                    .remove(&(service.to_owned(), account.to_owned()))
                    .is_some())
            }
        }

        let partial_store = LocalAccountStore::new(Arc::new(FailingSessionKeyring {
            entries: Mutex::new(HashMap::new()),
        }));
        partial_store
            .write_secret(crate::store::SESSION_CREDENTIAL_ACCOUNT, "session-json")
            .unwrap();
        partial_store
            .write_secret(GITHUB_APP_CREDENTIAL_ACCOUNT, "gh-grant-json")
            .unwrap();
        assert!(matches!(
            partial_store.clear_session(),
            Err(AccountError::CredentialStore(_))
        ));
        assert_eq!(
            partial_store
                .read_secret(GITHUB_APP_CREDENTIAL_ACCOUNT)
                .unwrap(),
            None
        );
    }

    #[test]
    fn url_validation_rejects_option_injection_ext_file_and_enforces_token_host_isolation() {
        for (input, expected_err) in [
            ("", CloneUrlError::Empty),
            ("   ", CloneUrlError::Empty),
            (
                "--upload-pack=touch /tmp/pwn",
                CloneUrlError::OptionInjection,
            ),
            ("-u/bin/sh", CloneUrlError::OptionInjection),
            (
                "https://github.com/a/b\n--evil",
                CloneUrlError::ControlCharacters,
            ),
            ("https://github.com/a/b c", CloneUrlError::ControlCharacters),
            ("file:///etc/passwd", CloneUrlError::DisallowedProtocol),
            (
                "ext::sh -c touch% /tmp/pwn",
                CloneUrlError::DisallowedProtocol,
            ),
            ("EXT::sh -c id", CloneUrlError::DisallowedProtocol),
            ("fd::7/repo.git", CloneUrlError::DisallowedProtocol),
            (
                "http://github.com/octocat/repo.git",
                CloneUrlError::DisallowedProtocol,
            ),
            (
                "git://github.com/octocat/repo.git",
                CloneUrlError::DisallowedProtocol,
            ),
            ("/local/path/repo", CloneUrlError::DisallowedProtocol),
            (
                "//github.com/octocat/repo.git",
                CloneUrlError::DisallowedProtocol,
            ),
            ("https://github.com/", CloneUrlError::InvalidFormat),
            (
                "https://user:secret@github.com/octocat/show.git",
                CloneUrlError::InvalidFormat,
            ),
            (
                "https://github.com:443@evil.com/octocat/show.git",
                CloneUrlError::InvalidFormat,
            ),
            ("https://@evil.com/a/b", CloneUrlError::InvalidFormat),
            (
                "ssh://-oProxyCommand=id/repo.git",
                CloneUrlError::InvalidFormat,
            ),
            (
                "git@-oProxyCommand=id:owner/repo.git",
                CloneUrlError::InvalidFormat,
            ),
            (
                "git@github.com:-evil/repo.git",
                CloneUrlError::InvalidFormat,
            ),
        ] {
            assert_eq!(validate_clone_url(input), Err(expected_err), "{input}");
        }

        let gh = validate_clone_url("HTTPS://GITHUB.COM:443/octocat/show.git").unwrap();
        assert_eq!(gh.as_str(), "https://github.com/octocat/show.git");
        assert!(gh.is_github_https());

        for non_github in [
            "https://gitlab.com/team/show.git",
            "https://github.com:8443/octocat/show.git",
            "https://github.com.evil.com/octocat/show.git",
            "https://evil.com/github.com",
            "https://[::1]/octocat/show.git",
            "https://[2001:db8::1]:8443/octocat/show.git",
        ] {
            let parsed = validate_clone_url(non_github).unwrap();
            assert!(!parsed.is_github_https(), "{non_github}");
        }
        let ssh = validate_clone_url("ssh://git@github.com/octocat/show.git").unwrap();
        assert_eq!(ssh.kind(), CloneUrlKind::Ssh);
        assert!(!ssh.is_github_https());
        let scp = validate_clone_url("git@github.com:octocat/show.git").unwrap();
        assert_eq!(scp.kind(), CloneUrlKind::ScpGit);
        assert!(!scp.is_github_https());

        let (account_client, _) = signed_in_account_client("https://accounts.hikarisub.org");
        let clone_client = Arc::new(GitHubCloneClient::new(account_client));
        clone_client
            .save_grant(&GitHubAppGrant::new(
                "ghu_never_leak_me".to_owned(),
                3600,
                "ghr_never_leak_me".to_owned(),
                None,
            ))
            .unwrap();
        let askpass = GitHubCloneAskpass::new(clone_client);

        for trusted_origin in ["https://github.com", "https://GITHUB.COM:443"] {
            assert_eq!(
                askpass.answer_https_prompt(trusted_origin, None).as_deref(),
                Some(GITHUB_CLONE_USERNAME),
                "{trusted_origin}"
            );
            assert_eq!(
                askpass
                    .answer_https_prompt(trusted_origin, Some(GITHUB_CLONE_USERNAME))
                    .as_deref(),
                Some("ghu_never_leak_me"),
                "{trusted_origin}"
            );
        }
        assert_eq!(
            askpass.answer_https_prompt("https://github.com", Some("other-user")),
            None
        );

        for untrusted_origin in [
            "http://github.com",
            "https://github.com:8443",
            "https://github.com.evil.example",
            "https://evil.github.com",
            "https://github.com.",
            "https://gitlab.com",
            "https://evil.example",
            "https://[::1]",
        ] {
            assert_eq!(
                askpass.answer_https_prompt(untrusted_origin, None),
                None,
                "{untrusted_origin}"
            );
            assert_eq!(
                askpass.answer_https_prompt(untrusted_origin, Some(GITHUB_CLONE_USERNAME)),
                None,
                "{untrusted_origin}"
            );
        }
    }

    #[cfg(unix)]
    struct TempDir(PathBuf);

    #[cfg(unix)]
    impl TempDir {
        fn new(tag: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "hikari-gh-clone-{tag}-{}-{:?}",
                std::process::id(),
                thread::current().id()
            ));
            let _ = fs::remove_dir_all(&dir);
            fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    #[cfg(unix)]
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[cfg(unix)]
    fn run_git(cwd: &Path, args: &[&str]) {
        let status = Command::new("git")
            .args(args)
            .current_dir(cwd)
            .status()
            .unwrap();
        assert!(status.success(), "git {args:?} failed");
    }

    #[cfg(unix)]
    #[test]
    fn real_git_clone_delivers_ghu_token_via_askpass_bridge_and_skips_credential_helper() {
        use std::os::unix::fs::PermissionsExt as _;

        let tmp = TempDir::new("askpass-clone");
        let bare = tmp.0.join("hub.git");
        let seed = tmp.0.join("seed");
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&seed).unwrap();
        run_git(&bare, &["init", "--bare", "-q"]);
        run_git(&seed, &["init", "-q"]);
        run_git(&seed, &["config", "user.name", "Test"]);
        run_git(&seed, &["config", "user.email", "test@example.com"]);
        run_git(&seed, &["config", "commit.gpgSign", "false"]);
        fs::write(seed.join("episode.ass"), "[Script Info]\nTitle: Clone\n").unwrap();
        run_git(&seed, &["add", "episode.ass"]);
        run_git(&seed, &["commit", "-qm", "initial"]);
        run_git(&seed, &["remote", "add", "origin", bare.to_str().unwrap()]);
        run_git(&seed, &["push", "-q", "origin", "HEAD"]);
        run_git(&bare, &["update-server-info"]);

        let expected_auth = "Authorization: Basic eC1hY2Nlc3MtdG9rZW46Z2h1X2JyaWRnZV90b2tlbl80Mg==";
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = listener.local_addr().unwrap();
        let bare_served = bare.clone();
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let mut lines = BufReader::new(&stream).lines();
                let req_line = lines.next().and_then(Result::ok).unwrap_or_default();
                let mut authorized = false;
                for line in lines.map_while(Result::ok) {
                    if line == expected_auth {
                        authorized = true;
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                let path = req_line.split(['?', ' ']).nth(1).unwrap_or("/");
                let rel = path.trim_start_matches("/hub.git/");
                let (status, body) = if !authorized {
                    ("401 Unauthorized", Vec::new())
                } else if let Ok(data) = fs::read(bare_served.join(rel)) {
                    ("200 OK", data)
                } else {
                    ("404 Not Found", Vec::new())
                };
                let mut out = &stream;
                let _ = write!(
                    out,
                    "HTTP/1.1 {status}\r\nWWW-Authenticate: Basic realm=\"github\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    body.len()
                );
                let _ = out.write_all(&body);
            }
        });

        let origin = format!("http://{addr}");
        let (account_client, _) = signed_in_account_client("https://accounts.hikarisub.org");
        let clone_client = Arc::new(GitHubCloneClient::new(account_client));
        clone_client
            .save_grant(&GitHubAppGrant::new(
                "ghu_bridge_token_42".to_owned(),
                3600,
                "ghr_bridge_refresh_42".to_owned(),
                None,
            ))
            .unwrap();
        let askpass = GitHubCloneAskpass::with_allowed_origin(clone_client, &origin);

        let home = tmp.0.join("home");
        fs::create_dir_all(&home).unwrap();
        let spy_log = tmp.0.join("cred-store.log");
        fs::write(
            home.join(".gitconfig"),
            format!(
                "[credential]\n\thelper = !f() {{ echo \"$1\" >> \"{}\"; }}; f\n",
                spy_log.display()
            ),
        )
        .unwrap();

        let bridge = AskpassBridge::start(move |prompt| match prompt {
            SignInPrompt::UserName { address } => askpass.answer_https_prompt(&address, None),
            SignInPrompt::Password { address, user } => {
                askpass.answer_https_prompt(&address, Some(&user))
            }
            _ => None,
        })
        .unwrap();

        let helper = tmp.0.join("askpass-helper.py");
        fs::write(
            &helper,
            r#"#!/usr/bin/env python3
import json, os, socket, sys
addr = os.environ["HIKARI_ASKPASS_ADDR"]
host, port = addr.rsplit(":", 1)
req = json.dumps({"token": os.environ["HIKARI_ASKPASS_TOKEN"], "prompt": sys.argv[1], "takes_answer": True}) + "\n"
with socket.create_connection((host, int(port)), timeout=5) as s:
    s.sendall(req.encode("utf-8"))
    data = b""
    while not data.endswith(b"\n"):
        chunk = s.recv(4096)
        if not chunk:
            break
        data += chunk
resp = json.loads(data.decode("utf-8"))
if resp.get("answer") is None:
    sys.exit(1)
sys.stdout.write(resp["answer"] + "\n")
"#,
        )
        .unwrap();
        fs::set_permissions(&helper, fs::Permissions::from_mode(0o755)).unwrap();

        let mut engine = GitEngine::new();
        engine.set_trust(TrustMode::Trusted);
        engine.set_home_override(Some(home));
        engine.set_askpass(&helper, &bridge);
        engine.leave_out_credential_helpers(&origin);

        let dest = tmp.0.join("cloned");
        engine
            .clone_repo(&format!("{origin}/hub.git"), &dest)
            .unwrap();
        assert_eq!(
            fs::read_to_string(dest.join("episode.ass")).unwrap(),
            "[Script Info]\nTitle: Clone\n"
        );
        assert!(
            !spy_log.exists(),
            "user credential helper must not be invoked when disabled for clone origin"
        );
    }
}
