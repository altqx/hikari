mod plugin_api;
mod plugin_files;
mod plugin_mcp;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::env;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use futures::channel::oneshot;
use gpui::{App, Global};
use hikari_ai::StillWaiting;
use hikari_ai::sandbox::low_rights_helper_beside;
use hikari_automation::{
    CompletionItem, DiagnosticSeverity, HeldLanguageProblem, HoverText, LanguageField,
    LanguageProblem, LanguageProblemsSink, LanguageProblemsStore, LanguageRequest,
    LanguageServerConfig, LanguageServers, LanguageServersWiring, OpenDocument,
    RegisteredLanguageServer, ServerScope, StoppedLanguageServer, TagHandling,
    utf16_range_to_byte_range,
};
use hikari_document::LineId;
use hikari_i18n::FluentArgs;
use hikari_os_hooks::OsSandbox;
use hikari_panel_workspace::app_log;
use hikari_plugin_protocol::manifest::{
    LanguageServerScope, LanguageServerTags, Manifest, Program, setting_values,
};
use hikari_plugin_protocol::project_plugins::{ProjectPlugins, project_settings};
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::net::{PluginHttpRelay, UreqTransport};
use hikari_plugin_runtime::package::this_platform;
use hikari_plugin_runtime::process::ProcessState;
use hikari_plugin_runtime::program_clean_up::ProgramCleanUp;
use hikari_plugin_runtime::program_downloads::PluginProgramDownloads;
use hikari_plugin_runtime::programs::{
    PluginProgramContext, PluginPrograms, ProgramError, ProgramEvent,
};
use hikari_plugin_runtime::secrets::{PluginSecrets, SecretOwner};
use hikari_plugins_ui::manager::PluginManagerController;
use hikari_plugins_ui::{
    PluginApiFallback, PluginFileAccessHandle, PluginFilesGuard, PluginProgram,
    PluginProgramControl, PluginProgramControls, PluginProgramState, PluginRuntimeGlobal,
    StoppedServer, emit_plugin_event, emit_program_event, let_plugins_start, on_plugins_changed,
    plugin_installer, plugin_process_state, plugin_secrets, report_program_refusal,
    set_start_settings, start_plugin,
};
use hikari_seams::{ProblemFix as MarkerFix, ProblemMarker, SandboxLauncher as _, StartedProcess};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    I18nHandle, LogSeverity, ProblemsHandle, SettingsHandle, ToastHandle, ToastLevel,
    WorkspaceHandle, active_settings_window, log_line, window_project,
};
use hikari_tools::problems::{Problem, ProblemEdit, ProblemField, ProblemFix, ProblemSeverity};
use hikari_tools_ui::{ExternalSet, ExternalSetKey, external_problems};
use hikari_webview_panel::follow_page_plugins;
use serde_json::{Map, Value, json};

use super::project_plugin_settings::{ProjectPluginSettingsRevision, load_project_plugins};
pub(crate) use plugin_mcp::PluginMcpUser;

const TICK: Duration = Duration::from_millis(250);
const PLUGIN_API_VERSION: i64 = 1;
const SETTINGS_CHANGED: &str = "plugin_settings.changed";

enum ServersNews {
    Plugins,
    Documents,
    States,
    StartAgain { plugin: String, server: String },
    Complete(LanguageRequest, oneshot::Sender<Vec<CompletionItem>>),
    Hover(LanguageRequest, oneshot::Sender<Option<HoverText>>),
    Quit(oneshot::Sender<()>),
}

enum PluginNews {
    Line(String, String),
    Event(ProgramEvent),
    Api {
        plugin: String,
        event: String,
        data: Value,
    },
}

#[derive(Clone)]
struct PluginEntry {
    name: String,
    manifest: Manifest,
    package_dir: PathBuf,
    data_dir: PathBuf,
    cache_dir: PathBuf,
    settings: Map<String, Value>,
}

impl PluginEntry {
    fn runs_like(&self, other: &Self) -> bool {
        self.package_dir == other.package_dir
            && self.manifest.version == other.manifest.version
            && self.settings == other.settings
    }
}

