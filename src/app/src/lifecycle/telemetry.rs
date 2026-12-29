use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::Duration;

use gpui::{App, AsyncApp, Entity, Global, Subscription, Window};
use hikari_automation_ui::{AutomationRuntime, AutomationRuntimeEvent, ScriptFailure};
use hikari_crash_report::{ReportEvents, TelemetrySink};
use hikari_dock::{DockWorkspace, DockWorkspaceEvent};
use hikari_settings::{
    Defaults, MANIFEST_NAME, SettingDefinition, SettingValue, Settings, SettingsStorage,
    UserFolder, WindowId,
};
use hikari_shell::{
    CommandVia, SettingsChanged, SettingsHandle, active_shell_window, on_command_use,
};
use hikari_telemetry::{
    Analytics, AnalyticsConfig, BatchRequest, BatchResponse, BatchTransport, FIRST_FLUSH_MS,
    FLUSH_INTERVAL_MS, StartFacts, do_not_track,
};
use hikari_video::sources::is_dummy_video;
use serde_json::{Map, Value};

const USAGE_DATA: &str = "privacy.usageData";
const SAVE_DELAY: Duration = Duration::from_secs(5);
const SEND_TIMEOUT: Duration = Duration::from_secs(30);
const QUIT_TIMEOUT: Duration = Duration::from_secs(2);

pub(crate) type AppSettings = Rc<RefCell<Settings<EntitySettings>>>;
pub(crate) type AppAnalytics = Analytics<EntitySettings, HttpBatchTransport>;

#[derive(Default)]
struct Mirror {
    values: HashMap<&'static str, SettingValue>,
    pending: Vec<(&'static str, Option<SettingValue>)>,
}

// MUST KILL: writes reach the settings file only through `with_analytics` or `sync_settings`.
#[derive(Clone, Default)]
pub(crate) struct EntitySettings(Rc<RefCell<Mirror>>);

impl EntitySettings {
    fn refresh(&self, cx: &App) {
        let Some(handle) = cx.try_global::<SettingsHandle>() else {
            return;
        };
        let entity = handle.0.read(cx);
        let mut mirror = self.0.borrow_mut();
        let mut values: HashMap<&'static str, SettingValue> = entity
            .modified_setting_ids(WindowId(0))
            .into_iter()
            .map(|id| (id, entity.value(id, WindowId(0))))
            .collect();
        for (id, value) in &mirror.pending {
            match value {
                Some(value) => values.insert(*id, value.clone()),
                None => values.remove(*id),
            };
        }
        mirror.values = values;
    }

    fn take_pending(&self) -> Vec<(&'static str, Option<SettingValue>)> {
        std::mem::take(&mut self.0.borrow_mut().pending)
    }
}

impl SettingsStorage for EntitySettings {
    fn read(&self, setting: &SettingDefinition) -> Option<SettingValue> {
        self.0.borrow().values.get(setting.id).cloned()
    }

    fn write(&mut self, setting: &SettingDefinition, value: SettingValue) {
        let mut mirror = self.0.borrow_mut();
        mirror.values.insert(setting.id, value.clone());
        mirror.pending.push((setting.id, Some(value)));
    }

