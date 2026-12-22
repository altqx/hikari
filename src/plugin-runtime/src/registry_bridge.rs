use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, RwLock};

use hikari_plugin_protocol::grants::{GrantScope, GrantSet};
use hikari_plugin_protocol::manifest::{Manifest, TrustTier};
use hikari_plugin_protocol::rpc::{PluginApiBridge, PluginRpcError, check_rpc_grant};
use hikari_seams::{
    CompletionItem, EditorCompletionProvider, EditorField, HoverInfo, NodePluginDescriptor,
    NodePluginProvider,
};
use serde_json::Value;

fn grants_for_manifest(manifest: &Manifest) -> GrantSet {
    let mut grants = GrantSet::default();
    grants.allow(GrantScope::ApiRead);
    grants.allow(GrantScope::ApiWrite);
    if manifest.permissions.all_documents.is_some() {
        grants.allow(GrantScope::AllDocuments);
    }
    if manifest.permissions.vcs_read.is_some() {
        grants.allow(GrantScope::VcsRead);
    }
    if manifest.permissions.background.is_some() {
        grants.allow(GrantScope::Background);
    }
    if manifest.permissions.programs.is_some() {
        grants.allow(GrantScope::Programs);
    }
    if manifest.permissions.presence.is_some() {
        grants.allow(GrantScope::Presence);
    }
    if !manifest.permissions.network_hosts.is_empty() {
        grants.allow(GrantScope::Network);
    }
    if !manifest.permissions.files.is_empty() {
        grants.allow(GrantScope::Files);
    }
    grants
}

type RpcHandler = Arc<dyn Fn(&str, &str, Value) -> Result<Value, PluginRpcError> + Send + Sync>;

/// L0 bridge tying enabled plugin manifests to `hikari_seams::{NodePluginProvider, EditorCompletionProvider}` and `PluginApiBridge`.
pub struct PluginRegistryBridge {
    manifests: RwLock<BTreeMap<String, (Manifest, PathBuf)>>,
    generation: AtomicU64,
    rpc_handler: RwLock<Option<RpcHandler>>,
    panel_events: Mutex<Vec<(String, String, &'static str)>>,
    trigger_chars: Vec<char>,
}

impl Default for PluginRegistryBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl PluginRegistryBridge {
    pub fn new() -> Self {
        Self {
            manifests: RwLock::new(BTreeMap::new()),
            generation: AtomicU64::new(1),
            rpc_handler: RwLock::new(None),
            panel_events: Mutex::new(Vec::new()),
            trigger_chars: vec!['\\', '{'],
        }
    }

    pub fn set_rpc_handler(&self, handler: RpcHandler) {
        let mut guard = self.rpc_handler.write().unwrap_or_else(|e| e.into_inner());
        *guard = Some(handler);
    }

    pub fn upsert_manifest(&self, manifest: Manifest, root: PathBuf) {
        let mut guard = self.manifests.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(manifest.id.clone(), (manifest, root));
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn remove_manifest(&self, plugin_id: &str) {
        let mut guard = self.manifests.write().unwrap_or_else(|e| e.into_inner());
        if guard.remove(plugin_id).is_some() {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Refuses an operation that the plugin's manifest has no permission for.
    pub fn check_grant(
        &self,
        plugin_id: &str,
        operation: &str,
        params: &Value,
    ) -> Result<(), PluginRpcError> {
        let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        let Some((manifest, _)) = guard.get(plugin_id) else {
            return Err(PluginRpcError::unknown_operation(operation));
        };
        check_rpc_grant(&grants_for_manifest(manifest), operation, params)
    }

    pub fn take_panel_events(&self) -> Vec<(String, String, &'static str)> {
        let mut guard = self.panel_events.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *guard)
    }

    fn read_node_lua(root: &Path, entry: &str) -> String {
        if entry.is_empty() {
            return String::new();
        }
        std::fs::read_to_string(root.join(entry)).unwrap_or_default()
    }
}

impl NodePluginProvider for PluginRegistryBridge {
    fn list_nodes(&self) -> Vec<NodePluginDescriptor> {
        let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::new();
        for (manifest, root) in guard.values() {
            let trusted = manifest.tier == TrustTier::Unrestricted;
            for node in &manifest.nodes {
                let inputs = node.inputs.iter().map(|p| p.name.clone()).collect();
                let outputs = node.outputs.iter().map(|p| p.name.clone()).collect();
                let entry = if node.file.is_empty() {
                    manifest.main.as_str()
                } else {
                    node.file.as_str()
                };
                out.push(NodePluginDescriptor {
                    id: format!("{}:{}", manifest.id, node.id),
                    name: node.title.clone(),
                    category: manifest.name.clone(),
                    summary: node.summary.clone(),
                    inputs,
                    outputs,
                    params_schema_json: "[]".to_owned(),
                    lua_source: Self::read_node_lua(root, entry),
                    trusted,
                });
            }
        }
        out
    }

    fn generation(&self) -> u64 {
        self.generation.load(Ordering::SeqCst)
    }
}

impl EditorCompletionProvider for PluginRegistryBridge {
    fn trigger_chars(&self, _field: EditorField) -> &[char] {
        &self.trigger_chars
    }

    fn completions(
        &self,
        _field: EditorField,
        text: &str,
        caret_utf8: usize,
        _trigger: Option<char>,
    ) -> Vec<CompletionItem> {
        let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        let prefix_slice = &text[..caret_utf8.min(text.len())];
        let mut items = Vec::new();
        for (manifest, _) in guard.values() {
            for snippet in &manifest.snippets {
                if !snippet.prefix.is_empty() && prefix_slice.ends_with(&snippet.prefix) {
                    let start = prefix_slice.len() - snippet.prefix.len();
                    items.push(CompletionItem {
                        label: snippet.title.clone(),
                        insert_text: snippet.insert.clone(),
                        detail: (!snippet.description.is_empty())
                            .then(|| snippet.description.clone()),
                        replace_range: start..prefix_slice.len(),
                    });
                }
            }
        }
        items
    }

    fn has_hover(&self, _field: EditorField) -> bool {
        let guard = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        guard.values().any(|(m, _)| m.hover.is_some())
    }

    fn hover(&self, _field: EditorField, _text: &str, _offset_utf8: usize) -> Option<HoverInfo> {
        None
    }
}

impl PluginApiBridge for PluginRegistryBridge {
    fn dispatch_rpc(
        &self,
        plugin_id: &str,
        method: &str,
        params: Value,
    ) -> Result<Value, PluginRpcError> {
        self.check_grant(plugin_id, method, &params)?;
        let handler = self
            .rpc_handler
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        match handler {
            Some(f) => f(plugin_id, method, params),
            None => Err(PluginRpcError::refused(
                "unavailable",
                "HikariSub offers no API here",
            )),
        }
    }

    fn notify_panel_ready(&self, plugin_id: &str, panel_id: &str) {
        let mut guard = self.panel_events.lock().unwrap_or_else(|e| e.into_inner());
        guard.push((plugin_id.to_owned(), panel_id.to_owned(), "ready"));
    }

    fn notify_panel_closed(&self, plugin_id: &str, panel_id: &str) {
        let mut guard = self.panel_events.lock().unwrap_or_else(|e| e.into_inner());
        guard.push((plugin_id.to_owned(), panel_id.to_owned(), "closed"));
    }
}