/// What the running language servers offer for one field of a line.
#[derive(Default)]
struct FieldOffers {
    triggers: Vec<String>,
    hover: bool,
}

#[derive(Default)]
struct Shared {
    plugins: Mutex<BTreeMap<String, PluginEntry>>,
    open: Mutex<Vec<OpenDocument>>,
    editing: Mutex<Option<(u64, LineId)>>,
    problems: LanguageProblemsStore,
    problems_dirty: AtomicBool,
    fetching: Mutex<BTreeSet<String>>,
    cleaning_up: AtomicBool,
    download_problems: Mutex<BTreeMap<String, String>>,
    downloads_done: Mutex<Vec<(String, Option<String>)>>,
    stopped_servers: Mutex<BTreeMap<String, Vec<StoppedLanguageServer>>>,
    offers: Mutex<BTreeMap<&'static str, FieldOffers>>,
    details_dirty: AtomicBool,
    network_allowed: AtomicBool,
    sandbox_refusals: Mutex<Vec<(String, String)>>,
    replaced: Mutex<BTreeSet<String>>,
    revision: AtomicU64,
    problem_sets: Mutex<BTreeMap<String, BTreeSet<String>>>,
    stops: Mutex<BTreeMap<String, u64>>,
}

impl Shared {
    fn problems_changed(&self) {
        self.problems_dirty.store(true, Ordering::SeqCst);
    }

    fn count_stop(&self, plugin: &str) {
        *lock(&self.stops).entry(plugin.to_owned()).or_default() += 1;
    }

    fn stops_of(&self, plugin: &str) -> u64 {
        lock(&self.stops).get(plugin).copied().unwrap_or_default()
    }

    fn until_stopped(self: &Arc<Self>, plugin: &str) -> StillWaiting {
        let (shared, plugin) = (Arc::clone(self), plugin.to_owned());
        let stops = shared.stops_of(&plugin);
        Arc::new(move || shared.stops_of(&plugin) == stops)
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
    servers: mpsc::Sender<ServersNews>,
    shared: Arc<Shared>,
    installed: Arc<PluginProgramDownloads>,
    downloads: Arc<Mutex<PluginProgramDownloads>>,
    clean_up: Arc<ProgramCleanUp>,
}

impl Global for PluginProgramsGlobal {}

impl PluginProgramsGlobal {
    pub(super) fn servers_complete_after(&self, typed: &str, field: &str) -> bool {
        lock(&self.shared.offers)
            .get(field)
            .is_some_and(|offers| offers.triggers.iter().any(|trigger| trigger == typed))
    }

    pub(super) fn servers_hover(&self, field: &str) -> bool {
        lock(&self.shared.offers)
            .get(field)
            .is_some_and(|offers| offers.hover)
    }

    pub(super) fn complete_with_servers(
        &self,
        request: LanguageRequest,
    ) -> oneshot::Receiver<Vec<CompletionItem>> {
        let (tell, answer) = oneshot::channel();
        let _ = self.servers.send(ServersNews::Complete(request, tell));
        answer
    }

    pub(super) fn hover_with_servers(
        &self,
        request: LanguageRequest,
    ) -> oneshot::Receiver<Option<HoverText>> {
        let (tell, answer) = oneshot::channel();
        let _ = self.servers.send(ServersNews::Hover(request, tell));
        answer
    }
}

/// A plugin's settings for its web pages, which get a secret only when the plugin's code sends it.
pub(super) fn page_settings(plugin: &str, cx: &App) -> Value {
    let settings = cx.try_global::<PluginProgramsGlobal>().and_then(|global| {
        let plugins = lock(&global.shared.plugins);
        let entry = plugins.get(plugin)?;
        Some(without_secrets(&entry.manifest, entry.settings.clone()))
    });
    Value::Object(settings.unwrap_or_default())
}

fn without_secrets(manifest: &Manifest, mut settings: Map<String, Value>) -> Map<String, Value> {
    for secret in manifest.settings.iter().filter(|setting| setting.secret()) {
        settings.remove(&secret.id);
    }
    settings
}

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
    started: BTreeSet<String>,
    mcp: plugin_mcp::PluginMcpServers,
}

