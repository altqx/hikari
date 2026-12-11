use crate::providers::{
    AiError, ConfigStore, ErrorKind, KeyStore, Providers, SearchKeys, SearchService, error_kind_id,
    search_service_from_id,
};
use crate::sidecar_host::{AiSidecarHost, SidecarRequest, rpc};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread;
use std::time::Duration;
use url::Url;

pub const HTTP_REQUEST: &str = "_hikari/http.request";
pub const HTTP_RESPONSE: &str = "_hikari/http.response";
pub const HTTP_DATA: &str = "_hikari/http.data";
pub const KEY_PLACEHOLDER: &str = "hikari-key";
pub const NPM_REGISTRY: &str = "https://registry.npmjs.org";

const CHUNK_BYTES: usize = 1 << 20;
const KEY_MASK: &[u8] = b"[key]";
const ALLOWED_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];
const DROPPED_REQUEST_HEADERS: &[&str] = &[
    "host",
    "content-length",
    "connection",
    "transfer-encoding",
    "accept-encoding",
    "keep-alive",
    "upgrade",
    "te",
    "trailer",
    "proxy-authorization",
    "proxy-connection",
    "cookie",
];
const DROPPED_RESPONSE_HEADERS: &[&str] = &[
    "content-encoding",
    "content-length",
    "transfer-encoding",
    "connection",
    "keep-alive",
    "set-cookie",
];

pub type BodyGuard = Arc<dyn Fn(&[u8]) -> Option<String> + Send + Sync>;
pub type BodyObserver = Box<dyn FnMut(&[u8]) + Send>;
pub type BodyObserverFactory = Arc<dyn Fn() -> BodyObserver + Send + Sync>;
pub type RelayNotify = Arc<dyn Fn(&str, Value) + Send + Sync>;
pub type RelayRespond = Box<dyn FnOnce(Value) + Send>;
pub type RelayFail = Box<dyn FnOnce(i32, String, Value) + Send>;
pub type ResolveFn = Arc<dyn Fn(&str) -> Vec<IpAddr> + Send + Sync>;
pub type LocalAddressesFn = Arc<dyn Fn() -> Vec<IpAddr> + Send + Sync>;

#[derive(Clone)]
pub struct RelayTarget {
    pub base: Url,
    pub key: String,
    pub read_only: bool,
    pub exact_url: bool,
    pub headers: Vec<(String, String)>,
    pub guard_body: Option<BodyGuard>,
    pub observer: Option<BodyObserverFactory>,
}

impl RelayTarget {
    pub fn new(base: Url, key: impl Into<String>) -> Self {
        Self {
            base,
            key: key.into(),
            read_only: false,
            exact_url: false,
            headers: Vec::new(),
            guard_body: None,
            observer: None,
        }
    }
}

pub type RelayTargetResult = Result<RelayTarget, AiError>;
pub type RelayTargets = Arc<dyn Fn(&Value) -> RelayTargetResult + Send + Sync>;

#[derive(Debug, Clone, Default)]
pub struct SearchAccess {
    pub typed_key: Option<String>,
}

pub fn search_service_base(service: SearchService) -> Url {
    let raw = match service {
        SearchService::Brave => "https://api.search.brave.com",
        SearchService::Tavily => "https://api.tavily.com",
        SearchService::Exa => "https://api.exa.ai",
        SearchService::Firecrawl => "https://api.firecrawl.dev",
    };
    Url::parse(raw).expect("valid search service URL")
}

pub fn provider_targets<C, K>(providers: Arc<Mutex<Providers<C, K>>>) -> RelayTargets
where
    C: ConfigStore + Send + 'static,
    K: KeyStore + Send + 'static,
{
    Arc::new(move |target: &Value| {
        let kind = target.get("kind").and_then(Value::as_str);
        let id = target.get("id").and_then(Value::as_str);
        if kind != Some("provider") {
            return Err(AiError::with_detail(ErrorKind::Rejected, "unknown target"));
        }
        let Some(id) = id else {
            return Err(AiError::with_detail(ErrorKind::Rejected, "unknown target"));
        };
        let mut guard = providers.lock().expect("providers mutex");
        let Some(provider) = guard.config().provider(id).cloned() else {
            return Err(AiError::new(ErrorKind::NoProvider));
        };
        let Some(key) = guard.read_key(&provider.id) else {
            return Err(AiError::new(ErrorKind::Key));
        };
        let base = Url::parse(&provider.base_url)
            .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "invalid endpoint"))?;
        Ok(RelayTarget::new(base, key))
    })
}

pub fn with_search_targets<K>(
    next: RelayTargets,
    keys: Arc<Mutex<SearchKeys<K>>>,
    access: Arc<dyn Fn(SearchService) -> Option<SearchAccess> + Send + Sync>,
) -> RelayTargets
where
    K: KeyStore + Send + 'static,
{
    Arc::new(move |target: &Value| {
        if target.get("kind").and_then(Value::as_str) != Some("search") {
            return next(target);
        }
        let service = target
            .get("id")
            .and_then(Value::as_str)
            .and_then(search_service_from_id);
        let Some(service) = service else {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                "search service not chosen",
            ));
        };
        let Some(allowed) = access(service) else {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                "search service not chosen",
            ));
        };
        let base = search_service_base(service);
        if let Some(typed) = allowed.typed_key {
            return Ok(RelayTarget::new(base, typed));
        }
        let mut guard = keys.lock().expect("search keys mutex");
        let Some(key) = guard.read(service) else {
            return Err(AiError::new(ErrorKind::Key));
        };
        Ok(RelayTarget::new(base, key))
    })
}

pub fn with_registry_targets(next: RelayTargets, registry: Url) -> RelayTargets {
    Arc::new(move |target: &Value| {
        if target.get("kind").and_then(Value::as_str) != Some("npm") {
            return next(target);
        }
        let mut t = RelayTarget::new(registry.clone(), String::new());
        t.read_only = true;
        Ok(t)
    })
}

fn unmap_ip(addr: IpAddr) -> IpAddr {
    match addr {
        IpAddr::V6(v6) => v6
            .to_ipv4_mapped()
            .map(IpAddr::V4)
            .unwrap_or(IpAddr::V6(v6)),
        v4 => v4,
    }
}

fn is_tailnet_v4(v4: Ipv4Addr) -> bool {
    let octets = v4.octets();
    octets[0] == 100 && (octets[1] & 0xC0) == 64
}

fn is_tailnet_v6(v6: Ipv6Addr) -> bool {
    let segs = v6.segments();
    segs[0] == 0xfd7a && segs[1] == 0x115c && segs[2] == 0xa1e0
}

/// Loopback, or a tailnet address while this machine has an address in the same tailnet range.
pub fn key_safe_over_plain_http(address: IpAddr, local: &[IpAddr]) -> bool {
    let addr = unmap_ip(address);
    if addr.is_loopback() {
        return true;
    }
    match addr {
        IpAddr::V4(v4) if is_tailnet_v4(v4) => local
            .iter()
            .map(|&a| unmap_ip(a))
            .any(|a| matches!(a, IpAddr::V4(lv4) if is_tailnet_v4(lv4))),
        IpAddr::V6(v6) if is_tailnet_v6(v6) => local
            .iter()
            .map(|&a| unmap_ip(a))
            .any(|a| matches!(a, IpAddr::V6(lv6) if is_tailnet_v6(lv6))),
        _ => false,
    }
}

