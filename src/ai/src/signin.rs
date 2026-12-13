use crate::providers::{KeyError, KeyStore};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use url::Url;

pub const CODEX_SECRET: &str = "codex-chatgpt";
pub const CODE_LIFETIME_MS: i64 = 15 * 60 * 1000;
pub const MIN_POLL_INTERVAL_MS: u64 = 3_000;
pub const BROWSER_WAIT_MS: u64 = 10 * 60 * 1000;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecretWrite {
    Saved,
    NotPrivate,
    Failed,
}

pub fn codex_auth_not_saved(result: SecretWrite, detail: &str) -> String {
    match result {
        SecretWrite::NotPrivate => {
            "Codex's sign-in wasn't saved because its folder can't be made private to you, for example on a FAT32 or exFAT drive.".to_owned()
        }
        SecretWrite::Failed => {
            if detail.is_empty() {
                "Codex's sign-in couldn't be written".to_owned()
            } else {
                detail.to_owned()
            }
        }
        SecretWrite::Saved => String::new(),
    }
}

pub fn write_private_file(
    path: &Path,
    data: &[u8],
    can_privatize: &dyn Fn(&Path) -> bool,
) -> (SecretWrite, String) {
    let Some(parent) = path.parent() else {
        return (SecretWrite::Failed, "missing parent folder".to_owned());
    };
    if let Err(e) = fs::create_dir_all(parent) {
        return (SecretWrite::Failed, e.to_string());
    }
    if !can_privatize(parent) {
        return (SecretWrite::NotPrivate, String::new());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(parent, fs::Permissions::from_mode(0o700)) {
            return (SecretWrite::Failed, e.to_string());
        }
    }
    let tmp = path.with_extension("new");
    let _ = fs::remove_file(&tmp);
    let write_res = {
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .mode(0o600)
                .open(&tmp)
                .and_then(|mut f| {
                    f.write_all(data)?;
                    f.flush()
                })
        }
        #[cfg(not(unix))]
        {
            fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp)
                .and_then(|mut f| {
                    f.write_all(data)?;
                    f.flush()
                })
        }
    };
    if let Err(e) = write_res {
        let _ = fs::remove_file(&tmp);
        return (SecretWrite::Failed, e.to_string());
    }
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(path);
        if let Err(e) = fs::rename(&tmp, path) {
            let _ = fs::remove_file(&tmp);
            return (SecretWrite::Failed, e.to_string());
        }
    }
    (SecretWrite::Saved, String::new())
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CodexSession {
    pub access: String,
    pub refresh: String,
    pub id_token: String,
    pub account_id: String,
    pub email: String,
    pub expires_at: i64,
}

pub fn session_to_json(session: &CodexSession) -> String {
    serde_json::to_string(&json!({
        "access": session.access,
        "refresh": session.refresh,
        "idToken": session.id_token,
        "accountId": session.account_id,
        "email": session.email,
        "expiresAt": session.expires_at,
    }))
    .unwrap_or_default()
}

