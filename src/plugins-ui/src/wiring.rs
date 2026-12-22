use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{App, BorrowAppContext as _, Global, SharedString};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::registry::{Source, dev_key};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{ServiceCall, ServiceReply};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::process::{ConfinedHostLauncher, HostLaunchConfig};
use hikari_seams::MarkColour;
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogSpec,
    FileDialogOutcome, FileDialogRole, FileDialogService, I18nHandle, OpenFolderRequest,
    ToastHandle, ToastLevel,
};
use serde_json::{Value, json};

use crate::commands::refresh_plugin_commands;
use crate::dialogs::serve_dialog;
use crate::events::PluginEvents;
use crate::files::serve_files;
use crate::manager::PluginManagerController;
use crate::manifest_text::refusal_text;
use crate::panel::PANEL_PLUGINS;
use crate::panels::{COMMAND_PANEL_MENU, choose_panel_menu, dock_id};
use crate::processes::{
    PluginCall, answer_plugin, install_plugin_processes, release_edit_turn, sync_processes,
    take_edit_turn, tell_panel_drawn, tell_plugins_changed,
};
use crate::quick_input::{popup_operation, serve_popup};
use crate::runtime::{PluginRuntimeGlobal, PluginRuntimeState};
use crate::settings_page::set_plugin_setting;
use crate::status_items::{self, StatusItemOutcome};
use crate::surface::values::text;

pub const COMMAND_PLUGINS: &str = "GLOBAL_PLUGINS";
pub const COMMAND_INSTALL_DEV: &str = "PLUGINS_INSTALL_DEV";
pub(crate) const PLUGIN_API_VERSION: i64 = 1;

/// Shows a dock panel by id; supplied by the app, which owns the dock.
pub type ShowPanel = Arc<dyn Fn(&str, &mut App) + Send + Sync>;
/// Opens a modal question in the active main window.
pub type AskQuestion = Arc<dyn Fn(DialogSpec, &mut App) + Send + Sync>;

/// The installed plugin the Plugins panel shows next, asked for from elsewhere.
#[derive(Clone, Default)]
pub struct PluginsPanelRequest(pub Option<String>);

impl Global for PluginsPanelRequest {}

/// Whether this system lacks the sandbox, so that WebAssembly alone keeps a plugin to its permissions.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PluginsUnsandboxed(pub bool);

impl Global for PluginsUnsandboxed {}

/// A plugin's row marks in one open file's Grid.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PluginMarks {
    pub document: DocumentId,
    pub file: String,
    pub colour: MarkColour,
    pub lines: usize,
}

/// The app's side of a running plugin.
pub trait PluginApi {
    /// Answers an API, files or setting call that the plugins UI doesn't serve itself. Returns
    /// `None` when the reply will come later through [`answer_plugin`].
    fn answer(&self, call: &PluginCall, request: ServiceCall, cx: &mut App)
    -> Option<ServiceReply>;

    /// Runs an operation of the Hikari API as `plugin`, outside of anything its code asked for.
    fn call_as(
        &self,
        plugin: &str,
        operation: &str,
        params: Value,
        answer: PluginAnswer,
        cx: &mut App,
    );

    /// Gives the page of a web view panel a message; false when no page of it is loaded.
    fn post_to_page(&self, dock: &str, data: &Value, cx: &mut App) -> bool;

    /// Has the app announce `event` to the plugin with [`crate::emit_plugin_event`].
    fn subscribe(&self, plugin: &str, event: &str, cx: &mut App) -> Result<(), PluginRpcError>;

    fn marks(&self, plugin: &str, cx: &App) -> Vec<PluginMarks>;

    fn clear_marks(&self, plugin: &str, document: DocumentId, cx: &mut App);

    /// The plugin finished a command, an event or a timer.
    fn unit_ended(&self, plugin: &str, cx: &mut App);

    /// The plugin's process ended.
    fn stopped(&self, plugin: &str, cx: &mut App);
}

/// Takes a plugin's answer once it is there.
pub type PluginAnswer = Box<dyn FnOnce(&ServiceReply, &mut App)>;

#[derive(Clone, Default)]
pub struct PluginApiFallback(Option<Rc<dyn PluginApi>>);

impl Global for PluginApiFallback {}

