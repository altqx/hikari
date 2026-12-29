use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, AppContext as _, Global, SharedString};
use hikari_plugin_protocol::grants::{folder_entries, path_inside};
use hikari_plugin_protocol::manifest::FileGrantRequest;
use hikari_plugin_protocol::registry::FolderGrantRecord;
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::ServiceReply;
use hikari_settings::WindowId;
use hikari_shell::{
    FileDialogOutcome, FileDialogRole, FileDialogService, FileFilter, MessageBoxSpec,
    MessageChoice, MessageChoiceRole, OpenFileRequest, OpenFolderRequest, SaveFileRequest,
    all_files_filter,
};
use serde_json::{Value, json};

use crate::processes::{
    PluginCall, answer_plugin, is_waiting, tell_plugins_changed, window_of_work,
};
use crate::quick_input::{ask_in_main_window, withdraw_question};
use crate::runtime::{PluginRuntimeGlobal, RememberedFolder};
use crate::wiring::{manager_for, tr};

const LONGEST_TITLE: usize = 120;
const LONGEST_FILE_NAME: usize = 255;
const MOST_FILTERS: usize = 16;
const LONGEST_EXTENSION: usize = 16;
const PICK_OPTIONS: [&str; 4] = ["title", "save", "name", "filters"];
pub(crate) const CHOOSE_FOLDER: &str = "choose";
const DECLINE_FOLDER: &str = "cancel";

/// The app's side of plugins' files. It holds their handles and knows where they may write.
pub trait PluginFileAccess: 'static {
    /// Returns the handle for a file the plugin may use from now on; `None` when it isn't on.
    fn grant(&self, plugin: &str, path: &Path, writable: bool, cx: &mut App) -> Option<String>;
    fn grant_folder(&self, plugin: &str, path: &Path, writable: bool, cx: &mut App);
    fn check_write(
        &self,
        plugin: &str,
        path: &Path,
        name: &str,
        cx: &mut App,
    ) -> Result<(), PluginRpcError>;
    /// The folder of the trusted Project open in `window`.
    fn project_folder(&self, window: WindowId, cx: &App) -> Option<PathBuf>;
    /// Ends every handle the plugin holds.
    fn revoke(&self, plugin: &str, cx: &mut App);
}

#[derive(Clone)]
pub struct PluginFileAccessHandle(pub Rc<dyn PluginFileAccess>);

impl Global for PluginFileAccessHandle {}

#[derive(Clone, Debug)]
struct Place {
    root: PathBuf,
    writable: bool,
}

type PlaceFound = Box<dyn FnOnce(Result<Place, PluginRpcError>, &mut App)>;

#[derive(Clone, Debug)]
enum Question {
    Folder(FileGrantRequest),
    File {
        title: String,
        save: bool,
        name: String,
        filters: Vec<FileFilter>,
    },
}

struct Chosen {
    path: PathBuf,
    remember: bool,
}

type Answered = Box<dyn FnOnce(Option<Chosen>, &mut App)>;

struct FileAsk {
    id: u64,
    plugin: String,
    question: Question,
    done: Answered,
}

/// Plugins' questions about files, one on the screen at a time, and the folders they have until they stop.
#[derive(Default)]
struct PluginFiles {
    asks: VecDeque<FileAsk>,
    shown: Option<u64>,
    last: u64,
    this_run: HashMap<String, HashMap<String, FolderGrantRecord>>,
}

impl Global for PluginFiles {}

fn refusal(kind: &str, message: impl Into<String>, data: Value) -> PluginRpcError {
    PluginRpcError {
        data: Some(Box::new(data)),
        ..PluginRpcError::refused(kind, message)
    }
}

fn bad_param(pointer: &str, message: impl Into<String>) -> PluginRpcError {
    PluginRpcError {
        data: Some(Box::new(json!({ "pointer": pointer }))),
        ..PluginRpcError::invalid_params(message)
    }
}

