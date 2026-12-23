use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use hikari_plugin_protocol::manifest::{Manifest, Setting, SettingType, TrustTier, parse_manifest};
use hikari_plugin_protocol::rpc::{PluginApiBridge, PluginLifecycleEvent};
use hikari_plugin_protocol::wire::{HostReply, HostRequest};
use hikari_plugin_runtime::popups::PopupController;
use hikari_plugin_runtime::secrets::PluginSecrets;
use hikari_plugin_runtime::supervisor::{
    HostError, HostLaunchConfig, HostProcess, HostProcessFactory, PluginRegistryBridge,
    PluginRunState, PluginSupervisor, ServiceFn, refuse_services,
};
use hikari_seams::{
    CredentialStore, EditorCompletionProvider, EditorField, NodePluginBlock, NodePluginListing,
    NodePluginProvider, NoopCredentialStore, ServiceError,
};
use serde_json::{Map, Value, json};

#[derive(Default)]
struct MemoryCredentialStore {
    inner: Mutex<MemoryState>,
}

#[derive(Default)]
struct MemoryState {
    entries: HashMap<String, String>,
    fail_writes: bool,
    removed: Vec<String>,
}

impl MemoryCredentialStore {
    fn put(&self, account: &str, value: &str) {
        self.inner
            .lock()
            .unwrap()
            .entries
            .insert(account.to_owned(), value.to_owned());
    }

    fn get_raw(&self, account: &str) -> Option<String> {
        self.inner.lock().unwrap().entries.get(account).cloned()
    }

    fn set_fail_writes(&self, fail: bool) {
        self.inner.lock().unwrap().fail_writes = fail;
    }

    fn removed_list(&self) -> Vec<String> {
        self.inner.lock().unwrap().removed.clone()
    }
}

impl CredentialStore for MemoryCredentialStore {
    fn read(&self, _service: &str, account: &str) -> Result<Option<String>, ServiceError> {
        Ok(self.inner.lock().unwrap().entries.get(account).cloned())
    }

    fn write(&self, _service: &str, account: &str, secret: &str) -> Result<(), ServiceError> {
        let mut guard = self.inner.lock().unwrap();
        if guard.fail_writes {
            return Err(ServiceError::new("keychain write refused"));
        }
        guard.entries.insert(account.to_owned(), secret.to_owned());
        Ok(())
    }

    fn remove(&self, _service: &str, account: &str) -> Result<bool, ServiceError> {
        let mut guard = self.inner.lock().unwrap();
        guard.removed.push(account.to_owned());
        Ok(guard.entries.remove(account).is_some())
    }
}

fn secret_manifest() -> Manifest {
    Manifest {
        id: "com.example.kf".to_owned(),
        settings: vec![
            Setting {
                id: "token".to_owned(),
                title: "Token".to_owned(),
                setting_type: SettingType::Secret,
                definition: json!({"type": "secret"}),
            },
            Setting {
                id: "size".to_owned(),
                title: "Size".to_owned(),
                setting_type: SettingType::Integer,
                definition: json!({"type": "integer"}),
            },
            Setting {
                id: "key".to_owned(),
                title: "Key".to_owned(),
                setting_type: SettingType::Secret,
                definition: json!({"type": "secret"}),
            },
        ],
        ..Default::default()
    }
}

#[test]
fn loading_reads_each_secret_once_and_fills_the_values() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "s3cret");
    let mut secrets = PluginSecrets::new(store);
    let m = secret_manifest();
    secrets.load(&m);
    assert_eq!(secrets.take_changes().len(), 1);
    secrets.load(&m);
    assert!(secrets.take_changes().is_empty());

    let mut base = Map::new();
    base.insert("size".to_owned(), json!(3));
    let filled = secrets.fill(&m, base);
    assert_eq!(filled["size"], json!(3));
    assert_eq!(filled["token"], json!("s3cret"));
    assert_eq!(filled["key"], Value::Null);
    assert_eq!(secrets.text("com.example.kf", "token"), Some("s3cret"));
    assert_eq!(secrets.text("com.example.kf", "key"), None);
}

#[test]
fn setting_text_keeps_it_and_null_removes_it() {
    let store = Arc::new(MemoryCredentialStore::default());
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.set("com.example.kf", "key", &json!("abc")).unwrap();
    assert_eq!(
        store.get_raw("plugin/com.example.kf/key").as_deref(),
        Some("abc")
    );
    assert_eq!(secrets.text("com.example.kf", "key"), Some("abc"));

    secrets.set("com.example.kf", "key", &Value::Null).unwrap();
    assert_eq!(store.get_raw("plugin/com.example.kf/key"), None);
    assert_eq!(secrets.text("com.example.kf", "key"), None);

    secrets.set("com.example.kf", "key", &json!("")).unwrap();
    assert!(secrets.take_write_failures().is_empty());

    assert!(secrets.set("com.example.kf", "key", &json!(3)).is_err());
    assert_eq!(store.get_raw("plugin/com.example.kf/key"), None);
}