impl PluginApiFallback {
    pub fn set(&mut self, api: Rc<dyn PluginApi>) {
        self.0 = Some(api);
    }

    pub(crate) fn of(cx: &App) -> Option<Rc<dyn PluginApi>> {
        cx.try_global::<Self>()?.0.clone()
    }

    fn answer(cx: &mut App, call: &PluginCall, request: ServiceCall) -> Option<ServiceReply> {
        match Self::of(cx) {
            Some(api) => api.answer(call, request, cx),
            None => Some(no_api()),
        }
    }
}

/// The files whose Grid rows `plugin` marks now.
pub fn plugin_marks(plugin: &str, cx: &App) -> Vec<PluginMarks> {
    PluginApiFallback::of(cx).map_or_else(Vec::new, |api| api.marks(plugin, cx))
}

pub fn clear_plugin_marks(plugin: &str, document: DocumentId, cx: &mut App) {
    if let Some(api) = PluginApiFallback::of(cx) {
        api.clear_marks(plugin, document, cx);
    }
}

#[derive(Clone)]
struct PluginsUiHooks {
    show_panel: ShowPanel,
    ask: AskQuestion,
}

impl gpui::Global for PluginsUiHooks {}

fn host_binary() -> PathBuf {
    let name = format!("hikari-plugin-host{}", std::env::consts::EXE_SUFFIX);
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(|dir| dir.join(&name)))
        .unwrap_or_else(|| PathBuf::from(name))
}

pub(crate) fn manager_for(rt: &PluginRuntimeGlobal) -> PluginManagerController {
    let user_dir = rt.with_state(|st| st.user_dir.clone());
    PluginManagerController::new(user_dir, PLUGIN_API_VERSION)
}

/// Registers every plugin in the user folder's `plugins.json` with the runtime; returns how many.
pub fn load_installed_plugins(rt: &PluginRuntimeGlobal) -> usize {
    let mut manager = manager_for(rt);
    let Ok(registry) = manager.registry() else {
        return 0;
    };
    let Some(installer) = manager.installer() else {
        return 0;
    };
    registry
        .keys()
        .filter(|id| load_plugin(rt, installer, id))
        .count()
}

/// Registers the plugin with the runtime as `plugins.json` has it; returns whether it is there.
pub(crate) fn load_plugin(rt: &PluginRuntimeGlobal, installer: &Installer, id: &str) -> bool {
    let Ok(registry) = installer.registry() else {
        return false;
    };
    let (Some(installed), Ok(manifest)) = (registry.get(id), installer.installed_manifest(id))
    else {
        return false;
    };
    let root = if installed.source == Source::Dev && !installed.path.is_empty() {
        PathBuf::from(&installed.path)
    } else {
        installer.code_folder(id)
    };
    let data_dir = installer.data_folder(id);
    let launch = (!manifest.wasm.is_empty()).then(|| HostLaunchConfig {
        host_binary: host_binary(),
        plugin_id: id.to_owned(),
        version: manifest.version.clone(),
        tier: manifest.tier,
        plugin_root: root.clone(),
        wasm_path: root.join(&manifest.wasm),
        compiled_dir: installer.compiled_folder(id),
        background: manifest.permissions.background.is_some(),
    });
    let snapshot = PluginRuntimeState::snapshot_from_installed(id, installed, manifest, data_dir);
    rt.with_state_mut(|st, bridge| st.register_plugin(bridge, snapshot, root, launch));
    true
}

/// Turns a plugin on or off, saves it in `plugins.json` and updates its contributions.
pub fn set_plugin_enabled(plugin_id: &str, enabled: bool, cx: &mut App) -> Result<(), String> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return Err("plugin runtime is not installed".to_owned());
    };
    let key = rt.with_state(|st| {
        st.plugins.get(plugin_id).map(|p| {
            if p.is_dev {
                dev_key(plugin_id)
            } else {
                plugin_id.to_owned()
            }
        })
    });
    if let Some(key) = key {
        manager_for(&rt).set_enabled(&key, enabled)?;
    }
    rt.with_state_mut(|st, bridge| st.set_plugin_enabled(bridge, plugin_id, enabled));
    rt.sync_plugin_shortcuts_to_keymap(plugin_id, cx);
    plugins_changed(cx);
    Ok(())
}

