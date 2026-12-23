use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, BorrowAppContext as _, Global, SharedString};
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::registry::{Source, dev_key};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{ServiceCall, ServiceReply};
use hikari_plugin_runtime::installer::{InstallReview, Installer};
use hikari_plugin_runtime::supervisor::{HostError, HostLaunchConfig};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, DialogButton, DialogButtonRole, DialogSpec,
    FileDialogOutcome, FileDialogRole, FileDialogService, I18nHandle, MenuContributions, MenuItem,
    OpenFolderRequest, ToastHandle, ToastLevel,
};
use serde_json::{Value, json};

use crate::events::PluginEvents;
use crate::manager::PluginManagerController;
use crate::manifest_text::refusal_text;
use crate::panel::PANEL_PLUGINS;
use crate::runtime::{CANCEL_GRACE, PluginRuntimeGlobal, PluginRuntimeState};
use crate::status_items::{
    StatusItemOutcome, StatusItemsTable, publish_status_items, refresh_status_items,
};

pub const COMMAND_PLUGINS: &str = "GLOBAL_PLUGINS";
pub const COMMAND_INSTALL_DEV: &str = "PLUGINS_INSTALL_DEV";
pub(crate) const PLUGIN_API_VERSION: i64 = 1;
const COMMAND_TIMEOUT: Duration = Duration::from_secs(30);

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

pub type PluginApiHandler = Rc<dyn Fn(&mut App, &str, ServiceCall) -> ServiceReply>;

/// Answers the API, files and setting calls of plugins that the plugins UI doesn't serve itself.
#[derive(Clone, Default)]
pub struct PluginApiFallback(Option<PluginApiHandler>);

impl Global for PluginApiFallback {}

impl PluginApiFallback {
    pub fn set(&mut self, handler: PluginApiHandler) {
        self.0 = Some(handler);
    }

    fn answer(&self, cx: &mut App, plugin: &str, call: ServiceCall) -> ServiceReply {
        match (self.0.as_ref(), &call) {
            (Some(handler), _) => handler(cx, plugin, call),
            (
                None,
                ServiceCall::ApiCall { operation, .. } | ServiceCall::FilesCall { operation, .. },
            ) => reply(false, Some(PluginRpcError::unknown_operation(operation))),
            (None, _) => reply(
                false,
                Some(PluginRpcError::unknown_operation("host service")),
            ),
        }
    }
}

#[derive(Clone)]
struct PluginsUiHooks {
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

fn manager_for(rt: &PluginRuntimeGlobal) -> PluginManagerController {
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
        plugin_root: root.clone(),
        wasm_path: root.join(&manifest.wasm),
        compiled_dir: installer.compiled_folder(id),
        data_dir: data_dir.clone(),
        cancel_grace: CANCEL_GRACE,
    });
    let snapshot = PluginRuntimeState::snapshot_from_installed(id, installed, manifest, data_dir);
    rt.with_state_mut(|st, bridge| st.register_plugin(bridge, snapshot, root, launch));
    true
}

/// Updates what plugins add to the rest of the app. Call it after a plugin was installed, removed,
/// turned on or turned off; [`PluginRuntimeGlobal`]'s observers hear of it too.
pub fn refresh_contributions(rt: &PluginRuntimeGlobal, cx: &mut App) {
    rt.sync_own_icons_to_bridge(cx);
    refresh_plugin_menu(cx);
    cx.update_global::<PluginRuntimeGlobal, _>(|_, _| {});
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
    rt.with_state_mut(|st, bridge| {
        st.set_plugin_enabled(bridge, plugin_id, enabled);
        if !enabled {
            st.supervisor.lock().stop(plugin_id);
        }
    });
    rt.sync_plugin_shortcuts_to_keymap(plugin_id, cx);
    refresh_contributions(&rt, cx);
    Ok(())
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

/// Tells the user, once per reason, that a plugin's process couldn't be started.
pub fn report_failed_start(plugin_id: &str, why: &str, cx: &mut App) {
    let title = "plugins-didn-t-start-6ba6a093";
    report_not_started(plugin_id, title, why.to_owned(), cx);
}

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

fn plugin_command_id(plugin_id: &str, command: &str) -> String {
    format!("plugin.{plugin_id}.{command}")
}

/// Runs a plugin command in its sandboxed host and reports a failure as a toast.
pub fn run_plugin_command(plugin_id: &str, command: &str, cx: &mut App) -> Result<Value, String> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return Err("plugin runtime is not installed".to_owned());
    };
    let supervisor = rt.with_state(|st| st.supervisor.clone());
    let result = supervisor.try_with(|sup| {
        sup.invoke_command(
            plugin_id,
            command,
            json!({}),
            COMMAND_TIMEOUT,
            &mut |plugin, call| answer_service(cx, plugin, call),
        )
    });
    result.map_err(|err| {
        if let HostError::SandboxUnavailable(why) = &err {
            report_sandbox_refusal(plugin_id, why, cx);
            return why.clone();
        }
        let name = rt.with_state(|st| {
            st.plugins
                .get(plugin_id)
                .map_or_else(|| plugin_id.to_owned(), |p| p.name.clone())
        });
        let text = format!("{name}: {err:?}");
        toast(ToastLevel::Error, text.clone(), cx);
        text
    })
}

