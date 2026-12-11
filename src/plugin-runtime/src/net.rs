use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Map, Value, json};
use ureq::unversioned::resolver::{ArrayVec, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;

pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const TIMEOUT_MS: u64 = 30_000;
pub const MAX_REDIRECTS: usize = 10;

const ALLOWED_METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum BodyEncoding {
    #[default]
    Text,
    Base64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpRequest {
    pub url: String,
    pub method: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
    pub encoding: BodyEncoding,
    pub max_response_bytes: usize,
    pub timeout_ms: u64,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HttpResponse {
    pub status: u16,
    pub url: String,
    pub headers: BTreeMap<String, String>,
    pub body: Vec<u8>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NetError {
    NotGranted(String),
    InvalidParams(String),
    Refused { reason: String, message: String },
    Cancelled,
}

impl NetError {
    pub fn refused(reason: impl Into<String>, message: impl Into<String>) -> Self {
        Self::Refused {
            reason: reason.into(),
            message: message.into(),
        }
    }

    pub fn code_label(&self) -> String {
        match self {
            Self::NotGranted(_) => "not_granted".to_owned(),
            Self::InvalidParams(_) => "invalid_params".to_owned(),
            Self::Refused { reason, .. } => format!("refused {reason}"),
            Self::Cancelled => "cancelled".to_owned(),
        }
    }
}

pub trait HttpTransport: Send + Sync {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError>;
}

/// Extracts `(scheme, host)` from an ASCII HTTP(S) URL, rejecting credentials and control chars.
pub fn parse_http_url(url: &str) -> Result<(&str, String), NetError> {
    if url.bytes().any(|b| b <= 0x20 || b == 0x7F) {
        return Err(NetError::InvalidParams(
            "URL contains whitespace or control chars".to_owned(),
        ));
    }
    let Some((scheme, rest)) = url.split_once("://") else {
        return Err(NetError::InvalidParams("URL missing scheme".to_owned()));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if authority.is_empty() || authority.contains('@') {
        return Err(NetError::InvalidParams(
            "URL authority is missing or has userinfo".to_owned(),
        ));
    }
    let host_raw = if authority.starts_with('[') {
        let Some(end) = authority.find(']') else {
            return Err(NetError::InvalidParams("unclosed IPv6 literal".to_owned()));
        };
        &authority[1..end]
    } else {
        authority.split(':').next().unwrap_or("")
    };
    if host_raw.is_empty() {
        return Err(NetError::InvalidParams("empty host".to_owned()));
    }
    Ok((scheme, host_raw.to_ascii_lowercase()))
}

pub fn is_blocked_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => {
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || (v4.octets()[0] == 100 && (v4.octets()[1] & 0xC0) == 64)
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(mapped));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (v6.segments()[0] & 0xfe00) == 0xfc00
                || (v6.segments()[0] & 0xffc0) == 0xfe80
        }
    }
}

pub fn is_blocked_host(host: &str) -> bool {
    let lower = host.to_ascii_lowercase();
    if lower == "localhost" || lower.ends_with(".localhost") || lower.ends_with(".local") {
        return true;
    }
    if let Ok(ip) = lower.parse::<IpAddr>() {
        return is_blocked_ip(ip);
    }
    false
}

pub fn host_matches_allowlist(host: &str, allowed_hosts: &[String]) -> bool {
    let lower = host.to_ascii_lowercase();
    allowed_hosts.iter().any(|pattern| {
        let p = pattern.to_ascii_lowercase();
        if let Some(suffix) = p.strip_prefix("*.") {
            lower.len() > suffix.len() + 1
                && lower.ends_with(suffix)
                && lower.as_bytes()[lower.len() - suffix.len() - 1] == b'.'
        } else {
            lower == p
        }
    })
}

pub fn validate_target_url(url: &str, allowed_hosts: &[String]) -> Result<String, NetError> {
    let (scheme, host) = parse_http_url(url)?;
    if !scheme.eq_ignore_ascii_case("https") {
        return Err(NetError::refused(
            "not_https",
            "only https URLs are permitted",
        ));
    }
    if is_blocked_host(&host) {
        return Err(NetError::refused(
            "blocked_host",
            format!("host {host} is private or loopback"),
        ));
    }
    if !host_matches_allowlist(&host, allowed_hosts) {
        return Err(NetError::NotGranted(format!(
            "host {host} is not in manifest network.hosts"
        )));
    }
    Ok(host)
}

pub fn parse_api_request(params: &Value) -> Result<HttpRequest, NetError> {
    let Some(obj) = params.as_object() else {
        return Err(NetError::InvalidParams(
            "params must be an object".to_owned(),
        ));
    };
    let Some(url) = obj.get("url").and_then(Value::as_str) else {
        return Err(NetError::InvalidParams("missing url".to_owned()));
    };
    let method = obj
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("GET")
        .to_ascii_uppercase();
    if !ALLOWED_METHODS.contains(&method.as_str()) {
        return Err(NetError::InvalidParams(format!(
            "unsupported HTTP method {method}"
        )));
    }
    let encoding = match obj.get("encoding").and_then(Value::as_str) {
        None | Some("text") => BodyEncoding::Text,
        Some("base64") => BodyEncoding::Base64,
        Some(other) => {
            return Err(NetError::InvalidParams(format!(
                "unsupported encoding {other}"
            )));
        }
    };
    let mut headers = BTreeMap::new();
    if let Some(hdrs) = obj.get("headers") {
        let Some(hobj) = hdrs.as_object() else {
            return Err(NetError::InvalidParams(
                "headers must be an object".to_owned(),
            ));
        };
        for (k, v) in hobj {
            let Some(vs) = v.as_str() else {
                return Err(NetError::InvalidParams(
                    "header values must be strings".to_owned(),
                ));
            };
            headers.insert(k.clone(), vs.to_owned());
        }
    }
    let body = match obj.get("body") {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::String(s)) => match encoding {
            BodyEncoding::Text => s.as_bytes().to_vec(),
            BodyEncoding::Base64 => hikari_base64::decode(s.as_bytes())
                .ok_or_else(|| NetError::InvalidParams("body is not valid base64".to_owned()))?,
        },
        _ => return Err(NetError::InvalidParams("body must be a string".to_owned())),
    };
    if body.len() > MAX_BODY_BYTES {
        return Err(NetError::refused("too_large", "request body is too large"));
    }
    let max_response_bytes = obj
        .get("max_bytes")
        .and_then(Value::as_u64)
        .map(|n| (n as usize).min(MAX_BODY_BYTES))
        .filter(|&n| n > 0)
        .unwrap_or(MAX_BODY_BYTES);
    Ok(HttpRequest {
        url: url.to_owned(),
        method,
        headers,
        body,
        encoding,
        max_response_bytes,
        timeout_ms: TIMEOUT_MS,
    })
}

/// DNS resolver for `ureq` that blocks private/loopback IPs at resolution time (no TOCTOU race).
#[derive(Debug, Default)]
pub struct SafePublicResolver;

impl Resolver for SafePublicResolver {
    fn resolve(
        &self,
        uri: &ureq::http::Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let host = uri.host().ok_or(ureq::Error::HostNotFound)?;
        let port = uri.port_u16().unwrap_or(match uri.scheme_str() {
            Some("http") => 80,
            _ => 443,
        });
        let clean_host = host.trim_start_matches('[').trim_end_matches(']');
        if is_blocked_host(clean_host) {
            return Err(ureq::Error::Other(Box::new(std::io::Error::new(
                std::io::ErrorKind::PermissionDenied,
                "blocked private or loopback host",
            ))));
        }
        let iter = (clean_host, port)
            .to_socket_addrs()
            .map_err(|_| ureq::Error::HostNotFound)?;
        let mut out: ResolvedSocketAddrs =
            ArrayVec::from_fn(|_| SocketAddr::from(([0, 0, 0, 0], 0)));
        out.truncate(0);
        let mut saw_any = false;
        for addr in iter {
            saw_any = true;
            if is_blocked_ip(addr.ip()) {
                return Err(ureq::Error::Other(Box::new(std::io::Error::new(
                    std::io::ErrorKind::PermissionDenied,
                    "resolved IP is private or loopback",
                ))));
            }
            if out.len() < 16 {
                out.push(addr);
            }
        }
        if !saw_any || out.is_empty() {
            return Err(ureq::Error::HostNotFound);
        }
        Ok(out)
    }
}

/// Production `ureq`-based HTTPS transport using `SafePublicResolver` and manual redirect hopping.
pub struct UreqTransport {
    agent: ureq::Agent,
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    pub fn new() -> Self {
        let native = rustls_native_certs::load_native_certs();
        let certs: Vec<ureq::tls::Certificate<'static>> = native
            .certs
            .into_iter()
            .map(|der| ureq::tls::Certificate::from_der(der.as_ref()).to_owned())
            .collect();
        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::Rustls)
            .root_certs(ureq::tls::RootCerts::new_with_certs(&certs))
            .build();
        let config = ureq::Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .timeout_global(Some(Duration::from_millis(TIMEOUT_MS)))
            .build();
        let agent = ureq::Agent::with_parts(
            config,
            ureq::unversioned::transport::DefaultConnector::default(),
            SafePublicResolver,
        );
        Self { agent }
    }
}

