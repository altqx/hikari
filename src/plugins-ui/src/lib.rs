#![forbid(unsafe_code)]

pub mod controller;
pub mod coordination;
pub mod events;
pub mod installing;
pub mod manager;
mod manifest_text;
pub mod marketplace;
pub mod panel;
pub mod runtime;
pub mod settings_page;
pub mod status_items;
pub mod wiring;

use gpui::{App, BorrowAppContext as _};
use hikari_shell::{PanelRegistrationStore, SettingsPageRegistry};

pub use controller::{
    InstalledRow, MarketplaceRow, PluginDetailsViewModel, PluginsPanelController, PluginsTab,
    SelectedPluginTarget,
};
pub use events::{PluginEvents, emit_plugin_event, fire_plugin_timers};
pub use installing::{PluginContentChecks, PluginFilesGuard, install_reviewed, plugin_installer};
pub use manifest_text::{package_read_text, refusal_text};
pub use panel::{
    CMD_OPEN_PLUGIN_SETTINGS, PANEL_PLUGINS, PluginWidgetPanelRegistration, PluginWidgetPanelView,
    PluginsPanelRegistration, PluginsPanelView,
};
pub use runtime::{
    CANCEL_GRACE, DeclarativePanelState, ManagedPluginSnapshot, PROGRESS_COALESCE_INTERVAL,
    PluginJobEntry, PluginRuntimeGlobal, PluginRuntimeState, ProjectPluginCues, RememberedFolder,
    RetiredBuiltInPlugin, StatusItemState, resolved_panel_icon_role,
};
pub use settings_page::{
    PLUGINS_SETTINGS_PAGE_ID, PLUGINS_SETTINGS_PAGE_ORDER, PluginSecretsGlobal,
    PluginsSettingsPageRegistration, PluginsSettingsPageView, ProjectPluginSettings,
    ProjectPluginSettingsGlobal, plugin_secrets, set_plugin_setting,
};
pub use status_items::{
    PluginStatusBarItem, PluginStatusItemsSink, StatusItemsSink, StatusItemsTable,
};
pub use wiring::{
    AskQuestion, COMMAND_INSTALL_DEV, COMMAND_PLUGINS, PluginApiFallback, PluginsUnsandboxed,
    ShowPanel, answer_service, install_dev_folder, load_installed_plugins, register_plugins_wiring,
    report_failed_start, report_program_refusal, report_sandbox_refusal, run_plugin_command,
    set_plugin_enabled,
};

/// Installs [`PluginRuntimeGlobal`] and registers the right-side-bar Plugins panel (#1657)
/// and Settings › Plugins page (`order: 1150`) into the L2 shell registries.
pub fn register_plugins_ui(runtime: PluginRuntimeGlobal, cx: &mut App) {
    cx.set_global(runtime);
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(PluginsPanelRegistration);
        });
    }
    if cx.has_global::<SettingsPageRegistry>() {
        cx.update_global::<SettingsPageRegistry, _>(|registry, _| {
            registry.register(PluginsSettingsPageRegistration);
        });
    }
}