/// Brings processes, icons, menus, [`PluginRuntimeGlobal`]'s observers and every `on_plugins_changed` listener in line
/// with the plugins that are on.
pub fn plugins_changed(cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    sync_processes(&rt.with_state(PluginRuntimeState::wanted_processes), cx);
    rt.sync_own_icons_to_bridge(cx);
    refresh_plugin_commands(cx);
    cx.update_global::<PluginRuntimeGlobal, _>(|_, _| {});
    tell_plugins_changed(cx);
}

pub(crate) fn tr(cx: &App, id: &str, args: &[(&str, String)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    i18n.0.read(cx).runtime().format(id, &fluent)
}

fn toast(level: ToastLevel, text: String, cx: &mut App) {
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push(level, text, Some(Duration::from_secs(8)), cx);
        });
    }
}

/// Shows `title_ftl` and the reason a plugin change failed as an error toast.
pub fn report_error(title_ftl: &str, reason: &str, cx: &mut App) {
    let title = tr(cx, title_ftl, &[]);
    toast(ToastLevel::Error, format!("{title}\n{reason}"), cx);
}

/// Tells the user that a plugin wasn't started because its sandbox couldn't be set up.
pub fn report_sandbox_refusal(plugin_id: &str, why: &str, cx: &mut App) {
    let why = [("arg1", why.to_owned())];
    let reason = tr(cx, "plugins-sandbox-not-applied", &why);
    report_not_started(plugin_id, "plugins-didn-t-start-6ba6a093", reason, cx);
}

/// Tells the user that a plugin's program wasn't started because it can't be sandboxed here.
pub fn report_program_refusal(plugin_id: &str, why: &str, cx: &mut App) {
    let why = [("arg1", why.to_owned())];
    let reason = tr(cx, "plugins-its-program-wasn-t-started", &why);
    report_not_started(plugin_id, "plugins-a-program-didn-t-start", reason, cx);
}

/// Tells the user, once per reason, that a plugin's process wasn't started.
fn report_not_started(plugin_id: &str, title: &str, reason: String, cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    let name = rt.with_state_mut(|st, _| {
        let plugin = st.plugins.get_mut(plugin_id)?;
        let known = plugin.last_error.replace(reason.clone());
        (known.as_ref() != Some(&reason)).then(|| plugin.name.clone())
    });
    if let Some(name) = name {
        let title = tr(cx, title, &[("arg1", name)]);
        toast(ToastLevel::Error, format!("{title}\n{reason}"), cx);
        cx.refresh_windows();
    }
}

/// Shows the Plugins panel, at `plugin` when given.
pub fn open_plugins_panel(plugin: Option<&str>, cx: &mut App) {
    let Some(hooks) = cx.try_global::<PluginsUiHooks>().cloned() else {
        return;
    };
    if let Some(plugin) = plugin {
        cx.set_global(PluginsPanelRequest(Some(plugin.to_owned())));
    }
    (hooks.show_panel)(PANEL_PLUGINS, cx);
}

pub fn plugin_name(plugin: &str, cx: &App) -> String {
    cx.try_global::<PluginRuntimeGlobal>()
        .and_then(|rt| rt.with_state(|st| st.plugins.get(plugin).map(|p| p.name.clone())))
        .unwrap_or_else(|| plugin.to_owned())
}

/// Shows what a plugin says, or what happened to it, under its name.
pub(crate) fn notice(plugin: &str, level: ToastLevel, title: &str, detail: &str, cx: &mut App) {
    let name = plugin_name(plugin, cx);
    let text = if detail.is_empty() {
        title.to_owned()
    } else {
        format!("{title}\n{detail}")
    };
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |host, cx| {
            host.push_notice(level, name, text, cx);
        });
    }
}