#[test]
fn a_refused_write_brings_the_old_value_back_and_the_log_shows_neither_value() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "old-value");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.load(&secret_manifest());
    store.set_fail_writes(true);
    assert!(
        secrets
            .set("com.example.kf", "token", &json!("new"))
            .is_err()
    );
    assert_eq!(secrets.text("com.example.kf", "token"), Some("old-value"));
    assert_eq!(secrets.take_write_failures().len(), 1);

    store.set_fail_writes(false);
    let new = json!("new-value");
    secrets.set("com.example.kf", "token", &new).unwrap();
    secrets.forget(&secret_manifest());
    let line = "had old-value, has new-value";
    assert_eq!(secrets.mask().masked(line), "had •••, has •••");
}

#[test]
fn without_a_keychain_setting_is_refused() {
    let mut secrets = PluginSecrets::new(Arc::new(NoopCredentialStore));
    assert!(!secrets.has_keychain());
    assert!(
        secrets
            .set("com.example.kf", "token", &json!("abc"))
            .is_err()
    );
}

#[test]
fn forgetting_removes_every_secret_of_the_plugin() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "a");
    store.put("plugin/com.example.kf/key", "b");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let m = secret_manifest();
    secrets.load(&m);
    secrets.forget(&m);
    assert_eq!(secrets.text("com.example.kf", "token"), None);
    assert_eq!(secrets.text("com.example.kf", "key"), None);
    let removed = store.removed_list();
    assert!(removed.contains(&"plugin/com.example.kf/token".to_owned()));
    assert!(removed.contains(&"plugin/com.example.kf/key".to_owned()));
}

#[test]
fn an_asked_pick_answers_the_picked_ids_and_closes() {
    let mut ctrl = PopupController::new();
    let id = ctrl
        .open_quick_pick(
            "tidy",
            &json!({"items": [{"id": "a", "label": "Alpha"}, {"id": "b", "label": "Beta"}]}),
            false,
            true,
        )
        .unwrap();
    assert_eq!(id, "q1");
    ctrl.accept_quick_pick(vec!["a".to_owned(), "missing".to_owned()]);
    assert!(ctrl.shown().is_none());
    let answers = ctrl.take_answers();
    assert_eq!(answers.len(), 1);
    assert_eq!(answers[0].result["items"], json!(["a"]));
}

#[test]
fn an_asked_pick_answers_back_a_button_or_a_cancel() {
    let mut ctrl = PopupController::new();
    ctrl.open_quick_pick("tidy", &json!({"items": [], "back": true}), false, true)
        .unwrap();
    ctrl.trigger_back();
    assert_eq!(ctrl.take_answers()[0].result["back"], json!(true));

    ctrl.open_quick_pick(
        "tidy",
        &json!({"items": [{"id": "a", "label": "A"}]}),
        false,
        true,
    )
    .unwrap();
    ctrl.trigger_button("edit", Some("a"));
    let btn_ans = ctrl.take_answers();
    assert_eq!(btn_ans[0].result["button"], json!("edit"));
    assert_eq!(btn_ans[0].result["item"], json!("a"));

    ctrl.open_quick_pick("tidy", &json!({"items": []}), false, true)
        .unwrap();
    ctrl.dismiss_shown();
    assert_eq!(ctrl.take_answers()[0].result["cancelled"], json!(true));
}

#[test]
fn bad_specs_are_invalid_params() {
    let mut ctrl = PopupController::new();
    assert_eq!(
        ctrl.open_quick_pick("tidy", &json!({}), false, true)
            .unwrap_err()
            .code(),
        "invalid_params"
    );
    assert_eq!(
        ctrl.open_quick_pick("tidy", &json!({"items": [{"label": "NoId"}]}), false, true)
            .unwrap_err()
            .code(),
        "invalid_params"
    );
    assert_eq!(
        ctrl.open_input_box(
            "tidy",
            &json!({"validation": {"pattern": "[unclosed"}}),
            false,
            true
        )
        .unwrap_err()
        .code(),
        "invalid_params"
    );
    assert_eq!(
        ctrl.open_input_box(
            "tidy",
            &json!({"selection": {"from": 4, "to": 2}}),
            false,
            true
        )
        .unwrap_err()
        .code(),
        "invalid_params"
    );
}

struct FakeHost {
    mode: FakeMode,
    killed: Arc<Mutex<bool>>,
    cancelled: Arc<Mutex<bool>>,
}

