use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use hikari_api::registry::{Api, ApiResult, Caller};
use hikari_api::{
    ApiEvent, ApiHost, AppPlaces, DocumentHost, FileHost, Problems, ProgramHost, RowMarks,
    WorkspaceDocument, check_write_place,
};
use hikari_ass::{SaveOptions, encode_ass, load_subtitle};
use hikari_document::{DocumentId, DocumentSession, Selection};
use hikari_os_hooks::OsSandbox;
use hikari_plugin_protocol::grants::{folder_entries, path_inside};
use hikari_plugin_protocol::manifest::{Manifest, setting_refusal, setting_values};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::surface::{dialog_problem, input_values, panel_tree_problem};
use hikari_plugin_protocol::wire::{PLUGIN_EVENTS, ServiceCall};
use hikari_plugin_runtime::api_hosts::{ProgramsPort, document_snapshot, plugin_caller};
use hikari_plugin_runtime::confinement::ProgramConfinement;
use hikari_plugin_runtime::net::{PluginHttpRelay, UreqTransport};
use hikari_plugin_runtime::popups::{PopupController, PopupKind, PopupOutcome};
use hikari_plugin_runtime::process::event_answers_user;
use hikari_plugin_runtime::program_downloads::PluginProgramDownloads;
use hikari_plugin_runtime::programs::{PluginProgramContext, PluginPrograms, ProgramEvent};
use hikari_plugin_runtime::registry_bridge::PluginRegistryBridge;
use hikari_vcs::GitEngine;
use serde_json::{Map, Value, json};

use crate::callbacks::AnswerCalls;

const DOCUMENT: DocumentId = DocumentId(1);
const DIALOG_EVENT: &str = "dialog.event";
const SETTINGS_CHANGED: &str = "plugin_settings.changed";

type Answer = Result<Value, PluginRpcError>;

fn locked<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

fn refused(kind: &str, message: impl Into<String>) -> PluginRpcError {
    PluginRpcError::refused(kind, message)
}

fn text<'a>(value: &'a Value, key: &str) -> &'a str {
    value.get(key).and_then(Value::as_str).unwrap_or_default()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or_default()
}

fn answered(result: ApiResult) -> Answer {
    result.map_err(|err| err.to_rpc_error())
}

/// Something the plugin has to handle between two steps.
#[derive(Clone, Debug, PartialEq)]
pub enum News {
    Event { name: String, data: Value },
    Timer { id: u64, last: bool },
}

enum Waiting {
    Event(String, Value),
    Program(ProgramEvent),
}

struct Timer {
    id: u64,
    due: Instant,
    every: Duration,
    repeating: bool,
}

struct ShownDialog {
    spec: Value,
    values: Map<String, Value>,
    answered: bool,
}

#[derive(Default)]
struct OpenDocuments(Option<TestDocument>);

struct TestDocument {
    title: String,
    path: String,
    session: DocumentSession,
}

impl TestDocument {
    fn copied(fixture: &Path, folder: &Path) -> Result<Self, String> {
        let shown = fixture.display();
        if !fixture.is_file() {
            return Err(format!("there is no fixture Document at {shown}"));
        }
        let bytes = fs::read(fixture).map_err(|e| format!("couldn't open {shown}: {e}"))?;
        let name = fixture.file_name().unwrap_or(fixture.as_os_str());
        let copy = folder.join(name);
        fs::write(&copy, &bytes).map_err(|e| format!("couldn't copy {shown}: {e}"))?;
        let extension = fixture.extension().unwrap_or_default().to_string_lossy();
        let loaded = load_subtitle(&bytes, &extension)
            .ok_or_else(|| format!("couldn't open {shown}: no subtitles in it"))?;
        let mut session = DocumentSession::from_loaded(loaded);
        let first = session.document().lines().next().map(|line| line.id);
        if let Some(first) = first {
            session.set_selection(Selection::single(first));
        }
        Ok(Self {
            title: name.to_string_lossy().into_owned(),
            path: copy.to_string_lossy().into_owned(),
            session,
        })
    }
}

impl DocumentHost for OpenDocuments {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        let open = self.0.iter();
        open.map(|document| WorkspaceDocument {
            id: DOCUMENT,
            title: document.title.clone(),
            path: Some(document.path.clone()),
            plugin_format: None,
        })
        .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.0.as_ref().map(|_| DOCUMENT)
    }

    fn session(&self, id: DocumentId) -> Option<&DocumentSession> {
        let open = self.0.as_ref().filter(|_| id == DOCUMENT);
        open.map(|document| &document.session)
    }

    fn session_mut(&mut self, id: DocumentId) -> Option<&mut DocumentSession> {
        let open = self.0.as_mut().filter(|_| id == DOCUMENT);
        open.map(|document| &mut document.session)
    }

    fn select(&mut self, id: DocumentId, selection: Selection) -> bool {
        self.session_mut(id)
            .map(|session| session.set_selection(selection))
            .is_some()
    }

    fn committed(&mut self, _: DocumentId) {}
}