fn answer(call: &PluginCall, result: Result<Value, PluginRpcError>, cx: &mut App) {
    let reply = match result {
        Ok(value) => ServiceReply::value(&value),
        Err(error) => ServiceReply::refused(error),
    };
    answer_plugin(call, &reply, cx);
}

/// Serves a `files.*` service. Every answer comes through `call`.
pub(crate) fn serve_files(call: &PluginCall, operation: &str, params: &Value, cx: &mut App) {
    let text = |key: &str| params.get(key).and_then(Value::as_str).map(str::to_owned);
    let call = call.clone();
    if operation == "files.pick" {
        match pick_question(params) {
            Ok(question) => pick(call, question, cx),
            Err(error) => answer(&call, Err(error), cx),
        }
        return;
    }
    if operation == "files.folder" {
        let Some(id) = text("folder") else {
            let error = bad_param("/folder", "needs a folder id");
            return answer(&call, Err(error), cx);
        };
        let plugin = call.plugin().to_owned();
        let done: PlaceFound = Box::new(move |place, cx| {
            let granted = match place {
                Ok(_) => Ok(true),
                Err(error) if declined(&error) => Ok(false),
                Err(error) => Err(error),
            };
            let reply = granted.map(|granted| json!({ "granted": granted }));
            answer(&call, reply, cx);
        });
        return asked_folder(&plugin, &id, done, cx);
    }
    let (Some(name), Some(path)) = (text("place"), text("path")) else {
        let missing = if text("place").is_some() {
            "/path"
        } else {
            "/place"
        };
        let error = bad_param(missing, "needs a place and a path");
        return answer(&call, Err(error), cx);
    };
    let opening = operation == "files.open";
    let plugin = call.plugin().to_owned();
    let done: PlaceFound = Box::new(move |place, cx| match place {
        Ok(place) if opening => open(call, place, path, cx),
        Ok(place) => list(call, place, path, cx),
        Err(error) => answer(&call, Err(error), cx),
    });
    find_place(&plugin, &name, done, cx);
}

fn declined(error: &PluginRpcError) -> bool {
    let data = error.data.as_deref();
    data.is_some_and(|data| data["reason"] == "declined")
}

fn extension_of(pattern: &str) -> Option<&str> {
    if pattern == "*" {
        return Some("*");
    }
    let extension = pattern.strip_prefix("*.")?;
    let good = (1..=LONGEST_EXTENSION).contains(&extension.len())
        && extension
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"_+-".contains(&b));
    good.then_some(extension)
}

fn filters_of(filters: Option<&Value>) -> Result<Vec<FileFilter>, PluginRpcError> {
    let Some(filters) = filters else {
        return Ok(Vec::new());
    };
    let list = filters.as_array().filter(|list| list.len() <= MOST_FILTERS);
    let list = list.ok_or_else(|| {
        bad_param(
            "/filters",
            "filters must be a list of at most 16 {name, patterns}",
        )
    })?;
    let filter_of = |(at, filter): (usize, &Value)| {
        let name = filter["name"]
            .as_str()
            .filter(|name| (1..=LONGEST_TITLE).contains(&name.len()))
            .ok_or_else(|| {
                bad_param(
                    &format!("/filters/{at}/name"),
                    "each filter needs a name of at most 120 bytes",
                )
            })?;
        let patterns_at = format!("/filters/{at}/patterns");
        let patterns = filter["patterns"]
            .as_array()
            .filter(|patterns| (1..=MOST_FILTERS).contains(&patterns.len()))
            .ok_or_else(|| bad_param(&patterns_at, "each filter needs 1 to 16 patterns"))?;
        let extensions: Option<Vec<String>> = patterns
            .iter()
            .map(|pattern| extension_of(pattern.as_str()?).map(str::to_owned))
            .collect();
        let extensions =
            extensions.ok_or_else(|| bad_param(&patterns_at, "a pattern is * or *.extension"))?;
        Ok(FileFilter::new(name.to_owned(), extensions))
    };
    list.iter().enumerate().map(filter_of).collect()
}

