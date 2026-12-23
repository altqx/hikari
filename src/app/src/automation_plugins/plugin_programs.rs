mod plugin_api;
mod plugin_mcp;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::thread;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{App, AppContext as _, Global};
use hikari_ai::sandbox::low_rights_helper_beside;
use hikari_automation::{
    DiagnosticSeverity, HeldLanguageProblem, LanguageField, LanguageProblem, LanguageProblemsSink,
    LanguageProblemsStore, LanguageServerConfig, LanguageServers, LanguageServersWiring,
    OpenDocument, RegisteredLanguageServer, ServerScope, TagHandling, utf16_range_to_byte_range,
};
use hikari_document::LineId;
use hikari_i18n::FluentArgs;
use hikari_os_hooks::OsSandbox;
use hikari_panel_workspace::app_log;
use hikari_plugin_protocol::manifest::{
    LanguageServerScope, LanguageServerTags, Manifest, setting_values,
};
use hikari_plugin_protocol::project_plugins::{ProjectPlugins, project_settings};
use hikari_plugin_protocol::wire::ServiceCall;
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::net::UreqTransport;
use hikari_plugin_runtime::program_downloads::PluginProgramDownloads;
use hikari_plugin_runtime::programs::{
    PluginProgramContext, PluginPrograms, ProgramError, ProgramEvent,
};
use hikari_plugin_runtime::secrets::PluginSecrets;
use hikari_plugin_runtime::supervisor::HostError;
use hikari_plugins_ui::manager::PluginManagerController;
use hikari_plugins_ui::{
    PluginApiFallback, PluginFilesGuard, PluginRuntimeGlobal, answer_service, emit_plugin_event,
    fire_plugin_timers, plugin_secrets, report_failed_start, report_program_refusal,
    report_sandbox_refusal,
};
use hikari_seams::{ProblemFix as MarkerFix, ProblemMarker, SandboxLauncher as _, StartedProcess};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nHandle, LogSeverity, ProblemsHandle, SettingsHandle, ToastHandle, ToastLevel,
    WorkspaceHandle, active_settings_window, log_line, window_project,
};
use hikari_tools::problems::{Problem, ProblemEdit, ProblemField, ProblemFix, ProblemSeverity};
use hikari_tools_ui::{ExternalProblems, ExternalProblemsHandle, ExternalSet, ExternalSetKey};
use serde_json::{Map, Value, json};

use crate::api_host::app_places;

use super::project_plugin_settings::{ProjectPluginSettingsRevision, load_project_plugins};
pub(crate) use plugin_mcp::PluginMcpUser;

const TICK: Duration = Duration::from_millis(250);
const PLUGIN_API_VERSION: i64 = 1;

enum ProgramNews {
    Line(String, String),
    Event(ProgramEvent),
}

#[derive(Clone)]
struct PluginEntry {
    name: String,
    manifest: Manifest,
    package_dir: PathBuf,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    settings: Map<String, Value>,
    folders: Vec<(String, PathBuf, bool)>,
}

impl PluginEntry {
    fn runs_like(&self, other: &Self) -> bool {
        self.package_dir == other.package_dir
            && self.manifest.version == other.manifest.version
            && self.settings == other.settings
    }
}

#[derive(Default)]
struct Shared {
    plugins: Mutex<BTreeMap<String, PluginEntry>>,
    open: Mutex<Vec<OpenDocument>>,
    editing: Mutex<Option<(u64, LineId)>>,
    problems: LanguageProblemsStore,
    problems_dirty: AtomicBool,
    downloads_done: Mutex<Vec<(String, Option<String>)>>,
    replaced: Mutex<BTreeSet<String>>,
    network_allowed: AtomicBool,
    sandbox_refusals: Mutex<Vec<(String, String)>>,
    revision: AtomicU64,
    snapshots: Mutex<plugin_api::Snapshots>,
    api: Mutex<plugin_api::ApiState>,
}

