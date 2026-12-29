use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use hikari_base64::encode_url_no_pad;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest as _, Sha256};

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::sign_in::{HostSignIn, HostSignIns, Keep, api_header};
use crate::hosts::{
    HostInstance, HostKind, HttpRequest, HttpResponse, HttpTransport, SignInMethod,
    normalize_https_origin, percent_encode, validate_https_url,
};

pub const HOST_CREDENTIAL_SERVICE: &str = "hikarisub.git-host";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProbeResult {
    pub host: String,
    pub kind: HostKind,
    pub api_url: String,
    pub version: Option<String>,
}

/// Device-code authorization challenge returned by GitHub or GitLab (≥ 17.3).
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct DeviceCodeChallenge {
    pub device_code: String,
    pub user_code: String,
    pub verification_uri: String,
    pub expires_in: u64,
    pub interval: u64,
}

impl fmt::Debug for DeviceCodeChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("DeviceCodeChallenge")
            .field("device_code", &"[redacted]")
            .field("user_code", &self.user_code)
            .field("verification_uri", &self.verification_uri)
            .field("expires_in", &self.expires_in)
            .field("interval", &self.interval)
            .finish()
    }
}

/// The tokens a site gives for a sign-in, a refresh, or a token the user pasted.
#[derive(Clone, PartialEq, Eq)]
pub struct TokenGrant {
    pub access_token: String,
    pub refresh_token: Option<String>,
    /// Seconds from now, or `None` for a token that stays valid.
    pub expires_in: Option<u64>,
    pub scopes: Vec<String>,
}

impl TokenGrant {
    pub fn pasted(token: &str) -> Self {
        Self {
            access_token: token.to_owned(),
            refresh_token: None,
            expires_in: None,
            scopes: Vec::new(),
        }
    }

    fn read(v: &Value) -> Option<Self> {
        let text = |name: &str| {
            v.get(name)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
        };
        let scopes = text("scope").unwrap_or_default().split([' ', ',']);
        Some(Self {
            access_token: text("access_token")?.to_owned(),
            refresh_token: text("refresh_token").map(str::to_owned),
            expires_in: v
                .get("expires_in")
                .and_then(Value::as_u64)
                .filter(|seconds| *seconds > 0),
            scopes: scopes
                .filter(|scope| !scope.is_empty())
                .map(str::to_owned)
                .collect(),
        })
    }
}

impl fmt::Debug for TokenGrant {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TokenGrant")
            .field("access_token", &"[redacted]")
            .field("expires_in", &self.expires_in)
            .field("scopes", &self.scopes)
            .finish_non_exhaustive()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DevicePollStatus {
    Pending,
    SlowDown,
    Authorized(TokenGrant),
    /// The user said no on the site.
    Denied,
    /// The code wasn't used in time.
    Ended,
}

/// PKCE authorization parameters for browser sign-in (Forgejo & fallback GitHub/GitLab).
#[derive(Clone, PartialEq, Eq)]
pub struct PkceRequest {
    pub authorize_url: String,
    pub verifier: String,
    pub state: String,
}

impl fmt::Debug for PkceRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceRequest")
            .field("authorize_url", &self.authorize_url)
            .field("verifier", &"[redacted]")
            .field("state", &self.state)
            .finish()
    }
}

/// Probes an unknown host over HTTPS per Q853: GitLab (`/api/v4/version`), then Forgejo (`/api/v1/version`), then GHES (`/api/v3/meta`).
pub fn probe_unknown_host(
    transport: &dyn HttpTransport,
    scheme_and_host: &str,
) -> Result<Option<HostProbeResult>, VcsFailure> {
    let (base, host) = normalize_https_origin(scheme_and_host)?;

    let ask = |path: &str| {
        let resp = transport.send(get_json(&format!("{base}{path}"))).ok()?;
        let body = (resp.status == 200).then(|| serde_json::from_slice(&resp.body).ok());
        Some((resp.status, body.flatten().unwrap_or(Value::Null)))
    };
    let found = |kind: HostKind, api: &str, version: Option<&str>| {
        Ok(Some(HostProbeResult {
            host: host.clone(),
            kind,
            api_url: format!("{base}{api}"),
            version: version.map(str::to_owned),
        }))
    };

    if let Some((status, v)) = ask("/api/v4/version") {
        let version = v["version"].as_str();
        if version.is_some() || status == 401 {
            return found(HostKind::GitLab, "/api/v4", version);
        }
    }
    if let Some((_, v)) = ask("/api/v1/version")
        && let Some(version) = v["version"].as_str()
    {
        return found(HostKind::Forgejo, "/api/v1", Some(version));
    }
    if let Some((_, v)) = ask("/api/v3/meta")
        && (v.get("verifiable_password_authentication").is_some()
            || v.get("installed_version").is_some())
    {
        let version = v["installed_version"].as_str();
        return found(HostKind::GitHub, "/api/v3", version);
    }

    Ok(None)
}