    fn remove(&mut self, setting: &SettingDefinition) {
        let mut mirror = self.0.borrow_mut();
        mirror.values.remove(setting.id);
        mirror.pending.push((setting.id, None));
    }
}

pub(crate) struct HttpBatchTransport {
    agent: ureq::Agent,
}

impl BatchTransport for HttpBatchTransport {
    fn post(&mut self, request: BatchRequest) -> BatchResponse {
        let agent = self.agent.clone();
        let (answer, answered) = mpsc::channel();
        std::thread::spawn(move || answer.send(post(&agent, request)));
        answered
            .recv_timeout(QUIT_TIMEOUT)
            .unwrap_or(BatchResponse::TransportError)
    }
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::new_with_config(hikari_net_sys::client_config(|config| {
        config.timeout_global(Some(timeout))
    }))
}

fn post(agent: &ureq::Agent, request: BatchRequest) -> BatchResponse {
    ureq::http::Request::post(request.endpoint.as_str())
        .header("Content-Type", "application/json")
        .header("User-Agent", &request.user_agent)
        .body(request.body)
        .ok()
        .and_then(|request| hikari_net_sys::send(agent, request).ok())
        .map_or(BatchResponse::TransportError, |response| {
            BatchResponse::Status(response.status().as_u16())
        })
}

type Settled = Arc<(Mutex<Vec<(u64, BatchResponse)>>, Condvar)>;

struct Telemetry {
    storage: EntitySettings,
    settings: AppSettings,
    analytics: Rc<RefCell<AppAnalytics>>,
    agent: ureq::Agent,
    settled: Settled,
    save_due: bool,
    facts: Option<StartFacts>,
    _settings_changed: Option<Subscription>,
}

impl Global for Telemetry {}

pub(super) fn os_version() -> String {
    #[cfg(windows)]
    {
        let version = hikari_os_hooks::windows_version().unwrap_or_default();
        let mut parts = version.split('.');
        let major = parts.next().unwrap_or_default().to_owned();
        let build: u32 = parts.nth(1).and_then(|b| b.parse().ok()).unwrap_or(0);
        if major == "10" && build >= 22_000 {
            "11".to_owned()
        } else {
            major
        }
    }
    #[cfg(not(windows))]
    {
        std::fs::read_to_string("/etc/os-release")
            .ok()
            .and_then(|text| {
                text.lines().find_map(|line| {
                    line.strip_prefix("VERSION_ID=")
                        .map(|v| v.trim().trim_matches('"').to_owned())
                })
            })
            .unwrap_or_default()
    }
}

fn queue_file() -> PathBuf {
    UserFolder::current().cache().join("analytics-queue.json")
}

pub(crate) fn install(version: &str, cx: &mut App) {
    if cx.has_global::<Telemetry>() {
        return;
    }
    let storage = EntitySettings::default();
    storage.refresh(cx);
    let mut settings = Settings::new(storage.clone());
    settings.set_defaults(Defaults::for_build(hikari_updates::is_prerelease_tag(
        version,
    )));
    let settings = Rc::new(RefCell::new(settings));
    let config = AnalyticsConfig {
        key: option_env!("HIKARI_POSTHOG_KEY")
            .unwrap_or_default()
            .to_owned(),
        queue_file: Some(queue_file()),
        version: version.to_owned(),
        os_version: os_version(),
        do_not_track: do_not_track(
            std::env::var_os("DO_NOT_TRACK")
                .unwrap_or_default()
                .as_encoded_bytes(),
        ),
        command_validator: Some(Box::new(|symbol| {
            hikari_hotkeys::hotkey_id_of(symbol).is_some()
        })),
        ai_versions: crate::ai_updates::versions(cx),
        ..AnalyticsConfig::default()
    };
    let first_flush = Duration::from_millis(FIRST_FLUSH_MS);
    let interval = Duration::from_millis(FLUSH_INTERVAL_MS);
    let analytics = Analytics::new(
        Rc::clone(&settings),
        config,
        HttpBatchTransport {
            agent: agent(QUIT_TIMEOUT),
        },
    );
    crate::video_wiring::count_frame_times(analytics.frame_counter(), cx);
    let subscription = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .map(|entity| {
            cx.subscribe(&entity, |_, event: &SettingsChanged, cx| {
                settings_changed(event, cx)
            })
        });
    cx.set_global(Telemetry {
        storage,
        settings,
        analytics: Rc::new(RefCell::new(analytics)),
        agent: agent(SEND_TIMEOUT),
        settled: Arc::new((Mutex::new(Vec::new()), Condvar::new())),
        save_due: false,
        facts: None,
        _settings_changed: subscription,
    });
    on_command_use(cx, |command, via, cx| {
        let via = match via {
            CommandVia::Key => "key",
            CommandVia::Pointer => "pointer",
        };
        with_analytics(cx, |a| a.command_used(command, via));
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(first_flush).await;
        loop {
            cx.update(flush);
            cx.background_executor().timer(interval).await;
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        quit(cx);
        async {}
    })
    .detach();
}

fn settings_changed(event: &SettingsChanged, cx: &mut App) {
    let Some(telemetry) = cx.try_global::<Telemetry>() else {
        return;
    };
    telemetry.storage.refresh(cx);
    if !event.full_reload && !event.changed_ids.contains(&USAGE_DATA) {
        return;
    }
    let analytics = Rc::clone(&telemetry.analytics);
    let switched = analytics.borrow_mut().setting_changed(USAGE_DATA);
    after_use(cx);
    if switched {
        let active = analytics.borrow().active();
        super::crash_window::telemetry_active_changed(active, cx);
    }
}

pub(crate) fn settings(cx: &App) -> Option<AppSettings> {
    cx.try_global::<Telemetry>().map(|t| Rc::clone(&t.settings))
}

pub(crate) fn with_analytics<R>(cx: &mut App, f: impl FnOnce(&mut AppAnalytics) -> R) -> Option<R> {
    let analytics = Rc::clone(&cx.try_global::<Telemetry>()?.analytics);
    let result = f(&mut analytics.borrow_mut());
    after_use(cx);
    Some(result)
}

pub(crate) fn sync_settings(cx: &mut App) {
    let Some(pending) = cx
        .try_global::<Telemetry>()
        .map(|t| t.storage.take_pending())
    else {
        return;
    };
    let Some(entity) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    if pending.is_empty() {
        return;
    }
    entity.update(cx, |settings, cx| {
        for (id, value) in pending {
            match value {
                Some(value) => {
                    let _ = settings.set(id, value, cx);
                }
                None => settings.reset(id, cx),
            }
        }
    });
}

pub(crate) fn dialog_opened(id: &str, cx: &mut App) {
    with_analytics(cx, |a| a.dialog_opened(id));
}

pub(crate) fn follow_dock(dock: &Entity<DockWorkspace>, cx: &mut App) {
    cx.subscribe(dock, |_, event, cx| {
        if let DockWorkspaceEvent::PanelShown { panel_name } = event {
            with_analytics(cx, |a| a.panel_opened(panel_name));
        }
    })
    .detach();
}

pub(crate) fn follow_scripts(runtime: &Entity<AutomationRuntime>, cx: &mut App) {
    cx.subscribe(runtime, |_, event, cx| {
        if let AutomationRuntimeEvent::ScriptFailed { script, failure } = event {
            script_failed(script, *failure, cx);
        }
    })
    .detach();
}

fn script_failed(script: &str, failure: ScriptFailure, cx: &mut App) {
    let kind = match failure {
        ScriptFailure::NotLoaded => "load_failed",
        ScriptFailure::RunFailed => "failed",
        ScriptFailure::HelperLost => "lost",
        ScriptFailure::ForceStopped => "stopped",
    };
    let shipped = hikari_settings_import::program_folder().join(MANIFEST_NAME);
    with_analytics(cx, |a| a.automation_error(kind, script, &shipped));
}

pub(crate) fn video_opened(path: &Path, took: Duration, ready: bool, cx: &mut App) {
    let dummy = is_dummy_video(&path.to_string_lossy());
    media_opened(true, took, ready, if dummy { "dummy" } else { "file" }, cx);
}

pub(crate) fn audio_opened(kind: &'static str, took: Duration, ready: bool, cx: &mut App) {
    media_opened(false, took, ready, kind, cx);
}

fn media_opened(video: bool, took: Duration, ready: bool, kind: &'static str, cx: &mut App) {
    let took = i64::try_from(took.as_millis()).unwrap_or(i64::MAX);
    with_analytics(cx, |a| a.media_opened(video, took, ready, kind));
}

fn layout_name(cx: &App) -> String {
    match crate::panels::current_saved_layout(active_shell_window(cx), cx) {
        Some(_) => "saved".to_owned(),
        None => crate::panels::base_preset(cx).to_ascii_lowercase(),
    }
}

pub(crate) fn app_started(window: &Window, startup: Duration, cx: &mut App) {
    let facts = StartFacts {
        package: super::crash_window::usage_package().to_owned(),
        screens: i32::try_from(cx.displays().len()).unwrap_or(1).max(1),
        scale: f64::from(window.scale_factor()),
        startup_ms: i64::try_from(startup.as_millis()).unwrap_or(i64::MAX),
        layout: layout_name(cx),
    };
    with_analytics(cx, |a| a.app_started(&facts));
    if cx.has_global::<Telemetry>() {
        cx.global_mut::<Telemetry>().facts = Some(facts);
    }
}

pub(crate) fn start_facts(cx: &App) -> StartFacts {
    cx.try_global::<Telemetry>()
        .and_then(|t| t.facts.clone())
        .unwrap_or_else(|| StartFacts {
            package: super::crash_window::usage_package().to_owned(),
            layout: layout_name(cx),
            ..StartFacts::default()
        })
}

fn after_use(cx: &mut App) {
    sync_settings(cx);
    if !cx.has_global::<Telemetry>() {
        return;
    }
    let telemetry = cx.global_mut::<Telemetry>();
    let changed = telemetry.analytics.borrow_mut().take_queue_changed();
    if !changed || telemetry.save_due {
        return;
    }
    telemetry.save_due = true;
    cx.spawn(async move |cx: &mut AsyncApp| {
        cx.background_executor().timer(SAVE_DELAY).await;
        cx.update(|cx| {
            if cx.has_global::<Telemetry>() {
                let telemetry = cx.global_mut::<Telemetry>();
                telemetry.save_due = false;
                telemetry.analytics.borrow().save_queue_now();
            }
        });
    })
    .detach();
}

fn flush(cx: &mut App) {
    let Some(telemetry) = cx.try_global::<Telemetry>() else {
        return;
    };
    let Some(batch) = telemetry.analytics.borrow_mut().begin_flush() else {
        return;
    };
    let agent = telemetry.agent.clone();
    let settled = Arc::clone(&telemetry.settled);
    let posting = cx.background_executor().spawn(async move {
        let response = post(&agent, batch.request);
        let (results, ready) = &*settled;
        results
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push((batch.ticket, response));
        ready.notify_all();
    });
    cx.spawn(async move |cx: &mut AsyncApp| {
        posting.await;
        cx.update(settle);
    })
    .detach();
}

fn settle(cx: &mut App) {
    let Some(telemetry) = cx.try_global::<Telemetry>() else {
        return;
    };
    let results = std::mem::take(
        &mut *telemetry
            .settled
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner()),
    );
    if results.is_empty() {
        return;
    }
    with_analytics(cx, |a| {
        for (ticket, response) in results {
            a.finish_flush(ticket, response);
        }
    });
}

fn quit(cx: &mut App) {
    let Some(telemetry) = cx.try_global::<Telemetry>() else {
        return;
    };
    let analytics = Rc::clone(&telemetry.analytics);
    let was_flushing = analytics.borrow().flushing();
    if was_flushing {
        let (results, ready) = &*telemetry.settled;
        let guard = results.lock().unwrap_or_else(|e| e.into_inner());
        let _ = ready.wait_timeout_while(guard, QUIT_TIMEOUT, |r| r.is_empty());
        settle(cx);
    }
    let attempt_flush = !analytics.borrow().flushing() && !was_flushing;
    analytics.borrow_mut().quit(attempt_flush);
    sync_settings(cx);
}

pub(crate) struct ReportSink {
    analytics: Option<Rc<RefCell<AppAnalytics>>>,
    begun: Option<BatchRequest>,
}

pub(crate) fn report_sink(cx: &App) -> ReportSink {
    ReportSink {
        analytics: cx
            .try_global::<Telemetry>()
            .map(|t| Rc::clone(&t.analytics)),
        begun: None,
    }
}

impl TelemetrySink for ReportSink {
    fn active(&self) -> bool {
        self.analytics.as_ref().is_some_and(|a| a.borrow().active())
    }