#[derive(Clone, Copy)]
enum FakeMode {
    Echo,
    Crash,
    HangThenKill,
}

impl HostProcess for FakeHost {
    fn send_request(&mut self, _request_id: u64, _req: &HostRequest) -> Result<(), HostError> {
        Ok(())
    }

    fn send_cancel(&mut self, _request_id: u64) -> Result<(), HostError> {
        *self.cancelled.lock().unwrap() = true;
        Ok(())
    }

    fn recv_reply(
        &mut self,
        _timeout: Duration,
        _services: &mut ServiceFn<'_>,
    ) -> Result<HostReply, HostError> {
        match self.mode {
            FakeMode::Echo => Ok(HostReply::ok(json!({"ran": true}))),
            FakeMode::Crash => Err(HostError::Crashed("boom".to_owned())),
            FakeMode::HangThenKill => Err(HostError::TimedOut),
        }
    }

    fn kill(&mut self) {
        *self.killed.lock().unwrap() = true;
    }

    fn is_alive(&mut self) -> bool {
        !*self.killed.lock().unwrap()
    }
}

type FakeHostSpec = (FakeMode, Arc<Mutex<bool>>, Arc<Mutex<bool>>);

struct FakeFactory {
    modes: Mutex<HashMap<String, FakeHostSpec>>,
}

impl HostProcessFactory for FakeFactory {
    fn spawn(&self, config: &HostLaunchConfig) -> Result<Box<dyn HostProcess>, HostError> {
        let guard = self.modes.lock().unwrap();
        let (mode, killed, cancelled) = guard
            .get(&config.plugin_id)
            .cloned()
            .unwrap_or_else(|| (FakeMode::Echo, Arc::default(), Arc::default()));
        Ok(Box::new(FakeHost {
            mode,
            killed,
            cancelled,
        }))
    }
}

fn launch_cfg(id: &str) -> HostLaunchConfig {
    HostLaunchConfig {
        host_binary: PathBuf::from("hikari-plugin-host"),
        plugin_id: id.to_owned(),
        plugin_root: PathBuf::from("/tmp/p"),
        wasm_path: PathBuf::from("/tmp/p/main.wasm"),
        compiled_dir: PathBuf::from("/tmp/compiled"),
        data_dir: PathBuf::from("/tmp/data"),
        cancel_grace: Duration::from_millis(10),
    }
}

#[test]
fn supervisor_lazy_start_crash_isolation_and_cancel_escalation() {
    let killed_hang = Arc::new(Mutex::new(false));
    let cancelled_hang = Arc::new(Mutex::new(false));
    let mut map = HashMap::new();
    map.insert(
        "com.example.ok".to_owned(),
        (FakeMode::Echo, Arc::default(), Arc::default()),
    );
    map.insert(
        "com.example.crash".to_owned(),
        (FakeMode::Crash, Arc::default(), Arc::default()),
    );
    map.insert(
        "com.example.hang".to_owned(),
        (
            FakeMode::HangThenKill,
            Arc::clone(&killed_hang),
            Arc::clone(&cancelled_hang),
        ),
    );
    let factory = Arc::new(FakeFactory {
        modes: Mutex::new(map),
    });
    let mut sup = PluginSupervisor::new(factory);
    for id in ["com.example.ok", "com.example.crash", "com.example.hang"] {
        sup.register(
            Manifest {
                id: id.to_owned(),
                ..Default::default()
            },
            launch_cfg(id),
        );
    }

    assert_eq!(
        sup.state("com.example.ok"),
        Some(PluginRunState::LazyPending)
    );
    assert_eq!(
        sup.ensure_started("com.example.ok", &mut refuse_services),
        Err(HostError::NotStarted)
    );

    sup.mark_first_frame_rendered();
    let res = sup
        .invoke_command(
            "com.example.ok",
            "go",
            json!({}),
            Duration::from_secs(1),
            &mut refuse_services,
        )
        .expect("ok plugin runs");
    assert_eq!(res["ran"], json!(true));
    assert_eq!(sup.state("com.example.ok"), Some(PluginRunState::Running));

    assert!(
        sup.invoke_command(
            "com.example.crash",
            "go",
            json!({}),
            Duration::from_secs(1),
            &mut refuse_services,
        )
        .is_err()
    );
    assert_eq!(sup.state("com.example.ok"), Some(PluginRunState::Running));

    assert_eq!(
        sup.invoke_command(
            "com.example.hang",
            "go",
            json!({}),
            Duration::from_millis(10),
            &mut refuse_services,
        ),
        Err(HostError::TimedOut)
    );
    assert!(*cancelled_hang.lock().unwrap());
    assert!(*killed_hang.lock().unwrap());
    let events = sup.take_lifecycle_events();
    assert!(
        events
            .iter()
            .any(|(id, ev)| id == "com.example.ok" && *ev == PluginLifecycleEvent::Ready)
    );
}

