use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    App, AppContext as _, AsyncApp, BorrowAppContext as _, ClipboardItem, Context, Div, Entity,
    FocusHandle, FontFeatures, FontWeight, Global, IntoElement, KeyDownEvent, ParentElement,
    Render, ScrollHandle, SharedString, Stateful, Styled, Subscription, Window, div, prelude::*,
    px,
};
use hikari_settings::{SettingDefinition, SettingValue, Settings, SettingsStorage, WindowId};
use hikari_shell::controls::{
    ControlColours, ScrollBar, busy_ring, focus_as_tab, format_date, parse_date, scroll_area,
    short_date_pattern,
};
use hikari_shell::{
    CommandError, CommandRegistry, I18nHandle, LocaleDirectionExt as _, LogSeverity,
    SettingsChanged, SettingsHandle, ToastHandle, ToastLevel, dialog_text_size, log_line,
    markdown::{OpenLink, markdown},
    program_direction,
};
use hikari_theme::UiFont;
use hikari_updates::{
    BoxedStorage, CheckEvent, DownloadOutcome, ExitAction, InstallerState, OfferInfo, OfferKind,
    PackageKind, ShownRelease, SkipReason, SkippedRelease, UpdateChecker, UpdateEnvironment,
    UpdateFeed, UpdateProblem, WhatsNew, WhatsNewState, signature_problem_text,
};
#[cfg(windows)]
use hikari_updates::{ShellRun, WindowsHost};
use serde_json::{Value, json};

use super::dialog_window::{
    DialogChrome, DialogSpec, default_button, dialog_chrome, field_box, footer_button_height,
    grow_window, icon, icon_text_button, open_dialog, palette, plain_button, retitle_with_language,
    row, tr, tr_args,
};
use crate::background_save::{Awaited, after_saves, quit_after_saves};
use crate::update_transport::{HttpsUpdateTransport, ProgressSink, origin_of};

const MIRRORED: [&str; 5] = [
    "updater.autoCheck",
    "updater.checkForStable",
    "updater.autoInstall",
    "updater.nextCheck",
    "updater.skippedVersion",
];
const NOTICE_TTL: Duration = Duration::from_secs(8);

fn tabular_figures() -> FontFeatures {
    FontFeatures(Arc::new(vec![("tnum".to_owned(), 1)]))
}

enum Request {
    StartUp { expect_health: bool },
    WhatsNewFetch,
    CheckNow,
    DownloadOffer,
    SkipVersion(String),
    RemindInAWeek,
    OptionsChanged,
    RestartNow,
    CancelRestart,
    ShowInFolder,
    OpenReleasePage(String),
    InstallAtExit(mpsc::Sender<ExitAction>),
    InstallBusy(UnboundedSender<ExitAction>),
}