impl HttpTransport for UreqTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
        let mut req_builder = ureq::http::Request::builder()
            .method(request.method.as_str())
            .uri(&request.url);
        for (k, v) in &request.headers {
            req_builder = req_builder.header(k.as_str(), v.as_str());
        }
        let http_req = req_builder
            .body(request.body.as_slice())
            .map_err(|e| NetError::InvalidParams(e.to_string()))?;

        let response = self.agent.run(http_req).map_err(|err| match err {
            ureq::Error::Timeout(_) => NetError::refused("timeout", "the request timed out"),
            ureq::Error::HostNotFound => NetError::refused("failed", "the host was not found"),
            other => NetError::refused("failed", other.to_string()),
        })?;

        let status = response.status().as_u16();
        let mut headers = BTreeMap::new();
        for (name, value) in response.headers() {
            if let Ok(s) = value.to_str() {
                headers.insert(name.as_str().to_ascii_lowercase(), s.to_owned());
            }
        }
        let limit = request.max_response_bytes.min(MAX_BODY_BYTES);
        let mut body = Vec::new();
        let mut reader = response
            .into_body()
            .into_reader()
            .take((limit as u64).saturating_add(1));
        reader
            .read_to_end(&mut body)
            .map_err(|e| NetError::refused("failed", e.to_string()))?;
        if body.len() > limit {
            return Err(NetError::refused(
                "too_large",
                "response exceeded max_response_bytes",
            ));
        }
        Ok(HttpResponse {
            status,
            url: request.url.clone(),
            headers,
            body,
        })
    }
}

