use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hikari_plugin_protocol::manifest::{Manifest, Setting, SettingType, TrustTier, parse_manifest};
use hikari_plugin_protocol::rpc::PluginApiBridge;
use hikari_plugin_runtime::popups::PopupController;
use hikari_plugin_runtime::registry_bridge::PluginRegistryBridge;
use hikari_plugin_runtime::secrets::PluginSecrets;
use hikari_seams::{
    CredentialStore, EditorCompletionProvider, EditorField, NodePluginProvider,
    NoopCredentialStore, ServiceError,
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
fn a_refused_write_brings_the_old_value_back() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "old");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.load(&secret_manifest());
    store.set_fail_writes(true);
    assert!(
        secrets
            .set("com.example.kf", "token", &json!("new"))
            .is_err()
    );
    assert_eq!(secrets.text("com.example.kf", "token"), Some("old"));
    assert_eq!(secrets.take_write_failures().len(), 1);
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

#[test]
fn registry_bridge_implements_node_completion_and_rpc_seams() {
    let manifest_json = r#"{"id": "com.example.bridge", "name": "Bridge", "version": "1.0.0", "api": 1, "tier": "unrestricted", "main": "lua/main.lua", "authors": ["Ana"], "contributes": {"nodes": [{"id": "glow", "title": "Glow", "summary": "Adds glow", "file": "nodes/glow.lua", "inputs": [{"name": "in", "type": "Tags"}], "outputs": [{"name": "out", "type": "Tags"}]}], "snippets": [{"id": "s1", "title": "Fade", "prefix": "\\fa", "insert": "\\fad(100,100)", "description": "Quick fade"}]}}"#;
    let m = parse_manifest(manifest_json, 1).expect("parses");
    assert_eq!(m.tier, TrustTier::Unrestricted);
    let bridge = PluginRegistryBridge::new();
    let g0 = bridge.generation();
    bridge.upsert_manifest(m, PathBuf::from("/nonexistent"));
    assert!(bridge.generation() > g0);

    let nodes = bridge.list_nodes();
    assert_eq!(nodes.len(), 1);
    assert_eq!(nodes[0].id, "com.example.bridge:glow");
    assert_eq!(nodes[0].inputs, vec!["in"]);
    assert!(nodes[0].trusted);

    let comps = bridge.completions(EditorField::Text, "hello \\fa", 9, Some('\\'));
    assert_eq!(comps.len(), 1);
    assert_eq!(comps[0].insert_text, "\\fad(100,100)");

    let answer = |bridge: &PluginRegistryBridge| {
        bridge.dispatch_rpc("com.example.bridge", "lines.list", json!({}))
    };
    assert_eq!(answer(&bridge).unwrap_err().kind, "unavailable");
    bridge.set_rpc_handler(Arc::new(|plugin, method, _| Ok(json!([plugin, method]))));
    assert_eq!(
        answer(&bridge),
        Ok(json!(["com.example.bridge", "lines.list"]))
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
