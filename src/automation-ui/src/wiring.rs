use std::borrow::Cow;
use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Entity, Global, Modifiers,
    SharedString,
};
use hikari_automation::{measure_service_handler, script_file_name};
use hikari_i18n::FluentArgs;
use hikari_lua_protocol::ScriptState;
use hikari_settings::WindowId;
use hikari_shell::{
    CommandAvailability, CommandCaller, CommandError, CommandRegistry, FileDialogOutcome,
    FileDialogRole, FileDialogService, FileFilter, I18nHandle, KeymapChanged, KeymapHandle,
    LastDirMemory, MenuContributions, MenuItem, MenuOpenHooks, MenuRowExtras, MessageBoxSpec,
    MessageChoice, MessageChoiceRole, NoticeSeverity, OpenFileRequest, PanelRegistrationStore,
    ProjectChanged, ProjectsHandle, ServiceRegistryGlobal, ToastAction, ToastHandle, ToastLevel,
    ask_message, is_question_open, next_shell_window, shell_window_handle,
};
use serde_json::{Value, json};

use crate::macro_keys;
use crate::manager_view::{
    AutomationPanelRegistration, COMMAND_LOAD_SCRIPT, COMMAND_RELOAD_AUTOLOAD, COMMAND_REPEAT_LAST,
    COMMAND_RERUN_LAST,
};
use crate::panel::build_macro_menu_tree;
use crate::panel::{AutomationPanelController, MacroMenuNode, PANEL_AUTOMATION};
use crate::progress::ProgressCardState;
use crate::runtime::{
    AskedAbout, AutomationRuntime, AutomationRuntimeConfig, AutomationRuntimeEvent,
    AutomationRuntimeHandle, ScriptAnswer, ScriptQuestion, show_unapproved,
};

pub const COMMAND_LOAD_LAST_SCRIPT: &str = "GLOBAL_AUTOMATION_LOAD_LAST_SCRIPT";
pub const COMMAND_CANCEL_MACRO: &str = "GLOBAL_AUTOMATION_CANCEL_MACRO";
pub const COMMAND_SHOW_PANEL: &str = "GLOBAL_AUTOMATION_SHOW_PANEL";
pub const MACRO_COMMAND_PREFIX: &str = "automation.macro:";
const ASK_AGAIN: Duration = Duration::from_millis(250);
const AUTOMATION_MENU: &str = "automation";

/// Opens a panel in the dock; the app supplies it because the dock lives in the main window.
pub type ShowPanelHook = Arc<dyn Fn(&str, &mut App) + Send + Sync>;

