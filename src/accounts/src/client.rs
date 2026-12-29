use std::fmt;
use std::io::Read as _;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use hikari_net_sys::{client_config, send_through, system_proxy_for};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use url::Url;

use crate::auth::AuthCallback;
use crate::error::{AccountError, normalize_etag, parse_error_response, quote_etag};
use crate::state::{AccountProfile, AccountSummary};
use crate::store::{LocalAccountStore, SessionTokens, zeroize_string};

/// Production HikariSub accounts service base URL.
pub const DEFAULT_ACCOUNTS_BASE_URL: &str = "https://accounts.hikarisub.org";

const DEFAULT_TIMEOUT: Duration = Duration::from_secs(30);
const MAX_JSON_RESPONSE_BYTES: u64 = 32 << 20;
const MAX_EXPORT_BYTES: u64 = 64 << 20;
const MAX_AVATAR_BYTES: u64 = 2 << 20;

/// Configuration for [`AccountClient`].
#[derive(Debug, Clone)]
pub struct AccountClientConfig {
    pub base_url: String,
    pub app_version: String,
    pub timeout: Duration,
}

impl AccountClientConfig {
    pub fn production(app_version: impl Into<String>) -> Self {
        Self {
            base_url: DEFAULT_ACCOUNTS_BASE_URL.to_owned(),
            app_version: app_version.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }

    pub fn with_base_url(base_url: impl Into<String>, app_version: impl Into<String>) -> Self {
        Self {
            base_url: base_url.into(),
            app_version: app_version.into(),
            timeout: DEFAULT_TIMEOUT,
        }
    }
}

/// Raw HTTP response body and concurrency headers returned by [`AccountClient`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HttpResource {
    pub status: u16,
    pub etag: Option<String>,
    pub version_id: Option<String>,
    pub body: Vec<u8>,
}

/// Outcome of a conditional `GET` with `If-None-Match`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ConditionalGet {
    NotModified,
    Ok(HttpResource),
}

/// Concurrency precondition required on `PUT` mutations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Precondition<'a> {
    IfMatch(&'a str),
    IfNoneMatchAny,
}

/// Two-step account deletion confirmation token returned by `POST /v1/account/delete-token`.
#[derive(Clone, PartialEq, Eq, Deserialize)]
pub struct DeleteTokenResponse {
    pub delete_token: String,
    pub confirm_handle: String,
    pub expires_in: u64,
}

impl fmt::Debug for DeleteTokenResponse {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeleteTokenResponse")
            .field("delete_token", &"[redacted]")
            .field("confirm_handle", &self.confirm_handle)
            .field("expires_in", &self.expires_in)
            .finish()
    }
}

impl Drop for DeleteTokenResponse {
    fn drop(&mut self) {
        zeroize_string(&mut self.delete_token);
    }
}

#[derive(Serialize)]
struct ExchangeRequest<'a> {
    code: &'a str,
    code_verifier: &'a str,
    redirect_port: u16,
}

#[derive(Deserialize)]
struct ExchangeResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
    account: AccountProfile,
}

#[derive(Serialize)]
struct RefreshRequest<'a> {
    refresh_token: &'a str,
}

#[derive(Deserialize)]
struct RefreshResponse {
    access_token: String,
    refresh_token: String,
    expires_in: u64,
}

#[derive(Serialize)]
struct DeleteAccountRequest<'a> {
    delete_token: &'a str,
    confirm_handle: &'a str,
}

/// HTTPS client for `accounts.hikarisub.org/v1/*` with automatic refresh rotation and ETag helpers.
pub struct AccountClient {
    base_url: String,
    user_agent: String,
    is_loopback: bool,
    agent: ureq::Agent,
    store: Arc<LocalAccountStore>,
    refresh_lock: Mutex<()>,
    session_epoch: AtomicU64,
}

impl std::fmt::Debug for AccountClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AccountClient")
            .field("base_url", &self.base_url)
            .field("user_agent", &self.user_agent)
            .finish_non_exhaustive()
    }
}