impl Shared {
    fn problems_changed(&self) {
        self.problems_dirty.store(true, Ordering::SeqCst);
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

struct ProblemsSink(Arc<Shared>);

impl LanguageProblemsSink for ProblemsSink {
    fn set(
        &self,
        group: &str,
        source: &str,
        name: &str,
        document: u64,
        field: &str,
        problems: Vec<LanguageProblem>,
    ) {
        self.0
            .problems
            .set(group, source, name, document, field, problems);
        self.0.problems_dirty.store(true, Ordering::SeqCst);
    }

    fn clear(&self, source: &str, document: Option<u64>, field: Option<&str>) {
        self.0.problems.clear(source, document, field);
        self.0.problems_dirty.store(true, Ordering::SeqCst);
    }
}

/// Runs the programs plugins declare and the language servers built on them.
#[derive(Clone)]
pub struct PluginProgramsGlobal {
    pub programs: Arc<PluginPrograms>,
    servers: Arc<LanguageServers>,
    shared: Arc<Shared>,
    downloads: Arc<Mutex<PluginProgramDownloads>>,
}

impl Global for PluginProgramsGlobal {}

#[derive(Clone, PartialEq, Eq)]
struct ProjectCacheKey {
    window: WindowId,
    root: Option<PathBuf>,
    trusted: bool,
    revision: u64,
}

#[derive(Default)]
struct Tracked {
    key: Vec<(String, String, PathBuf, Map<String, Value>)>,
    plugins: Vec<(String, PluginEntry)>,
    project_cache: Option<(ProjectCacheKey, Option<ProjectPlugins>)>,
    docs: Vec<(u64, u64)>,
    editing: Option<(u64, LineId)>,
    active: Option<(u64, u64)>,
    painted: BTreeSet<String>,
    listed: BTreeMap<ExternalSetKey, Vec<Problem>>,
    fetching: BTreeSet<String>,
    started: BTreeSet<String>,
    mcp: plugin_mcp::PluginMcpServers,
}

pub fn install(user_folder: Option<PathBuf>, cx: &mut App) {
    let Some(user_folder) = user_folder else {
        return;
    };
    log_missing_sandbox(cx);
    let programs_root = user_folder.join("plugin-programs");
    let transport = Arc::new(UreqTransport::new());
    let resolver = PluginProgramDownloads::new(programs_root.clone(), transport.clone());
    let downloads = Arc::new(Mutex::new(PluginProgramDownloads::new(
        programs_root,
        transport,
    )));
    let shared = Arc::new(Shared::default());
    let secret_mask = plugin_secrets(cx).map(|secrets| lock(&secrets).mask());
    let secret_mask = secret_mask.unwrap_or_default();
    let log_mask = secret_mask.clone();
    app_log(cx)
        .lock()
        .set_mask(Arc::new(move |text| log_mask.masked(text)));

    let lookup_shared = shared.clone();
    let network_shared = shared.clone();
    let refused_shared = shared.clone();
    let (news, mut heard) = unbounded::<ProgramNews>();
    let program_lines = news.clone();
    let programs = PluginPrograms::new(
        move |id| {
            let plugins = lock(&lookup_shared.plugins);
            let entry = plugins.get(id)?;
            Some(PluginProgramContext {
                manifest: entry.manifest.clone(),
                package_dir: entry.package_dir.clone(),
                data_dir: entry.data_dir.clone(),
                cache_dir: entry.cache_dir.clone(),
                settings: entry.settings.clone(),
            })
        },
        move |id, run| resolver.file(id, run),
        ProgramConfinement {
            launcher: Arc::new(OsSandbox),
            network_allowed: Arc::new(move || {
                network_shared.network_allowed.load(Ordering::SeqCst)
            }),
            low_rights_helper: env::current_exe()
                .ok()
                .and_then(|own| low_rights_helper_beside(&own)),
            refused: Arc::new(move |plugin, why| {
                lock(&refused_shared.sandbox_refusals).push((plugin.to_owned(), why.to_owned()));
            }),
        },
        move |plugin, line| {
            let _ = program_lines.unbounded_send(ProgramNews::Line(plugin.into(), line.into()));
        },
        move |event| {
            let _ = news.unbounded_send(ProgramNews::Event(event));
        },
    );
    let programs = Arc::new(programs.with_secret_mask(secret_mask));
    plugin_mcp::start_through(&programs, &shared, cx);

    let servers_shared = shared.clone();
    let start_programs = programs.clone();
    let log_programs = programs.clone();
    let settings_shared = shared.clone();
    let open_shared = shared.clone();
    let editing_shared = shared.clone();
    let wiring = LanguageServersWiring {
        servers: Some(Arc::new(move || registered_servers(&servers_shared))),
        start: Some(Arc::new(move |plugin, server| {
            start_server(&start_programs, &settings_shared, plugin, server)
        })),
        settings: Some(Arc::new({
            let shared = shared.clone();
            move |plugin| {
                lock(&shared.plugins)
                    .get(plugin)
                    .map(|p| Value::Object(p.settings.clone()))
                    .unwrap_or_else(|| Value::Object(Map::new()))
            }
        })),
        log: Some(Arc::new(move |plugin, line| {
            log_programs.log_line(plugin, line)
        })),
        open: Some(Arc::new(move || lock(&open_shared.open).clone())),
        editing: Some(Arc::new(move || *lock(&editing_shared.editing))),
        problems: Some(Arc::new(ProblemsSink(shared.clone()))),
        on_states_changed: None,
    };
    let global = PluginProgramsGlobal {
        programs,
        servers: Arc::new(LanguageServers::new(wiring)),
        shared,
        downloads,
    };
    cx.set_global(global.clone());
    let guarded = global.clone();
    cx.set_global(PluginFilesGuard(Rc::new(move |plugin, _| {
        let_go(&guarded, plugin)
    })));
    let names = global.shared.clone();
    cx.spawn(async move |cx| {
        while let Some(news) = heard.next().await {
            cx.update(|cx| tell_program_news(&names, news, cx));
        }
    })
    .detach();
    let api_shared = global.shared.clone();
    let api_programs = global.programs.clone();
    cx.default_global::<PluginApiFallback>().set(Rc::new(
        move |cx: &mut App, plugin: &str, call: ServiceCall| {
            let places = || app_places(cx);
            plugin_api::serve(&api_shared, &api_programs, plugin, call, &places)
        },
    ));
    if !cx.has_global::<ExternalProblemsHandle>() {
        let external = cx.new(|_| ExternalProblems::default());
        cx.set_global(ExternalProblemsHandle(external));
    }
    cx.on_app_quit(|cx| {
        if let Some(global) = cx.try_global::<PluginProgramsGlobal>() {
            global.programs.end_all();
        }
        async {}
    })
    .detach();

    cx.spawn(async move |cx| {
        let mut tracked = Tracked::default();
        cx.background_executor().timer(TICK).await;
        cx.update(|cx| {
            if let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() {
                rt.mark_first_frame_ready();
            }
        });
        loop {
            cx.background_executor().timer(TICK).await;
            cx.update(|cx| tick(&global, &mut tracked, cx));
        }
    })
    .detach();
}

fn log_missing_sandbox(cx: &mut App) {
    let coverage = OsSandbox.system_coverage(false);
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) else {
        return;
    };
    if coverage.complete() {
        return;
    }
    let mut missing = FluentArgs::new();
    missing.set("arg1", coverage.missing);
    let i18n = i18n.read(cx).runtime();
    let lines = [
        ("plugins-plugins", "plugins-plugins-run-without-a-complete"),
        (
            "node-effects-node-effects",
            "node-effects-lua-nodes-run-without-a-complete",
        ),
    ]
    .map(|(title, text)| (i18n.get(title).into_owned(), i18n.format(text, &missing)));
    for (title, text) in lines {
        log_line(cx, LogSeverity::Warning, title, text);
    }
}

fn registered_servers(shared: &Shared) -> Vec<RegisteredLanguageServer> {
    let revision = shared.revision.load(Ordering::SeqCst);
    let plugins = lock(&shared.plugins);
    let mut out = Vec::new();
    for (id, entry) in plugins.iter() {
        for server in &entry.manifest.language_servers {
            out.push(RegisteredLanguageServer {
                owner: id.clone(),
                owner_title: entry.name.clone(),
                config: LanguageServerConfig {
                    id: server.id.clone(),
                    title: server.title.clone(),
                    scope: match server.scope {
                        LanguageServerScope::Line => ServerScope::Line,
                        LanguageServerScope::Document => ServerScope::Document,
                    },
                    tags: match server.tags {
                        LanguageServerTags::Keep => TagHandling::Keep,
                        LanguageServerTags::Blank => TagHandling::Blank,
                    },
                    fields: server.fields.clone(),
                    language_id: server.language_id.clone(),
                    initialization_options: server.initialization_options.clone(),
                },
                revision,
            });
        }
    }
    out
}

fn tell_program_news(shared: &Shared, news: ProgramNews, cx: &mut App) {
    match news {
        ProgramNews::Line(plugin, line) => {
            let name = lock(&shared.plugins)
                .get(&plugin)
                .map_or(plugin, |entry| entry.name.clone());
            log_line(cx, LogSeverity::Info, name, line);
        }
        ProgramNews::Event(ProgramEvent::Output {
            plugin_id,
            process,
            stream,
            data,
            encoding,
        }) => emit_plugin_event(
            "program.output",
            &json!({
                "process": process,
                "stream": stream,
                "data": data,
                "encoding": encoding.as_str(),
            }),
            Some(&plugin_id),
            cx,
        ),
        ProgramNews::Event(ProgramEvent::Exited {
            plugin_id,
            process,
            exit_code,
            stopped,
        }) => emit_plugin_event(
            "program.exited",
            &json!({ "process": process, "exitCode": exit_code, "stopped": stopped }),
            Some(&plugin_id),
            cx,
        ),
    }
}

fn start_server(
    programs: &PluginPrograms,
    shared: &Shared,
    plugin: &str,
    server: &str,
) -> Result<StartedProcess, String> {
    let program = lock(&shared.plugins).get(plugin).and_then(|p| {
        p.manifest
            .language_servers
            .iter()
            .find(|s| s.id == server)
            .map(|s| s.program.clone())
    });
    launch_program(programs, plugin, program)
}

fn launch_program(
    programs: &PluginPrograms,
    plugin: &str,
    program: Option<String>,
) -> Result<StartedProcess, String> {
    let program = program.ok_or_else(|| "The plugin isn’t on.".to_owned())?;
    programs
        .launch(plugin, &program)
        .map_err(|err| program_error_text(&err))
}

fn program_error_text(err: &ProgramError) -> String {
    match err {
        ProgramError::NotGranted(m)
        | ProgramError::NotFound(m)
        | ProgramError::InvalidParams(m) => m.clone(),
        ProgramError::Unavailable { message, .. } | ProgramError::Refused { message, .. } => {
            message.clone()
        }
    }
}

fn tick(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let network = cx
        .try_global::<SettingsHandle>()
        .is_some_and(|s| s.0.read(cx).boolean(ids::PLUGINS_NETWORK, WindowId(0)));
    global
        .shared
        .network_allowed
        .store(network, Ordering::SeqCst);
    let refusals = std::mem::take(&mut *lock(&global.shared.sandbox_refusals));
    for (plugin, why) in refusals {
        report_program_refusal(&plugin, &why, cx);
    }
    let resettled = sync_plugins(global, tracked, cx);
    finish_downloads(global, tracked, cx);
    let docs_before = tracked.docs.clone();
    let active_before = tracked.active.map(|(doc, _)| doc);
    let docs_changed = sync_documents(global, tracked, cx);
    if docs_changed {
        global.servers.sync();
    }
    start_plugins(global, tracked, cx);
    if docs_changed {
        tell_documents_changed(&docs_before, active_before, tracked, cx);
    }
    for plugin in resettled {
        emit_plugin_event(
            "plugin_settings.changed",
            &json!({}),
            Some(plugin.as_str()),
            cx,
        );
    }
    fire_plugin_timers(cx);
    if global.shared.problems_dirty.swap(false, Ordering::SeqCst) || docs_changed {
        paint_problems(global, tracked, cx);
        list_problems(global, tracked, cx);
    }
}

fn start_plugins(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return;
    };
    let ready: Vec<String> = {
        let Ok(downloads) = global.downloads.try_lock() else {
            return;
        };
        tracked
            .plugins
            .iter()
            .filter(|(id, entry)| {
                !tracked.started.contains(id)
                    && !tracked.fetching.contains(id)
                    && downloads.missing(id, &entry.manifest).is_empty()
            })
            .map(|(id, _)| id.clone())
            .collect()
    };
    let supervisor = rt.with_state(|st| st.supervisor.clone());
    for id in ready {
        let started = supervisor.try_with(|sup| {
            sup.ensure_started(&id, &mut |plugin, call| answer_service(cx, plugin, call))
        });
        match started {
            Err(HostError::SandboxUnavailable(why)) => report_sandbox_refusal(&id, &why, cx),
            Err(HostError::SpawnFailed(why)) => report_failed_start(&id, &why, cx),
            _ => {}
        }
        tracked.started.insert(id);
    }
}