/// Installs [`AutomationRuntimeHandle`], the Automation panel, the Automation menu commands and its macro entries.
pub fn register_automation_runtime(
    config: AutomationRuntimeConfig,
    show_panel: ShowPanelHook,
    cx: &mut App,
) -> Entity<AutomationRuntime> {
    let services = cx.try_global::<ServiceRegistryGlobal>().map(|services| {
        let measure = Some(Arc::clone(services.text_measure())).filter(|p| !p.is_noop());
        let outlines = Some(Arc::clone(services.glyph_outlines())).filter(|p| !p.is_noop());
        measure_service_handler(measure, outlines)
    });
    let runtime = cx.new(|cx| AutomationRuntime::new(config, services, cx));
    cx.set_global(AutomationRuntimeHandle(runtime.clone()));
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, _| {
            store.register(AutomationPanelRegistration);
        });
    }
    register_commands(show_panel, cx);

    let notice = Rc::new(RefCell::new(ProgressToast::default()));
    let finished = Rc::clone(&notice);
    cx.subscribe(
        &runtime,
        move |runtime, event: &AutomationRuntimeEvent, cx| {
            match event {
                AutomationRuntimeEvent::RunFinished { .. } => {
                    finished.borrow_mut().finish(&runtime, cx);
                }
                AutomationRuntimeEvent::Notice { error, message } => {
                    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
                        let level = if *error {
                            ToastLevel::Error
                        } else {
                            ToastLevel::Info
                        };
                        let text = message.clone();
                        toasts.update(cx, |host, cx| {
                            host.push(level, text, Some(Duration::from_secs(8)), cx);
                        });
                    }
                }
                AutomationRuntimeEvent::Ask => cx.defer({
                    let runtime = runtime.clone();
                    move |cx| show_question(&runtime, cx)
                }),
                AutomationRuntimeEvent::Changed => {}
            }
            sync_macro_menu(&runtime, cx);
            cx.refresh_windows();
        },
    )
    .detach();
    cx.observe(&runtime, move |runtime, cx| {
        notice.borrow_mut().sync(&runtime, cx);
    })
    .detach();
    if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
        let runtime = runtime.clone();
        cx.subscribe(&keymap, move |_, _: &KeymapChanged, cx| {
            sync_macro_menu(&runtime, cx);
        })
        .detach();
    }

    let checks = runtime.clone();
    MenuOpenHooks::add(cx, AUTOMATION_MENU, move |cx| {
        checks.update(cx, |rt, cx| rt.menu_opened(cx));
    });

    let shutdown = runtime.clone();
    cx.on_app_quit(move |cx| {
        shutdown.update(cx, |rt, _| rt.shutdown());
        async {}
    })
    .detach();

    let autoload = runtime.clone();
    cx.defer(move |cx| {
        if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
            let runtime = autoload.clone();
            cx.subscribe(&projects, move |_, _: &ProjectChanged, cx| {
                runtime.update(cx, |rt, cx| rt.projects_changed(cx));
            })
            .detach();
        }
        autoload.update(cx, |rt, cx| rt.autoload(cx));
    });
    runtime
}

const PATHS_SHOWN: usize = 8;

fn shown_paths(paths: &[String], cx: &App) -> String {
    let mut shown = paths[..paths.len().min(PATHS_SHOWN)].join("\n");
    let more = paths.len().saturating_sub(PATHS_SHOWN);
    if more > 0 {
        shown.push('\n');
        shown.push_str(&tr_count(cx, "automation-and-more", more));
    }
    shown
}

fn question_spec(question: &ScriptQuestion, cx: &App) -> MessageBoxSpec {
    let text = |id: &str| tr(cx, id, &[]);
    let paths: Vec<String> = question
        .files
        .iter()
        .map(|file| file.path.clone())
        .collect();
    let project = question.in_project;
    let count = |id: &str| tr_count(cx, id, paths.len());
    let wants = match &question.about {
        AskedAbout::Project => count("automation-this-project-wants-to-run"),
        AskedAbout::SubtitleFile => count("automation-this-subtitle-file-wants-to"),
        AskedAbout::NeededBy(script) => {
            let name = script_file_name(script).to_owned();
            tr(cx, "automation-needs-a-file-that-is-new", &[("arg1", name)])
        }
    };
    let warning = if project {
        "automation-load-project-scripts-only-if"
    } else {
        "automation-scripts-can-read-change-and"
    };
    let choice =
        |id: &str, label: &str, role, default| MessageChoice::new(id, text(label), role, default);
    let mut choices = Vec::new();
    if matches!(question.about, AskedAbout::NeededBy(_)) {
        let show = "automation-show-the-file";
        choices.push(choice("show", show, MessageChoiceRole::Accept, false));
    }
    let load = "automation-load";
    choices.push(choice("load", load, MessageChoiceRole::Accept, false));
    if !project {
        let always = if paths.len() == 1 {
            "automation-always-load-this-script"
        } else {
            "automation-always-load-these-scripts"
        };
        choices.push(choice("always", always, MessageChoiceRole::Accept, false));
    }
    choices.push(choice(
        "skip",
        "automation-don-t-load",
        MessageChoiceRole::Reject,
        true,
    ));
    MessageBoxSpec {
        title: text("automation-automation"),
        text: wants,
        detail: Some(format!("{}\n\n{}", text(warning), shown_paths(&paths, cx))),
        severity: NoticeSeverity::Warning,
        details: Some(paths.join("\n")),
        choices,
        ..MessageBoxSpec::default()
    }
}