impl AccountClient {
    pub fn new(
        config: AccountClientConfig,
        store: Arc<LocalAccountStore>,
    ) -> Result<Self, AccountError> {
        let base_trimmed = config.base_url.trim().trim_end_matches('/').to_owned();
        let parsed = Url::parse(&base_trimmed)
            .map_err(|e| AccountError::InvalidConfig(format!("invalid accounts base URL: {e}")))?;
        let is_loopback = is_loopback_host(parsed.host_str());
        match parsed.scheme() {
            "https" => {}
            "http" if is_loopback => {}
            other => {
                return Err(AccountError::InvalidConfig(format!(
                    "accounts base URL must use https (got {other})"
                )));
            }
        }
        let ureq_cfg = client_config(|cfg| {
            cfg.https_only(!is_loopback)
                .timeout_global(Some(config.timeout))
        });
        let user_agent = format!(
            "HikariSub/{} ({}; {})",
            config.app_version,
            std::env::consts::OS,
            std::env::consts::ARCH
        );
        Ok(Self {
            base_url: base_trimmed,
            user_agent,
            is_loopback,
            agent: ureq::Agent::new_with_config(ureq_cfg),
            store,
            refresh_lock: Mutex::new(()),
            session_epoch: AtomicU64::new(0),
        })
    }

    pub fn production(
        app_version: impl Into<String>,
        store: Arc<LocalAccountStore>,
    ) -> Result<Self, AccountError> {
        Self::new(AccountClientConfig::production(app_version), store)
    }

    pub fn base_url(&self) -> &str {
        &self.base_url
    }

    pub fn user_agent(&self) -> &str {
        &self.user_agent
    }

    pub fn store(&self) -> &Arc<LocalAccountStore> {
        &self.store
    }

    pub fn session_epoch(&self) -> u64 {
        self.session_epoch.load(Ordering::Acquire)
    }

    pub(crate) fn with_session_write_guard<T>(
        &self,
        expected_epoch: u64,
        write: impl FnOnce() -> Result<T, AccountError>,
    ) -> Result<T, AccountError> {
        let _guard = self
            .refresh_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        if self.session_epoch.load(Ordering::Acquire) != expected_epoch
            || self.store.load_session()?.is_none()
        {
            return Err(AccountError::Unauthorized);
        }
        write()
    }
    /// Exchanges a loopback OAuth authorization code and PKCE verifier for a session, saving it locally
    /// unless the sign-in is cancelled before the exchange completes.
    pub fn exchange_code(&self, callback: &AuthCallback) -> Result<SessionTokens, AccountError> {
        callback.ensure_not_cancelled()?;
        let body = serde_json::to_vec(&ExchangeRequest {
            code: callback.code(),
            code_verifier: callback.code_verifier(),
            redirect_port: callback.redirect_port(),
        })
        .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;

        let raw = self.send_raw(
            "POST",
            "/v1/auth/exchange",
            &[("Content-Type", "application/json; charset=utf-8")],
            Some(body),
            MAX_JSON_RESPONSE_BYTES,
        )?;
        if !(200..300).contains(&raw.status) {
            return Err(parse_error_response(
                raw.status,
                raw.etag.as_deref(),
                raw.retry_after,
                &raw.body,
            ));
        }
        let resp: ExchangeResponse = serde_json::from_slice(&raw.body)
            .map_err(|e| AccountError::InvalidResponse(format!("invalid exchange JSON: {e}")))?;
        let session = SessionTokens::new(
            resp.access_token,
            resp.refresh_token,
            resp.expires_in,
            resp.account,
        );
        callback.ensure_not_cancelled()?;
        self.session_epoch.fetch_add(1, Ordering::AcqRel);
        let _guard = self
            .refresh_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.store.save_session(&session)?;
        if let Err(cancelled) = callback.ensure_not_cancelled() {
            self.store.clear_session()?;
            return Err(cancelled);
        }
        Ok(session)
    }

    /// Rotates the stored single-use refresh token via `POST /v1/auth/refresh`.
    pub fn refresh_session(&self) -> Result<SessionTokens, AccountError> {
        let current = self.store.load_session()?.ok_or(AccountError::SignedOut)?;
        self.rotate_token_locked(current.access_token())
    }

    /// Revokes the active session on the server (`POST /v1/auth/sign-out`) and clears local tokens,
    /// keeping a session signed in while the request was pending.
    pub fn sign_out(&self) -> Result<(), AccountError> {
        let sign_out_epoch = self.session_epoch.fetch_add(1, Ordering::AcqRel) + 1;
        let session = self.store.load_session()?;
        let cleared_now = self.store.clear_session();
        let remote_result = match session {
            Some(session) => self
                .send_with_bearer(
                    "POST",
                    "/v1/auth/sign-out",
                    session.access_token(),
                    &[],
                    None,
                    MAX_JSON_RESPONSE_BYTES,
                )
                .and_then(|raw| {
                    if (200..300).contains(&raw.status) {
                        Ok(())
                    } else {
                        Err(parse_error_response(
                            raw.status,
                            raw.etag.as_deref(),
                            raw.retry_after,
                            &raw.body,
                        ))
                    }
                }),
            None => Ok(()),
        };
        let local_result = {
            let _guard = self
                .refresh_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if self.session_epoch() == sign_out_epoch {
                self.session_epoch.fetch_add(1, Ordering::AcqRel);
                self.store.clear_session()
            } else {
                cleared_now
            }
        };
        local_result?;
        match remote_result {
            Ok(()) | Err(AccountError::Unauthorized) | Err(AccountError::SignedOut) => Ok(()),
            Err(err) => Err(err),
        }
    }