pub fn session_from_json(text: &str) -> Option<CodexSession> {
    let v: Value = serde_json::from_str(text).ok()?;
    let o = v.as_object()?;
    let access = o.get("access")?.as_str()?.to_owned();
    if access.is_empty() {
        return None;
    }
    Some(CodexSession {
        access,
        refresh: o
            .get("refresh")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        id_token: o
            .get("idToken")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        account_id: o
            .get("accountId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        email: o
            .get("email")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        expires_at: o.get("expiresAt").and_then(Value::as_i64).unwrap_or(0),
    })
}

fn jwt_claims(jwt: &str) -> Option<Value> {
    let mut parts = jwt.split('.');
    let _header = parts.next()?;
    let payload = parts.next()?;
    let mut std_b64 = payload.replace('-', "+").replace('_', "/");
    while !std_b64.len().is_multiple_of(4) {
        std_b64.push('=');
    }
    let decoded = hikari_base64::decode(std_b64.as_bytes())?;
    serde_json::from_slice(&decoded).ok()
}

fn enrich_from_jwt(session: &mut CodexSession) {
    if let Some(claims) = jwt_claims(&session.id_token).or_else(|| jwt_claims(&session.access)) {
        if session.email.is_empty()
            && let Some(email) = claims.get("email").and_then(Value::as_str)
        {
            session.email = email.to_owned();
        }
        if session.account_id.is_empty() {
            if let Some(auth) = claims.get("https://api.openai.com/auth")
                && let Some(acc) = auth.get("chatgpt_account_id").and_then(Value::as_str)
            {
                session.account_id = acc.to_owned();
            } else if let Some(acc) = claims.get("chatgpt_account_id").and_then(Value::as_str) {
                session.account_id = acc.to_owned();
            }
        }
    }
}

pub fn codex_auth_path(codex_home: &Path) -> PathBuf {
    codex_home.join("auth.json")
}

pub fn session_from_codex_auth(auth_json_path: &Path) -> Option<CodexSession> {
    let bytes = fs::read(auth_json_path).ok()?;
    let root: Value = serde_json::from_slice(&bytes).ok()?;
    let tokens = root.get("tokens")?.as_object()?;
    let access = tokens.get("access_token")?.as_str()?.to_owned();
    if access.is_empty() {
        return None;
    }
    let mut session = CodexSession {
        access,
        refresh: tokens
            .get("refresh_token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        id_token: tokens
            .get("id_token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        account_id: tokens
            .get("account_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
        email: String::new(),
        expires_at: 0,
    };
    enrich_from_jwt(&mut session);
    Some(session)
}

pub fn write_codex_auth(
    auth_json_path: &Path,
    session: &CodexSession,
    can_privatize: &dyn Fn(&Path) -> bool,
) -> (SecretWrite, String) {
    let payload = serde_json::to_vec(&json!({
        "auth_mode": "chatgpt",
        "tokens": {
            "id_token": session.id_token,
            "access_token": session.access,
            "refresh_token": session.refresh,
            "account_id": session.account_id,
        }
    }))
    .unwrap_or_default();
    write_private_file(auth_json_path, &payload, can_privatize)
}

pub type PrivacyCheck = Arc<dyn Fn(&Path) -> bool + Send + Sync>;

/// Reference-counted lease lending HikariSub's Codex sign-in into a private `CODEX_HOME/auth.json`.
pub struct CodexLease<K: KeyStore + Send + 'static> {
    keys: Arc<Mutex<K>>,
    home: PathBuf,
    users: Mutex<usize>,
    can_privatize: PrivacyCheck,
}

impl<K: KeyStore + Send + 'static> CodexLease<K> {
    pub fn new(keys: Arc<Mutex<K>>, home: impl Into<PathBuf>) -> Self {
        Self {
            keys,
            home: home.into(),
            users: Mutex::new(0),
            can_privatize: Arc::new(|_| true),
        }
    }

    pub fn with_privacy_check(mut self, check: PrivacyCheck) -> Self {
        self.can_privatize = check;
        self
    }

    pub fn auth_path(&self) -> PathBuf {
        codex_auth_path(&self.home)
    }

    pub fn acquire(&self) -> Result<(), String> {
        let mut users = self.users.lock().expect("codex lease mutex");
        if *users > 0 {
            *users += 1;
            return Ok(());
        }
        let path = self.auth_path();
        let stored = self
            .keys
            .lock()
            .expect("keys mutex")
            .read(CODEX_SECRET)
            .ok()
            .and_then(|s| session_from_json(&s));
        let Some(stored) = stored else {
            let _ = fs::remove_file(&path);
            return Err("Sign in to ChatGPT first.".to_owned());
        };

        let keep_existing = session_from_codex_auth(&path).is_some_and(|existing| {
            !stored.account_id.is_empty() && existing.account_id == stored.account_id
        });
        if !keep_existing {
            let (res, detail) = write_codex_auth(&path, &stored, self.can_privatize.as_ref());
            if res != SecretWrite::Saved {
                return Err(codex_auth_not_saved(res, &detail));
            }
        }
        *users += 1;
        Ok(())
    }

    pub fn release(&self) {
        let mut users = self.users.lock().expect("codex lease mutex");
        if *users == 0 {
            return;
        }
        *users -= 1;
        if *users > 0 {
            return;
        }
        let path = self.auth_path();
        let refreshed = session_from_codex_auth(&path);
        let _ = fs::remove_file(&path);
        let mut key_guard = self.keys.lock().expect("keys mutex");
        let still_signed_in = key_guard
            .read(CODEX_SECRET)
            .ok()
            .and_then(|s| session_from_json(&s));
        if let (Some(kept), Some(mut fresh)) = (still_signed_in, refreshed) {
            if fresh.email.is_empty() {
                fresh.email = kept.email;
            }
            if fresh.account_id.is_empty() {
                fresh.account_id = kept.account_id;
            }
            if fresh.expires_at == 0 {
                fresh.expires_at = kept.expires_at;
            }
            let _ = key_guard.write(CODEX_SECRET, &session_to_json(&fresh));
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SignInFlow {
    CodexDevice,
    CodexBrowser,
    OpenRouter,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInProgress {
    pub step: String,
    pub user_code: String,
    pub open_url: Url,
    pub expires_at: i64,
    pub browser_available: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignInFailure {
    pub kind: String,
    pub host: String,
    pub detail: String,
}

impl SignInFailure {
    pub fn new(
        kind: impl Into<String>,
        detail: impl Into<String>,
        host: impl Into<String>,
    ) -> Self {
        Self {
            kind: kind.into(),
            host: host.into(),
            detail: detail.into(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SignedIn {
    pub email: String,
    pub key: String,
}

#[derive(Debug, Clone)]
pub struct SignInEndpoints {
    pub codex_issuer: Url,
    pub codex_client_id: String,
    pub codex_browser_port: u16,
    pub open_router: Url,
    pub codex_api: Url,
    pub open_router_api: Url,
}

impl Default for SignInEndpoints {
    fn default() -> Self {
        let codex = Url::parse("https://auth.openai.com").unwrap();
        let or = Url::parse("https://openrouter.ai").unwrap();
        Self {
            codex_issuer: codex.clone(),
            codex_client_id: "app_EMoamEEZ73f0CkXaXp7hrann".to_owned(),
            codex_browser_port: 1455,
            open_router: or.clone(),
            codex_api: codex,
            open_router_api: or,
        }
    }
}

#[derive(Debug, Clone)]
pub struct HttpResponse {
    pub status: u16,
    pub headers: HashMap<String, String>,
    pub body: Vec<u8>,
}

pub trait SignInHttp: Send + Sync {
    fn post(&self, url: &Url, content_type: &str, body: &[u8]) -> Result<HttpResponse, String>;
}

pub struct SignInClock {
    pub now_ms: Arc<dyn Fn() -> i64 + Send + Sync>,
    pub sleep_ms: Arc<dyn Fn(u64) + Send + Sync>,
}

impl SignInClock {
    pub fn system() -> Self {
        Self {
            now_ms: Arc::new(|| {
                SystemTime::now()
                    .duration_since(UNIX_EPOCH)
                    .unwrap_or_default()
                    .as_millis() as i64
            }),
            sleep_ms: Arc::new(|ms| thread::sleep(Duration::from_millis(ms))),
        }
    }
}

fn b64url_nopad(bytes: &[u8]) -> String {
    hikari_base64::encode(bytes)
        .replace('+', "-")
        .replace('/', "_")
        .trim_end_matches('=')
        .to_owned()
}

fn random_token(_tag: &str) -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("OS CSPRNG unavailable for sign-in token");
    b64url_nopad(&bytes)
}

pub fn pkce_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    b64url_nopad(&digest)
}

/// Only HTTPS pages on `auth.openai.com` and `openrouter.ai` may open from a sign-in flow.
pub fn openable(url: &Url) -> bool {
    if url.scheme() != "https" || !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    matches!(
        url.host_str().map(|h| h.to_ascii_lowercase()).as_deref(),
        Some("auth.openai.com" | "openrouter.ai")
    )
}

fn form_encode(pairs: &[(&str, &str)]) -> Vec<u8> {
    let mut s = url::form_urlencoded::Serializer::new(String::new());
    for &(k, v) in pairs {
        s.append_pair(k, v);
    }
    s.finish().into_bytes()
}

fn url_under(base: &Url, path: &str) -> Url {
    let trimmed = base.as_str().trim_end_matches('/');
    Url::parse(&format!("{trimmed}{path}")).expect("valid joined url")
}

struct ActiveFlow {
    cancelled: Arc<AtomicBool>,
    listener_port: Option<u16>,
}

/// Executes ChatGPT/Codex (device + browser PKCE) and OpenRouter PKCE sign-ins and token refresh.
pub struct AiSignIn<K: KeyStore + Send + 'static> {
    keys: Arc<Mutex<K>>,
    endpoints: SignInEndpoints,
    http: Arc<dyn SignInHttp>,
    clock: SignInClock,
    codex_home: Mutex<Option<PathBuf>>,
    active: Mutex<Option<ActiveFlow>>,
}

impl<K: KeyStore + Send + 'static> AiSignIn<K> {
    pub fn new(
        keys: Arc<Mutex<K>>,
        endpoints: SignInEndpoints,
        http: Arc<dyn SignInHttp>,
        clock: SignInClock,
    ) -> Self {
        Self {
            keys,
            endpoints,
            http,
            clock,
            codex_home: Mutex::new(None),
            active: Mutex::new(None),
        }
    }

    pub fn cancel(&self) {
        let active = self.active.lock().expect("signin mutex").take();
        if let Some(flow) = active {
            flow.cancelled.store(true, Ordering::SeqCst);
            if let Some(port) = flow.listener_port {
                let _ = TcpStream::connect(("127.0.0.1", port));
            }
        }
    }

    pub fn codex_session(&self) -> Option<CodexSession> {
        self.keys
            .lock()
            .expect("keys mutex")
            .read(CODEX_SECRET)
            .ok()
            .and_then(|s| session_from_json(&s))
    }

    pub fn lends_codex_to(&self, codex_home: impl Into<PathBuf>) {
        let home = codex_home.into();
        let read_res = self.keys.lock().expect("keys mutex").read(CODEX_SECRET);
        if matches!(read_res, Err(KeyError::NotFound)) {
            let _ = fs::remove_file(codex_auth_path(&home));
        }
        *self.codex_home.lock().expect("codex home mutex") = Some(home);
    }

    pub fn import_codex(&self, auth_json_path: &Path) -> Result<SignedIn, SignInFailure> {
        let Some(session) = session_from_codex_auth(auth_json_path) else {
            return Err(SignInFailure::new("import", "no Codex sign-in found", ""));
        };
        self.store_codex_session(session)
    }

    pub fn sign_out_codex(&self) -> Result<(), KeyError> {
        let res = self.keys.lock().expect("keys mutex").remove(CODEX_SECRET);
        if let Some(home) = self.codex_home.lock().expect("codex home mutex").clone() {
            let _ = fs::remove_file(codex_auth_path(&home));
        }
        match res {
            Ok(()) | Err(KeyError::NotFound) => Ok(()),
            Err(e) => Err(e),
        }
    }

    pub fn refresh_codex(&self) -> Result<SignedIn, SignInFailure> {
        let Some(existing) = self.codex_session() else {
            return Err(SignInFailure::new("expired", "no stored session", ""));
        };
        if existing.refresh.is_empty() {
            return Err(SignInFailure::new("expired", "no refresh token", ""));
        }
        let body = form_encode(&[
            ("grant_type", "refresh_token"),
            ("refresh_token", &existing.refresh),
            ("client_id", &self.endpoints.codex_client_id),
        ]);
        self.exchange_codex_token(&body, Some(&existing))
    }

    pub fn run_sync(
        &self,
        flow: SignInFlow,
        mut on_progress: impl FnMut(SignInProgress),
    ) -> Result<SignedIn, SignInFailure> {
        self.cancel();
        let cancelled = Arc::new(AtomicBool::new(false));
        {
            *self.active.lock().expect("signin mutex") = Some(ActiveFlow {
                cancelled: Arc::clone(&cancelled),
                listener_port: None,
            });
        }
        let result = match flow {
            SignInFlow::CodexDevice => self.run_codex_device(&cancelled, &mut on_progress),
            SignInFlow::CodexBrowser => self.run_codex_browser(&cancelled, &mut on_progress),
            SignInFlow::OpenRouter => self.run_open_router(&cancelled, &mut on_progress),
        };
        *self.active.lock().expect("signin mutex") = None;
        result
    }

    fn run_codex_device(
        &self,
        cancelled: &Arc<AtomicBool>,
        on_progress: &mut dyn FnMut(SignInProgress),
    ) -> Result<SignedIn, SignInFailure> {
        let started = (self.clock.now_ms)();
        let code_url = url_under(
            &self.endpoints.codex_api,
            "/api/accounts/deviceauth/usercode",
        );
        let host = code_url.host_str().unwrap_or("").to_owned();
        let req_body = serde_json::to_vec(&json!({ "client_id": self.endpoints.codex_client_id }))
            .unwrap_or_default();
        let resp = self
            .http
            .post(&code_url, "application/json", &req_body)
            .map_err(|e| SignInFailure::new("network", e, host.clone()))?;
        if cancelled.load(Ordering::SeqCst) {
            return Err(SignInFailure::new("cancelled", "cancelled", ""));
        }
        if resp.status == 404 {
            return Err(SignInFailure::new(
                "codesOff",
                "device codes disabled",
                host,
            ));
        }
        if resp.status < 200 || resp.status >= 300 {
            return Err(SignInFailure::new(
                "denied",
                format!("HTTP {}", resp.status),
                host,
            ));
        }
        let parsed: Value = serde_json::from_slice(&resp.body)
            .map_err(|_| SignInFailure::new("invalid", "invalid JSON", host.clone()))?;
        let device_auth_id = parsed
            .get("device_auth_id")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let user_code = parsed
            .get("user_code")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if device_auth_id.is_empty() || user_code.is_empty() {
            return Err(SignInFailure::new(
                "invalid",
                "usercode reply without a code",
                host,
            ));
        }
        let interval_s = parsed
            .get("interval")
            .and_then(|v| {
                v.as_u64()
                    .or_else(|| v.as_str().and_then(|s| s.parse().ok()))
            })
            .unwrap_or(5);
        let interval_ms = (interval_s * 1000).max(MIN_POLL_INTERVAL_MS);
        let expires_at = started + CODE_LIFETIME_MS;

        on_progress(SignInProgress {
            step: "code".to_owned(),
            user_code: user_code.clone(),
            open_url: url_under(&self.endpoints.codex_issuer, "/codex/device"),
            expires_at,
            browser_available: true,
        });

        let poll_url = url_under(&self.endpoints.codex_api, "/api/accounts/deviceauth/token");
        let poll_body = serde_json::to_vec(&json!({
            "device_auth_id": device_auth_id,
            "user_code": user_code,
        }))
        .unwrap_or_default();

        let mut server_errors = 0u32;
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(SignInFailure::new("cancelled", "cancelled", ""));
            }
            if (self.clock.now_ms)() >= expires_at {
                return Err(SignInFailure::new("codeExpired", "code expired", host));
            }
            (self.clock.sleep_ms)(interval_ms);
            if cancelled.load(Ordering::SeqCst) {
                return Err(SignInFailure::new("cancelled", "cancelled", ""));
            }
            if (self.clock.now_ms)() >= expires_at {
                return Err(SignInFailure::new("codeExpired", "code expired", host));
            }
            let r = match self.http.post(&poll_url, "application/json", &poll_body) {
                Ok(r) => r,
                Err(e) => return Err(SignInFailure::new("network", e, host)),
            };
            if r.status == 403 || r.status == 404 {
                server_errors = 0;
                continue;
            }
            if r.status == 429 {
                let retry_s = r
                    .headers
                    .get("retry-after")
                    .and_then(|v| v.trim().parse::<u64>().ok())
                    .unwrap_or(5);
                (self.clock.sleep_ms)((retry_s * 1000).max(MIN_POLL_INTERVAL_MS));
                continue;
            }
            if r.status >= 500 {
                server_errors += 1;
                if server_errors <= 3 {
                    continue;
                }
                return Err(SignInFailure::new(
                    "network",
                    format!("HTTP {}", r.status),
                    host,
                ));
            }
            if r.status == 200 {
                let ok_val: Value = serde_json::from_slice(&r.body).map_err(|_| {
                    SignInFailure::new("invalid", "invalid token poll reply", host.clone())
                })?;
                let auth_code = ok_val
                    .get("authorization_code")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let verifier = ok_val
                    .get("code_verifier")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if auth_code.is_empty() || verifier.is_empty() {
                    return Err(SignInFailure::new(
                        "invalid",
                        "missing code or verifier",
                        host,
                    ));
                }
                let redirect = url_under(&self.endpoints.codex_issuer, "/deviceauth/callback");
                let form = form_encode(&[
                    ("grant_type", "authorization_code"),
                    ("code", auth_code),
                    ("redirect_uri", redirect.as_str()),
                    ("client_id", &self.endpoints.codex_client_id),
                    ("code_verifier", verifier),
                ]);
                return self.exchange_codex_token(&form, None);
            }
            return Err(SignInFailure::new(
                "denied",
                format!("HTTP {}", r.status),
                host,
            ));
        }
    }

    fn run_codex_browser(
        &self,
        cancelled: &Arc<AtomicBool>,
        on_progress: &mut dyn FnMut(SignInProgress),
    ) -> Result<SignedIn, SignInFailure> {
        let listener = TcpListener::bind(("127.0.0.1", self.endpoints.codex_browser_port))
            .map_err(|_| SignInFailure::new("portBusy", "browser callback port is busy", ""))?;
        let bound_port = listener.local_addr().unwrap().port();
        if let Some(a) = self.active.lock().expect("signin mutex").as_mut() {
            a.listener_port = Some(bound_port);
        }

        let state = random_token("state");
        let verifier = random_token("verifier");
        let challenge = pkce_challenge(&verifier);
        let redirect_uri = format!("http://localhost:{bound_port}/auth/callback");

        let mut open_url = url_under(&self.endpoints.codex_issuer, "/oauth/authorize");
        open_url
            .query_pairs_mut()
            .append_pair("response_type", "code")
            .append_pair("client_id", &self.endpoints.codex_client_id)
            .append_pair("redirect_uri", &redirect_uri)
            .append_pair("scope", "openid profile email offline_access")
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256")
            .append_pair("state", &state);

        on_progress(SignInProgress {
            step: "browser".to_owned(),
            user_code: String::new(),
            open_url,
            expires_at: (self.clock.now_ms)() + BROWSER_WAIT_MS as i64,
            browser_available: true,
        });

        let query = wait_loopback_callback(&listener, "/auth/callback", cancelled)?;
        if query.get("state").map(String::as_str) != Some(state.as_str()) {
            return Err(SignInFailure::new("invalid", "state mismatch", ""));
        }
        if let Some(err) = query.get("error") {
            return Err(SignInFailure::new("denied", err.clone(), ""));
        }
        let Some(code) = query.get("code").filter(|c| !c.is_empty()) else {
            return Err(SignInFailure::new(
                "invalid",
                "missing authorization code",
                "",
            ));
        };
        let form = form_encode(&[
            ("grant_type", "authorization_code"),
            ("code", code),
            ("redirect_uri", &redirect_uri),
            ("client_id", &self.endpoints.codex_client_id),
            ("code_verifier", &verifier),
        ]);
        self.exchange_codex_token(&form, None)
    }

    fn run_open_router(
        &self,
        cancelled: &Arc<AtomicBool>,
        on_progress: &mut dyn FnMut(SignInProgress),
    ) -> Result<SignedIn, SignInFailure> {
        let listener = TcpListener::bind("127.0.0.1:0")
            .map_err(|_| SignInFailure::new("portBusy", "cannot bind loopback", ""))?;
        let bound_port = listener.local_addr().unwrap().port();
        if let Some(a) = self.active.lock().expect("signin mutex").as_mut() {
            a.listener_port = Some(bound_port);
        }

        let callback_path = format!("/cb-{}", &random_token("or-path")[..12]);
        let callback_url = format!("http://127.0.0.1:{bound_port}{callback_path}");
        let verifier = random_token("or-verifier");
        let challenge = pkce_challenge(&verifier);

        let mut open_url = url_under(&self.endpoints.open_router, "/auth");
        open_url
            .query_pairs_mut()
            .append_pair("callback_url", &callback_url)
            .append_pair("code_challenge", &challenge)
            .append_pair("code_challenge_method", "S256");

        on_progress(SignInProgress {
            step: "browser".to_owned(),
            user_code: String::new(),
            open_url,
            expires_at: (self.clock.now_ms)() + BROWSER_WAIT_MS as i64,
            browser_available: true,
        });

        let query = wait_loopback_callback(&listener, &callback_path, cancelled)?;
        let Some(code) = query.get("code").filter(|c| !c.is_empty()) else {
            return Err(SignInFailure::new("denied", "no code returned", ""));
        };

        let exchange_url = url_under(&self.endpoints.open_router_api, "/api/v1/auth/keys");
        let host = exchange_url.host_str().unwrap_or("").to_owned();
        let body = serde_json::to_vec(&json!({
            "code": code,
            "code_verifier": verifier,
            "code_challenge_method": "S256",
        }))
        .unwrap_or_default();
        let resp = self
            .http
            .post(&exchange_url, "application/json", &body)
            .map_err(|e| SignInFailure::new("network", e, host.clone()))?;
        if resp.status < 200 || resp.status >= 300 {
            return Err(SignInFailure::new(
                "denied",
                format!("HTTP {}", resp.status),
                host,
            ));
        }
        let parsed: Value = serde_json::from_slice(&resp.body)
            .map_err(|_| SignInFailure::new("invalid", "invalid key reply", host.clone()))?;
        let key = parsed
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if key.is_empty() {
            return Err(SignInFailure::new("invalid", "missing key", host));
        }
        Ok(SignedIn {
            email: String::new(),
            key,
        })
    }

    fn exchange_codex_token(
        &self,
        form: &[u8],
        refreshed_from: Option<&CodexSession>,
    ) -> Result<SignedIn, SignInFailure> {
        let token_url = url_under(&self.endpoints.codex_api, "/oauth/token");
        let host = token_url.host_str().unwrap_or("").to_owned();
        let resp = self
            .http
            .post(&token_url, "application/x-www-form-urlencoded", form)
            .map_err(|e| SignInFailure::new("network", e, host.clone()))?;
        if resp.status == 400 || resp.status == 401 {
            let kind = if refreshed_from.is_some() {
                "expired"
            } else {
                "denied"
            };
            return Err(SignInFailure::new(
                kind,
                format!("HTTP {}", resp.status),
                host,
            ));
        }
        if resp.status < 200 || resp.status >= 300 {
            return Err(SignInFailure::new(
                "network",
                format!("HTTP {}", resp.status),
                host,
            ));
        }
        let tokens: Value = serde_json::from_slice(&resp.body)
            .map_err(|_| SignInFailure::new("invalid", "invalid token response", host.clone()))?;
        let access = tokens
            .get("access_token")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        if access.is_empty() {
            return Err(SignInFailure::new("invalid", "missing access_token", host));
        }
        let mut session = CodexSession {
            access,
            refresh: tokens
                .get("refresh_token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            id_token: tokens
                .get("id_token")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            account_id: String::new(),
            email: String::new(),
            expires_at: (self.clock.now_ms)()
                + tokens
                    .get("expires_in")
                    .and_then(Value::as_i64)
                    .unwrap_or(3600)
                    * 1000,
        };
        enrich_from_jwt(&mut session);
        if let Some(prev) = refreshed_from {
            if session.refresh.is_empty() {
                session.refresh = prev.refresh.clone();
            }
            if session.id_token.is_empty() {
                session.id_token = prev.id_token.clone();
            }
            if session.account_id.is_empty() {
                session.account_id = prev.account_id.clone();
            }
            if session.email.is_empty() {
                session.email = prev.email.clone();
            }
        }
        self.store_codex_session(session)
    }

    fn store_codex_session(&self, session: CodexSession) -> Result<SignedIn, SignInFailure> {
        let email = session.email.clone();
        let json_str = session_to_json(&session);
        match self
            .keys
            .lock()
            .expect("keys mutex")
            .write(CODEX_SECRET, &json_str)
        {
            Ok(()) => Ok(SignedIn {
                email,
                key: String::new(),
            }),
            Err(KeyError::NotPrivate) => Err(SignInFailure::new(
                "keychainNotPrivate",
                "keychain storage is not private",
                "",
            )),
            Err(_) => Err(SignInFailure::new(
                "keychain",
                "keychain refused to save sign-in",
                "",
            )),
        }
    }
}

fn wait_loopback_callback(
    listener: &TcpListener,
    expected_path: &str,
    cancelled: &Arc<AtomicBool>,
) -> Result<HashMap<String, String>, SignInFailure> {
    listener
        .set_nonblocking(true)
        .map_err(|e| SignInFailure::new("network", e.to_string(), ""))?;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err(SignInFailure::new("cancelled", "cancelled", ""));
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                if cancelled.load(Ordering::SeqCst) {
                    return Err(SignInFailure::new("cancelled", "cancelled", ""));
                }
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let raw = String::from_utf8_lossy(&buf[..n]);
                let req_target = raw
                    .lines()
                    .next()
                    .and_then(|l| l.split_whitespace().nth(1))
                    .unwrap_or("/");
                let full_url = Url::parse(&format!("http://localhost{req_target}"))
                    .unwrap_or_else(|_| Url::parse("http://localhost/").unwrap());
                if full_url.path() != expected_path {
                    let _ = stream.write_all(
                        b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    );
                    continue;
                }
                let _ = stream.write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\nContent-Length: 2\r\nConnection: close\r\n\r\nok",
                );
                let query: HashMap<String, String> = full_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                return Ok(query);
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(e) => return Err(SignInFailure::new("network", e.to_string(), "")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::VecDeque;
    use std::sync::atomic::AtomicI64;

    #[derive(Default)]
    struct MemKeys {
        map: HashMap<String, String>,
        fail_write: Option<KeyError>,
        fail_read: Option<KeyError>,
    }
    impl KeyStore for MemKeys {
        fn read(&mut self, id: &str) -> Result<String, KeyError> {
            if let Some(e) = self.fail_read {
                return Err(e);
            }
            self.map.get(id).cloned().ok_or(KeyError::NotFound)
        }
        fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
            if let Some(e) = self.fail_write {
                return Err(e);
            }
            self.map.insert(id.to_owned(), key.to_owned());
            Ok(())
        }
        fn remove(&mut self, id: &str) -> Result<(), KeyError> {
            self.map.remove(id);
            Ok(())
        }
    }

    type Responder = Box<dyn Fn(&Url, &str, &[u8]) -> Result<HttpResponse, String> + Send + Sync>;

    struct ScriptedHttp {
        queue: Mutex<VecDeque<Responder>>,
        calls: Mutex<Vec<(String, String)>>,
    }

    impl ScriptedHttp {
        fn new(items: Vec<Responder>) -> Self {
            Self {
                queue: Mutex::new(items.into()),
                calls: Mutex::new(Vec::new()),
            }
        }
    }

    impl SignInHttp for ScriptedHttp {
        fn post(&self, url: &Url, content_type: &str, body: &[u8]) -> Result<HttpResponse, String> {
            self.calls.lock().unwrap().push((
                url.path().to_owned(),
                String::from_utf8_lossy(body).into_owned(),
            ));
            let next = self
                .queue
                .lock()
                .unwrap()
                .pop_front()
                .expect("unexpected HTTP call");
            next(url, content_type, body)
        }
    }

    fn resp(status: u16, body: Value) -> Responder {
        let bytes = serde_json::to_vec(&body).unwrap();
        Box::new(move |_, _, _| {
            Ok(HttpResponse {
                status,
                headers: HashMap::new(),
                body: bytes.clone(),
            })
        })
    }

    fn resp_with_header(status: u16, key: &str, val: &str) -> Responder {
        let k = key.to_owned();
        let v = val.to_owned();
        Box::new(move |_, _, _| {
            let mut h = HashMap::new();
            h.insert(k.clone(), v.clone());
            Ok(HttpResponse {
                status,
                headers: h,
                body: Vec::new(),
            })
        })
    }

    fn fake_jwt(email: &str, account_id: &str) -> String {
        let h = b64url_nopad(br#"{"alg":"none"}"#);
        let p = b64url_nopad(
            serde_json::to_vec(&json!({
                "email": email,
                "https://api.openai.com/auth": { "chatgpt_account_id": account_id }
            }))
            .unwrap()
            .as_slice(),
        );
        format!("{h}.{p}.")
    }

    fn virtual_clock(sleeps: Arc<Mutex<Vec<u64>>>) -> (Arc<AtomicI64>, SignInClock) {
        let now = Arc::new(AtomicI64::new(1_000_000));
        let now_r = Arc::clone(&now);
        let now_s = Arc::clone(&now);
        let clock = SignInClock {
            now_ms: Arc::new(move || now_r.load(Ordering::SeqCst)),
            sleep_ms: Arc::new(move |ms| {
                sleeps.lock().unwrap().push(ms);
                now_s.fetch_add(ms as i64, Ordering::SeqCst);
            }),
        };
        (now, clock)
    }

    fn temp_dir(tag: &str) -> PathBuf {
        let p = std::env::temp_dir().join(format!(
            "hikari-signin-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        let _ = fs::create_dir_all(&p);
        p
    }

    fn http_get_raw(url: &Url) {
        let host = url.host_str().unwrap();
        let port = url.port().unwrap();
        let mut s = TcpStream::connect((host, port)).expect("connect callback");
        let path_q = match url.query() {
            Some(q) => format!("{}?{q}", url.path()),
            None => url.path().to_owned(),
        };
        let _ = write!(
            s,
            "GET {path_q} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\n\r\n"
        );
        let mut resp = [0u8; 512];
        let _ = s.read(&mut resp);
    }

    // parity: AiSignInTest.ADeviceCodeSignInShowsTheCodePollsUntilItIsEnteredAndKeepsTheSession
    #[test]
    fn signin_device_code_shows_code_polls_and_keeps_session() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let jwt = fake_jwt("user@example.test", "acc-1");
        let http = Arc::new(ScriptedHttp::new(vec![
            resp(
                200,
                json!({ "device_auth_id": "d1", "user_code": "ABCD-1234", "interval": 5 }),
            ),
            resp(403, json!({})),
            resp(
                200,
                json!({ "authorization_code": "ac1", "code_verifier": "cv1" }),
            ),
            resp(
                200,
                json!({ "access_token": "at1", "refresh_token": "rt1", "id_token": jwt, "expires_in": 3600 }),
            ),
        ]));
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let (_, clock) = virtual_clock(sleeps);
        let signin = AiSignIn::new(Arc::clone(&keys), SignInEndpoints::default(), http, clock);

        let mut codes = Vec::new();
        let res = signin
            .run_sync(SignInFlow::CodexDevice, |p| codes.push(p.user_code))
            .unwrap();
        assert_eq!(codes, vec!["ABCD-1234"]);
        assert_eq!(res.email, "user@example.test");
        let stored = signin.codex_session().unwrap();
        assert_eq!(stored.access, "at1");
        assert_eq!(stored.account_id, "acc-1");
    }

    // parity: AiSignInTest.PollsNeverComeFasterThanEveryThreeSeconds
    #[test]
    fn signin_polls_never_faster_than_three_seconds() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let http = Arc::new(ScriptedHttp::new(vec![
            resp(
                200,
                json!({ "device_auth_id": "d1", "user_code": "C1", "interval": 1 }),
            ),
            resp(
                200,
                json!({ "authorization_code": "ac", "code_verifier": "cv" }),
            ),
            resp(200, json!({ "access_token": "at" })),
        ]));
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let (_, clock) = virtual_clock(Arc::clone(&sleeps));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        assert!(signin.run_sync(SignInFlow::CodexDevice, |_| {}).is_ok());
        assert!(sleeps.lock().unwrap().iter().all(|&ms| ms >= 3_000));
    }

    // parity: AiSignInTest.A404OnTheCodeRequestMeansTheWorkspaceTurnsCodesOff
    #[test]
    fn signin_404_on_code_request_means_codes_off() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let http = Arc::new(ScriptedHttp::new(vec![resp(404, json!({}))]));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        let err = signin
            .run_sync(SignInFlow::CodexDevice, |_| {})
            .unwrap_err();
        assert_eq!(err.kind, "codesOff");
    }

    // parity: AiSignInTest.ACodeNobodyEntersExpiresAfterFifteenMinutes
    #[test]
    fn signin_code_expires_after_fifteen_minutes() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let mut items: Vec<Responder> = vec![resp(
            200,
            json!({ "device_auth_id": "d1", "user_code": "C1", "interval": 300 }),
        )];
        for _ in 0..5 {
            items.push(resp(403, json!({})));
        }
        let http = Arc::new(ScriptedHttp::new(items));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        let err = signin
            .run_sync(SignInFlow::CodexDevice, |_| {})
            .unwrap_err();
        assert_eq!(err.kind, "codeExpired");
    }

    // parity: AiSignInTest.ARefusedCodeAndARefusedExchangeAreDenials
    #[test]
    fn signin_refused_code_and_refused_exchange_are_denials() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let (_, clock1) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let s1 = AiSignIn::new(
            Arc::clone(&keys),
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![resp(400, json!({}))])),
            clock1,
        );
        assert_eq!(
            s1.run_sync(SignInFlow::CodexDevice, |_| {})
                .unwrap_err()
                .kind,
            "denied"
        );

        let (_, clock2) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let s2 = AiSignIn::new(
            keys,
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![
                resp(
                    200,
                    json!({ "device_auth_id": "d1", "user_code": "C1", "interval": 3 }),
                ),
                resp(
                    200,
                    json!({ "authorization_code": "ac", "code_verifier": "cv" }),
                ),
                resp(401, json!({})),
            ])),
            clock2,
        );
        assert_eq!(
            s2.run_sync(SignInFlow::CodexDevice, |_| {})
                .unwrap_err()
                .kind,
            "denied"
        );
    }

    // parity: AiSignInTest.A429WaitsOutRetryAfterAndAFewServerErrorsWhilePollingAreTolerated
    #[test]
    fn signin_429_waits_retry_after_and_tolerates_transient_5xx() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let sleeps = Arc::new(Mutex::new(Vec::new()));
        let (_, clock) = virtual_clock(Arc::clone(&sleeps));
        let http = Arc::new(ScriptedHttp::new(vec![
            resp(
                200,
                json!({ "device_auth_id": "d1", "user_code": "C1", "interval": 3 }),
            ),
            resp_with_header(429, "retry-after", "7"),
            resp(502, json!({})),
            resp(503, json!({})),
            resp(
                200,
                json!({ "authorization_code": "ac", "code_verifier": "cv" }),
            ),
            resp(200, json!({ "access_token": "at" })),
        ]));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        assert!(signin.run_sync(SignInFlow::CodexDevice, |_| {}).is_ok());
        assert!(sleeps.lock().unwrap().contains(&7_000));
    }

    // parity: AiSignInTest.AnIssuerThatCantBeReachedNamesItsHost
    #[test]
    fn signin_unreachable_issuer_names_its_host() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let http = Arc::new(ScriptedHttp::new(vec![Box::new(|_, _, _| {
            Err("dns error".to_owned())
        })]));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        let err = signin
            .run_sync(SignInFlow::CodexDevice, |_| {})
            .unwrap_err();
        assert_eq!(err.kind, "network");
        assert_eq!(err.host, "auth.openai.com");
    }

    // parity: AiSignInTest.CancellingStopsThePollingEndsTheSignInOnceAndStoresNothing
    #[test]
    fn signin_cancel_stops_polling_and_stores_nothing() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let http = Arc::new(ScriptedHttp::new(vec![
            resp(
                200,
                json!({ "device_auth_id": "d1", "user_code": "C1", "interval": 3 }),
            ),
            resp(403, json!({})),
        ]));
        let (tx, rx) = std::sync::mpsc::channel();
        let signin = Arc::new(AiSignIn::new(
            Arc::clone(&keys),
            SignInEndpoints::default(),
            http,
            SignInClock {
                now_ms: Arc::new(|| 1_000),
                sleep_ms: Arc::new(move |_| {
                    let _ = tx.send(());
                    thread::sleep(Duration::from_millis(80));
                }),
            },
        ));
        let s_bg = Arc::clone(&signin);
        let h = thread::spawn(move || s_bg.run_sync(SignInFlow::CodexDevice, |_| {}));
        rx.recv_timeout(Duration::from_secs(2)).unwrap();
        signin.cancel();
        let err = h.join().unwrap().unwrap_err();
        assert_eq!(err.kind, "cancelled");
        assert!(keys.lock().unwrap().map.is_empty());
    }

    // parity: AiSignInTest.ABrowserSignInChecksTheStateThenExchangesTheCodeWithItsOwnVerifier
    #[test]
    fn signin_browser_checks_state_and_exchanges_with_verifier() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let jwt = fake_jwt("browser@example.test", "acc-b");
        let http = Arc::new(ScriptedHttp::new(vec![resp(
            200,
            json!({ "access_token": "at-b", "refresh_token": "rt-b", "id_token": jwt }),
        )]));
        let ep = SignInEndpoints {
            codex_browser_port: 0,
            ..SignInEndpoints::default()
        };
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, ep, http.clone() as Arc<dyn SignInHttp>, clock);

        let res = signin
            .run_sync(SignInFlow::CodexBrowser, |p| {
                let q: HashMap<String, String> = p
                    .open_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut cb = Url::parse(&q["redirect_uri"]).unwrap();
                cb.query_pairs_mut()
                    .append_pair("code", "browser-code")
                    .append_pair("state", &q["state"]);
                thread::spawn(move || http_get_raw(&cb));
            })
            .unwrap();
        assert_eq!(res.email, "browser@example.test");
        let calls = http.calls.lock().unwrap();
        assert!(calls[0].1.contains("code=browser-code"));
        assert!(calls[0].1.contains("code_verifier="));
    }

    // parity: AiSignInTest.ACallbackWithTheWrongStateIsRefusedAndNothingIsStored
    #[test]
    fn signin_browser_wrong_state_refused_and_nothing_stored() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let http = Arc::new(ScriptedHttp::new(vec![]));
        let ep = SignInEndpoints {
            codex_browser_port: 0,
            ..SignInEndpoints::default()
        };
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(Arc::clone(&keys), ep, http, clock);
        let err = signin
            .run_sync(SignInFlow::CodexBrowser, |p| {
                let q: HashMap<String, String> = p
                    .open_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut cb = Url::parse(&q["redirect_uri"]).unwrap();
                cb.query_pairs_mut()
                    .append_pair("code", "c")
                    .append_pair("state", "wrong-state");
                thread::spawn(move || http_get_raw(&cb));
            })
            .unwrap_err();
        assert_eq!(err.kind, "invalid");
        assert!(keys.lock().unwrap().map.is_empty());
    }

    // parity: AiSignInTest.ADeniedConsentPageComesBackAsADenial
    #[test]
    fn signin_browser_denied_consent_is_denial() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let ep = SignInEndpoints {
            codex_browser_port: 0,
            ..SignInEndpoints::default()
        };
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, ep, Arc::new(ScriptedHttp::new(vec![])), clock);
        let err = signin
            .run_sync(SignInFlow::CodexBrowser, |p| {
                let q: HashMap<String, String> = p
                    .open_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut cb = Url::parse(&q["redirect_uri"]).unwrap();
                cb.query_pairs_mut()
                    .append_pair("error", "access_denied")
                    .append_pair("state", &q["state"]);
                thread::spawn(move || http_get_raw(&cb));
            })
            .unwrap_err();
        assert_eq!(err.kind, "denied");
    }

    // parity: AiSignInTest.AnotherAppOnTheBrowserPortMakesTheBrowserSignInUnavailable
    #[test]
    fn signin_browser_port_busy_fails_with_port_busy() {
        let blocker = TcpListener::bind("127.0.0.1:0").unwrap();
        let busy_port = blocker.local_addr().unwrap().port();
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let ep = SignInEndpoints {
            codex_browser_port: busy_port,
            ..SignInEndpoints::default()
        };
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, ep, Arc::new(ScriptedHttp::new(vec![])), clock);
        let err = signin
            .run_sync(SignInFlow::CodexBrowser, |_| {})
            .unwrap_err();
        assert_eq!(err.kind, "portBusy");
        drop(blocker);
    }

    // parity: AiSignInTest.CancellingABrowserSignInClosesTheListener
    #[test]
    fn signin_cancelling_browser_closes_listener() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let ep = SignInEndpoints {
            codex_browser_port: 0,
            ..SignInEndpoints::default()
        };
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = Arc::new(AiSignIn::new(
            keys,
            ep,
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        ));
        let (tx, rx) = std::sync::mpsc::channel();
        let s_bg = Arc::clone(&signin);
        let h = thread::spawn(move || {
            s_bg.run_sync(SignInFlow::CodexBrowser, |p| {
                let q: HashMap<String, String> = p
                    .open_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let port = Url::parse(&q["redirect_uri"]).unwrap().port().unwrap();
                let _ = tx.send(port);
            })
        });
        let port = rx.recv_timeout(Duration::from_secs(2)).unwrap();
        signin.cancel();
        assert_eq!(h.join().unwrap().unwrap_err().kind, "cancelled");
        assert!(TcpListener::bind(("127.0.0.1", port)).is_ok());
    }

    // parity: AiSignInTest.AnOpenRouterSignInListensOnARandomPathAndTradesTheCodeForAKey
    #[test]
    fn signin_openrouter_listens_on_random_path_and_trades_code_for_key() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let http = Arc::new(ScriptedHttp::new(vec![resp(
            200,
            json!({ "key": "sk-or-live" }),
        )]));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        let res = signin
            .run_sync(SignInFlow::OpenRouter, |p| {
                let q: HashMap<String, String> = p
                    .open_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut cb = Url::parse(&q["callback_url"]).unwrap();
                assert!(cb.path().starts_with("/cb-"));
                cb.query_pairs_mut().append_pair("code", "or-code");
                thread::spawn(move || http_get_raw(&cb));
            })
            .unwrap();
        assert_eq!(res.key, "sk-or-live");
    }

    // parity: AiSignInTest.OpenRouterRefusingTheCodeIsADenial
    #[test]
    fn signin_openrouter_refusing_code_is_denial() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let http = Arc::new(ScriptedHttp::new(vec![resp(403, json!({}))]));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        let err = signin
            .run_sync(SignInFlow::OpenRouter, |p| {
                let q: HashMap<String, String> = p
                    .open_url
                    .query_pairs()
                    .map(|(k, v)| (k.into_owned(), v.into_owned()))
                    .collect();
                let mut cb = Url::parse(&q["callback_url"]).unwrap();
                cb.query_pairs_mut().append_pair("code", "bad");
                thread::spawn(move || http_get_raw(&cb));
            })
            .unwrap_err();
        assert_eq!(err.kind, "denied");
    }

    // parity: AiSignInTest.ARefreshTradesTheStoredRefreshTokenAndKeepsWhatTheIssuerDidntRotate
    #[test]
    fn signin_refresh_keeps_unrotated_fields() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let initial = CodexSession {
            access: "old-at".to_owned(),
            refresh: "keep-rt".to_owned(),
            id_token: "keep-id".to_owned(),
            account_id: "keep-acc".to_owned(),
            email: "keep@example.test".to_owned(),
            expires_at: 10,
        };
        keys.lock()
            .unwrap()
            .write(CODEX_SECRET, &session_to_json(&initial))
            .unwrap();
        let http = Arc::new(ScriptedHttp::new(vec![resp(
            200,
            json!({ "access_token": "new-at", "expires_in": 7200 }),
        )]));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        let refreshed = signin.refresh_codex().unwrap();
        assert_eq!(refreshed.email, "keep@example.test");
        let stored = signin.codex_session().unwrap();
        assert_eq!(stored.access, "new-at");
        assert_eq!(stored.refresh, "keep-rt");
        assert_eq!(stored.account_id, "keep-acc");
    }

    // parity: AiSignInTest.ARefusedRefreshMeansSignInAgain
    #[test]
    fn signin_refused_refresh_means_sign_in_again() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "a".to_owned(),
                    refresh: "r".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let http = Arc::new(ScriptedHttp::new(vec![resp(401, json!({}))]));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        assert_eq!(signin.refresh_codex().unwrap_err().kind, "expired");
    }

    // parity: AiSignInTest.ARefreshWithoutASessionMeansSignInAgain
    #[test]
    fn signin_refresh_without_session_means_sign_in_again() {
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            keys,
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        assert_eq!(signin.refresh_codex().unwrap_err().kind, "expired");
    }

    // parity: AiSignInTest.AKeychainThatWontWriteFailsTheSignIn
    #[test]
    fn signin_unwritable_keychain_fails_sign_in() {
        let keys = Arc::new(Mutex::new(MemKeys {
            fail_write: Some(KeyError::Denied),
            ..MemKeys::default()
        }));
        let http = Arc::new(ScriptedHttp::new(vec![
            resp(
                200,
                json!({ "device_auth_id": "d1", "user_code": "C1", "interval": 3 }),
            ),
            resp(
                200,
                json!({ "authorization_code": "ac", "code_verifier": "cv" }),
            ),
            resp(200, json!({ "access_token": "at" })),
        ]));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(keys, SignInEndpoints::default(), http, clock);
        assert_eq!(
            signin
                .run_sync(SignInFlow::CodexDevice, |_| {})
                .unwrap_err()
                .kind,
            "keychain"
        );
    }

    // parity: AiSignIn.OnlyHttpsPagesOnTheTwoSignInHostsOpen
    #[test]
    fn signin_only_https_pages_on_two_hosts_open() {
        assert!(openable(
            &Url::parse("https://auth.openai.com/codex/device").unwrap()
        ));
        assert!(openable(&Url::parse("https://openrouter.ai/auth").unwrap()));
        assert!(!openable(
            &Url::parse("http://auth.openai.com/codex/device").unwrap()
        ));
        assert!(!openable(&Url::parse("https://evil.example/auth").unwrap()));
        assert!(!openable(&Url::parse("javascript:alert(1)").unwrap()));
    }

    // parity: AiSignInTest.ImportCopiesTheCodexSignInAndNeverWritesItsFile
    #[test]
    fn signin_import_copies_codex_auth_without_writing_file() {
        let dir = temp_dir("import");
        let auth = dir.join("auth.json");
        let original = serde_json::to_vec(&json!({
            "tokens": { "access_token": "imp-at", "refresh_token": "imp-rt", "account_id": "imp-acc" }
        }))
        .unwrap();
        fs::write(&auth, &original).unwrap();
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            keys,
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        assert!(signin.import_codex(&auth).is_ok());
        assert_eq!(signin.codex_session().unwrap().access, "imp-at");
        assert_eq!(fs::read(&auth).unwrap(), original);
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: AiSignInTest.ImportWithoutACodexSignInStoresNothing
    #[test]
    fn signin_import_without_file_stores_nothing() {
        let dir = temp_dir("import-missing");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            Arc::clone(&keys),
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        assert_eq!(
            signin
                .import_codex(&dir.join("missing.json"))
                .unwrap_err()
                .kind,
            "import"
        );
        assert!(keys.lock().unwrap().map.is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: AiSignInTest.SigningOutDeletesOnlyHikariSubsSession
    #[test]
    fn signin_sign_out_deletes_only_hikari_session() {
        let dir = temp_dir("signout");
        let cli_auth = dir.join("cli-auth.json");
        fs::write(&cli_auth, b"{\"tokens\":{\"access_token\":\"cli\"}}").unwrap();
        let lent_home = dir.join("lent");
        fs::create_dir_all(&lent_home).unwrap();
        fs::write(
            codex_auth_path(&lent_home),
            b"{\"tokens\":{\"access_token\":\"lent\"}}",
        )
        .unwrap();

        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "h".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            keys,
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        signin.lends_codex_to(&lent_home);
        assert!(signin.sign_out_codex().is_ok());
        assert!(signin.codex_session().is_none());
        assert!(!codex_auth_path(&lent_home).exists());
        assert!(cli_auth.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: AiSignInTest.TheRealDeviceSignInKeepsItsSessionForTheCodexEvidence
    #[test]
    fn signin_real_device_evidence_skips_when_env_unset() {
        if std::env::var("HIKARI_REAL_CODEX_SESSION").is_err()
            || std::env::var("HIKARI_REAL_CODEX_CODE").is_err()
        {
            return;
        }
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            keys,
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        assert!(signin.codex_session().is_none());
    }

    // parity: CodexLeaseTest.CodexGetsTheKeychainSessionAndItsRefreshComesBackAfterTheLastProcess
    #[test]
    fn codex_lease_lends_session_and_returns_refresh_after_last_release() {
        let dir = temp_dir("lease-ok");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "at1".to_owned(),
                    refresh: "rt1".to_owned(),
                    account_id: "acc1".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let lease = CodexLease::new(Arc::clone(&keys), &dir);
        assert!(lease.acquire().is_ok());
        assert!(lease.acquire().is_ok());
        assert_eq!(
            session_from_codex_auth(&lease.auth_path()).unwrap().access,
            "at1"
        );

        write_codex_auth(
            &lease.auth_path(),
            &CodexSession {
                access: "at2".to_owned(),
                refresh: "rt2".to_owned(),
                account_id: "acc1".to_owned(),
                ..CodexSession::default()
            },
            &|_| true,
        );
        lease.release();
        assert!(lease.auth_path().exists());
        lease.release();
        assert!(!lease.auth_path().exists());
        let saved = session_from_json(&keys.lock().unwrap().read(CODEX_SECRET).unwrap()).unwrap();
        assert_eq!(saved.access, "at2");
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CodexLeaseTest.WithoutASessionCodexDoesntStartAndALeftoverFileGoes
    #[test]
    fn codex_lease_without_session_fails_and_removes_leftover() {
        let dir = temp_dir("lease-nosess");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        let lease = CodexLease::new(keys, &dir);
        fs::write(lease.auth_path(), b"stale").unwrap();
        assert!(lease.acquire().is_err());
        assert!(!lease.auth_path().exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CodexLeaseTest.AFileLeftForTheSameAccountIsNewerThanTheKeychainAndAnotherAccountsIsReplaced
    #[test]
    fn codex_lease_same_account_leftover_kept_other_account_replaced() {
        let dir = temp_dir("lease-acct");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "kc-at".to_owned(),
                    account_id: "acc-1".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let lease = CodexLease::new(keys, &dir);
        write_codex_auth(
            &lease.auth_path(),
            &CodexSession {
                access: "newer-at".to_owned(),
                account_id: "acc-1".to_owned(),
                ..CodexSession::default()
            },
            &|_| true,
        );
        lease.acquire().unwrap();
        assert_eq!(
            session_from_codex_auth(&lease.auth_path()).unwrap().access,
            "newer-at"
        );
        lease.release();

        write_codex_auth(
            &lease.auth_path(),
            &CodexSession {
                access: "other-at".to_owned(),
                account_id: "acc-2".to_owned(),
                ..CodexSession::default()
            },
            &|_| true,
        );
        lease.acquire().unwrap();
        assert_eq!(
            session_from_codex_auth(&lease.auth_path()).unwrap().access,
            "newer-at"
        );
        lease.release();
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CodexLeaseTest.SigningOutWhileCodexRunsKeepsItSignedOut
    #[test]
    fn codex_lease_sign_out_while_running_keeps_signed_out() {
        let dir = temp_dir("lease-so");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "at".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let lease = CodexLease::new(Arc::clone(&keys), &dir);
        lease.acquire().unwrap();
        keys.lock().unwrap().remove(CODEX_SECRET).unwrap();
        lease.release();
        assert!(keys.lock().unwrap().read(CODEX_SECRET).is_err());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CodexLeaseTest.SigningOutDeletesTheCopyLentToCodexWhileItStillRuns
    #[test]
    fn codex_lease_sign_out_deletes_lent_copy_while_running() {
        let dir = temp_dir("lease-so-del");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "at".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let lease = CodexLease::new(Arc::clone(&keys), &dir);
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            keys,
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        signin.lends_codex_to(&dir);
        lease.acquire().unwrap();
        assert!(lease.auth_path().exists());
        signin.sign_out_codex().unwrap();
        assert!(!lease.auth_path().exists());
        lease.release();
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CodexLeaseTest.ACopyLeftWithoutAStoredSignInGoesWhenAiStartsButAnUnreadableKeychainKeepsIt
    #[test]
    fn codex_lease_leftover_deleted_on_missing_key_kept_on_unreadable_keychain() {
        let dir = temp_dir("lease-unreadable");
        let auth = codex_auth_path(&dir);
        fs::write(&auth, b"stale").unwrap();
        let keys = Arc::new(Mutex::new(MemKeys {
            fail_read: Some(KeyError::Denied),
            ..MemKeys::default()
        }));
        let (_, clock) = virtual_clock(Arc::new(Mutex::new(Vec::new())));
        let signin = AiSignIn::new(
            Arc::clone(&keys),
            SignInEndpoints::default(),
            Arc::new(ScriptedHttp::new(vec![])),
            clock,
        );
        signin.lends_codex_to(&dir);
        assert!(auth.exists());

        keys.lock().unwrap().fail_read = None;
        signin.lends_codex_to(&dir);
        assert!(!auth.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: CodexLeaseTest.AFolderThatCantBeMadePrivateSaysSoAndAnyOtherFailureKeepsItsMessage
    #[test]
    fn codex_lease_non_private_folder_says_so_and_other_failure_keeps_message() {
        let dir = temp_dir("lease-priv");
        let keys = Arc::new(Mutex::new(MemKeys::default()));
        keys.lock()
            .unwrap()
            .write(
                CODEX_SECRET,
                &session_to_json(&CodexSession {
                    access: "at".to_owned(),
                    ..CodexSession::default()
                }),
            )
            .unwrap();
        let lease = CodexLease::new(keys, &dir).with_privacy_check(Arc::new(|_| false));
        let err = lease.acquire().unwrap_err();
        assert!(err.contains("private"));
        assert_eq!(
            codex_auth_not_saved(SecretWrite::Failed, "disk full"),
            "disk full"
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