fn ask_install(review: InstallReview, folder: PathBuf, cx: &mut App) {
    let Some(hooks) = cx.try_global::<PluginsUiHooks>().cloned() else {
        return;
    };
    let manifest = &review.package.manifest;
    let name = if manifest.name.is_empty() {
        manifest.id.clone()
    } else {
        manifest.name.clone()
    };
    let question = tr(
        cx,
        "plugins-load-from-its-folder",
        &[("arg1", name.clone()), ("arg2", manifest.version.clone())],
    );
    let detail = tr(
        cx,
        "plugins-a-dev-plugin-runs-from",
        &[("arg1", folder.display().to_string())],
    );
    let spec = DialogSpec {
        message: Some(SharedString::from(format!("{question}\n\n{detail}"))),
        buttons: vec![
            DialogButton {
                id: Cow::Borrowed("install"),
                label_ftl: Cow::Borrowed("plugins-load-dev-plugin"),
                role: DialogButtonRole::Primary,
            },
            DialogButton {
                id: Cow::Borrowed("cancel"),
                label_ftl: Cow::Borrowed("plugins-cancel"),
                role: DialogButtonRole::Cancel,
            },
        ],
        on_close: Some(Box::new(move |choice, cx| {
            if choice != Some("install") {
                return;
            }
            let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
                return;
            };
            match manager_for(&rt).load_dev(&folder) {
                Ok(_) => {
                    load_installed_plugins(&rt);
                    plugins_changed(cx);
                }
                Err(err) => toast(
                    ToastLevel::Error,
                    format!("{}\n{err}", tr(cx, "plugins-plugin-not-installed", &[])),
                    cx,
                ),
            }
        })),
        ..DialogSpec::new("pluginInstallQuestion", "plugins-load-dev-plugin")
    };
    (hooks.ask)(spec, cx);
}

fn pick_dev_folder(cx: &mut App) -> Result<(), CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let prompt = SharedString::from(tr(cx, "plugins-install-dev-plugin", &[]));
    backend.open_folders(
        OpenFolderRequest {
            role: FileDialogRole::Custom("pluginDev"),
            prompt_ftl: Cow::Borrowed("plugins-install-dev-plugin"),
            multiple: false,
            initial_dir: None,
        },
        PathBuf::new(),
        prompt,
        cx,
        Box::new(|outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(folder) = paths.into_iter().next() else {
                return;
            };
            install_dev_folder(&folder, cx);
        }),
    );
    Ok(())
}

/// Reviews the plugin in `folder` and asks before loading it as a dev plugin.
pub fn install_dev_folder(folder: &Path, cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    let manager = manager_for(&rt);
    let Some(installer) = manager.installer() else {
        toast(
            ToastLevel::Error,
            tr(cx, "plugins-plugins-need-a-user-folder", &[]),
            cx,
        );
        return;
    };
    match installer.review_dev(folder) {
        Ok(review) => ask_install(review, folder.to_path_buf(), cx),
        Err(refusal) => {
            let why = cx
                .try_global::<I18nHandle>()
                .map(|i18n| refusal_text(&refusal, i18n.0.read(cx).runtime()))
                .unwrap_or_default();
            report_error("plugins-plugin-not-installed", &why, cx);
        }
    }
}

fn set_status_item(plugin: &str, params: &Value, cx: &mut App) -> ServiceReply {
    let refused =
        |kind: &str, message: &str| ServiceReply::refused(PluginRpcError::refused(kind, message));
    match status_items::set_status_item(plugin, params, cx) {
        StatusItemOutcome::Set => ServiceReply::value(&json!({ "item": params.get("item") })),
        StatusItemOutcome::NotRunning => refused("unavailable", "Plugin is not running."),
        StatusItemOutcome::UnknownItem => refused("not_found", "Unknown status item."),
        StatusItemOutcome::Empty => refused("invalid_params", "Status item change is empty."),
    }
}

fn parsed(json: &str) -> Result<Value, PluginRpcError> {
    serde_json::from_str(json).map_err(|err| PluginRpcError::invalid_params(err.to_string()))
}

fn render_panel(plugin: &str, panel: &str, tree: Value, cx: &mut App) -> ServiceReply {
    let dock = dock_id(plugin, panel);
    let rendered = cx
        .try_global::<PluginRuntimeGlobal>()
        .ok_or_else(|| PluginRpcError::refused("unavailable", "Plugin is not running."))
        .and_then(|rt| {
            rt.with_state_mut(|st, _| st.render_widget_panel(&dock, tree))
                .map_err(PluginRpcError::invalid_params)
        });
    match rendered {
        Ok(()) => {
            tell_panel_drawn(dock, cx);
            ServiceReply::done()
        }
        Err(error) => ServiceReply::refused(error),
    }
}