    fn can_send_reports(&self) -> bool {
        self.analytics
            .as_ref()
            .is_some_and(|a| a.borrow().can_send_reports())
    }

    fn ai_versions(&self) -> Map<String, Value> {
        self.analytics
            .as_ref()
            .map(|a| a.borrow().ai_versions())
            .unwrap_or_default()
    }

    fn capture(&mut self, event: &str, properties: Map<String, Value>) -> bool {
        self.analytics
            .as_ref()
            .is_some_and(|a| a.borrow_mut().capture(event, properties))
    }

    fn begin_send_report(&mut self, events: ReportEvents) -> bool {
        let request = self
            .analytics
            .as_ref()
            .and_then(|a| a.borrow_mut().begin_report(&events));
        let begun = request.is_some();
        self.begun = request;
        begun
    }
}

pub(crate) fn finish_report_sink(
    sink: ReportSink,
    cx: &mut App,
    sent: impl FnOnce(bool, &mut App) + 'static,
) {
    after_use(cx);
    let (Some(request), Some(analytics)) = (sink.begun, sink.analytics) else {
        return;
    };
    let Some(agent) = cx.try_global::<Telemetry>().map(|t| t.agent.clone()) else {
        return;
    };
    let posting = cx
        .background_executor()
        .spawn(async move { post(&agent, request) });
    cx.spawn(async move |cx: &mut AsyncApp| {
        let response = posting.await;
        cx.update(|cx| {
            let ok = analytics.borrow_mut().finish_report(response);
            sent(ok, cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_telemetry::panel_id;
    use serde_json::json;

    use super::*;

    #[gpui::test]
    fn errors_and_times_wait_for_consent_and_name_no_file(cx: &mut TestAppContext) {
        let settings = Rc::new(RefCell::new(Settings::new(EntitySettings::default())));
        let analytics = Rc::new(RefCell::new(Analytics::new(
            Rc::clone(&settings),
            AnalyticsConfig {
                key: "key".to_owned(),
                ..AnalyticsConfig::default()
            },
            HttpBatchTransport {
                agent: agent(QUIT_TIMEOUT),
            },
        )));
        cx.update(|cx| {
            cx.set_global(Telemetry {
                storage: EntitySettings::default(),
                settings: Rc::clone(&settings),
                analytics: Rc::clone(&analytics),
                agent: agent(SEND_TIMEOUT),
                settled: Arc::default(),
                save_due: false,
                facts: None,
                _settings_changed: None,
            });
        });
        let consent = |given: bool| {
            let set = settings
                .borrow_mut()
                .set(USAGE_DATA, SettingValue::Bool(given));
            assert!(set.is_ok());
            analytics.borrow_mut().setting_changed(USAGE_DATA);
        };
        let use_the_app = || {
            cx.update(|cx| {
                analytics.borrow().frame_counter().frame_rendered(10.0);
                script_failed("/home/me/secret.lua", ScriptFailure::RunFailed, cx);
                let second = Duration::from_secs(1);
                video_opened(Path::new("/home/me/secret.mkv"), second, true, cx);
                audio_opened("from_video", second, false, cx);
            });
        };

        consent(false);
        use_the_app();
        assert!(analytics.borrow().queued().is_empty());

        consent(true);
        use_the_app();
        analytics.borrow_mut().quit(false);
        let queued = analytics.borrow().queued();
        let events: Vec<_> = queued.iter().map(|sent| &sent["event"]).collect();
        assert_eq!(
            events,
            [
                "automation_error",
                "video_opened",
                "audio_opened",
                "app_closed"
            ]
        );
        let own = |index: usize, keys: &[&str]| -> Vec<Value> {
            let sent = &queued[index]["properties"];
            keys.iter().map(|key| sent[key].clone()).collect()
        };
        assert_eq!(own(0, &["kind", "script"]), ["failed", "user script"]);
        assert_eq!(own(1, &["kind", "outcome"]), ["file", "ready"]);
        assert_eq!(own(2, &["kind", "outcome"]), ["from_video", "failed"]);
        assert_eq!(own(3, &["render_frames_8_16ms"]), [json!(1)]);
        assert!(!json!(queued).to_string().contains("secret"));
    }

    #[test]
    fn every_reported_panel_is_known_by_its_dock_name() {
        for (dock_name, reported) in [
            (hikari_panel_video::PANEL_VIDEO, "video"),
            (hikari_audio_panel::AUDIO_PANEL_ID, "audio"),
            (hikari_editor::EDITOR_PANEL_NAME, "editor"),
            (hikari_panel_grid::PANEL_GRID, "grid"),
            (hikari_panel_reference::PANEL_REFERENCE, "reference"),
            (hikari_tools_ui::SHIFT_TIMES_PANEL_NAME, "timing"),
            (hikari_tools_ui::FIND_PANEL_NAME, "search"),
            (hikari_tools_ui::STYLE_MANAGER_PANEL_NAME, "styles"),
            (hikari_automation_ui::PANEL_AUTOMATION, "automation"),
            (hikari_automation_ui::PANEL_TEMPLATE_EDITOR, "template"),
            (hikari_tools_ui::ORIGINAL_PANEL_NAME, "original"),
            (hikari_panel_workspace::PANEL_LOG, "log"),
            (hikari_spelling_ui::SPELLCHECKER_PANEL_NAME, "spellchecker"),
        ] {
            assert_eq!(panel_id(dock_name), Some(reported), "{dock_name}");
        }
    }
}