    /// Fetches the authenticated account profile and quota summary (`GET /v1/me`).
    pub fn fetch_me(&self) -> Result<AccountSummary, AccountError> {
        let resp = self.execute_authed("GET", "/v1/me", &[], None, MAX_JSON_RESPONSE_BYTES)?;
        serde_json::from_slice(&resp.body)
            .map_err(|e| AccountError::InvalidResponse(format!("invalid /v1/me JSON: {e}")))
    }

    /// Downloads the decrypted UTF-8 JSON account archive (`GET /v1/account/export`).
    pub fn export_account_data(&self) -> Result<Vec<u8>, AccountError> {
        let resp = self.execute_authed(
            "GET",
            "/v1/account/export",
            &[("Accept", "application/json")],
            None,
            MAX_EXPORT_BYTES,
        )?;
        Ok(resp.body)
    }

    /// Requests a short-lived confirmation token for account deletion (`POST /v1/account/delete-token`).
    pub fn request_delete_token(&self) -> Result<DeleteTokenResponse, AccountError> {
        let resp = self.execute_authed(
            "POST",
            "/v1/account/delete-token",
            &[],
            None,
            MAX_JSON_RESPONSE_BYTES,
        )?;
        serde_json::from_slice(&resp.body)
            .map_err(|e| AccountError::InvalidResponse(format!("invalid delete-token JSON: {e}")))
    }

    /// Permanently deletes the account (`DELETE /v1/account`) and clears local tokens.
    pub fn delete_account(
        &self,
        delete_token: &str,
        confirm_handle: &str,
    ) -> Result<(), AccountError> {
        self.delete_json_authed(
            "/v1/account",
            &DeleteAccountRequest {
                delete_token,
                confirm_handle,
            },
        )?;
        self.session_epoch.fetch_add(1, Ordering::AcqRel);
        let _guard = self
            .refresh_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        self.session_epoch.fetch_add(1, Ordering::AcqRel);
        let _ = self.store.clear_session();
        Ok(())
    }

    /// Conditional authenticated `GET` with optional `If-None-Match` ETag header.
    pub fn get_with_etag(
        &self,
        path: &str,
        if_none_match: Option<&str>,
    ) -> Result<ConditionalGet, AccountError> {
        let mut headers = Vec::new();
        let quoted;
        if let Some(etag) = if_none_match.filter(|e| !e.is_empty()) {
            quoted = quote_etag(etag);
            headers.push(("If-None-Match", quoted.as_str()));
        }
        let raw = self.execute_authed_raw("GET", path, &headers, None, MAX_JSON_RESPONSE_BYTES)?;
        if raw.status == 304 {
            return Ok(ConditionalGet::NotModified);
        }
        if !(200..300).contains(&raw.status) {
            return Err(parse_error_response(
                raw.status,
                raw.etag.as_deref(),
                raw.retry_after,
                &raw.body,
            ));
        }
        Ok(ConditionalGet::Ok(HttpResource {
            status: raw.status,
            etag: raw.etag,
            version_id: raw.version_id,
            body: raw.body,
        }))
    }

    /// Authenticated `PUT` enforcing `If-Match` or `If-None-Match: *` optimistic concurrency.
    pub fn put_with_if_match(
        &self,
        path: &str,
        precondition: Precondition<'_>,
        body: &[u8],
    ) -> Result<HttpResource, AccountError> {
        let quoted;
        let header = match precondition {
            Precondition::IfMatch(etag) => {
                quoted = quote_etag(etag);
                ("If-Match", quoted.as_str())
            }
            Precondition::IfNoneMatchAny => ("If-None-Match", "*"),
        };
        let headers = [("Content-Type", "application/json; charset=utf-8"), header];
        self.execute_authed("PUT", path, &headers, Some(body), MAX_JSON_RESPONSE_BYTES)
    }