fn tell_documents_changed(
    before: &[(u64, u64)],
    active_before: Option<u64>,
    tracked: &Tracked,
    cx: &mut App,
) {
    let previous: BTreeMap<u64, u64> = before.iter().copied().collect();
    let active = tracked.active.map(|(doc, _)| doc);
    let same_set = before.len() == tracked.docs.len()
        && tracked.docs.iter().all(|(id, _)| previous.contains_key(id));
    if !same_set || active != active_before {
        emit_plugin_event(
            "documents.changed",
            &json!({ "documents": active.into_iter().collect::<Vec<_>>(), "editingTarget": active }),
            None,
            cx,
        );
    }
    for &(doc, revision) in &tracked.docs {
        if previous.get(&doc).is_some_and(|&was| was != revision) {
            emit_plugin_event(
                "document.changed",
                &json!({ "document": doc, "revision": revision, "step": "" }),
                None,
                cx,
            );
        }
    }
}

fn active_project_plugins<'a>(tracked: &'a mut Tracked, cx: &App) -> Option<&'a ProjectPlugins> {
    let window = active_settings_window(cx);
    let open = window_project(window, cx);
    let key = ProjectCacheKey {
        window,
        root: open.as_ref().map(|p| p.root.clone()),
        trusted: open.as_ref().is_some_and(|p| p.trusted),
        revision: ProjectPluginSettingsRevision::current(cx),
    };
    let stale = tracked
        .project_cache
        .as_ref()
        .is_none_or(|(cached, _)| *cached != key);
    if stale {
        let loaded = open
            .filter(|p| p.trusted)
            .map(|p| load_project_plugins(&p.root));
        tracked.project_cache = Some((key, loaded));
    }
    tracked
        .project_cache
        .as_ref()
        .and_then(|(_, plugins)| plugins.as_ref())
}