enum Event {
    Notice {
        problem: UpdateProblem,
        at_start: bool,
    },
    Checking(bool),
    Skipped(SkippedRelease),
    Finished(CheckEvent),
    Installer(InstallerSnapshot),
    Progress(f64),
    WhatsNew(WhatsNewSnapshot),
    Setting(&'static str, SettingValue),
    OpenUrl(String),
    Reveal(PathBuf),
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct InstallerSnapshot {
    pub state: InstallerState,
    pub progress: f64,
    pub ready_version: String,
    pub ready_file: String,
    pub manual_command: String,
    pub restart_requested: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct WhatsNewSnapshot {
    pub state: WhatsNewState,
    pub releases: Vec<ShownRelease>,
    pub since: String,
    pub more: usize,
    pub updated: bool,
}

impl Default for WhatsNewSnapshot {
    fn default() -> Self {
        Self {
            state: WhatsNewState::Fetching,
            releases: Vec::new(),
            since: String::new(),
            more: 0,
            updated: false,
        }
    }
}

struct MirrorStorage {
    values: Arc<Mutex<HashMap<&'static str, SettingValue>>>,
    events: UnboundedSender<Event>,
}

impl SettingsStorage for MirrorStorage {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(setting.id)
            .cloned()
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(setting.id, value.clone());
        let _ = self
            .events
            .unbounded_send(Event::Setting(setting.id, value));
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        self.values
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(setting.id);
    }
}

fn which(program: &str) -> String {
    std::env::var_os("PATH")
        .into_iter()
        .flat_map(|paths| std::env::split_paths(&paths).collect::<Vec<_>>())
        .map(|dir| dir.join(program))
        .find(|path| path.is_file())
        .map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn glibc_version() -> String {
    Command::new("getconf")
        .arg("GNU_LIBC_VERSION")
        .output()
        .ok()
        .and_then(|out| String::from_utf8(out.stdout).ok())
        .and_then(|text| text.split_whitespace().nth(1).map(str::to_owned))
        .unwrap_or_default()
}

fn environment(events: &UnboundedSender<Event>) -> UpdateEnvironment {
    let mut env = UpdateEnvironment::current();
    if !cfg!(windows) {
        env.glibc_version = glibc_version();
        env.pkexec = which("pkexec");
        if env.package.kind == hikari_updates::PackageKind::Arch {
            env.aur_helper = ["yay", "paru"]
                .into_iter()
                .find(|h| !which(h).is_empty())
                .unwrap_or_default()
                .to_owned();
        }
    }
    #[cfg(windows)]
    {
        env.os_version = hikari_os_hooks::windows_version().unwrap_or_default();
        env.windows_host = Some(Arc::new(NativeWindowsHost));
    }
    let open = events.clone();
    env.open_url = Some(Arc::new(move |url: &str| {
        open.unbounded_send(Event::OpenUrl(url.to_owned())).is_ok()
    }));
    let reveal = events.clone();
    env.reveal = Some(Arc::new(move |path: &Path| {
        let _ = reveal.unbounded_send(Event::Reveal(path.to_path_buf()));
    }));
    env
}

#[cfg(windows)]
struct NativeWindowsHost;

#[cfg(windows)]
impl WindowsHost for NativeWindowsHost {
    fn is_elevated(&self) -> bool {
        hikari_os_hooks::single_instance_host::current_process_is_elevated().unwrap_or(false)
    }

    fn is_protected_from_user(&self, install_dir: &Path) -> bool {
        hikari_os_hooks::is_protected_from_user(install_dir)
    }

    fn run_and_wait(
        &self,
        program: &str,
        parameters: &str,
        elevate: bool,
        started: &mut dyn FnMut(),
    ) -> ShellRun {
        match hikari_os_hooks::run_hidden_and_wait(Path::new(program), parameters, elevate, started)
        {
            hikari_os_hooks::ShellRunOutcome::Declined => ShellRun::Declined,
            hikari_os_hooks::ShellRunOutcome::NotStarted => ShellRun::NotStarted,
            hikari_os_hooks::ShellRunOutcome::Exited(code) => ShellRun::Exited(code),
        }
    }
}

fn test_feed() -> Option<UpdateFeed> {
    if !cfg!(debug_assertions) {
        return None;
    }
    let feed = std::env::var("HIKARISUB_UPDATE_FEED")
        .ok()
        .filter(|f| !f.is_empty())?;
    let keys = std::env::var("HIKARISUB_UPDATE_KEY")
        .ok()
        .and_then(|key| hikari_minisign::PublicKey::parse(&key))
        .into_iter()
        .collect();
    Some(UpdateFeed::local(feed, keys))
}

struct Worker {
    checker: UpdateChecker,
    whats_new: WhatsNew,
    events: UnboundedSender<Event>,
    downloading: Arc<AtomicBool>,
}

impl Worker {
    fn send(&self, event: Event) {
        let _ = self.events.unbounded_send(event);
    }

    fn installer(&self) {
        let installer = self.checker.installer();
        self.send(Event::Installer(InstallerSnapshot {
            state: installer.state(),
            progress: installer.progress(),
            ready_version: installer.ready_version().to_owned(),
            ready_file: installer.ready_file().to_owned(),
            manual_command: installer.manual_command(),
            restart_requested: installer.restart_requested(),
        }));
    }

    fn whats_new(&self) {
        self.send(Event::WhatsNew(WhatsNewSnapshot {
            state: self.whats_new.state(self.checker.auto_check()),
            releases: self.whats_new.releases().to_vec(),
            since: self.whats_new.since().to_owned(),
            more: self.whats_new.more(),
            updated: self.whats_new.updated(),
        }));
    }

    fn finish(&self, event: CheckEvent) {
        for skipped in self.checker.skipped_releases() {
            self.send(Event::Skipped(skipped.clone()));
        }
        if event != CheckEvent::Silent {
            self.send(Event::Finished(event));
        }
    }

    fn run(mut self, requests: mpsc::Receiver<Request>) {
        while let Ok(request) = requests.recv() {
            match request {
                Request::StartUp { expect_health } => {
                    if expect_health {
                        self.checker.installer_mut().expect_health_report();
                    }
                    if let Some(problem) = self.checker.installer_mut().start() {
                        self.send(Event::Notice {
                            problem,
                            at_start: true,
                        });
                    }
                    self.installer();
                    if self.checker.auto_check() {
                        self.send(Event::Checking(true));
                    }
                    let checked = self.checker.check_on_startup();
                    self.send(Event::Checking(false));
                    self.whats_new.start(&self.checker);
                    if let Some(ok) = self.checker.last_list_read() {
                        self.whats_new.on_releases_read(ok, &self.checker);
                    } else {
                        self.whats_new.fetch_if_needed(&mut self.checker);
                    }
                    self.whats_new();
                    if let Some(event) = checked {
                        self.finish(event);
                    }
                    self.installer();
                }
                Request::WhatsNewFetch => {
                    self.whats_new.fetch_if_needed(&mut self.checker);
                    self.whats_new();
                }
                Request::CheckNow => {
                    self.send(Event::Checking(true));
                    let event = self.checker.check_now();
                    if let Some(ok) = self.checker.last_list_read() {
                        self.whats_new.on_releases_read(ok, &self.checker);
                        self.whats_new();
                    }
                    self.send(Event::Checking(false));
                    self.finish(event);
                }
                Request::DownloadOffer => {
                    self.send(Event::Progress(0.0));
                    self.downloading.store(true, Ordering::Relaxed);
                    let outcome = self.checker.download_offer();
                    self.downloading.store(false, Ordering::Relaxed);
                    match outcome {
                        DownloadOutcome::Failed { problem, report } => {
                            if report {
                                self.send(Event::Notice {
                                    problem,
                                    at_start: false,
                                });
                            }
                        }
                        DownloadOutcome::Ready | DownloadOutcome::Ignored => {}
                    }
                    self.installer();
                }
                Request::SkipVersion(version) => self.checker.skip_version(&version),
                Request::RemindInAWeek => self.checker.remind_in_a_week(),
                Request::OptionsChanged => {
                    self.whats_new.on_options_changed(&mut self.checker);
                    self.whats_new();
                }
                Request::RestartNow => {
                    self.checker.installer_mut().restart_now();
                    self.installer();
                }
                Request::CancelRestart => {
                    self.checker.installer_mut().cancel_restart();
                    self.installer();
                }
                Request::ShowInFolder => self.checker.installer().show_in_folder(),
                Request::OpenReleasePage(url) => {
                    self.checker.open_release_page(&url);
                }
                Request::InstallAtExit(reply) => {
                    let action = self.checker.installer_mut().install_at_exit(None);
                    let _ = reply.send(action);
                }
                Request::InstallBusy(reply) => {
                    let action = self.checker.installer_mut().install_at_exit(None);
                    let _ = reply.unbounded_send(action);
                }
            }
        }
    }
}

/// App-side mirror of `UpdateChecker`/`UpdateInstaller`/`WhatsNew`, which live on their own thread.
pub(crate) struct UpdatesUi {
    requests: mpsc::Sender<Request>,
    pub version: String,
    pub version_label: String,
    pub aur_command: String,
    pub checking: bool,
    pub installer: InstallerSnapshot,
    pub whats_new: WhatsNewSnapshot,
    pub offer: Option<OfferInfo>,
    pub bar_dismissed: bool,
    page_base: String,
    package: PackageKind,
    pkexec: bool,
    exit_action: Option<ExitAction>,
    values: Arc<Mutex<HashMap<&'static str, SettingValue>>>,
    _settings_sub: Option<Subscription>,
}

#[derive(Clone)]
pub(crate) struct UpdatesHandle(pub Entity<UpdatesUi>);

impl Global for UpdatesHandle {}

pub(crate) fn updates(cx: &App) -> Option<Entity<UpdatesUi>> {
    cx.try_global::<UpdatesHandle>().map(|h| h.0.clone())
}

fn read_mirrored(cx: &App) -> HashMap<&'static str, SettingValue> {
    let Some(settings) = cx.try_global::<SettingsHandle>() else {
        return HashMap::new();
    };
    let entity = settings.0.read(cx);
    MIRRORED
        .iter()
        .map(|id| (*id, entity.value(id, WindowId(0))))
        .collect()
}

impl UpdatesUi {
    pub(crate) fn install(version: String, cx: &mut App) -> Entity<UpdatesUi> {
        let (events_tx, mut events_rx) = unbounded::<Event>();
        let (requests_tx, requests_rx) = mpsc::channel::<Request>();
        let values = Arc::new(Mutex::new(read_mirrored(cx)));
        let env = environment(&events_tx);
        let version_label = format!(
            "{version} ({})",
            hikari_updates::package_kind_label(env.package.kind)
        );
        let aur_command =
            hikari_updates::aur_update_command(&env.aur_helper, env.package.aur_channel);
        let package = env.package.kind;
        let pkexec = !env.pkexec.is_empty();
        let worker_values = Arc::clone(&values);
        let worker_events = events_tx.clone();
        let worker_version = version.clone();
        let test_origin = test_feed().map(|feed| {
            origin_of(&feed.releases_url)
                .unwrap_or("file://")
                .to_owned()
        });
        let _ = std::thread::Builder::new()
            .name("hikari-updates".to_owned())
            .spawn(move || {
                let progress_events = worker_events.clone();
                let downloading = Arc::new(AtomicBool::new(false));
                let downloading_now = Arc::clone(&downloading);
                let progress: ProgressSink = Arc::new(move |done, total| {
                    if total > 0 && downloading_now.load(Ordering::Relaxed) {
                        let _ = progress_events
                            .unbounded_send(Event::Progress(done as f64 / total as f64));
                    }
                });
                let transport = Arc::new(HttpsUpdateTransport::new(
                    &worker_version,
                    Some(progress),
                    test_origin,
                ));
                let storage = BoxedStorage::new(MirrorStorage {
                    values: worker_values,
                    events: worker_events.clone(),
                });
                let feed = test_feed().unwrap_or_else(UpdateFeed::github);
                let cache = WhatsNew::cache_file_in(&env);
                let checker = UpdateChecker::with_transport(
                    Rc::new(RefCell::new(Settings::new(storage))),
                    feed,
                    worker_version.clone(),
                    env,
                    transport,
                );
                let whats_new = WhatsNew::new(
                    worker_version,
                    (!cache.is_empty()).then(|| PathBuf::from(cache)),
                );
                Worker {
                    checker,
                    whats_new,
                    events: worker_events,
                    downloading,
                }
                .run(requests_rx);
            });

        let entity = cx.new(|cx| {
            let settings_sub = cx
                .try_global::<SettingsHandle>()
                .map(|h| h.0.clone())
                .map(|s| {
                    cx.subscribe(
                        &s,
                        |this: &mut UpdatesUi, _, event: &SettingsChanged, cx| {
                            if !event.full_reload
                                && !event.changed_ids.iter().any(|id| MIRRORED.contains(id))
                            {
                                return;
                            }
                            let fresh = read_mirrored(cx);
                            let changed = {
                                let mut values =
                                    this.values.lock().unwrap_or_else(|e| e.into_inner());
                                let changed = *values != fresh;
                                *values = fresh;
                                changed
                            };
                            if changed {
                                this.request(Request::OptionsChanged);
                            }
                            cx.notify();
                        },
                    )
                });
            UpdatesUi {
                requests: requests_tx,
                version,
                version_label,
                aur_command,
                checking: false,
                installer: InstallerSnapshot::default(),
                whats_new: WhatsNewSnapshot::default(),
                offer: None,
                bar_dismissed: false,
                package,
                pkexec,
                exit_action: None,
                page_base: test_feed().unwrap_or_else(UpdateFeed::github).page_base,
                values,
                _settings_sub: settings_sub,
            }
        });
        cx.set_global(UpdatesHandle(entity.clone()));

        let weak = entity.downgrade();
        cx.spawn(async move |cx: &mut AsyncApp| {
            while let Some(event) = events_rx.next().await {
                let alive = cx.update(|cx| {
                    let Some(entity) = weak.upgrade() else {
                        return false;
                    };
                    handle_event(&entity, event, cx);
                    true
                });
                if !alive {
                    break;
                }
            }
        })
        .detach();
        entity
    }

    fn request(&self, request: Request) {
        let _ = self.requests.send(request);
    }

    pub(crate) fn start_up(&self, expect_health: bool) {
        self.request(Request::StartUp { expect_health });
    }

    pub(crate) fn check_now(&mut self, cx: &mut Context<Self>) {
        if self.checking {
            return;
        }
        self.checking = true;
        self.request(Request::CheckNow);
        cx.notify();
    }

    pub(crate) fn fetch_whats_new(&self) {
        self.request(Request::WhatsNewFetch);
    }

    pub(crate) fn auto_install(&self) -> bool {
        matches!(
            self.values
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get("updater.autoInstall"),
            Some(SettingValue::Bool(true))
        )
    }

    pub(crate) fn restart_now(&mut self, cx: &mut Context<Self>) {
        self.request(Request::RestartNow);
        self.installer.restart_requested = true;
        cx.notify();
    }

    pub(crate) fn cancel_restart(&mut self, cx: &mut Context<Self>) {
        self.request(Request::CancelRestart);
        self.installer.restart_requested = false;
        cx.notify();
    }

    pub(crate) fn show_in_folder(&self) {
        self.request(Request::ShowInFolder);
    }

    pub(crate) fn dismiss_bar(&mut self, cx: &mut Context<Self>) {
        self.bar_dismissed = true;
        cx.notify();
    }

    /// The step that hands the verified update to the installer once the app has closed.
    /// It blocks for the hand-off like Qt's `installAtExit`.
    pub(crate) fn install_at_exit(&self) -> impl FnOnce() -> ExitAction + Send + 'static {
        let done = self.exit_action.clone();
        let is_ready = self.installer.state == InstallerState::Ready;
        let requests = is_ready.then(|| self.requests.clone());
        move || {
            done.or_else(|| {
                let (tx, rx) = mpsc::channel();
                requests?.send(Request::InstallAtExit(tx)).ok()?;
                rx.recv_timeout(Duration::from_secs(120)).ok()
            })
            .unwrap_or_default()
        }
    }

    fn installs_with_busy_window(&self) -> bool {
        self.exit_action.is_none()
            && self.installer.state == InstallerState::Ready
            && match self.package {
                PackageKind::Deb | PackageKind::Rpm => self.pkexec,
                PackageKind::NsisUser | PackageKind::NsisMachine => true,
                _ => false,
            }
    }

    pub(crate) fn open_release_page_of(&self, version: &str) {
        let url = format!("{}v{version}", self.page_base);
        self.request(Request::OpenReleasePage(url));
    }

    pub(crate) fn all_release_notes_url() -> String {
        WhatsNew::all_release_notes_url(&UpdateFeed::github())
    }
}

impl UpdatesUi {
    pub(crate) fn ready_bar(&self, cx: &App) -> Value {
        let manual = self.installer.state == InstallerState::Manual;
        if self.bar_dismissed || !(manual || self.installer.state == InstallerState::Ready) {
            return Value::Null;
        }
        let text = if manual {
            tr_args(
                cx,
                "main-window-update-downloaded",
                &[("arg1", self.installer.ready_file.clone())],
            )
        } else {
            tr_args(
                cx,
                "main-window-hikarisub-is-ready-to-install",
                &[("arg1", self.installer.ready_version.clone())],
            )
        };
        let actions: &[(&str, &str, &str, &str)] = if manual {
            &[
                (
                    "app.update_bar.show_in_folder",
                    "main-window-show-in-folder",
                    "show-in-folder",
                    "normal",
                ),
                (
                    "app.update_bar.copy_command",
                    "main-window-copy-install-command",
                    "edit-copy",
                    "normal",
                ),
            ]
        } else {
            &[
                (
                    "app.update_bar.whats_new",
                    "main-window-what-s-new-9a41af47",
                    "whats-new",
                    "flat",
                ),
                (
                    "app.update_bar.restart_now",
                    "main-window-restart-now",
                    "restart",
                    "primary",
                ),
                ("app.update_bar.dismiss", "main-window-later", "", "normal"),
            ]
        };
        json!({
            "severity": "info",
            "icon_role": "check-updates",
            "text": text.to_string(),
            "closable": manual,
            "close_command": "app.update_bar.dismiss",
            "actions": actions
                .iter()
                .map(|(command, label, icon, kind)| {
                    let mut action = json!({
                        "command": command,
                        "label": tr(cx, label).to_string(),
                        "kind": kind,
                    });
                    if !icon.is_empty() {
                        action["icon_role"] = json!(icon);
                    }
                    action
                })
                .collect::<Vec<_>>(),
        })
    }
}

/// Commands behind the update-ready bar; the bar strip reads `app.update_bar` and dispatches the rest.
pub(crate) fn register_bar_commands(cx: &mut App) {
    fn with_ui(
        cx: &mut App,
        f: impl FnOnce(&mut UpdatesUi, &mut Context<UpdatesUi>),
    ) -> Result<Value, CommandError> {
        let ui = updates(cx).ok_or_else(|| CommandError::Execution("updates are off".into()))?;
        ui.update(cx, f);
        Ok(Value::Null)
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("app.update_bar", |_, _, cx| {
            Ok(updates(cx).map_or(Value::Null, |ui| ui.read(cx).ready_bar(cx)))
        });
        reg.register_handler("app.update_bar.dismiss", |_, _, cx| {
            with_ui(cx, |ui, cx| ui.dismiss_bar(cx))
        });
        reg.register_handler("app.update_bar.show_in_folder", |_, _, cx| {
            with_ui(cx, |ui, _| ui.show_in_folder())
        });
        reg.register_handler("app.update_bar.copy_command", |_, _, cx| {
            let command = updates(cx)
                .map(|ui| ui.read(cx).installer.manual_command.clone())
                .unwrap_or_default();
            cx.write_to_clipboard(ClipboardItem::new_string(command));
            Ok(Value::Null)
        });
        reg.register_handler("app.update_bar.whats_new", |_, _, cx| {
            with_ui(cx, |ui, _| {
                let version = ui.installer.ready_version.clone();
                ui.open_release_page_of(&version);
            })
        });
        reg.register_handler("app.update_bar.restart_now", |_, _, cx| {
            with_ui(cx, |ui, cx| ui.restart_now(cx))?;
            CommandRegistry::dispatch_global("GLOBAL_QUIT", &Value::Null, None, cx)
        });
    });
}