fn pick_question(params: &Value) -> Result<Question, PluginRpcError> {
    let options = params
        .as_object()
        .ok_or_else(|| bad_param("", "the parameters must be a table"))?;
    if let Some(unknown) = options
        .keys()
        .find(|key| !PICK_OPTIONS.contains(&key.as_str()))
    {
        let message = format!("“{unknown}” isn't an option of files.pick");
        return Err(bad_param(&format!("/{unknown}"), message));
    }
    let save = match options.get("save") {
        None => false,
        Some(save) => save
            .as_bool()
            .ok_or_else(|| bad_param("/save", "save must be true or false"))?,
    };
    let title = match options.get("title") {
        None => "",
        Some(title) => title
            .as_str()
            .filter(|title| title.len() <= LONGEST_TITLE)
            .ok_or_else(|| bad_param("/title", "the title must be text of at most 120 bytes"))?,
    };
    let name = match options.get("name") {
        None => "",
        Some(name) => name
            .as_str()
            .filter(|name| name.len() <= LONGEST_FILE_NAME && !name.contains(['/', '\\']))
            .ok_or_else(|| bad_param("/name", "the name must be a file name without folders"))?,
    };
    Ok(Question::File {
        title: title.to_owned(),
        save,
        name: name.to_owned(),
        filters: filters_of(options.get("filters"))?,
    })
}

fn pick(call: PluginCall, question: Question, cx: &mut App) {
    let writable = matches!(question, Question::File { save: true, .. });
    let plugin = call.plugin().to_owned();
    let done = move |chosen: Option<Chosen>, cx: &mut App| {
        let picked = match chosen {
            Some(chosen) => grant(call.plugin(), &chosen.path, None, writable, cx),
            None => Ok(json!({})),
        };
        answer(&call, picked, cx);
    };
    ask(&plugin, question, Box::new(done), cx);
}

fn file_name(path: &Path) -> String {
    let name = path.file_name().unwrap_or(path.as_os_str());
    name.to_string_lossy().into_owned()
}

fn access(cx: &App) -> Result<Rc<dyn PluginFileAccess>, PluginRpcError> {
    let handle = cx.try_global::<PluginFileAccessHandle>();
    let handle = handle
        .ok_or_else(|| PluginRpcError::refused("unavailable", "files are not available here"))?;
    Ok(Rc::clone(&handle.0))
}

/// Gives the plugin a handle to `path`. A file it may not change is granted for reading only.
fn grant(
    plugin: &str,
    path: &Path,
    name: Option<String>,
    writable: bool,
    cx: &mut App,
) -> Result<Value, PluginRpcError> {
    let access = access(cx)?;
    let name = name.unwrap_or_else(|| file_name(path));
    let mut writable = writable;
    if writable && let Err(refused) = access.check_write(plugin, path, &name, cx) {
        if !path.is_file() {
            return Err(refused);
        }
        writable = false;
    }
    let file = access
        .grant(plugin, path, writable, cx)
        .ok_or_else(|| PluginRpcError::refused("unavailable", "Plugin is not running."))?;
    let access = if writable { "write" } else { "read" };
    Ok(json!({ "file": file, "name": name, "access": access }))
}

/// Gives the plugin a file the user dropped on its panel, for reading.
pub(crate) fn grant_dropped(plugin: &str, path: &Path, cx: &mut App) -> Option<Value> {
    if !path.is_file() {
        return None;
    }
    grant(plugin, path, None, false, cx).ok()
}

fn find_place(plugin: &str, name: &str, done: PlaceFound, cx: &mut App) {
    let found = match name {
        "project" => access(cx).and_then(|access| {
            let root = access
                .project_folder(window_of_work(plugin, cx), cx)
                .ok_or_else(|| {
                    let data = json!({ "place": "project" });
                    refusal("not_found", "no trusted project is open", data)
                })?;
            Ok(Place {
                root,
                writable: true,
            })
        }),
        "data" | "cache" => own_folder(plugin, name, cx),
        _ => return asked_folder(plugin, name, done, cx),
    };
    done(found, cx);
}

