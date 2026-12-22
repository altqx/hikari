use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{
    App, AppContext as _, AsyncApp, BorrowAppContext as _, ClipboardItem, Context, Entity,
    FocusHandle, FontWeight, Global, IntoElement, ParentElement, Render, SharedString, Styled,
    Subscription, Window, div, prelude::*, px,
};
use hikari_settings::{SettingDefinition, SettingValue, Settings, SettingsStorage, WindowId};
use hikari_shell::{
    CommandError, CommandRegistry, SettingsChanged, SettingsHandle, ToastHandle, ToastLevel,
};
use hikari_updates::{
    BoxedStorage, CheckEvent, DownloadOutcome, ExitAction, InstallerState, OfferInfo, OfferKind,
    ShownRelease, UpdateChecker, UpdateEnvironment, UpdateFeed, WhatsNew, WhatsNewState,
};
use serde_json::{Value, json};

use super::dialog_window::{
    BODY_TEXT_PX, DialogChrome, DialogSpec, dialog_chrome, field_box, icon, icon_text_button,
    open_dialog, palette, plain_button, primary_button, tr, tr_args,
};
use super::release_notes::{OpenLink, release_notes};
use crate::update_transport::{HttpsUpdateTransport, ProgressSink};

const MIRRORED: [&str; 5] = [
    "updater.autoCheck",
    "updater.checkForStable",
    "updater.autoInstall",
    "updater.nextCheck",
    "updater.skippedVersion",
];
const NOTICE_TTL: Duration = Duration::from_secs(8);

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
}

