use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;
use std::sync::Arc;

use hikari_plugin_runtime::sync_bridge::{
    MAX_PLUGINS_PAYLOAD_BYTES, PluginSyncBridge, SyncedPluginEntry, is_valid_synced_plugin_id,
    validate_synced_plugin_entry,
};
use serde_json::Value;

use crate::error::AccountError;
use crate::sync::{SyncEntry, SyncKind, SyncKindId, SyncPayload};

pub const DEFAULT_PLUGIN_API_VERSION: i64 = 1;

/// Syncs marketplace plugin inventory, on/off state, and non-secret plugin settings while
/// listing locally file-installed plugins as read-only entries (`docs/accounts.md` §4.1, §5.3).
pub struct PluginsSyncKind {
    user_root: PathBuf,
    bridge: Arc<PluginSyncBridge>,
    api_version: i64,
    app_version: String,
}

impl PluginsSyncKind {
    pub fn new(user_root: PathBuf, bridge: Arc<PluginSyncBridge>) -> Self {
        Self {
            user_root,
            bridge,
            api_version: DEFAULT_PLUGIN_API_VERSION,
            app_version: env!("CARGO_PKG_VERSION").to_owned(),
        }
    }

    pub fn with_api_version(mut self, api_version: i64) -> Self {
        self.api_version = api_version;
        self
    }

    pub fn with_app_version(mut self, app_version: impl Into<String>) -> Self {
        self.app_version = app_version.into();
        self
    }

    pub fn bridge(&self) -> &Arc<PluginSyncBridge> {
        &self.bridge
    }
}

impl SyncKind for PluginsSyncKind {
    fn kind_id(&self) -> SyncKindId {
        SyncKindId::Plugins
    }

    fn read_local(&self) -> Result<BTreeMap<String, Value>, AccountError> {
        self.bridge
            .read_local_entries(&self.user_root, self.api_version)
            .map_err(AccountError::LocalStorage)
    }

    fn sanitize_remote(&self, payload: &SyncPayload) -> SyncPayload {
        let mut entries = BTreeMap::new();
        let mut approx_bytes = 64usize;

        for (key, entry) in &payload.entries {
            if !is_valid_synced_plugin_id(key) {
                continue;
            }
            if entry.deleted {
                let tombstone = SyncEntry::tombstone(entry.updated_at);
                let cost = key.len() + 64;
                if approx_bytes.saturating_add(cost) > MAX_PLUGINS_PAYLOAD_BYTES {
                    continue;
                }
                approx_bytes = approx_bytes.saturating_add(cost);
                entries.insert(key.clone(), tombstone);
                continue;
            }
            let Some(validated) = validate_synced_plugin_entry(key, &entry.value) else {
                continue;
            };
            let Ok(normalized_value) = serde_json::to_value(&validated) else {
                continue;
            };
            let Ok(serialized) = serde_json::to_vec(&normalized_value) else {
                continue;
            };
            let cost = key
                .len()
                .saturating_add(serialized.len())
                .saturating_add(64);
            if approx_bytes.saturating_add(cost) > MAX_PLUGINS_PAYLOAD_BYTES {
                continue;
            }
            approx_bytes = approx_bytes.saturating_add(cost);
            entries.insert(
                key.clone(),
                SyncEntry::active(normalized_value, entry.updated_at),
            );
        }

        SyncPayload::new(entries)
    }

    fn preserves_unknown_base_key(&self, key: &str) -> bool {
        self.bridge.preserves_uninstalled_key(key)
    }

    fn apply_local(&self, payload: &SyncPayload) -> Result<(), AccountError> {
        let sanitized = self.sanitize_remote(payload);
        let mut active: BTreeMap<String, SyncedPluginEntry> = BTreeMap::new();
        let mut tombstones = BTreeSet::new();

        for (id, entry) in &sanitized.entries {
            if entry.deleted {
                tombstones.insert(id.clone());
            } else if let Some(parsed) = validate_synced_plugin_entry(id, &entry.value) {
                active.insert(id.clone(), parsed);
            }
        }

        self.bridge
            .apply_synced_entries(
                &self.user_root,
                self.api_version,
                &self.app_version,
                &active,
                &tombstones,
            )
            .map(|_| ())
            .map_err(AccountError::LocalStorage)
    }

    fn on_clear_sync_state(&self) {
        self.bridge.clear_sync_state();
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::fs;
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU64, Ordering};

    use hikari_plugin_protocol::registry::Source;
    use hikari_plugin_runtime::installer::Installer;
    use hikari_plugin_runtime::marketplace::{ListedVersion, Listing};
    use hikari_plugin_runtime::minisign::PublicKey;
    use hikari_plugin_runtime::package::PackageFile;
    use hikari_plugin_runtime::sync_bridge::plugin_folders_for_user_root;
    use serde_json::json;

    use super::*;
    use crate::sync::{
        ConflictChoice, ConflictResolution, MergePolicy, SyncConflict, apply_conflict_resolution,
        build_local_payload_with, merge_payloads,
    };

    const KEY: PublicKey = PublicKey {
        id: [11; 8],
        key: [22; 32],
    };