/// Asks the Host whose tokens `grant` holds, and keeps them only when it answers.
pub fn sign_in(
    transport: &dyn HttpTransport,
    sign_ins: &HostSignIns,
    instance: &HostInstance,
    grant: TokenGrant,
    method: SignInMethod,
    keep: Keep,
    cancel: &AtomicBool,
) -> Result<(), VcsFailure> {
    let username = fetch_authenticated_username(transport, instance, method, &grant.access_token)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VcsFailure::new(
            VcsProblem::Cancelled,
            "The sign-in was cancelled.",
        ));
    }
    let sign_in = HostSignIn::new(username, method, grant);
    sign_ins.save(&instance.host, &sign_in, keep)
}

pub(crate) fn refresh_grant(
    transport: &dyn HttpTransport,
    instance: &HostInstance,
    refresh_token: &str,
) -> Result<TokenGrant, VcsFailure> {
    let client_id = instance.client_id.as_deref().unwrap_or_default();
    let resp = post_form(
        transport,
        &instance.token_url(),
        &[
            ("client_id", client_id),
            ("refresh_token", refresh_token),
            ("grant_type", "refresh_token"),
        ],
    )?;
    let v: Value = serde_json::from_slice(&resp.body).unwrap_or_default();
    if let Some(grant) = TokenGrant::read(&v).filter(|_| resp.status == 200) {
        return Ok(grant);
    }
    let is_refused = matches!(
        v.get("error").and_then(Value::as_str),
        Some("invalid_grant" | "bad_refresh_token" | "unauthorized_client")
    );
    let problem = if is_refused {
        VcsProblem::SignInNeeded
    } else {
        VcsProblem::Failed
    };
    Err(VcsFailure::new(
        problem,
        format!("The sign-in wasn't renewed (HTTP {})", resp.status),
    ))
}

fn post_form(
    transport: &dyn HttpTransport,
    url: &str,
    fields: &[(&str, &str)],
) -> Result<HttpResponse, VcsFailure> {
    let url = validate_https_url(url)?;
    let body: Vec<String> = fields
        .iter()
        .map(|(name, value)| format!("{name}={}", percent_encode(value)))
        .collect();
    transport.send(HttpRequest {
        method: "POST".to_owned(),
        url: url.to_owned(),
        headers: vec![
            ("Accept".to_owned(), "application/json".to_owned()),
            (
                "Content-Type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            ),
        ],
        body: Some(body.join("&").into_bytes()),
    })
}

fn asked_scope(scope: &str) -> Result<&str, VcsFailure> {
    let scope = scope.trim();
    if scope.is_empty() {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            "A sign-in has to name the rights it asks for.",
        ));
    }
    Ok(scope)
}

/// Starts an OAuth device-code sign-in flow against `device_endpoint`. `None` when the site has
/// none, as GitLab before 17.3.
pub fn start_device_code(
    transport: &dyn HttpTransport,
    device_endpoint: &str,
    client_id: &str,
    scope: &str,
) -> Result<Option<DeviceCodeChallenge>, VcsFailure> {
    const NOT_FOUND: u16 = 404;
    let scope = asked_scope(scope)?;
    let resp = post_form(
        transport,
        device_endpoint,
        &[("client_id", client_id), ("scope", scope)],
    )?;
    if resp.status == NOT_FOUND {
        return Ok(None);
    }
    if resp.status < 200 || resp.status >= 300 {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            format!("Device code request failed with HTTP {}", resp.status),
        ));
    }
    let v: Value = serde_json::from_slice(&resp.body).map_err(|e| {
        VcsFailure::new(VcsProblem::Failed, format!("Invalid device code JSON: {e}"))
    })?;
    Ok(Some(DeviceCodeChallenge {
        device_code: v["device_code"].as_str().unwrap_or_default().to_owned(),
        user_code: v["user_code"].as_str().unwrap_or_default().to_owned(),
        verification_uri: v["verification_uri"]
            .as_str()
            .unwrap_or_default()
            .to_owned(),
        expires_in: v["expires_in"].as_u64().unwrap_or(900),
        interval: v["interval"].as_u64().unwrap_or(5),
    }))
}

