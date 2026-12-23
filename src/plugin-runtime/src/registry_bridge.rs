use std::collections::BTreeMap;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{RwLock, RwLockWriteGuard};

use hikari_minisign::parse_public_key;
use hikari_plugin_protocol::grants::{GrantScope, GrantSet, path_inside};
use hikari_plugin_protocol::manifest::{Manifest, NodeContribution, NodePort};
use hikari_plugin_protocol::rpc::{PluginRpcError, check_rpc_grant};
use hikari_seams::{
    BlockedNodePlugin, CompletionItem, EditorCompletionProvider, EditorField, HoverInfo,
    NodePluginBlock, NodePluginDescriptor, NodePluginListing, NodePluginPort, NodePluginProvider,
};
use serde_json::Value;

use crate::protocol_public_key;

const MAX_NODE_CODE_BYTES: u64 = 1 << 20;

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

/// L0 bridge tying enabled plugin manifests to `hikari_seams::{NodePluginProvider, EditorCompletionProvider}`.
pub struct PluginRegistryBridge {
    manifests: RwLock<BTreeMap<String, (Manifest, PathBuf)>>,
    nodes_off: RwLock<BTreeMap<String, String>>,
    generation: AtomicU64,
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
            nodes_off: RwLock::new(BTreeMap::new()),
            generation: AtomicU64::new(1),
            trigger_chars: vec!['\\', '{'],
        }
    }

    pub fn upsert_manifest(&self, manifest: Manifest, root: PathBuf) {
        self.nodes_off().remove(&manifest.id);
        let mut guard = self.manifests.write().unwrap_or_else(|e| e.into_inner());
        guard.insert(manifest.id.clone(), (manifest, root));
        self.generation.fetch_add(1, Ordering::SeqCst);
    }

    pub fn remove_manifest(&self, plugin_id: &str) {
        let mut guard = self.manifests.write().unwrap_or_else(|e| e.into_inner());
        let nodes_were_off = self.nodes_off().remove(plugin_id).is_some();
        if guard.remove(plugin_id).is_some() || nodes_were_off {
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    /// Keeps only the nodes of a plugin whose code doesn't run.
    pub fn keep_nodes(&self, manifest: &Manifest, root: PathBuf) {
        let only_nodes = Manifest {
            id: manifest.id.clone(),
            name: manifest.name.clone(),
            nodes: manifest.nodes.clone(),
            ..Manifest::default()
        };
        self.upsert_manifest(only_nodes, root);
    }

    /// Lists an installed plugin's nodes as not running, until its manifest is set again or removed.
    pub fn turn_nodes_off(&self, manifest: &Manifest) {
        if !manifest.nodes.is_empty() {
            self.nodes_off()
                .insert(manifest.id.clone(), manifest.name.clone());
            self.generation.fetch_add(1, Ordering::SeqCst);
        }
    }

    fn nodes_off(&self) -> RwLockWriteGuard<'_, BTreeMap<String, String>> {
        self.nodes_off.write().unwrap_or_else(|e| e.into_inner())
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
}

/// Whether the nodes of an installed plugin run. Its tier doesn't matter, because their Lua runs
/// in the sandbox either way.
pub fn plugin_nodes_run(
    manifest: &Manifest,
    enabled: bool,
    revoked: bool,
    installed_key: Option<&str>,
) -> bool {
    let signed_as_installed = installed_key
        .and_then(parse_public_key)
        .is_none_or(|key| manifest.public_key.as_ref().map(protocol_public_key) == Some(key));
    enabled && !revoked && signed_as_installed
}

fn node_descriptors(
    manifest: &Manifest,
    root: &Path,
) -> Result<Vec<NodePluginDescriptor>, NodePluginBlock> {
    let ports = |ports: &[NodePort]| {
        ports
            .iter()
            .map(|port| NodePluginPort {
                name: port.name.clone(),
                port_type: port.port_type.clone(),
                fallback_json: (!port.fallback.is_null()).then(|| port.fallback.to_string()),
            })
            .collect()
    };
    manifest
        .nodes
        .iter()
        .map(|node| {
            Ok(NodePluginDescriptor {
                plugin: manifest.id.clone(),
                plugin_name: manifest.name.clone(),
                node: node.id.clone(),
                title: node.title.clone(),
                summary: node.summary.clone(),
                inputs: ports(&node.inputs),
                outputs: ports(&node.outputs),
                lua_source: read_node_code(root, node)?,
            })
        })
        .collect()
}

fn read_node_code(root: &Path, node: &NodeContribution) -> Result<String, NodePluginBlock> {
    let unreadable = || NodePluginBlock::Unreadable {
        node: node.id.clone(),
        file: node.file.clone(),
    };
    let path = path_inside(root, &node.file).map_err(|_| unreadable())?;
    let mut code = Vec::new();
    std::fs::File::open(path)
        .and_then(|file| file.take(MAX_NODE_CODE_BYTES + 1).read_to_end(&mut code))
        .map_err(|_| unreadable())?;
    if code.len() as u64 > MAX_NODE_CODE_BYTES {
        return Err(NodePluginBlock::TooLarge {
            node: node.id.clone(),
            file: node.file.clone(),
        });
    }
    Ok(String::from_utf8_lossy(&code).into_owned())
}

impl NodePluginProvider for PluginRegistryBridge {
    fn list_nodes(&self) -> NodePluginListing {
        let manifests = self.manifests.read().unwrap_or_else(|e| e.into_inner());
        let off = self.nodes_off().clone();
        let mut listing = NodePluginListing::default();
        for (manifest, root) in manifests.values() {
            if off.contains_key(&manifest.id) {
                continue;
            }
            match node_descriptors(manifest, root) {
                Ok(nodes) => listing.nodes.extend(nodes),
                Err(block) => listing.blocked.push(BlockedNodePlugin {
                    plugin: manifest.id.clone(),
                    plugin_name: manifest.name.clone(),
                    block,
                }),
            }
        }
        listing.blocked.extend(
            off.into_iter()
                .map(|(plugin, plugin_name)| BlockedNodePlugin {
                    plugin,
                    plugin_name,
                    block: NodePluginBlock::Off,
                }),
        );
        listing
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