/// The services a plugin reaches through `api.call`. They are no API operations, so nobody else can.
pub const PLUGIN_SERVICES: &[&str] = &[
    "panels.render",
    "panels.show",
    "panels.post",
    "dialogs.show",
    "dialogs.ask",
    "dialogs.close",
    "quick_pick.ask",
    "quick_pick.open",
    "quick_pick.update",
    "quick_pick.close",
    "input_box.ask",
    "input_box.open",
    "input_box.update",
    "input_box.close",
    "files.pick",
    "files.folder",
    "files.open",
    "files.entries",
    "net.fetch",
];

fn is_plugin_service(operation: &str) -> bool {
    PLUGIN_SERVICES.contains(&operation)
}

/// Serves one of [`PLUGIN_SERVICES`]; `None` when the answer comes later.
fn plugin_service(
    call: &PluginCall,
    service: &str,
    params: Value,
    cx: &mut App,
) -> Option<ServiceReply> {
    if let Some((kind, verb)) = popup_operation(service) {
        return serve_popup(call, kind, verb, &params, cx);
    }
    let panel = text(&params, "panel");
    match service {
        "panels.render" => Some(render_panel(
            call.plugin(),
            panel,
            params["tree"].clone(),
            cx,
        )),
        "panels.show" => Some(show_own_panel(call.plugin(), panel, cx)),
        "panels.post" => Some(post_to_own_page(call.plugin(), panel, &params["data"], cx)),
        "files.pick" | "files.folder" | "files.open" | "files.entries" => {
            serve_files(call, service, &params, cx);
            None
        }
        "net.fetch" => {
            let request = ServiceCall::NetCall {
                operation: service.to_owned(),
                params_json: params.to_string(),
            };
            PluginApiFallback::answer(cx, call, request)
        }
        _ => serve_dialog(call, service, &params, cx),
    }
}

fn show_own_panel(plugin: &str, panel: &str, cx: &mut App) -> ServiceReply {
    let dock = dock_id(plugin, panel);
    let known = cx.try_global::<PluginRuntimeGlobal>().is_some_and(|rt| {
        rt.with_state(|st| {
            st.widget_panels.contains_key(&dock) || st.webview_panels.contains_key(&dock)
        })
    });
    if !known {
        let message = format!("“{panel}” isn't a panel in hikari-plugin.json");
        return ServiceReply::refused(PluginRpcError::invalid_params(message));
    }
    if let Some(hooks) = cx.try_global::<PluginsUiHooks>().cloned() {
        cx.defer(move |cx| (hooks.show_panel)(&dock, cx));
    }
    ServiceReply::done()
}

fn post_to_own_page(plugin: &str, panel: &str, data: &Value, cx: &mut App) -> ServiceReply {
    let dock = dock_id(plugin, panel);
    let known = cx
        .try_global::<PluginRuntimeGlobal>()
        .is_some_and(|rt| rt.with_state(|st| st.webview_panels.contains_key(&dock)));
    if !known {
        let message = format!("“{panel}” isn't a web view panel in hikari-plugin.json");
        return ServiceReply::refused(PluginRpcError::invalid_params(message));
    }
    let api = PluginApiFallback::of(cx);
    let delivered = api.is_some_and(|api| api.post_to_page(&dock, data, cx));
    ServiceReply::value(&json!({ "delivered": delivered }))
}

/// Serves a call of an interface function whose service takes its `spec` as JSON.
fn spec_service(
    call: &PluginCall,
    service: &str,
    dialog: Option<&str>,
    spec_json: &str,
    cx: &mut App,
) -> Option<ServiceReply> {
    match parsed(spec_json) {
        Ok(spec) => {
            let params = match dialog {
                Some(dialog) => json!({ "dialog": dialog, "spec": spec }),
                None => spec,
            };
            plugin_service(call, service, params, cx)
        }
        Err(error) => Some(ServiceReply::refused(error)),
    }
}

fn check_grant(
    plugin: &str,
    operation: &str,
    params: &Value,
    cx: &App,
) -> Result<(), PluginRpcError> {
    cx.try_global::<PluginRuntimeGlobal>()
        .ok_or_else(|| PluginRpcError::refused("unavailable", "Plugin is not running."))?
        .registry_bridge()
        .check_grant(plugin, operation, params)
}

