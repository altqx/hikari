use crate::mentions::is_path_excluded;
use crate::providers::{
    AiError, ConfigStore, ErrorKind, KeyStore, Preset, Provider, Providers, SearchKeys,
    SearchService, error_kind_id, search_service_from_id,
};
use crate::sidecar_host::{AiSidecarHost, SidecarRequest, rpc};
use hikari_api::clip_store::{ClipStore, MAX_SINGLE_CLIP_BYTES, is_valid_clip_id};
use hikari_net_sys::{SystemProxy, system_proxy_for};
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom, Write};
use std::net::{
    IpAddr, Ipv4Addr, Ipv6Addr, Shutdown, SocketAddr, TcpStream, ToSocketAddrs, UdpSocket,
};
use std::path::PathBuf;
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
const FILE_STREAM_CHUNK_BYTES: usize = 64 * 1024;
pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = MAX_SINGLE_CLIP_BYTES;
const KEY_MASK: &[u8] = b"[key]";
const ALLOWED_METHODS: &[&str] = &["GET", "POST", "PUT", "PATCH", "DELETE", "HEAD"];
const TAILSCALE_SERVICE_ADDRESSES: [IpAddr; 2] = [
    IpAddr::V4(Ipv4Addr::new(100, 100, 100, 100)),
    IpAddr::V6(Ipv6Addr::new(0xfd7a, 0x115c, 0xa1e0, 0, 0, 0, 0, 0x53)),
];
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
pub type ProxyFn = Arc<dyn Fn(&Url) -> Option<SystemProxy> + Send + Sync>;

#[derive(Debug, Clone)]
pub struct ResolvedBodyFile {
    pub path: PathBuf,
    pub size: u64,
}

pub type BodyFileResolver = Arc<dyn Fn(&str) -> Result<ResolvedBodyFile, AiError> + Send + Sync>;
pub type ExcludeGlobsFn = Arc<dyn Fn() -> Vec<String> + Send + Sync>;

/// Resolves an opaque `ClipStore` handle to a strictly confined regular file path.
pub fn clip_store_file_resolver(
    store: ClipStore,
    max_upload_bytes: u64,
    extra_excludes: Option<ExcludeGlobsFn>,
) -> BodyFileResolver {
    let cap = max_upload_bytes.min(MAX_SINGLE_CLIP_BYTES);
    Arc::new(move |handle: &str| {
        if !is_valid_clip_id(handle) {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                "invalid bodyFileHandle",
            ));
        }
        let (_meta, path) = store
            .get(handle)
            .map_err(|err| AiError::with_detail(ErrorKind::Rejected, err.to_string()))?;
        let sym_meta = fs::symlink_metadata(&path)
            .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "clip file unavailable"))?;
        if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                "bodyFileHandle must reference a regular confined file",
            ));
        }
        let excludes = extra_excludes.as_ref().map(|f| f()).unwrap_or_default();
        if is_path_excluded(&path, Some(store.root()), &excludes) {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                "bodyFileHandle is excluded by ai.exclude",
            ));
        }
        let size = sym_meta.len();
        if size > cap {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                format!("bodyFileHandle size {size} exceeds upload cap {cap}"),
            ));
        }
        Ok(ResolvedBodyFile { path, size })
    })
}

#[derive(Clone)]
pub struct RelayTarget {
    pub base: Url,
    pub extra_bases: Vec<Url>,
    pub key: String,
    pub read_only: bool,
    pub exact_url: bool,
    pub allow_body_file: bool,
    pub headers: Vec<(String, String)>,
    pub guard_body: Option<BodyGuard>,
    pub observer: Option<BodyObserverFactory>,
}

impl RelayTarget {
    pub fn new(base: Url, key: impl Into<String>) -> Self {
        Self {
            base,
            extra_bases: Vec::new(),
            key: key.into(),
            read_only: false,
            exact_url: false,
            allow_body_file: false,
            headers: Vec::new(),
            guard_body: None,
            observer: None,
        }
    }
}

/// Builds a [`RelayTarget`] for a configured provider, opting into `bodyFileHandle` and Gemini's `/upload/.../files` prefix.
pub fn relay_target_for_provider(provider: &Provider, key: String) -> Result<RelayTarget, AiError> {
    let base = Url::parse(&provider.base_url)
        .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "invalid endpoint"))?;
    let mut target = RelayTarget::new(base.clone(), key);
    target.allow_body_file = true;
    if provider.preset == Preset::Gemini {
        let mut upload_base = base;
        let path = upload_base.path().trim_matches('/');
        let upload_path = if path.is_empty() {
            "/upload/files".to_owned()
        } else {
            format!("/upload/{path}/files")
        };
        upload_base.set_path(&upload_path);
        target.extra_bases.push(upload_base);
    }
    Ok(target)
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
        relay_target_for_provider(&provider, key)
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
    decoded.contains('\\')
        || decoded.contains("/../")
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
    let Some(slash) = after_scheme.find(['/', '\\']) else {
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
    /// Asked for `https` addresses only: whether a key may go out over `http` depends on the
    /// address it is sent to.
    pub proxy: ProxyFn,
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
            local_addresses: Arc::new(local_addresses),
            proxy: Arc::new(system_proxy_for),
        }
    }
}

