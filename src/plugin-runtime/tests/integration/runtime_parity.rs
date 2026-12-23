use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hikari_plugin_protocol::manifest::{Manifest, Setting, SettingType, TrustTier, parse_manifest};
use hikari_plugin_runtime::registry_bridge::PluginRegistryBridge;
use hikari_plugin_runtime::secrets::{PluginSecrets, SecretOwner};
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

fn installed() -> SecretOwner {
    SecretOwner::new("com.example.kf", false)
}

#[test]
fn a_dev_plugin_and_the_installed_one_with_its_id_never_share_a_secret() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "installed");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let (m, dev) = (secret_manifest(), SecretOwner::new("com.example.kf", true));
    secrets.load(&installed(), &m);
    secrets.load(&dev, &m);
    assert_eq!(secrets.fill(&dev, &m, Map::new())["token"], Value::Null);

    secrets.set(&dev, "token", &json!("of the dev")).unwrap();
    assert_eq!(secrets.text(&installed(), "token"), Some("installed"));
    let of_dev = || store.get_raw("plugin-dev/com.example.kf/token");
    assert_eq!(of_dev().as_deref(), Some("of the dev"));

    secrets.forget(&dev, &m);
    assert_eq!(of_dev(), None);
    assert_eq!(secrets.text(&installed(), "token"), Some("installed"));
}

#[test]
fn loading_reads_each_secret_once_and_fills_the_values() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "s3cret");
    let mut secrets = PluginSecrets::new(store);
    let m = secret_manifest();
    secrets.load(&installed(), &m);
    assert_eq!(secrets.take_changes().len(), 1);
    secrets.load(&installed(), &m);
    assert!(secrets.take_changes().is_empty());

    let mut base = Map::new();
    base.insert("size".to_owned(), json!(3));
    let filled = secrets.fill(&installed(), &m, base);
    assert_eq!(filled["size"], json!(3));
    assert_eq!(filled["token"], json!("s3cret"));
    assert_eq!(filled["key"], Value::Null);
    assert_eq!(secrets.text(&installed(), "token"), Some("s3cret"));
    assert_eq!(secrets.text(&installed(), "key"), None);
}

#[test]
fn setting_text_keeps_it_and_null_removes_it() {
    let store = Arc::new(MemoryCredentialStore::default());
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.set(&installed(), "key", &json!("abc")).unwrap();
    assert_eq!(
        store.get_raw("plugin/com.example.kf/key").as_deref(),
        Some("abc")
    );
    assert_eq!(secrets.text(&installed(), "key"), Some("abc"));

    secrets.set(&installed(), "key", &Value::Null).unwrap();
    assert_eq!(store.get_raw("plugin/com.example.kf/key"), None);
    assert_eq!(secrets.text(&installed(), "key"), None);

    secrets.set(&installed(), "key", &json!("")).unwrap();
    assert!(secrets.take_write_failures().is_empty());

    assert!(secrets.set(&installed(), "key", &json!(3)).is_err());
    assert_eq!(store.get_raw("plugin/com.example.kf/key"), None);
}

#[test]
fn a_refused_write_brings_the_old_value_back_and_the_log_shows_neither_value() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "old-value");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    secrets.load(&installed(), &secret_manifest());
    store.set_fail_writes(true);
    assert!(secrets.set(&installed(), "token", &json!("new")).is_err());
    assert_eq!(secrets.text(&installed(), "token"), Some("old-value"));
    assert_eq!(secrets.take_write_failures().len(), 1);

    store.set_fail_writes(false);
    let new = json!("new-value");
    secrets.set(&installed(), "token", &new).unwrap();
    secrets.forget(&installed(), &secret_manifest());
    let line = "had old-value, has new-value";
    assert_eq!(secrets.mask().masked(line), "had •••, has •••");
}

#[test]
fn without_a_keychain_setting_is_refused() {
    let mut secrets = PluginSecrets::new(Arc::new(NoopCredentialStore));
    assert!(!secrets.has_keychain());
    assert!(secrets.set(&installed(), "token", &json!("abc")).is_err());
}

#[test]
fn forgetting_removes_every_secret_of_the_plugin() {
    let store = Arc::new(MemoryCredentialStore::default());
    store.put("plugin/com.example.kf/token", "a");
    store.put("plugin/com.example.kf/key", "b");
    let mut secrets = PluginSecrets::new(Arc::clone(&store) as Arc<dyn CredentialStore>);
    let m = secret_manifest();
    secrets.load(&installed(), &m);
    secrets.forget(&installed(), &m);
    assert_eq!(secrets.text(&installed(), "token"), None);
    assert_eq!(secrets.text(&installed(), "key"), None);
    let removed = store.removed_list();
    assert!(removed.contains(&"plugin/com.example.kf/token".to_owned()));
    assert!(removed.contains(&"plugin/com.example.kf/key".to_owned()));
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

    let check = |operation: &str| {
        let checked = bridge.check_grant("com.example.bridge", operation, &json!({}));
        checked.map_err(|error| error.kind)
    };
    assert_eq!(check("lines.list"), Ok(()));
    assert_eq!(check("vcs.refs"), Err("not_granted".to_owned()));
}