/// Runs what the page of a web view panel asks of the Hikari API. The services in [`PLUGIN_SERVICES`] are only
/// for the plugin's code.
pub fn call_from_page(
    plugin: &str,
    operation: &str,
    params: Value,
    answer: PluginAnswer,
    cx: &mut App,
) {
    let refusal = if is_plugin_service(operation) || operation.starts_with("files.") {
        Err(PluginRpcError::unknown_operation(operation))
    } else {
        check_grant(plugin, operation, &params, cx)
    };
    if let Err(error) = refusal {
        return answer(&ServiceReply::refused(error), cx);
    }
    if operation == "status_items.set" {
        let reply = set_status_item(plugin, &params, cx);
        return answer(&reply, cx);
    }
    match PluginApiFallback::of(cx) {
        Some(api) => api.call_as(plugin, operation, params, answer, cx),
        None => answer(&no_api(), cx),
    }
}

fn no_api() -> ServiceReply {
    ServiceReply::refused(PluginRpcError::refused(
        "unavailable",
        "HikariSub offers no API here",
    ))
}

fn api_call(
    call: &PluginCall,
    operation: String,
    params_json: String,
    cx: &mut App,
) -> Option<ServiceReply> {
    if is_plugin_service(&operation) {
        return match parsed(&params_json) {
            Ok(params) => plugin_service(call, &operation, params, cx),
            Err(error) => Some(ServiceReply::refused(error)),
        };
    }
    let plugin = call.plugin();
    let allowed = parsed(&params_json).and_then(|params| {
        if !operation.starts_with("files.") {
            check_grant(plugin, &operation, &params, cx)?;
        }
        Ok(params)
    });
    let params = match allowed {
        Ok(params) => params,
        Err(error) => return Some(ServiceReply::refused(error)),
    };
    if operation == "status_items.set" {
        return Some(set_status_item(plugin, &params, cx));
    }
    let request = ServiceCall::ApiCall {
        operation,
        params_json,
    };
    PluginApiFallback::answer(cx, call, request)
}

fn subscribe(plugin: &str, event: &str, cx: &mut App) -> ServiceReply {
    let events = cx.default_global::<PluginEvents>().clone();
    if events.hears(plugin, event) {
        return ServiceReply::done();
    }
    let api = PluginApiFallback::of(cx);
    match api.map_or(Ok(()), |api| api.subscribe(plugin, event, cx)) {
        Ok(()) => {
            events.subscribe(plugin, event);
            ServiceReply::done()
        }
        Err(error) => ServiceReply::refused(error),
    }
}

/// Keeps a setting for its own plugin; the manifest's rules can refuse the value.
pub fn keep_plugin_setting(
    plugin: &str,
    id: &str,
    value: Value,
    cx: &mut App,
) -> Result<(), PluginRpcError> {
    let known = cx.try_global::<PluginRuntimeGlobal>().map(|rt| {
        rt.with_state(|st| {
            let declared = st
                .plugins
                .get(plugin)
                .is_some_and(|p| p.manifest.settings.iter().any(|s| s.id == id));
            (declared, st.user_dir.is_some())
        })
    });
    match known {
        Some((true, true)) => set_plugin_setting(plugin, id, value, cx)
            .map_err(|reason| PluginRpcError::refused("refused", reason)),
        Some((false, _)) => Err(PluginRpcError::refused(
            "not_found",
            format!("“{id}” isn't a setting in hikari-plugin.json"),
        )),
        _ => Err(PluginRpcError::refused(
            "unavailable",
            "HikariSub can’t keep settings here",
        )),
    }
}

fn save_own_setting(plugin: &str, id: &str, value_json: &str, cx: &mut App) -> ServiceReply {
    match parsed(value_json).and_then(|value| keep_plugin_setting(plugin, id, value, cx)) {
        Ok(()) => ServiceReply::done(),
        Err(error) => ServiceReply::refused(error),
    }
}