fn notice(level: ToastLevel, title: SharedString, text: SharedString, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let message = SharedString::from(format!("{title}\n{text}"));
    toasts.update(cx, |host, cx| {
        let fades = level == ToastLevel::Info;
        host.push(level, message, fades.then_some(NOTICE_TTL), cx);
    });
}

fn skipped_text(skipped: SkippedRelease, cx: &App) -> SharedString {
    let (key, detail) = match skipped.reason {
        SkipReason::Unread(err) => ("main-window-update-skipped-unread", err.to_string()),
        SkipReason::Signature(problem) => (
            "main-window-update-skipped-signature",
            signature_problem_text(problem).to_owned(),
        ),
        SkipReason::InvalidManifest => ("main-window-update-skipped-invalid", String::new()),
    };
    tr_args(cx, key, &[("arg1", skipped.tag), ("arg2", detail)])
}

fn handle_event(entity: &Entity<UpdatesUi>, event: Event, cx: &mut App) {
    match event {
        Event::Skipped(skipped) => {
            let text = skipped_text(skipped, cx);
            log_line(cx, LogSeverity::Warning, "hikari.updates", text.to_string());
        }
        Event::Notice { problem, at_start } => {
            let title = if at_start {
                tr(cx, "main-window-install-update")
            } else {
                tr(cx, "main-window-download-and-install")
            };
            notice(ToastLevel::Error, title, problem_text(problem, cx), cx);
        }
        Event::Checking(checking) => entity.update(cx, |ui, cx| {
            ui.checking = checking;
            cx.notify();
        }),
        Event::Finished(CheckEvent::Available { offer, interactive }) => {
            entity.update(cx, |ui, cx| {
                ui.offer = Some(offer);
                cx.notify();
            });
            UpdateAvailableDialog::open(!interactive, cx);
        }
        Event::Finished(CheckEvent::Current { .. }) => {
            let title = tr(cx, "main-window-check-for-updates-7322f65c");
            let text = tr(cx, "main-window-you-already-have-the-latest");
            notice(ToastLevel::Info, title, text, cx);
        }
        Event::Finished(CheckEvent::Failed { .. }) => {
            let title = tr(cx, "main-window-check-for-updates-7322f65c");
            let text = tr(cx, "main-window-cannot-check-for-updates");
            notice(ToastLevel::Warning, title, text, cx);
        }
        Event::Finished(CheckEvent::Silent) => {}
        Event::Installer(snapshot) => {
            let bar_before = entity.read(cx).ready_bar(cx);
            let ready = matches!(
                snapshot.state,
                InstallerState::Ready | InstallerState::Manual
            );
            let became_ready = entity.update(cx, |ui, cx| {
                let was_ready = matches!(
                    ui.installer.state,
                    InstallerState::Ready | InstallerState::Manual
                ) && ui.installer.ready_version == snapshot.ready_version;
                ui.installer = snapshot;
                if ready && !was_ready {
                    ui.bar_dismissed = false;
                }
                cx.notify();
                ready && !was_ready
            });
            if became_ready {
                super::dialog_window::close("updateAvailable", cx);
            }
            if entity.read(cx).ready_bar(cx) != bar_before {
                let _ = CommandRegistry::dispatch_global(
                    "app.inline_bars.changed",
                    &Value::Null,
                    None,
                    cx,
                );
            }
        }
        Event::Progress(progress) => entity.update(cx, |ui, cx| {
            ui.installer.state = InstallerState::Downloading;
            ui.installer.progress = progress.clamp(0.0, 1.0);
            cx.notify();
        }),
        Event::WhatsNew(snapshot) => entity.update(cx, |ui, cx| {
            ui.whats_new = snapshot;
            cx.notify();
        }),
        Event::Setting(id, value) => {
            if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
                settings.update(cx, |s, cx| {
                    let _ = s.set(id, value, cx);
                });
            }
        }
        Event::OpenUrl(url) => cx.open_url(&url),
        Event::Reveal(path) => cx.reveal_path(&path),
    }
}

