use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui::{App, AsyncApp, BorrowAppContext as _, Global, Window};
use hikari_automation::AutomationReset;
use hikari_os_hooks::{HangWatchdog, HangWatchdogConfig};
use hikari_shell::{CommandAvailability, CommandError, CommandRegistry, GuideSurface, open_guide};
use hikari_updates::ExitAction;
use hikari_webview_core::xwayland_relaunch_command;
use serde_json::{Value, json};

mod ai_files;
mod ass_conversion;
pub(crate) mod automation_reset;
mod autosave;
pub(crate) mod change_generated;
mod copy_effect;
mod crash_window;
pub(crate) mod dialog_window;
#[cfg(target_os = "linux")]
mod end_signals;
mod file_menu;
mod gallery_cards;
mod generated_lines;
mod help_dialogs;
pub(crate) mod hss;
pub(crate) mod hss_bars;
mod hss_convert;
pub(crate) mod hss_finished;
pub(crate) mod hss_lua_bar;
pub(crate) mod hss_saved;
pub(crate) mod hss_video;
mod line_groups;
mod local_time;
mod message_box;
mod open_video_question;
pub(crate) mod recent;
mod report_issue;
mod report_log;
mod reroll_window;
mod resolution_question;
mod saving;
pub(crate) mod session;
mod star_prompt;
mod still_saving;
pub(crate) mod telemetry;
mod template_gallery;
mod trust_question;
mod updates_ui;
mod view_close;

pub(crate) use ass_conversion::{convert_for_save, video_frame_ms};
#[cfg(test)]
pub(crate) use autosave::{autosaved_texts, wait_for_autosaves};
pub(crate) use crash_window::ai_component_rolled_back;
pub(crate) use dialog_window::{tr, tr_args};
#[cfg(test)]
pub(crate) use file_menu::answer_review;
#[cfg(test)]
pub(crate) use file_menu::register as register_file_menu;
pub(crate) use file_menu::{
    Wording, admit_window_close, after_review, is_close_under_way, is_quit_review_open,
    review_tabs_then, review_then,
};
use help_dialogs::{AboutDialog, CreditsDialog};
pub(crate) use open_video_question::ask_open_both;
pub(crate) use resolution_question::{Answer, Sizes, ask_resolution};
pub(crate) use saving::{save_active, tab_title};
pub(crate) use still_saving::offer_to_save_elsewhere;
pub(crate) use trust_question::ask_to_trust;
#[cfg(windows)]
pub(crate) use updates_ui::windows_process_mode;
use updates_ui::{UpdatesUi, WhatsNewDialog, updates};

use crate::launch_handover::StartAgain;

const WATCHDOG_ENV: &str = "HIKARISUB_HANG_WATCHDOG_MS";

pub(crate) struct LifecycleConfig {
    pub user_folder: Option<PathBuf>,
    pub version: String,
    pub interactive: bool,
    pub health_launch: bool,
    pub started_with_paths: bool,
    pub automation_reset: AutomationReset,
}

struct Lifecycle {
    user_folder: Option<PathBuf>,
    version: String,
    health_launch: bool,
    watchdog: Option<Arc<HangWatchdog>>,
    started: bool,
    automation_reset: AutomationReset,
}

impl Global for Lifecycle {}

struct Exit {
    install: Box<dyn FnOnce() -> ExitAction + Send>,
    update_restarts: bool,
    on_xwayland: Option<PathBuf>,
}

struct AskedToQuit;

impl Global for AskedToQuit {}

struct RestartOnXWayland(PathBuf);

impl Global for RestartOnXWayland {}

static EXIT: Mutex<Option<Exit>> = Mutex::new(None);

fn style_catalog_folder(cx: &App) -> PathBuf {
    cx.try_global::<Lifecycle>()
        .and_then(|l| l.user_folder.as_deref())
        .map_or_else(
            || std::env::temp_dir().join("hikarisub-catalogs"),
            |folder| folder.join("catalogs"),
        )
}

/// The User folder's personal mux presets.
pub(crate) fn mux_preset_folder(cx: &App) -> Option<PathBuf> {
    let user_folder = cx.try_global::<Lifecycle>()?.user_folder.as_deref()?;
    Some(user_folder.join("mux-presets"))
}

