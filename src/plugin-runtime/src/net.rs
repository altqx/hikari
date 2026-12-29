use std::collections::{BTreeMap, HashMap};
use std::io::Read;
use std::net::{IpAddr, SocketAddr, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hikari_net_sys::{SystemProxy, client_config, send_through, system_proxy_for};
use hikari_plugin_protocol::rpc::PluginRpcError;
use serde_json::{Map, Value, json};
use ureq::unversioned::resolver::{ArrayVec, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::NextTimeout;
use url::Url;

pub const MAX_BODY_BYTES: usize = 16 * 1024 * 1024;
pub const TIMEOUT_MS: u64 = 30_000;
pub const MAX_REDIRECTS: usize = 5;
const MAX_HEADERS: usize = 64;
const MAX_HEADER_BYTES: usize = 8192;

const SLOWEST_BYTES_PER_MS: u64 = 32;

/// The time to allow a download of `bytes`, down to 32 kB/s.
pub fn transfer_timeout_ms(bytes: usize) -> u64 {
    2 * TIMEOUT_MS + bytes as u64 / SLOWEST_BYTES_PER_MS
}

const ALLOWED_METHODS: &[&str] = &["GET", "HEAD", "POST", "PUT", "PATCH", "DELETE"];
/// The headers a plugin can't set, besides `proxy-…`.
const APP_HEADERS: &[&str] = &[
    "host",
    "cookie",
    "connection",
    "content-length",
    "transfer-encoding",
    "upgrade",
    "te",
    "trailer",
    "keep-alive",
    "expect",
];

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
    NotGranted { host: String },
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

    pub fn into_rpc_error(self) -> PluginRpcError {
        match self {
            Self::NotGranted { host } => PluginRpcError {
                data: Some(Box::new(json!({ "host": host }))),
                ..PluginRpcError::refused(
                    "not_granted",
                    format!("“{host}” isn't a host the plugin declared"),
                )
            },
            Self::InvalidParams(message) => PluginRpcError::invalid_params(message),
            Self::Refused { reason, message } => {
                PluginRpcError::refused("refused", message).with_reason(&reason)
            }
            Self::Cancelled => PluginRpcError::refused("refused", "the request was dropped")
                .with_reason("cancelled"),
        }
    }

    pub fn code_label(&self) -> String {
        match self {
            Self::NotGranted { .. } => "not_granted".to_owned(),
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
            let [a, b, ..] = v4.octets();
            v4.is_loopback()
                || v4.is_private()
                || v4.is_link_local()
                || v4.is_unspecified()
                || v4.is_multicast()
                || v4.is_broadcast()
                || a == 0
                || (a == 100 && (b & 0xC0) == 64)
                || (a == 198 && (b & 0xFE) == 18)
                || a >= 240
        }
        IpAddr::V6(v6) => {
            if let Some(mapped) = v6.to_ipv4_mapped() {
                return is_blocked_ip(IpAddr::V4(mapped));
            }
            let segs = v6.segments();
            if segs[0] == 0x0064
                && segs[1] == 0xff9b
                && segs[2] == 0
                && segs[3] == 0
                && segs[4] == 0
                && segs[5] == 0
            {
                let embedded = std::net::Ipv4Addr::new(
                    (segs[6] >> 8) as u8,
                    (segs[6] & 0xff) as u8,
                    (segs[7] >> 8) as u8,
                    (segs[7] & 0xff) as u8,
                );
                return is_blocked_ip(IpAddr::V4(embedded));
            }
            v6.is_loopback()
                || v6.is_unspecified()
                || v6.is_multicast()
                || (segs[0] & 0xfe00) == 0xfc00
                || (segs[0] & 0xffc0) == 0xfe80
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
    let port = Url::parse(url).map_err(|_| bad_param("not a URL"))?.port();
    if port.is_some() {
        return Err(NetError::refused("port", "plugins reach port 443 only"));
    }
    if is_blocked_host(&host) {
        return Err(NetError::refused(
            "blocked_host",
            format!("host {host} is private or loopback"),
        ));
    }
    if !host_matches_allowlist(&host, allowed_hosts) {
        return Err(NetError::NotGranted { host });
    }
    Ok(host)
}

fn bad_param(message: impl Into<String>) -> NetError {
    NetError::InvalidParams(message.into())
}

fn request_header(name: &str, value: &Value) -> Result<String, NetError> {
    let is_token = |b: u8| b.is_ascii_alphanumeric() || b"!#$%&'*+-.^_`|~".contains(&b);
    if name.is_empty() || !name.bytes().all(is_token) {
        return Err(bad_param(format!("“{name}” isn't a header name")));
    }
    let lower = name.to_ascii_lowercase();
    if APP_HEADERS.contains(&lower.as_str()) || lower.starts_with("proxy-") {
        return Err(bad_param(format!("HikariSub sets “{name}” itself")));
    }
    value
        .as_str()
        .filter(|value| value.len() <= MAX_HEADER_BYTES && !value.contains(['\r', '\n', '\0']))
        .map(str::to_owned)
        .ok_or_else(|| bad_param("a header value is one line of text"))
}

fn request_body(
    given: Option<&Value>,
    method: &str,
    encoding: BodyEncoding,
) -> Result<Vec<u8>, NetError> {
    let Some(given) = given else {
        return Ok(Vec::new());
    };
    let text = given
        .as_str()
        .ok_or_else(|| bad_param("the body must be a string"))?;
    if matches!(method, "GET" | "HEAD") {
        return Err(bad_param(format!("{method} requests carry no body")));
    }
    let body = match encoding {
        BodyEncoding::Text => text.as_bytes().to_vec(),
        BodyEncoding::Base64 => hikari_base64::decode(text.as_bytes())
            .ok_or_else(|| bad_param("the body isn't base64"))?,
    };
    if body.len() > MAX_BODY_BYTES {
        return Err(NetError::refused(
            "too_large",
            "the body is larger than 16 MiB",
        ));
    }
    Ok(body)
}

pub fn parse_api_request(params: &Value) -> Result<HttpRequest, NetError> {
    let fields = params
        .as_object()
        .ok_or_else(|| bad_param("the request must be a table"))?;
    let known = ["url", "method", "headers", "body", "encoding"];
    if let Some(key) = fields.keys().find(|key| !known.contains(&key.as_str())) {
        return Err(bad_param(format!("“{key}” isn't part of a request")));
    }
    let url = fields
        .get("url")
        .and_then(Value::as_str)
        .ok_or_else(|| bad_param("needs a url"))?;
    let method = fields
        .get("method")
        .map_or(Some("GET"), Value::as_str)
        .filter(|method| ALLOWED_METHODS.contains(method))
        .ok_or_else(|| bad_param("the method is GET, HEAD, POST, PUT, PATCH or DELETE"))?;
    let encoding = match fields.get("encoding").map(Value::as_str) {
        None | Some(Some("utf8")) => BodyEncoding::Text,
        Some(Some("base64")) => BodyEncoding::Base64,
        _ => return Err(bad_param("the encoding is utf8 or base64")),
    };
    let headers = match fields.get("headers") {
        None => BTreeMap::new(),
        Some(given) => given
            .as_object()
            .filter(|headers| headers.len() <= MAX_HEADERS)
            .ok_or_else(|| {
                bad_param("headers must be a table of at most 64 names and text values")
            })?
            .iter()
            .map(|(name, value)| Ok((name.clone(), request_header(name, value)?)))
            .collect::<Result<_, NetError>>()?,
    };
    Ok(HttpRequest {
        url: url.to_owned(),
        method: method.to_owned(),
        headers,
        body: request_body(fields.get("body"), method, encoding)?,
        encoding,
        max_response_bytes: MAX_BODY_BYTES,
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

/// Production `ureq`-based HTTPS transport with manual redirect hopping. It goes through the
/// system's proxy, or directly with [`SafePublicResolver`].
pub struct UreqTransport {
    direct: ureq::Agent,
    proxied: ureq::Agent,
    proxy_for: fn(&Url) -> Option<SystemProxy>,
}

impl Default for UreqTransport {
    fn default() -> Self {
        Self::new()
    }
}

impl UreqTransport {
    pub fn new() -> Self {
        Self::with_proxies(system_proxy_for)
    }

    fn with_proxies(proxy_for: fn(&Url) -> Option<SystemProxy>) -> Self {
        let config =
            client_config(|config| config.timeout_global(Some(Duration::from_millis(TIMEOUT_MS))));
        Self {
            direct: ureq::Agent::with_parts(
                config.clone(),
                ureq::unversioned::transport::DefaultConnector::default(),
                SafePublicResolver,
            ),
            proxied: ureq::Agent::new_with_config(config),
            proxy_for,
        }
    }
}

/// The proxy looks the site up again, so this refuses what this computer knows to be private. A
/// name that only the proxy knows is the proxy's to allow.
fn refuse_private_site(address: &Url) -> Result<(), NetError> {
    let host = address.host_str().unwrap_or("").trim_matches(['[', ']']);
    let is_private = is_blocked_host(host)
        || (host, 0)
            .to_socket_addrs()
            .is_ok_and(|mut found| found.any(|found| is_blocked_ip(found.ip())));
    if is_private {
        return Err(NetError::refused(
            "failed",
            "blocked private or loopback host",
        ));
    }
    Ok(())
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

        let address =
            Url::parse(&request.url).map_err(|e| NetError::InvalidParams(e.to_string()))?;
        let proxy = (self.proxy_for)(&address);
        let agent = if proxy.is_some() {
            refuse_private_site(&address)?;
            &self.proxied
        } else {
            &self.direct
        };
        let http_req = agent
            .configure_request(http_req)
            .timeout_global(Some(Duration::from_millis(request.timeout_ms)))
            .build();
        let response = send_through(agent, proxy.as_ref(), http_req).map_err(|err| match err {
            ureq::Error::Timeout(_) => NetError::refused("timeout", "the request timed out"),
            ureq::Error::HostNotFound => NetError::refused("failed", "the host was not found"),
            other => NetError::refused("failed", other.to_string()),
        })?;

        let status = response.status().as_u16();
        let mut headers = BTreeMap::new();
        for (name, value) in response.headers() {
            if let Ok(s) = value.to_str() {
                let name = name.as_str().to_ascii_lowercase();
                let joint = if name == "set-cookie" { "\n" } else { ", " };
                headers
                    .entry(name)
                    .and_modify(|kept: &mut String| {
                        kept.push_str(joint);
                        kept.push_str(s);
                    })
                    .or_insert_with(|| s.to_owned());
            }
        }
        let limit = request.max_response_bytes;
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

    fn forget_token(&self, plugin_id: &str, token: &Arc<AtomicBool>) {
        let mut map = self.cancellations.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(tokens) = map.get_mut(plugin_id) {
            tokens.retain(|known| !Arc::ptr_eq(known, token));
        }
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
                    .iter()
                    .find(|(k, _)| k.eq_ignore_ascii_case("location"))
                    .map(|(_, v)| v.as_str())
            {
                let next_url = resolve_redirect_url(&request.url, location)?;
                validate_target_url(&next_url, allowed_hosts)?;
                let (_, current_host) = parse_http_url(&request.url)?;
                let (_, next_host) = parse_http_url(&next_url)?;
                if !current_host.eq_ignore_ascii_case(&next_host) {
                    request.headers.retain(|k, _| {
                        !k.eq_ignore_ascii_case("authorization")
                            && !k.eq_ignore_ascii_case("proxy-authorization")
                            && !k.eq_ignore_ascii_case("cookie")
                    });
                }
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
        let resp = self.fetch_with_token(allowed_hosts, req, Some(&token));
        self.forget_token(plugin_id, &token);
        let resp = resp?;
        let body_str = match encoding {
            BodyEncoding::Text => String::from_utf8(resp.body).map_err(|_| {
                NetError::refused(
                    "not_text",
                    "the response is not UTF-8 text; fetch it with encoding base64",
                )
            })?,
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
            "encoding": match encoding {
                BodyEncoding::Text => "utf8",
                BodyEncoding::Base64 => "base64",
            },
            "body": body_str,
        }))
    }
}

pub(crate) fn resolve_redirect_url(base: &str, location: &str) -> Result<String, NetError> {
    Url::parse(base)
        .and_then(|base| base.join(location))
        .map(String::from)
        .map_err(|_| bad_param("not a URL"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    struct RecordingTransport {
        seen: Mutex<Vec<HttpRequest>>,
        responses: Mutex<Vec<HttpResponse>>,
    }

    impl HttpTransport for RecordingTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, NetError> {
            self.seen.lock().unwrap().push(request.clone());
            Ok(self.responses.lock().unwrap().remove(0))
        }
    }

    #[test]
    fn a_proxied_request_goes_by_name_and_never_to_a_private_site() {
        static PROXY: std::sync::OnceLock<SystemProxy> = std::sync::OnceLock::new();
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap().to_string();
        PROXY.set(SystemProxy::parse(&address).unwrap()).unwrap();
        let transport = UreqTransport::with_proxies(|_| PROXY.get().cloned());
        let request = |url: &str| HttpRequest {
            url: url.to_owned(),
            method: "GET".to_owned(),
            headers: BTreeMap::new(),
            body: Vec::new(),
            encoding: BodyEncoding::Text,
            max_response_bytes: 1024,
            timeout_ms: TIMEOUT_MS,
        };

        listener.set_nonblocking(true).unwrap();
        for private in ["https://10.0.0.1/", "https://[::1]/", "https://box.local/"] {
            let refused = transport.send(&request(private)).unwrap_err();
            assert!(matches!(refused, NetError::Refused { .. }), "{private}");
            assert!(listener.accept().is_err(), "{private}");
        }

        listener.set_nonblocking(false).unwrap();
        let asked = std::thread::spawn(move || {
            let (stream, _) = listener.accept().unwrap();
            let mut first = String::new();
            std::io::BufRead::read_line(&mut std::io::BufReader::new(stream), &mut first).unwrap();
            first
        });
        assert!(
            transport
                .send(&request("https://plugin.example.invalid/"))
                .is_err()
        );
        let asked = asked.join().unwrap();
        assert!(
            asked.starts_with("CONNECT plugin.example.invalid:443 "),
            "{asked}"
        );
    }

    #[test]
    fn a_plugin_cant_reach_or_forge_more_than_its_manifest_allows() {
        let relay = PluginHttpRelay::new(Arc::new(RecordingTransport {
            seen: Mutex::default(),
            responses: Mutex::default(),
        }));
        let hosts = ["a.example".to_owned()];
        let url = "https://a.example/";
        for (request, code) in [
            (json!({ "url": "http://a.example/" }), "refused not_https"),
            (json!({ "url": "https://a.example:8443/" }), "refused port"),
            (json!({ "url": "https://b.example/" }), "not_granted"),
            (json!({ "url": "https://u:p@a.example/" }), "invalid_params"),
            (
                json!({ "url": url, "headers": { "Host": "b.example" } }),
                "invalid_params",
            ),
            (
                json!({ "url": url, "headers": { "Proxy-Authorization": "x" } }),
                "invalid_params",
            ),
            (
                json!({ "url": url, "headers": { "a": "x\r\nHost: b.example" } }),
                "invalid_params",
            ),
            (json!({ "url": url, "body": "x" }), "invalid_params"),
            (json!({ "url": url, "proxy": "x" }), "invalid_params"),
        ] {
            let error = relay.fetch_api("p", &hosts, &request).unwrap_err();
            assert_eq!(error.code_label(), code, "{request}");
        }
    }

    #[test]
    fn a_redirect_resolves_against_the_page_that_sent_it() {
        let base = "https://a.example/api/v1/item?q=1";
        for (location, expected) in [
            ("item2", "https://a.example/api/v1/item2"),
            ("../v2/item", "https://a.example/api/v2/item"),
            ("?q=2", "https://a.example/api/v1/item?q=2"),
            (
                "/login?next=https://a.example/x",
                "https://a.example/login?next=https://a.example/x",
            ),
            ("//cdn.example/x", "https://cdn.example/x"),
            ("http://b.example/x?sig=%2B", "http://b.example/x?sig=%2B"),
        ] {
            assert_eq!(resolve_redirect_url(base, location).unwrap(), expected);
        }
    }

    #[test]
    fn blocked_ip_covers_reserved_ipv4_and_nat64_embedded_ipv4() {
        for addr in [
            "0.0.0.0",
            "0.1.2.3",
            "100.64.0.1",
            "198.18.0.1",
            "198.19.255.254",
            "240.0.0.1",
            "64:ff9b::127.0.0.1",
            "64:ff9b::10.0.0.1",
            "64:ff9b::169.254.169.254",
            "64:ff9b::0.1.2.3",
        ] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(is_blocked_ip(ip), "{addr} must be blocked");
        }
        for addr in ["8.8.8.8", "1.1.1.1", "64:ff9b::8.8.8.8"] {
            let ip: IpAddr = addr.parse().unwrap();
            assert!(!is_blocked_ip(ip), "{addr} should be public");
        }
    }

    #[test]
    fn cross_host_redirect_strips_sensitive_headers_but_same_host_keeps_them() {
        let transport = Arc::new(RecordingTransport {
            seen: Mutex::new(Vec::new()),
            responses: Mutex::new(vec![
                HttpResponse {
                    status: 302,
                    url: "https://a.example/start".to_owned(),
                    headers: BTreeMap::from([(
                        "Location".to_owned(),
                        "https://a.example/same".to_owned(),
                    )]),
                    body: Vec::new(),
                },
                HttpResponse {
                    status: 302,
                    url: "https://a.example/same".to_owned(),
                    headers: BTreeMap::from([(
                        "location".to_owned(),
                        "https://b.example/other".to_owned(),
                    )]),
                    body: Vec::new(),
                },
                HttpResponse {
                    status: 200,
                    url: "https://b.example/other".to_owned(),
                    headers: BTreeMap::new(),
                    body: b"ok".to_vec(),
                },
            ]),
        });
        let relay = PluginHttpRelay::new(transport.clone());
        let allowed = vec!["a.example".to_owned(), "b.example".to_owned()];
        let mut req = HttpRequest {
            url: "https://a.example/start".to_owned(),
            method: "GET".to_owned(),
            headers: BTreeMap::new(),
            body: Vec::new(),
            encoding: BodyEncoding::Text,
            max_response_bytes: MAX_BODY_BYTES,
            timeout_ms: TIMEOUT_MS,
        };
        req.headers
            .insert("Authorization".to_owned(), "Bearer secret".to_owned());
        req.headers
            .insert("proxy-authorization".to_owned(), "Basic x".to_owned());
        req.headers.insert("Cookie".to_owned(), "sid=1".to_owned());
        req.headers
            .insert("Accept".to_owned(), "application/json".to_owned());

        let resp = relay.fetch(&allowed, req).expect("redirect chain succeeds");
        assert_eq!(resp.status, 200);

        let seen = transport.seen.lock().unwrap();
        assert_eq!(seen.len(), 3);
        assert!(seen[1].headers.contains_key("Authorization"));
        assert!(seen[1].headers.contains_key("Cookie"));
        assert!(!seen[2].headers.contains_key("Authorization"));
        assert!(!seen[2].headers.contains_key("proxy-authorization"));
        assert!(!seen[2].headers.contains_key("Cookie"));
        assert_eq!(
            seen[2].headers.get("Accept").map(String::as_str),
            Some("application/json")
        );
    }
}