fn shell_window(window: WindowId, cx: &App) -> Option<AnyWindowHandle> {
    shell_window_handle(window, cx)
        .or_else(|| shell_window_handle(next_shell_window(window, cx), cx))
}

/// The question to the user is on the screen or waits for its turn.
struct AskingUser;

impl Global for AskingUser {}

/// Asks the question whose turn it is, once no other question is open in its window.
pub(crate) fn show_question(runtime: &Entity<AutomationRuntime>, cx: &mut App) {
    if cx.has_global::<AskingUser>() {
        return;
    }
    let Some(question) = runtime.read(cx).question().cloned() else {
        return;
    };
    let Some(window) = shell_window(question.window, cx) else {
        return;
    };
    cx.set_global(AskingUser);
    let asked = window.update(cx, |_, window, cx| {
        let free = !is_question_open(window, cx);
        if free {
            let spec = question_spec(&question, cx);
            let runtime = runtime.clone();
            ask_message(spec, window, cx, move |choice, cx| {
                cx.remove_global::<AskingUser>();
                if let Some(choice) = choice {
                    take_answer(&runtime, &question, &choice, cx);
                }
                show_question(&runtime, cx);
            });
        }
        free
    });
    if asked.unwrap_or(false) {
        return;
    }
    let runtime = runtime.clone();
    cx.spawn(async move |cx| {
        cx.background_executor().timer(ASK_AGAIN).await;
        cx.update(|cx| {
            cx.remove_global::<AskingUser>();
            show_question(&runtime, cx);
        });
    })
    .detach();
}

fn take_answer(
    runtime: &Entity<AutomationRuntime>,
    question: &ScriptQuestion,
    choice: &str,
    cx: &mut App,
) {
    let answer = match choice {
        "show" => {
            for file in &question.files {
                show_unapproved(&file.path, cx);
            }
            return;
        }
        "load" => ScriptAnswer::Load,
        "always" => ScriptAnswer::AlwaysLoad,
        _ => ScriptAnswer::DontLoad,
    };
    runtime.update(cx, |rt, cx| rt.answer_question(question.id, answer, cx));
}

fn when(on: bool) -> CommandAvailability {
    if on {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

pub(crate) fn runtime(cx: &App) -> Result<Entity<AutomationRuntime>, CommandError> {
    cx.try_global::<AutomationRuntimeHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("automation runtime is not installed".to_owned()))
}

/// Lets an API caller run a command only while the script it runs is one the user let in.
pub(crate) fn script_guard(
    script: impl Fn(&AutomationRuntime) -> Option<String> + Send + Sync + 'static,
) -> impl Fn(&App) -> Result<(), String> + Send + Sync + 'static {
    move |cx| {
        let entity = runtime(cx).map_err(|error| error.to_string())?;
        let rt = entity.read(cx);
        match script(rt) {
            Some(path) if !rt.may_run_for_api(&path) => {
                Err("the script isn't loaded, or its file changed after it was loaded".to_owned())
            }
            _ => Ok(()),
        }
    }
}