pub fn install(user_folder: Option<PathBuf>, transport: Arc<UreqTransport>, cx: &mut App) {
    let Some(user_folder) = user_folder else {
        return;
    };
    log_missing_sandbox(cx);
    let programs_root = user_folder.join("plugin-programs");
    let installed = Arc::new(PluginProgramDownloads::new(
        programs_root.clone(),
        transport.clone(),
    ));
    let clean_up = Arc::new(ProgramCleanUp::new(programs_root.clone()));
    let relay = Arc::new(PluginHttpRelay::new(transport.clone()));
    let resolver = Arc::clone(&installed);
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
    let (news, mut heard) = unbounded::<PluginNews>();
    let program_lines = news.clone();
    let api_news = news.clone();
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
            let _ = program_lines.unbounded_send(PluginNews::Line(plugin.into(), line.into()));
        },
        move |event| {
            let _ = news.unbounded_send(PluginNews::Event(event));
        },
    );
    let programs = Arc::new(
        programs
            .with_secret_mask(secret_mask)
            .with_clean_up(clean_up.clone()),
    );
    plugin_mcp::start_through(&programs, &shared, cx);

    let servers_shared = shared.clone();
    let start_programs = programs.clone();
    let log_programs = programs.clone();
    let settings_shared = shared.clone();
    let (servers, servers_news) = mpsc::channel();
    let states_changed = servers.clone();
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
        on_states_changed: Some(Arc::new(move || {
            let _ = states_changed.send(ServersNews::States);
        })),
    };
    keep_servers_current(LanguageServers::new(wiring), servers_news, shared.clone());
    let global = PluginProgramsGlobal {
        programs,
        servers,
        shared,
        installed,
        downloads,
        clean_up: clean_up.clone(),
    };
    if let Some(watch) = on_plugins_changed(cx, move |_| clean_up.ask()) {
        watch.detach();
    }
    cx.set_global(global.clone());
    cx.set_global(PluginProgramControls(Rc::new(global.clone())));
    let guarded = global.clone();
    cx.set_global(PluginFilesGuard(Rc::new(move |plugin, _| {
        let_go(&guarded, plugin)
    })));
    let names = global.shared.clone();
    cx.spawn(async move |cx| {
        while let Some(news) = heard.next().await {
            cx.update(|cx| tell_plugin_news(&names, news, cx));
        }
    })
    .detach();
    let plugin_api = plugin_api::AppPluginApi {
        shared: global.shared.clone(),
        programs: global.programs.clone(),
        relay,
        news: api_news,
    };
    cx.default_global::<PluginApiFallback>()
        .set(Rc::new(plugin_api));
    cx.set_global(PluginFileAccessHandle(Rc::new(
        plugin_files::AppPluginFiles(global.shared.clone()),
    )));
    cx.on_app_quit(|cx| {
        let (tell, ended) = oneshot::channel();
        if let Some(global) = cx.try_global::<PluginProgramsGlobal>() {
            global.programs.end_all();
            let _ = global.servers.send(ServersNews::Quit(tell));
        }
        async {
            let _ = ended.await;
        }
    })
    .detach();

    cx.spawn(async move |cx| {
        let mut tracked = Tracked::default();
        cx.background_executor().timer(TICK).await;
        cx.update(let_plugins_start);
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

/// Starting a language server sets up its sandbox, which takes too long for the UI thread.
fn keep_servers_current(
    servers: LanguageServers,
    news: mpsc::Receiver<ServersNews>,
    shared: Arc<Shared>,
) {
    thread::spawn(move || {
        for changed in news {
            match changed {
                ServersNews::Plugins => servers.servers_changed(),
                ServersNews::Documents => servers.sync(),
                ServersNews::States => {}
                ServersNews::StartAgain { plugin, server } => servers.start_again(&plugin, &server),
                ServersNews::Complete(request, tell) => {
                    let done = move |items| drop(tell.send(items));
                    servers.complete(&request, Box::new(done));
                    continue;
                }
                ServersNews::Hover(request, tell) => {
                    let done = move |hover| drop(tell.send(hover));
                    servers.hover(&request, Box::new(done));
                    continue;
                }
                ServersNews::Quit(ended) => {
                    drop(servers);
                    let _ = ended.send(());
                    return;
                }
            }
            note_stopped_servers(&servers, &shared);
            note_offers(&servers, &shared);
        }
    });
}

fn note_offers(servers: &LanguageServers, shared: &Shared) {
    let offers = [LanguageField::Text, LanguageField::Translation].map(|field| {
        let field = field.as_str();
        let offers = FieldOffers {
            triggers: servers.triggers(field),
            hover: servers.hovers(field),
        };
        (field, offers)
    });
    *lock(&shared.offers) = BTreeMap::from(offers);
}

fn note_stopped_servers(servers: &LanguageServers, shared: &Shared) {
    let plugins: Vec<String> = lock(&shared.plugins).keys().cloned().collect();
    let stopped: BTreeMap<_, _> = plugins
        .into_iter()
        .map(|plugin| (plugin.clone(), servers.stopped(&plugin)))
        .filter(|(_, stopped)| !stopped.is_empty())
        .collect();
    let before = std::mem::replace(&mut *lock(&shared.stopped_servers), stopped.clone());
    if before != stopped {
        shared.details_dirty.store(true, Ordering::SeqCst);
    }
}

/// Downloads the missing programs of a plugin in the background, one plugin at a time.
fn fetch_programs(global: &PluginProgramsGlobal, plugin: &str, manifest: &Manifest) {
    let shared = global.shared.clone();
    if !lock(&shared.fetching).insert(plugin.to_owned()) {
        return;
    }
    lock(&shared.download_problems).remove(plugin);
    shared.details_dirty.store(true, Ordering::SeqCst);
    let downloads = global.downloads.clone();
    let network = shared.network_allowed.load(Ordering::SeqCst);
    let (plugin, manifest) = (plugin.to_owned(), manifest.clone());
    thread::spawn(move || {
        let result = lock(&downloads).fetch(&plugin, &manifest, network);
        lock(&shared.downloads_done).push((plugin, result.err()));
    });
}

/// Removes the downloaded programs nothing needs any more, in the background.
fn remove_unneeded_programs(global: &PluginProgramsGlobal, cx: &App) {
    if global.shared.cleaning_up.load(Ordering::SeqCst) || !global.clean_up.take_due() {
        return;
    }
    let Some(installer) = plugin_installer(cx) else {
        return;
    };
    let (shared, clean_up) = (global.shared.clone(), global.clean_up.clone());
    let downloads = global.downloads.clone();
    shared.cleaning_up.store(true, Ordering::SeqCst);
    thread::spawn(move || {
        let _not_downloading = lock(&downloads);
        let _ = installer.with_needed_downloads(|mut needed| {
            for (plugin, loaded) in lock(&shared.plugins).iter() {
                needed.add(plugin, PluginProgramDownloads::hashes(&loaded.manifest));
            }
            clean_up.set_aside(&needed);
        });
        clean_up.delete_set_aside();
        shared.cleaning_up.store(false, Ordering::SeqCst);
    });
}

impl PluginProgramControl for PluginProgramsGlobal {
    fn programs(&self, plugin: &str, manifest: &Manifest) -> Vec<PluginProgram> {
        let missing = self.installed.missing(plugin, manifest);
        let fetching = lock(&self.shared.fetching).contains(plugin);
        let problem = lock(&self.shared.download_problems).get(plugin).cloned();
        let state = |program: &Program| {
            if !program.platforms.contains_key(this_platform()) {
                PluginProgramState::Unavailable
            } else if !missing.contains(&program.id) {
                PluginProgramState::Ready
            } else if fetching {
                PluginProgramState::Downloading
            } else {
                PluginProgramState::Missing {
                    problem: problem.clone(),
                }
            }
        };
        let programs = manifest.programs.iter();
        programs
            .map(|program| PluginProgram {
                id: program.id.clone(),
                title: program.title.clone(),
                state: state(program),
            })
            .collect()
    }

    fn download(&self, plugin: &str, manifest: &Manifest) {
        fetch_programs(self, plugin, manifest);
    }

    fn stopped_servers(&self, plugin: &str) -> Vec<StoppedServer> {
        let stopped = lock(&self.shared.stopped_servers);
        let of_plugin = stopped.get(plugin).into_iter().flatten();
        of_plugin
            .map(|server| StoppedServer {
                id: server.server.clone(),
                title: server.title.clone(),
                reason: server.reason.clone(),
            })
            .collect()
    }

    fn start_server_again(&self, plugin: &str, server: &str) {
        let _ = self.servers.send(ServersNews::StartAgain {
            plugin: plugin.to_owned(),
            server: server.to_owned(),
        });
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

fn plugins_may_connect(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|s| s.0.read(cx).boolean(ids::PLUGINS_NETWORK, WindowId(0)))
}

fn tell_plugin_news(shared: &Shared, news: PluginNews, cx: &mut App) {
    match news {
        PluginNews::Line(plugin, line) => {
            let name = lock(&shared.plugins)
                .get(&plugin)
                .map_or(plugin, |entry| entry.name.clone());
            log_line(cx, LogSeverity::Info, name, line);
        }
        PluginNews::Event(event) => emit_program_event(event, cx),
        PluginNews::Api {
            plugin,
            event,
            data,
        } => emit_plugin_event(&event, &data, Some(&plugin), cx),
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
    let network = plugins_may_connect(cx);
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
    remove_unneeded_programs(global, cx);
    let docs_changed = sync_documents(global, tracked, cx);
    if docs_changed {
        let _ = global.servers.send(ServersNews::Documents);
    }
    start_plugins(global, tracked, cx);
    if global.shared.details_dirty.swap(false, Ordering::SeqCst) {
        cx.refresh_windows();
    }
    for (plugin, ids) in resettled {
        emit_plugin_event(
            SETTINGS_CHANGED,
            &json!({ "ids": ids }),
            Some(plugin.as_str()),
            cx,
        );
        follow_page_plugins(cx);
    }
    for plugin in &tracked.started {
        if plugin_process_state(plugin, cx) == Some(ProcessState::Stopped) {
            global.programs.end(plugin);
        }
    }
    if global.shared.problems_dirty.swap(false, Ordering::SeqCst) || docs_changed {
        paint_problems(global, tracked, cx);
        list_problems(global, tracked, cx);
    }
}

fn start_plugins(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let ready: Vec<String> = tracked
        .plugins
        .iter()
        .filter(|(id, entry)| {
            !tracked.started.contains(id)
                && !lock(&global.shared.fetching).contains(id)
                && global.installed.missing(id, &entry.manifest).is_empty()
        })
        .map(|(id, _)| id.clone())
        .collect();
    for id in ready {
        start_plugin(&id, cx);
        tracked.started.insert(id);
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
    owner: &SecretOwner,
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
    secrets.load(owner, manifest);
    secrets.fill(owner, manifest, resolved)
}

/// Ends the programs and language servers of a plugin whose files are about to change.
fn let_go(global: &PluginProgramsGlobal, plugin: &str) {
    lock(&global.shared.plugins).remove(plugin);
    lock(&global.shared.replaced).insert(plugin.to_owned());
    let _ = global.servers.send(ServersNews::Plugins);
    global.programs.end(plugin);
}

fn changed_settings(old: &Map<String, Value>, new: &Map<String, Value>) -> Vec<String> {
    let ids: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    ids.into_iter()
        .filter(|id| old.get(*id) != new.get(*id))
        .cloned()
        .collect()
}

/// Brings the plugins that are on up to date; returns the changed settings of each that kept running.
fn sync_plugins(
    global: &PluginProgramsGlobal,
    tracked: &mut Tracked,
    cx: &mut App,
) -> Vec<(String, Vec<String>)> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return Vec::new();
    };
    let secrets = plugin_secrets(cx);
    let enabled = rt.with_state(|st| {
        st.plugins
            .values()
            .filter(|p| st.runs(p))
            .map(|p| {
                (
                    SecretOwner::new(&p.id, p.is_dev),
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
        .map(|(owner, version, root, manifest, stored)| {
            let settings =
                effective_settings(&owner, &manifest, &stored, project, secrets.as_ref());
            (owner.plugin, version, root, settings)
        })
        .collect();
    let replaced = std::mem::take(&mut *lock(&global.shared.replaced));
    if key == tracked.key && replaced.is_empty() {
        return Vec::new();
    }
    for id in &replaced {
        lock(&global.shared.fetching).remove(id);
        lock(&global.shared.download_problems).remove(id);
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
            .filter(|p| st.runs(p))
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
        }
    }
    let downloads = |(_, entry): &(String, PluginEntry)| {
        !PluginProgramDownloads::hashes(&entry.manifest).is_empty()
    };
    if plugins.iter().any(downloads) {
        global.clean_up.join_copies();
    }
    *lock(&global.shared.plugins) = plugins.iter().cloned().collect();
    for (id, entry) in &plugins {
        set_start_settings(id, &entry.settings, cx);
    }
    let resettled: Vec<(String, Vec<String>)> = plugins
        .iter()
        .filter_map(|(id, entry)| {
            let (_, old) = tracked.plugins.iter().find(|(was, _)| was == id)?;
            let changed = changed_settings(&old.settings, &entry.settings);
            (!changed.is_empty()).then(|| (id.clone(), changed))
        })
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
    let _ = global.servers.send(ServersNews::Plugins);

    for (id, entry) in &tracked.plugins {
        if !global.installed.missing(id, &entry.manifest).is_empty() {
            fetch_programs(global, id, &entry.manifest);
        }
    }
    resettled
}

fn finish_downloads(global: &PluginProgramsGlobal, tracked: &mut Tracked, cx: &mut App) {
    let done: Vec<(String, Option<String>)> =
        std::mem::take(&mut *lock(&global.shared.downloads_done));
    if done.is_empty() {
        return;
    }
    let mut has_new_programs = false;
    for (id, problem) in done {
        lock(&global.shared.fetching).remove(&id);
        global.shared.details_dirty.store(true, Ordering::SeqCst);
        if problem.is_none() {
            has_new_programs = true;
            tracked.mcp.restarted(&id);
        }
        if let Some(problem) = problem {
            lock(&global.shared.download_problems).insert(id.clone(), problem.clone());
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
    if has_new_programs {
        tracked.mcp.offer(&tracked.plugins, cx);
        global.shared.revision.fetch_add(1, Ordering::SeqCst);
        let _ = global.servers.send(ServersNews::Plugins);
    }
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
    *lock(&global.shared.editing) = editing;
    tracked.docs = docs;
    tracked.editing = editing;
    tracked.active = active;
    true
}

fn field_text(line: &hikari_document::Line, field: LanguageField) -> &[u8] {
    match field {
        LanguageField::Text => line.text.as_slice(),
        LanguageField::Translation => line.translation(),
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
    external_problems(cx).update(cx, |ext, cx| {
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

#[cfg(test)]
mod tests {
    use hikari_plugin_protocol::manifest::{Setting, SettingType};

    use super::*;

    #[test]
    fn a_web_page_gets_the_settings_without_the_secrets() {
        let setting = |id: &str, setting_type| Setting {
            id: id.to_owned(),
            title: String::new(),
            definition: Value::Null,
            setting_type,
        };
        let manifest = Manifest {
            settings: vec![
                setting("server", SettingType::String),
                setting("token", SettingType::Secret),
            ],
            ..Manifest::default()
        };
        let filled = Map::from_iter([
            ("server".to_owned(), Value::from("local")),
            ("token".to_owned(), Value::from("from the keychain")),
        ]);
        let seen = without_secrets(&manifest, filled);
        assert_eq!(Value::Object(seen), json!({ "server": "local" }));
    }
}