/// Whether What's new has release notes to show.
pub(crate) fn has_release_notes(cx: &App) -> bool {
    updates(cx).is_some_and(|updates| !updates.read(cx).whats_new.releases.is_empty())
}

pub(crate) fn crash_folder(user_folder: &Path) -> PathBuf {
    user_folder.join("crashes")
}

fn start_watchdog(record: PathBuf, version: String, cx: &mut App) -> Option<Arc<HangWatchdog>> {
    let threshold = std::env::var(WATCHDOG_ENV)
        .ok()
        .and_then(|v| v.parse::<i64>().ok());
    if threshold.is_some_and(|ms| ms <= 0) {
        return None;
    }
    let mut config = HangWatchdogConfig {
        record_path: record,
        version,
        ..HangWatchdogConfig::default()
    };
    if let Some(ms) = threshold {
        config.threshold_ms = ms;
        config.tick_ms = (ms / 10).clamp(50, 1000);
    }
    let tick = Duration::from_millis((config.tick_ms / 2).max(25) as u64);
    let recovered = crash_window::freeze_sink(cx);
    let watchdog = Arc::new(HangWatchdog::start(config, recovered));
    let beating = Arc::downgrade(&watchdog);
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(watchdog) = beating.upgrade() {
            watchdog.beat();
            drop(watchdog);
            cx.background_executor().timer(tick).await;
        }
    })
    .detach();
    Some(watchdog)
}

fn user_folder_url(folder: &Path) -> Option<String> {
    url::Url::from_directory_path(folder)
        .ok()
        .map(|u| u.to_string())
}

fn open_user_guide(window: Option<&Window>, cx: &mut App) {
    find_guide_page(window, cx, |kind, id, cx| {
        open_guide(kind, id, cx);
    });
}

pub(crate) fn find_guide_page(
    window: Option<&Window>,
    cx: &mut App,
    found: impl FnOnce(GuideSurface, &str, &mut App) + 'static,
) {
    let window = window.map(Window::window_handle);
    cx.defer(move |cx| {
        let active = cx.active_window();
        if let Some(id) = active.and_then(|handle| dialog_window::id_of(handle, cx)) {
            return found(GuideSurface::Window, id, cx);
        }
        let page = active.or(window).and_then(|window| {
            window
                .update(cx, |_, window, cx| {
                    crate::panels::focused_guide_page(window, cx)
                })
                .ok()
                .flatten()
        });
        found(GuideSurface::Panel, page.as_deref().unwrap_or_default(), cx);
    });
}

fn report_issue(cx: &mut App) {
    report_issue::ReportIssueWindow::open(cx);
}

fn register_commands(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_ANSI", |_, window, cx| {
            dialog_window::note_opener(window, cx);
            report_issue(cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_ABOUT", |_, window, cx| {
            dialog_window::note_opener(window, cx);
            let label = updates(cx)
                .map(|u| u.read(cx).version_label.clone())
                .unwrap_or_else(|| cx.global::<Lifecycle>().version.clone());
            AboutDialog::open(label, Arc::new(report_issue), cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_HELPERS", |_, window, cx| {
            dialog_window::note_opener(window, cx);
            CreditsDialog::open(cx);
            Ok(Value::Null)
        });
        reg.register_handler("GLOBAL_HELP", |_, window, cx| {
            open_user_guide(window.as_deref(), cx);
            Ok(Value::Null)
        });
        reg.register_handler("app.whats_new", |_, window, cx| {
            dialog_window::note_opener(window, cx);
            WhatsNewDialog::open(cx);
            Ok(Value::Null)
        });
        reg.set_availability("app.whats_new", |cx| {
            if updates(cx).is_some() {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });
        reg.register_handler("app.open_user_folder", |_, _, cx| {
            let folder = cx
                .global::<Lifecycle>()
                .user_folder
                .clone()
                .ok_or_else(|| CommandError::Execution("no user folder".into()))?;
            std::fs::create_dir_all(&folder)
                .map_err(|e| CommandError::Execution(format!("{}: {e}", folder.display())))?;
            let url = user_folder_url(&folder)
                .ok_or_else(|| CommandError::Execution("user folder is not absolute".into()))?;
            cx.open_url(&url);
            Ok(json!({ "url": url }))
        });
        reg.set_availability("app.open_user_folder", |cx| {
            if cx
                .try_global::<Lifecycle>()
                .is_some_and(|l| l.user_folder.is_some())
            {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Hidden
            }
        });
        reg.register_handler("GLOBAL_CHECK_FOR_UPDATES", |_, _, cx| {
            let ui = updates(cx)
                .ok_or_else(|| CommandError::Execution("updates are off in this run".into()))?;
            ui.update(cx, |ui, cx| ui.check_now(cx));
            Ok(Value::Null)
        });
        reg.set_availability("GLOBAL_CHECK_FOR_UPDATES", |cx| match updates(cx) {
            Some(ui) if !ui.read(cx).checking => CommandAvailability::Enabled,
            _ => CommandAvailability::Disabled(None),
        });
    });
}

