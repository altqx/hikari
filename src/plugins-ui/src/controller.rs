use hikari_plugin_protocol::manifest::{DEFAULT_PANEL_ICON, TrustTier};
use hikari_plugin_runtime::marketplace::Listing;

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
    Marketplace(String),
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

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MarketplaceRow {
    pub id: String,
    pub name: String,
    pub version: String,
    pub summary: String,
    pub author: String,
    pub category: String,
    pub official: bool,
    pub installed_version: Option<String>,
    pub min_hikari_blocked: Option<String>,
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
    pub has_settings_link: bool,
    pub settings_target_section: String,
    pub permissions_count: usize,
    pub commands_count: usize,
    pub panels_count: usize,
    pub remembered_folders: usize,
    pub marked_lines: usize,
    pub update_version: Option<String>,
    pub update_needs_review: bool,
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
    pub category_filter: Option<String>,
    pub selected: Option<SelectedPluginTarget>,
    pub marketplace_listings: Vec<Listing>,
    pub marketplace_loading: bool,
    pub marketplace_error: Option<String>,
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

    pub fn set_category(&mut self, category: Option<String>) {
        self.category_filter = category;
    }

    pub fn select(&mut self, target: Option<SelectedPluginTarget>) {
        self.selected = target;
    }

    /// Selects the first installed plugin when the selected one is gone.
    pub fn choose_a_plugin(&mut self, state: &PluginRuntimeState) {
        let gone = match &self.selected {
            None => true,
            Some(SelectedPluginTarget::Installed(id)) => !state.plugins.contains_key(id),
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
            .plugins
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
                has_update: p.update_version.is_some(),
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

    pub fn marketplace_rows(
        &self,
        state: &PluginRuntimeState,
        app_version: &str,
    ) -> Vec<MarketplaceRow> {
        let q = self.filter_query.trim().to_ascii_lowercase();
        let cat = self.category_filter.as_deref();
        let mut out = Vec::new();
        for listing in &self.marketplace_listings {
            if let Some(c) = cat
                && !listing.categories.iter().any(|ec| ec == c)
            {
                continue;
            }
            let latest = listing.versions.first();
            let name = latest
                .map(|v| v.name.clone())
                .filter(|n| !n.is_empty())
                .unwrap_or_else(|| listing.id.clone());
            let summary = latest.map(|v| v.summary.clone()).unwrap_or_default();
            if !q.is_empty()
                && !name.to_ascii_lowercase().contains(&q)
                && !listing.id.to_ascii_lowercase().contains(&q)
                && !summary.to_ascii_lowercase().contains(&q)
            {
                continue;
            }
            let version = latest.map(|v| v.version.clone()).unwrap_or_default();
            let min_hikari_blocked = latest
                .and_then(|v| v.needs_newer_hikari(app_version))
                .map(|req| req.to_string());
            let installed_version = state.plugins.get(&listing.id).map(|p| p.version.clone());
            out.push(MarketplaceRow {
                id: listing.id.clone(),
                name,
                version,
                summary,
                author: listing.author_name.clone(),
                category: listing.categories.first().cloned().unwrap_or_default(),
                official: listing.author == "hikarisub",
                installed_version,
                min_hikari_blocked,
            });
        }
        out
    }

    pub fn details(&self, state: &PluginRuntimeState) -> Option<PluginDetailsViewModel> {
        match self.selected.as_ref()? {
            SelectedPluginTarget::Installed(id) => {
                let p = state.plugins.get(id)?;
                Some(details_from_snapshot(p))
            }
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
                    has_settings_link: false,
                    settings_target_section: String::new(),
                    permissions_count: 0,
                    commands_count: 0,
                    panels_count: 0,
                    remembered_folders: 0,
                    marked_lines: 0,
                    update_version: None,
                    update_needs_review: false,
                    rollback_version: None,
                    revoked_reason: None,
                    last_error: None,
                    runs_code: false,
                })
            }
            SelectedPluginTarget::Marketplace(id) => {
                let listing = self.marketplace_listings.iter().find(|e| &e.id == id)?;
                let latest = listing.versions.first();
                let name = latest
                    .map(|v| v.name.clone())
                    .filter(|n| !n.is_empty())
                    .unwrap_or_else(|| listing.id.clone());
                let version = latest.map(|v| v.version.clone()).unwrap_or_default();
                let summary = latest.map(|v| v.summary.clone()).unwrap_or_default();
                let installed = state.plugins.get(id);
                Some(PluginDetailsViewModel {
                    id: listing.id.clone(),
                    name,
                    version,
                    author: listing.author_name.clone(),
                    summary,
                    icon_role: DEFAULT_PANEL_ICON.to_owned(),
                    enabled: installed.is_some_and(|p| p.enabled),
                    full_trust: latest.is_some_and(|v| v.unrestricted),
                    official: listing.author == "hikarisub",
                    is_dev: false,
                    built_in_since: None,
                    has_settings_link: installed.is_some(),
                    settings_target_section: format!("plugins.{}", listing.id),
                    permissions_count: 0,
                    commands_count: 0,
                    panels_count: 0,
                    remembered_folders: 0,
                    marked_lines: 0,
                    update_version: None,
                    update_needs_review: false,
                    rollback_version: None,
                    revoked_reason: listing.revoked.as_ref().map(|r| r.reason.clone()),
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
        has_settings_link: !p.manifest.settings.is_empty(),
        settings_target_section: format!("plugins.{}", p.id),
        permissions_count: perms,
        commands_count: p.manifest.commands.len(),
        panels_count: p.manifest.panels.len(),
        remembered_folders: p.remembered_folders.len(),
        marked_lines: p.marked_lines,
        update_version: p.update_version.clone(),
        update_needs_review: p.update_needs_review,
        rollback_version: p.rollback_version.clone(),
        revoked_reason: p.revoked_reason.clone(),
        last_error: p.last_error.clone(),
        runs_code: !p.manifest.wasm.is_empty(),
    }
}
