use std::fmt;
use std::io::{ErrorKind, Read as _, Write as _};
use std::net::{Ipv4Addr, SocketAddrV4, TcpListener, TcpStream};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use sha2::{Digest as _, Sha256};
use url::Url;

use crate::error::AccountError;
use crate::store::zeroize_string;

/// Default timeout waiting for the browser OAuth loopback callback.
pub const DEFAULT_LOOPBACK_TIMEOUT: Duration = Duration::from_secs(120);

const SIGN_IN_START_PATH: &str = "/v1/auth/start";
const MAX_CALLBACK_HEAD_BYTES: usize = 8192;
const POLL_INTERVAL: Duration = Duration::from_millis(15);
const STREAM_IO_TIMEOUT: Duration = Duration::from_secs(5);

/// Generated PKCE S256 verifier/challenge and 128-bit CSRF state parameter.
#[derive(Clone, PartialEq, Eq)]
pub struct PkceChallenge {
    verifier: String,
    challenge: String,
    state: String,
}

impl PkceChallenge {
    /// Generates a 256-bit PKCE S256 verifier/challenge and 128-bit state using the OS CSPRNG.
    pub fn generate() -> Result<Self, AccountError> {
        let mut verifier_raw = [0u8; 32];
        getrandom::fill(&mut verifier_raw)
            .map_err(|e| AccountError::InvalidConfig(format!("OS CSPRNG unavailable: {e}")))?;
        let mut state_raw = [0u8; 16];
        getrandom::fill(&mut state_raw)
            .map_err(|e| AccountError::InvalidConfig(format!("OS CSPRNG unavailable: {e}")))?;
        let verifier = base64url_no_pad(&verifier_raw);
        let challenge = s256_challenge(&verifier);
        let state = base64url_no_pad(&state_raw);
        Ok(Self {
            verifier,
            challenge,
            state,
        })
    }

    pub fn verifier(&self) -> &str {
        &self.verifier
    }

    pub fn challenge(&self) -> &str {
        &self.challenge
    }

    pub fn state(&self) -> &str {
        &self.state
    }
}

impl fmt::Debug for PkceChallenge {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("PkceChallenge")
            .field("verifier", &"[redacted]")
            .field("challenge", &self.challenge)
            .field("state", &"[redacted]")
            .finish()
    }
}

impl Drop for PkceChallenge {
    fn drop(&mut self) {
        zeroize_string(&mut self.verifier);
        zeroize_string(&mut self.state);
    }
}

/// Verified callback payload received on the local loopback OAuth listener.
#[derive(Clone)]
pub struct AuthCallback {
    code: String,
    code_verifier: String,
    redirect_port: u16,
    cancel: Arc<AtomicBool>,
}

impl AuthCallback {
    pub fn new(code: String, code_verifier: String, redirect_port: u16) -> Self {
        Self {
            code,
            code_verifier,
            redirect_port,
            cancel: Arc::default(),
        }
    }

    fn with_cancel_handle(mut self, cancel: Arc<AtomicBool>) -> Self {
        self.cancel = cancel;
        self
    }

    pub(crate) fn ensure_not_cancelled(&self) -> Result<(), AccountError> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(AccountError::Cancelled);
        }
        Ok(())
    }

    pub fn code(&self) -> &str {
        &self.code
    }

    pub fn code_verifier(&self) -> &str {
        &self.code_verifier
    }

    pub fn redirect_port(&self) -> u16 {
        self.redirect_port
    }
}

impl fmt::Debug for AuthCallback {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("AuthCallback")
            .field("code", &"[redacted]")
            .field("code_verifier", &"[redacted]")
            .field("redirect_port", &self.redirect_port)
            .finish()
    }
}

impl Drop for AuthCallback {
    fn drop(&mut self) {
        zeroize_string(&mut self.code);
        zeroize_string(&mut self.code_verifier);
    }
}

/// Ephemeral `127.0.0.1:0` loopback listener awaiting a single verified OAuth callback.
pub struct LoopbackAuthSession {
    listener: TcpListener,
    port: u16,
    base_url: String,
    authorize_url: String,
    pkce: PkceChallenge,
    cancel: Arc<AtomicBool>,
}