fn register_commands(show_panel: ShowPanelHook, cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|registry, _| {
        registry.register_handler(COMMAND_LOAD_SCRIPT, |args, _window, cx| {
            let picked = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|_| CommandCaller::current(cx) == CommandCaller::User);
            if let Some(file) = picked {
                let rt = runtime(cx)?;
                rt.update(cx, |rt, cx| rt.load_script(std::path::Path::new(file), cx));
                return Ok(json!({ "path": file }));
            }
            pick_script(cx)?;
            Ok(Value::Null)
        });
        registry.register_handler(COMMAND_RELOAD_AUTOLOAD, |_, _, cx| {
            let caller = CommandCaller::current(cx);
            runtime(cx)?.update(cx, |rt, cx| rt.reload_autoload(caller, cx));
            Ok(Value::Null)
        });
        registry.register_handler(COMMAND_LOAD_LAST_SCRIPT, |_, _, cx| {
            let caller = CommandCaller::current(cx);
            let ran = runtime(cx)?.update(cx, |rt, cx| {
                rt.run_last_loaded(caller, cx);
                rt.running()
            });
            Ok(json!({ "ran": ran }))
        });
        registry.set_api_guard(
            COMMAND_LOAD_LAST_SCRIPT,
            script_guard(AutomationRuntime::last_loaded_script),
        );
        registry.register_handler(COMMAND_RERUN_LAST, |_, _, cx| {
            let ran = runtime(cx)?.update(cx, |rt, cx| rt.rerun_last(cx));
            Ok(json!({ "ran": ran }))
        });
        registry.set_api_guard(
            COMMAND_RERUN_LAST,
            script_guard(AutomationRuntime::last_macro_script),
        );
        registry.register_handler(COMMAND_REPEAT_LAST, |_, _, cx| {
            let ran = runtime(cx)?.update(cx, |rt, cx| rt.repeat_last(cx));
            Ok(json!({ "ran": ran }))
        });
        registry.set_api_guard(
            COMMAND_REPEAT_LAST,
            script_guard(AutomationRuntime::last_run_script),
        );
        registry.register_handler(COMMAND_CANCEL_MACRO, |_, _, cx| {
            runtime(cx)?.update(cx, |rt, cx| rt.cancel_run(cx));
            Ok(Value::Null)
        });
        let show = Arc::clone(&show_panel);
        registry.register_handler(COMMAND_SHOW_PANEL, move |_, _, cx| {
            show(PANEL_AUTOMATION, cx);
            Ok(Value::Null)
        });
        let probe = |f: fn(&AutomationRuntime) -> CommandAvailability| {
            move |cx: &App| {
                cx.try_global::<AutomationRuntimeHandle>()
                    .map_or(CommandAvailability::Disabled(None), |h| f(h.0.read(cx)))
            }
        };
        registry.set_availability(COMMAND_RELOAD_AUTOLOAD, probe(|rt| when(!rt.running())));
        registry.set_availability(COMMAND_LOAD_LAST_SCRIPT, probe(|rt| when(!rt.running())));
        registry.set_availability(COMMAND_RERUN_LAST, probe(|rt| when(rt.can_rerun())));
        registry.set_availability(COMMAND_REPEAT_LAST, probe(|rt| when(rt.can_repeat())));
        registry.set_menu_row(COMMAND_REPEAT_LAST, |cx| {
            let repeated = cx.try_global::<AutomationRuntimeHandle>().and_then(|rt| {
                let rt = rt.0.read(cx);
                rt.repeat_macro_name().filter(|_| rt.can_repeat())
            });
            MenuRowExtras {
                detail: repeated.map(SharedString::from),
                ..MenuRowExtras::default()
            }
        });
        registry.set_availability(
            COMMAND_CANCEL_MACRO,
            probe(|rt| {
                if !rt.running() {
                    CommandAvailability::Hidden
                } else if rt.progress().cancelling() {
                    CommandAvailability::Disabled(None)
                } else {
                    CommandAvailability::Enabled
                }
            }),
        );
    });
}

fn lua_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("automation-automation-scripts-lua-moon", ["lua", "moon"]),
        FileFilter::new("automation-all-files-2f8201f3", ["*"]),
    ]
}

fn pick_script(cx: &mut App) -> Result<(), CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let initial_dir = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(FileDialogRole::AutomationScript))
        .map(PathBuf::from)
        .unwrap_or_default();
    let prompt: SharedString = cx
        .try_global::<I18nHandle>()
        .map(|h| SharedString::from(h.0.read(cx).get("main-window-load-script").into_owned()))
        .unwrap_or_default();
    let request = OpenFileRequest {
        role: FileDialogRole::AutomationScript,
        prompt_ftl: Cow::Borrowed("main-window-load-script"),
        filters: lua_filters(),
        multiple: false,
        initial_dir: None,
    };
    backend.open_files(
        request,
        initial_dir,
        prompt,
        cx,
        Box::new(|outcome, cx| {
            let FileDialogOutcome::Selected(paths) = outcome else {
                return;
            };
            let Some(path) = paths.into_iter().next() else {
                return;
            };
            if cx.has_global::<LastDirMemory>() {
                cx.update_global::<LastDirMemory, _>(|mem, _| {
                    mem.remember_chosen(FileDialogRole::AutomationScript, &path, false);
                });
            }
            if let Some(rt) = cx
                .try_global::<AutomationRuntimeHandle>()
                .map(|h| h.0.clone())
            {
                rt.update(cx, |rt, cx| rt.load_script(&path, cx));
            }
        }),
    );
    Ok(())
}

