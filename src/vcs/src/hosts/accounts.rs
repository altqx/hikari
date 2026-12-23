use std::fmt;
use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::{VcsFailure, VcsProblem};
use crate::hosts::sign_in::{HostSignIn, HostSignIns, Keep, api_header};
use crate::hosts::{
    HostAccount, HostInstance, HostKind, HttpRequest, HttpResponse, HttpTransport, SignInMethod,
    normalize_https_origin, percent_encode, validate_https_url,
};

/// Keychain service identifier used when storing Git host tokens in [`CredentialStore`].
pub const HOST_CREDENTIAL_SERVICE: &str = "hikarisub.git-host";

/// Probe outcome for an unknown Git host (Q853).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HostProbeResult {
    pub host: String,
    pub kind: HostKind,
    pub api_url: String,
    pub version: Option<String>,
    pub requires_sign_in: bool,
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

/// Polling state for a device-code flow.
#[derive(Clone, PartialEq, Eq)]
pub enum DevicePollStatus {
    Pending,
    SlowDown,
    Authorized(TokenGrant),
    /// The user said no on the site.
    Denied,
    /// The code wasn't used in time.
    Ended,
}

impl fmt::Debug for DevicePollStatus {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Pending => f.write_str("Pending"),
            Self::SlowDown => f.write_str("SlowDown"),
            Self::Authorized(grant) => f.debug_tuple("Authorized").field(grant).finish(),
            Self::Denied => f.write_str("Denied"),
            Self::Ended => f.write_str("Ended"),
        }
    }
}

/// PKCE authorization parameters for browser sign-in (Forgejo & fallback GitHub/GitLab).
#[derive(Clone, PartialEq, Eq)]
pub struct PkceRequest {
    pub authorize_url: String,
    pub verifier: String,
    pub challenge: String,
    pub state: String,
}

impl fmt::Debug for PkceRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceRequest")
            .field("authorize_url", &self.authorize_url)
            .field("verifier", &"[redacted]")
            .field("challenge", &self.challenge)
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

    let gitlab_url = format!("{base}/api/v4/version");
    if let Ok(resp) = transport.send(get_json(&gitlab_url)) {
        if resp.status == 200
            && let Ok(v) = serde_json::from_slice::<Value>(&resp.body)
            && let Some(ver) = v.get("version").and_then(Value::as_str)
        {
            return Ok(Some(HostProbeResult {
                host,
                kind: HostKind::GitLab,
                api_url: format!("{base}/api/v4"),
                version: Some(ver.to_owned()),
                requires_sign_in: false,
            }));
        }
        if resp.status == 401 {
            return Ok(Some(HostProbeResult {
                host,
                kind: HostKind::GitLab,
                api_url: format!("{base}/api/v4"),
                version: None,
                requires_sign_in: true,
            }));
        }
    }

    let forgejo_url = format!("{base}/api/v1/version");
    if let Ok(resp) = transport.send(get_json(&forgejo_url))
        && resp.status == 200
        && let Ok(v) = serde_json::from_slice::<Value>(&resp.body)
        && let Some(ver) = v.get("version").and_then(Value::as_str)
    {
        return Ok(Some(HostProbeResult {
            host,
            kind: HostKind::Forgejo,
            api_url: format!("{base}/api/v1"),
            version: Some(ver.to_owned()),
            requires_sign_in: false,
        }));
    }

    let ghes_url = format!("{base}/api/v3/meta");
    if let Ok(resp) = transport.send(get_json(&ghes_url))
        && resp.status == 200
        && let Ok(v) = serde_json::from_slice::<Value>(&resp.body)
        && (v.get("verifiable_password_authentication").is_some()
            || v.get("installed_version").is_some())
    {
        let ver = v
            .get("installed_version")
            .and_then(Value::as_str)
            .map(str::to_owned);
        return Ok(Some(HostProbeResult {
            host,
            kind: HostKind::GitHub,
            api_url: format!("{base}/api/v3"),
            version: ver,
            requires_sign_in: false,
        }));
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
) -> Result<HostAccount, VcsFailure> {
    let username = fetch_authenticated_username(transport, instance, method, &grant.access_token)?;
    if cancel.load(Ordering::Relaxed) {
        return Err(VcsFailure::new(
            VcsProblem::Cancelled,
            "The sign-in was cancelled.",
        ));
    }
    let scopes = grant.scopes.clone();
    let sign_in = HostSignIn::new(username.clone(), method, grant);
    sign_ins.save(&instance.host, &sign_in, keep)?;
    Ok(HostAccount {
        host: instance.host.clone(),
        kind: instance.kind,
        api_url: instance.api_url.clone(),
        username,
        sign_in_method: method,
        scopes,
    })
}