pub(crate) fn keep_unsaved_first(cx: &App) {
    cx.on_app_quit(|cx| {
        stop_watchdog(cx);
        if cfg!(windows) && !cx.has_global::<AskedToQuit>() {
            crate::background_writes::write_at_once();
        }
        async {}
    })
    .detach();
    autosave::keep_unsaved_first(cx);
}

fn stop_watchdog(cx: &mut App) {
    if cx.has_global::<Lifecycle>() {
        drop(cx.global_mut::<Lifecycle>().watchdog.take());
    }
}

/// Quits because the user asked for it, so a downloaded update may be installed.
pub(crate) fn quit(cx: &mut App) {
    cx.set_global(AskedToQuit);
    updates_ui::quit(cx);
}

/// Installs updates, help commands, the hang watchdog and crash reports, as qt-final's `runWindow` did.
pub(crate) fn install(config: LifecycleConfig, cx: &mut App) {
    hss::install_lock_notices(cx);
    let watchdog = match (&config.user_folder, config.interactive) {
        (Some(folder), true) => {
            let crashes = crash_folder(folder);
            crash_window::install(folder, &config.version, cx);
            start_watchdog(crashes.join("hang-record.txt"), config.version.clone(), cx)
        }
        _ => None,
    };
    cx.set_global(Lifecycle {
        user_folder: config.user_folder.clone(),
        version: config.version.clone(),
        health_launch: config.health_launch,
        watchdog,
        started: false,
        automation_reset: config.automation_reset,
    });
    if config.interactive {
        UpdatesUi::install(config.version.clone(), cx);
        updates_ui::register_bar_commands(cx);
        star_prompt::install(cx);
        #[cfg(target_os = "linux")]
        end_signals::install(cx);
        cx.on_app_quit(|cx| {
            let asked = cx.has_global::<AskedToQuit>();
            let exit = updates(cx).filter(|_| asked).map(|u| Exit {
                update_restarts: u.read(cx).installer.restart_requested,
                install: Box::new(u.read(cx).install_at_exit()),
                on_xwayland: cx
                    .try_global::<RestartOnXWayland>()
                    .map(|restart| restart.0.clone()),
            });
            *EXIT.lock().unwrap_or_else(|e| e.into_inner()) = exit;
            async {}
        })
        .detach();
    }
    register_commands(cx);
    file_menu::register(cx);
    recent::install(cx);
    line_groups::install(cx);
    let session_folder = config.user_folder.as_deref().filter(|_| config.interactive);
    session::install(
        session_folder,
        &config.version,
        config.started_with_paths,
        cx,
    );
    autosave::install(session_folder, cx);
}

pub(crate) fn before_save(id: hikari_document::DocumentId, cx: &mut App) {
    saving::apply_script_info_on_save(id, cx);
}

#[cfg(test)]
pub(crate) fn install_autosave(folder: &std::path::Path, cx: &mut App) {
    autosave::install(Some(folder), cx);
}

pub(crate) async fn keep_as_autosave(
    id: hikari_document::DocumentId,
    cx: &mut gpui::AsyncApp,
) -> Option<u64> {
    autosave::keep(id, cx).await
}

pub(crate) fn tell_not_kept(id: hikari_document::DocumentId, cx: &mut App) {
    autosave::tell_not_kept(id, cx);
}