fn release_notes(prefix: impl Into<SharedString>, notes: &str, cx: &App) -> Div {
    markdown(prefix, notes, open_link(), cx).line_height(UiFont::label_height(cx) * 1.1)
}

fn open_link() -> OpenLink {
    Arc::new(|url: &str, cx: &mut App| {
        if hikari_updates::is_web_link(url) {
            cx.open_url(url);
        }
    })
}

const AVAILABLE_SIZE: (f32, f32) = (600.0, 352.0);
const ROW_SPACING: f32 = 12.0;
const PROGRESS_ROW: f32 = 24.0;
const NOTICE_ROW: f32 = 18.0;
const AUR_ROWS: f32 = 82.0;

pub(crate) struct UpdateAvailableDialog {
    focus: FocusHandle,
    default: FocusHandle,
    updates: Entity<UpdatesUi>,
    copied: bool,
    extra_height: f32,
    scroll: ScrollHandle,
    _observe: Subscription,
}

impl UpdateAvailableDialog {
    pub(crate) fn open(quiet: bool, cx: &mut App) {
        let Some(updates) = updates(cx) else {
            return;
        };
        let title = |cx: &App| tr(cx, "main-window-a-new-version-is-available");
        let spec = DialogSpec {
            id: "updateAvailable",
            title: title(cx),
            width: AVAILABLE_SIZE.0,
            height: AVAILABLE_SIZE.1,
            resizable: true,
            closable: true,
            activate: !quiet,
        };
        open_dialog(spec, cx, move |window, cx| {
            retitle_with_language(title, window, cx);
            let default = cx.focus_handle().tab_stop(true);
            focus_as_tab(&default, window, cx);
            let observe = cx.observe(&updates, |_, _, cx| cx.notify());
            Self {
                focus: cx.focus_handle(),
                default,
                updates,
                copied: false,
                extra_height: 0.0,
                scroll: ScrollHandle::new(),
                _observe: observe,
            }
        });
    }
}