pub fn poll_device_code(
    transport: &dyn HttpTransport,
    token_endpoint: &str,
    client_id: &str,
    device_code: &str,
) -> Result<DevicePollStatus, VcsFailure> {
    let resp = post_form(
        transport,
        token_endpoint,
        &[
            ("client_id", client_id),
            ("device_code", device_code),
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
        ],
    )?;
    let v: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("Invalid token JSON: {e}")))?;
    if let Some(grant) = TokenGrant::read(&v) {
        return Ok(DevicePollStatus::Authorized(grant));
    }
    match v.get("error").and_then(Value::as_str) {
        Some("authorization_pending") => Ok(DevicePollStatus::Pending),
        Some("slow_down") => Ok(DevicePollStatus::SlowDown),
        Some("access_denied") => Ok(DevicePollStatus::Denied),
        Some("expired_token") => Ok(DevicePollStatus::Ended),
        Some(err) => Err(VcsFailure::new(
            VcsProblem::Failed,
            format!("Device sign-in failed: {err}"),
        )),
        None => Err(VcsFailure::new(
            VcsProblem::Failed,
            format!("Unexpected token response (HTTP {})", resp.status),
        )),
    }
}

/// Computes the RFC 7636 S256 PKCE code challenge (`BASE64URL-NOPAD(SHA256(verifier))`).
pub fn pkce_s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    encode_url_no_pad(&digest)
}

/// Builds a browser PKCE authorization request with a freshly generated CSPRNG verifier and state.
pub fn build_pkce_request(
    authorize_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    scope: &str,
) -> Result<PkceRequest, VcsFailure> {
    let authorize_endpoint = validate_https_url(authorize_endpoint)?;
    let scope = asked_scope(scope)?;
    let verifier = random_base64url(32)?;
    let state = random_base64url(16)?;
    let challenge = pkce_s256_challenge(&verifier);
    let authorize_url = format!(
        "{authorize_endpoint}?response_type=code&client_id={}&redirect_uri={}&scope={}&state={}&code_challenge={}&code_challenge_method=S256",
        percent_encode(client_id),
        percent_encode(redirect_uri),
        percent_encode(scope),
        percent_encode(&state),
        percent_encode(&challenge),
    );
    Ok(PkceRequest {
        authorize_url,
        verifier,
        state,
    })
}

pub fn exchange_pkce_code(
    transport: &dyn HttpTransport,
    token_endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    code: &str,
    verifier: &str,
) -> Result<TokenGrant, VcsFailure> {
    let resp = post_form(
        transport,
        token_endpoint,
        &[
            ("client_id", client_id),
            ("code", code),
            ("redirect_uri", redirect_uri),
            ("code_verifier", verifier),
            ("grant_type", "authorization_code"),
        ],
    )?;
    if resp.status < 200 || resp.status >= 300 {
        return Err(VcsFailure::new(
            VcsProblem::Failed,
            format!("PKCE token exchange failed with HTTP {}", resp.status),
        ));
    }
    let v: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("Invalid token JSON: {e}")))?;
    TokenGrant::read(&v)
        .ok_or_else(|| VcsFailure::new(VcsProblem::Failed, "Missing access_token in response"))
}

fn fetch_authenticated_username(
    transport: &dyn HttpTransport,
    instance: &HostInstance,
    method: SignInMethod,
    token: &str,
) -> Result<String, VcsFailure> {
    let base = validate_https_url(&instance.api_url)?.trim_end_matches('/');
    let url = format!("{base}/user");
    let auth_header = api_header(instance.kind, method, token);
    let field = match instance.kind {
        HostKind::GitHub | HostKind::Forgejo => "login",
        HostKind::GitLab => "username",
    };
    let resp = transport.send(HttpRequest {
        method: "GET".to_owned(),
        url,
        headers: vec![
            ("Accept".to_owned(), "application/json".to_owned()),
            auth_header,
        ],
        body: None,
    })?;
    if resp.status < 200 || resp.status >= 300 {
        let problem = if matches!(resp.status, 401 | 403) {
            VcsProblem::SignInNeeded
        } else {
            VcsProblem::Failed
        };
        return Err(VcsFailure::new(
            problem,
            format!("The site didn't take the sign-in (HTTP {}).", resp.status),
        ));
    }
    let v: Value = serde_json::from_slice(&resp.body)
        .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("Invalid user JSON: {e}")))?;
    v.get(field)
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| VcsFailure::new(VcsProblem::Failed, "Missing username in host response"))
}

fn get_json(url: &str) -> HttpRequest {
    HttpRequest {
        method: "GET".to_owned(),
        url: url.to_owned(),
        headers: vec![("Accept".to_owned(), "application/json".to_owned())],
        body: None,
    }
}

fn random_base64url(byte_len: usize) -> Result<String, VcsFailure> {
    let mut bytes = vec![0u8; byte_len];
    getrandom::fill(&mut bytes)
        .map_err(|e| VcsFailure::new(VcsProblem::Failed, format!("OS CSPRNG unavailable: {e}")))?;
    Ok(encode_url_no_pad(&bytes))
}