enum Event {
    Notice { message: String, at_start: bool },
    Checking(bool),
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
                    let message = self.checker.installer_mut().start();
                    if !message.is_empty() {
                        self.send(Event::Notice {
                            message,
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
                    match self.checker.download_offer() {
                        DownloadOutcome::Failed { message, report } => {
                            if report {
                                self.send(Event::Notice {
                                    message,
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
        let worker_values = Arc::clone(&values);
        let worker_events = events_tx.clone();
        let worker_version = version.clone();
        let test_files = test_feed().map(|_| "file://".to_owned());
        let _ = std::thread::Builder::new()
            .name("hikari-updates".to_owned())
            .spawn(move || {
                let progress_events = worker_events.clone();
                let progress: ProgressSink = Arc::new(move |done, total| {
                    if total > 0 {
                        let _ = progress_events
                            .unbounded_send(Event::Progress(done as f64 / total as f64));
                    }
                });
                let transport = Arc::new(HttpsUpdateTransport::new(
                    &worker_version,
                    Some(progress),
                    test_files,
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

    /// Hands the verified update to the installer at quit; blocks for the hand-off like Qt's `installAtExit`.
    pub(crate) fn install_at_exit(&self) -> ExitAction {
        let (tx, rx) = mpsc::channel();
        if self.requests.send(Request::InstallAtExit(tx)).is_err() {
            return ExitAction::default();
        }
        rx.recv_timeout(Duration::from_secs(120))
            .unwrap_or_default()
    }

    pub(crate) fn open_release_page_of(&self, version: &str) {
        let url = format!("{}v{version}", UpdateFeed::github().page_base);
        self.request(Request::OpenReleasePage(url));
    }

    pub(crate) fn all_release_notes_url() -> String {
        WhatsNew::all_release_notes_url(&UpdateFeed::github())
    }
}

impl UpdatesUi {
    /// Qt's `UpdateReadyBar` content as JSON for the inline bar strip, or `null` while it is hidden.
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
        let actions: &[(&str, &str)] = if manual {
            &[
                (
                    "app.update_bar.show_in_folder",
                    "main-window-show-in-folder",
                ),
                (
                    "app.update_bar.copy_command",
                    "main-window-copy-install-command",
                ),
            ]
        } else {
            &[
                (
                    "app.update_bar.whats_new",
                    "main-window-what-s-new-9a41af47",
                ),
                ("app.update_bar.restart_now", "main-window-restart-now"),
                ("app.update_bar.dismiss", "main-window-later"),
            ]
        };
        json!({
            "severity": "info",
            "text": text.to_string(),
            "closable": manual,
            "close_command": "app.update_bar.dismiss",
            "actions": actions
                .iter()
                .map(|(command, label)| json!({ "command": command, "label": tr(cx, label).to_string() }))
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
        host.push(level, message, Some(NOTICE_TTL), cx);
    });
}

fn handle_event(entity: &Entity<UpdatesUi>, event: Event, cx: &mut App) {
    match event {
        Event::Notice { message, at_start } => {
            let title = if at_start {
                tr(cx, "main-window-install-update")
            } else {
                tr(cx, "main-window-download-and-install")
            };
            notice(ToastLevel::Error, title, message.into(), cx);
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

fn open_link() -> OpenLink {
    Arc::new(|url: &str, cx: &mut App| {
        if hikari_updates::is_web_link(url) {
            cx.open_url(url);
        }
    })
}

pub(crate) struct UpdateAvailableDialog {
    focus: FocusHandle,
    updates: Entity<UpdatesUi>,
    copied: bool,
    _observe: Subscription,
}

impl UpdateAvailableDialog {
    pub(crate) fn open(quiet: bool, cx: &mut App) {
        let Some(updates) = updates(cx) else {
            return;
        };
        let spec = DialogSpec {
            id: "updateAvailable",
            title: tr(cx, "main-window-a-new-version-is-available"),
            width: 600.0,
            height: 420.0,
            resizable: true,
            activate: !quiet,
        };
        open_dialog(spec, cx, move |window, cx| {
            let focus = cx.focus_handle();
            if !quiet {
                window.focus(&focus, cx);
            }
            let observe = cx.observe(&updates, |_, _, cx| cx.notify());
            Self {
                focus,
                updates,
                copied: false,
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

        let mut body: Vec<gpui::AnyElement> = Vec::new();
        let mut header = div().flex().items_center().gap(px(14.0)).w_full();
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
                        .text_size(px(BODY_TEXT_PX * 18.0 / 13.0))
                        .font_weight(FontWeight::SEMIBOLD)
                        .truncate()
                        .child(SharedString::from(release.name.clone())),
                )
                .child(div().text_color(p.muted).child(you_have)),
        );
        body.push(header.into_any_element());
        body.push(
            field_box(cx)
                .id("updateNotes")
                .flex_1()
                .min_h(px(96.0))
                .mt(px(2.0))
                .p(px(6.0))
                .overflow_y_scroll()
                .child(release_notes(
                    "updateNotes",
                    &release.notes,
                    open_link(),
                    cx,
                ))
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
                        div()
                            .flex()
                            .gap(px(8.0))
                            .mt(px(4.0))
                            .child(
                                field_box(cx)
                                    .flex_1()
                                    .px(px(6.0))
                                    .py(px(3.0))
                                    .font_family("monospace")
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
                div()
                    .flex()
                    .items_center()
                    .gap(px(12.0))
                    .child(progress_bar(progress, cx))
                    .child(div().text_color(p.muted).child(tr_args(
                        cx,
                        "main-window-downloading",
                        &[("arg1", format!("{}", (progress * 100.0).round() as i64))],
                    )))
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
                primary_button("updateOffer", label, true, cx, move |_, _, cx| {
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
        } else {
            buttons.push(
                primary_button(
                    "updateClose",
                    tr(cx, "main-window-close"),
                    true,
                    cx,
                    |_, w, _| w.remove_window(),
                )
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
        let url = release.url;
        let entity_updates = self.updates.clone();
        dialog_chrome(
            DialogChrome {
                body,
                leading: vec![skip.into_any_element()],
                buttons,
                flush: false,
            },
            &self.focus,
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
    let mut row = div().flex().gap(px(8.0)).w_full();
    if let Some(glyph) = icon(
        "notice-warning",
        16.0,
        p.raw_warning,
        p.raw_warning,
        window,
        cx,
    ) {
        row = row.child(glyph);
    }
    row.child(div().flex_1().child(text)).into_any_element()
}

fn progress_bar(progress: f64, cx: &App) -> impl IntoElement {
    let p = palette(cx);
    div()
        .flex_1()
        .h(px(6.0))
        .rounded(px(3.0))
        .bg(p.control)
        .child(
            div()
                .h_full()
                .rounded(px(3.0))
                .bg(p.accent)
                .w(gpui::relative(progress.clamp(0.0, 1.0) as f32)),
        )
}

pub(crate) struct WhatsNewDialog {
    focus: FocusHandle,
    updates: Entity<UpdatesUi>,
    _observe: Subscription,
}

impl WhatsNewDialog {
    pub(crate) fn open(cx: &mut App) {
        let Some(updates) = updates(cx) else {
            return;
        };
        updates.read(cx).fetch_whats_new();
        let spec = DialogSpec {
            id: "whatsNew",
            title: tr(cx, "main-window-what-s-new-9a41af47"),
            width: 620.0,
            height: 530.0,
            resizable: true,
            activate: true,
        };
        open_dialog(spec, cx, move |window, cx| {
            let focus = cx.focus_handle();
            window.focus(&focus, cx);
            let observe = cx.observe(&updates, |_, _, cx| cx.notify());
            Self {
                focus,
                updates,
                _observe: observe,
            }
        });
    }
}

fn short_date(iso: &str) -> String {
    let mut parts = iso.split('-');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(y), Some(m), Some(d)) => format!(
            "{}/{}/{}",
            m.trim_start_matches('0'),
            d.trim_start_matches('0'),
            y.get(2..).unwrap_or(y)
        ),
        _ => String::new(),
    }
}

impl Render for WhatsNewDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = palette(cx);
        let snapshot = self.updates.read(cx).whats_new.clone();
        let mut body: Vec<gpui::AnyElement> = Vec::new();
        if !snapshot.releases.is_empty() && !snapshot.since.is_empty() {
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
            frame.child(notes_list(&snapshot, cx))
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
        let close = primary_button(
            "whatsNewClose",
            tr(cx, "main-window-close"),
            true,
            cx,
            |_, w, _| w.remove_window(),
        );
        dialog_chrome(
            DialogChrome {
                body,
                leading: vec![all.into_any_element()],
                buttons: vec![close.into_any_element()],
                flush: false,
            },
            &self.focus,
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
            .font_weight(FontWeight::SEMIBOLD)
            .text_center()
            .child(title),
    );
    if snapshot.state == WhatsNewState::Fetching {
        column = column.child(div().w(px(200.0)).child(progress_bar(0.35, cx)));
    }
    if let Some(text) = text {
        column = column.child(div().text_color(p.muted).text_center().child(text));
    }
    column.into_any_element()
}

fn notes_list(snapshot: &WhatsNewSnapshot, cx: &App) -> gpui::AnyElement {
    let p = palette(cx);
    let small = px(BODY_TEXT_PX * 11.0 / 13.0);
    let mut list = div()
        .id("whatsNewDialogNotes")
        .size_full()
        .overflow_y_scroll()
        .flex()
        .flex_col();
    for (index, release) in snapshot.releases.iter().enumerate() {
        let mut header = div().flex().items_start().gap(px(8.0)).mt(px(12.0)).child(
            div()
                .flex_1()
                .font_weight(FontWeight::SEMIBOLD)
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
                    .text_color(p.muted)
                    .child(SharedString::from(short_date(&release.date))),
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
            open_link(),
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
    list.child(div().h(px(12.0))).into_any_element()
}