    /// Authenticated `POST` with JSON request and response bodies.
    pub fn post_json_authed<T: Serialize, R: DeserializeOwned>(
        &self,
        path: &str,
        body: &T,
    ) -> Result<R, AccountError> {
        let encoded =
            serde_json::to_vec(body).map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        let resp = self.post_raw_authed(path, &encoded)?;
        serde_json::from_slice(&resp.body)
            .map_err(|e| AccountError::InvalidResponse(format!("invalid JSON response: {e}")))
    }

    /// Authenticated `POST` with raw JSON bytes and full response metadata.
    pub fn post_raw_authed(&self, path: &str, body: &[u8]) -> Result<HttpResource, AccountError> {
        self.execute_authed(
            "POST",
            path,
            &[("Content-Type", "application/json; charset=utf-8")],
            Some(body),
            MAX_JSON_RESPONSE_BYTES,
        )
    }

    /// Authenticated `DELETE` with optional `If-Match` precondition.
    pub fn delete_resource(&self, path: &str, if_match: Option<&str>) -> Result<(), AccountError> {
        let mut headers = Vec::new();
        let quoted;
        if let Some(etag) = if_match.filter(|e| !e.is_empty()) {
            quoted = quote_etag(etag);
            headers.push(("If-Match", quoted.as_str()));
        }
        self.execute_authed("DELETE", path, &headers, None, MAX_JSON_RESPONSE_BYTES)?;
        Ok(())
    }

    /// Authenticated `DELETE` carrying a JSON request body.
    pub fn delete_json_authed<T: Serialize>(
        &self,
        path: &str,
        body: &T,
    ) -> Result<(), AccountError> {
        let encoded =
            serde_json::to_vec(body).map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        self.execute_authed(
            "DELETE",
            path,
            &[("Content-Type", "application/json; charset=utf-8")],
            Some(&encoded),
            MAX_JSON_RESPONSE_BYTES,
        )?;
        Ok(())
    }

    /// Downloads an avatar image without sending any HikariSub authentication headers.
    pub fn fetch_avatar(&self, avatar_url: &str) -> Result<Vec<u8>, AccountError> {
        let parsed = Url::parse(avatar_url)
            .map_err(|e| AccountError::InvalidConfig(format!("invalid avatar URL: {e}")))?;
        let loopback = is_loopback_host(parsed.host_str());
        if parsed.scheme() != "https"
            && !(parsed.scheme() == "http" && loopback && self.is_loopback)
        {
            return Err(AccountError::InvalidConfig(
                "avatar URL must use https".to_owned(),
            ));
        }
        let req = ureq::http::Request::builder()
            .method("GET")
            .uri(avatar_url)
            .header("User-Agent", &self.user_agent)
            .body(Vec::new())
            .map_err(|e| AccountError::Network(e.to_string()))?;
        let proxy = (!loopback).then(|| system_proxy_for(&parsed)).flatten();
        let resp =
            send_through(&self.agent, proxy.as_ref(), req).map_err(|e| map_ureq_error(&e))?;
        let status = resp.status().as_u16();
        if !(200..300).contains(&status) {
            return Err(AccountError::Server {
                status,
                message: format!("avatar download returned HTTP {status}"),
            });
        }
        read_bounded_body(resp, MAX_AVATAR_BYTES)
    }

    fn execute_authed(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        max_bytes: u64,
    ) -> Result<HttpResource, AccountError> {
        let raw = self.execute_authed_raw(method, path, headers, body, max_bytes)?;
        if !(200..300).contains(&raw.status) {
            return Err(parse_error_response(
                raw.status,
                raw.etag.as_deref(),
                raw.retry_after,
                &raw.body,
            ));
        }
        Ok(HttpResource {
            status: raw.status,
            etag: raw.etag,
            version_id: raw.version_id,
            body: raw.body,
        })
    }