fn effective_settings(
    manifest: &Manifest,
    stored: &Map<String, Value>,
    project: Option<&ProjectPlugins>,
    secrets: Option<&Arc<Mutex<PluginSecrets>>>,
) -> Map<String, Value> {
    let merged = project_settings(manifest, &Value::Object(stored.clone()), project);
    let resolved = match setting_values(manifest, &merged) {
        Value::Object(map) => map,
        _ => Map::new(),
    };
    let Some(secrets) = secrets else {
        return resolved;
    };
    let mut secrets = lock(secrets);
    secrets.load(manifest);
    secrets.fill(manifest, resolved)
}

/// Ends the programs and language servers of a plugin whose files are about to change.
fn let_go(global: &PluginProgramsGlobal, plugin: &str) {
    lock(&global.shared.plugins).remove(plugin);
    lock(&global.shared.replaced).insert(plugin.to_owned());
    global.servers.servers_changed();
    global.programs.end(plugin);
    lock(&global.shared.api).forget(plugin);
}

fn sync_plugins(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) -> Vec<String> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return Vec::new();
    };
    let secrets = plugin_secrets(cx);
    let enabled = rt.with_state(|st| {
        st.plugins
            .values()
            .filter(|p| p.enabled)
            .map(|p| {
                (
                    p.id.clone(),
                    p.version.clone(),
                    p.package_root.clone(),
                    p.manifest.clone(),
                    p.settings.clone(),
                )
            })
            .collect::<Vec<_>>()
    });
    let project = active_project_plugins(tracked, cx);
    let key: Vec<(String, String, PathBuf, Map<String, Value>)> = enabled
        .into_iter()
        .map(|(id, version, root, manifest, stored)| {
            let settings = effective_settings(&manifest, &stored, project, secrets.as_ref());
            (id, version, root, settings)
        })
        .collect();
    let replaced = std::mem::take(&mut *lock(&global.shared.replaced));
    if key == tracked.key && replaced.is_empty() {
        return Vec::new();
    }
    for id in &replaced {
        tracked.fetching.remove(id);
    }
    tracked.plugins.retain(|(id, _)| !replaced.contains(id));
    let effective_by_id: BTreeMap<String, Map<String, Value>> = key
        .iter()
        .map(|(id, _, _, settings)| (id.clone(), settings.clone()))
        .collect();
    tracked.key = key;
    let user_dir = rt.with_state(|st| st.user_dir.clone());
    let manager = PluginManagerController::new(user_dir, PLUGIN_API_VERSION);
    let Some(installer) = manager.installer() else {
        return Vec::new();
    };
    let plugins: Vec<(String, PluginEntry)> = rt.with_state(|st| {
        st.plugins
            .values()
            .filter(|p| p.enabled)
            .map(|p| {
                (
                    p.id.clone(),
                    PluginEntry {
                        name: p.name.clone(),
                        manifest: p.manifest.clone(),
                        package_dir: p.package_root.clone(),
                        data_dir: p.data_dir.clone(),
                        cache_dir: installer.cache_folder(&p.id),
                        settings: effective_by_id.get(&p.id).cloned().unwrap_or_default(),
                        folders: p
                            .remembered_folders
                            .iter()
                            .map(|f| (f.handle.clone(), f.path.clone(), f.writable))
                            .collect(),
                    },
                )
            })
            .collect()
    });
    let wanted: BTreeSet<String> = plugins.iter().map(|(id, _)| id.clone()).collect();
    tracked
        .started
        .retain(|id| wanted.contains(id) && !replaced.contains(id));
    for (id, _) in &tracked.plugins {
        if !wanted.contains(id) {
            global.programs.end(id);
            lock(&global.shared.api).forget(id);
        }
    }
    *lock(&global.shared.plugins) = plugins.iter().cloned().collect();
    let resettled: Vec<String> = plugins
        .iter()
        .filter(|(id, entry)| {
            tracked
                .plugins
                .iter()
                .any(|(was, old)| was == id && old.settings != entry.settings)
        })
        .map(|(id, _)| id.clone())
        .collect();
    for (id, entry) in &plugins {
        let same = |(was, old): &(String, PluginEntry)| was == id && old.runs_like(entry);
        if !tracked.plugins.iter().any(same) {
            tracked.mcp.restarted(id);
        }
    }
    tracked.plugins = plugins;
    plugin_mcp::forget_uninstalled(installer, cx);
    tracked.mcp.offer(&tracked.plugins, cx);
    global.shared.revision.fetch_add(1, Ordering::SeqCst);
    global.servers.servers_changed();

    let network = global.shared.network_allowed.load(Ordering::SeqCst);
    for (id, entry) in &tracked.plugins {
        let missing = lock(&global.downloads).missing(id, &entry.manifest);
        if missing.is_empty() || !tracked.fetching.insert(id.clone()) {
            continue;
        }
        let downloads = global.downloads.clone();
        let shared = global.shared.clone();
        let id = id.clone();
        let manifest = entry.manifest.clone();
        thread::spawn(move || {
            let result = lock(&downloads).fetch(&id, &manifest, network);
            lock(&shared.downloads_done).push((id, result.err()));
        });
    }
    resettled
}