impl Render for UpdateAvailableDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let ui = self.updates.read(cx);
        let Some(release) = ui.offer.clone() else {
            return div().size_full().bg(p.panel);
        };
        let downloading = ui.installer.state == InstallerState::Downloading;
        let progress = ui.installer.progress;
        let aur = release.offer == OfferKind::Aur;
        let aur_command = aur && release.aur_carries;
        let installs = release.offer == OfferKind::Install && ui.auto_install();
        let runs = release.offer != OfferKind::Requirement;
        let offers = runs && !aur_command && !downloading;
        let you_have = tr_args(
            cx,
            "main-window-you-have-version",
            &[("arg1", ui.version.clone())],
        );
        let command_text = ui.aur_command.clone();
        let updates = self.updates.clone();
        let extra = [
            (downloading, PROGRESS_ROW),
            (!runs, NOTICE_ROW),
            (aur && !aur_command, NOTICE_ROW),
            (aur_command, AUR_ROWS),
        ]
        .iter()
        .filter(|(shown, _)| *shown)
        .map(|(_, height)| height + ROW_SPACING)
        .sum::<f32>();
        if extra != self.extra_height {
            self.extra_height = extra;
            grow_window(AVAILABLE_SIZE.1 + extra, window, cx);
        }

        let mut body: Vec<gpui::AnyElement> = Vec::new();
        let mut header = row(cx).items_center().gap(px(14.0)).w_full();
        if let Some(glyph) = icon("check-updates", 32.0, p.raw_text, p.raw_accent, window, cx) {
            header = header.child(glyph);
        }
        header = header.child(
            div()
                .flex()
                .flex_col()
                .gap(px(2.0))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(dialog_text_size(18.0, cx))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .text_align_by(&release.name)
                        .child(SharedString::from(release.name.clone())),
                )
                .child(div().text_color(p.muted).child(you_have)),
        );
        body.push(header.into_any_element());
        body.push(
            scroll_area(
                field_box(cx).flex_1().min_h(px(96.0)).mt(px(2.0)),
                div()
                    .id("updateNotes")
                    .size_full()
                    .p(px(6.0))
                    .overflow_y_scroll()
                    .track_scroll(&self.scroll)
                    .child(release_notes("updateNotes", &release.notes, cx)),
                ScrollBar::vertical("updateNotes-scroll-bar", &self.scroll),
            )
            .into_any_element(),
        );
        if !runs {
            let text = if release.requirement_is_os {
                tr_args(
                    cx,
                    "main-window-this-version-needs-windows-or",
                    &[("arg1", release.requirement.clone())],
                )
            } else {
                tr_args(
                    cx,
                    "main-window-this-version-needs-glibc-or",
                    &[("arg1", release.requirement.clone())],
                )
            };
            body.push(warning_row(text, window, cx));
        }
        if aur && !aur_command {
            let text = tr_args(
                cx,
                "main-window-the-aur-package-carries-stable",
                &[("arg1", release.version.clone())],
            );
            body.push(warning_row(text, window, cx));
        }
        if aur_command {
            let copied = self.copied;
            let command = command_text.clone();
            body.push(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .child(
                        div()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(tr(cx, "main-window-update-with-your-aur-helper")),
                    )
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(tr(cx, "main-window-you-installed-hikarisub-from-the")),
                    )
                    .child(
                        row(cx)
                            .gap(px(8.0))
                            .mt(px(4.0))
                            .child(
                                field_box(cx)
                                    .flex_1()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                                    .text_align_by(&command_text)
                                    .child(SharedString::from(command_text)),
                            )
                            .child(icon_text_button(
                                "updateAurCopy",
                                "edit-copy",
                                if copied {
                                    tr(cx, "main-window-copied")
                                } else {
                                    tr(cx, "main-window-copy")
                                },
                                true,
                                window,
                                cx,
                                {
                                    let entity = cx.entity().downgrade();
                                    move |_, _, cx| {
                                        cx.write_to_clipboard(ClipboardItem::new_string(
                                            command.clone(),
                                        ));
                                        let _ = entity.update(cx, |this, cx| {
                                            this.copied = true;
                                            cx.notify();
                                            cx.spawn(async move |this, cx| {
                                                cx.background_executor()
                                                    .timer(Duration::from_secs(2))
                                                    .await;
                                                let _ = this.update(cx, |this, cx| {
                                                    this.copied = false;
                                                    cx.notify();
                                                });
                                            })
                                            .detach();
                                        });
                                    }
                                },
                            )),
                    )
                    .into_any_element(),
            );
        }
        if downloading {
            body.push(
                row(cx)
                    .items_center()
                    .gap(px(12.0))
                    .child(progress_bar(progress, cx))
                    .child(
                        div()
                            .font_features(tabular_figures())
                            .text_color(p.muted)
                            .child(tr_args(
                                cx,
                                "main-window-downloading",
                                &[("arg1", format!("{}", (progress * 100.0).round() as i64))],
                            )),
                    )
                    .into_any_element(),
            );
        }

        let skip_version = release.version.clone();
        let skip = icon_text_button(
            "updateSkip",
            "skip-version",
            tr(cx, "main-window-skip-this-version"),
            !downloading,
            window,
            cx,
            {
                let updates = updates.clone();
                move |_, window, cx| {
                    updates
                        .read(cx)
                        .request(Request::SkipVersion(skip_version.clone()));
                    window.remove_window();
                }
            },
        );
        let mut buttons = Vec::new();
        if offers {
            let label = if aur {
                tr(cx, "main-window-open-the-release-page")
            } else if installs {
                tr(cx, "main-window-download-and-install")
            } else {
                tr(cx, "main-window-open-the-download-page")
            };
            let url = release.url.clone();
            let updates = updates.clone();
            buttons.push(
                default_button("updateOffer", label, &self.default, move |_, _, cx| {
                    if installs {
                        updates.update(cx, |ui, cx| {
                            ui.installer.state = InstallerState::Downloading;
                            ui.installer.progress = 0.0;
                            ui.request(Request::DownloadOffer);
                            cx.notify();
                        });
                    } else {
                        updates
                            .read(cx)
                            .request(Request::OpenReleasePage(url.clone()));
                    }
                })
                .into_any_element(),
            );
        }
        if !downloading {
            let updates = updates.clone();
            buttons.push(
                plain_button(
                    "updateRemind",
                    tr(cx, "main-window-remind-me-later"),
                    true,
                    cx,
                    move |_, window, cx| {
                        updates.read(cx).request(Request::RemindInAWeek);
                        window.remove_window();
                    },
                )
                .into_any_element(),
            );
        }
        if !offers {
            buttons.push(
                default_button(
                    "updateClose",
                    tr(cx, "main-window-close"),
                    &self.default,
                    |_, w, _| w.remove_window(),
                )
                .into_any_element(),
            );
        }
        let url = release.url;
        let entity_updates = self.updates.clone();
        dialog_chrome(
            DialogChrome {
                body,
                leading: vec![skip.into_any_element()],
                buttons,
            },
            &self.focus,
            window,
            cx,
            |window, _| window.remove_window(),
            move |window, cx| {
                if !offers {
                    window.remove_window();
                } else if installs {
                    entity_updates.update(cx, |ui, cx| {
                        ui.installer.state = InstallerState::Downloading;
                        ui.request(Request::DownloadOffer);
                        cx.notify();
                    });
                } else {
                    entity_updates
                        .read(cx)
                        .request(Request::OpenReleasePage(url.clone()));
                }
            },
        )
    }
}

