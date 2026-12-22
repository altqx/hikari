#![forbid(unsafe_code)]

pub mod controller;
pub mod coordination;
pub mod events;
pub mod installing;
pub mod manager;
mod manifest_text;
pub mod market;
pub mod market_client;
mod market_view;
pub mod marketplace;
pub mod panel;
pub mod processes;
mod question;
pub mod runtime;
pub mod settings_page;
pub mod status_items;
pub mod widget_panel;
pub mod wiring;

use gpui::{App, BorrowAppContext as _};
use hikari_shell::{PanelRegistrationStore, SettingsPageRegistry};

pub use controller::{
    InstalledRow, PluginDetailsViewModel, PluginsPanelController, PluginsTab, SelectedPluginTarget,
};
pub use events::{PluginEvents, emit_plugin_event, emit_program_event};
pub use installing::{
    PluginContentChecks, PluginFilesGuard, ask_uninstall, install_dev_folder, install_package_file,
    install_reviewed, pick_plugin_package, plugin_installer,
};
pub use manifest_text::{package_read_text, refusal_text};
pub use market::{MarketplaceHandle, follow_install_link, install_marketplace, start_marketplace};
pub use panel::{
    CMD_OPEN_PLUGIN_SETTINGS, PANEL_PLUGINS, PluginsPanelRegistration, PluginsPanelView,
};
pub use processes::{
    PluginCall, PluginsChanged, answer_plugin, cancel_plugin_job, deliver_to_plugin,
    end_all_processes, force_stop_plugin, on_plugins_changed, plugin_answers_user,
    plugin_process_state, queue_plugin_command, set_start_settings, start_plugin,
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
pub use widget_panel::{PluginWidgetPanelRegistration, PluginWidgetPanelView};
pub use wiring::{
    AskQuestion, COMMAND_INSTALL_DEV, COMMAND_INSTALL_FILE, COMMAND_PLUGINS, PluginApi,
    PluginApiFallback, PluginMarks, PluginsUnsandboxed, QuestionAnswer, ShowPanel,
    clear_plugin_marks, plugin_marks, plugins_changed, register_plugins_wiring,
    report_program_refusal, report_sandbox_refusal, run_plugin_command, set_plugin_enabled,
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