fn finish_downloads(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let done: Vec<(String, Option<String>)> =
        std::mem::take(&mut *lock(&global.shared.downloads_done));
    if done.is_empty() {
        return;
    }
    for (id, problem) in done {
        tracked.fetching.remove(&id);
        tracked.mcp.restarted(&id);
        if let Some(problem) = problem {
            let name = tracked
                .plugins
                .iter()
                .find(|(p, _)| *p == id)
                .map_or_else(|| id.clone(), |(_, e)| e.name.clone());
            if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
                toasts.update(cx, |host, cx| {
                    host.push(
                        ToastLevel::Error,
                        format!("{name}: {problem}"),
                        Some(Duration::from_secs(10)),
                        cx,
                    );
                });
            }
        }
    }
    tracked.mcp.offer(&tracked.plugins, cx);
    global.shared.revision.fetch_add(1, Ordering::SeqCst);
    global.servers.servers_changed();
}

fn sync_documents(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) -> bool {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) else {
        return false;
    };
    let ws = workspace.read(cx);
    let mut docs = Vec::new();
    let mut sessions = Vec::new();
    for &id in ws.open_documents() {
        if let Some(session) = ws.session_entity(id) {
            docs.push((id.0, session.read(cx).session().revision()));
            sessions.push((id.0, session));
        }
    }
    let active = ws.active_document().and_then(|id| {
        let session = ws.session_entity(id)?;
        let session = session.read(cx).session();
        Some((id.0, session.revision(), session.selection().active))
    });
    let editing = active.and_then(|(doc, _, line)| Some((doc, line?)));
    let active = active.map(|(doc, rev, _)| (doc, rev));
    let changed = docs != tracked.docs || editing != tracked.editing || active != tracked.active;
    if !changed {
        return false;
    }
    if docs != tracked.docs {
        let previous: BTreeMap<u64, u64> = tracked.docs.iter().copied().collect();
        let mut open = lock(&global.shared.open);
        let kept: BTreeMap<u64, OpenDocument> = open.drain(..).map(|d| (d.id, d)).collect();
        for (id, session) in &sessions {
            let session = session.read(cx).session();
            let revision = session.revision();
            match kept.get(id) {
                Some(doc) if previous.get(id) == Some(&revision) => open.push(doc.clone()),
                _ => open.push(OpenDocument {
                    id: *id,
                    revision,
                    document: session.document().clone(),
                }),
            }
        }
    }
    {
        let previous: BTreeMap<u64, u64> = tracked.docs.iter().copied().collect();
        let mut snapshots = lock(&global.shared.snapshots);
        snapshots
            .docs
            .retain(|id, _| docs.iter().any(|(d, _)| d == id));
        for (id, session) in &sessions {
            let revision = session.read(cx).session().revision();
            if previous.get(id) == Some(&revision) && snapshots.docs.contains_key(id) {
                continue;
            }
            let doc_id = hikari_document::DocumentId(*id);
            snapshots.docs.insert(
                *id,
                plugin_api::SnapshotDocument {
                    session: session.read(cx).session().read_only_copy(),
                    title: ws.tab_label(doc_id, cx).unwrap_or_default(),
                    path: ws
                        .destination(doc_id)
                        .map(|p| p.to_string_lossy().into_owned()),
                },
            );
        }
        snapshots.active = active.map(|(doc, _)| doc);
    }
    *lock(&global.shared.editing) = editing;
    tracked.docs = docs;
    tracked.editing = editing;
    tracked.active = active;
    true
}

