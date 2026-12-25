#![forbid(unsafe_code)]

pub mod commands;
pub mod controller;
pub mod coordination;
mod dev_reload;
mod dialogs;
pub mod events;
pub mod files;
mod formats;
mod installed_icon;
pub mod installing;
mod jobs;
pub mod manager;
mod manifest_text;
pub mod market;
pub mod market_client;
mod market_view;
pub mod marketplace;
mod package_files;
pub mod panel;
pub mod panels;
pub mod processes;
mod program_control;
mod question;
pub mod quick_input;
pub mod runtime;
pub mod settings_page;
mod stand_in;
pub mod status_items;
mod suggestions;
mod surface;
pub mod sync_approval;
mod theme_copy;
mod themes;
pub mod widget_panel;
pub mod wiring;

use gpui::{App, BorrowAppContext as _};
use hikari_shell::{PanelRegistrationStore, SettingsPageRegistry};

pub use commands::{
    AiToolRefusal, CommandConditions, PluginApiCommand, PluginPaletteCommand, api_commands,
    command_facts, palette_commands, run_ai_tool, run_palette_command,
};
pub use controller::{ChosenPlugin, PluginsPanelController, PluginsTab, SelectedPluginTarget};
pub use events::{PluginEvents, emit_plugin_event, emit_program_event};
pub use files::{PluginFileAccess, PluginFileAccessHandle, forget_plugin_folder};
pub use formats::{
    FormatProblem, PluginFormat, export_through_plugin, import_through_plugin, plugin_formats,
};
pub use installing::{
    PluginContentChecks, PluginFilesGuard, ask_uninstall, install_dev_folder, install_package_file,
    install_reviewed, pick_plugin_package, plugin_installer,
};
pub use manifest_text::{package_read_text, refusal_text};
pub use market::{MarketplaceHandle, follow_install_link, install_marketplace, start_marketplace};
pub use package_files::package_file;
pub use panel::{PANEL_PLUGINS, PluginsPanelRegistration, PluginsPanelView};
pub use panels::{
    COMMAND_PANEL_MENU, PluginPanel, ShownMark, plugin_panel_about, plugin_panel_menu,
    plugin_panel_missing, plugin_panels, send_page_message,
};
pub use processes::{
    PluginCall, PluginsChanged, answer_plugin, cancel_plugin_job, deliver_to_plugin,
    end_all_processes, force_stop_plugin, let_plugins_start, on_plugins_changed,
    once_plugins_may_start, plugin_answers_user, plugin_process_state, queue_plugin_command,
    set_start_settings, start_plugin,
};
pub use program_control::{
    PluginProgram, PluginProgramControl, PluginProgramControls, PluginProgramState, StoppedServer,
};
pub use quick_input::PluginQuickInput;
pub use runtime::{
    DeclarativePanelState, ManagedPluginSnapshot, PluginRuntimeGlobal, PluginRuntimeState,
    RememberedFolder, RetiredBuiltInPlugin, StatusItemState, WindowProject,
    resolved_panel_icon_role,
};
pub use settings_page::{
    PLUGINS_SETTINGS_PAGE_ID, PLUGINS_SETTINGS_PAGE_ORDER, PluginSecretsGlobal,
    PluginsSettingsPageRegistration, PluginsSettingsPageView, ProjectPluginSettings,
    ProjectPluginSettingsGlobal, plugin_secrets, set_plugin_setting,
};
pub use stand_in::panel_stand_in;
pub use status_items::{StatusItemOutcome, set_status_item};
pub use suggestions::{
    EditorPlace, complete_with_plugins, hover_with_plugins, plugins_complete, plugins_hover,
};
pub use sync_approval::{
    PluginSyncApprovalController, PluginSyncApprovalHandle, install_plugin_sync_approval,
    plugin_sync_approval_controller,
};
pub use widget_panel::{PluginWidgetPanelRegistration, PluginWidgetPanelView};
pub use wiring::{
    AskQuestion, COMMAND_INSTALL_DEV, COMMAND_INSTALL_FILE, COMMAND_PLUGINS, PLUGIN_SERVICES,
    PluginAnswer, PluginApi, PluginApiFallback, PluginMarks, PluginsUnsandboxed, QuestionAnswer,
    ShowPanel, call_from_page, clear_plugin_marks, keep_plugin_setting, open_plugins_panel,
    plugin_marks, plugin_name, plugins_changed, register_plugins_wiring, report_program_refusal,
    report_sandbox_refusal, set_plugin_enabled, set_window_projects,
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