/// The command that runs macro `ordinal` of the script at `path`.
pub fn macro_command_id(path: &str, ordinal: usize) -> String {
    format!("{MACRO_COMMAND_PREFIX}{ordinal}:{path}")
}

fn shown_keys(path: &str, ordinal: usize, cx: &App) -> String {
    let keys = macro_keys::keys_of(&macro_keys::shortcut_id(path, ordinal), cx);
    keys.map(|(shown, _)| shown).unwrap_or_default()
}

fn menu_items(nodes: &[MacroMenuNode], cx: &App) -> Vec<MenuItem> {
    nodes
        .iter()
        .map(|node| match node {
            MacroMenuNode::Item {
                label,
                script_path,
                ordinal,
                ..
            } => MenuItem::literal(
                macro_command_id(script_path, *ordinal),
                label.replace('&', "&&"),
            )
            .shortcut(shown_keys(script_path, *ordinal, cx))
            .closes_menu()
            .into(),
            MacroMenuNode::Submenu {
                object_name,
                title,
                children,
                ..
            } => MenuItem::submenu(
                object_name.clone(),
                title.replace('&', "&&"),
                menu_items(children, cx),
            ),
        })
        .collect()
}

fn sync_macro_menu(handle: &Entity<AutomationRuntime>, cx: &mut App) {
    macro_keys::sync(handle, cx);
    let (nodes, macros) = {
        let rt = handle.read(cx);
        let mut controller = AutomationPanelController::new();
        for status in rt.scripts() {
            controller.upsert_status(status);
        }
        let macros: Vec<(String, usize)> = rt
            .scripts()
            .iter()
            .filter(|s| s.state == ScriptState::Ready || s.state == ScriptState::Running)
            .flat_map(|s| (0..s.info.macros.len()).map(|o| (s.path.clone(), o)))
            .collect();
        (build_macro_menu_tree(controller.scripts()), macros)
    };
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            for (path, ordinal) in macros {
                let id = macro_command_id(&path, ordinal);
                if registry.has_handler(&id) {
                    continue;
                }
                let run_path = path.clone();
                registry.register_handler(&id, move |_, window, cx| {
                    if window.is_some_and(|window| window.modifiers() == Modifiers::shift()) {
                        runtime(cx)?.update(cx, |rt, cx| rt.ask_recording(&run_path, ordinal, cx));
                        return CommandRegistry::dispatch_global(
                            COMMAND_SHOW_PANEL,
                            &Value::Null,
                            None,
                            cx,
                        );
                    }
                    let ran = runtime(cx)?.update(cx, |rt, cx| rt.run(&run_path, ordinal, cx));
                    Ok(json!({ "ran": ran }))
                });
                let (avail_path, row_path) = (path.clone(), path.clone());
                registry.set_api_guard(&id, script_guard(move |_| Some(path.clone())));
                registry.set_availability(&id, move |cx| {
                    let Some(rt) = cx.try_global::<AutomationRuntimeHandle>() else {
                        return CommandAvailability::Disabled(None);
                    };
                    let rt = rt.0.read(cx);
                    if rt.running() || rt.macro_check(&avail_path, ordinal, cx).reason.is_some() {
                        CommandAvailability::Disabled(None)
                    } else {
                        CommandAvailability::Enabled
                    }
                });
                registry.set_menu_row(&id, move |cx| {
                    let Some(rt) = cx.try_global::<AutomationRuntimeHandle>() else {
                        return MenuRowExtras::default();
                    };
                    let check = rt.0.read(cx).macro_check(&row_path, ordinal, cx);
                    MenuRowExtras {
                        under: check.reason.or(check.note).map(SharedString::from),
                        detail: None,
                        help: check.help.map(SharedString::from),
                        checked: check.active,
                    }
                });
            }
        });
    }
    let mut items = Vec::new();
    if !nodes.is_empty() {
        items.push(MenuItem::Separator);
        items.extend(menu_items(&nodes, cx));
    }
    MenuContributions::set(cx, AUTOMATION_MENU, "20-macros", items);
}