pub(crate) fn discard_autosave(id: hikari_document::DocumentId, cx: &mut App) {
    autosave::discard(id, cx);
}

pub(crate) fn keeps_earlier_saves(cx: &App) -> bool {
    autosave::keeps_earlier_saves(cx)
}

pub(crate) fn document_saved(
    id: hikari_document::DocumentId,
    destination: &std::path::Path,
    previous: Option<Vec<u8>>,
    cx: &mut App,
) {
    autosave::document_saved(id, destination, previous, cx);
}

pub(crate) fn main_window_bounds(cx: &App) -> Option<gpui::WindowBounds> {
    session::main_window_bounds(cx)
}

pub(crate) fn attach_main_window(window: &mut Window, cx: &mut App) {
    dialog_window::set_main_window(window, cx);
}

pub(crate) fn first_frame(cx: &mut App) {
    if !cx.has_global::<Lifecycle>() {
        return;
    }
    let lifecycle = cx.global_mut::<Lifecycle>();
    if std::mem::replace(&mut lifecycle.started, true) {
        return;
    }
    if let Some(watchdog) = &lifecycle.watchdog {
        watchdog.first_frame_shown();
    }
    let health = lifecycle.health_launch;
    let reset = std::mem::take(&mut lifecycle.automation_reset);
    session::started(cx);
    if let Some(ui) = updates(cx) {
        ui.read(cx).start_up(health);
    }
    crash_window::started(cx);
    automation_reset::show_when_idle(reset, cx);
}

/// Installs a downloaded update after the event loop, then runs the installer's hand-off: deb/rpm
/// relaunch or a restarted AppImage. The installer may start HikariSub again before this process
/// ends, so the app's files must be written and its place as the running app given up.
/// Without one, the app starts again on XWayland if the user asked for that, or for the launches in
/// `again`, which came while it closed.
pub(crate) fn exec_exit_action(again: Option<StartAgain>) {
    let exit = EXIT.lock().unwrap_or_else(|e| e.into_inner()).take();
    let (mut action, update_restarts, on_xwayland) = exit.map_or_else(Default::default, |exit| {
        ((exit.install)(), exit.update_restarts, exit.on_xwayland)
    });
    let handed_on = again.is_some();
    let StartAgain {
        files,
        activation_token,
        program,
    } = again.unwrap_or_default();
    action.arguments.extend(files);
    if action.program.is_empty() {
        if let Some(program) = on_xwayland {
            let arguments = std::env::args_os().skip(1);
            let arguments: Vec<OsString> = arguments
                .chain(action.arguments.into_iter().map(OsString::from))
                .collect();
            let command = xwayland_relaunch_command(&program, &arguments);
            start_detached(command, &activation_token);
        } else if handed_on
            && !restarts_by_itself(update_restarts, &action.arguments)
            && let Some(program) = program
        {
            let mut command = std::process::Command::new(program);
            command.args(&action.arguments);
            start_detached(command, &activation_token);
        }
        return;
    }
    let mut command = std::process::Command::new(&action.program);
    command.args(&action.arguments);
    if !activation_token.is_empty() {
        command.env("XDG_ACTIVATION_TOKEN", activation_token);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        let err = command.exec();
        eprintln!("cannot start {}: {err}", action.program);
    }
    #[cfg(not(unix))]
    {
        let _ = command.spawn();
    }
}

#[cfg(windows)]
fn restarts_by_itself(update_restarts: bool, _files: &[String]) -> bool {
    use hikari_os_hooks::{ask_start_after_setup, setup_running};
    if update_restarts || !setup_running() {
        return update_restarts;
    }
    ask_start_after_setup();
    true
}

#[cfg(not(windows))]
fn restarts_by_itself(update_restarts: bool, files: &[String]) -> bool {
    update_restarts && files.is_empty()
}

fn start_detached(mut command: std::process::Command, activation_token: &str) {
    use std::process::Stdio;
    command
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if !activation_token.is_empty() {
        command.env("XDG_ACTIVATION_TOKEN", activation_token);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt as _;
        command.process_group(0);
    }
    if let Err(err) = command.spawn() {
        let program = Path::new(command.get_program()).display();
        eprintln!("cannot start {program}: {err}");
    }
}
