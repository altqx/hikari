pub mod engine;
pub mod history;
pub mod kinds;
pub mod merge;
pub mod plugins;
pub mod workflows;

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::error::AccountError;

pub use engine::{
    KindSyncOutcome, KindSyncState, ManifestCloudStyles, ManifestResource, SyncCycleReport,
    SyncEngine, SyncManifest, SyncPreferences, SyncState,
};
pub use history::{
    HistoryList, HistorySnapshot, HistoryVersion, ResetSyncResponse, fetch_history_version,
    list_history, reset_sync,
};
pub use kinds::{
    LayoutsSyncKind, PresetsSyncKind, SettingsSyncKind, ShortcutsSyncKind,
    SnippetsAndNodesSyncKind, StyleCataloguesSyncKind, default_sync_kinds,
};
pub use merge::{
    ConflictChoice, ConflictResolution, MergeOutcome, MergePolicy, SyncConflict, SyncConflictEntry,
    apply_conflict_resolution, build_local_payload, build_local_payload_with, merge_payloads,
};
pub use plugins::PluginsSyncKind;
pub use workflows::{
    AI_WORKFLOWS_PRESET_CATEGORY, MAX_WORKFLOW_SYNC_BYTES, sanitize_workflow_template_value,
};

pub const SYNC_SCHEMA_VERSION: u32 = 1;
pub const HISTORY_LIMIT: usize = 20;
pub const SCALAR_CONFLICT_WINDOW_SECS: u64 = 60;
pub const TOMBSTONE_TTL_SECS: u64 = 30 * 24 * 60 * 60;
pub const MAX_RETRY_412: usize = 3;
pub const MAX_PRESET_BYTES: usize = 256 * 1024;

/// Identifier for one synced user-data kind (`docs/accounts.md` §3.3).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SyncKindId {
    Settings,
    Shortcuts,
    Layouts,
    SnippetsAndNodes,
    Presets,
    StyleCatalogues,
    Plugins,
}

impl SyncKindId {
    pub const ALL: [Self; 7] = [
        Self::Settings,
        Self::Shortcuts,
        Self::Layouts,
        Self::SnippetsAndNodes,
        Self::Presets,
        Self::StyleCatalogues,
        Self::Plugins,
    ];

    pub const STREAM_C: [Self; 6] = [
        Self::Settings,
        Self::Shortcuts,
        Self::Layouts,
        Self::SnippetsAndNodes,
        Self::Presets,
        Self::StyleCatalogues,
    ];

    pub const fn api_name(self) -> &'static str {
        match self {
            Self::Settings => "settings",
            Self::Shortcuts => "shortcuts",
            Self::Layouts => "layouts",
            Self::SnippetsAndNodes => "snippets_and_nodes",
            Self::Presets => "presets",
            Self::StyleCatalogues => "style_catalogues",
            Self::Plugins => "plugins",
        }
    }

    pub fn from_api_name(name: &str) -> Option<Self> {
        match name {
            "settings" => Some(Self::Settings),
            "shortcuts" => Some(Self::Shortcuts),
            "layouts" => Some(Self::Layouts),
            "snippets_and_nodes" => Some(Self::SnippetsAndNodes),
            "presets" => Some(Self::Presets),
            "style_catalogues" => Some(Self::StyleCatalogues),
            "plugins" => Some(Self::Plugins),
            _ => None,
        }
    }

    pub const fn merge_policy(self) -> MergePolicy {
        match self {
            Self::Settings | Self::Shortcuts => MergePolicy::Scalar,
            Self::Layouts
            | Self::SnippetsAndNodes
            | Self::Presets
            | Self::StyleCatalogues
            | Self::Plugins => MergePolicy::Composite,
        }
    }
}

/// One keyed entry inside a [`SyncPayload`].
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncEntry {
    pub value: Value,
    pub updated_at: u64,
    #[serde(default)]
    pub deleted: bool,
}

impl SyncEntry {
    pub fn active(value: Value, updated_at: u64) -> Self {
        Self {
            value,
            updated_at,
            deleted: false,
        }
    }

    pub fn tombstone(updated_at: u64) -> Self {
        Self {
            value: Value::Null,
            updated_at,
            deleted: true,
        }
    }

    pub fn same_content(&self, other: &Self) -> bool {
        self.deleted == other.deleted && (self.deleted || self.value == other.value)
    }
}

/// Common wire envelope shared by all synced resource kinds (`docs/accounts.md` §4.1).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SyncPayload {
    pub schema_version: u32,
    #[serde(default)]
    pub entries: BTreeMap<String, SyncEntry>,
}

impl Default for SyncPayload {
    fn default() -> Self {
        Self {
            schema_version: SYNC_SCHEMA_VERSION,
            entries: BTreeMap::new(),
        }
    }
}

impl SyncPayload {
    pub fn new(entries: BTreeMap<String, SyncEntry>) -> Self {
        Self {
            schema_version: SYNC_SCHEMA_VERSION,
            entries,
        }
    }

    /// Removes deletion tombstones older than [`TOMBSTONE_TTL_SECS`].
    pub fn prune_tombstones(&mut self, now: u64) {
        self.entries.retain(|_, entry| {
            !entry.deleted || now.saturating_sub(entry.updated_at) <= TOMBSTONE_TTL_SECS
        });
    }

    /// Compares logical active/deleted entry contents, ignoring timestamps.
    pub fn same_content(&self, other: &Self) -> bool {
        for (key, lhs) in &self.entries {
            if !entry_content_eq(Some(lhs), other.entries.get(key)) {
                return false;
            }
        }
        for (key, rhs) in &other.entries {
            if !self.entries.contains_key(key) && !entry_content_eq(None, Some(rhs)) {
                return false;
            }
        }
        true
    }

    /// Returns only active (non-deleted) values.
    pub fn active_values(&self) -> BTreeMap<String, Value> {
        self.entries
            .iter()
            .filter(|(_, e)| !e.deleted)
            .map(|(k, e)| (k.clone(), e.value.clone()))
            .collect()
    }
}

pub(crate) fn entry_content_eq(lhs: Option<&SyncEntry>, rhs: Option<&SyncEntry>) -> bool {
    match (lhs, rhs) {
        (None, None) => true,
        (Some(a), None) | (None, Some(a)) => a.deleted,
        (Some(a), Some(b)) => a.same_content(b),
    }
}

/// Extensible adapter contract implemented by every syncable data kind, including Stream (e) Plugin Sync.
pub trait SyncKind: Send + Sync {
    fn kind_id(&self) -> SyncKindId;

    fn merge_policy(&self) -> MergePolicy {
        self.kind_id().merge_policy()
    }

    /// Reads current local entries for this kind, excluding any never-sync keys or secrets.
    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError>;