#[derive(Default)]
struct ProgressToast {
    id: u64,
    shown_state: Option<ProgressCardState>,
}

fn tr(cx: &App, id: &str, args: &[(&str, String)]) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    i18n.0.read(cx).runtime().format(id, &fluent)
}

fn tr_count(cx: &App, id: &str, count: usize) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>() else {
        return id.to_owned();
    };
    let mut args = FluentArgs::new();
    args.set("count", count as i64);
    i18n.0.read(cx).runtime().format(id, &args)
}

impl ProgressToast {
    fn sync(&mut self, runtime: &Entity<AutomationRuntime>, cx: &mut App) {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) else {
            return;
        };
        let rt = runtime.read(cx);
        let state = rt.progress().card_state();
        if state != ProgressCardState::Running {
            return;
        }
        let title = rt.running_title().unwrap_or_default().to_owned();
        let task = rt.progress().task().to_owned();
        let known = rt.progress().progress_known();
        let percent = rt.progress().progress_percent();
        let message = match (task.is_empty(), known) {
            (true, true) => format!("{title} · {} %", percent.round()),
            (false, true) => format!("{title} · {task} · {} %", percent.round()),
            (false, false) => format!("{title} · {task}"),
            (true, false) => title,
        };
        let fraction = known.then_some((percent / 100.0) as f32);
        if self.shown_state == Some(ProgressCardState::Running) && self.id != 0 {
            let id = self.id;
            toasts.update(cx, |host, cx| {
                host.update_progress(id, message, fraction, cx)
            });
            return;
        }
        let cancel: ToastAction = Arc::new(|cx: &mut App| {
            if let Some(rt) = cx
                .try_global::<AutomationRuntimeHandle>()
                .map(|h| h.0.clone())
            {
                rt.update(cx, |rt, cx| rt.cancel_run(cx));
            }
        });
        self.id = toasts.update(cx, |host, cx| {
            host.push_progress(
                ToastLevel::Info,
                message,
                fraction,
                Some(Cow::Borrowed("automation-cancel")),
                Some(cancel),
                cx,
            )
        });
        self.shown_state = Some(ProgressCardState::Running);
    }

    fn finish(&mut self, runtime: &Entity<AutomationRuntime>, cx: &mut App) {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) else {
            return;
        };
        let rt = runtime.read(cx);
        let state = rt.progress().card_state();
        let card_text = rt.progress().card_text().to_owned();
        let title = rt
            .progress()
            .runs()
            .run_at(0)
            .map(|r| r.macro_name.clone())
            .unwrap_or_default();
        let lines = rt.progress().runs().run_at(0).map_or(0, |r| r.lines.len());
        if self.id != 0 {
            let id = self.id;
            toasts.update(cx, |host, cx| host.dismiss(id, cx));
            self.id = 0;
        }
        self.shown_state = None;
        let (level, text) = match state {
            ProgressCardState::Hidden | ProgressCardState::Notice | ProgressCardState::Running => {
                return;
            }
            ProgressCardState::Applied => {
                let text = if lines == 1 {
                    tr(cx, "automation-applied-the-script-wrote-1", &[])
                } else {
                    let mut fluent = FluentArgs::new();
                    fluent.set("count", lines);
                    cx.try_global::<I18nHandle>()
                        .map(|i| {
                            i.0.read(cx)
                                .runtime()
                                .format("automation-applied-the-script-wrote-lines", &fluent)
                        })
                        .unwrap_or_default()
                };
                (ToastLevel::Success, format!("{title}\n{text}"))
            }
            ProgressCardState::Cancelled => (
                ToastLevel::Warning,
                format!(
                    "{}\n{card_text}",
                    tr(cx, "automation-cancelled-4114730f", &[("arg1", title)])
                ),
            ),
            ProgressCardState::Failed => (
                ToastLevel::Error,
                format!(
                    "{}\n{}",
                    tr(cx, "automation-failed-2b236e66", &[("arg1", title)]),
                    first_meaningful_line(&card_text)
                ),
            ),
        };
        toasts.update(cx, |host, cx| {
            host.push(level, text, Some(Duration::from_secs(8)), cx);
        });
    }
}