    fn execute_authed_raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<&[u8]>,
        max_bytes: u64,
    ) -> Result<RawResponse, AccountError> {
        let mut session = self.store.load_session()?.ok_or(AccountError::SignedOut)?;
        if session.is_expiring_soon() {
            session = self.rotate_token_locked(session.access_token())?;
        }
        let first = self.send_with_bearer(
            method,
            path,
            session.access_token(),
            headers,
            body,
            max_bytes,
        )?;
        if first.status != 401 {
            return Ok(first);
        }
        let rotated = self.rotate_token_locked(session.access_token())?;
        self.send_with_bearer(
            method,
            path,
            rotated.access_token(),
            headers,
            body,
            max_bytes,
        )
    }

    fn rotate_token_locked(&self, stale_access_token: &str) -> Result<SessionTokens, AccountError> {
        let _guard = self
            .refresh_lock
            .lock()
            .unwrap_or_else(PoisonError::into_inner);
        let epoch_before = self.session_epoch.load(Ordering::Acquire);
        let latest = self
            .store
            .load_session()?
            .ok_or(AccountError::Unauthorized)?;
        if latest.access_token() != stale_access_token && !latest.is_expiring_soon() {
            return Ok(latest);
        }
        let body = serde_json::to_vec(&RefreshRequest {
            refresh_token: latest.refresh_token(),
        })
        .map_err(|e| AccountError::InvalidResponse(e.to_string()))?;
        let raw = self.send_raw(
            "POST",
            "/v1/auth/refresh",
            &[("Content-Type", "application/json; charset=utf-8")],
            Some(body),
            MAX_JSON_RESPONSE_BYTES,
        )?;
        if self.session_epoch.load(Ordering::Acquire) != epoch_before {
            return Err(AccountError::Unauthorized);
        }
        if raw.status == 401 {
            let _ = self.store.clear_session();
            return Err(AccountError::Unauthorized);
        }
        if !(200..300).contains(&raw.status) {
            return Err(parse_error_response(
                raw.status,
                raw.etag.as_deref(),
                raw.retry_after,
                &raw.body,
            ));
        }
        let resp: RefreshResponse = serde_json::from_slice(&raw.body)
            .map_err(|e| AccountError::InvalidResponse(format!("invalid refresh JSON: {e}")))?;
        let next =
            latest.with_rotated_tokens(resp.access_token, resp.refresh_token, resp.expires_in);
        self.store.save_session(&next)?;
        Ok(next)
    }

    fn send_with_bearer(
        &self,
        method: &str,
        path: &str,
        access_token: &str,
        extra_headers: &[(&str, &str)],
        body: Option<&[u8]>,
        max_bytes: u64,
    ) -> Result<RawResponse, AccountError> {
        let auth = format!("Bearer {access_token}");
        let mut headers = Vec::with_capacity(extra_headers.len() + 1);
        headers.push(("Authorization", auth.as_str()));
        headers.extend_from_slice(extra_headers);
        self.send_raw(
            method,
            path,
            &headers,
            body.map(ToOwned::to_owned),
            max_bytes,
        )
    }

    fn send_raw(
        &self,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: Option<Vec<u8>>,
        max_bytes: u64,
    ) -> Result<RawResponse, AccountError> {
        let url_str = if path.starts_with('/') {
            format!("{}{path}", self.base_url)
        } else {
            format!("{}/{path}", self.base_url)
        };
        let parsed = Url::parse(&url_str)
            .map_err(|e| AccountError::InvalidConfig(format!("invalid request URL: {e}")))?;
        let mut builder = ureq::http::Request::builder()
            .method(method)
            .uri(&url_str)
            .header("User-Agent", &self.user_agent);
        for &(name, value) in headers {
            builder = builder.header(name, value);
        }
        let request = builder
            .body(body.unwrap_or_default())
            .map_err(|e| AccountError::InvalidConfig(e.to_string()))?;
        let proxy = (!self.is_loopback)
            .then(|| system_proxy_for(&parsed))
            .flatten();
        let response =
            send_through(&self.agent, proxy.as_ref(), request).map_err(|e| map_ureq_error(&e))?;
        let status = response.status().as_u16();
        let etag = response
            .headers()
            .get("etag")
            .and_then(|v| v.to_str().ok())
            .map(normalize_etag)
            .filter(|s| !s.is_empty());
        let version_id = response
            .headers()
            .get("x-hikari-version-id")
            .and_then(|v| v.to_str().ok())
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        let retry_after = response
            .headers()
            .get("retry-after")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        let body = read_bounded_body(response, max_bytes)?;
        Ok(RawResponse {
            status,
            etag,
            version_id,
            retry_after,
            body,
        })
    }
}

struct RawResponse {
    status: u16,
    etag: Option<String>,
    version_id: Option<String>,
    retry_after: Option<u64>,
    body: Vec<u8>,
}

fn read_bounded_body(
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
            "response exceeds size limit".to_owned(),
        ));
    }
    Ok(body)
}

fn map_ureq_error(err: &ureq::Error) -> AccountError {
    match err {
        ureq::Error::Timeout(_) => AccountError::Timeout,
        other => AccountError::Network(other.to_string()),
    }
}

fn is_loopback_host(host: Option<&str>) -> bool {
    matches!(host, Some("127.0.0.1" | "localhost" | "[::1]" | "::1"))
}