    fn temp_dir(label: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "hikari-accounts-plugins-sync-{label}-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn install_plugin(root: &Path, id: &str, name: &str, source: Source) -> Installer {
        let installer = Installer::new(plugin_folders_for_user_root(root), 1);
        let key_field = if source == Source::Marketplace {
            format!(r#", "publicKey": "{}""#, KEY.text())
        } else {
            String::new()
        };
        let manifest = format!(
            r#"{{
                "id": "{id}",
                "name": "{name}",
                "version": "1.0.0",
                "api": 1,
                "wasm": "plugin.wasm",
                "authors": ["Author"]{key_field},
                "contributes": {{
                    "settings": [
                        {{"id": "preset", "title": "Preset", "type": "string", "default": "default"}},
                        {{"id": "secret-key", "title": "Secret", "type": "secret"}}
                    ]
                }}
            }}"#
        );
        let files = vec![
            PackageFile {
                path: "hikari-plugin.json".to_owned(),
                data: manifest.into_bytes(),
            },
            PackageFile {
                path: "plugin.wasm".to_owned(),
                data: Vec::new(),
            },
        ];
        let review = match source {
            Source::Marketplace => {
                let listing = Listing {
                    id: id.to_owned(),
                    author: "author".to_owned(),
                    author_name: "Author".to_owned(),
                    repo: String::new(),
                    public_key: KEY,
                    categories: Vec::new(),
                    revoked: None,
                    versions: vec![ListedVersion {
                        version: "1.0.0".to_owned(),
                        for_this_computer: true,
                        ..ListedVersion::default()
                    }],
                };
                installer
                    .review_listed(files, &listing, &listing.versions[0], false)
                    .unwrap()
            }
            Source::File => installer.review(b"", files, None).unwrap(),
            Source::Dev => panic!("dev plugins use install_dev"),
        };
        installer.install(&review, false).unwrap();
        installer
    }

    #[test]
    fn three_way_merge_handles_concurrent_plugin_edits_conflicts_and_removals() {
        let base = SyncPayload::new(BTreeMap::from([
            (
                "org.example.alpha".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Alpha",
                        "version": "1.0.0",
                        "enabled": true,
                        "auto_update": true,
                        "settings": { "preset": "base" }
                    }),
                    100,
                ),
            ),
            (
                "org.example.beta".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Beta",
                        "version": "1.0.0",
                        "enabled": true,
                        "auto_update": true,
                        "settings": {}
                    }),
                    100,
                ),
            ),
        ]));

        let local = SyncPayload::new(BTreeMap::from([
            (
                "org.example.alpha".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Alpha",
                        "version": "1.0.0",
                        "enabled": false,
                        "auto_update": true,
                        "settings": { "preset": "local" }
                    }),
                    200,
                ),
            ),
            ("org.example.beta".to_owned(), SyncEntry::tombstone(210)),
            (
                "org.example.gamma".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Gamma",
                        "version": "1.0.0",
                        "enabled": true,
                        "auto_update": true,
                        "settings": {}
                    }),
                    220,
                ),
            ),
        ]));

        let remote = SyncPayload::new(BTreeMap::from([
            (
                "org.example.alpha".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Alpha",
                        "version": "1.0.0",
                        "enabled": true,
                        "auto_update": false,
                        "settings": { "preset": "remote" }
                    }),
                    205,
                ),
            ),
            (
                "org.example.beta".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Beta",
                        "version": "1.0.0",
                        "enabled": true,
                        "auto_update": true,
                        "settings": {}
                    }),
                    100,
                ),
            ),
            (
                "org.example.delta".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Delta",
                        "version": "2.0.0",
                        "enabled": true,
                        "auto_update": true,
                        "settings": {}
                    }),
                    215,
                ),
            ),
        ]));

        let outcome = merge_payloads(&base, &local, &remote, MergePolicy::Composite);
        assert_eq!(outcome.conflicts.len(), 1);
        assert_eq!(outcome.conflicts[0].key, "org.example.alpha");
        assert!(outcome.merged.entries["org.example.beta"].deleted);
        assert!(outcome.merged.entries.contains_key("org.example.gamma"));
        assert!(outcome.merged.entries.contains_key("org.example.delta"));

        let conflict = SyncConflict {
            kind: SyncKindId::Plugins,
            remote_etag: Some("etag-1".to_owned()),
            merged_clean: outcome.merged,
            local,
            remote,
            entries: outcome.conflicts,
        };
        let resolved = apply_conflict_resolution(
            &conflict,
            &ConflictResolution::PerEntry(BTreeMap::from([(
                "org.example.alpha".to_owned(),
                ConflictChoice::Remote,
            )])),
            300,
        );
        assert_eq!(
            resolved.entries["org.example.alpha"].value["settings"]["preset"],
            json!("remote")
        );
        assert!(resolved.entries["org.example.beta"].deleted);
        assert!(resolved.entries.contains_key("org.example.gamma"));
        assert!(resolved.entries.contains_key("org.example.delta"));
    }

    #[test]
    fn sanitize_remote_rejects_traversal_malformed_ids_and_bad_sources() {
        let root = temp_dir("sanitize");
        let bridge = Arc::new(PluginSyncBridge::in_memory());
        let adapter = PluginsSyncKind::new(root.clone(), bridge);

        let untrusted = SyncPayload::new(BTreeMap::from([
            (
                "../escape.plugin".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Escape",
                        "version": "1.0.0",
                        "enabled": true
                    }),
                    10,
                ),
            ),
            (
                ".dev/org.example.dev".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "dev",
                        "name": "Dev",
                        "version": "1.0.0",
                        "enabled": true,
                        "path": "/tmp/dev"
                    }),
                    10,
                ),
            ),
            (
                "org.evil.redirect".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Evil URL",
                        "version": "1.0.0",
                        "enabled": true,
                        "source_url": "https://attacker.invalid/plugin.hikariplugin"
                    }),
                    10,
                ),
            ),
            (
                "org.example.valid".to_owned(),
                SyncEntry::active(
                    json!({
                        "source": "marketplace",
                        "name": "Valid",
                        "version": "1.0.0",
                        "enabled": true,
                        "path": "/smuggled/path",
                        "key": "RW_SMUGGLED_KEY",
                        "grants": { "dir": { "path": "/etc", "writable": true } },
                        "settings": { "preset": "ok" }
                    }),
                    10,
                ),
            ),
        ]));

        let clean = adapter.sanitize_remote(&untrusted);
        assert_eq!(clean.entries.len(), 1);
        let entry = &clean.entries["org.example.valid"];
        assert_eq!(entry.value["source"], json!("marketplace"));
        assert_eq!(entry.value["settings"]["preset"], json!("ok"));
        assert!(entry.value.get("path").is_none());
        assert!(entry.value.get("key").is_none());
        assert!(entry.value.get("grants").is_none());

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn synced_missing_plugins_queue_for_approval_and_file_plugins_never_auto_install() {
        let machine_a = temp_dir("machine-a");
        let machine_b = temp_dir("machine-b");
        let cache_b = temp_dir("cache-b");

        let inst_a = install_plugin(
            &machine_a,
            "org.example.synced",
            "Synced",
            Source::Marketplace,
        );
        inst_a
            .edit("org.example.synced", |p| {
                p.settings.insert("preset".to_owned(), json!("cinema"));
                p.settings
                    .insert("secret-key".to_owned(), json!("top-secret"));
            })
            .unwrap();
        let _ = install_plugin(&machine_a, "org.local.only", "Local File", Source::File);

        let adapter_a =
            PluginsSyncKind::new(machine_a.clone(), Arc::new(PluginSyncBridge::in_memory()));
        let local_a = adapter_a.read_local().unwrap();
        assert_eq!(
            local_a["org.example.synced"]["settings"],
            json!({"preset": "cinema"})
        );
        assert_eq!(local_a["org.local.only"]["source"], json!("file"));
        assert_eq!(local_a["org.local.only"]["settings"], json!({}));

        let payload_from_a =
            build_local_payload_with(&SyncPayload::default(), &local_a, 100, |_| false);

        let bridge_b = Arc::new(PluginSyncBridge::new(&cache_b));
        let adapter_b = PluginsSyncKind::new(machine_b.clone(), Arc::clone(&bridge_b));
        adapter_b.apply_local(&payload_from_a).unwrap();

        let inst_b = Installer::new(plugin_folders_for_user_root(&machine_b), 1);
        assert!(
            inst_b.registry().unwrap().is_empty(),
            "Machine B must NOT auto-install synced marketplace or file plugins"
        );
        assert_eq!(bridge_b.pending_approvals().len(), 1);
        assert_eq!(bridge_b.pending_approvals()[0].id, "org.example.synced");
        assert_eq!(bridge_b.remote_file_plugins().len(), 1);
        assert_eq!(bridge_b.remote_file_plugins()[0].id, "org.local.only");

        let local_b_after = adapter_b.read_local().unwrap();
        let rebuilt_b = build_local_payload_with(&payload_from_a, &local_b_after, 200, |k| {
            adapter_b.preserves_unknown_base_key(k)
        });
        assert!(
            !rebuilt_b.entries["org.example.synced"].deleted,
            "Pending approval plugin on Machine B must not tombstone Machine A"
        );
        assert!(
            !rebuilt_b.entries["org.local.only"].deleted,
            "Informational remote file plugin on Machine B must not tombstone Machine A"
        );

        bridge_b.skip_pending("org.example.synced").unwrap();
        assert!(bridge_b.pending_approvals().is_empty());
        assert!(adapter_b.preserves_unknown_base_key("org.example.synced"));

        adapter_b.on_clear_sync_state();
        assert!(bridge_b.remote_file_plugins().is_empty());
        assert!(!adapter_b.preserves_unknown_base_key("org.example.synced"));

        let _ = fs::remove_dir_all(&machine_a);
        let _ = fs::remove_dir_all(&machine_b);
        let _ = fs::remove_dir_all(&cache_b);
    }
}