fn own_folder(plugin: &str, name: &str, cx: &App) -> Result<Place, PluginRpcError> {
    let manager = cx.try_global::<PluginRuntimeGlobal>().map(manager_for);
    let installer = manager.as_ref().and_then(|manager| manager.installer());
    let installer = installer.ok_or_else(|| {
        PluginRpcError::refused("unavailable", "the plugin folders are not available here")
    })?;
    let root = match name {
        "data" => installer.data_folder(plugin),
        _ => installer.cache_folder(plugin),
    };
    std::fs::create_dir_all(&root).map_err(|_| {
        let message = format!("HikariSub can't make the plugin's {name} folder");
        PluginRpcError::refused("refused", message).with_reason("not_written")
    })?;
    Ok(Place {
        root,
        writable: true,
    })
}

fn granted_folder(plugin: &str, id: &str, cx: &mut App) -> Option<FolderGrantRecord> {
    let files = cx.default_global::<PluginFiles>();
    if let Some(granted) = files.this_run.get(plugin).and_then(|run| run.get(id)) {
        return Some(granted.clone());
    }
    cx.try_global::<PluginRuntimeGlobal>()?.with_state(|st| {
        let folders = &st.plugins.get(plugin)?.remembered_folders;
        let folder = folders.iter().find(|folder| folder.handle == id)?;
        Some(FolderGrantRecord {
            path: folder.path.to_string_lossy().into_owned(),
            writable: folder.writable,
        })
    })
}

pub(crate) fn hold_granted_folders(plugin: &str, cx: &mut App) {
    let plugin = plugin.to_owned();
    cx.defer(move |cx| {
        let Ok(access) = access(cx) else {
            return;
        };
        let requests = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
            rt.with_state(|st| Some(st.plugins.get(&plugin)?.manifest.permissions.files.clone()))
        });
        for request in requests.unwrap_or_default() {
            let Some(granted) = granted_folder(&plugin, &request.id, cx) else {
                continue;
            };
            let root = Path::new(&granted.path);
            if root.is_dir() {
                access.grant_folder(&plugin, root, granted.writable && request.writable, cx);
            }
        }
    });
}

fn asked_folder(plugin: &str, id: &str, done: PlaceFound, cx: &mut App) {
    let request = cx.try_global::<PluginRuntimeGlobal>().and_then(|rt| {
        rt.with_state(|st| {
            let requests = &st.plugins.get(plugin)?.manifest.permissions.files;
            requests.iter().find(|request| request.id == id).cloned()
        })
    });
    let Some(request) = request else {
        let message = format!("“{id}” isn't a folder in hikari-plugin.json");
        let error = refusal("not_granted", message, json!({ "folder": id }));
        return done(Err(error), cx);
    };
    if let Some(granted) = granted_folder(plugin, id, cx) {
        let root = PathBuf::from(&granted.path);
        if root.is_dir() {
            let writable = granted.writable && request.writable;
            return done(Ok(Place { root, writable }), cx);
        }
    }
    let question = Question::Folder(request.clone());
    let asking = plugin.to_owned();
    let answered = move |chosen: Option<Chosen>, cx: &mut App| {
        let Some(chosen) = chosen else {
            let message = format!("no folder was chosen for “{}”", request.title);
            let data = json!({ "folder": request.id, "reason": "declined" });
            return done(Err(refusal("not_granted", message, data)), cx);
        };
        let place = Place {
            root: chosen.path,
            writable: request.writable,
        };
        keep_folder(&asking, &request.id, &place, chosen.remember, cx);
        done(Ok(place), cx);
    };
    ask(plugin, question, Box::new(answered), cx);
}