struct DiskFiles<'a>(&'a AppPlaces);

impl FileHost for DiskFiles<'_> {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        let mut bytes = Vec::new();
        let file = fs::File::open(path).ok()?;
        file.take(at_most as u64).read_to_end(&mut bytes).ok()?;
        Some(bytes)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        let folder = Path::new(path).parent();
        folder.is_none_or(|folder| fs::create_dir_all(folder).is_ok())
            && fs::write(path, bytes).is_ok()
    }

    fn app_places(&self) -> AppPlaces {
        self.0.clone()
    }
}

/// `HIKARI_PLUGIN_PROGRAMS` keeps downloaded programs between runs, for CI.
fn programs_root(run: &Path) -> PathBuf {
    std::env::var_os("HIKARI_PLUGIN_PROGRAMS").map_or_else(|| run.join("programs"), PathBuf::from)
}

fn low_rights_helper() -> Option<PathBuf> {
    let own = std::env::current_exe().ok()?;
    cfg!(windows).then(|| own.with_file_name("hikarisub-confine.exe"))
}

/// HikariSub as one plugin under test sees it: the shared API on one open document, the plugin's
/// own services, and a user who answers prompts from the script.
pub struct TestHost {
    manifest: Manifest,
    caller: Caller,
    api: Api,
    documents: OpenDocuments,
    problems: Problems,
    marks: RowMarks,
    git: GitEngine,
    permissions: PluginRegistryBridge,
    programs: Arc<PluginPrograms>,
    relay: PluginHttpRelay,
    places: AppPlaces,
    root: PathBuf,
    granted: BTreeMap<String, (PathBuf, bool)>,
    settings: Arc<Mutex<Map<String, Value>>>,
    popups: PopupController,
    answered_popup: Option<String>,
    dialogs: BTreeMap<String, ShownDialog>,
    answers: VecDeque<Value>,
    heard: BTreeSet<String>,
    waiting: Arc<Mutex<VecDeque<Waiting>>>,
    timers: Vec<Timer>,
    answers_user: bool,
    complaints: Vec<String>,
}

impl TestHost {
    /// Downloads the manifest's programs if they are missing. Everything the plugin may write goes
    /// into `root`, which holds a copy of `fixture` as the open document. Without one, none is open.
    pub fn new(
        manifest: &Manifest,
        package: &Path,
        root: PathBuf,
        fixture: Option<&Path>,
    ) -> Result<Self, String> {
        let (data, cache) = (root.join("data"), root.join("cache"));
        for folder in [&data, &cache] {
            fs::create_dir_all(folder)
                .map_err(|e| format!("couldn't make a temporary folder: {e}"))?;
        }
        let open = fixture.map(|fixture| TestDocument::copied(fixture, &root));
        let settings = match setting_values(manifest, &Value::Null) {
            Value::Object(values) => Arc::new(Mutex::new(values)),
            _ => Arc::default(),
        };
        let waiting = Arc::<Mutex<VecDeque<Waiting>>>::default();
        let programs = start_programs(manifest, package, &root, &settings, &waiting)?;
        let permissions = PluginRegistryBridge::new();
        permissions.upsert_manifest(manifest.clone(), package.to_path_buf());
        Ok(Self {
            manifest: manifest.clone(),
            caller: plugin_caller(manifest),
            api: Api::new(),
            documents: OpenDocuments(open.transpose()?),
            problems: Problems::new(),
            marks: RowMarks::new(),
            git: GitEngine::new(),
            permissions,
            programs: Arc::new(programs),
            relay: PluginHttpRelay::new(Arc::new(UreqTransport::new())),
            places: AppPlaces {
                own: vec![package.to_path_buf()],
                plugin_data: vec![data, cache],
                ..AppPlaces::default()
            },
            root,
            granted: BTreeMap::new(),
            settings,
            popups: PopupController::new(),
            answered_popup: None,
            dialogs: BTreeMap::new(),
            answers: VecDeque::new(),
            heard: BTreeSet::new(),
            waiting,
            timers: Vec::new(),
            answers_user: false,
            complaints: Vec::new(),
        })
    }

    pub fn manifest(&self) -> &Manifest {
        &self.manifest
    }

    pub fn programs(&self) -> Arc<PluginPrograms> {
        Arc::clone(&self.programs)
    }

    pub fn settings_json(&self) -> String {
        Value::Object(locked(&self.settings).clone()).to_string()
    }