fn field_text(line: &hikari_document::Line, field: LanguageField) -> &[u8] {
    match field {
        LanguageField::Text => &line.text,
        LanguageField::Translation => &line.translation,
    }
}

fn current(problem: &LanguageProblem, doc: &hikari_document::SubtitleDocument) -> bool {
    doc.line(problem.line)
        .is_some_and(|line| field_text(line, problem.field) == problem.against.as_slice())
}

fn paint_problems(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let Some(problems) = cx.try_global::<ProblemsHandle>().map(|p| p.0.clone()) else {
        return;
    };
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) else {
        return;
    };
    let Some(session) = workspace.read(cx).active_session_entity() else {
        return;
    };
    let mut by_source: BTreeMap<String, Vec<ProblemMarker>> = BTreeMap::new();
    let revision = {
        let session = session.read(cx).session();
        let doc = session.document();
        let Some((active, _)) = tracked.active else {
            return;
        };
        for held in global.shared.problems.of(active) {
            let p = &held.problem;
            if !current(p, doc) {
                continue;
            }
            by_source
                .entry(held.source.clone())
                .or_default()
                .push(marker(p, global.shared.problems.name(&held.source)));
        }
        session.revision()
    };
    let gone: Vec<String> = tracked
        .painted
        .iter()
        .filter(|s| !by_source.contains_key(*s))
        .cloned()
        .collect();
    tracked.painted = by_source.keys().cloned().collect();
    problems.update(cx, |store, cx| {
        for source in gone {
            store.clear_source(&source, revision, cx);
        }
        for (source, markers) in by_source {
            store.replace_source(source, markers, revision, cx);
        }
    });
}