fn warning_row(text: SharedString, window: &Window, cx: &App) -> gpui::AnyElement {
    let p = palette(cx);
    let mut line = row(cx).gap(px(8.0)).w_full();
    if let Some(glyph) = icon(
        "notice-warning",
        16.0,
        p.raw_warning,
        p.raw_warning,
        window,
        cx,
    ) {
        line = line.child(glyph);
    }
    line.child(div().flex_1().child(text)).into_any_element()
}

fn progress_bar(progress: f64, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    let fill = gpui::Hsla {
        l: (p.accent.l * 1.08).min(1.0),
        ..p.accent
    };
    div()
        .flex()
        .justify_start_for(program_direction(cx))
        .flex_1()
        .h(px(24.0))
        .rounded(px(2.0))
        .bg(p.field)
        .child(
            div()
                .h_full()
                .rounded(px(2.0))
                .bg(fill)
                .w(gpui::relative(progress.clamp(0.0, 1.0) as f32)),
        )
}

fn problem_text(problem: UpdateProblem, cx: &App) -> SharedString {
    use UpdateProblem as P;
    let (id, args) = match problem {
        P::DownloadFailed { error } => ("cannot-download-the-update", vec![error]),
        P::WrongChecksum => ("the-downloaded-update-does-not", vec![]),
        P::CannotWrite { folder } => ("cannot-write-the-update-to", vec![folder]),
        P::DownloadGone { version } => ("the-download-of-hikarisub-changed", vec![version]),
        P::OpenInstallFolder { version, file } => {
            ("hikarisub-is-installed-for-all", vec![version, file])
        }
        P::InstallerNotStarted { version, file } => {
            ("the-installer-of-hikarisub-could", vec![version, file])
        }
        P::InstallerNotFinished { version } => ("hikarisub-was-not-installed-its", vec![version]),
        P::PackageRejected { version } => ("the-downloaded-hikarisub-package-did", vec![version]),
        P::ReleaseNotChecked { version } => ("hikarisub-could-not-be-checked", vec![version]),
        P::CannotKeepCopy { image } => ("cannot-keep-a-copy-of", vec![image]),
        P::CannotReplace { image } => ("cannot-replace-so-the-update", vec![image]),
        P::PutBack { version } => ("hikarisub-did-not-start-so", vec![version]),
        P::PackageManagerBusy { version } => ("hikarisub-was-not-installed-because", vec![version]),
        P::PackageManagerFailed {
            version,
            code,
            file,
        } => (
            "the-package-manager-could-not",
            vec![version, code.to_string(), file],
        ),
        P::NotInstalled { version, code } => (
            "the-update-to-hikarisub-could",
            vec![version, code.to_string()],
        ),
        P::Saved(text) => return text.into(),
    };
    let args: Vec<(&str, String)> = ["arg1", "arg2", "arg3"].into_iter().zip(args).collect();
    tr_args(cx, &format!("main-window-{id}"), &args)
}

pub(crate) fn quit(cx: &mut App) {
    crate::mux::after_edits(|cx| after_saves(Awaited::All, quit_now, cx), cx);
}

fn quit_now(cx: &mut App) {
    let Some(ui) = updates(cx).filter(|ui| ui.read(cx).installs_with_busy_window()) else {
        cx.quit();
        return;
    };
    crate::windows::begin_quit(cx);
    let version = ui.read(cx).installer.ready_version.clone();
    UpdateInstallingWindow::open(version, cx);
    let (tx, mut rx) = unbounded::<ExitAction>();
    ui.read(cx).request(Request::InstallBusy(tx));
    for handle in cx.windows() {
        if super::dialog_window::id_of(handle, cx) != Some(INSTALLING) {
            let _ = handle.update(cx, |_, window, _| window.remove_window());
        }
    }
    let weak = ui.downgrade();
    cx.spawn(async move |cx: &mut AsyncApp| {
        let action = rx.next().await.unwrap_or_default();
        cx.update(|cx| {
            let _ = weak.update(cx, |ui, _| ui.exit_action = Some(action));
            quit_after_saves(cx);
        });
    })
    .detach();
}