    /// Queues the user's answer to the next prompt.
    pub fn answer_next(&mut self, answer: Value) {
        self.answers.push_back(answer);
    }

    /// What went wrong for the script's author since the last call, although the plugin went on.
    pub fn take_complaints(&mut self) -> Vec<String> {
        std::mem::take(&mut self.complaints)
    }

    /// Lets the plugin use `folder` where its manifest asks for the folder `permission`.
    pub fn grant(&mut self, permission: &str, folder: &Path, writable: bool) -> Result<(), String> {
        let asked = &self.manifest.permissions.files;
        let Some(request) = asked.iter().find(|request| request.id == permission) else {
            return Err(format!(
                "“{permission}” isn't a folder in hikari-plugin.json"
            ));
        };
        let real =
            fs::canonicalize(folder).map_err(|e| format!("couldn't grant “{permission}”: {e}"))?;
        let writable = writable && request.writable;
        let path = real.to_string_lossy();
        self.api.grant_folder(&self.caller.id, &path, writable);
        self.granted.insert(permission.to_owned(), (real, writable));
        Ok(())
    }

    /// Changes a setting as the plugin manager does, or as the plugin itself does.
    pub fn set_setting(&mut self, id: &str, value: Value) -> Result<(), PluginRpcError> {
        let declared = self.manifest.settings.iter().find(|s| s.id == id);
        let setting = declared.ok_or_else(|| {
            refused(
                "not_found",
                format!("“{id}” isn't a setting in hikari-plugin.json"),
            )
        })?;
        if let Some(problem) = setting_refusal(setting, &value) {
            return Err(refused("refused", problem));
        }
        let old = locked(&self.settings).insert(id.to_owned(), value.clone());
        if old.as_ref() != Some(&value) {
            self.tell(SETTINGS_CHANGED, json!({ "ids": [id] }));
        }
        Ok(())
    }

    pub fn select(&mut self, lines: &Value) -> ApiResult {
        self.call("selection.set", &json!({ "selected": lines }))
    }

    /// What a provider is asked about unless its step says otherwise.
    pub fn provider_request(&self) -> Value {
        let session = self.documents.session(DOCUMENT);
        let first = session.and_then(|session| session.document().lines().next());
        json!({
            "document": self.documents.editing_target().map_or(0, |id| id.0),
            "line": first.map_or(0, |line| line.id.0),
            "field": "text",
            "text": "",
            "offset": 0,
            "trigger": null,
        })
    }

    pub fn snapshot(&mut self) -> ApiResult {
        self.with_api(document_snapshot)
    }

    pub fn encoded_document(&self) -> Option<Vec<u8>> {
        let session = self.documents.session(DOCUMENT)?;
        Some(encode_ass(session.parts(), SaveOptions::default()))
    }

    /// The plugin starts handling something: a command the user ran, or `news`.
    pub fn begin(&mut self, news: Option<&News>) {
        self.answers_user = match news {
            None => true,
            Some(News::Event { name, data }) => event_answers_user(name, data),
            Some(News::Timer { .. }) => false,
        };
    }

    /// The plugin stopped handling it, so a group of edits it left open is one undo step now.
    pub fn end(&mut self) {
        self.answers_user = false;
        self.with_api(|api, host, caller| api.end_group(&caller.id, host));
    }

    /// Takes away what goes when a plugin stops. Its folders and settings stay.
    pub fn plugin_stopped(&mut self) {
        self.end();
        self.programs.end_all();
        self.relay.cancel(&self.manifest.id);
        self.api.unsubscribe_caller(&self.caller.id);
        self.api.revoke_files(&self.caller.id);
        for (folder, writable) in self.granted.values() {
            let folder = folder.to_string_lossy();
            self.api.grant_folder(&self.caller.id, &folder, *writable);
        }
        self.marks.clear_owner(&self.caller.id);
        self.problems.clear_owner(&self.caller.id);
        self.popups.close_of(&self.manifest.id);
        self.popups.take_outcomes();
        self.dialogs.clear();
        self.timers.clear();
        self.heard.clear();
        locked(&self.waiting).clear();
    }

    /// What the plugin hears next: answers to the prompts it left open, then events and due timers.
    pub fn next_news(&mut self) -> Option<News> {
        self.answer_open_prompts();
        loop {
            let next = locked(&self.waiting).pop_front();
            let (name, data) = match next {
                Some(Waiting::Event(name, data)) => (name, data),
                Some(Waiting::Program(event)) if self.heard.contains(event.name()) => {
                    (event.name().to_owned(), event.into_data())
                }
                Some(Waiting::Program(_)) => continue,
                None => return self.due_timer(),
            };
            return Some(News::Event { name, data });
        }
    }