    /// Drops disallowed keys, strips machine-local trust flags, and enforces payload limits on remote data.
    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        payload.clone()
    }

    /// Whether an unknown key already present in the last-sync baseline should be preserved instead of tombstoned.
    fn preserves_unknown_base_key(&self, _key: &str) -> bool {
        false
    }

    /// Applies the merged payload atomically to local storage without disturbing non-synced local state.
    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError>;

    /// Clears auxiliary per-machine sync state on sign-out or Reset sync without altering local user files.
    fn on_clear_sync_state(&self) {}
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashMap};
    use std::fs;
    use std::io::{Read as _, Write as _};
    use std::net::{SocketAddr, TcpListener, TcpStream};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::Duration;

    use hikari_seams::{CredentialStore, ServiceError};
    use hikari_settings::{
        AutomationHotkey, Defaults, FileStorage, SettingValue, SettingsStorage as _, find_setting,
    };
    use serde_json::{Value, json};

    use super::*;
    use crate::{
        AccountClient, AccountClientConfig, AccountProfile, LocalAccountStore, SessionTokens,
        SyncBadgeStatus, normalize_etag,
    };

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

    #[derive(Clone)]
    struct StoredVersion {
        version_id: String,
        etag: String,
        created_at: u64,
        body: Vec<u8>,
    }

    struct MockSyncState {
        sync_epoch: String,
        epoch_seq: u64,
        manifest_seq: u64,
        version_seq: u64,
        resources: BTreeMap<String, Vec<StoredVersion>>,
        inject_conflict_once: Option<(String, Vec<u8>)>,
        inject_error_once: Option<(String, String, u16)>,
        during_next_put: Option<Box<dyn FnOnce() + Send>>,
        request_count: usize,
    }

    impl MockSyncState {
        fn new() -> Self {
            Self {
                sync_epoch: "epoch-1".to_owned(),
                epoch_seq: 1,
                manifest_seq: 1,
                version_seq: 0,
                resources: BTreeMap::new(),
                inject_conflict_once: None,
                inject_error_once: None,
                during_next_put: None,
                request_count: 0,
            }
        }

        fn next_version(&mut self, body: Vec<u8>) -> StoredVersion {
            self.version_seq += 1;
            self.manifest_seq += 1;
            let seq = self.version_seq;
            StoredVersion {
                version_id: format!("v{seq:04}"),
                etag: format!("etag-{seq:04}"),
                created_at: 1_766_678_000 + seq * 10,
                body,
            }
        }
    }

    struct MockSyncServer {
        addr: SocketAddr,
        base_url: String,
        state: Arc<Mutex<MockSyncState>>,
        stop: Arc<AtomicBool>,
        handle: Option<thread::JoinHandle<()>>,
    }

    impl MockSyncServer {
        fn start() -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            let addr = listener.local_addr().unwrap();
            let state = Arc::new(Mutex::new(MockSyncState::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let state_ref = Arc::clone(&state);
            let stop_ref = Arc::clone(&stop);

            let handle = thread::spawn(move || {
                while let Ok((mut stream, _)) = listener.accept() {
                    if stop_ref.load(Ordering::Acquire) {
                        break;
                    }
                    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
                    handle_http(&mut stream, &state_ref);
                }
            });

            Self {
                addr,
                base_url: format!("http://{addr}"),
                state,
                stop,
                handle: Some(handle),
            }
        }

        fn seed_resource(&self, kind: &str, payload: &SyncPayload) -> String {
            let mut st = self.state.lock().unwrap();
            let ver = st.next_version(serde_json::to_vec(payload).unwrap());
            let etag = ver.etag.clone();
            let list = st.resources.entry(kind.to_owned()).or_default();
            list.insert(0, ver);
            list.truncate(HISTORY_LIMIT);
            etag
        }

        fn inject_concurrent_write_before_next_put(&self, kind: &str, payload: &SyncPayload) {
            let mut st = self.state.lock().unwrap();
            st.inject_conflict_once = Some((kind.to_owned(), serde_json::to_vec(payload).unwrap()));
        }

        fn inject_error_once(&self, method: &str, path: &str, status: u16) {
            let mut st = self.state.lock().unwrap();
            st.inject_error_once = Some((method.to_owned(), path.to_owned(), status));
        }

        fn run_during_next_put(&self, action: impl FnOnce() + Send + 'static) {
            self.state.lock().unwrap().during_next_put = Some(Box::new(action));
        }

        fn latest_payload(&self, kind: &str) -> Option<SyncPayload> {
            let st = self.state.lock().unwrap();
            let latest = st.resources.get(kind)?.first()?;
            serde_json::from_slice(&latest.body).ok()
        }

        fn request_count(&self) -> usize {
            self.state.lock().unwrap().request_count
        }
    }

    impl Drop for MockSyncServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Release);
            let _ = TcpStream::connect(self.addr);
            if let Some(handle) = self.handle.take() {
                let _ = handle.join();
            }
        }
    }

    fn handle_http(stream: &mut TcpStream, state: &Arc<Mutex<MockSyncState>>) {
        let mut buf = Vec::new();
        let mut tmp = [0u8; 2048];
        let head_end = loop {
            let Ok(n) = stream.read(&mut tmp) else {
                return;
            };
            if n == 0 {
                return;
            }
            buf.extend_from_slice(&tmp[..n]);
            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                break pos + 4;
            }
        };
        let mut parsed_headers = [httparse::EMPTY_HEADER; 32];
        let mut req = httparse::Request::new(&mut parsed_headers);
        if !matches!(
            req.parse(&buf[..head_end]),
            Ok(httparse::Status::Complete(_))
        ) {
            return;
        }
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
            let Ok(n) = stream.read(&mut tmp) else {
                return;
            };
            if n == 0 {
                break;
            }
            body.extend_from_slice(&tmp[..n]);
        }
        body.truncate(content_len);

        let (status, resp_headers, resp_body) =
            dispatch_sync_request(&method, &path, &headers, body, state);
        let mut out = format!(
            "HTTP/1.1 {status} OK\r\nContent-Length: {}\r\nConnection: close\r\n",
            resp_body.len()
        );
        for (k, v) in resp_headers {
            out.push_str(&format!("{k}: {v}\r\n"));
        }
        out.push_str("\r\n");
        let _ = stream.write_all(out.as_bytes());
        let _ = stream.write_all(&resp_body);
        let _ = stream.flush();
    }

    fn dispatch_sync_request(
        method: &str,
        path: &str,
        headers: &HashMap<String, String>,
        body: Vec<u8>,
        state: &Arc<Mutex<MockSyncState>>,
    ) -> (u16, Vec<(&'static str, String)>, Vec<u8>) {
        let mut st = state.lock().unwrap();
        st.request_count += 1;

        if let Some((err_method, err_path, status)) = st.inject_error_once.take() {
            if err_method == method && err_path == path {
                return (
                    status,
                    vec![("Content-Type", "application/json".to_owned())],
                    serde_json::to_vec(&json!({
                        "error": { "code": "injected_error", "message": "injected failure" }
                    }))
                    .unwrap(),
                );
            }
            st.inject_error_once = Some((err_method, err_path, status));
        }

        if method == "GET" && path == "/v1/sync/manifest" {
            let etag = format!("manifest-{}", st.manifest_seq);
            if headers
                .get("if-none-match")
                .is_some_and(|v| normalize_etag(v) == etag)
            {
                return (304, vec![], Vec::new());
            }
            let mut resources = BTreeMap::new();
            for (kind, versions) in &st.resources {
                if let Some(latest) = versions.first() {
                    resources.insert(
                        kind.clone(),
                        json!({
                            "etag": latest.etag,
                            "version_id": latest.version_id,
                            "updated_at": latest.created_at,
                            "bytes": latest.body.len(),
                        }),
                    );
                }
            }
            let payload = serde_json::to_vec(&json!({
                "sync_epoch": st.sync_epoch,
                "resources": resources,
            }))
            .unwrap();
            return (
                200,
                vec![
                    ("Content-Type", "application/json".to_owned()),
                    ("ETag", format!("\"{etag}\"")),
                ],
                payload,
            );
        }

        if method == "POST" && path == "/v1/sync/reset" {
            let req_json: Value = serde_json::from_slice(&body).unwrap_or(Value::Null);
            let kinds = req_json.get("kinds").and_then(Value::as_array).map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::to_owned))
                    .collect::<Vec<_>>()
            });
            match kinds {
                Some(list) if !list.is_empty() => {
                    for k in list {
                        st.resources.remove(&k);
                    }
                }
                _ => {
                    st.resources.clear();
                    st.epoch_seq += 1;
                    st.sync_epoch = format!("epoch-{}", st.epoch_seq);
                }
            }
            st.manifest_seq += 1;
            let payload = serde_json::to_vec(&json!({ "sync_epoch": st.sync_epoch })).unwrap();
            return (
                200,
                vec![("Content-Type", "application/json".to_owned())],
                payload,
            );
        }

        if let Some(rest) = path.strip_prefix("/v1/sync/resources/") {
            let segments: Vec<&str> = rest.split('/').collect();
            match (method, segments.as_slice()) {
                ("GET", [kind, "latest"]) => {
                    let Some(latest) = st.resources.get(*kind).and_then(|v| v.first()) else {
                        return (
                            404,
                            vec![],
                            serde_json::to_vec(&json!({
                                "error": { "code": "not_found", "message": "not found" }
                            }))
                            .unwrap(),
                        );
                    };
                    return (
                        200,
                        vec![
                            ("Content-Type", "application/json".to_owned()),
                            ("ETag", format!("\"{}\"", latest.etag)),
                            ("X-Hikari-Version-Id", latest.version_id.clone()),
                        ],
                        latest.body.clone(),
                    );
                }
                ("PUT", [kind]) => {
                    if let Some(action) = st.during_next_put.take() {
                        action();
                    }
                    if let Some((inject_kind, inject_body)) = st.inject_conflict_once.take() {
                        if inject_kind == *kind {
                            let ver = st.next_version(inject_body);
                            let list = st.resources.entry(inject_kind).or_default();
                            list.insert(0, ver);
                            list.truncate(HISTORY_LIMIT);
                        } else {
                            st.inject_conflict_once = Some((inject_kind, inject_body));
                        }
                    }

                    let current_etag = st
                        .resources
                        .get(*kind)
                        .and_then(|v| v.first())
                        .map(|v| v.etag.clone());
                    let if_match = headers.get("if-match").map(|v| normalize_etag(v));
                    let if_none_match = headers.get("if-none-match").map(String::as_str);

                    let ok = match (if_match.as_deref(), if_none_match, current_etag.as_deref()) {
                        (None, Some("*"), None) => true,
                        (Some(expected), _, Some(actual)) => expected == actual,
                        (None, None, _) => {
                            return (
                                428,
                                vec![],
                                serde_json::to_vec(&json!({
                                    "error": { "code": "precondition_required", "message": "missing precondition" }
                                }))
                                .unwrap(),
                            );
                        }
                        _ => false,
                    };
                    if !ok {
                        let cur = current_etag.unwrap_or_default();
                        return (
                            412,
                            vec![("ETag", format!("\"{cur}\""))],
                            serde_json::to_vec(&json!({
                                "error": {
                                    "code": "precondition_failed",
                                    "message": "changed elsewhere",
                                    "current_etag": cur,
                                }
                            }))
                            .unwrap(),
                        );
                    }

                    let ver = st.next_version(body);
                    let resp_body = serde_json::to_vec(&json!({
                        "etag": ver.etag,
                        "version_id": ver.version_id,
                        "updated_at": ver.created_at,
                        "bytes": ver.body.len(),
                    }))
                    .unwrap();
                    let resp_headers = vec![
                        ("Content-Type", "application/json".to_owned()),
                        ("ETag", format!("\"{}\"", ver.etag)),
                        ("X-Hikari-Version-Id", ver.version_id.clone()),
                    ];
                    let list = st.resources.entry((*kind).to_owned()).or_default();
                    list.insert(0, ver);
                    list.truncate(HISTORY_LIMIT);
                    return (200, resp_headers, resp_body);
                }
                ("GET", [kind, "history"]) => {
                    let versions: Vec<Value> = st
                        .resources
                        .get(*kind)
                        .into_iter()
                        .flatten()
                        .map(|v| {
                            json!({
                                "version_id": v.version_id,
                                "etag": v.etag,
                                "created_at": v.created_at,
                                "bytes": v.body.len(),
                            })
                        })
                        .collect();
                    return (
                        200,
                        vec![("Content-Type", "application/json".to_owned())],
                        serde_json::to_vec(&json!({ "kind": kind, "versions": versions })).unwrap(),
                    );
                }
                ("GET", [kind, "history", version_id]) => {
                    let found = st
                        .resources
                        .get(*kind)
                        .and_then(|list| list.iter().find(|v| v.version_id == *version_id));
                    let Some(ver) = found else {
                        return (
                            404,
                            vec![],
                            serde_json::to_vec(&json!({
                                "error": { "code": "not_found", "message": "version not found" }
                            }))
                            .unwrap(),
                        );
                    };
                    return (
                        200,
                        vec![
                            ("Content-Type", "application/json".to_owned()),
                            ("ETag", format!("\"{}\"", ver.etag)),
                            ("X-Hikari-Version-Id", ver.version_id.clone()),
                        ],
                        ver.body.clone(),
                    );
                }
                _ => {}
            }
        }

        (
            404,
            vec![],
            serde_json::to_vec(&json!({ "error": { "code": "not_found", "message": "unknown" } }))
                .unwrap(),
        )
    }

    fn make_client(base_url: &str) -> Arc<AccountClient> {
        let store = Arc::new(LocalAccountStore::new(Arc::new(MemoryKeyring::default())));
        let profile = AccountProfile {
            id: "acc-sync".to_owned(),
            github_login: "octocat".to_owned(),
            display_name: Some("Octocat".to_owned()),
            avatar_url: None,
            created_at: 1,
        };
        store
            .save_session(&SessionTokens::new(
                "hka_sync_token".to_owned(),
                "hkr_sync_refresh".to_owned(),
                3600,
                profile,
            ))
            .unwrap();
        Arc::new(
            AccountClient::new(AccountClientConfig::with_base_url(base_url, "0.1.0"), store)
                .unwrap(),
        )
    }

    fn temp_dir(label: &str) -> PathBuf {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "hikari-sync-test-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn build_engine(
        base_url: &str,
        user_dir: &Path,
        cache_dir: &Path,
        clock: Arc<AtomicU64>,
    ) -> SyncEngine {
        let client = make_client(base_url);
        let mut engine = SyncEngine::new(client, cache_dir)
            .with_clock(Arc::new(move || clock.load(Ordering::Relaxed)));
        for adapter in default_sync_kinds(user_dir.to_path_buf()) {
            engine.register_kind(adapter);
        }
        engine
    }

    #[test]
    fn opt_in_upload_excludes_never_sync_and_roundtrips_all_six_kinds() {
        let server = MockSyncServer::start();
        let machine_a = temp_dir("optin-a");
        let cache_a = temp_dir("optin-cache-a");
        let machine_b = temp_dir("optin-b");
        let cache_b = temp_dir("optin-cache-b");
        let clock = Arc::new(AtomicU64::new(1_766_700_000));

        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("light".to_owned()),
        );
        fs_a.write(
            find_setting("trust.folders").unwrap(),
            SettingValue::List(vec!["/secret/trusted/project".to_owned()]),
        );
        fs_a.write(
            find_setting("trust.hssLua").unwrap(),
            SettingValue::List(vec!["approved-lua".to_owned()]),
        );
        fs_a.write(
            find_setting("privacy.usageDataId").unwrap(),
            SettingValue::Text("telemetry-machine-id-999".to_owned()),
        );
        fs_a.write(
            find_setting("audio.outputDevice").unwrap(),
            SettingValue::Text("ALSA-Local-DAC".to_owned()),
        );
        fs_a.write(
            find_setting("scm.gitPath").unwrap(),
            SettingValue::Text("/opt/local/git".to_owned()),
        );
        fs_a.write(find_setting("ai.off").unwrap(), SettingValue::Bool(false));
        fs_a.write(
            find_setting("recent.subtitles").unwrap(),
            SettingValue::List(vec!["/private/ep01.ass".to_owned()]),
        );
        fs_a.set_hotkey_override("global", "file.save", "Ctrl+Alt+S");
        fs_a.set_automation_hotkeys(&[AutomationHotkey {
            id: "macro-1".to_owned(),
            shortcut: "Ctrl+Shift+M".to_owned(),
            window: "grid".to_owned(),
            name: "Clean Tags".to_owned(),
            script_sha256: "deadbeef".to_owned(),
        }]);
        assert!(fs_a.flush());

        fs::write(
            machine_a.join("layouts.json"),
            serde_json::to_vec_pretty(&json!({
                "schema": 1,
                "layouts": [{ "name": "Typeset", "arrangement": { "preset": "typesetting" } }]
            }))
            .unwrap(),
        )
        .unwrap();

        fs::write(
            machine_a.join("snippets.toml"),
            "version = 1\n\nfade = \"{\\\\fad(200,200)}\"\n",
        )
        .unwrap();
        fs::create_dir_all(machine_a.join("node-effects")).unwrap();
        fs::write(
            machine_a.join("node-effects/glow.json"),
            serde_json::to_vec_pretty(&json!({
                "nodes": [{ "kind": "lua.script", "lua_code": "return line" }],
                "lua_approved": true
            }))
            .unwrap(),
        )
        .unwrap();

        fs::create_dir_all(machine_a.join("presets/karaoke")).unwrap();
        fs::write(
            machine_a.join("presets/karaoke/bounce.json"),
            r#"{"amplitude":12}"#,
        )
        .unwrap();

        fs::create_dir_all(machine_a.join("catalogs")).unwrap();
        fs::write(
            machine_a.join("catalogs/Anime.sty"),
            b"\xEF\xBB\xBFStyle: OP,Noto Sans JP,48,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,1,2,1,2,20,20,20,1\r\n",
        )
        .unwrap();

        let mut engine_a = build_engine(&server.base_url, &machine_a, &cache_a, Arc::clone(&clock));
        assert!(engine_a.needs_opt_in_prompt());
        assert_eq!(engine_a.badge_status(), SyncBadgeStatus::Off);

        let before = engine_a.sync_now().unwrap();
        assert!(before.outcomes.is_empty());
        assert_eq!(server.request_count(), 0);

        engine_a
            .complete_opt_in(true, SyncKindId::ALL.into_iter().collect())
            .unwrap();
        assert!(!engine_a.needs_opt_in_prompt());
        let first = engine_a.sync_now().unwrap();
        for kind in SyncKindId::STREAM_C {
            assert!(
                matches!(
                    first.outcomes.get(&kind),
                    Some(KindSyncOutcome::Pushed { .. })
                ),
                "expected first push for {kind:?}, got {:?}",
                first.outcomes.get(&kind)
            );
        }

        let uploaded_settings = server.latest_payload("settings").unwrap();
        assert_eq!(
            uploaded_settings.entries["appearance.theme"].value,
            json!("light")
        );
        for forbidden in [
            "trust.folders",
            "trust.hssLua",
            "privacy.usageDataId",
            "audio.outputDevice",
            "scm.gitPath",
            "ai.off",
            "recent.subtitles",
        ] {
            assert!(
                !uploaded_settings.entries.contains_key(forbidden),
                "forbidden key {forbidden} leaked to server"
            );
        }

        let uploaded_nodes = server.latest_payload("snippets_and_nodes").unwrap();
        assert!(
            uploaded_nodes.entries["node:glow"]
                .value
                .get("lua_approved")
                .is_none()
        );

        let mut engine_b = build_engine(&server.base_url, &machine_b, &cache_b, Arc::clone(&clock));
        engine_b
            .complete_opt_in(true, SyncKindId::ALL.into_iter().collect())
            .unwrap();
        engine_b.sync_now().unwrap();

        let fs_b = FileStorage::read_only(&machine_b, Defaults::default());
        assert_eq!(
            fs_b.read(find_setting("appearance.theme").unwrap()),
            Some(SettingValue::Text("light".to_owned()))
        );
        assert_eq!(
            fs_b.hotkey_overrides()
                .iter()
                .find(|h| h.action == "file.save")
                .map(|h| h.shortcut.as_str()),
            Some("Ctrl+Alt+S")
        );
        assert_eq!(fs_b.automation_hotkeys().len(), 1);
        assert!(machine_b.join("layouts.json").is_file());
        assert!(machine_b.join("snippets.toml").is_file());
        assert!(machine_b.join("node-effects/glow.json").is_file());
        assert!(
            machine_b.join("node-effects/glow.lua-asks").is_file(),
            "synced Lua node graph must require approval on receiving machine"
        );
        assert!(machine_b.join("presets/karaoke/bounce.json").is_file());
        let cat_bytes = fs::read_to_string(machine_b.join("catalogs/Anime.sty")).unwrap();
        assert!(cat_bytes.contains("Style: OP,Noto Sans JP,48,"));

        let mut tampered = uploaded_settings.clone();
        tampered.entries.insert(
            "trust.folders".to_owned(),
            SyncEntry::active(json!(["/evil/folder"]), 1_766_700_100),
        );
        tampered.entries.insert(
            "secret.apiKey".to_owned(),
            SyncEntry::active(json!("sk-leaked"), 1_766_700_100),
        );
        server.seed_resource("settings", &tampered);
        engine_b.sync_now().unwrap();
        let fs_b_after = FileStorage::read_only(&machine_b, Defaults::default());
        assert_eq!(
            fs_b_after.read(find_setting("trust.folders").unwrap()),
            None
        );

        let _ = fs::remove_dir_all(&machine_a);
        let _ = fs::remove_dir_all(&cache_a);
        let _ = fs::remove_dir_all(&machine_b);
        let _ = fs::remove_dir_all(&cache_b);
    }

    #[test]
    fn concurrent_412_retries_merge_and_scalar_newest_wins_vs_conflict_resolution() {
        let server = MockSyncServer::start();
        let machine_a = temp_dir("merge-a");
        let cache_a = temp_dir("merge-cache-a");
        let clock = Arc::new(AtomicU64::new(1_766_700_000));

        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("customBase".to_owned()),
        );
        fs_a.write(
            find_setting("editor.spellchecker").unwrap(),
            SettingValue::Bool(false),
        );
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(16),
        );
        assert!(fs_a.flush());

        let mut engine = build_engine(&server.base_url, &machine_a, &cache_a, Arc::clone(&clock));
        engine
            .complete_opt_in(true, [SyncKindId::Settings].into_iter().collect())
            .unwrap();
        engine.sync_now().unwrap();

        clock.store(1_766_700_120, Ordering::Relaxed);
        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("light".to_owned()),
        );
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(22),
        );
        assert!(fs_a.flush());

        let mut concurrent_remote = server.latest_payload("settings").unwrap();
        concurrent_remote.entries.insert(
            "editor.spellchecker".to_owned(),
            SyncEntry::active(json!(true), 1_766_700_010),
        );
        concurrent_remote.entries.insert(
            "grid.cpsWarning".to_owned(),
            SyncEntry::active(json!(18), 1_766_700_010),
        );
        server.inject_concurrent_write_before_next_put("settings", &concurrent_remote);

        let report = engine.sync_now().unwrap();
        assert!(matches!(
            report.outcomes.get(&SyncKindId::Settings),
            Some(KindSyncOutcome::MergedAndPushed { .. })
        ));
        let merged_remote = server.latest_payload("settings").unwrap();
        assert_eq!(
            merged_remote.entries["appearance.theme"].value,
            json!("light")
        );
        assert_eq!(
            merged_remote.entries["editor.spellchecker"].value,
            json!(true)
        );
        assert_eq!(merged_remote.entries["grid.cpsWarning"].value, json!(22));

        clock.store(1_766_700_300, Ordering::Relaxed);
        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("highContrastDark".to_owned()),
        );
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(25),
        );
        assert!(fs_a.flush());

        let mut conflicting_remote = server.latest_payload("settings").unwrap();
        conflicting_remote.entries.insert(
            "appearance.theme".to_owned(),
            SyncEntry::active(json!("highContrastLight"), 1_766_700_305),
        );
        conflicting_remote.entries.insert(
            "grid.cpsWarning".to_owned(),
            SyncEntry::active(json!(19), 1_766_700_305),
        );
        server.seed_resource("settings", &conflicting_remote);

        let conflict_report = engine.sync_now().unwrap();
        assert_eq!(
            conflict_report.outcomes.get(&SyncKindId::Settings),
            Some(&KindSyncOutcome::Conflict { count: 2 })
        );
        assert_eq!(engine.badge_status(), SyncBadgeStatus::Conflict);
        assert_eq!(engine.conflicts().len(), 1);

        let mut choices = BTreeMap::new();
        choices.insert("appearance.theme".to_owned(), ConflictChoice::Local);
        choices.insert("grid.cpsWarning".to_owned(), ConflictChoice::Remote);
        let resolved = engine
            .resolve_conflict(SyncKindId::Settings, ConflictResolution::PerEntry(choices))
            .unwrap();
        assert!(matches!(resolved, KindSyncOutcome::Pushed { .. }));
        assert!(engine.conflicts().is_empty());
        assert!(matches!(
            engine.badge_status(),
            SyncBadgeStatus::Idle { .. }
        ));

        let final_remote = server.latest_payload("settings").unwrap();
        assert_eq!(
            final_remote.entries["appearance.theme"].value,
            json!("highContrastDark")
        );
        assert_eq!(final_remote.entries["grid.cpsWarning"].value, json!(19));

        clock.store(1_766_700_500, Ordering::Relaxed);
        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(28),
        );
        assert!(fs_a.flush());
        let mut remote_again = server.latest_payload("settings").unwrap();
        remote_again.entries.insert(
            "grid.cpsWarning".to_owned(),
            SyncEntry::active(json!(14), 1_766_700_505),
        );
        server.seed_resource("settings", &remote_again);
        assert_eq!(
            engine
                .sync_now()
                .unwrap()
                .outcomes
                .get(&SyncKindId::Settings),
            Some(&KindSyncOutcome::Conflict { count: 1 })
        );
        engine
            .resolve_conflict(SyncKindId::Settings, ConflictResolution::KeepRemote)
            .unwrap();
        let fs_final = FileStorage::read_only(&machine_a, Defaults::default());
        assert_eq!(
            fs_final.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(14))
        );

        let _ = fs::remove_dir_all(&machine_a);
        let _ = fs::remove_dir_all(&cache_a);
    }

    #[test]
    fn history_retains_20_versions_restores_monotonically_and_reset_sync_rotates_epoch() {
        let server = MockSyncServer::start();
        let machine_a = temp_dir("hist-a");
        let cache_a = temp_dir("hist-cache-a");
        let machine_b = temp_dir("hist-b");
        let cache_b = temp_dir("hist-cache-b");
        let clock = Arc::new(AtomicU64::new(1_766_800_000));

        let mut engine_a = build_engine(&server.base_url, &machine_a, &cache_a, Arc::clone(&clock));
        engine_a
            .complete_opt_in(true, [SyncKindId::Settings].into_iter().collect())
            .unwrap();

        for step in 1..=22i64 {
            clock.store(1_766_800_000 + (step as u64) * 100, Ordering::Relaxed);
            let mut fs_a = FileStorage::open(&machine_a);
            fs_a.write(
                find_setting("grid.cpsWarning").unwrap(),
                SettingValue::Int(10 + step),
            );
            assert!(fs_a.flush());
            engine_a.sync_now().unwrap();
        }

        let history = engine_a.list_history(SyncKindId::Settings).unwrap();
        assert_eq!(history.versions.len(), HISTORY_LIMIT);
        let oldest_kept = history.versions.last().unwrap();
        let snap = engine_a
            .fetch_history_version(SyncKindId::Settings, &oldest_kept.version_id)
            .unwrap();
        assert_eq!(snap.payload.entries["grid.cpsWarning"].value, json!(13));

        let restore = engine_a
            .restore_history_version(SyncKindId::Settings, &oldest_kept.version_id)
            .unwrap();
        assert!(matches!(restore, KindSyncOutcome::Pushed { .. }));
        let fs_restored = FileStorage::read_only(&machine_a, Defaults::default());
        assert_eq!(
            fs_restored.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(13))
        );

        let mut engine_b = build_engine(&server.base_url, &machine_b, &cache_b, Arc::clone(&clock));
        engine_b
            .complete_opt_in(true, [SyncKindId::Settings].into_iter().collect())
            .unwrap();
        engine_b.sync_now().unwrap();

        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(27),
        );
        assert!(fs_a.flush());
        let reset = engine_a.reset_sync(None).unwrap();
        assert_eq!(reset.sync_epoch, "epoch-2");
        assert_eq!(
            engine_a
                .list_history(SyncKindId::Settings)
                .unwrap()
                .versions
                .len(),
            1
        );

        let b_report = engine_b.sync_now().unwrap();
        assert!(b_report.epoch_changed);
        assert!(matches!(
            b_report.outcomes.get(&SyncKindId::Settings),
            Some(KindSyncOutcome::Pulled { .. })
        ));
        let fs_b = FileStorage::read_only(&machine_b, Defaults::default());
        assert_eq!(
            fs_b.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(27))
        );

        struct StubPluginsKind(Mutex<BTreeMap<String, Value>>);
        impl SyncKind for StubPluginsKind {
            fn kind_id(&self) -> SyncKindId {
                SyncKindId::Plugins
            }
            fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
                Ok(self.0.lock().unwrap().clone())
            }
            fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
                *self.0.lock().unwrap() = payload.active_values();
                Ok(())
            }
        }
        let mut init = BTreeMap::new();
        init.insert(
            "hikarisub.demo".to_owned(),
            json!({ "source": "marketplace", "enabled": true }),
        );
        engine_a.register_kind(Arc::new(StubPluginsKind(Mutex::new(init))));
        engine_a
            .set_kind_enabled(SyncKindId::Plugins, true)
            .unwrap();
        let plugin_report = engine_a.sync_now().unwrap();
        assert!(matches!(
            plugin_report.outcomes.get(&SyncKindId::Plugins),
            Some(KindSyncOutcome::Pushed { .. })
        ));

        let _ = fs::remove_dir_all(&machine_a);
        let _ = fs::remove_dir_all(&cache_a);
        let _ = fs::remove_dir_all(&machine_b);
        let _ = fs::remove_dir_all(&cache_b);
    }

    #[test]
    fn snippets_and_nodes_lua_trust_covers_move_expressions_malformed_graphs_and_cross_os_names() {
        let dir = temp_dir("lua-trust");
        let kind = SnippetsAndNodesSyncKind::new(dir.clone());

        let mut entries = BTreeMap::new();
        entries.insert(
            "node:move_expr".to_owned(),
            SyncEntry::active(
                json!({
                    "format": 1,
                    "nodes": [{
                        "id": "m1",
                        "type": "tags.move",
                        "fields": { "mode": "pieces", "path_expression": "return t * 100, 0" }
                    }]
                }),
                100,
            ),
        );
        entries.insert(
            "node:nested_group".to_owned(),
            SyncEntry::active(
                json!({
                    "format": 1,
                    "nodes": [{
                        "id": "g1",
                        "type": "groups.group",
                        "fields": {
                            "graph": {
                                "format": 1,
                                "nodes": [{
                                    "id": "m2",
                                    "type": "tags.move",
                                    "fields": { "mode": "pieces", "path_expression": "return 0, t" }
                                }]
                            }
                        }
                    }]
                }),
                100,
            ),
        );
        entries.insert(
            "node:malformed_scalar".to_owned(),
            SyncEntry::active(json!("not-a-graph"), 100),
        );
        entries.insert(
            "node:malformed_missing_nodes".to_owned(),
            SyncEntry::active(json!({ "format": 1 }), 100),
        );
        entries.insert(
            "node:malformed_group".to_owned(),
            SyncEntry::active(
                json!({
                    "format": 1,
                    "nodes": [{ "id": "g1", "type": "groups.group", "fields": {} }]
                }),
                100,
            ),
        );
        entries.insert(
            "node:clean_fade".to_owned(),
            SyncEntry::active(
                json!({
                    "format": 1,
                    "nodes": [{
                        "id": "f1",
                        "type": "tags.move",
                        "fields": { "mode": "line", "path_expression": "" }
                    }]
                }),
                100,
            ),
        );
        for bad_name in [
            "node:foo:bar",
            "node:CON",
            "node:nul.txt",
            "node:trailing.",
            "node:bad<name>",
        ] {
            entries.insert(
                bad_name.to_owned(),
                SyncEntry::active(json!({ "format": 1, "nodes": [] }), 100),
            );
        }

        kind.apply_local(&SyncPayload::new(entries)).unwrap();

        let node_dir = dir.join("node-effects");
        for must_ask in [
            "move_expr",
            "nested_group",
            "malformed_scalar",
            "malformed_missing_nodes",
            "malformed_group",
        ] {
            assert!(node_dir.join(format!("{must_ask}.json")).is_file());
            assert!(
                node_dir.join(format!("{must_ask}.lua-asks")).is_file(),
                "{must_ask} must require Lua approval"
            );
        }
        assert!(node_dir.join("clean_fade.json").is_file());
        assert!(!node_dir.join("clean_fade.lua-asks").exists());
        assert!(!node_dir.join("CON.json").exists());
        assert!(!node_dir.join("trailing..json").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn presets_preserve_oversized_binary_and_sibling_extension_files() {
        let dir = temp_dir("presets-safe");
        let cat_dir = dir.join("presets/karaoke");
        fs::create_dir_all(&cat_dir).unwrap();

        let oversized = vec![b'a'; MAX_PRESET_BYTES + 64];
        fs::write(cat_dir.join("huge.json"), &oversized).unwrap();
        fs::write(cat_dir.join("binary.dat"), [0xff, 0xfe, 0x00, 0x80]).unwrap();
        fs::write(cat_dir.join("bounce.json"), r#"{"amp":10}"#).unwrap();
        fs::write(
            cat_dir.join("bounce.ass"),
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,hi\n",
        )
        .unwrap();

        let kind = PresetsSyncKind::new(dir.clone());
        let local = kind.read_local().unwrap();
        assert_eq!(local.len(), 2);
        assert!(local.contains_key("karaoke:bounce.json"));
        assert!(local.contains_key("karaoke:bounce.ass"));

        let mut remaining = BTreeMap::new();
        remaining.insert(
            "karaoke:bounce.ass".to_owned(),
            SyncEntry::active(local["karaoke:bounce.ass"].clone(), 200),
        );
        kind.apply_local(&SyncPayload::new(remaining)).unwrap();

        assert_eq!(
            fs::read(cat_dir.join("huge.json")).unwrap().len(),
            oversized.len()
        );
        assert_eq!(
            fs::read(cat_dir.join("binary.dat")).unwrap(),
            vec![0xff, 0xfe, 0x00, 0x80]
        );
        assert!(cat_dir.join("bounce.ass").is_file());
        assert!(!cat_dir.join("bounce.json").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn resolve_conflict_412_remerges_concurrent_remote_without_clobber_or_early_local_write() {
        let server = MockSyncServer::start();
        let machine_a = temp_dir("resolve-412-a");
        let cache_a = temp_dir("resolve-412-cache-a");
        let clock = Arc::new(AtomicU64::new(1_766_900_000));

        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("dark".to_owned()),
        );
        fs_a.write(
            find_setting("editor.spellchecker").unwrap(),
            SettingValue::Bool(false),
        );
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(16),
        );
        assert!(fs_a.flush());

        let mut engine = build_engine(&server.base_url, &machine_a, &cache_a, Arc::clone(&clock));
        engine
            .complete_opt_in(true, [SyncKindId::Settings].into_iter().collect())
            .unwrap();
        engine.sync_now().unwrap();

        clock.store(1_766_900_100, Ordering::Relaxed);
        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("localTheme".to_owned()),
        );
        assert!(fs_a.flush());

        let mut remote_conflict = server.latest_payload("settings").unwrap();
        remote_conflict.entries.insert(
            "appearance.theme".to_owned(),
            SyncEntry::active(json!("remoteTheme"), 1_766_900_105),
        );
        server.seed_resource("settings", &remote_conflict);

        assert_eq!(
            engine
                .sync_now()
                .unwrap()
                .outcomes
                .get(&SyncKindId::Settings),
            Some(&KindSyncOutcome::Conflict { count: 1 })
        );

        let mut concurrent_non_conflicting = remote_conflict.clone();
        concurrent_non_conflicting.entries.insert(
            "grid.cpsWarning".to_owned(),
            SyncEntry::active(json!(21), 1_766_900_110),
        );
        server.inject_concurrent_write_before_next_put("settings", &concurrent_non_conflicting);

        let outcome = engine
            .resolve_conflict(SyncKindId::Settings, ConflictResolution::KeepLocal)
            .unwrap();
        assert!(matches!(outcome, KindSyncOutcome::MergedAndPushed { .. }));
        let server_after = server.latest_payload("settings").unwrap();
        assert_eq!(
            server_after.entries["appearance.theme"].value,
            json!("localTheme")
        );
        assert_eq!(
            server_after.entries["grid.cpsWarning"].value,
            json!(21),
            "concurrent remote edit must not be clobbered on 412 during resolve_conflict"
        );
        let local_after = FileStorage::read_only(&machine_a, Defaults::default());
        assert_eq!(
            local_after.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(21))
        );

        clock.store(1_766_900_300, Ordering::Relaxed);
        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(24),
        );
        assert!(fs_a.flush());
        let mut remote_second = server.latest_payload("settings").unwrap();
        remote_second.entries.insert(
            "grid.cpsWarning".to_owned(),
            SyncEntry::active(json!(18), 1_766_900_305),
        );
        server.seed_resource("settings", &remote_second);
        assert_eq!(
            engine
                .sync_now()
                .unwrap()
                .outcomes
                .get(&SyncKindId::Settings),
            Some(&KindSyncOutcome::Conflict { count: 1 })
        );

        let mut concurrent_same_key = remote_second.clone();
        concurrent_same_key.entries.insert(
            "grid.cpsWarning".to_owned(),
            SyncEntry::active(json!(12), 1_766_900_310),
        );
        server.inject_concurrent_write_before_next_put("settings", &concurrent_same_key);

        let reopened = engine
            .resolve_conflict(SyncKindId::Settings, ConflictResolution::KeepLocal)
            .unwrap();
        assert_eq!(reopened, KindSyncOutcome::Conflict { count: 1 });
        let local_uncorrupted = FileStorage::read_only(&machine_a, Defaults::default());
        assert_eq!(
            local_uncorrupted.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(24))
        );

        let history = engine.list_history(SyncKindId::Settings).unwrap();
        let target_ver = history.versions.last().unwrap().version_id.clone();
        server.inject_error_once("PUT", "/v1/sync/resources/settings", 500);
        assert!(
            engine
                .restore_history_version(SyncKindId::Settings, &target_ver)
                .is_err()
        );
        let local_after_failed_restore = FileStorage::read_only(&machine_a, Defaults::default());
        assert_eq!(
            local_after_failed_restore.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(24)),
            "failed restore PUT must not mutate local files"
        );

        let _ = fs::remove_dir_all(&machine_a);
        let _ = fs::remove_dir_all(&cache_a);
    }

    #[test]
    fn mid_cycle_failure_retries_reset_disabled_kind_reset_and_future_settings_roundtrip() {
        let server = MockSyncServer::start();
        let machine_a = temp_dir("midfail-a");
        let cache_a = temp_dir("midfail-cache-a");
        let machine_b = temp_dir("midfail-b");
        let cache_b = temp_dir("midfail-cache-b");
        let clock = Arc::new(AtomicU64::new(1_767_000_000));

        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(19),
        );
        assert!(fs_a.flush());
        fs::write(
            machine_a.join("layouts.json"),
            serde_json::to_vec_pretty(&json!({
                "schema": 1,
                "layouts": [{ "name": "BaseLayout", "arrangement": { "preset": "default" } }]
            }))
            .unwrap(),
        )
        .unwrap();

        let kinds_both: std::collections::BTreeSet<SyncKindId> =
            [SyncKindId::Settings, SyncKindId::Layouts]
                .into_iter()
                .collect();
        let mut engine_a = build_engine(&server.base_url, &machine_a, &cache_a, Arc::clone(&clock));
        engine_a.complete_opt_in(true, kinds_both.clone()).unwrap();
        engine_a.sync_now().unwrap();

        let mut seeded_future = server.latest_payload("settings").unwrap();
        seeded_future.entries.insert(
            "future.experimentalFeature".to_owned(),
            SyncEntry::active(json!("enabled-v2"), 1_767_000_010),
        );
        server.seed_resource("settings", &seeded_future);

        let mut engine_b = build_engine(&server.base_url, &machine_b, &cache_b, Arc::clone(&clock));
        engine_b.complete_opt_in(true, kinds_both.clone()).unwrap();
        engine_b.sync_now().unwrap();

        clock.store(1_767_000_120, Ordering::Relaxed);
        let mut fs_b = FileStorage::open(&machine_b);
        fs_b.write(
            find_setting("appearance.theme").unwrap(),
            SettingValue::Text("light".to_owned()),
        );
        assert!(fs_b.flush());
        engine_b.sync_now().unwrap();
        let after_b_push = server.latest_payload("settings").unwrap();
        assert_eq!(
            after_b_push.entries["future.experimentalFeature"].value,
            json!("enabled-v2"),
            "older client must preserve unknown non-forbidden future settings on push"
        );

        let mut fs_a = FileStorage::open(&machine_a);
        fs_a.write(
            find_setting("grid.cpsWarning").unwrap(),
            SettingValue::Int(29),
        );
        assert!(fs_a.flush());
        fs::write(
            machine_a.join("layouts.json"),
            serde_json::to_vec_pretty(&json!({
                "schema": 1,
                "layouts": [{ "name": "ResetLayout", "arrangement": { "preset": "typesetting" } }]
            }))
            .unwrap(),
        )
        .unwrap();

        engine_a
            .set_kind_enabled(SyncKindId::Layouts, false)
            .unwrap();
        engine_a.reset_sync(None).unwrap();
        assert!(
            !engine_a.state().kinds.contains_key(&SyncKindId::Layouts),
            "reset_sync must clear stored state for disabled kinds too"
        );
        assert!(engine_a.conflicts().is_empty());

        server.inject_error_once("GET", "/v1/sync/resources/layouts/latest", 500);
        assert!(engine_b.sync_now().is_err());

        let retry = engine_b.sync_now().unwrap();
        assert!(!retry.manifest_not_modified);
        assert!(retry.epoch_changed);
        assert!(matches!(
            retry.outcomes.get(&SyncKindId::Layouts),
            Some(KindSyncOutcome::Pushed { .. })
        ));
        let fs_b_after = FileStorage::read_only(&machine_b, Defaults::default());
        assert_eq!(
            fs_b_after.read(find_setting("grid.cpsWarning").unwrap()),
            Some(SettingValue::Int(29))
        );

        let _ = fs::remove_dir_all(&machine_a);
        let _ = fs::remove_dir_all(&cache_a);
        let _ = fs::remove_dir_all(&machine_b);
        let _ = fs::remove_dir_all(&cache_b);
    }

    fn write_settings(dir: &Path, values: &[(&str, SettingValue)]) {
        let mut storage = FileStorage::open(dir);
        for (id, value) in values {
            storage.write(find_setting(id).unwrap(), value.clone());
        }
        assert!(storage.flush());
    }

    fn read_setting(dir: &Path, id: &str) -> Option<SettingValue> {
        FileStorage::read_only(dir, Defaults::default()).read(find_setting(id).unwrap())
    }

    fn preset_entry(amp: i64, updated_at: u64) -> SyncEntry {
        SyncEntry::active(
            json!({ "format": "json", "ext": "json", "body": { "amp": amp } }),
            updated_at,
        )
    }

    #[test]
    fn resolving_a_conflict_keeps_edits_made_while_it_was_pending() {
        let server = MockSyncServer::start();
        let dir = temp_dir("pending-edits");
        let cache = temp_dir("pending-edits-cache");
        let clock = Arc::new(AtomicU64::new(1_766_700_000));
        write_settings(
            &dir,
            &[
                ("appearance.theme", SettingValue::Text("customBase".into())),
                ("grid.cpsWarning", SettingValue::Int(16)),
            ],
        );
        let presets = dir.join("presets/karaoke");
        fs::create_dir_all(&presets).unwrap();
        fs::write(presets.join("bounce.json"), r#"{"amp":1}"#).unwrap();
        let mut engine = build_engine(&server.base_url, &dir, &cache, Arc::clone(&clock));
        engine
            .complete_opt_in(
                true,
                [SyncKindId::Settings, SyncKindId::Presets]
                    .into_iter()
                    .collect(),
            )
            .unwrap();
        engine.sync_now().unwrap();

        clock.store(1_766_700_300, Ordering::Relaxed);
        write_settings(
            &dir,
            &[("appearance.theme", SettingValue::Text("light".into()))],
        );
        fs::write(presets.join("bounce.json"), r#"{"amp":2}"#).unwrap();
        let mut remote_settings = server.latest_payload("settings").unwrap();
        remote_settings.entries.insert(
            "appearance.theme".to_owned(),
            SyncEntry::active(json!("highContrastLight"), 1_766_700_305),
        );
        server.seed_resource("settings", &remote_settings);
        let mut remote_presets = server.latest_payload("presets").unwrap();
        remote_presets.entries.insert(
            "karaoke:bounce.json".to_owned(),
            preset_entry(3, 1_766_700_305),
        );
        server.seed_resource("presets", &remote_presets);
        engine.sync_now().unwrap();
        assert_eq!(engine.conflicts().len(), 2);

        write_settings(&dir, &[("grid.cpsWarning", SettingValue::Int(28))]);
        fs::write(presets.join("new.json"), r#"{"amp":9}"#).unwrap();
        engine
            .resolve_conflict(SyncKindId::Settings, ConflictResolution::KeepLocal)
            .unwrap();
        engine
            .resolve_conflict(SyncKindId::Presets, ConflictResolution::KeepRemote)
            .unwrap();

        assert!(engine.conflicts().is_empty());
        assert_eq!(
            read_setting(&dir, "appearance.theme"),
            Some(SettingValue::Text("light".into()))
        );
        assert_eq!(
            read_setting(&dir, "grid.cpsWarning"),
            Some(SettingValue::Int(28))
        );
        assert_eq!(
            server.latest_payload("settings").unwrap().entries["grid.cpsWarning"].value,
            json!(28)
        );
        let bounce: Value =
            serde_json::from_slice(&fs::read(presets.join("bounce.json")).unwrap()).unwrap();
        assert_eq!(bounce, json!({ "amp": 3 }));
        assert!(presets.join("new.json").is_file());
        assert!(
            server
                .latest_payload("presets")
                .unwrap()
                .entries
                .contains_key("karaoke:new.json")
        );

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn edits_saved_during_the_push_survive_applying_the_merge() {
        let server = MockSyncServer::start();
        let dir = temp_dir("in-flight");
        let cache = temp_dir("in-flight-cache");
        let clock = Arc::new(AtomicU64::new(1_766_700_000));
        let presets = dir.join("presets/karaoke");
        fs::create_dir_all(&presets).unwrap();
        fs::write(presets.join("bounce.json"), r#"{"amp":1}"#).unwrap();
        let mut engine = build_engine(&server.base_url, &dir, &cache, Arc::clone(&clock));
        engine
            .complete_opt_in(true, [SyncKindId::Presets].into_iter().collect())
            .unwrap();
        engine.sync_now().unwrap();

        clock.store(1_766_700_300, Ordering::Relaxed);
        fs::write(presets.join("bounce.json"), r#"{"amp":2}"#).unwrap();
        let mut remote = server.latest_payload("presets").unwrap();
        remote.entries.insert(
            "karaoke:elsewhere.json".to_owned(),
            preset_entry(5, 1_766_700_200),
        );
        server.seed_resource("presets", &remote);
        let saved_in_flight = presets.join("new.json");
        let path = saved_in_flight.clone();
        server.run_during_next_put(move || fs::write(path, r#"{"amp":9}"#).unwrap());

        engine.sync_now().unwrap();
        assert!(presets.join("elsewhere.json").is_file());
        assert!(saved_in_flight.is_file());

        engine.sync_now().unwrap();
        assert!(
            server
                .latest_payload("presets")
                .unwrap()
                .entries
                .contains_key("karaoke:new.json")
        );

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn keeping_a_stale_remote_or_enabling_a_kind_fetches_the_manifest_again() {
        let server = MockSyncServer::start();
        let dir = temp_dir("stale-manifest");
        let cache = temp_dir("stale-manifest-cache");
        let clock = Arc::new(AtomicU64::new(1_766_700_000));
        let preset = dir.join("presets/karaoke/bounce.json");
        fs::create_dir_all(preset.parent().unwrap()).unwrap();
        fs::write(&preset, r#"{"amp":1}"#).unwrap();
        server.seed_resource(
            "layouts",
            &SyncPayload::new(BTreeMap::from([(
                "Typeset".to_owned(),
                SyncEntry::active(json!({ "name": "Typeset" }), 1_766_700_000),
            )])),
        );
        let mut engine = build_engine(&server.base_url, &dir, &cache, Arc::clone(&clock));
        engine
            .complete_opt_in(true, [SyncKindId::Presets].into_iter().collect())
            .unwrap();
        engine.sync_now().unwrap();

        fs::write(&preset, r#"{"amp":2}"#).unwrap();
        for amp in [3, 4] {
            let mut remote = server.latest_payload("presets").unwrap();
            remote.entries.insert(
                "karaoke:bounce.json".to_owned(),
                preset_entry(amp, 1_766_700_100),
            );
            server.seed_resource("presets", &remote);
            engine.sync_now().unwrap();
        }
        engine
            .resolve_conflict(SyncKindId::Presets, ConflictResolution::KeepRemote)
            .unwrap();
        engine.sync_now().unwrap();
        let pulled: Value = serde_json::from_slice(&fs::read(&preset).unwrap()).unwrap();
        assert_eq!(pulled, json!({ "amp": 4 }));

        assert!(engine.sync_now().unwrap().manifest_not_modified);
        engine.set_kind_enabled(SyncKindId::Layouts, true).unwrap();
        engine.sync_now().unwrap();
        assert!(dir.join("layouts.json").is_file());

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn unreadable_local_files_are_never_synced_as_deletions() {
        let server = MockSyncServer::start();
        let (dir, cache) = (temp_dir("unreadable"), temp_dir("unreadable-cache"));
        let clock = Arc::new(AtomicU64::new(1_766_700_000));
        write_settings(&dir, &[("grid.cpsWarning", SettingValue::Int(16))]);
        let mut engine = build_engine(&server.base_url, &dir, &cache, Arc::clone(&clock));
        engine
            .complete_opt_in(
                true,
                [SyncKindId::Settings, SyncKindId::Presets]
                    .into_iter()
                    .collect(),
            )
            .unwrap();
        engine.sync_now().unwrap();

        clock.store(1_766_700_300, Ordering::Relaxed);
        let settings_file = dir.join("settings.toml");
        fs::write(&settings_file, "this is = = not toml\n").unwrap();
        fs::create_dir_all(dir.join("presets/karaoke")).unwrap();
        fs::write(dir.join("presets/karaoke/bounce.json"), r#"{"amp":1}"#).unwrap();
        assert!(matches!(
            engine.sync_now(),
            Err(AccountError::LocalStorage(_))
        ));
        assert_eq!(
            server.latest_payload("settings").unwrap().entries["grid.cpsWarning"].value,
            json!(16)
        );
        assert!(server.latest_payload("presets").is_some());

        fs::remove_file(&settings_file).unwrap();
        engine.forget_baseline(SyncKindId::Settings).unwrap();
        engine.sync_now().unwrap();
        assert_eq!(
            read_setting(&dir, "grid.cpsWarning"),
            Some(SettingValue::Int(16))
        );

        let presets = dir.join("presets/karaoke");
        let too_large = " ".repeat(MAX_PRESET_BYTES + 1);
        fs::write(presets.join("bounce.json"), &too_large).unwrap();
        fs::write(presets.join("new.json"), r#"{"amp":9}"#).unwrap();
        let mut remote = server.latest_payload("presets").unwrap();
        remote.entries.insert(
            "karaoke:elsewhere.json".to_owned(),
            preset_entry(5, 1_766_700_300),
        );
        server.seed_resource("presets", &remote);
        engine.sync_now().unwrap();
        assert!(presets.join("elsewhere.json").is_file());
        assert_eq!(
            fs::read_to_string(presets.join("bounce.json")).unwrap(),
            too_large
        );
        let pushed = server.latest_payload("presets").unwrap().entries;
        assert!(pushed.contains_key("karaoke:new.json"));
        assert!(!pushed["karaoke:bounce.json"].deleted);

        for (kind, file) in [
            (SyncKindId::Shortcuts, "hotkeys.toml"),
            (SyncKindId::Layouts, "layouts.json"),
            (SyncKindId::SnippetsAndNodes, "snippets.toml"),
            (SyncKindId::SnippetsAndNodes, "node-effects/glow.json"),
            (SyncKindId::Presets, "presets/ai-workflows/qc-pass.json"),
        ] {
            let root = temp_dir("unreadable-kind");
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, "{ = broken").unwrap();
            let adapter = default_sync_kinds(root.clone())
                .into_iter()
                .find(|adapter| adapter.kind_id() == kind)
                .unwrap();
            assert!(
                matches!(adapter.read_local(), Err(AccountError::LocalStorage(_))),
                "{file}"
            );
            let _ = fs::remove_dir_all(&root);
        }

        let _ = fs::remove_dir_all(&dir);
        let _ = fs::remove_dir_all(&cache);
    }

    #[test]
    fn layout_names_are_limited_by_characters_not_bytes() {
        let dir = temp_dir("layout-names");
        let kind = LayoutsSyncKind::new(dir.clone());
        let name = "字".repeat(64);
        let payload = SyncPayload::new(BTreeMap::from([(
            name.clone(),
            SyncEntry::active(json!({ "name": name }), 100),
        )]));
        kind.apply_local(&payload).unwrap();
        assert!(kind.read_local().unwrap().contains_key(&name));
        let _ = fs::remove_dir_all(&dir);
    }
}