fn keep_folder(plugin: &str, id: &str, place: &Place, remember: bool, cx: &mut App) {
    let record = FolderGrantRecord {
        path: place.root.to_string_lossy().into_owned(),
        writable: place.writable,
    };
    let rt = cx.try_global::<PluginRuntimeGlobal>().cloned();
    let remembered = remember
        && rt.as_ref().is_some_and(|rt| {
            let manager = manager_for(rt);
            let installer = manager.installer();
            installer.is_some_and(|installer| {
                installer
                    .set_grant(plugin, id, Some(record.clone()))
                    .is_ok()
            })
        });
    if !remembered {
        let files = cx.default_global::<PluginFiles>();
        let run = files.this_run.entry(plugin.to_owned()).or_default();
        run.insert(id.to_owned(), record);
        return;
    }
    if let Some(rt) = rt {
        rt.with_state_mut(|st, _| {
            let Some(known) = st.plugins.get_mut(plugin) else {
                return;
            };
            known.remembered_folders.retain(|f| f.handle != id);
            known.remembered_folders.push(RememberedFolder {
                handle: id.to_owned(),
                path: place.root.clone(),
                writable: place.writable,
            });
        });
    }
    tell_plugins_changed(cx);
}

fn not_granted(path: &str) -> impl Fn(String) -> PluginRpcError {
    let data = json!({ "path": path });
    move |message| refusal("not_granted", message, data.clone())
}

/// Answers `call` with what `look` finds on the disk, unless its plugin ends first.
fn look_up<T: Send + 'static>(
    call: PluginCall,
    look: impl FnOnce() -> Result<T, PluginRpcError> + Send + 'static,
    then: impl FnOnce(&PluginCall, T, &mut App) -> Result<Value, PluginRpcError> + 'static,
    cx: &mut App,
) {
    let looked = cx.background_spawn(async move { look() });
    cx.spawn(async move |cx| {
        let looked = looked.await;
        cx.update(|cx| {
            if is_waiting(&call, cx) {
                let result = looked.and_then(|found| then(&call, found, cx));
                answer(&call, result, cx);
            }
        });
    })
    .detach();
}

fn open(call: PluginCall, place: Place, path: String, cx: &mut App) {
    if path.is_empty() {
        let error = bad_param("/path", "name a file inside the folder");
        return answer(&call, Err(error), cx);
    }
    let writable = place.writable;
    let asked = path.clone();
    let look = move || {
        let real = path_inside(&place.root, &asked).map_err(not_granted(&asked))?;
        if real.is_dir() {
            let message = format!("“{asked}” is a folder");
            return Err(PluginRpcError::refused("refused", message).with_reason("folder"));
        }
        Ok(real)
    };
    let then = move |call: &PluginCall, real: PathBuf, cx: &mut App| {
        let granted = grant(call.plugin(), &real, Some(path), writable, cx)?;
        if let Some(folder) = real.parent().filter(|_| writable) {
            let _ = std::fs::create_dir_all(folder);
        }
        Ok(granted)
    };
    look_up(call, look, then, cx);
}

fn list(call: PluginCall, place: Place, path: String, cx: &mut App) {
    let look = move || {
        let real = path_inside(&place.root, &path).map_err(not_granted(&path))?;
        folder_entries(&place.root, &real).ok_or_else(|| {
            let message = format!("“{path}” isn't a folder");
            refusal("not_found", message, json!({ "path": path }))
        })
    };
    look_up(
        call,
        look,
        |_, listed, _| {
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
        },
        cx,
    );
}

fn ask(plugin: &str, question: Question, done: Answered, cx: &mut App) {
    let files = cx.default_global::<PluginFiles>();
    files.last += 1;
    files.asks.push_back(FileAsk {
        id: files.last,
        plugin: plugin.to_owned(),
        question,
        done,
    });
    show_next(cx);
}

