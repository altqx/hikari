use hikari_plugin_protocol::manifest::{DEFAULT_PANEL_ICON, TrustTier};

use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeState, RetiredBuiltInPlugin};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PluginsTab {
    #[default]
    Installed,
    Marketplace,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectedPluginTarget {
    Installed(String),
    RetiredBuiltIn(String),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InstalledRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub icon_role: String,
    pub enabled: bool,
    pub full_trust: bool,
    pub official: bool,
    pub is_dev: bool,
    pub revoked: bool,
    pub has_update: bool,
    pub has_error: bool,
}

/// View model for the Plugins details pane (#1657: link-only `"Settings…"` to Settings › Plugins › <name>).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginDetailsViewModel {
    pub id: String,
    pub name: String,
    pub version: String,
    pub author: String,
    pub summary: String,
    pub icon_role: String,
    pub enabled: bool,
    pub full_trust: bool,
    pub official: bool,
    pub is_dev: bool,
    pub built_in_since: Option<String>,
    pub settings_link: Option<String>,
    pub permissions_count: usize,
    pub commands_count: usize,
    pub panels_count: usize,
    pub remembered_folders: usize,
    pub marked_lines: usize,
    pub held: String,
    pub last_good: String,
    pub auto_update: bool,
    pub from_marketplace: bool,
    pub rollback_version: Option<String>,
    pub revoked_reason: Option<String>,
    pub last_error: Option<String>,
    pub runs_code: bool,
}

/// Pure UI controller for the dockable right-side-bar Plugins extensions view (#1657).
#[derive(Clone, Debug, Default)]
pub struct PluginsPanelController {
    pub tab: PluginsTab,
    pub filter_query: String,
    pub selected: Option<SelectedPluginTarget>,
}

impl PluginsPanelController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_tab(&mut self, tab: PluginsTab) {
        self.tab = tab;
    }

    pub fn set_filter(&mut self, query: impl Into<String>) {
        self.filter_query = query.into();
    }

    pub fn select(&mut self, target: Option<SelectedPluginTarget>) {
        self.selected = target;
    }

    /// Selects the first installed plugin when the selected one is gone.
    pub fn choose_a_plugin(&mut self, state: &PluginRuntimeState) {
        let gone = match &self.selected {
            None => true,
            Some(SelectedPluginTarget::Installed(id)) => {
                !state.listed_plugins().contains_key(id.as_str())
            }
            Some(_) => false,
        };
        if gone && self.tab == PluginsTab::Installed {
            self.selected = self
                .installed_rows(state)
                .first()
                .map(|row| SelectedPluginTarget::Installed(row.id.clone()));
        }
    }

    pub fn installed_rows(&self, state: &PluginRuntimeState) -> Vec<InstalledRow> {
        let q = self.filter_query.trim().to_ascii_lowercase();
        state
            .listed_plugins()
            .values()
            .filter(|p| {
                q.is_empty()
                    || p.name.to_ascii_lowercase().contains(&q)
                    || p.id.to_ascii_lowercase().contains(&q)
                    || p.summary.to_ascii_lowercase().contains(&q)
            })
            .map(|p| InstalledRow {
                id: p.id.clone(),
                name: p.name.clone(),
                version: p.version.clone(),
                summary: p.summary.clone(),
                icon_role: p.icon_role.clone(),
                enabled: p.enabled,
                full_trust: p.tier == TrustTier::Unrestricted,
                official: p.official,
                is_dev: p.is_dev,
                revoked: p.revoked_reason.is_some(),
                has_update: !p.held.is_empty(),
                has_error: p.last_error.is_some(),
            })
            .collect()
    }

    pub fn retired_rows(&self, state: &PluginRuntimeState) -> Vec<RetiredBuiltInPlugin> {
        let q = self.filter_query.trim().to_ascii_lowercase();
        state
            .retired_built_ins
            .iter()
            .filter(|r| {
                q.is_empty()
                    || r.name.to_ascii_lowercase().contains(&q)
                    || r.id.to_ascii_lowercase().contains(&q)
            })
            .cloned()
            .collect()
    }

    pub fn details(&self, state: &PluginRuntimeState) -> Option<PluginDetailsViewModel> {
        match self.selected.as_ref()? {
            SelectedPluginTarget::Installed(id) => state
                .listed_plugins()
                .get(id.as_str())
                .map(|p| details_from_snapshot(p)),
            SelectedPluginTarget::RetiredBuiltIn(id) => {
                let r = state.retired_built_ins.iter().find(|r| &r.id == id)?;
                Some(PluginDetailsViewModel {
                    id: r.id.clone(),
                    name: r.name.clone(),
                    version: r.built_in_since.clone(),
                    author: String::new(),
                    summary: String::new(),
                    icon_role: DEFAULT_PANEL_ICON.to_owned(),
                    enabled: true,
                    full_trust: false,
                    official: true,
                    is_dev: false,
                    built_in_since: Some(r.built_in_since.clone()),
                    settings_link: None,
                    permissions_count: 0,
                    commands_count: 0,
                    panels_count: 0,
                    remembered_folders: 0,
                    marked_lines: 0,
                    held: String::new(),
                    last_good: String::new(),
                    auto_update: false,
                    from_marketplace: false,
                    rollback_version: None,
                    revoked_reason: None,
                    last_error: None,
                    runs_code: false,
                })
            }
        }
    }
}

fn details_from_snapshot(p: &ManagedPluginSnapshot) -> PluginDetailsViewModel {
    let perms = usize::from(p.manifest.permissions.all_documents.is_some())
        + usize::from(p.manifest.permissions.vcs_read.is_some())
        + usize::from(p.manifest.permissions.background.is_some())
        + usize::from(p.manifest.permissions.programs.is_some())
        + usize::from(p.manifest.permissions.presence.is_some())
        + p.manifest.permissions.network_hosts.len()
        + p.manifest.permissions.files.len();
    PluginDetailsViewModel {
        id: p.id.clone(),
        name: p.name.clone(),
        version: p.version.clone(),
        author: p.author.clone(),
        summary: p.summary.clone(),
        icon_role: p.icon_role.clone(),
        enabled: p.enabled,
        full_trust: p.tier == TrustTier::Unrestricted,
        official: p.official,
        is_dev: p.is_dev,
        built_in_since: None,
        settings_link: p
            .manifest
            .settings
            .first()
            .map(|setting| format!("hikarisub://settings/plugin.{}.{}", p.id, setting.id)),
        permissions_count: perms,
        commands_count: p.manifest.commands.len(),
        panels_count: p.manifest.panels.len(),
        remembered_folders: p.remembered_folders.len(),
        marked_lines: p.marked_lines,
        held: p.held.clone(),
        last_good: p.last_good.clone(),
        auto_update: p.auto_update,
        from_marketplace: p.from_marketplace,
        rollback_version: p.rollback_version.clone(),
        revoked_reason: p.revoked_reason.clone(),
        last_error: p.last_error.clone(),
        runs_code: !p.manifest.wasm.is_empty(),
    }
}