fn local_addresses() -> Vec<IpAddr> {
    let loopback = [
        IpAddr::V4(Ipv4Addr::LOCALHOST),
        IpAddr::V6(Ipv6Addr::LOCALHOST),
    ];
    let towards_tailnet = TAILSCALE_SERVICE_ADDRESSES
        .into_iter()
        .filter_map(|peer| source_address_towards(peer).ok());
    loopback.into_iter().chain(towards_tailnet).collect()
}

fn source_address_towards(peer: IpAddr) -> std::io::Result<IpAddr> {
    const DNS_PORT: u16 = 53;
    let unspecified: IpAddr = match peer {
        IpAddr::V4(_) => Ipv4Addr::UNSPECIFIED.into(),
        IpAddr::V6(_) => Ipv6Addr::UNSPECIFIED.into(),
    };
    let unsent = UdpSocket::bind((unspecified, 0))?;
    unsent.connect((peer, DNS_PORT))?;
    Ok(unsent.local_addr()?.ip())
}

enum Route {
    Direct(Vec<SocketAddr>),
    Proxy(SystemProxy),
}

fn connect_to_any(
    addresses: &[SocketAddr],
    limit: Duration,
    cancelled: &AtomicBool,
) -> std::io::Result<TcpStream> {
    let mut last = std::io::Error::from(std::io::ErrorKind::HostUnreachable);
    for address in addresses {
        if cancelled.load(Ordering::SeqCst) {
            break;
        }
        match TcpStream::connect_timeout(address, limit) {
            Ok(stream) => return Ok(stream),
            Err(err) => last = err,
        }
    }
    Err(last)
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
    body_files: Option<BodyFileResolver>,
    max_upload_bytes: u64,
}

impl HttpRelay {
    pub fn new(targets: RelayTargets, network: RelayNetwork) -> Self {
        Self {
            targets,
            network,
            connect_timeout: Duration::from_secs(15),
            body_files: None,
            max_upload_bytes: DEFAULT_MAX_UPLOAD_BYTES,
        }
    }

    pub fn with_system_network(targets: RelayTargets) -> Self {
        Self::new(targets, RelayNetwork::system())
    }

    pub fn with_body_file_resolver(mut self, resolver: BodyFileResolver) -> Self {
        self.body_files = Some(resolver);
        self
    }

    pub fn with_clip_store(
        mut self,
        store: ClipStore,
        extra_excludes: Option<ExcludeGlobsFn>,
    ) -> Self {
        let cap = self.max_upload_bytes;
        self.body_files = Some(clip_store_file_resolver(store, cap, extra_excludes));
        self
    }

