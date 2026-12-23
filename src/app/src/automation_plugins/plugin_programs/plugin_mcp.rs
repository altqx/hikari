use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{App, Global};
use hikari_ai::features::AiFeatures;
use hikari_ai::mcp_clients::{McpServerEntry, McpTransport, plugin_mcp_server_id};
use hikari_plugin_runtime::installer::Installer;
use hikari_plugin_runtime::programs::PluginPrograms;

use super::{PluginEntry, Shared, launch_program, lock};

/// The AI features that use the MCP servers of plugins.
pub(crate) struct PluginMcpUser(pub(crate) AiFeatures);

impl Global for PluginMcpUser {}

pub(super) fn start_through(programs: &Arc<PluginPrograms>, shared: &Arc<Shared>, cx: &App) {
    let Some(user) = cx.try_global::<PluginMcpUser>() else {
        return;
    };
    let (programs, shared) = (Arc::clone(programs), Arc::clone(shared));
    user.0.set_plugin_mcp_start(Arc::new(move |plugin, server| {
        let program = lock(&shared.plugins).get(plugin).and_then(|entry| {
            let mut servers = entry.manifest.mcp_servers.iter();
            servers
                .find(|declared| declared.id == server)
                .map(|declared| declared.program.clone())
        });
        launch_program(&programs, plugin, program)
    }));
}

/// Counts the restarts of each plugin, so the AI connects again to servers that have ended.
#[derive(Default)]
pub(super) struct PluginMcpServers {
    restarts: i64,
    of_plugin: BTreeMap<String, i64>,
}

impl PluginMcpServers {
    pub(super) fn restarted(&mut self, plugin: &str) {
        self.restarts += 1;
        self.of_plugin.insert(plugin.to_owned(), self.restarts);
    }

    pub(super) fn offer(&self, plugins: &[(String, PluginEntry)], cx: &App) {
        if let Some(user) = cx.try_global::<PluginMcpUser>() {
            user.0.set_plugin_mcp_servers(self.entries(plugins));
        }
    }

    fn entries(&self, plugins: &[(String, PluginEntry)]) -> Vec<McpServerEntry> {
        let mut by_name: Vec<_> = plugins.iter().collect();
        by_name.sort_by_key(|(_, entry)| entry.name.to_lowercase());
        by_name
            .into_iter()
            .flat_map(|(id, entry)| {
                let servers = entry.manifest.mcp_servers.iter();
                servers.map(|server| McpServerEntry {
                    id: plugin_mcp_server_id(id, &server.id),
                    name: format!("{} ({})", server.title, entry.name),
                    transport: McpTransport::Stdio,
                    revision: self.of_plugin.get(id).copied().unwrap_or_default(),
                    plugin: id.clone(),
                    plugin_server: server.id.clone(),
                    ..McpServerEntry::default()
                })
            })
            .collect()
    }
}

/// Forgets which servers the user turned on in plugins that are no longer installed.
pub(super) fn forget_uninstalled(installer: &Installer, cx: &App) {
    if let Some(user) = cx.try_global::<PluginMcpUser>()
        && let Ok(registry) = installer.registry()
    {
        user.0
            .keep_plugin_mcp_choices(&registry.into_keys().collect());
    }
}