/// Rebuilds the plugin commands placed in the Automation menu after `GLOBAL_PLUGINS`.
pub fn refresh_plugin_menu(cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    let commands: Vec<(String, String, String)> = rt.with_state(|st| {
        st.plugins
            .values()
            .filter(|p| p.enabled)
            .flat_map(|p| {
                p.manifest
                    .commands
                    .iter()
                    .map(|c| (p.id.clone(), c.id.clone(), c.title.clone()))
                    .collect::<Vec<_>>()
            })
            .collect()
    });
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            for (plugin, command, _) in &commands {
                let id = plugin_command_id(plugin, command);
                if registry.has_handler(&id) {
                    continue;
                }
                let (plugin, command) = (plugin.clone(), command.clone());
                registry.register_handler(&id, move |_, _, cx| {
                    run_plugin_command(&plugin, &command, cx).map_err(CommandError::Execution)
                });
            }
        });
    }
    let items: Vec<MenuItem> = commands
        .into_iter()
        .map(|(plugin, command, title)| {
            MenuItem::literal(
                plugin_command_id(&plugin, &command),
                title.replace('&', "&&"),
            )
            .into()
        })
        .collect();
    let mut placed = Vec::new();
    if !items.is_empty() {
        placed.push(MenuItem::Separator);
        placed.extend(items);
    }
    MenuContributions::set(cx, "automation", "10-plugin-commands", placed);
    refresh_status_items(cx);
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
                    refresh_contributions(&rt, cx);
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

enum ServiceWork {
    Notify {
        plugin: String,
        level: String,
        text: String,
    },
    Panel {
        plugin: String,
        panel: String,
        tree: Value,
    },
    StatusItems,
}

fn refusal(kind: &str, message: &str) -> ServiceReply {
    reply(
        false,
        Some(PluginRpcError {
            code: -32000,
            kind: kind.to_owned(),
            message: message.to_owned(),
        }),
    )
}

fn set_status_item(table: &StatusItemsTable, plugin: &str, params_json: &str) -> ServiceReply {
    let Ok(params) = serde_json::from_str::<Value>(params_json) else {
        return reply(
            false,
            Some(PluginRpcError::invalid_params("params aren't JSON")),
        );
    };
    match table.set(plugin, &params) {
        StatusItemOutcome::Set => ServiceReply {
            ok: true,
            payload_json: Some(json!({ "item": params.get("item") }).to_string()),
            error: None,
        },
        StatusItemOutcome::NotRunning => refusal("unavailable", "Plugin is not running."),
        StatusItemOutcome::UnknownItem => refusal("not_found", "Unknown status item."),
        StatusItemOutcome::Empty => refusal("invalid_params", "Status item change is empty."),
    }
}

fn reply(ok: bool, error: Option<PluginRpcError>) -> ServiceReply {
    ServiceReply {
        ok,
        payload_json: ok.then(|| "{}".to_owned()),
        error,
    }
}

struct ServiceWorkTx(mpsc::UnboundedSender<ServiceWork>);

impl Global for ServiceWorkTx {}