fn first_meaningful_line(text: &str) -> String {
    let parts: Vec<&str> = text.lines().filter(|l| !l.trim().is_empty()).collect();
    parts
        .iter()
        .find(|l| !(l.starts_with("File \"") && l.contains("\", line ")))
        .or(parts.first())
        .map(|l| (*l).to_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;

    #[gpui::test]
    fn an_api_caller_loads_and_runs_only_scripts_the_user_let_in(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let user = std::env::temp_dir().join(format!("hikari-api-scripts-{}", std::process::id()));
        let autoload = user.join("automation").join("Autoload");
        std::fs::create_dir_all(&autoload).unwrap();
        let script = |name: &str| autoload.join(name).to_string_lossy().into_owned();
        let (known, edited, added) = (script("known.lua"), script("edited.lua"), script("new.lua"));
        std::fs::write(&known, "-- 1").unwrap();
        std::fs::write(&edited, "-- 1").unwrap();

        let runtime = cx.update(|cx| {
            cx.set_global(CommandRegistry::new());
            let config = AutomationRuntimeConfig {
                helper_path: user.join("no-helper"),
                shipped_dir: user.join("shipped"),
                user_dir: Some(user.clone()),
            };
            register_automation_runtime(config, Arc::new(|_, _| {}), cx)
        });
        cx.run_until_parked();

        cx.update(|cx| {
            let loaded = |cx: &App| -> Vec<String> {
                let scripts = runtime.read(cx).scripts().iter();
                scripts.map(|script| script.path.clone()).collect()
            };
            let picked = json!({ "file": edited });
            CommandRegistry::dispatch_global(COMMAND_LOAD_SCRIPT, &picked, None, cx).unwrap();
            assert!(CommandRegistry::dispatch_for_api(COMMAND_LOAD_LAST_SCRIPT, None, cx).is_ok());

            std::fs::write(&edited, "-- 2").unwrap();
            std::fs::write(&added, "-- 1").unwrap();
            let registry = cx.global::<CommandRegistry>();
            assert!(registry.check_api(COMMAND_LOAD_LAST_SCRIPT, cx).is_err());
            assert!(CommandRegistry::dispatch_for_api(COMMAND_LOAD_LAST_SCRIPT, None, cx).is_err());
            CommandRegistry::dispatch_for_api(COMMAND_RELOAD_AUTOLOAD, None, cx).unwrap();
            assert!(!loaded(cx).contains(&added));
            assert!(runtime.read(cx).may_run_for_api(&known));
            assert!(!runtime.read(cx).may_run_for_api(&edited));

            cx.set_global(CommandCaller::Api);
            let picked = json!({ "file": added });
            let _ = CommandRegistry::dispatch_global(COMMAND_LOAD_SCRIPT, &picked, None, cx);
            assert!(!loaded(cx).contains(&added));

            cx.set_global(CommandCaller::User);
            CommandRegistry::dispatch_global(COMMAND_RELOAD_AUTOLOAD, &Value::Null, None, cx)
                .unwrap();
            assert!(loaded(cx).contains(&added));
            assert!(runtime.read(cx).may_run_for_api(&edited));
        });
        std::fs::remove_dir_all(&user).unwrap();
    }
}