fn marker(p: &LanguageProblem, source_name: String) -> ProblemMarker {
    let text = String::from_utf8_lossy(&p.against);
    ProblemMarker {
        line: p.line,
        field: p.field.to_editor_field(),
        byte_range: match (p.from, p.to) {
            (Some(from), Some(to)) => Some(utf16_range_to_byte_range(&text, from, to)),
            _ => None,
        },
        severity: p.severity.to_seam(),
        code: Cow::Owned(p.code.clone()),
        message_ftl: Cow::Borrowed(""),
        fallback_text: p.message.clone(),
        source_name: Some(source_name),
        fixes: p
            .fixes
            .iter()
            .filter(|f| f.edits.len() == 1)
            .map(|f| MarkerFix {
                label: f.title.clone(),
                replacement: f.edits[0].text.clone(),
            })
            .collect(),
    }
}

fn listed_problem(held: &HeldLanguageProblem) -> Problem {
    let p = &held.problem;
    Problem {
        line: p.line,
        field: match p.field {
            LanguageField::Text => ProblemField::Text,
            LanguageField::Translation => ProblemField::Translation,
        },
        from: p.from,
        to: p.to,
        severity: match p.severity {
            DiagnosticSeverity::Error => ProblemSeverity::Error,
            DiagnosticSeverity::Warning => ProblemSeverity::Warning,
            DiagnosticSeverity::Info => ProblemSeverity::Info,
            DiagnosticSeverity::Hint => ProblemSeverity::Hint,
        },
        message: p.message.clone(),
        code: p.code.clone(),
        fixes: p
            .fixes
            .iter()
            .map(|f| ProblemFix {
                title: f.title.clone(),
                edits: f
                    .edits
                    .iter()
                    .map(|e| ProblemEdit {
                        from: e.from,
                        to: e.to,
                        insert: e.text.clone(),
                    })
                    .collect(),
            })
            .collect(),
        against: p.against.clone(),
    }
}