    pub fn with_max_upload_bytes(mut self, max_upload_bytes: u64) -> Self {
        self.max_upload_bytes = max_upload_bytes.min(MAX_SINGLE_CLIP_BYTES);
        self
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
        let has_inline_body = params.get("body").is_some_and(|v| !v.is_null());
        if has_inline_body {
            let Some(b64) = params.get("body").and_then(Value::as_str) else {
                return invalid("body must be base64", exchange);
            };
            let Some(decoded) = hikari_base64::decode(b64.as_bytes()) else {
                return invalid("body must be base64", exchange);
            };
            req_body = decoded;
        }

        let body_file_spec = if let Some(handle_val) =
            params.get("bodyFileHandle").filter(|v| !v.is_null())
        {
            if has_inline_body {
                return invalid("cannot combine body and bodyFileHandle", exchange);
            }
            let Some(handle) = handle_val.as_str() else {
                return invalid("bodyFileHandle must be a string", exchange);
            };
            let offset = match params.get("bodyFileOffset").filter(|v| !v.is_null()) {
                Some(v) => match v.as_u64() {
                    Some(n) => n,
                    None => return invalid("bodyFileOffset must be an unsigned integer", exchange),
                },
                None => 0,
            };
            let length = match params.get("bodyFileLength").filter(|v| !v.is_null()) {
                Some(v) => match v.as_u64() {
                    Some(n) => Some(n),
                    None => return invalid("bodyFileLength must be an unsigned integer", exchange),
                },
                None => None,
            };
            let prefix = match params.get("bodyPrefix").filter(|v| !v.is_null()) {
                Some(v) => {
                    let Some(b64) = v.as_str() else {
                        return invalid("bodyPrefix must be base64", exchange);
                    };
                    let Some(decoded) = hikari_base64::decode(b64.as_bytes()) else {
                        return invalid("bodyPrefix must be base64", exchange);
                    };
                    decoded
                }
                None => Vec::new(),
            };
            let suffix = match params.get("bodySuffix").filter(|v| !v.is_null()) {
                Some(v) => {
                    let Some(b64) = v.as_str() else {
                        return invalid("bodySuffix must be base64", exchange);
                    };
                    let Some(decoded) = hikari_base64::decode(b64.as_bytes()) else {
                        return invalid("bodySuffix must be base64", exchange);
                    };
                    decoded
                }
                None => Vec::new(),
            };
            Some(BodyFileSpec {
                handle: handle.to_owned(),
                offset,
                length,
                prefix,
                suffix,
            })
        } else {
            None
        };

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
        let body_files = self.body_files.clone();
        let max_upload_bytes = self.max_upload_bytes;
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
                let raw_allowed = within_base(&raw_url, &destination.base)
                    || destination
                        .extra_bases
                        .iter()
                        .any(|extra| within_base(&raw_url, extra));
                if !raw_allowed {
                    fail_provider(AiError::with_detail(
                        ErrorKind::Rejected,
                        "invalid endpoint",
                    ));
                    return;
                }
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
            let url_allowed = within_base_url(&url, &destination.base)
                || destination
                    .extra_bases
                    .iter()
                    .any(|extra| within_base_url(&url, extra));
            if !is_web || !url_allowed {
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
            if body_file_spec.is_some()
                && (!destination.allow_body_file
                    || destination.read_only
                    || !matches!(method.as_str(), "POST" | "PUT" | "PATCH"))
            {
                fail_provider(AiError::with_detail(
                    ErrorKind::Rejected,
                    "bodyFileHandle is only permitted on provider POST/PUT/PATCH requests",
                ));
                return;
            }
            if let Some(guard) = &destination.guard_body {
                if body_file_spec.is_some() {
                    fail_provider(AiError::with_detail(
                        ErrorKind::Rejected,
                        "bodyFileHandle is not permitted on guarded targets",
                    ));
                    return;
                }
                if !req_body.is_empty()
                    && let Some(reason) = guard(&req_body)
                {
                    fail_provider(AiError::with_detail(ErrorKind::Rejected, reason));
                    return;
                }
            }

            let resolved_file = if let Some(spec) = body_file_spec {
                let Some(resolver) = &body_files else {
                    fail_provider(AiError::with_detail(
                        ErrorKind::Rejected,
                        "bodyFileHandle streaming is not configured",
                    ));
                    return;
                };
                match prepare_streamed_body_file(resolver.as_ref(), spec, max_upload_bytes) {
                    Ok(prepared) => Some(prepared),
                    Err(err) => {
                        fail_provider(err);
                        return;
                    }
                }
            } else {
                None
            };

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
            let host_name = host_str.trim_matches(['[', ']']).to_owned();
            let port = url.port_or_known_default().unwrap_or(80);
            let is_https = url.scheme() == "https";

            let proxy = is_https.then(|| (network.proxy)(&url)).flatten();
            let route = if let Some(proxy) = proxy {
                Route::Proxy(proxy)
            } else {
                let mut addresses = match host_name.parse::<IpAddr>() {
                    Ok(literal) => vec![literal],
                    Err(_) => (network.resolve)(&host_str),
                };
                if addresses.is_empty() {
                    fail_provider(AiError::with_detail(ErrorKind::Network, "host not found"));
                    return;
                }
                if !destination.key.is_empty()
                    && !is_https
                    && !host_str.eq_ignore_ascii_case("localhost")
                {
                    let local = (network.local_addresses)();
                    addresses.retain(|&address| key_safe_over_plain_http(address, &local));
                    if addresses.is_empty() {
                        fail_provider(AiError::new(ErrorKind::InsecureKey));
                        return;
                    }
                }
                Route::Direct(
                    addresses
                        .into_iter()
                        .map(|address| SocketAddr::new(unmap_ip(address), port))
                        .collect(),
                )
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

            let connected = match &route {
                Route::Proxy(proxy) => proxy.connect(&host_str, port, connect_timeout),
                Route::Direct(addresses) => {
                    connect_to_any(addresses, connect_timeout, &cancelled_worker)
                }
            };
            let tcp = match connected {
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
            let body_payload = match resolved_file {
                Some(file) => RequestBody::File(file),
                None => RequestBody::Inline(req_body),
            };
            let content_len = body_payload.total_len();
            let mut head_wire = Vec::with_capacity(512);
            let _ = write!(head_wire, "{method} {path_and_query} HTTP/1.1\r\n");
            let _ = write!(head_wire, "host: {host_header}\r\n");
            let _ = write!(head_wire, "connection: close\r\n");
            for (name, mut value) in final_headers {
                if value.contains(KEY_PLACEHOLDER) {
                    if destination.key.is_empty() {
                        continue;
                    }
                    value = value.replace(KEY_PLACEHOLDER, &destination.key);
                }
                let _ = write!(head_wire, "{name}: {value}\r\n");
            }
            if content_len > 0 || matches!(method.as_str(), "POST" | "PUT" | "PATCH") {
                let _ = write!(head_wire, "content-length: {content_len}\r\n");
            }
            head_wire.extend_from_slice(b"\r\n");

            let mut observer = destination.observer.as_ref().map(|f| f());
            let mut redactor = Redactor::new(destination.key.as_bytes().to_vec());

            let run_result = if is_https {
                match ServerName::try_from(host_name) {
                    Ok(server_name) => {
                        match ClientConnection::new(tls_client_config(), server_name) {
                            Ok(conn) => {
                                let mut tls = StreamOwned::new(conn, tcp);
                                drive_http_exchange(
                                    &mut tls,
                                    &head_wire,
                                    body_payload,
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
                    &head_wire,
                    body_payload,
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

struct BodyFileSpec {
    handle: String,
    offset: u64,
    length: Option<u64>,
    prefix: Vec<u8>,
    suffix: Vec<u8>,
}

struct PreparedBodyFile {
    file: File,
    offset: u64,
    length: u64,
    prefix: Vec<u8>,
    suffix: Vec<u8>,
}

enum RequestBody {
    Inline(Vec<u8>),
    File(PreparedBodyFile),
}

impl RequestBody {
    fn total_len(&self) -> u64 {
        match self {
            Self::Inline(bytes) => bytes.len() as u64,
            Self::File(f) => f.prefix.len() as u64 + f.length + f.suffix.len() as u64,
        }
    }
}

fn open_body_file_nofollow(path: &std::path::Path) -> std::io::Result<File> {
    let mut opts = fs::OpenOptions::new();
    opts.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        #[cfg(all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64",
                target_arch = "s390x"
            )
        ))]
        const NOFOLLOW_NONBLOCK: i32 = 0x20000 | 0x800;
        #[cfg(all(target_os = "linux", any(target_arch = "aarch64", target_arch = "arm")))]
        const NOFOLLOW_NONBLOCK: i32 = 0x8000 | 0x800;
        #[cfg(any(target_os = "macos", target_os = "ios", target_os = "freebsd"))]
        const NOFOLLOW_NONBLOCK: i32 = 0x0100 | 0x0004;
        #[cfg(not(any(
            all(
                target_os = "linux",
                any(
                    target_arch = "x86_64",
                    target_arch = "x86",
                    target_arch = "riscv64",
                    target_arch = "s390x",
                    target_arch = "aarch64",
                    target_arch = "arm"
                )
            ),
            target_os = "macos",
            target_os = "ios",
            target_os = "freebsd"
        )))]
        const NOFOLLOW_NONBLOCK: i32 = 0;

        if NOFOLLOW_NONBLOCK != 0 {
            opts.custom_flags(NOFOLLOW_NONBLOCK);
        }
    }
    opts.open(path)
}

fn prepare_streamed_body_file(
    resolver: &dyn Fn(&str) -> Result<ResolvedBodyFile, AiError>,
    spec: BodyFileSpec,
    max_upload_bytes: u64,
) -> Result<PreparedBodyFile, AiError> {
    if !is_valid_clip_id(&spec.handle) {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            "invalid bodyFileHandle",
        ));
    }
    let resolved = resolver(&spec.handle)?;
    let sym_meta = fs::symlink_metadata(&resolved.path)
        .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "clip file unavailable"))?;
    if sym_meta.file_type().is_symlink() || !sym_meta.file_type().is_file() {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            "bodyFileHandle must reference a regular confined file",
        ));
    }
    let actual_size = sym_meta.len();
    if actual_size > max_upload_bytes || resolved.size > max_upload_bytes {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            format!("bodyFileHandle size {actual_size} exceeds upload cap {max_upload_bytes}"),
        ));
    }
    if spec.offset > actual_size {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            "bodyFileOffset exceeds file size",
        ));
    }
    let available = actual_size - spec.offset;
    let length = spec.length.unwrap_or(available);
    if length > available {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            "bodyFileLength exceeds remaining file size",
        ));
    }
    let total = (spec.prefix.len() as u64)
        .checked_add(length)
        .and_then(|v| v.checked_add(spec.suffix.len() as u64))
        .ok_or_else(|| AiError::with_detail(ErrorKind::Rejected, "upload size overflow"))?;
    if total > max_upload_bytes {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            format!("upload size {total} exceeds cap {max_upload_bytes}"),
        ));
    }
    let mut file = open_body_file_nofollow(&resolved.path)
        .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "could not open clip file"))?;
    let opened_meta = file
        .metadata()
        .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "clip file metadata unavailable"))?;
    if !opened_meta.file_type().is_file() || opened_meta.len() < spec.offset + length {
        return Err(AiError::with_detail(
            ErrorKind::Rejected,
            "clip file changed during open",
        ));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt as _;
        if opened_meta.dev() != sym_meta.dev() || opened_meta.ino() != sym_meta.ino() {
            return Err(AiError::with_detail(
                ErrorKind::Rejected,
                "clip file replaced during open",
            ));
        }
    }
    if spec.offset > 0 {
        file.seek(SeekFrom::Start(spec.offset))
            .map_err(|_| AiError::with_detail(ErrorKind::Rejected, "clip file seek failed"))?;
    }
    Ok(PreparedBodyFile {
        file,
        offset: spec.offset,
        length,
        prefix: spec.prefix,
        suffix: spec.suffix,
    })
}