/// Answers a plugin host's synchronous service call on the UI thread.
pub fn answer_service(cx: &mut App, plugin: &str, call: ServiceCall) -> ServiceReply {
    let send_work = |cx: &App, work: ServiceWork| {
        if let Some(tx) = cx.try_global::<ServiceWorkTx>() {
            let _ = tx.0.unbounded_send(work);
        }
    };
    match call {
        ServiceCall::Notify { level, text, .. } => {
            send_work(
                cx,
                ServiceWork::Notify {
                    plugin: plugin.to_owned(),
                    level,
                    text,
                },
            );
            reply(true, None)
        }
        ServiceCall::PanelRender {
            panel_id,
            tree_json,
        } => match serde_json::from_str(&tree_json) {
            Ok(tree) => {
                send_work(
                    cx,
                    ServiceWork::Panel {
                        plugin: plugin.to_owned(),
                        panel: panel_id,
                        tree,
                    },
                );
                reply(true, None)
            }
            Err(err) => reply(false, Some(PluginRpcError::invalid_params(err.to_string()))),
        },
        ServiceCall::Subscribe { event } => {
            cx.default_global::<PluginEvents>()
                .subscribe(plugin, &event);
            reply(true, None)
        }
        ServiceCall::TimerSchedule { id, ms, repeating } => {
            cx.default_global::<PluginEvents>()
                .schedule(plugin, id, ms, repeating);
            reply(true, None)
        }
        ServiceCall::TimerCancel { id } => {
            cx.default_global::<PluginEvents>().cancel(plugin, id);
            reply(true, None)
        }
        ServiceCall::ApiCall {
            operation,
            params_json,
        } if operation == "status_items.set" => {
            let table = cx.default_global::<StatusItemsTable>().clone();
            let answer = set_status_item(&table, plugin, &params_json);
            if answer.ok {
                send_work(cx, ServiceWork::StatusItems);
            }
            answer
        }
        call @ (ServiceCall::ApiCall { .. }
        | ServiceCall::FilesCall { .. }
        | ServiceCall::SettingGet { .. }) => {
            let fallback = cx
                .try_global::<PluginApiFallback>()
                .cloned()
                .unwrap_or_default();
            fallback.answer(cx, plugin, call)
        }
        _ => reply(
            false,
            Some(PluginRpcError::unknown_operation("host service")),
        ),
    }
}

fn install_host_services(cx: &mut App) {
    let (tx, mut rx) = mpsc::unbounded::<ServiceWork>();
    cx.set_global(ServiceWorkTx(tx));
    cx.set_global(StatusItemsTable::default());
    cx.spawn(async move |cx| {
        while let Some(work) = rx.next().await {
            cx.update(|cx| match work {
                ServiceWork::Notify {
                    plugin,
                    level,
                    text,
                } => {
                    let level = match level.as_str() {
                        "error" => ToastLevel::Error,
                        "warning" => ToastLevel::Warning,
                        _ => ToastLevel::Info,
                    };
                    let name = cx
                        .try_global::<PluginRuntimeGlobal>()
                        .and_then(|rt| {
                            rt.with_state(|st| st.plugins.get(&plugin).map(|p| p.name.clone()))
                        })
                        .unwrap_or(plugin);
                    toast(level, format!("{name}\n{text}"), cx);
                }
                ServiceWork::Panel {
                    plugin,
                    panel,
                    tree,
                } => {
                    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
                        let dock_id = format!("plugin:{plugin}/{panel}");
                        let _ = rt.with_state_mut(|st, _| st.render_widget_panel(&dock_id, tree));
                    }
                    cx.refresh_windows();
                }
                ServiceWork::StatusItems => publish_status_items(cx),
            });
        }
    })
    .detach();
}

/// Installs the plugin commands, loads installed plugins and wires `GLOBAL_PLUGINS` to the Plugins panel.
pub fn register_plugins_wiring(show_panel: ShowPanel, ask: AskQuestion, cx: &mut App) {
    cx.set_global(PluginsUiHooks { ask });
    if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() {
        install_host_services(cx);
        load_installed_plugins(&rt);
    }
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            let show = Arc::clone(&show_panel);
            registry.register_handler(COMMAND_PLUGINS, move |args, _, cx| {
                if let Some(plugin) = args.get("plugin").and_then(Value::as_str) {
                    cx.set_global(PluginsPanelRequest(Some(plugin.to_owned())));
                }
                show(PANEL_PLUGINS, cx);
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
    match cx.try_global::<PluginRuntimeGlobal>().cloned() {
        Some(rt) => refresh_contributions(&rt, cx),
        None => refresh_plugin_menu(cx),
    }
}