impl fmt::Debug for LoopbackAuthSession {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LoopbackAuthSession")
            .field("port", &self.port)
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl LoopbackAuthSession {
    /// Binds an ephemeral `127.0.0.1:0` socket for HikariSub GitHub sign-in (`/v1/auth/start`).
    pub fn bind_sign_in(base_url: &str) -> Result<Self, AccountError> {
        Self::bind_for_path(base_url, SIGN_IN_START_PATH)
    }

    /// Binds an ephemeral `127.0.0.1:0` socket targeting `start_path` on `base_url`.
    pub fn bind_for_path(base_url: &str, start_path: &str) -> Result<Self, AccountError> {
        if base_url.contains(['\r', '\n']) {
            return Err(AccountError::InvalidConfig(
                "accounts URL must not contain CR or LF".to_owned(),
            ));
        }
        let parsed_base = Url::parse(base_url.trim())
            .map_err(|e| AccountError::InvalidConfig(format!("invalid accounts URL: {e}")))?;
        let base_trimmed = parsed_base.as_str().trim_end_matches('/').to_owned();
        let mut url = Url::parse(&format!("{base_trimmed}{start_path}"))
            .map_err(|e| AccountError::InvalidConfig(format!("invalid accounts URL: {e}")))?;

        let listener = TcpListener::bind(SocketAddrV4::new(Ipv4Addr::LOCALHOST, 0))
            .map_err(|e| AccountError::Network(format!("failed to bind loopback listener: {e}")))?;
        let port = listener
            .local_addr()
            .map_err(|e| AccountError::Network(format!("failed to read loopback port: {e}")))?
            .port();
        listener
            .set_nonblocking(true)
            .map_err(|e| AccountError::Network(format!("failed to configure listener: {e}")))?;

        let pkce = PkceChallenge::generate()?;
        url.query_pairs_mut()
            .append_pair("port", &port.to_string())
            .append_pair("state", pkce.state())
            .append_pair("code_challenge", pkce.challenge())
            .append_pair("code_challenge_method", "S256");

        Ok(Self {
            listener,
            port,
            base_url: base_trimmed,
            authorize_url: url.into(),
            pkce,
            cancel: Arc::new(AtomicBool::new(false)),
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    pub fn authorize_url(&self) -> &str {
        &self.authorize_url
    }

    pub fn pkce(&self) -> &PkceChallenge {
        &self.pkce
    }

    pub fn cancel_handle(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.cancel)
    }

    /// Waits for one valid `/callback` request up to `timeout`, then closes the listener.
    pub fn wait_for_callback(self, timeout: Duration) -> Result<AuthCallback, AccountError> {
        let deadline = Instant::now() + timeout;
        let redirect_target = format!("{}/signed-in", self.base_url);

        loop {
            if self.cancel.load(Ordering::Relaxed) {
                return Err(AccountError::Cancelled);
            }
            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    let _ = stream.set_nonblocking(false);
                    let _ = stream.set_read_timeout(Some(STREAM_IO_TIMEOUT));
                    let _ = stream.set_write_timeout(Some(STREAM_IO_TIMEOUT));
                    match handle_connection(&mut stream, self.pkce.state(), &redirect_target) {
                        ConnectionOutcome::Ignored => continue,
                        ConnectionOutcome::Accepted(code) => {
                            return Ok(AuthCallback::new(
                                code,
                                self.pkce.verifier().to_owned(),
                                self.port,
                            )
                            .with_cancel_handle(self.cancel));
                        }
                        ConnectionOutcome::Rejected(err) => return Err(err),
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    let now = Instant::now();
                    if now >= deadline {
                        return Err(AccountError::Timeout);
                    }
                    let remaining = deadline.saturating_duration_since(now);
                    thread::sleep(POLL_INTERVAL.min(remaining));
                }
                Err(err) => {
                    return Err(AccountError::Network(format!(
                        "loopback accept failed: {err}"
                    )));
                }
            }
        }
    }
}

enum ConnectionOutcome {
    Ignored,
    Accepted(String),
    Rejected(AccountError),
}

fn handle_connection(
    stream: &mut TcpStream,
    expected_state: &str,
    redirect_target: &str,
) -> ConnectionOutcome {
    let Some(raw) = read_http_head(stream) else {
        write_plain_response(stream, "400 Bad Request", "Invalid request.");
        return ConnectionOutcome::Ignored;
    };
    let mut headers = [httparse::EMPTY_HEADER; 32];
    let mut req = httparse::Request::new(&mut headers);
    let parsed = matches!(req.parse(&raw), Ok(httparse::Status::Complete(_)));
    if !parsed {
        write_plain_response(stream, "400 Bad Request", "Malformed HTTP request.");
        return ConnectionOutcome::Ignored;
    }
    if req.method != Some("GET") {
        write_plain_response(stream, "405 Method Not Allowed", "Method not allowed.");
        return ConnectionOutcome::Ignored;
    }
    let Some(target) = req.path else {
        write_plain_response(stream, "400 Bad Request", "Missing path.");
        return ConnectionOutcome::Ignored;
    };
    let Ok(url) = Url::parse(&format!("http://127.0.0.1{target}")) else {
        write_plain_response(stream, "400 Bad Request", "Invalid request URI.");
        return ConnectionOutcome::Ignored;
    };
    if url.path() != "/callback" {
        write_plain_response(stream, "404 Not Found", "Not found.");
        return ConnectionOutcome::Ignored;
    }

    let mut code: Option<String> = None;
    let mut state: Option<String> = None;
    let mut error: Option<String> = None;
    for (k, v) in url.query_pairs() {
        match k.as_ref() {
            "code" => code = Some(v.into_owned()),
            "state" => state = Some(v.into_owned()),
            "error" => error = Some(v.into_owned()),
            _ => {}
        }
    }

    let state_ok = state
        .as_deref()
        .is_some_and(|received| constant_time_eq(received.as_bytes(), expected_state.as_bytes()));
    if !state_ok {
        write_plain_response(stream, "400 Bad Request", "Invalid OAuth state.");
        return ConnectionOutcome::Rejected(AccountError::StateMismatch);
    }

    if let Some(err_code) = error {
        write_plain_response(stream, "400 Bad Request", "Sign-in was denied or failed.");
        return ConnectionOutcome::Rejected(AccountError::BadRequest {
            code: err_code.clone(),
            message: format!("sign-in failed: {err_code}"),
        });
    }

    let Some(code) = code.filter(|c| !c.is_empty()) else {
        write_plain_response(stream, "400 Bad Request", "Missing authorization code.");
        return ConnectionOutcome::Rejected(AccountError::InvalidResponse(
            "missing authorization code in loopback callback".to_owned(),
        ));
    };

    let response = format!(
        "HTTP/1.1 302 Found\r\nLocation: {redirect_target}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
    ConnectionOutcome::Accepted(code)
}

fn read_http_head(stream: &mut TcpStream) -> Option<Vec<u8>> {
    let mut buf = Vec::with_capacity(1024);
    let mut chunk = [0u8; 512];
    while buf.len() < MAX_CALLBACK_HEAD_BYTES {
        match stream.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => {
                let take = n.min(MAX_CALLBACK_HEAD_BYTES - buf.len());
                buf.extend_from_slice(&chunk[..take]);
                if buf.windows(4).any(|w| w == b"\r\n\r\n") {
                    return Some(buf);
                }
            }
            Err(_) => return None,
        }
    }
    None
}

fn write_plain_response(stream: &mut TcpStream, status: &str, body: &str) {
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

/// Computes the RFC 7636 PKCE `S256` challenge for `verifier`.
pub fn s256_challenge(verifier: &str) -> String {
    let digest = Sha256::digest(verifier.as_bytes());
    base64url_no_pad(&digest)
}

/// Constant-time equality comparison for secrets and OAuth CSRF state tokens.
pub fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    let mut diff = a.len() ^ b.len();
    let max_len = a.len().max(b.len());
    for i in 0..max_len {
        let ba = a.get(i).copied().unwrap_or(0);
        let bb = b.get(i).copied().unwrap_or(0);
        diff |= usize::from(ba ^ bb);
    }
    diff == 0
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