const INSTALLING: &str = "updateInstallingWindow";

struct UpdateInstallingWindow {
    focus: FocusHandle,
    version: String,
}

impl UpdateInstallingWindow {
    fn open(version: String, cx: &mut App) {
        let title = |cx: &App| tr(cx, "main-window-install-update");
        let spec = DialogSpec {
            id: INSTALLING,
            title: title(cx),
            width: 440.0,
            height: 120.0,
            resizable: false,
            closable: false,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            retitle_with_language(title, window, cx);
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            Self { focus, version }
        });
    }
}

impl Render for UpdateInstallingWindow {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let text = if self.version.is_empty() {
            tr(cx, "main-window-installing-update")
        } else {
            tr_args(
                cx,
                "main-window-installing-hikarisub",
                &[("arg1", self.version.clone())],
            )
        };
        let body = row(cx)
            .gap(px(16.0))
            .w(px(392.0))
            .child(busy_ring(
                "update-installing",
                40.0,
                &ControlColours::active(cx),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(4.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .text_size(dialog_text_size(14.0, cx))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(text),
                    )
                    .child(
                        div()
                            .text_color(p.muted)
                            .child(tr(cx, "main-window-enter-your-password-when-the")),
                    ),
            );
        dialog_chrome(
            DialogChrome {
                body: vec![body.into_any_element()],
                leading: Vec::new(),
                buttons: Vec::new(),
            },
            &self.focus,
            window,
            cx,
            |_, _| {},
            |_, _| {},
        )
    }
}

#[cfg(windows)]
pub(crate) fn windows_process_mode(version: &str) -> Option<i32> {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let kind = hikari_package_info::detect_current_package_kind().kind;
    let all_users = kind == PackageKind::NsisMachine;
    if arguments.first().map(String::as_str) == Some(hikari_updates::APPLY_UPDATE_SWITCH) {
        return Some(apply_update(version, all_users, &arguments[1..]));
    }
    if hikari_os_hooks::setup_running()
        && matches!(kind, PackageKind::NsisUser | PackageKind::NsisMachine)
    {
        hikari_os_hooks::ask_start_after_setup();
        return Some(0);
    }
    None
}

#[cfg(windows)]
fn apply_update(version: &str, all_users: bool, arguments: &[String]) -> i32 {
    use hikari_updates::{APPLY_BAD_ARGUMENTS, APPLY_FAILED};
    let words: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let Some(request) = hikari_updates::parse_apply_arguments(&words) else {
        return APPLY_BAD_ARGUMENTS;
    };
    let Some(install_dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    else {
        return APPLY_FAILED;
    };
    let staging_parent = if all_users {
        if !hikari_os_hooks::single_instance_host::current_process_is_elevated().unwrap_or(false) {
            return APPLY_BAD_ARGUMENTS;
        }
        hikari_os_hooks::system_temp_folder()
    } else {
        None
    };
    let feed = test_feed().map(|f| f.download_base);
    let sums = Rc::new(RefCell::new(String::new()));
    let staged = RefCell::new(Vec::new());
    let mut env = hikari_updates::ApplyEnv {
        installed: version.to_owned(),
        install_dir: install_dir.to_string_lossy().into_owned(),
        all_users,
        staging_parent,
        source_override: None,
        fetch_sums: {
            let sums = Rc::clone(&sums);
            Box::new(move |version: &str| {
                if !hikari_updates::is_release_version(version) {
                    return None;
                }
                let url = match &feed {
                    Some(base) => format!("{base}v{version}/{}", hikari_updates::SUMS_NAME),
                    None => hikari_updates::sums_url(version),
                };
                let base = feed.clone();
                let body = hikari_os_hooks::fetch_https_with_policy(
                    &url,
                    &move |hop: &str| match &base {
                        Some(base) => hop.starts_with(base.as_str()),
                        None => hikari_os_hooks::is_release_host_url(hop),
                    },
                    hikari_updates::MAX_SUMS_BYTES,
                )?;
                let text = String::from_utf8(body).ok()?;
                *sums.borrow_mut() = text.clone();
                Some(text)
            })
        },
        stage_private_copy: Some(Box::new(|source: &Path, parent: &Path, asset: &str| {
            let expected = hikari_updates::listed_sha256(&sums.borrow(), asset)?;
            let copy =
                hikari_os_hooks::stage_private_verified_copy(source, parent, asset, &expected)
                    .ok()?;
            let pair = (copy.folder.clone(), copy.file.clone());
            staged.borrow_mut().push(copy);
            Some(pair)
        })),
        run: Box::new(|installer: &Path, arguments: &str| {
            let command_line = format!(
                "{} {arguments}",
                hikari_updates::quote_windows_arg(&installer.to_string_lossy())
            );
            hikari_os_hooks::launch_installer(installer, &command_line)
        }),
    };
    hikari_updates::apply(&request, &mut env)
}

const NOTES_HEIGHT: f32 = 400.0;

fn whats_new_height(intro: bool, cx: &App) -> f32 {
    let intro = if intro {
        f32::from(UiFont::label_height(cx)) + 8.0 + 12.0
    } else {
        0.0
    };
    24.0 + intro + NOTES_HEIGHT + 24.0 + footer_button_height(cx) + 24.0
}

pub(crate) struct WhatsNewDialog {
    focus: FocusHandle,
    default: FocusHandle,
    updates: Entity<UpdatesUi>,
    notes_focus: FocusHandle,
    scroll: ScrollHandle,
    _observe: Subscription,
}

impl WhatsNewDialog {
    pub(crate) fn open(cx: &mut App) {
        let Some(updates) = updates(cx) else {
            return;
        };
        updates.read(cx).fetch_whats_new();
        let title = |cx: &App| tr(cx, "main-window-what-s-new-9a41af47");
        let spec = DialogSpec {
            id: "whatsNew",
            title: title(cx),
            width: 620.0,
            height: whats_new_height(false, cx),
            resizable: true,
            closable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            retitle_with_language(title, window, cx);
            let default = cx.focus_handle().tab_stop(true);
            focus_as_tab(&default, window, cx);
            let observe = cx.observe(&updates, |_, _, cx| cx.notify());
            Self {
                focus: cx.focus_handle(),
                default,
                updates,
                notes_focus: cx.focus_handle().tab_stop(true),
                scroll: ScrollHandle::new(),
                _observe: observe,
            }
        });
    }
}

fn short_date(iso: &str, cx: &App) -> String {
    let i18n = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.read(cx));
    let pattern = short_date_pattern(i18n.map_or("en", |i18n| i18n.locale()));
    parse_date(iso, "yyyy-MM-dd").map_or_else(String::new, |date| format_date(date, pattern))
}