fn list_problems(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let Some(external) = cx
        .try_global::<ExternalProblemsHandle>()
        .map(|h| h.0.clone())
    else {
        return;
    };
    let mut now: BTreeMap<ExternalSetKey, (String, Vec<Problem>)> = BTreeMap::new();
    for &(doc, _) in &tracked.docs {
        for held in global.shared.problems.of(doc) {
            let key = ExternalSetKey {
                source: held.source.clone(),
                document: doc,
                set: held.problem.field.as_str().to_owned(),
            };
            now.entry(key)
                .or_insert_with(|| (held.group.clone(), Vec::new()))
                .1
                .push(listed_problem(&held));
        }
    }
    let gone: Vec<ExternalSetKey> = tracked
        .listed
        .keys()
        .filter(|k| !now.contains_key(*k))
        .cloned()
        .collect();
    let changed: Vec<(ExternalSetKey, String, Vec<Problem>)> = now
        .into_iter()
        .filter(|(k, (_, list))| tracked.listed.get(k) != Some(list))
        .map(|(k, (owner, list))| (k, owner, list))
        .collect();
    for key in &gone {
        tracked.listed.remove(key);
    }
    let names: BTreeMap<String, String> = changed
        .iter()
        .map(|(k, _, _)| (k.source.clone(), global.shared.problems.name(&k.source)))
        .collect();
    external.update(cx, |ext, cx| {
        for key in gone {
            ext.set(key, ExternalSet::default(), cx);
        }
        for (key, owner, problems) in changed {
            tracked.listed.insert(key.clone(), problems.clone());
            let name = names.get(&key.source).cloned().unwrap_or_default();
            ext.set(
                key,
                ExternalSet {
                    owner,
                    name,
                    problems,
                },
                cx,
            );
        }
    });
}