fn write_request_body<S: Write>(
    stream: &mut S,
    body: RequestBody,
    cancelled: &Arc<AtomicBool>,
    mask: &dyn Fn(&str) -> String,
) -> Result<(), AiError> {
    match body {
        RequestBody::Inline(bytes) => {
            if !bytes.is_empty() {
                stream
                    .write_all(&bytes)
                    .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
            }
            Ok(())
        }
        RequestBody::File(mut prepared) => {
            if !prepared.prefix.is_empty() {
                stream
                    .write_all(&prepared.prefix)
                    .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
            }
            let _ = prepared.offset;
            let mut remaining = prepared.length;
            let mut buf = [0u8; FILE_STREAM_CHUNK_BYTES];
            while remaining > 0 {
                if cancelled.load(Ordering::SeqCst) {
                    return Err(AiError::new(ErrorKind::Cancelled));
                }
                let to_read = (buf.len() as u64).min(remaining) as usize;
                let n = prepared
                    .file
                    .read(&mut buf[..to_read])
                    .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
                if n == 0 {
                    return Err(AiError::with_detail(
                        ErrorKind::Network,
                        "clip file ended unexpectedly during upload",
                    ));
                }
                stream
                    .write_all(&buf[..n])
                    .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
                remaining -= n as u64;
            }
            if !prepared.suffix.is_empty() {
                stream
                    .write_all(&prepared.suffix)
                    .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
            }
            Ok(())
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn drive_http_exchange<S: Read + Write>(
    stream: &mut S,
    request_head: &[u8],
    request_body: RequestBody,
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
    match request_body {
        RequestBody::Inline(bytes) => {
            let mut wire = Vec::with_capacity(request_head.len() + bytes.len());
            wire.extend_from_slice(request_head);
            wire.extend_from_slice(&bytes);
            stream
                .write_all(&wire)
                .and_then(|_| stream.flush())
                .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
        }
        body @ RequestBody::File(_) => {
            stream
                .write_all(request_head)
                .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
            write_request_body(stream, body, cancelled, &mask)?;
            stream
                .flush()
                .map_err(|e| AiError::with_detail(ErrorKind::Network, mask(&e.to_string())))?;
        }
    }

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
                Ok(0) => return Err(cut_off()),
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

fn cut_off() -> AiError {
    AiError::with_detail(
        ErrorKind::Network,
        "connection closed before the response ended",
    )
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
                return Err(cut_off());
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
                return Err(cut_off());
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
                return Err(cut_off());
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

    #[test]
    fn http_relay_key_travels_only_over_https_loopback_or_tailnet() {
        let base = Url::parse("http://198.51.100.20/v1").unwrap();
        let tb = base.clone();
        let net = RelayNetwork {
            resolve: Arc::new(|_| vec!["198.51.100.20".parse().unwrap()]),
            local_addresses: Arc::new(|| vec!["127.0.0.1".parse().unwrap()]),
            proxy: Arc::new(|_| None),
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

    #[test]
    fn a_proxy_gets_the_providers_name_and_never_the_key() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let proxy = SystemProxy::parse(&listener.local_addr().unwrap().to_string());
        let asked = thread::spawn(move || {
            let (mut stream, _) = listener.accept().unwrap();
            let mut head = Vec::new();
            while !head.ends_with(b"\r\n\r\n") {
                let mut byte = [0];
                stream.read_exact(&mut byte).unwrap();
                head.push(byte[0]);
            }
            stream
                .write_all(b"HTTP/1.1 503 Service Unavailable\r\n\r\n")
                .unwrap();
            String::from_utf8(head).unwrap()
        });
        let base = Url::parse("https://provider.example.invalid/v1").unwrap();
        let target = RelayTarget::new(base, "sk-secret");
        let net = RelayNetwork {
            proxy: Arc::new(move |_| proxy.clone()),
            ..RelayNetwork::system()
        };
        let relay = HttpRelay::new(Arc::new(move |_| Ok(target.clone())), net);
        let out = run_relay(
            &relay,
            json!({
                "stream": "proxied",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": "https://provider.example.invalid/v1/models",
                "headers": [["authorization", format!("Bearer {KEY_PLACEHOLDER}")]],
            }),
        );
        let (_, _, data) = out.result.expect_err("the proxy refused");
        assert_eq!(data["kind"], json!("network"));
        let asked = asked.join().unwrap();
        assert!(
            asked.starts_with("CONNECT provider.example.invalid:443 "),
            "{asked}"
        );
        assert!(!asked.contains("sk-secret"));
    }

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
            proxy: Arc::new(|_| None),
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

    #[test]
    fn http_relay_tries_the_next_address_when_one_refuses() {
        let (port, server) = spawn_one_shot_http(|_, mut stream| {
            let _ = stream.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok");
        });
        let base = Url::parse(&format!("http://localhost:{port}/v1")).unwrap();
        let target = RelayTarget::new(base.clone(), "sk-secret");
        let net = RelayNetwork {
            resolve: Arc::new(|_| vec!["::1".parse().unwrap(), "127.0.0.1".parse().unwrap()]),
            ..RelayNetwork::system()
        };
        let relay = HttpRelay::new(Arc::new(move |_| Ok(target.clone())), net);
        let out = run_relay(
            &relay,
            json!({
                "stream": "next",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/models"),
            }),
        );
        assert!(out.result.is_ok(), "{:?}", out.result);
        assert_eq!(out.body, b"ok");
        server.join().unwrap();
    }

    #[test]
    fn http_relay_starts_tls_with_an_ipv6_literal() {
        const TLS_HANDSHAKE_RECORD: u8 = 22;
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let first_byte = thread::spawn(move || {
            let mut byte = [0];
            let (mut stream, _) = listener.accept().unwrap();
            stream.read_exact(&mut byte).map(|()| byte[0])
        });
        let base = Url::parse(&format!("https://[::ffff:127.0.0.1]:{port}/v1")).unwrap();
        let target = RelayTarget::new(base.clone(), "");
        let net = RelayNetwork {
            proxy: Arc::new(|_| None),
            ..RelayNetwork::system()
        };
        let relay = HttpRelay::new(Arc::new(move |_| Ok(target.clone())), net);
        run_relay(
            &relay,
            json!({
                "stream": "v6",
                "target": { "kind": "provider", "id": "p" },
                "method": "GET",
                "url": format!("{base}/models"),
            }),
        );
        assert_eq!(first_byte.join().unwrap().unwrap(), TLS_HANDSHAKE_RECORD);
    }

    #[test]
    fn http_relay_reports_a_cut_off_body_as_a_network_error() {
        for answer in [
            "HTTP/1.1 200 OK\r\nContent-Length: 10\r\n\r\nhalf",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\na\r\nhalf",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhalf",
            "HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n4\r\nhalf\r\n",
        ] {
            let (port, server) = spawn_one_shot_http(move |_, mut stream| {
                let _ = stream.write_all(answer.as_bytes());
            });
            let base = Url::parse(&format!("http://127.0.0.1:{port}/v1")).unwrap();
            let target = RelayTarget::new(base.clone(), "");
            let relay = HttpRelay::with_system_network(Arc::new(move |_| Ok(target.clone())));
            let out = run_relay(
                &relay,
                json!({
                    "stream": "cut",
                    "target": { "kind": "provider", "id": "p" },
                    "method": "GET",
                    "url": format!("{base}/models"),
                }),
            );
            server.join().unwrap();
            let (_, _, data) = out.result.expect_err(answer);
            assert_eq!(data["kind"], json!("network"), "{answer:?}");
            assert_eq!(out.body, b"half");
        }
    }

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

    fn temp_clip_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-relay-clips-{tag}-{}-{n}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn spawn_one_shot_http_raw(
        handler: impl FnOnce(Vec<u8>, TcpStream) + Send + 'static,
    ) -> (u16, thread::JoinHandle<()>) {
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind");
        let port = listener.local_addr().unwrap().port();
        let handle = thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut buf = Vec::new();
                let mut tmp = [0u8; 8192];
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
                handler(buf, stream);
            }
        });
        (port, handle)
    }

    #[test]
    fn body_file_handle_streams_confined_clip_bytes_and_multipart_over_loopback() {
        use hikari_api::clip_store::ClipCommit;

        let dir = temp_clip_dir("stream");
        let store = ClipStore::with_limit(dir.clone(), 4 * 1024 * 1024);
        let payload: Vec<u8> = (0..(150 * 1024)).map(|i| (i % 251) as u8).collect();
        let meta = store
            .put_bytes(
                &payload,
                ClipCommit {
                    extension: "mp4".to_owned(),
                    mime_type: "video/mp4".to_owned(),
                    duration_ms: 4200,
                    renderer: Some("libass".to_owned()),
                    width: Some(1280),
                    height: Some(720),
                },
            )
            .unwrap();

        let (port, server) = spawn_one_shot_http_raw({
            let expected = payload.clone();
            move |req, mut stream| {
                let head_end = find_header_end(&req).unwrap();
                let head = String::from_utf8_lossy(&req[..head_end]);
                assert!(head.contains("POST /upload/v1beta/files?upload_id=u1 HTTP/1.1"));
                assert!(head.contains("x-goog-api-key: sk-gem-secret"));
                assert!(head.contains(&format!("content-length: {}", expected.len())));
                assert_eq!(&req[head_end..], expected.as_slice());
                let resp_body = r#"{"file":{"name":"files/abc","uri":"https://example.invalid/files/abc","state":"ACTIVE"}}"#;
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let mut gemini = crate::providers::preset_provider(Preset::Gemini, "gem", "Gemini");
        gemini.base_url = format!("http://127.0.0.1:{port}/v1beta");
        let target = relay_target_for_provider(&gemini, "sk-gem-secret".to_owned()).unwrap();
        let relay = HttpRelay::with_system_network(Arc::new(move |_| Ok(target.clone())))
            .with_clip_store(store.clone(), None);

        let out = run_relay(
            &relay,
            json!({
                "stream": "gem-upload",
                "target": { "kind": "provider", "id": "gem" },
                "method": "POST",
                "url": format!("http://127.0.0.1:{port}/upload/v1beta/files?upload_id=u1"),
                "headers": [
                    ["x-goog-api-key", KEY_PLACEHOLDER],
                    ["x-goog-upload-command", "upload, finalize"],
                ],
                "bodyFileHandle": meta.clip_id,
            }),
        );
        server.join().unwrap();
        assert!(out.result.is_ok(), "unexpected error: {:?}", out.result);
        assert_eq!(out.status, Some(200));
        assert!(String::from_utf8_lossy(&out.body).contains("files/abc"));

        let slice_prefix = b"--bnd\r\nContent-Disposition: form-data; name=\"file\"\r\n\r\n";
        let slice_suffix = b"\r\n--bnd--\r\n";
        let expected_slice = [
            slice_prefix.as_slice(),
            &payload[100..228],
            slice_suffix.as_slice(),
        ]
        .concat();
        let (port2, server2) = spawn_one_shot_http_raw(move |req, mut stream| {
            let head_end = find_header_end(&req).unwrap();
            assert_eq!(&req[head_end..], expected_slice.as_slice());
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 15\r\n\r\n{\"id\":\"file_1\"}");
        });
        let base2 = Url::parse(&format!("http://127.0.0.1:{port2}/v1")).unwrap();
        let relay2 = HttpRelay::with_system_network(Arc::new(move |_| {
            let mut t = RelayTarget::new(base2.clone(), "sk-openai");
            t.allow_body_file = true;
            Ok(t)
        }))
        .with_clip_store(store, None);
        let out2 = run_relay(
            &relay2,
            json!({
                "stream": "oa-mp",
                "target": { "kind": "provider", "id": "oa" },
                "method": "POST",
                "url": format!("http://127.0.0.1:{port2}/v1/files"),
                "headers": [["content-type", "multipart/form-data; boundary=bnd"]],
                "bodyFileHandle": meta.clip_id,
                "bodyFileOffset": 100,
                "bodyFileLength": 128,
                "bodyPrefix": hikari_base64::encode(slice_prefix),
                "bodySuffix": hikari_base64::encode(slice_suffix),
            }),
        );
        server2.join().unwrap();
        assert!(out2.result.is_ok(), "unexpected error: {:?}", out2.result);
        assert_eq!(out2.body, br#"{"id":"file_1"}"#);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn body_file_handle_rejects_raw_paths_traversal_symlinks_excluded_and_oversized() {
        use hikari_api::clip_store::ClipCommit;

        let dir = temp_clip_dir("security");
        let outside = temp_clip_dir("outside");
        let secret_file = outside.join("secret.mp4");
        fs::write(&secret_file, b"top-secret-bytes").unwrap();

        let store = ClipStore::with_limit(dir.clone(), 4096);
        let big = store
            .put_bytes(
                &[0x42u8; 256],
                ClipCommit {
                    extension: "wav".to_owned(),
                    mime_type: "audio/wav".to_owned(),
                    duration_ms: 1000,
                    renderer: None,
                    width: None,
                    height: None,
                },
            )
            .unwrap();

        let base = Url::parse("http://127.0.0.1:1/v1").unwrap();
        let base_c = base.clone();
        let relay = HttpRelay::with_system_network(Arc::new(move |_| {
            let mut t = RelayTarget::new(base_c.clone(), "sk-test");
            t.allow_body_file = true;
            Ok(t)
        }))
        .with_max_upload_bytes(128)
        .with_clip_store(store.clone(), None);

        for bad_handle in [
            "/etc/passwd",
            "../outside/secret.mp4",
            "sub/deadbeef1234",
            "deadbeef.mp4",
            "-badhandle1234",
            "short",
            "missingclip12345",
        ] {
            let out = run_relay(
                &relay,
                json!({
                    "stream": "bad",
                    "target": { "kind": "provider", "id": "p" },
                    "method": "POST",
                    "url": "http://127.0.0.1:1/v1/files",
                    "bodyFileHandle": bad_handle,
                }),
            );
            let (code, _, data) = out.result.expect_err(&format!("must reject {bad_handle}"));
            assert_eq!(code, rpc::PROVIDER_FAILED);
            assert_eq!(data["kind"], json!("rejected"), "handle={bad_handle}");
        }

        let oversized = run_relay(
            &relay,
            json!({
                "stream": "big",
                "target": { "kind": "provider", "id": "p" },
                "method": "POST",
                "url": "http://127.0.0.1:1/v1/files",
                "bodyFileHandle": big.clip_id,
            }),
        );
        assert_eq!(oversized.result.unwrap_err().2["kind"], json!("rejected"));

        let combined = run_relay(
            &relay,
            json!({
                "stream": "both",
                "target": { "kind": "provider", "id": "p" },
                "method": "POST",
                "url": "http://127.0.0.1:1/v1/files",
                "body": hikari_base64::encode(b"abc"),
                "bodyFileHandle": big.clip_id,
            }),
        );
        assert_eq!(combined.result.unwrap_err().0, rpc::INVALID_PARAMS);

        #[cfg(unix)]
        {
            use hikari_api::clip_store::{CLIP_URI_PREFIX, ClipMetadata};
            use std::os::unix::fs::symlink;
            let sym_id = "symclip012345678";
            let meta = ClipMetadata {
                clip_id: sym_id.to_owned(),
                uri: format!("{CLIP_URI_PREFIX}{sym_id}"),
                mime_type: "video/mp4".to_owned(),
                extension: "mp4".to_owned(),
                duration_ms: 1000,
                bytes: 16,
                renderer: None,
                width: None,
                height: None,
                created_at_ms: 1,
                last_accessed_ms: 1,
            };
            fs::write(
                dir.join(format!("{sym_id}.meta.json")),
                serde_json::to_vec(&meta).unwrap(),
            )
            .unwrap();
            symlink(&secret_file, dir.join(format!("{sym_id}.mp4"))).unwrap();

            let sym_out = run_relay(
                &relay,
                json!({
                    "stream": "sym",
                    "target": { "kind": "provider", "id": "p" },
                    "method": "POST",
                    "url": "http://127.0.0.1:1/v1/files",
                    "bodyFileHandle": sym_id,
                }),
            );
            assert_eq!(sym_out.result.unwrap_err().2["kind"], json!("rejected"));
        }

        let small = store
            .put_bytes(
                b"ok",
                ClipCommit {
                    extension: "wav".to_owned(),
                    mime_type: "audio/wav".to_owned(),
                    duration_ms: 100,
                    renderer: None,
                    width: None,
                    height: None,
                },
            )
            .unwrap();
        let base_ex = base.clone();
        let excluded_relay = HttpRelay::with_system_network(Arc::new(move |_| {
            let mut t = RelayTarget::new(base_ex.clone(), "sk-test");
            t.allow_body_file = true;
            Ok(t)
        }))
        .with_clip_store(store, Some(Arc::new(|| vec!["*.wav".to_owned()])));
        let ex_out = run_relay(
            &excluded_relay,
            json!({
                "stream": "ex",
                "target": { "kind": "provider", "id": "p" },
                "method": "POST",
                "url": "http://127.0.0.1:1/v1/files",
                "bodyFileHandle": small.clip_id,
            }),
        );
        assert_eq!(ex_out.result.unwrap_err().2["kind"], json!("rejected"));

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&outside);
    }

    #[test]
    fn relay_blocks_raw_dot_segments_narrowed_upload_prefix_methods_and_non_provider_targets() {
        use hikari_api::clip_store::ClipCommit;

        let dir = temp_clip_dir("adr0029");
        let store = ClipStore::with_limit(dir.clone(), 4096);
        let clip = store
            .put_bytes(
                b"clip-bytes",
                ClipCommit {
                    extension: "mp4".to_owned(),
                    mime_type: "video/mp4".to_owned(),
                    duration_ms: 500,
                    renderer: None,
                    width: None,
                    height: None,
                },
            )
            .unwrap();

        let mut gemini = crate::providers::preset_provider(Preset::Gemini, "gem", "Gemini");
        gemini.base_url = "http://127.0.0.1:1/v1beta".to_owned();
        let gem_target = relay_target_for_provider(&gemini, "sk-gem".to_owned()).unwrap();
        let gem_relay = HttpRelay::with_system_network(Arc::new(move |_| Ok(gem_target.clone())))
            .with_clip_store(store.clone(), None);

        for bad_url in [
            "http://127.0.0.1:1/upload/v1beta/../v1beta/files",
            "http://127.0.0.1:1/v1beta/./models",
            "http://127.0.0.1:1/v1beta\\..\\v1beta/models",
            "http://127.0.0.1:1/upload/v1beta/other",
        ] {
            let out = run_relay(
                &gem_relay,
                json!({
                    "stream": "trav",
                    "target": { "kind": "provider", "id": "gem" },
                    "method": "POST",
                    "url": bad_url,
                    "bodyFileHandle": clip.clip_id,
                }),
            );
            let (code, _, data) = out.result.expect_err(&format!("must reject {bad_url}"));
            assert_eq!(code, rpc::PROVIDER_FAILED);
            assert_eq!(data["kind"], json!("rejected"), "url={bad_url}");
        }

        for disallowed_method in ["GET", "HEAD", "DELETE"] {
            let out = run_relay(
                &gem_relay,
                json!({
                    "stream": "meth",
                    "target": { "kind": "provider", "id": "gem" },
                    "method": disallowed_method,
                    "url": "http://127.0.0.1:1/upload/v1beta/files",
                    "bodyFileHandle": clip.clip_id,
                }),
            );
            assert_eq!(
                out.result.unwrap_err().2["kind"],
                json!("rejected"),
                "method={disallowed_method}"
            );
        }

        let reg = Url::parse("http://127.0.0.1:1").unwrap();
        let search_keys = Arc::new(Mutex::new(SearchKeys::new(MemKeys::default())));
        let targets = with_search_targets(
            with_registry_targets(
                Arc::new(|_| Err(AiError::with_detail(ErrorKind::Rejected, "unknown"))),
                reg.clone(),
            ),
            search_keys,
            Arc::new(|_| {
                Some(SearchAccess {
                    typed_key: Some("sk-search".to_owned()),
                })
            }),
        );
        let non_provider_relay =
            HttpRelay::with_system_network(targets).with_clip_store(store, None);

        let npm_get = run_relay(
            &non_provider_relay,
            json!({
                "stream": "npm-exfil",
                "target": { "kind": "npm" },
                "method": "GET",
                "url": format!("{reg}/pkg"),
                "bodyFileHandle": clip.clip_id,
            }),
        );
        assert_eq!(npm_get.result.unwrap_err().2["kind"], json!("rejected"));

        let search_post = run_relay(
            &non_provider_relay,
            json!({
                "stream": "search-exfil",
                "target": { "kind": "search", "id": "brave" },
                "method": "POST",
                "url": "https://api.search.brave.com/res/v1/web/search",
                "bodyFileHandle": clip.clip_id,
            }),
        );
        assert_eq!(search_post.result.unwrap_err().2["kind"], json!("rejected"));

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(unix)]
    #[test]
    fn open_body_file_nofollow_rejects_symlinks_and_fifos_without_blocking() {
        use std::os::unix::fs::symlink;
        use std::process::Command;

        let dir = temp_clip_dir("nofollow");
        let target = dir.join("real.mp4");
        fs::write(&target, b"regular-video").unwrap();
        let link = dir.join("link.mp4");
        symlink(&target, &link).unwrap();

        let fifo = dir.join("pipe.mp4");
        let status = Command::new("mkfifo")
            .arg(&fifo)
            .status()
            .expect("mkfifo available on unix");
        assert!(status.success());

        assert!(open_body_file_nofollow(&link).is_err());

        let fifo_opened = open_body_file_nofollow(&fifo);
        if let Ok(file) = fifo_opened {
            assert!(!file.metadata().unwrap().file_type().is_file());
        }

        let fifo_resolver: BodyFileResolver = Arc::new({
            let fifo = fifo.clone();
            move |_| {
                Ok(ResolvedBodyFile {
                    path: fifo.clone(),
                    size: 0,
                })
            }
        });
        let err = prepare_streamed_body_file(
            fifo_resolver.as_ref(),
            BodyFileSpec {
                handle: "validclip1234567".to_owned(),
                offset: 0,
                length: None,
                prefix: Vec::new(),
                suffix: Vec::new(),
            },
            1024,
        )
        .err()
        .expect("FIFO must be rejected");
        assert_eq!(err.kind, ErrorKind::Rejected);

        let _ = fs::remove_dir_all(&dir);
    }
}