impl Render for WhatsNewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let snapshot = self.updates.read(cx).whats_new.clone();
        let mut body: Vec<gpui::AnyElement> = Vec::new();
        let intro = !snapshot.releases.is_empty() && !snapshot.since.is_empty();
        grow_window(whats_new_height(intro, cx), window, cx);
        if intro {
            body.push(
                div()
                    .pb(px(8.0))
                    .text_color(p.muted)
                    .child(tr_args(
                        cx,
                        "main-window-changes-since-version-the-one",
                        &[("arg1", snapshot.since.clone())],
                    ))
                    .into_any_element(),
            );
        }
        let frame = field_box(cx).flex_1().min_h(px(200.0)).w_full();
        let frame = if snapshot.releases.is_empty() {
            frame
                .flex()
                .items_center()
                .justify_center()
                .child(empty_state(&snapshot, window, cx))
        } else {
            scroll_area(
                frame,
                notes_list(&snapshot, &self.scroll, cx)
                    .track_focus(&self.notes_focus)
                    .on_key_down(cx.listener(|this, event: &KeyDownEvent, _, cx| {
                        if scroll_by_key(&this.scroll, &event.keystroke.key) {
                            cx.stop_propagation();
                            cx.notify();
                        }
                    })),
                ScrollBar::vertical("whatsNewDialogNotes-scroll-bar", &self.scroll),
            )
        };
        body.push(frame.into_any_element());
        let all = icon_text_button(
            "whatsNewAllReleaseNotes",
            "open-link",
            tr(cx, "main-window-all-release-notes-27ba90ca"),
            true,
            window,
            cx,
            |_, _, cx| cx.open_url(&UpdatesUi::all_release_notes_url()),
        );
        let close = default_button(
            "whatsNewClose",
            tr(cx, "main-window-close"),
            &self.default,
            |_, w, _| w.remove_window(),
        );
        dialog_chrome(
            DialogChrome {
                body,
                leading: vec![all.into_any_element()],
                buttons: vec![close.into_any_element()],
            },
            &self.focus,
            window,
            cx,
            |window, _| window.remove_window(),
            |window, _| window.remove_window(),
        )
    }
}

fn empty_state(snapshot: &WhatsNewSnapshot, window: &Window, cx: &App) -> gpui::AnyElement {
    let p = palette(cx);
    let failed = snapshot.state == WhatsNewState::Failed;
    let title = match snapshot.state {
        WhatsNewState::Fetching => tr(cx, "main-window-fetching-the-release-notes"),
        WhatsNewState::Failed => tr(cx, "main-window-cannot-fetch-the-release-notes"),
        WhatsNewState::None => tr(cx, "main-window-no-release-notes-for-this"),
        WhatsNewState::Ready | WhatsNewState::Off => tr(cx, "main-window-no-release-notes-yet"),
    };
    let text = match snapshot.state {
        WhatsNewState::Failed => Some(tr(cx, "main-window-hikarisub-tries-again-at-the")),
        WhatsNewState::Off => Some(tr(cx, "main-window-hikarisub-fetches-the-release-notes")),
        _ => None,
    };
    let mut column = div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(10.0))
        .w_full()
        .px(px(24.0));
    if snapshot.state != WhatsNewState::Fetching {
        let (role, colour, accent) = if failed {
            ("notice-warning", p.raw_warning, p.raw_warning)
        } else {
            ("whats-new", p.raw_text, p.raw_accent)
        };
        if let Some(glyph) = icon(role, 32.0, colour, accent, window, cx) {
            column = column.child(glyph);
        }
    }
    column = column.child(
        div()
            .w_full()
            .font_weight(FontWeight::SEMIBOLD)
            .text_center()
            .child(title),
    );
    if snapshot.state == WhatsNewState::Fetching {
        column = column.child(div().w(px(200.0)).child(progress_bar(0.35, cx)));
    }
    if let Some(text) = text {
        column = column.child(div().w_full().text_color(p.muted).text_center().child(text));
    }
    column.into_any_element()
}

fn scroll_by_key(scroll: &ScrollHandle, key: &str) -> bool {
    let page = scroll.bounds().size.height;
    let furthest = scroll.max_offset().y;
    let step = match key {
        "up" => (page + furthest) * -0.1,
        "down" => (page + furthest) * 0.1,
        "pageup" => page * -0.9,
        "pagedown" => page * 0.9,
        _ => return false,
    };
    let mut offset = scroll.offset();
    offset.y = (offset.y - step).clamp(-furthest, px(0.0));
    scroll.set_offset(offset);
    true
}

fn notes_list(snapshot: &WhatsNewSnapshot, scroll: &ScrollHandle, cx: &App) -> Stateful<Div> {
    let p = palette(cx);
    let small = dialog_text_size(11.0, cx);
    let mut list = div()
        .id("whatsNewDialogNotes")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(scroll)
        .flex()
        .flex_col();
    for (index, release) in snapshot.releases.iter().enumerate() {
        let mut header = row(cx).items_start().gap(px(8.0)).mt(px(12.0)).child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
                .text_align_by(&release.name)
                .child(SharedString::from(release.name.clone())),
        );
        if release.prerelease {
            header = header.child(
                div()
                    .mt(px(1.0))
                    .px(px(5.0))
                    .border_1()
                    .border_color(p.control)
                    .rounded(px(3.0))
                    .text_size(small)
                    .text_color(p.muted)
                    .child(tr(cx, "main-window-pre-release")),
            );
        }
        if !release.date.is_empty() {
            header = header.child(
                div()
                    .mt(px(1.0))
                    .text_size(small)
                    .font_features(tabular_figures())
                    .text_color(p.muted)
                    .child(SharedString::from(short_date(&release.date, cx))),
            );
        }
        let mut section = div()
            .flex()
            .flex_col()
            .gap(px(4.0))
            .px(px(16.0))
            .when(index > 0, |d| d.mt(px(10.0)));
        if index > 0 {
            section = section.child(div().h(px(1.0)).w_full().bg(p.raised));
        }
        section = section.child(header).child(release_notes(
            format!("release{index}"),
            &release.notes,
            cx,
        ));
        list = list.child(section);
    }
    if snapshot.more > 0 {
        let link = tr(cx, "main-window-all-release-notes-1161774e");
        let text = if snapshot.more == 1 {
            tr_args(
                cx,
                "main-window-and-1-earlier-version",
                &[("arg1", link.to_string())],
            )
        } else {
            super::dialog_window::tr_count(
                cx,
                "main-window-and-earlier-versions",
                snapshot.more as i64,
                &[("arg1", link.to_string())],
            )
        };
        list = list.child(
            div()
                .id("releaseNotesMore")
                .mt(px(14.0))
                .px(px(16.0))
                .text_color(p.accent)
                .cursor_pointer()
                .on_click(|_, _, cx| cx.open_url(&UpdatesUi::all_release_notes_url()))
                .child(text),
        );
    }
    list.child(div().h(px(12.0)))
}