/// New tokens for `refresh_token`, which the Host then no longer takes.
/// [`VcsProblem::SignInNeeded`] means that it refused, and any other failure that it may still work.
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

/// Polls `token_endpoint` once for a pending device-code sign-in.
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
    let digest = sha256(verifier.as_bytes());
    base64url_no_pad(&digest)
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
        challenge,
        state,
    })
}

/// Exchanges an OAuth PKCE authorization code for its tokens.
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
    Ok(base64url_no_pad(&bytes))
}

fn base64url_no_pad(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    let (chunks, rem) = bytes.as_chunks::<3>();
    for &[a, b, c] in chunks {
        let n = (u32::from(a) << 16) | (u32::from(b) << 8) | u32::from(c);
        out.push(TABLE[((n >> 18) & 63) as usize] as char);
        out.push(TABLE[((n >> 12) & 63) as usize] as char);
        out.push(TABLE[((n >> 6) & 63) as usize] as char);
        out.push(TABLE[(n & 63) as usize] as char);
    }
    match rem {
        [a] => {
            let n = u32::from(*a) << 16;
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
        }
        [a, b] => {
            let n = (u32::from(*a) << 16) | (u32::from(*b) << 8);
            out.push(TABLE[((n >> 18) & 63) as usize] as char);
            out.push(TABLE[((n >> 12) & 63) as usize] as char);
            out.push(TABLE[((n >> 6) & 63) as usize] as char);
        }
        _ => {}
    }
    out
}

fn sha256(data: &[u8]) -> [u8; 32] {
    const K: [u32; 64] = [
        0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4,
        0xab1c5ed5, 0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe,
        0x9bdc06a7, 0xc19bf174, 0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f,
        0x4a7484aa, 0x5cb0a9dc, 0x76f988da, 0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7,
        0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967, 0x27b70a85, 0x2e1b2138, 0x4d2c6dfc,
        0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85, 0xa2bfe8a1, 0xa81a664b,
        0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070, 0x19a4c116,
        0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
        0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7,
        0xc67178f2,
    ];
    let mut h: [u32; 8] = [
        0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab,
        0x5be0cd19,
    ];

    let bit_len = (data.len() as u64).wrapping_mul(8);
    let mut padded = data.to_vec();
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_len.to_be_bytes());

    let (blocks, _) = padded.as_chunks::<64>();
    for block in blocks {
        let mut w = [0u32; 64];
        let (words, _) = block.as_chunks::<4>();
        for (i, &chunk) in words.iter().enumerate() {
            w[i] = u32::from_be_bytes(chunk);
        }
        for i in 16..64 {
            let s0 = w[i - 15].rotate_right(7) ^ w[i - 15].rotate_right(18) ^ (w[i - 15] >> 3);
            let s1 = w[i - 2].rotate_right(17) ^ w[i - 2].rotate_right(19) ^ (w[i - 2] >> 10);
            w[i] = w[i - 16]
                .wrapping_add(s0)
                .wrapping_add(w[i - 7])
                .wrapping_add(s1);
        }
        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut hh] = h;
        for i in 0..64 {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let ch = (e & f) ^ ((!e) & g);
            let t1 = hh
                .wrapping_add(s1)
                .wrapping_add(ch)
                .wrapping_add(K[i])
                .wrapping_add(w[i]);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let maj = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(maj);

            hh = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        for (slot, delta) in h.iter_mut().zip([a, b, c, d, e, f, g, hh]) {
            *slot = slot.wrapping_add(delta);
        }
    }

    let mut out = [0u8; 32];
    for (i, word) in h.iter().enumerate() {
        out[i * 4..i * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    out
}