    fn due_timer(&mut self) -> Option<News> {
        let now = Instant::now();
        let index = self.timers.iter().position(|timer| timer.due <= now)?;
        let timer = &mut self.timers[index];
        let (id, last) = (timer.id, !timer.repeating);
        if last {
            self.timers.remove(index);
        } else {
            timer.due = now + timer.every;
        }
        Some(News::Timer { id, last })
    }

    fn tell(&self, event: &str, data: Value) {
        if self.heard.contains(event) {
            locked(&self.waiting).push_back(Waiting::Event(event.to_owned(), data));
        }
    }

    /// Queues an answer to a prompt, which its plugin hears without subscribing.
    fn tell_answer(&self, event: &str, data: Value) {
        locked(&self.waiting).push_back(Waiting::Event(event.to_owned(), data));
    }

    fn with_api<R>(&mut self, use_it: impl FnOnce(&mut Api, &mut ApiHost<'_>, &Caller) -> R) -> R {
        self.with_programs(None, use_it)
    }

    fn with_programs<R>(
        &mut self,
        programs: Option<&mut dyn ProgramHost>,
        use_it: impl FnOnce(&mut Api, &mut ApiHost<'_>, &Caller) -> R,
    ) -> R {
        let mut files = DiskFiles(&self.places);
        let mut host = ApiHost {
            documents: Some(&mut self.documents),
            files: Some(&mut files),
            vcs: Some(&self.git),
            problems: Some(&mut self.problems),
            marks: Some(&mut self.marks),
            programs: programs.map(|port| port as &mut dyn ProgramHost),
            ..ApiHost::default()
        };
        let result = use_it(&mut self.api, &mut host, &self.caller);
        self.api.observe(&mut host);
        result
    }

    /// Calls a Hikari API operation as the plugin, without the services only plugins have.
    fn call(&mut self, operation: &str, params: &Value) -> ApiResult {
        let programs = Arc::clone(&self.programs);
        let mut port = ProgramsPort::new(&programs);
        let result = self.with_programs(Some(&mut port), |api, host, caller| {
            api.call(host, caller, operation, params)
        });
        match port.waiting {
            Some(program) => program.answer(&programs),
            None => result,
        }
    }

    /// Serves an `api.call`: a Hikari API operation, or a service only plugins have.
    pub fn serve(&mut self, operation: &str, params: &Value) -> Answer {
        let plugin = self.manifest.id.as_str();
        match operation {
            "panels.render" => self.render_panel(text(params, "panel"), &params["tree"]),
            "panels.show" => self.own_panel(text(params, "panel")),
            "panels.post" => self.own_page(text(params, "panel")),
            "dialogs.show" | "dialogs.ask" => {
                let asks = operation == "dialogs.ask";
                self.present_dialog(text(params, "dialog"), &params["spec"], asks)
            }
            "dialogs.close" => {
                self.dialogs.remove(text(params, "dialog"));
                Ok(json!({}))
            }
            "quick_pick.ask" => self.ask(PopupKind::QuickPick, params),
            "input_box.ask" => self.ask(PopupKind::InputBox, params),
            "quick_pick.open" => self.open_popup(PopupKind::QuickPick, params),
            "input_box.open" => self.open_popup(PopupKind::InputBox, params),
            "quick_pick.update" | "input_box.update" => {
                self.popups.update(plugin, kind_of(operation), params)
            }
            "quick_pick.close" | "input_box.close" => {
                self.popups.close(plugin, kind_of(operation), params)
            }
            "files.pick" => {
                self.complain("a file picker opened, which a test can't answer");
                Ok(json!({}))
            }
            "files.folder" => Ok(json!({ "granted": self.place(text(params, "folder")).is_ok() })),
            "files.open" => self.open_file(text(params, "place"), text(params, "path")),
            "files.entries" => self.entries(text(params, "place"), text(params, "path")),
            "net.fetch" => self
                .relay
                .fetch_api(
                    &self.manifest.id,
                    &self.manifest.permissions.network_hosts,
                    params,
                )
                .map_err(|error| error.into_rpc_error()),
            "status_items.set" => self.set_status_item(params),
            _ => {
                if !operation.starts_with("files.") {
                    self.permissions.check_grant(plugin, operation, params)?;
                }
                answered(self.call(operation, params))
            }
        }
    }

    fn set_status_item(&self, params: &Value) -> Answer {
        let item = text(params, "item");
        if !self.manifest.status_items.iter().any(|i| i.id == item) {
            return Err(refused("not_found", "Unknown status item."));
        }
        Ok(json!({ "item": item }))
    }

    fn own_panel(&self, panel: &str) -> Answer {
        if !self.manifest.panels.iter().any(|p| p.id == panel) {
            return Err(PluginRpcError::invalid_params(format!(
                "“{panel}” isn't a panel in hikari-plugin.json"
            )));
        }
        Ok(json!({}))
    }

    fn own_page(&self, panel: &str) -> Answer {
        let own = self.manifest.panels.iter().find(|p| p.id == panel);
        if own.is_none_or(|p| p.entry.is_empty()) {
            return Err(PluginRpcError::invalid_params(format!(
                "“{panel}” isn't a web view panel in hikari-plugin.json"
            )));
        }
        Ok(json!({ "delivered": false }))
    }

    fn render_panel(&self, panel: &str, tree: &Value) -> Answer {
        if let Some(problem) = panel_tree_problem(tree) {
            return Err(PluginRpcError::invalid_params(problem));
        }
        self.own_panel(panel)
    }

    fn complain(&mut self, what: impl Into<String>) {
        self.complaints.push(what.into());
    }

    fn next_answer(&mut self, prompt: &str) -> Value {
        self.answers.pop_front().unwrap_or_else(|| {
            self.complain(format!("{prompt} opened with no answer step before it"));
            json!({ "dismiss": true })
        })
    }

    fn present_dialog(&mut self, id: &str, spec: &Value, asks: bool) -> Answer {
        if let Some(problem) = dialog_problem(spec) {
            return Err(PluginRpcError::invalid_params(problem));
        }
        let values = match input_values(&spec["body"]) {
            Value::Object(values) => values,
            _ => Map::new(),
        };
        if asks {
            let (values, button) = self.fill_dialog(id, spec, values, |_| {});
            return Ok(json!({ "button": button, "values": values }));
        }
        let answered = self.dialogs.get(id).is_some_and(|shown| shown.answered);
        let shown = ShownDialog {
            spec: spec.clone(),
            values,
            answered,
        };
        self.dialogs.insert(id.to_owned(), shown);
        Ok(json!({}))
    }

    /// Fills in a dialog from the script and returns its values and the pressed button.
    fn fill_dialog(
        &mut self,
        id: &str,
        spec: &Value,
        mut values: Map<String, Value>,
        mut changed: impl FnMut(Value),
    ) -> (Map<String, Value>, Option<String>) {
        let answer = self.next_answer("a dialog");
        let buttons = spec["buttons"].as_array().cloned().unwrap_or_default();
        let cancel = buttons.iter().find(|button| flag(button, "cancel"));
        let cancel = cancel.map(|button| text(button, "id").to_owned());
        if answer.get("dismiss").is_some() {
            return (values, cancel);
        }
        for (widget, value) in answer["values"].as_object().into_iter().flatten() {
            if !values.contains_key(widget) {
                self.complain(format!("the dialog “{id}” has no input “{widget}”"));
                continue;
            }
            values.insert(widget.clone(), value.clone());
            changed(json!({
                "kind": "change",
                "widget": widget,
                "value": value,
                "dialog": id,
                "values": values,
            }));
        }
        let button = text(&answer, "button");
        if buttons.iter().any(|b| text(b, "id") == button) {
            return (values, Some(button.to_owned()));
        }
        self.complain(format!("the dialog “{id}” has no button “{button}”"));
        (values, cancel)
    }

    fn answer_open_dialog(&mut self, id: &str) {
        let Some(shown) = self.dialogs.get(id) else {
            return;
        };
        let (spec, values) = (shown.spec.clone(), shown.values.clone());
        let mut events = Vec::new();
        let (values, button) = self.fill_dialog(id, &spec, values, |event| events.push(event));
        let stays = button.as_deref().is_some_and(|pressed| {
            let buttons = spec["buttons"].as_array().into_iter().flatten();
            let mut pressed_one = buttons.filter(|b| text(b, "id") == pressed);
            pressed_one.any(|b| flag(b, "stays_open"))
        });
        events.push(match button {
            Some(button) => {
                json!({ "kind": "button", "button": button, "dialog": id, "values": values })
            }
            None => json!({ "kind": "closed", "dialog": id, "values": values }),
        });
        for event in events {
            self.tell_answer(DIALOG_EVENT, event);
        }
        if !stays {
            self.dialogs.remove(id);
        } else if let Some(shown) = self.dialogs.get_mut(id) {
            shown.values = values;
            shown.answered = true;
        }
    }

    fn answer_open_prompts(&mut self) {
        let open = self.dialogs.iter().find(|(_, shown)| !shown.answered);
        if let Some(id) = open.map(|(id, _)| id.clone()) {
            self.answer_open_dialog(&id);
        }
        let shown = self.popups.shown().map(|popup| popup.id.clone());
        if shown.is_some() && shown != self.answered_popup {
            self.answered_popup = shown;
            self.answer_popup();
            self.settle_popups(None);
        }
    }

    fn open_popup(&mut self, kind: PopupKind, params: &Value) -> Answer {
        let user = self.answers_user;
        let id = self
            .popups
            .open(&self.manifest.id, kind, true, params, user)?;
        self.settle_popups(None);
        Ok(json!({ kind.key(): id }))
    }

    fn ask(&mut self, kind: PopupKind, params: &Value) -> Answer {
        let user = self.answers_user;
        let id = self
            .popups
            .open(&self.manifest.id, kind, false, params, user)?;
        self.answer_popup();
        if let Some(open) = self.popups.shown().filter(|popup| popup.id == id) {
            let why = open.message().map(|(_, message)| format!(": {message}"));
            self.complain(format!(
                "the answer step didn't close the prompt{}",
                why.unwrap_or_default()
            ));
            self.popups.dismiss();
        }
        let result = self.settle_popups(Some(&id));
        result.ok_or_else(|| refused("unavailable", "the prompt closed without an answer"))
    }

    fn answer_popup(&mut self) {
        let Some(popup) = self.popups.shown() else {
            return;
        };
        let kind = popup.kind;
        let answer = self.next_answer(match kind {
            PopupKind::QuickPick => "a quick pick",
            PopupKind::InputBox => "an input box",
        });
        if answer.get("dismiss").is_some() {
            return self.popups.dismiss();
        }
        if answer.get("back").is_some() {
            return self.popups.go_back();
        }
        if let Some(button) = answer.get("button").and_then(Value::as_str) {
            return self.popups.press(button, None);
        }
        if let Some(value) = answer.get("text").and_then(Value::as_str) {
            self.popups.edit(value);
        }
        if kind == PopupKind::InputBox {
            return self.popups.accept_box();
        }
        let picked = answer["pick"].as_array().into_iter().flatten();
        let picked: Vec<String> = picked
            .filter_map(|item| Some(item.as_str()?.to_owned()))
            .collect();
        self.popups.accept_picks(&picked);
    }

    /// Queues what the plugin hears about its popups; returns the answer to the popup `asked`.
    fn settle_popups(&mut self, asked: Option<&str>) -> Option<Value> {
        let mut answer = None;
        for outcome in self.popups.take_outcomes() {
            match outcome {
                PopupOutcome::Event { name, data, .. } => self.tell_answer(name, data),
                PopupOutcome::Answer { popup, result } if asked == Some(popup.as_str()) => {
                    answer = Some(result);
                }
                PopupOutcome::Answer { .. } => {}
            }
        }
        answer
    }

    fn place(&mut self, name: &str) -> Result<(PathBuf, bool), PluginRpcError> {
        if matches!(name, "data" | "cache") {
            return Ok((self.root.join(name), true));
        }
        if name == "project" {
            return Err(refused("not_found", "no trusted project is open"));
        }
        if let Some(granted) = self.granted.get(name) {
            return Ok(granted.clone());
        }
        if self.manifest.permissions.files.iter().any(|f| f.id == name) {
            let missing = format!("the folder “{name}” was asked for with no grant step before it");
            self.complain(missing);
            let declined = format!("no folder was chosen for “{name}”");
            return Err(refused("not_granted", declined).with_reason("declined"));
        }
        let unknown = format!("“{name}” isn't a folder in hikari-plugin.json");
        Err(refused("not_granted", unknown))
    }

    fn open_file(&mut self, place: &str, path: &str) -> Answer {
        let (folder, mut writable) = self.place(place)?;
        let real = path_inside(&folder, path).map_err(|why| refused("not_granted", why))?;
        if real.is_dir() {
            let message = format!("“{path}” is a folder");
            return Err(refused("refused", message).with_reason("folder"));
        }
        let shown = real.to_string_lossy();
        let allowed =
            self.with_api(|_, host, caller| check_write_place(host, caller, &shown, path));
        if writable && let Err(err) = allowed {
            if !real.is_file() {
                return Err(err.to_rpc_error());
            }
            writable = false;
        }
        if writable && let Some(folder) = real.parent() {
            let _ = fs::create_dir_all(folder);
        }
        let file = self.api.grant_file(&self.caller.id, &shown, writable);
        let access = if writable { "write" } else { "read" };
        Ok(json!({ "file": file, "name": path, "access": access }))
    }

    fn entries(&mut self, place: &str, path: &str) -> Answer {
        let (folder, _) = self.place(place)?;
        let real = path_inside(&folder, path).map_err(|why| refused("not_granted", why))?;
        let listed = folder_entries(&folder, &real)
            .ok_or_else(|| refused("not_found", format!("“{path}” isn't a folder")))?;
        let entries: Vec<Value> = listed
            .entries
            .iter()
            .map(|entry| json!({ "name": entry.name, "folder": entry.folder }))
            .collect();
        let mut out = json!({ "entries": entries });
        if listed.truncated {
            out["truncated"] = Value::Bool(true);
        }
        Ok(out)
    }

    fn subscribe(&mut self, event: &str) -> Answer {
        let known = PLUGIN_EVENTS.contains(&event);
        if known || self.heard.contains(event) {
            self.heard.insert(event.to_owned());
            return Ok(json!({}));
        }
        let waiting = Arc::clone(&self.waiting);
        let tell = Box::new(move |event: &ApiEvent| {
            let news = Waiting::Event(event.name.clone(), event.data().clone());
            locked(&waiting).push_back(news);
        });
        self.with_api(|_, _, _| {});
        if self.api.subscribe(&self.caller, [event.to_owned()], tell) == 0 {
            return Err(refused("not_found", format!("there is no event “{event}”")));
        }
        self.heard.insert(event.to_owned());
        Ok(json!({}))
    }

    fn schedule(&mut self, id: u64, ms: u32, repeating: bool) {
        let every = Duration::from_millis(ms.into());
        self.timers.push(Timer {
            id,
            due: Instant::now() + every,
            every,
            repeating,
        });
    }

    fn answer_call(&mut self, call: &ServiceCall) -> Answer {
        let parsed = |json: &str| -> Answer {
            serde_json::from_str(json).map_err(|e| PluginRpcError::invalid_params(e.to_string()))
        };
        match call {
            ServiceCall::ApiCall {
                operation,
                params_json,
            }
            | ServiceCall::FilesCall {
                operation,
                params_json,
            }
            | ServiceCall::NetCall {
                operation,
                params_json,
            } => self.serve(operation, &parsed(params_json)?),
            ServiceCall::QuickPick { spec_json } => {
                self.serve("quick_pick.ask", &parsed(spec_json)?)
            }
            ServiceCall::InputBox { spec_json } => self.serve("input_box.ask", &parsed(spec_json)?),
            ServiceCall::DialogShow {
                dialog_id,
                spec_json,
            } => self.present_dialog(dialog_id, &parsed(spec_json)?, false),
            ServiceCall::DialogAsk {
                dialog_id,
                spec_json,
            } => self.present_dialog(dialog_id, &parsed(spec_json)?, true),
            ServiceCall::PanelRender {
                panel_id,
                tree_json,
            } => self.render_panel(panel_id, &parsed(tree_json)?),
            ServiceCall::Notify { text, .. } => {
                eprintln!("notice: {text}");
                Ok(json!({}))
            }
            ServiceCall::SettingGet { id } => {
                let value = locked(&self.settings).get(id).cloned();
                value.ok_or_else(|| refused("not_found", "The setting isn’t set."))
            }
            ServiceCall::SettingSet { id, value_json } => {
                self.set_setting(id, parsed(value_json)?)?;
                Ok(json!({}))
            }
            ServiceCall::Subscribe { event } => self.subscribe(event),
            ServiceCall::TimerSchedule { id, ms, repeating } => {
                self.schedule(*id, *ms, *repeating);
                Ok(json!({}))
            }
            ServiceCall::TimerCancel { id } => {
                self.timers.retain(|timer| timer.id != *id);
                Ok(json!({}))
            }
            ServiceCall::JobCancelled { .. } => Ok(json!(false)),
            ServiceCall::JobBegin { .. }
            | ServiceCall::JobProgress { .. }
            | ServiceCall::EditLock
            | ServiceCall::EditUnlock => Ok(json!({})),
        }
    }
}

impl AnswerCalls for Arc<Mutex<TestHost>> {
    fn answer(&mut self, call: &ServiceCall) -> Result<String, PluginRpcError> {
        locked(self)
            .answer_call(call)
            .map(|value| value.to_string())
    }
}

fn kind_of(operation: &str) -> PopupKind {
    if operation.starts_with("quick_pick.") {
        PopupKind::QuickPick
    } else {
        PopupKind::InputBox
    }
}

fn start_programs(
    manifest: &Manifest,
    package: &Path,
    root: &Path,
    settings: &Arc<Mutex<Map<String, Value>>>,
    waiting: &Arc<Mutex<VecDeque<Waiting>>>,
) -> Result<PluginPrograms, String> {
    let mut downloads =
        PluginProgramDownloads::new(programs_root(root), Arc::new(UreqTransport::new()));
    if !manifest.programs.is_empty() {
        downloads
            .fetch(&manifest.id, manifest, true)
            .map_err(|e| format!("its programs: {e}"))?;
    }
    let (manifest, package) = (manifest.clone(), package.to_path_buf());
    let (data, cache) = (root.join("data"), root.join("cache"));
    let (settings, waiting) = (Arc::clone(settings), Arc::clone(waiting));
    Ok(PluginPrograms::new(
        move |id| {
            (id == manifest.id).then(|| PluginProgramContext {
                manifest: manifest.clone(),
                package_dir: package.clone(),
                data_dir: data.clone(),
                cache_dir: cache.clone(),
                settings: locked(&settings).clone(),
            })
        },
        move |id, run| downloads.file(id, run),
        ProgramConfinement {
            launcher: Arc::new(OsSandbox),
            network_allowed: Arc::new(|| true),
            low_rights_helper: low_rights_helper(),
            refused: Arc::new(|_, why| eprintln!("notice: {why}")),
        },
        |_, line| eprintln!("notice: {line}"),
        move |event| locked(&waiting).push_back(Waiting::Program(event)),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_plugin_protocol::manifest::FileGrantRequest;

    fn asked_folder(id: &str) -> FileGrantRequest {
        FileGrantRequest {
            id: id.to_owned(),
            title: "Folder".to_owned(),
            writable: true,
            reason: "Tests".to_owned(),
        }
    }

    fn host_with_folder(name: &str, folder: &str) -> (TestHost, PathBuf, PathBuf) {
        let root = std::env::temp_dir().join(format!("hk-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let package = root.join("package");
        fs::create_dir_all(&package).unwrap();
        let mut manifest = Manifest {
            id: "com.example.files".to_owned(),
            ..Manifest::default()
        };
        manifest.permissions.files = vec![asked_folder(folder)];
        let host = TestHost::new(&manifest, &package, root.join("run"), None).unwrap();
        (host, root, package)
    }

    #[test]
    fn granted_folders_list_and_read_but_never_lead_outside() {
        let (mut host, root, _) = host_with_folder("harness-files", "vale");
        let granted = root.join("vale");
        fs::create_dir_all(granted.join("styles")).unwrap();
        fs::write(granted.join(".vale.ini"), "StylesPath = styles\n").unwrap();
        fs::write(root.join("secret.txt"), "no").unwrap();
        host.grant("vale", &granted, false).unwrap();
        assert!(host.grant("elsewhere", &granted, false).is_err());

        let listed = host.serve("files.list", &json!({})).unwrap();
        let folder = listed["folders"][0]["folder"].as_str().unwrap().to_owned();
        let entries = host
            .serve("files.list", &json!({ "folder": folder, "path": "" }))
            .unwrap();
        let mut names: Vec<&str> = entries["entries"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["path"].as_str().unwrap())
            .collect();
        names.sort_unstable();
        assert_eq!(names, [".vale.ini", "styles"]);

        let opened = host
            .serve(
                "files.open",
                &json!({ "place": "vale", "path": ".vale.ini" }),
            )
            .unwrap();
        assert_eq!(opened["access"], "read");
        let read = json!({ "file": opened["file"], "encoding": "utf8" });
        let read = host.serve("files.read", &read).unwrap();
        assert_eq!(read["data"], "StylesPath = styles\n");

        for (operation, params) in [
            (
                "files.read",
                json!({ "folder": folder, "path": "../secret.txt" }),
            ),
            (
                "files.open",
                json!({ "place": "vale", "path": "../secret.txt" }),
            ),
            ("files.open", json!({ "place": "elsewhere", "path": "x" })),
        ] {
            assert!(host.serve(operation, &params).is_err(), "{params}");
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn a_granted_folder_never_lets_a_plugin_write_where_code_runs_from() {
        let (mut host, root, package) = host_with_folder("harness-guard", "everything");
        host.grant("everything", &root, true).unwrap();
        let mut write = |place: &str, path: &str| {
            let opened = host.serve("files.open", &json!({ "place": place, "path": path }))?;
            let params = json!({ "file": opened["file"], "data": "x", "encoding": "utf8" });
            host.serve("files.write", &params)
        };

        let refused = write("everything", "package/plugin.wasm").unwrap_err();
        assert_eq!(refused.data.unwrap()["reason"], "user_only");
        assert!(!package.join("plugin.wasm").exists());

        write("everything", "notes.txt").unwrap();
        write("data", "state.json").unwrap();
        assert_eq!(fs::read_to_string(root.join("notes.txt")).unwrap(), "x");
        assert_eq!(
            fs::read_to_string(root.join("run/data/state.json")).unwrap(),
            "x"
        );
        let _ = fs::remove_dir_all(&root);
    }
}