fn has_dot_segments(raw_path: &str) -> bool {
    let decoded = percent_decode_path(raw_path);
    decoded.contains("/../")
        || decoded.ends_with("/..")
        || decoded.contains("/./")
        || decoded.ends_with("/.")
}

fn percent_decode_path(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let (Some(hi), Some(lo)) = (hex_val(bytes[i + 1]), hex_val(bytes[i + 2]))
        {
            out.push((hi << 4) | lo);
            i += 3;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn hex_val(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn raw_path_part(raw_url: &str) -> &str {
    let Some(scheme_end) = raw_url.find("://") else {
        return "";
    };
    let after_scheme = &raw_url[scheme_end + 3..];
    let Some(slash) = after_scheme.find('/') else {
        return "/";
    };
    let path_and_more = &after_scheme[slash..];
    let end = path_and_more
        .find(['?', '#'])
        .unwrap_or(path_and_more.len());
    &path_and_more[..end]
}

/// True when `raw_url` is on the same origin as `base` and stays at or under `base`'s path.
pub fn within_base(raw_url: &str, base: &Url) -> bool {
    if !matches!(base.scheme(), "http" | "https") || base.host_str().is_none() {
        return false;
    }
    if has_dot_segments(raw_path_part(raw_url)) {
        return false;
    }
    let Ok(url) = Url::parse(raw_url) else {
        return false;
    };
    within_base_url(&url, base)
}

fn within_base_url(url: &Url, base: &Url) -> bool {
    if !url.username().is_empty() || url.password().is_some() {
        return false;
    }
    if url.scheme() != base.scheme() {
        return false;
    }
    let (Some(uh), Some(bh)) = (url.host_str(), base.host_str()) else {
        return false;
    };
    if !uh.eq_ignore_ascii_case(bh) {
        return false;
    }
    if url.port_or_known_default() != base.port_or_known_default() {
        return false;
    }
    if has_dot_segments(url.path()) {
        return false;
    }
    let prefix = base.path().trim_end_matches('/');
    let encoded = url.path();
    prefix.is_empty()
        || encoded == prefix
        || (encoded.starts_with(prefix) && encoded.as_bytes().get(prefix.len()) == Some(&b'/'))
}

fn valid_header_name(name: &str) -> bool {
    const SEPARATORS: &[u8] = b"()<>@,;:\\\"/[]?={} \t";
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b > 0x20 && b < 0x7f && !SEPARATORS.contains(&b))
}

fn valid_header_value(value: &str) -> bool {
    !value.bytes().any(|b| matches!(b, b'\r' | b'\n' | 0))
}

fn replace_bytes(haystack: &[u8], needle: &[u8], replacement: &[u8]) -> Vec<u8> {
    if needle.is_empty() {
        return haystack.to_vec();
    }
    let mut out = Vec::with_capacity(haystack.len());
    let mut i = 0;
    while i < haystack.len() {
        if haystack[i..].starts_with(needle) {
            out.extend_from_slice(replacement);
            i += needle.len();
        } else {
            out.push(haystack[i]);
            i += 1;
        }
    }
    out
}

/// Masks every occurrence of `key` across streaming byte chunks.
pub struct Redactor {
    key: Vec<u8>,
    pending: Vec<u8>,
}

impl Redactor {
    pub fn new(key: impl Into<Vec<u8>>) -> Self {
        Self {
            key: key.into(),
            pending: Vec::new(),
        }
    }

    pub fn push(&mut self, chunk: &[u8]) -> Vec<u8> {
        if self.key.is_empty() {
            return chunk.to_vec();
        }
        let mut all = Vec::with_capacity(self.pending.len() + chunk.len());
        all.extend_from_slice(&self.pending);
        all.extend_from_slice(chunk);
        self.pending.clear();

        let mut replaced = replace_bytes(&all, &self.key, KEY_MASK);
        let max_hold = (self.key.len() - 1).min(replaced.len());
        let mut hold = 0;
        for n in (1..=max_hold).rev() {
            if replaced.ends_with(&self.key[..n]) {
                hold = n;
                break;
            }
        }
        if hold > 0 {
            let split = replaced.len() - hold;
            self.pending.extend_from_slice(&replaced[split..]);
            replaced.truncate(split);
        }
        replaced
    }

    pub fn flush(&mut self) -> Vec<u8> {
        std::mem::take(&mut self.pending)
    }
}

pub struct RelayExchange {
    pub notify: RelayNotify,
    pub respond: RelayRespond,
    pub fail: RelayFail,
}

struct ExchangeCallbacks {
    respond: Option<RelayRespond>,
    fail: Option<RelayFail>,
    answered: bool,
    stream: Option<TcpStream>,
}

#[derive(Clone)]
pub struct RelayNetwork {
    pub resolve: ResolveFn,
    pub local_addresses: LocalAddressesFn,
}

impl RelayNetwork {
    pub fn system() -> Self {
        Self {
            resolve: Arc::new(|host: &str| {
                (host, 0)
                    .to_socket_addrs()
                    .map(|iter| iter.map(|sa| sa.ip()).collect())
                    .unwrap_or_default()
            }),
            local_addresses: Arc::new(|| {
                vec![
                    IpAddr::V4(Ipv4Addr::LOCALHOST),
                    IpAddr::V6(Ipv6Addr::LOCALHOST),
                ]
            }),
        }
    }
}

fn error_data(error: &AiError) -> Value {
    json!({
        "kind": error_kind_id(error.kind),
        "httpStatus": error.http_status,
        "detail": error.detail,
    })
}

fn tls_client_config() -> Arc<ClientConfig> {
    static CONFIG: OnceLock<Arc<ClientConfig>> = OnceLock::new();
    Arc::clone(CONFIG.get_or_init(|| {
        let mut roots = RootCertStore::empty();
        for cert in rustls_native_certs::load_native_certs().certs {
            let _ = roots.add(cert);
        }
        // ring is the locked rustls crypto provider in Cargo.lock.
        #[allow(deprecated)]
        let provider = rustls::crypto::ring::default_provider();
        let cfg = ClientConfig::builder_with_provider(Arc::new(provider))
            .with_safe_default_protocol_versions()
            .expect("default TLS protocol versions")
            .with_root_certificates(roots)
            .with_no_client_auth();
        Arc::new(cfg)
    }))
}

pub struct HttpRelay {
    targets: RelayTargets,
    network: RelayNetwork,
    connect_timeout: Duration,
}

impl HttpRelay {
    pub fn new(targets: RelayTargets, network: RelayNetwork) -> Self {
        Self {
            targets,
            network,
            connect_timeout: Duration::from_secs(15),
        }
    }

    pub fn with_system_network(targets: RelayTargets) -> Self {
        Self::new(targets, RelayNetwork::system())
    }

    pub fn attach(self: &Arc<Self>, host: &AiSidecarHost) {
        let weak = Arc::downgrade(self);
        host.handle(
            HTTP_REQUEST,
            Arc::new(move |params: Value, req: Arc<SidecarRequest>| {
                let Some(relay) = weak.upgrade() else {
                    req.fail(rpc::BUSY, "the network relay is gone", Value::Null);
                    return;
                };
                let req_notify = Arc::clone(&req);
                let req_ok = Arc::clone(&req);
                let req_err = Arc::clone(&req);
                let cancel = relay.request(
                    params,
                    RelayExchange {
                        notify: Arc::new(move |m, p| req_notify.notify(m, p)),
                        respond: Box::new(move |res| req_ok.respond(res)),
                        fail: Box::new(move |code, msg, data| req_err.fail(code, msg, data)),
                    },
                );
                req.on_cancel(cancel);
            }),
        );
    }

    /// Executes one `_hikari/http.request` asynchronously; returns a cancellation closure.
    pub fn request(&self, params: Value, exchange: RelayExchange) -> Box<dyn FnOnce() + Send> {
        let invalid = |why: &str, ex: RelayExchange| -> Box<dyn FnOnce() + Send> {
            (ex.fail)(
                rpc::INVALID_PARAMS,
                format!("{HTTP_REQUEST} {why}"),
                Value::Null,
            );
            Box::new(|| {})
        };

        let Some(stream_id) = params.get("stream").cloned() else {
            return invalid("needs stream, target, method and url", exchange);
        };
        let Some(target) = params.get("target").filter(|v| v.is_object()).cloned() else {
            return invalid("needs stream, target, method and url", exchange);
        };
        let Some(method) = params
            .get("method")
            .and_then(Value::as_str)
            .map(str::to_owned)
        else {
            return invalid("needs stream, target, method and url", exchange);
        };
        let Some(raw_url) = params.get("url").and_then(Value::as_str).map(str::to_owned) else {
            return invalid("needs stream, target, method and url", exchange);
        };
        if !ALLOWED_METHODS.contains(&method.as_str()) {
            return invalid("has an unsupported method", exchange);
        }

        let mut req_headers = Vec::new();
        if let Some(headers_val) = params.get("headers") {
            let Some(arr) = headers_val.as_array() else {
                return invalid("headers must be [name, value] pairs", exchange);
            };
            for pair in arr {
                let Some(items) = pair.as_array() else {
                    return invalid("headers must be [name, value] pairs", exchange);
                };
                if items.len() != 2 {
                    return invalid("headers must be [name, value] pairs", exchange);
                }
                let (Some(name_raw), Some(val_raw)) = (items[0].as_str(), items[1].as_str()) else {
                    return invalid("headers must be [name, value] pairs", exchange);
                };
                let name = name_raw.to_ascii_lowercase();
                if !valid_header_name(&name) || !valid_header_value(val_raw) {
                    return invalid("has an invalid header", exchange);
                }
                if !DROPPED_REQUEST_HEADERS.contains(&name.as_str()) {
                    req_headers.push((name, val_raw.to_owned()));
                }
            }
        }

        let mut req_body = Vec::new();
        if let Some(body_val) = params.get("body")
            && !body_val.is_null()
        {
            let Some(b64) = body_val.as_str() else {
                return invalid("body must be base64", exchange);
            };
            let Some(decoded) = hikari_base64::decode(b64.as_bytes()) else {
                return invalid("body must be base64", exchange);
            };
            req_body = decoded;
        }

        let notify = exchange.notify;
        let state = Arc::new(Mutex::new(ExchangeCallbacks {
            respond: Some(exchange.respond),
            fail: Some(exchange.fail),
            answered: false,
            stream: None,
        }));
        let cancelled = Arc::new(AtomicBool::new(false));

        let targets = Arc::clone(&self.targets);
        let network = self.network.clone();
        let connect_timeout = self.connect_timeout;
        let state_worker = Arc::clone(&state);
        let cancelled_worker = Arc::clone(&cancelled);

        thread::spawn(move || {
            let fail_provider = |err: AiError| {
                let msg = if err.detail.is_empty() {
                    error_kind_id(err.kind).to_owned()
                } else {
                    err.detail.clone()
                };
                let data = error_data(&err);
                answer_fail(&state_worker, rpc::PROVIDER_FAILED, msg, data);
            };

            if cancelled_worker.load(Ordering::SeqCst) {
                return;
            }
            let destination = match targets(&target) {
                Ok(d) => d,
                Err(err) => {
                    fail_provider(err);
                    return;
                }
            };
            if cancelled_worker.load(Ordering::SeqCst) {
                return;
            }

            let url = if destination.exact_url {
                destination.base.clone()
            } else {
                let Ok(parsed) = Url::parse(&raw_url) else {
                    fail_provider(AiError::with_detail(
                        ErrorKind::Rejected,
                        "invalid endpoint",
                    ));
                    return;
                };
                parsed
            };

            let is_web = matches!(url.scheme(), "http" | "https");
            if !is_web || !within_base_url(&url, &destination.base) {
                fail_provider(AiError::with_detail(
                    ErrorKind::Rejected,
                    "invalid endpoint",
                ));
                return;
            }
            if destination.read_only && method != "GET" && method != "HEAD" {
                fail_provider(AiError::with_detail(
                    ErrorKind::Rejected,
                    "read-only target",
                ));
                return;
            }
            if let Some(guard) = &destination.guard_body
                && !req_body.is_empty()
                && let Some(reason) = guard(&req_body)
            {
                fail_provider(AiError::with_detail(ErrorKind::Rejected, reason));
                return;
            }

            let host_str = match url.host_str() {
                Some(h) => h.to_owned(),
                None => {
                    fail_provider(AiError::with_detail(
                        ErrorKind::Rejected,
                        "invalid endpoint",
                    ));
                    return;
                }
            };
            let port = url.port_or_known_default().unwrap_or(80);
            let is_https = url.scheme() == "https";

            let connect_ip: IpAddr =
                if let Ok(literal) = host_str.trim_matches(['[', ']']).parse::<IpAddr>() {
                    if !destination.key.is_empty()
                        && !is_https
                        && !key_safe_over_plain_http(literal, &(network.local_addresses)())
                    {
                        fail_provider(AiError::new(ErrorKind::InsecureKey));
                        return;
                    }
                    literal
                } else {
                    let resolved = (network.resolve)(&host_str);
                    if resolved.is_empty() {
                        fail_provider(AiError::with_detail(ErrorKind::Network, "host not found"));
                        return;
                    }
                    if !destination.key.is_empty()
                        && !is_https
                        && !host_str.eq_ignore_ascii_case("localhost")
                    {
                        let local = (network.local_addresses)();
                        let Some(&safe) = resolved
                            .iter()
                            .find(|&&a| key_safe_over_plain_http(a, &local))
                        else {
                            fail_provider(AiError::new(ErrorKind::InsecureKey));
                            return;
                        };
                        unmap_ip(safe)
                    } else {
                        unmap_ip(resolved[0])
                    }
                };

            if cancelled_worker.load(Ordering::SeqCst) {
                return;
            }

            let host_header = match url.port() {
                Some(p) => format!("{host_str}:{p}"),
                None => host_str.clone(),
            };

            let mut final_headers = req_headers;
            final_headers.extend(destination.headers.clone());

            let mask_text = |text: &str| -> String {
                if destination.key.is_empty() {
                    text.to_owned()
                } else {
                    text.replace(&destination.key, "[key]")
                }
            };

            let sock_addr = SocketAddr::new(connect_ip, port);
            let tcp = match TcpStream::connect_timeout(&sock_addr, connect_timeout) {
                Ok(s) => s,
                Err(err) => {
                    if cancelled_worker.load(Ordering::SeqCst) {
                        return;
                    }
                    let kind = if err.kind() == std::io::ErrorKind::TimedOut {
                        ErrorKind::Timeout
                    } else {
                        ErrorKind::Network
                    };
                    fail_provider(AiError::with_detail(kind, mask_text(&err.to_string())));
                    return;
                }
            };
            let _ = tcp.set_nodelay(true);
            if let Ok(cloned) = tcp.try_clone() {
                let mut guard = state_worker.lock().expect("exchange mutex");
                if guard.answered {
                    let _ = cloned.shutdown(Shutdown::Both);
                    return;
                }
                guard.stream = Some(cloned);
            }

            let path_and_query = match url.query() {
                Some(q) => format!("{}?{q}", url.path()),
                None => url.path().to_owned(),
            };
            let mut wire = Vec::with_capacity(512 + req_body.len());
            let _ = write!(wire, "{method} {path_and_query} HTTP/1.1\r\n");
            let _ = write!(wire, "host: {host_header}\r\n");
            let _ = write!(wire, "connection: close\r\n");
            for (name, mut value) in final_headers {
                if value.contains(KEY_PLACEHOLDER) {
                    if destination.key.is_empty() {
                        continue;
                    }
                    value = value.replace(KEY_PLACEHOLDER, &destination.key);
                }
                let _ = write!(wire, "{name}: {value}\r\n");
            }
            if !req_body.is_empty() || matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
                let _ = write!(wire, "content-length: {}\r\n", req_body.len());
            }
            wire.extend_from_slice(b"\r\n");
            wire.extend_from_slice(&req_body);

            let mut observer = destination.observer.as_ref().map(|f| f());
            let mut redactor = Redactor::new(destination.key.as_bytes().to_vec());

            let run_result = if is_https {
                match ServerName::try_from(host_str.clone()) {
                    Ok(server_name) => {
                        match ClientConnection::new(tls_client_config(), server_name) {
                            Ok(conn) => {
                                let mut tls = StreamOwned::new(conn, tcp);
                                drive_http_exchange(
                                    &mut tls,
                                    &wire,
                                    &method,
                                    &stream_id,
                                    &destination.key,
                                    &notify,
                                    &mut observer,
                                    &mut redactor,
                                    &cancelled_worker,
                                )
                            }
                            Err(err) => Err(AiError::with_detail(
                                ErrorKind::Network,
                                mask_text(&err.to_string()),
                            )),
                        }
                    }
                    Err(err) => Err(AiError::with_detail(
                        ErrorKind::Network,
                        mask_text(&err.to_string()),
                    )),
                }
            } else {
                let mut stream = tcp;
                drive_http_exchange(
                    &mut stream,
                    &wire,
                    &method,
                    &stream_id,
                    &destination.key,
                    &notify,
                    &mut observer,
                    &mut redactor,
                    &cancelled_worker,
                )
            };

            if cancelled_worker.load(Ordering::SeqCst) {
                return;
            }
            match run_result {
                Ok(()) => answer_ok(&state_worker, json!({})),
                Err(err) => fail_provider(err),
            }
        });

        Box::new(move || {
            cancelled.store(true, Ordering::SeqCst);
            let stream_to_close = {
                let mut guard = state.lock().expect("exchange mutex");
                guard.stream.take()
            };
            if let Some(s) = stream_to_close {
                let _ = s.shutdown(Shutdown::Both);
            }
            answer_fail(
                &state,
                rpc::REQUEST_CANCELLED,
                "cancelled".to_owned(),
                Value::Null,
            );
        })
    }
}

fn answer_ok(state: &Arc<Mutex<ExchangeCallbacks>>, result: Value) {
    let cb = {
        let mut guard = state.lock().expect("exchange mutex");
        if guard.answered {
            return;
        }
        guard.answered = true;
        guard.stream = None;
        guard.fail = None;
        guard.respond.take()
    };
    if let Some(f) = cb {
        f(result);
    }
}

fn answer_fail(state: &Arc<Mutex<ExchangeCallbacks>>, code: i32, message: String, data: Value) {
    let cb = {
        let mut guard = state.lock().expect("exchange mutex");
        if guard.answered {
            return;
        }
        guard.answered = true;
        guard.stream = None;
        guard.respond = None;
        guard.fail.take()
    };
    if let Some(f) = cb {
        f(code, message, data);
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_http_exchange<S: Read + Write>(
    stream: &mut S,
    request_wire: &[u8],
    method: &str,
    stream_id: &Value,
    key: &str,
    notify: &RelayNotify,
    observer: &mut Option<BodyObserver>,
    redactor: &mut Redactor,
    cancelled: &Arc<AtomicBool>,
) -> Result<(), AiError> {
    let mask = |s: &str| {
        if key.is_empty() {
            s.to_owned()
        } else {
            s.replace(key, "[key]")
        }
    };
    stream
        .write_all(request_wire)
        .and_then(|_| stream.flush())
        .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;

    let mut head_buf = Vec::with_capacity(4096);
    let mut tmp = [0u8; 4096];
    let header_end;
    loop {
        if cancelled.load(Ordering::SeqCst) {
            return Err(AiError::new(ErrorKind::Cancelled));
        }
        let n = stream
            .read(&mut tmp)
            .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
        if n == 0 {
            return Err(AiError::with_detail(
                ErrorKind::Network,
                "connection closed before response headers",
            ));
        }
        head_buf.extend_from_slice(&tmp[..n]);
        if let Some(pos) = find_header_end(&head_buf) {
            header_end = pos;
            break;
        }
        if head_buf.len() > 256 * 1024 {
            return Err(AiError::with_detail(
                ErrorKind::Malformed,
                "response headers too large",
            ));
        }
    }

    let mut parsed_headers = [httparse::EMPTY_HEADER; 128];
    let mut resp = httparse::Response::new(&mut parsed_headers);
    let status_code;
    let mut resp_headers = Vec::new();
    let mut is_chunked = false;
    let mut content_length: Option<usize> = None;

    match resp.parse(&head_buf[..header_end]) {
        Ok(httparse::Status::Complete(_)) => {
            status_code = i32::from(resp.code.unwrap_or(0));
            for h in resp.headers.iter() {
                let lower = h.name.to_ascii_lowercase();
                let val_str = String::from_utf8_lossy(h.value).into_owned();
                if lower == "transfer-encoding" && val_str.to_ascii_lowercase().contains("chunked")
                {
                    is_chunked = true;
                }
                if lower == "content-length"
                    && let Ok(len) = val_str.trim().parse::<usize>()
                {
                    content_length = Some(len);
                }
                if !DROPPED_RESPONSE_HEADERS.contains(&lower.as_str()) {
                    resp_headers.push(json!([lower, mask(&val_str)]));
                }
            }
        }
        _ => {
            return Err(AiError::with_detail(
                ErrorKind::Malformed,
                "invalid HTTP response",
            ));
        }
    }

    notify(
        HTTP_RESPONSE,
        json!({
            "stream": stream_id,
            "status": status_code,
            "headers": resp_headers,
        }),
    );

    let emit_raw = |bytes: &[u8], observer: &mut Option<BodyObserver>, redactor: &mut Redactor| {
        if bytes.is_empty() {
            return;
        }
        if let Some(obs) = observer.as_mut() {
            obs(bytes);
        }
        let redacted = redactor.push(bytes);
        emit_data_chunks(notify, stream_id, &redacted);
    };

    if method == "HEAD" || matches!(status_code, 204 | 304) || (100..200).contains(&status_code) {
        let tail = redactor.flush();
        emit_data_chunks(notify, stream_id, &tail);
        return Ok(());
    }

    let mut leftover = head_buf[header_end..].to_vec();
    if is_chunked {
        stream_chunked_body(
            stream,
            &mut leftover,
            observer,
            redactor,
            cancelled,
            &emit_raw,
        )?;
    } else if let Some(mut remaining) = content_length {
        if !leftover.is_empty() {
            let take = leftover.len().min(remaining);
            emit_raw(&leftover[..take], observer, redactor);
            remaining -= take;
        }
        while remaining > 0 {
            if cancelled.load(Ordering::SeqCst) {
                return Err(AiError::new(ErrorKind::Cancelled));
            }
            let to_read = tmp.len().min(remaining);
            match stream.read(&mut tmp[..to_read]) {
                Ok(0) => break,
                Ok(n) => {
                    emit_raw(&tmp[..n], observer, redactor);
                    remaining -= n;
                }
                Err(e) => {
                    if cancelled.load(Ordering::SeqCst) {
                        return Err(AiError::new(ErrorKind::Cancelled));
                    }
                    return Err(AiError::with_detail(
                        ErrorKind::Network,
                        mask(&e.to_string()),
                    ));
                }
            }
        }
    } else {
        if !leftover.is_empty() {
            emit_raw(&leftover, observer, redactor);
        }
        loop {
            if cancelled.load(Ordering::SeqCst) {
                return Err(AiError::new(ErrorKind::Cancelled));
            }
            match stream.read(&mut tmp) {
                Ok(0) => break,
                Ok(n) => emit_raw(&tmp[..n], observer, redactor),
                Err(e) => {
                    if cancelled.load(Ordering::SeqCst) {
                        return Err(AiError::new(ErrorKind::Cancelled));
                    }
                    if e.kind() == std::io::ErrorKind::UnexpectedEof {
                        break;
                    }
                    return Err(AiError::with_detail(
                        ErrorKind::Network,
                        mask(&e.to_string()),
                    ));
                }
            }
        }
    }

    let tail = redactor.flush();
    emit_data_chunks(notify, stream_id, &tail);
    Ok(())
}

fn emit_data_chunks(notify: &RelayNotify, stream_id: &Value, bytes: &[u8]) {
    for slice in bytes.chunks(CHUNK_BYTES) {
        notify(
            HTTP_DATA,
            json!({
                "stream": stream_id,
                "data": hikari_base64::encode(slice),
            }),
        );
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(4).position(|w| w == b"\r\n\r\n").map(|p| p + 4)
}

fn find_crlf(buf: &[u8]) -> Option<usize> {
    buf.windows(2).position(|w| w == b"\r\n")
}

fn stream_chunked_body<S, F>(
    stream: &mut S,
    buf: &mut Vec<u8>,
    observer: &mut Option<BodyObserver>,
    redactor: &mut Redactor,
    cancelled: &Arc<AtomicBool>,
    emit_raw: &F,
) -> Result<(), AiError>
where
    S: Read,
    F: Fn(&[u8], &mut Option<BodyObserver>, &mut Redactor),
{
    let mut tmp = [0u8; 4096];
    loop {
        while find_crlf(buf).is_none() {
            if cancelled.load(Ordering::SeqCst) {
                return Err(AiError::new(ErrorKind::Cancelled));
            }
            let n = stream
                .read(&mut tmp)
                .map_err(|e| AiError::with_detail(ErrorKind::Network, e.to_string()))?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        let line_end = find_crlf(buf).expect("crlf");
        let size_line = String::from_utf8_lossy(&buf[..line_end]);
        let size_hex = size_line.split(';').next().unwrap_or("").trim();
        let chunk_size = usize::from_str_radix(size_hex, 16)
            .map_err(|_| AiError::with_detail(ErrorKind::Malformed, "invalid chunk size"))?;
        buf.drain(..line_end + 2);
        if chunk_size == 0 {
            return Ok(());
        }
        let mut remaining = chunk_size;
        while remaining > 0 {
            if !buf.is_empty() {
                let take = buf.len().min(remaining);
                emit_raw(&buf[..take], observer, redactor);
                buf.drain(..take);
                remaining -= take;
                continue;
            }
            if cancelled.load(Ordering::SeqCst) {
                return Err(AiError::new(ErrorKind::Cancelled));
            }
            let to_read = tmp.len().min(remaining);
            let n = stream
                .read(&mut tmp[..to_read])
                .map_err(|e| AiError::with_detail(ErrorKind::Network, e.to_string()))?;
            if n == 0 {
                return Ok(());
            }
            emit_raw(&tmp[..n], observer, redactor);
            remaining -= n;
        }
        while buf.len() < 2 {
            if cancelled.load(Ordering::SeqCst) {
                return Err(AiError::new(ErrorKind::Cancelled));
            }
            let n = stream
                .read(&mut tmp)
                .map_err(|e| AiError::with_detail(ErrorKind::Network, e.to_string()))?;
            if n == 0 {
                return Ok(());
            }
            buf.extend_from_slice(&tmp[..n]);
        }
        buf.drain(..2);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{Config, KeyError};
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::atomic::AtomicUsize;

    #[derive(Default)]
    struct MemConfig(Config);
    impl ConfigStore for MemConfig {
        fn load(&self) -> Config {
            self.0.clone()
        }
        fn save(&mut self, config: &Config) -> bool {
            self.0 = config.clone();
            true
        }
    }

    #[derive(Default)]
    struct MemKeys(HashMap<String, String>);
    impl KeyStore for MemKeys {
        fn read(&mut self, id: &str) -> Result<String, KeyError> {
            self.0.get(id).cloned().ok_or(KeyError::NotFound)
        }
        fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
            self.0.insert(id.to_owned(), key.to_owned());
            Ok(())
        }
        fn remove(&mut self, id: &str) -> Result<(), KeyError> {
            self.0.remove(id);
            Ok(())
        }
    }

    struct RelayOutcome {
        status: Option<i64>,
        headers: Vec<(String, String)>,
        body: Vec<u8>,
        result: Result<Value, (i32, String, Value)>,
    }

    fn run_relay(relay: &HttpRelay, params: Value) -> RelayOutcome {
        let status = Arc::new(Mutex::new(None));
        let headers = Arc::new(Mutex::new(Vec::new()));
        let body = Arc::new(Mutex::new(Vec::new()));
        let (tx, rx) = std::sync::mpsc::channel();
        let tx_ok = tx.clone();

        let st_c = Arc::clone(&status);
        let hd_c = Arc::clone(&headers);
        let bd_c = Arc::clone(&body);

        let _cancel = relay.request(
            params,
            RelayExchange {
                notify: Arc::new(move |method, p| {
                    if method == HTTP_RESPONSE {
                        *st_c.lock().unwrap() = p.get("status").and_then(Value::as_i64);
                        if let Some(arr) = p.get("headers").and_then(Value::as_array) {
                            let mut h = hd_c.lock().unwrap();
                            for item in arr {
                                if let Some(pair) = item.as_array()
                                    && pair.len() == 2
                                {
                                    h.push((
                                        pair[0].as_str().unwrap_or("").to_owned(),
                                        pair[1].as_str().unwrap_or("").to_owned(),
                                    ));
                                }
                            }
                        }
                    } else if method == HTTP_DATA
                        && let Some(b64) = p.get("data").and_then(Value::as_str)
                        && let Some(bytes) = hikari_base64::decode(b64.as_bytes())
                    {
                        bd_c.lock().unwrap().extend_from_slice(&bytes);
                    }
                }),
                respond: Box::new(move |val| {
                    let _ = tx_ok.send(Ok(val));
                }),
                fail: Box::new(move |code, msg, data| {
                    let _ = tx.send(Err((code, msg, data)));
                }),
            },
        );

        let result = rx
            .recv_timeout(Duration::from_secs(5))
            .expect("relay result");
        RelayOutcome {
            status: *status.lock().unwrap(),
            headers: headers.lock().unwrap().clone(),
            body: body.lock().unwrap().clone(),
            result,
        }
    }

    fn spawn_one_shot_http(
        handler: impl FnOnce(String, TcpStream) + Send + 'static,
    ) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 4096];
                let _ = stream.set_read_timeout(Some(Duration::from_secs(3)));
                loop {
                    match stream.read(&mut tmp) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => {
                            buf.extend_from_slice(&tmp[..n]);
                            if let Some(head_end) = find_header_end(&buf) {
                                let head = String::from_utf8_lossy(&buf[..head_end]);
                                let cl = head
                                    .lines()
                                    .find_map(|l| {
                                        let (k, v) = l.split_once(':')?;
                                        k.eq_ignore_ascii_case("content-length")
                                            .then(|| v.trim().parse::<usize>().ok())
                                            .flatten()
                                    })
                                    .unwrap_or(0);
                                if buf.len() >= head_end + cl {
                                    break;
                                }
                            }
                        }
                    }
                }
                let raw = String::from_utf8_lossy(&buf).into_owned();
                handler(raw, stream);
            }
        });
        (port, handle)
    }

    // parity: KeySafeOverPlainHttp.TailscaleRangesNeedALocalAddressInTheSameRange
    #[test]
    fn key_safe_over_plain_http_tailscale_ranges_need_local_address() {
        let local_only: Vec<IpAddr> = vec!["127.0.0.1".parse().unwrap(), "::1".parse().unwrap()];
        let tail_v4: IpAddr = "100.64.0.10".parse().unwrap();
        let tail_v6: IpAddr = "fd7a:115c:a1e0::1".parse().unwrap();
        let public_v4: IpAddr = "8.8.8.8".parse().unwrap();

        assert!(key_safe_over_plain_http("127.0.0.1".parse().unwrap(), &[]));
        assert!(key_safe_over_plain_http("::1".parse().unwrap(), &[]));
        assert!(key_safe_over_plain_http(
            "::ffff:127.0.0.1".parse().unwrap(),
            &[]
        ));
        assert!(!key_safe_over_plain_http(public_v4, &local_only));
        assert!(!key_safe_over_plain_http(tail_v4, &local_only));
        assert!(!key_safe_over_plain_http(tail_v6, &local_only));

        let with_v4 = vec!["100.100.1.2".parse().unwrap()];
        assert!(key_safe_over_plain_http(tail_v4, &with_v4));
        assert!(key_safe_over_plain_http(
            "::ffff:100.64.0.10".parse().unwrap(),
            &with_v4
        ));
        assert!(!key_safe_over_plain_http(tail_v6, &with_v4));

        let with_v6 = vec!["fd7a:115c:a1e0::2".parse().unwrap()];
        assert!(key_safe_over_plain_http(tail_v6, &with_v6));
        assert!(!key_safe_over_plain_http(tail_v4, &with_v6));
    }

    // parity: WithinBase.OnlyTheBaseAndPathsUnderItOnTheSameOrigin
    #[test]
    fn within_base_only_base_and_paths_under_it() {
        let base = Url::parse("https://api.example.test/v1/").unwrap();
        assert!(within_base("https://api.example.test/v1", &base));
        assert!(within_base("https://api.example.test/v1/", &base));
        assert!(within_base(
            "https://API.EXAMPLE.TEST:443/v1/chat/completions",
            &base
        ));
        assert!(!within_base("https://api.example.test/v10/chat", &base));
        assert!(!within_base("https://api.example.test/v1/../other", &base));
        assert!(!within_base(
            "https://api.example.test/v1/%2e%2e/other",
            &base
        ));
        assert!(!within_base("http://api.example.test/v1/chat", &base));
        assert!(!within_base("https://api.example.test:8443/v1/chat", &base));
        assert!(!within_base(
            "https://user:pass@api.example.test/v1/chat",
            &base
        ));
        assert!(!within_base("https://evil.test/v1/chat", &base));
    }

    // parity: HttpRelayTest.QtAddsTheKeyAndStreamsTheResponseBackWithTheKeyMasked
    #[test]
    fn http_relay_adds_key_and_streams_response_masked() {
        let secret = "sk-super-secret-12345";
        let (port, server) = spawn_one_shot_http(move |req, mut stream| {
            assert!(req.contains(&format!("authorization: Bearer {secret}")));
            let body = format!("echoed {secret} and {secret}");
            let resp = format!(
                "HTTP/1.1 200 OK\r\nx-echo: {secret}\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(resp.as_bytes());
        });

        let base = Url::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
        let target_base = base.clone();
        let relay = HttpRelay::with_system_network(Arc::new(move |_| {
            Ok(RelayTarget::new(target_base.clone(), secret))
        }));

        let out = run_relay(
            &relay,
            json!({
                "stream": "s1",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/models"),
                "headers": [["authorization", "Bearer hikari-key"]],
            }),
        );
        server.join().unwrap();
        assert!(out.result.is_ok());
        assert_eq!(out.status, Some(200));
        assert_eq!(String::from_utf8_lossy(&out.body), "echoed [key] and [key]");
        assert!(
            out.headers
                .iter()
                .any(|(k, v)| k == "x-echo" && v == "[key]")
        );
    }

    // parity: HttpRelayTest.AnSseEventIsPassedOnBeforeTheNextOneArrives
    #[test]
    fn http_relay_sse_event_passed_on_before_next_arrives() {
        let (gate_tx, gate_rx) = std::sync::mpsc::channel::<()>();
        let (port, server) = spawn_one_shot_http(move |_req, mut stream| {
            let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n";
            let _ = stream.write_all(head.as_bytes());
            let first = "data: first\n\n";
            let _ = write!(stream, "{:x}\r\n{first}\r\n", first.len());
            let _ = stream.flush();
            let _ = gate_rx.recv_timeout(Duration::from_secs(5));
            let second = "data: second\n\n";
            let _ = write!(stream, "{:x}\r\n{second}\r\n0\r\n\r\n", second.len());
            let _ = stream.flush();
        });

        let base = Url::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
        let tb = base.clone();
        let relay =
            HttpRelay::with_system_network(Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), ""))));

        let (first_tx, first_rx) = std::sync::mpsc::channel::<String>();
        let (done_tx, done_rx) = std::sync::mpsc::channel::<Result<Value, String>>();
        let done_tx_ok = done_tx.clone();
        let seen = Arc::new(Mutex::new(Vec::new()));
        let seen_c = Arc::clone(&seen);

        let _cancel = relay.request(
            json!({
                "stream": "sse",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/stream"),
            }),
            RelayExchange {
                notify: Arc::new(move |method, p| {
                    if method == HTTP_DATA
                        && let Some(b64) = p.get("data").and_then(Value::as_str)
                        && let Some(bytes) = hikari_base64::decode(b64.as_bytes())
                    {
                        let text = String::from_utf8_lossy(&bytes).into_owned();
                        seen_c.lock().unwrap().push(text.clone());
                        if text.contains("first") {
                            let _ = first_tx.send(text);
                        }
                    }
                }),
                respond: Box::new(move |v| {
                    let _ = done_tx_ok.send(Ok(v));
                }),
                fail: Box::new(move |_, m, _| {
                    let _ = done_tx.send(Err(m));
                }),
            },
        );

        let got_first = first_rx
            .recv_timeout(Duration::from_secs(5))
            .expect("first SSE chunk must arrive before second is sent");
        assert!(got_first.contains("data: first"));
        let _ = gate_tx.send(());
        assert!(
            done_rx
                .recv_timeout(Duration::from_secs(5))
                .unwrap()
                .is_ok()
        );
        server.join().unwrap();
        let all = seen.lock().unwrap().join("");
        assert!(all.contains("data: second"));
    }

    // parity: HttpRelayTest.AKeylessProviderSendsNoKeyHeaderAndMayUsePlainHttpAnywhere
    #[test]
    fn http_relay_keyless_provider_drops_key_header_and_allows_plain_http() {
        let (port, server) = spawn_one_shot_http(move |req, mut stream| {
            let lower = req.to_ascii_lowercase();
            assert!(!lower.contains("authorization:"));
            assert!(lower.contains("x-custom: keep"));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        });
        let base = Url::parse(&format!("http://lan.example.test:{port}/v1")).unwrap();
        let tb = base.clone();
        let net = RelayNetwork {
            resolve: Arc::new(|_| vec!["127.0.0.1".parse().unwrap()]),
            local_addresses: Arc::new(|| vec!["127.0.0.1".parse().unwrap()]),
        };
        let relay = HttpRelay::new(Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), ""))), net);
        let out = run_relay(
            &relay,
            json!({
                "stream": "k0",
                "target": { "kind": "provider", "id": "local" },
                "method": "GET",
                "url": format!("{base}/models"),
                "headers": [
                    ["authorization", "Bearer hikari-key"],
                    ["x-custom", "keep"]
                ]
            }),
        );
        server.join().unwrap();
        assert!(out.result.is_ok());
        assert_eq!(out.body, b"ok");
    }

    // parity: HttpRelayTest.AKeyTravelsOnlyOverHttpsToThisMachineOrATailnet
    #[test]
    fn http_relay_key_travels_only_over_https_loopback_or_tailnet() {
        let base = Url::parse("http://198.51.100.20/v1").unwrap();
        let tb = base.clone();
        let net = RelayNetwork {
            resolve: Arc::new(|_| vec!["198.51.100.20".parse().unwrap()]),
            local_addresses: Arc::new(|| vec!["127.0.0.1".parse().unwrap()]),
        };
        let relay = HttpRelay::new(
            Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), "sk-secret"))),
            net,
        );
        let out = run_relay(
            &relay,
            json!({
                "stream": "sec",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": "http://198.51.100.20/v1/models",
            }),
        );
        let (code, _, data) = out.result.expect_err("must refuse plain http public IP");
        assert_eq!(code, rpc::PROVIDER_FAILED);
        assert_eq!(data["kind"], json!("insecureKey"));
    }

    // parity: HttpRelayTest.ANameIsResolvedOnceAndTheCheckedAddressIsUsed
    #[test]
    fn http_relay_name_resolved_once_and_checked_address_used() {
        let (port_tx, port_rx) = std::sync::mpsc::channel::<u16>();
        let (port, server) = spawn_one_shot_http(move |req, mut stream| {
            let expected_port = port_rx.recv().unwrap();
            assert!(req.contains(&format!("host: my-box.ts.net:{expected_port}")));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 6\r\n\r\npinned");
        });
        port_tx.send(port).unwrap();
        let lookups = Arc::new(AtomicUsize::new(0));
        let lookups_c = Arc::clone(&lookups);
        let base = Url::parse(&format!("http://my-box.ts.net:{port}/v1")).unwrap();
        let tb = base.clone();
        let net = RelayNetwork {
            resolve: Arc::new(move |_| {
                let n = lookups_c.fetch_add(1, Ordering::SeqCst);
                if n == 0 {
                    vec!["127.0.0.1".parse().unwrap()]
                } else {
                    vec!["198.51.100.99".parse().unwrap()]
                }
            }),
            local_addresses: Arc::new(|| vec!["127.0.0.1".parse().unwrap()]),
        };
        let relay = HttpRelay::new(
            Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), "sk-secret"))),
            net,
        );
        let out = run_relay(
            &relay,
            json!({
                "stream": "pin",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/models"),
            }),
        );
        server.join().unwrap();
        assert!(out.result.is_ok());
        assert_eq!(out.body, b"pinned");
        assert_eq!(lookups.load(Ordering::SeqCst), 1);
    }

    // parity: HttpRelayTest.AMagicDnsNameResolvingOutsideTheTailnetIsRefused
    #[test]
    fn http_relay_magic_dns_resolving_outside_tailnet_refused() {
        let base = Url::parse("http://box.tail1234.ts.net/v1").unwrap();
        let tb = base.clone();
        let net = RelayNetwork {
            resolve: Arc::new(|_| vec!["203.0.113.5".parse().unwrap()]),
            local_addresses: Arc::new(|| vec!["100.64.1.2".parse().unwrap()]),
        };
        let relay = HttpRelay::new(
            Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), "sk-secret"))),
            net,
        );
        let out = run_relay(
            &relay,
            json!({
                "stream": "mdns",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": "http://box.tail1234.ts.net/v1/models",
            }),
        );
        let (_, _, data) = out.result.expect_err("must refuse");
        assert_eq!(data["kind"], json!("insecureKey"));
    }

    // parity: HttpRelayTest.RequestsStayUnderTheBaseUrlAndNeverFollowARedirect
    #[test]
    fn http_relay_stays_under_base_and_never_follows_redirect() {
        let (port, server) = spawn_one_shot_http(move |_req, mut stream| {
            let _ = stream.write_all(
                b"HTTP/1.1 302 Found\r\nLocation: http://evil.test/steal\r\nContent-Length: 0\r\n\r\n",
            );
        });
        let base = Url::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
        let tb = base.clone();
        let relay = HttpRelay::with_system_network(Arc::new(move |_| {
            Ok(RelayTarget::new(tb.clone(), "sk"))
        }));

        let escaped = run_relay(
            &relay,
            json!({
                "stream": "r1",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("http://127.0.0.1:{port}/other"),
            }),
        );
        assert_eq!(escaped.result.unwrap_err().2["kind"], json!("rejected"));

        let redir = run_relay(
            &relay,
            json!({
                "stream": "r2",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/go"),
            }),
        );
        server.join().unwrap();
        assert!(redir.result.is_ok());
        assert_eq!(redir.status, Some(302));
    }

    // parity: HttpRelayTest.HopAndCookieHeadersAreDroppedAndBrokenOnesRefused
    #[test]
    fn http_relay_drops_hop_and_cookie_headers_and_refuses_broken_ones() {
        let (port, server) = spawn_one_shot_http(move |req, mut stream| {
            let lower = req.to_ascii_lowercase();
            assert!(!lower.contains("cookie:"));
            assert!(!lower.contains("proxy-authorization:"));
            assert!(lower.contains("x-ok: yes"));
            let _ = stream.write_all(
                b"HTTP/1.1 200 OK\r\nSet-Cookie: sid=1\r\nX-Good: ok\r\nContent-Length: 2\r\n\r\nhi",
            );
        });
        let base = Url::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
        let tb = base.clone();
        let relay =
            HttpRelay::with_system_network(Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), ""))));

        let broken = run_relay(
            &relay,
            json!({
                "stream": "h1",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/x"),
                "headers": [["x-bad", "line1\r\ninjected: 1"]],
            }),
        );
        assert_eq!(broken.result.unwrap_err().0, rpc::INVALID_PARAMS);

        let clean = run_relay(
            &relay,
            json!({
                "stream": "h2",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/x"),
                "headers": [
                    ["Cookie", "a=b"],
                    ["Proxy-Authorization", "secret"],
                    ["X-Ok", "yes"]
                ],
            }),
        );
        server.join().unwrap();
        assert!(clean.result.is_ok());
        assert!(!clean.headers.iter().any(|(k, _)| k == "set-cookie"));
        assert!(
            clean
                .headers
                .iter()
                .any(|(k, v)| k == "x-good" && v == "ok")
        );
    }

    // parity: HttpRelayTest.TheNpmRegistryIsReadOnlyAndGetsNoKey
    #[test]
    fn http_relay_npm_registry_read_only_and_no_key() {
        let (port, server) = spawn_one_shot_http(move |req, mut stream| {
            assert!(!req.to_ascii_lowercase().contains("authorization:"));
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\n{}");
        });
        let reg = Url::parse(&format!("http://127.0.0.1:{port}")).unwrap();
        let fallback: RelayTargets =
            Arc::new(|_| Err(AiError::with_detail(ErrorKind::Rejected, "unknown")));
        let targets = with_registry_targets(fallback, reg.clone());
        let relay = HttpRelay::with_system_network(targets);

        let post = run_relay(
            &relay,
            json!({
                "stream": "n1",
                "target": { "kind": "npm" },
                "method": "POST",
                "url": format!("{reg}/pkg"),
            }),
        );
        assert_eq!(post.result.unwrap_err().2["kind"], json!("rejected"));

        let get = run_relay(
            &relay,
            json!({
                "stream": "n2",
                "target": { "kind": "npm" },
                "method": "GET",
                "url": format!("{reg}/pkg"),
                "headers": [["authorization", "Bearer hikari-key"]],
            }),
        );
        server.join().unwrap();
        assert!(get.result.is_ok());
    }

    // parity: HttpRelayTest.AnUnknownTargetFailsWithItsKind
    #[test]
    fn http_relay_unknown_target_fails_with_kind() {
        let providers = Arc::new(Mutex::new(Providers::new(
            MemConfig::default(),
            MemKeys::default(),
        )));
        let relay = HttpRelay::with_system_network(provider_targets(providers));
        let out = run_relay(
            &relay,
            json!({
                "stream": "u1",
                "target": { "kind": "provider", "id": "missing" },
                "method": "GET",
                "url": "https://api.example.test/v1/models",
            }),
        );
        let (code, _, data) = out.result.expect_err("unknown provider");
        assert_eq!(code, rpc::PROVIDER_FAILED);
        assert_eq!(data["kind"], json!("noProvider"));
    }

    // parity: HttpRelayTest.CancellingAbortsTheRequestAndAnswersOnce
    #[test]
    fn http_relay_cancelling_aborts_and_answers_once() {
        let (release_tx, release_rx) = std::sync::mpsc::channel::<()>();
        let (port, server) = spawn_one_shot_http(move |_req, _stream| {
            let _ = release_rx.recv_timeout(Duration::from_secs(5));
        });
        let base = Url::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
        let tb = base.clone();
        let relay =
            HttpRelay::with_system_network(Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), ""))));

        let calls = Arc::new(AtomicUsize::new(0));
        let calls_ok = Arc::clone(&calls);
        let calls_err = Arc::clone(&calls);
        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = relay.request(
            json!({
                "stream": "c1",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/slow"),
            }),
            RelayExchange {
                notify: Arc::new(|_, _| {}),
                respond: Box::new(move |_| {
                    calls_ok.fetch_add(1, Ordering::SeqCst);
                }),
                fail: Box::new(move |code, _, _| {
                    calls_err.fetch_add(1, Ordering::SeqCst);
                    let _ = tx.send(code);
                }),
            },
        );
        thread::sleep(Duration::from_millis(30));
        cancel();
        assert_eq!(
            rx.recv_timeout(Duration::from_secs(5)).unwrap(),
            rpc::REQUEST_CANCELLED
        );
        let _ = release_tx.send(());
        server.join().unwrap();
        thread::sleep(Duration::from_millis(30));
        assert_eq!(calls.load(Ordering::SeqCst), 1);
    }

    // parity: HttpRelayTest.AFailedConnectionIsANetworkError
    #[test]
    fn http_relay_failed_connection_is_network_error() {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let closed_port = listener.local_addr().unwrap().port();
        drop(listener);
        let base = Url::parse(&format!("http://127.0.0.1:{closed_port}/v1")).unwrap();
        let tb = base.clone();
        let relay =
            HttpRelay::with_system_network(Arc::new(move |_| Ok(RelayTarget::new(tb.clone(), ""))));
        let out = run_relay(
            &relay,
            json!({
                "stream": "net",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/models"),
            }),
        );
        let (code, _, data) = out.result.expect_err("connection refused");
        assert_eq!(code, rpc::PROVIDER_FAILED);
        assert_eq!(data["kind"], json!("network"));
    }

    // parity: SearchTargets.OnlyTheChosenServiceIsReachableWithItsKeychainKey
    #[test]
    fn search_targets_only_chosen_service_reachable_with_key() {
        let keys = Arc::new(Mutex::new(SearchKeys::new(MemKeys::default())));
        keys.lock()
            .unwrap()
            .store(SearchService::Brave, "brave-key")
            .unwrap();
        keys.lock()
            .unwrap()
            .store(SearchService::Exa, "exa-key")
            .unwrap();
        let fallback: RelayTargets =
            Arc::new(|_| Err(AiError::with_detail(ErrorKind::Rejected, "fallback")));
        let targets = with_search_targets(
            fallback,
            keys,
            Arc::new(|svc| (svc == SearchService::Brave).then(SearchAccess::default)),
        );

        let brave = targets(&json!({ "kind": "search", "id": "brave" })).expect("brave allowed");
        assert_eq!(brave.key, "brave-key");
        assert_eq!(brave.base.as_str(), "https://api.search.brave.com/");

        let exa = targets(&json!({ "kind": "search", "id": "exa" }))
            .err()
            .expect("exa refused");
        assert_eq!(exa.kind, ErrorKind::Rejected);
    }

    // parity: SearchTargets.EachServiceHasItsOwnHttpsHost
    #[test]
    fn search_targets_each_service_has_its_own_https_host() {
        let bases = [
            search_service_base(SearchService::Brave),
            search_service_base(SearchService::Tavily),
            search_service_base(SearchService::Exa),
            search_service_base(SearchService::Firecrawl),
        ];
        let mut hosts = std::collections::BTreeSet::new();
        for u in &bases {
            assert_eq!(u.scheme(), "https");
            hosts.insert(u.host_str().unwrap().to_owned());
        }
        assert_eq!(hosts.len(), 4);
    }
}