fn show_next(cx: &mut App) {
    let files = cx.default_global::<PluginFiles>();
    if files.shown.is_some() {
        return;
    }
    let Some(next) = files.asks.front() else {
        return;
    };
    let id = next.id;
    files.shown = Some(id);
    cx.defer(move |cx| show(id, cx));
}

fn show(id: u64, cx: &mut App) {
    let files = cx.default_global::<PluginFiles>();
    let Some(ask) = files.asks.iter().find(|ask| ask.id == id) else {
        return;
    };
    let (plugin, question) = (ask.plugin.clone(), ask.question.clone());
    let name = plugin_name(&plugin, cx);
    match question {
        Question::Folder(request) => {
            let spec = folder_question(&name, &request, cx);
            let asked = ask_in_main_window(id, spec, cx);
            if !asked {
                settle(id, None, cx);
            }
        }
        Question::File {
            title,
            save,
            name: file,
            filters,
        } => pick_file(
            id,
            &file_title(&name, &title, save, cx),
            save,
            file,
            filters,
            cx,
        ),
    }
}

fn plugin_name(plugin: &str, cx: &App) -> String {
    let known = cx
        .try_global::<PluginRuntimeGlobal>()
        .and_then(|rt| rt.with_state(|st| st.plugins.get(plugin).map(|known| known.name.clone())));
    known.unwrap_or_else(|| plugin.to_owned())
}

fn folder_question(plugin: &str, request: &FileGrantRequest, cx: &App) -> MessageBoxSpec {
    let question = if request.writable {
        "plugins-asks-for-a-folder-to-308d051e"
    } else {
        "plugins-asks-for-a-folder-to-b7bd0b0f"
    };
    let name = || ("arg1", plugin.to_owned());
    MessageBoxSpec {
        title: plugin.to_owned(),
        text: tr(cx, question, &[name(), ("arg2", request.title.clone())]),
        detail: Some(request.reason.clone()).filter(|reason| !reason.is_empty()),
        dont_ask: true,
        dont_ask_text: Some(tr(cx, "plugins-remember-this-folder-for", &[name()])),
        dont_ask_checked: true,
        choices: vec![
            MessageChoice::new(
                CHOOSE_FOLDER,
                tr(cx, "plugins-choose-folder", &[]),
                MessageChoiceRole::Accept,
                true,
            ),
            MessageChoice::new(
                DECLINE_FOLDER,
                tr(cx, "plugins-cancel", &[]),
                MessageChoiceRole::Reject,
                false,
            ),
        ],
        ..Default::default()
    }
}

/// The user answered the question before a folder dialog, or its window closed.
pub(crate) fn folder_question_answered(id: u64, choice: &str, remember: bool, cx: &mut App) {
    let files = cx.default_global::<PluginFiles>();
    let ask = files.asks.iter().find(|ask| ask.id == id);
    let Some(Question::Folder(request)) = ask.map(|ask| ask.question.clone()) else {
        return;
    };
    let plugin = ask.map(|ask| ask.plugin.clone()).unwrap_or_default();
    if choice != CHOOSE_FOLDER {
        return settle(id, None, cx);
    }
    let Some(backend) = file_dialogs(cx) else {
        return settle(id, None, cx);
    };
    let title = named_title(&plugin_name(&plugin, cx), &request.title);
    let folders = OpenFolderRequest {
        role: FileDialogRole::Custom("pluginFolder"),
        prompt_ftl: Cow::Borrowed("plugins-choose-folder"),
        multiple: false,
        initial_dir: None,
    };
    let done = Box::new(move |outcome, cx: &mut App| {
        let chosen = first_path(outcome).map(|path| Chosen { path, remember });
        settle(id, chosen, cx);
    });
    backend.open_folders(folders, PathBuf::new(), title.into(), cx, done);
}

fn file_dialogs(cx: &App) -> Option<Arc<dyn hikari_shell::FileDialogBackend>> {
    let service = cx.try_global::<FileDialogService>()?;
    Some(Arc::clone(service.backend()))
}