/// Serves what a plugin asks of HikariSub. An answer that waits for the user is given later, through `call`.
pub(crate) fn serve(call: PluginCall, request: ServiceCall, cx: &mut App) {
    let plugin = call.plugin().to_owned();
    let reply = match request {
        ServiceCall::Notify { level, text, .. } => {
            let level = match level.as_str() {
                "error" => ToastLevel::Error,
                "warning" => ToastLevel::Warning,
                _ => ToastLevel::Info,
            };
            notice(&plugin, level, &text, "", cx);
            ServiceReply::done()
        }
        ServiceCall::PanelRender {
            panel_id,
            tree_json,
        } => match parsed(&tree_json) {
            Ok(tree) => render_panel(&plugin, &panel_id, tree, cx),
            Err(error) => ServiceReply::refused(error),
        },
        ServiceCall::Subscribe { event } => subscribe(&plugin, &event, cx),
        ServiceCall::EditLock => return take_edit_turn(call, cx),
        ServiceCall::EditUnlock => {
            release_edit_turn(&plugin, cx);
            ServiceReply::done()
        }
        ServiceCall::ApiCall {
            operation,
            params_json,
        } => match api_call(&call, operation, params_json, cx) {
            Some(reply) => reply,
            None => return,
        },
        ServiceCall::DialogShow {
            dialog_id,
            spec_json,
        } => {
            let shown = spec_service(&call, "dialogs.show", Some(&dialog_id), &spec_json, cx);
            match shown {
                Some(reply) => reply,
                None => return,
            }
        }
        ServiceCall::DialogAsk {
            dialog_id,
            spec_json,
        } => {
            let asked = spec_service(&call, "dialogs.ask", Some(&dialog_id), &spec_json, cx);
            match asked {
                Some(reply) => reply,
                None => return,
            }
        }
        ServiceCall::QuickPick { spec_json } => {
            match spec_service(&call, "quick_pick.ask", None, &spec_json, cx) {
                Some(reply) => reply,
                None => return,
            }
        }
        ServiceCall::InputBox { spec_json } => {
            match spec_service(&call, "input_box.ask", None, &spec_json, cx) {
                Some(reply) => reply,
                None => return,
            }
        }
        ServiceCall::SettingSet { id, value_json } => {
            save_own_setting(&plugin, &id, &value_json, cx)
        }
        ServiceCall::FilesCall {
            operation,
            params_json,
        } if operation.starts_with("files.") => match api_call(&call, operation, params_json, cx) {
            Some(reply) => reply,
            None => return,
        },
        request @ (ServiceCall::NetCall { .. } | ServiceCall::SettingGet { .. }) => {
            match PluginApiFallback::answer(cx, &call, request) {
                Some(reply) => reply,
                None => return,
            }
        }
        _ => ServiceReply::refused(PluginRpcError::unknown_operation("host service")),
    };
    answer_plugin(&call, &reply, cx);
}

/// Installs the plugin commands, loads installed plugins and wires `GLOBAL_PLUGINS` to the Plugins panel.
pub fn register_plugins_wiring(show_panel: ShowPanel, ask: AskQuestion, cx: &mut App) {
    cx.set_global(PluginsUiHooks {
        show_panel: Arc::clone(&show_panel),
        ask,
    });
    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
        if let Some(sandbox) = rt.sandbox() {
            install_plugin_processes(Arc::new(ConfinedHostLauncher(sandbox)), cx);
        }
        load_installed_plugins(&rt);
    }
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler(COMMAND_PLUGINS, |args, _, cx| {
                open_plugins_panel(args.get("plugin").and_then(Value::as_str), cx);
                Ok(Value::Null)
            });
            registry.register_handler(COMMAND_PANEL_MENU, |args, _, cx| {
                choose_panel_menu(args, cx);
                Ok(Value::Null)
            });
            registry.register_handler(COMMAND_INSTALL_DEV, |args, _, cx| {
                if let Some(folder) = args.get("folder").and_then(Value::as_str) {
                    install_dev_folder(Path::new(folder), cx);
                    return Ok(Value::Null);
                }
                pick_dev_folder(cx)?;
                Ok(Value::Null)
            });
            registry.set_availability(COMMAND_INSTALL_DEV, |cx| {
                let has_folder = cx
                    .try_global::<PluginRuntimeGlobal>()
                    .is_some_and(|rt| rt.with_state(|st| st.user_dir.is_some()));
                if has_folder {
                    CommandAvailability::Enabled
                } else {
                    CommandAvailability::Disabled(None)
                }
            });
        });
    }
    if cx.has_global::<PluginRuntimeGlobal>() {
        plugins_changed(cx);
    } else {
        refresh_plugin_commands(cx);
    }
}