/// Host-mediated HTTPS relay enforcing per-plugin manifest host grants, redirects, size caps, and cancellation.
pub struct PluginHttpRelay {
    transport: Arc<dyn HttpTransport>,
    cancellations: Mutex<HashMap<String, Vec<Arc<AtomicBool>>>>,
}

impl PluginHttpRelay {
    pub fn new(transport: Arc<dyn HttpTransport>) -> Self {
        Self {
            transport,
            cancellations: Mutex::new(HashMap::new()),
        }
    }

    pub fn register_token(&self, plugin_id: &str) -> Arc<AtomicBool> {
        let token = Arc::new(AtomicBool::new(false));
        let mut map = self.cancellations.lock().unwrap_or_else(|e| e.into_inner());
        map.entry(plugin_id.to_owned())
            .or_default()
            .push(Arc::clone(&token));
        token
    }

    pub fn cancel(&self, plugin_id: &str) {
        let mut map = self.cancellations.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tokens) = map.remove(plugin_id) {
            for t in tokens {
                t.store(true, Ordering::SeqCst);
            }
        }
    }

    pub fn fetch_with_token(
        &self,
        allowed_hosts: &[String],
        mut request: HttpRequest,
        cancel_token: Option<&AtomicBool>,
    ) -> Result<HttpResponse, NetError> {
        let method = request.method.to_ascii_uppercase();
        if !ALLOWED_METHODS.contains(&method.as_str()) {
            return Err(NetError::InvalidParams(format!(
                "unsupported HTTP method {method}"
            )));
        }
        request.method = method;
        if request.max_response_bytes == 0 || request.max_response_bytes > MAX_BODY_BYTES {
            request.max_response_bytes = MAX_BODY_BYTES;
        }
        if request.timeout_ms == 0 {
            request.timeout_ms = TIMEOUT_MS;
        }

        validate_target_url(&request.url, allowed_hosts)?;

        for _ in 0..=MAX_REDIRECTS {
            if cancel_token.is_some_and(|t| t.load(Ordering::SeqCst)) {
                return Err(NetError::Cancelled);
            }
            let resp = self.transport.send(&request)?;
            if cancel_token.is_some_and(|t| t.load(Ordering::SeqCst)) {
                return Err(NetError::Cancelled);
            }
            if matches!(resp.status, 301 | 302 | 303 | 307 | 308)
                && let Some(location) = resp
                    .headers
                    .get("location")
                    .or_else(|| resp.headers.get("Location"))
            {
                let next_url = resolve_redirect_url(&request.url, location)?;
                validate_target_url(&next_url, allowed_hosts)?;
                if matches!(resp.status, 301..=303) && request.method != "HEAD" {
                    request.method = "GET".to_owned();
                    request.body.clear();
                }
                request.url = next_url;
                continue;
            }
            if resp.body.len() > request.max_response_bytes {
                return Err(NetError::refused(
                    "too_large",
                    "response exceeded max_response_bytes",
                ));
            }
            return Ok(resp);
        }
        Err(NetError::refused("failed", "too many redirects"))
    }

    pub fn fetch(
        &self,
        allowed_hosts: &[String],
        request: HttpRequest,
    ) -> Result<HttpResponse, NetError> {
        self.fetch_with_token(allowed_hosts, request, None)
    }

    pub fn fetch_api(
        &self,
        plugin_id: &str,
        allowed_hosts: &[String],
        params: &Value,
    ) -> Result<Value, NetError> {
        let req = parse_api_request(params)?;
        let encoding = req.encoding;
        let token = self.register_token(plugin_id);
        let resp = self.fetch_with_token(allowed_hosts, req, Some(&token))?;
        let body_str = match encoding {
            BodyEncoding::Text => String::from_utf8(resp.body)
                .map_err(|_| NetError::refused("not_text", "response body is not valid UTF-8"))?,
            BodyEncoding::Base64 => hikari_base64::encode(&resp.body),
        };
        let mut hdr_map = Map::new();
        for (k, v) in resp.headers {
            hdr_map.insert(k, Value::String(v));
        }
        Ok(json!({
            "status": resp.status,
            "url": resp.url,
            "headers": Value::Object(hdr_map),
            "body": body_str,
        }))
    }
}

fn resolve_redirect_url(base: &str, location: &str) -> Result<String, NetError> {
    if location.contains("://") {
        return Ok(location.to_owned());
    }
    let Some((scheme, rest)) = base.split_once("://") else {
        return Err(NetError::InvalidParams("invalid base URL".to_owned()));
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    if location.starts_with('/') {
        Ok(format!("{scheme}://{authority}{location}"))
    } else {
        Ok(format!("{scheme}://{authority}/{location}"))
    }
}