#[test]
fn a_plugins_nodes_run_in_any_tier_until_it_is_off_or_unreadable() {
    let folder = std::env::temp_dir().join(format!("hikari-plugin-nodes-{}", std::process::id()));
    let root = folder.join("glow");
    std::fs::create_dir_all(&root).unwrap();
    std::fs::write(root.join("glow.lua"), "out = size").unwrap();
    let manifest = |file: &str| {
        let text = json!({
            "id": "com.example.glow", "name": "Glow", "version": "1.0.0", "api": 1,
            "authors": ["Ana"],
            "contributes": {"nodes": [{
                "id": "glow", "title": "Glow", "summary": "Adds glow", "file": file,
                "inputs": [{"name": "size", "type": "Number", "default": 3}],
                "outputs": [{"name": "out", "type": "Tags"}],
            }]},
        });
        parse_manifest(&text.to_string(), 1).expect("parses")
    };
    let bridge = PluginRegistryBridge::new();
    let block = || bridge.list_nodes().blocked.pop().map(|p| p.block);

    let sandboxed = manifest("glow.lua");
    assert_ne!(sandboxed.tier, TrustTier::Unrestricted);
    bridge.upsert_manifest(sandboxed.clone(), root.clone());
    let listing = bridge.list_nodes();
    assert_eq!(listing.blocked, []);
    let node = &listing.nodes[0];
    assert_eq!(
        (node.plugin.as_str(), node.node.as_str()),
        ("com.example.glow", "glow")
    );
    assert_eq!(node.lua_source, "out = size");
    assert_eq!(node.inputs[0].port_type, "Number");
    assert_eq!(node.inputs[0].fallback_json.as_deref(), Some("3"));

    let before = bridge.generation();
    bridge.turn_nodes_off(&sandboxed);
    assert!(bridge.generation() > before);
    assert!(bridge.list_nodes().nodes.is_empty());
    assert_eq!(block(), Some(NodePluginBlock::Off));

    bridge.upsert_manifest(manifest("gone.lua"), root.clone());
    assert!(matches!(block(), Some(NodePluginBlock::Unreadable { .. })));

    #[cfg(unix)]
    {
        std::fs::write(folder.join("outside.lua"), "out = size").unwrap();
        std::os::unix::fs::symlink("../outside.lua", root.join("link.lua")).unwrap();
        bridge.upsert_manifest(manifest("link.lua"), root.clone());
        assert!(bridge.list_nodes().nodes.is_empty());
        assert!(matches!(block(), Some(NodePluginBlock::Unreadable { .. })));
    }

    bridge.remove_manifest("com.example.glow");
    assert_eq!(bridge.list_nodes(), NodePluginListing::default());
    std::fs::remove_dir_all(&folder).unwrap();
}

#[test]
fn registry_bridge_implements_completion_and_rpc_seams() {
    let manifest_json = r#"{"id": "com.example.bridge", "name": "Bridge", "version": "1.0.0", "api": 1, "tier": "unrestricted", "main": "lua/main.lua", "authors": ["Ana"], "contributes": {"nodes": [{"id": "glow", "title": "Glow", "summary": "Adds glow", "file": "nodes/glow.lua", "inputs": [{"name": "in", "type": "Tags"}], "outputs": [{"name": "out", "type": "Tags"}]}], "snippets": [{"id": "s1", "title": "Fade", "prefix": "\\fa", "insert": "\\fad(100,100)", "description": "Quick fade"}]}}"#;
    let m = parse_manifest(manifest_json, 1).expect("parses");
    assert_eq!(m.tier, TrustTier::Unrestricted);
    let bridge = PluginRegistryBridge::new();
    let g0 = bridge.generation();
    bridge.upsert_manifest(m, PathBuf::from("/nonexistent"));
    assert!(bridge.generation() > g0);

    let comps = bridge.completions(EditorField::Text, "hello \\fa", 9, Some('\\'));
    assert_eq!(comps.len(), 1);
    assert_eq!(comps[0].insert_text, "\\fad(100,100)");

    assert!(
        bridge
            .dispatch_rpc("com.example.bridge", "lines.list", json!({}))
            .is_ok()
    );
    assert_eq!(
        bridge
            .dispatch_rpc("com.example.bridge", "vcs.refs", json!({}))
            .unwrap_err()
            .kind,
        "permission_denied"
    );
    bridge.notify_panel_ready("com.example.bridge", "main");
    bridge.notify_panel_closed("com.example.bridge", "main");
    assert_eq!(bridge.take_panel_events().len(), 2);
}