fn first_path(outcome: FileDialogOutcome) -> Option<PathBuf> {
    match outcome {
        FileDialogOutcome::Selected(paths) => paths.into_iter().next(),
        FileDialogOutcome::Cancelled | FileDialogOutcome::Error(_) => None,
    }
}

fn named_title(plugin: &str, title: &str) -> String {
    format!("{plugin}: {title}")
}

fn file_title(plugin: &str, title: &str, save: bool, cx: &App) -> SharedString {
    let name = [("arg1", plugin.to_owned())];
    let title = match (title.is_empty(), save) {
        (false, _) => named_title(plugin, title),
        (true, true) => tr(cx, "plugins-save-a-file", &name),
        (true, false) => tr(cx, "plugins-choose-a-file", &name),
    };
    title.into()
}

fn pick_file(
    id: u64,
    title: &SharedString,
    save: bool,
    name: String,
    mut filters: Vec<FileFilter>,
    cx: &mut App,
) {
    let Some(backend) = file_dialogs(cx) else {
        return settle(id, None, cx);
    };
    filters.push(all_files_filter());
    let role = FileDialogRole::Custom("pluginFile");
    let done = Box::new(move |outcome, cx: &mut App| {
        let chosen = first_path(outcome).map(|path| Chosen {
            path,
            remember: false,
        });
        settle(id, chosen, cx);
    });
    if save {
        let request = SaveFileRequest {
            role,
            prompt_ftl: Cow::Borrowed("plugins-save-a-file"),
            filters,
            suggested_name: Some(name).filter(|name| !name.is_empty()),
            default_extension: None,
            initial_dir: None,
        };
        backend.save_file(request, PathBuf::new(), title.clone(), cx, done);
        return;
    }
    let request = OpenFileRequest {
        role,
        prompt_ftl: Cow::Borrowed("plugins-choose-a-file"),
        filters,
        multiple: false,
        initial_dir: None,
    };
    backend.open_files(request, PathBuf::new(), title.clone(), cx, done);
}

/// Ends the question `id`. A dialog that outlives its plugin ends here too and finds nothing to answer.
fn settle(id: u64, chosen: Option<Chosen>, cx: &mut App) {
    let files = cx.default_global::<PluginFiles>();
    let at = files.asks.iter().position(|ask| ask.id == id);
    let Some(ask) = at.and_then(|at| files.asks.remove(at)) else {
        return;
    };
    files.shown.take_if(|shown| *shown == id);
    (ask.done)(chosen, cx);
    show_next(cx);
}

/// Takes a remembered folder back from a plugin, also while it runs. All its file handles end, as in
/// qt-final, and it asks again the next time it needs the folder.
pub fn forget_plugin_folder(plugin: &str, folder: &str, cx: &mut App) -> Result<(), String> {
    let files = cx.default_global::<PluginFiles>();
    files.this_run.remove(plugin);
    let rt = cx.try_global::<PluginRuntimeGlobal>().cloned();
    let forgotten = rt.map_or(Ok(()), |rt| {
        rt.with_state_mut(|st, _| st.forget_folder(plugin, folder));
        let manager = manager_for(&rt);
        let installer = manager.installer();
        installer.map_or(Ok(()), |installer| {
            installer.set_grant(plugin, folder, None)
        })
    });
    if let Ok(access) = access(cx) {
        access.revoke(plugin, cx);
    }
    tell_plugins_changed(cx);
    forgotten
}

/// Ends a stopped plugin's questions and the folders it had for this run.
pub(crate) fn forget_files(plugin: &str, cx: &mut App) {
    let files = cx.default_global::<PluginFiles>();
    files.asks.retain(|ask| ask.plugin != plugin);
    files.this_run.remove(plugin);
    let shown = files.shown;
    let gone = shown.filter(|id| files.asks.iter().all(|ask| ask.id != *id));
    if let Some(id) = gone {
        files.shown = None;
        withdraw_question(id, cx);
    }
    show_next(cx);
}
