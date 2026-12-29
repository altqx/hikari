use std::collections::{HashSet, VecDeque};
use std::slice::from_ref;

use hikari_automation::{
    AskedFile, AutoloadPlan, DocumentScripts, FolderListing, LoadPermission, ScriptApprovals,
    WindowProject, WindowScripts, document_scripts_value, folder_holding, include_folders_for,
    plan_autoload, project_autoload_folder, project_include_folder, script_files_under,
    script_in_folder, script_info_script_paths, script_info_with_script,
    set_document_scripts_value,
};
use hikari_document::Command;
use hikari_shell::{OpenProject, ProjectsHandle};

use super::*;

const WINDOWS: bool = cfg!(windows);
const MAX_INCLUDE_FILES: usize = 500;

/// Asks the user whether scripts that aren't approved yet may run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScriptQuestion {
    pub id: u64,
    pub window: WindowId,
    pub about: AskedAbout,
    /// The files belong to an open Project, which remembers what the user allows.
    pub in_project: bool,
    pub files: Vec<AskedFile>,
}

/// Where the files of a [`ScriptQuestion`] come from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AskedAbout {
    Project,
    SubtitleFile,
    /// Files this script loads.
    NeededBy(String),
}

impl ScriptQuestion {
    fn new(window: WindowId, about: AskedAbout, files: Vec<AskedFile>) -> Self {
        Self {
            id: 0,
            window,
            in_project: about == AskedAbout::Project,
            about,
            files,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ScriptAnswer {
    DontLoad,
    /// A Project's scripts are remembered; a subtitle file's run until the app closes.
    Load,
    AlwaysLoad,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Then {
    AddPicked(String),
    RunLast,
}

struct Asked {
    question: ScriptQuestion,
    document: Option<String>,
    then: Vec<Then>,
}

struct Header {
    document: String,
    folder: String,
    value: String,
}

type ProjectRoots = Arc<Mutex<Vec<String>>>;

/// Which scripts the open Projects and subtitle files list, and what the user let in.
pub(super) struct Listed {
    approvals: Arc<Mutex<ScriptApprovals>>,
    trusted_roots: ProjectRoots,
    base: Vec<String>,
    plan: AutoloadPlan,
    started: bool,
    pub(super) document: DocumentScripts,
    read_headers: HashSet<String>,
    /// The files the user declined, by the subtitle file that names them.
    declined: HashSet<(String, AskedFile)>,
    reported_clashes: HashSet<String>,
    asked_projects: BTreeMap<WindowId, PathBuf>,
    questions: VecDeque<Asked>,
    next_id: u64,
    run_when_loaded: Option<(String, CommandCaller)>,
    refused: BTreeMap<String, Vec<AskedFile>>,
    started_by_api: HashSet<String>,
}

fn locked<T>(shared: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    shared.lock().unwrap_or_else(PoisonError::into_inner)
}

fn script_names(folder: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_file()))
        .filter_map(|e| e.file_name().into_string().ok())
        .collect();
    names.sort();
    names
}

fn text(path: &Path) -> String {
    path.to_string_lossy().into_owned()
}

/// The window whose open Project holds the file at `path`.
fn project_window(path: &str, behind_drive: Option<BehindDrive>, cx: &App) -> Option<WindowId> {
    let (windows, roots): (Vec<_>, Vec<_>) = open_projects(cx)
        .into_iter()
        .map(|(window, project)| (window, text(&project.root)))
        .unzip();
    folder_holding(path, &roots, WINDOWS, behind_drive).map(|at| windows[at])
}

fn open_projects(cx: &App) -> Vec<(WindowId, OpenProject)> {
    let Some(projects) = cx.try_global::<ProjectsHandle>() else {
        return Vec::new();
    };
    let mut open: Vec<_> = projects
        .0
        .read(cx)
        .projects()
        .map(|(window, project)| (window, project.clone()))
        .collect();
    open.sort_by_key(|(window, _)| window.0);
    open
}

impl AutomationRuntimeConfig {
    fn listings(&self) -> Vec<FolderListing> {
        self.folders()
            .autoload
            .into_iter()
            .map(|folder| {
                let names = script_names(&folder);
                (folder, names)
            })
            .collect()
    }
}

impl Listed {
    /// Makes `manager` load every script through the approvals.
    pub(super) fn new(config: &AutomationRuntimeConfig, manager: &mut AutomationManager) -> Self {
        let folders = config.folders();
        let behind_drive = config.behind_drive;
        let own_folders = [folders.autoload, folders.include.clone()].concat();
        let approvals = Arc::new(Mutex::new(ScriptApprovals::new(own_folders, behind_drive)));
        let trusted_roots = ProjectRoots::default();
        let rule = Arc::clone(&approvals);
        manager.set_permission_for(Arc::new(move |script| locked(&rule).permission(script)));
        let roots = Arc::clone(&trusted_roots);
        manager.set_includes_for(Arc::new(move |script| {
            let roots = locked(&roots).clone();
            include_folders_for(script, &folders.include, &roots, WINDOWS, behind_drive).join("\n")
        }));
        Self {
            approvals,
            trusted_roots,
            base: Vec::new(),
            plan: AutoloadPlan::default(),
            started: false,
            document: DocumentScripts::default(),
            read_headers: HashSet::new(),
            declined: HashSet::new(),
            reported_clashes: HashSet::new(),
            asked_projects: BTreeMap::new(),
            questions: VecDeque::new(),
            next_id: 1,
            run_when_loaded: None,
            refused: BTreeMap::new(),
            started_by_api: HashSet::new(),
        }
    }

    fn may_load(&self, script: &str) -> bool {
        locked(&self.approvals).permission(script) != LoadPermission::Refused
    }

    pub(super) fn approve_once(&self, script: &str, text: &[u8]) {
        locked(&self.approvals).approve_once(script, text);
    }

    pub(super) fn end_approval(&self) {
        locked(&self.approvals).end_approval();
    }

    fn to_ask(&self, scripts: &[String]) -> Vec<AskedFile> {
        locked(&self.approvals).to_ask(scripts)
    }
}

impl AutomationRuntime {
    /// The question the user has to answer now.
    pub fn question(&self) -> Option<&ScriptQuestion> {
        self.listed.questions.front().map(|asked| &asked.question)
    }

    /// The autoload scripts of `window`'s untrusted Project; they don't load.
    pub fn locked_scripts(&self, window: WindowId) -> &[String] {
        let locked = self.listed.plan.locked.get(&(window.0 as i32));
        locked.map_or(&[], Vec::as_slice)
    }

    /// Whether `window` shows `script`: a Project's scripts show only in the windows it is open in.
    pub fn shown_in(&self, script: &str, window: WindowId) -> bool {
        let has = |list: &[String]| list.iter().any(|path| path == script);
        if !has(&self.listed.plan.load) {
            return true;
        }
        let shown = self.listed.plan.shown.get(&(window.0 as i32));
        has(shown.unwrap_or(&self.listed.base))
    }

    /// `window`'s trusted Project scripts that the user hasn't let in yet.
    pub fn unapproved_scripts(&self, window: WindowId, cx: &App) -> Vec<String> {
        let shown = self.listed.plan.shown.get(&(window.0 as i32));
        let mut scripts = shown.cloned().unwrap_or_default();
        scripts.retain(|script| {
            self.manager.host(script).is_none() && self.autoload_enabled(script, cx)
        });
        scripts
    }

    /// Whether `script` autoloads from `window`'s Project or from the user's folders; `None` without
    /// a Project.
    pub fn is_project_script(&self, script: &str, window: WindowId, cx: &App) -> Option<bool> {
        let shown = self.listed.plan.shown.get(&(window.0 as i32))?;
        if !shown.iter().any(|path| path == script) {
            return None;
        }
        let root = text(
            &cx.try_global::<ProjectsHandle>()?
                .0
                .read(cx)
                .project(window)?
                .root,
        );
        let folder = project_autoload_folder(&root, WINDOWS);
        Some(script_in_folder(script, &folder, WINDOWS))
    }

    pub fn ask_about_projects_again(&mut self, cx: &mut Context<Self>) {
        self.listed.asked_projects.clear();
        self.ask_about_projects(cx);
        cx.notify();
    }

    pub fn autoload_paths(&self) -> Vec<String> {
        self.listed.plan.load.clone()
    }

    pub(super) fn plan(&mut self, cx: &App) {
        let projects = open_projects(cx);
        *locked(&self.listed.trusted_roots) = projects
            .iter()
            .filter(|(_, project)| project.trusted)
            .map(|(_, project)| text(&project.root))
            .collect();
        let windows: Vec<WindowScripts> = projects
            .into_iter()
            .map(|(window, project)| {
                let root = text(&project.root);
                WindowScripts {
                    window: window.0 as i32,
                    project_names: script_names(&project_autoload_folder(&root, WINDOWS)),
                    project: WindowProject {
                        root,
                        trusted: project.trusted,
                    },
                }
            })
            .collect();
        let base = self.config.listings();
        self.listed.base = choose_autoload_scripts(&base, WINDOWS);
        self.listed.plan = plan_autoload(&base, &windows, WINDOWS);
        self.read_trust(cx);
    }

    fn read_trust(&self, cx: &App) {
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.read(cx)) else {
            return;
        };
        let mut approvals = locked(&self.listed.approvals);
        approvals.trusted_folders = settings.list(ids::TRUST_FOLDERS, WindowId(0));
        let saved = settings.list(ids::TRUST_SCRIPTS, WindowId(0));
        approvals.set_saved(
            saved
                .iter()
                .filter_map(|entry| entry.split_whitespace().next())
                .map(str::to_owned),
        );
    }

    fn enabled_autoload(&self, cx: &App) -> Vec<String> {
        let mut scripts = self.listed.plan.load.clone();
        scripts.retain(|script| self.autoload_enabled(script, cx));
        scripts
    }

    pub fn autoload(&mut self, cx: &mut Context<Self>) {
        self.plan(cx);
        self.listed.started = true;
        self.manager.load(BUILTIN_KARAOKE_TEMPLATER);
        for script in self.enabled_autoload(cx) {
            self.manager.load(&script);
        }
        self.ask_about_projects(cx);
        self.refresh(cx);
    }

    /// Loads the scripts of a Project that opened or became trusted, and drops a closed one's.
    pub fn projects_changed(&mut self, cx: &mut Context<Self>) {
        let before = std::mem::take(&mut self.listed.plan.load);
        self.plan(cx);
        if !self.listed.started {
            return;
        }
        for script in before {
            let running = self.running_macro().is_some_and(|(path, _)| path == script);
            if !self.listed.plan.load.contains(&script) && !running {
                self.manager.unload(&script);
            }
        }
        for script in self.enabled_autoload(cx) {
            self.manager.load(&script);
        }
        self.ask_about_projects(cx);
        self.refresh(cx);
    }

    /// Loads the autoload folders again. For an API caller new and changed scripts stay out, since
    /// the user hasn't let them run.
    pub fn reload_autoload(&mut self, caller: CommandCaller, cx: &mut Context<Self>) {
        if self.running() {
            return;
        }
        self.plan(cx);
        let builtin = BUILTIN_KARAOKE_TEMPLATER;
        if !self.manager.reload(builtin) && self.manager.host(builtin).is_none() {
            self.manager.load(builtin);
        }
        let mut left_out = Vec::new();
        for script in self.enabled_autoload(cx) {
            self.note_caller(&script, caller);
            if caller == CommandCaller::Api && !self.may_run_for_api(&script) {
                left_out.push(script_file_name(&script).to_owned());
            } else {
                self.load_or_reload(&script);
            }
        }
        if !left_out.is_empty() {
            cx.emit(AutomationRuntimeEvent::Notice(MacroNotice {
                title: tr(cx, "automation-automation"),
                text: tr_args(
                    cx,
                    "automation-new-or-changed-scripts-not-loaded",
                    &[("arg1", left_out.join(", "))],
                ),
                ..MacroNotice::default()
            }));
        }
        if caller == CommandCaller::User {
            self.listed.asked_projects.clear();
            self.ask_about_projects(cx);
        }
        self.refresh(cx);
    }

    /// Remembers who loads or runs `script`: only the user is asked about the files it needs.
    pub(super) fn note_caller(&mut self, script: &str, caller: CommandCaller) {
        if caller == CommandCaller::Api {
            self.listed.started_by_api.insert(script.to_owned());
        } else {
            self.listed.started_by_api.remove(script);
        }
    }

    pub(super) fn file_refused(&mut self, script: &str, file: AskedFile) {
        let files = self.listed.refused.entry(script.to_owned()).or_default();
        if !files.contains(&file) {
            files.push(file);
        }
    }

    /// Asks about the files `script` was refused, once it failed for the user.
    pub(super) fn ended(&mut self, script: &str, failed: bool, cx: &mut Context<Self>) {
        let files = self.listed.refused.remove(script).unwrap_or_default();
        self.manager.reload_ended(script, !files.is_empty());
        if !failed || self.listed.started_by_api.contains(script) {
            return;
        }
        let project = files
            .first()
            .and_then(|file| project_window(&file.path, self.config.behind_drive, cx));
        let window = project.unwrap_or_else(|| active_settings_window(cx));
        let about = ScriptQuestion {
            in_project: project.is_some(),
            ..ScriptQuestion::new(window, AskedAbout::NeededBy(script.to_owned()), files)
        };
        if about.files.is_empty() {
            return;
        }
        let waiting = &mut self.listed.run_when_loaded;
        let runs_after = waiting.take_if(|(waiting, _)| waiting == script);
        self.ask(about, None, cx);
        if let Some(asked) = self.listed.questions.back_mut() {
            asked.then.extend(runs_after.map(|_| Then::RunLast));
        }
    }

    fn load_or_reload(&mut self, script: &str) {
        if self.manager.host(script).is_some() {
            self.manager.reload(script);
        } else {
            self.manager.load(script);
        }
    }

    /// Asks once per Project opened, about every script and include file that isn't approved.
    fn ask_about_projects(&mut self, cx: &mut Context<Self>) {
        let projects = open_projects(cx);
        self.listed
            .asked_projects
            .retain(|window, root| projects.iter().any(|(w, p)| w == window && p.root == *root));
        for (window, project) in projects {
            if !project.trusted || self.listed.asked_projects.contains_key(&window) {
                continue;
            }
            let root = text(&project.root);
            self.listed.asked_projects.insert(window, project.root);
            let autoload = project_autoload_folder(&root, WINDOWS);
            let mut files = self.enabled_autoload(cx);
            files.retain(|script| script_in_folder(script, &autoload, WINDOWS));
            if files.is_empty() {
                continue;
            }
            let include = project_include_folder(&root, WINDOWS);
            files.extend(script_files_under(Path::new(&include), MAX_INCLUDE_FILES));
            let modules = script_files_under(Path::new(&autoload), MAX_INCLUDE_FILES);
            files.extend(
                modules
                    .into_iter()
                    .filter(|file| Path::new(file).parent() != Some(Path::new(&autoload))),
            );
            let files = self.listed.to_ask(&files);
            let about = ScriptQuestion::new(window, AskedAbout::Project, files);
            self.ask(about, None, cx);
        }
    }

    fn ask(&mut self, about: ScriptQuestion, document: Option<String>, cx: &mut Context<Self>) {
        if about.files.is_empty() {
            return;
        }
        let id = self.listed.next_id;
        self.listed.next_id += 1;
        self.listed.questions.push_back(Asked {
            question: ScriptQuestion { id, ..about },
            document,
            then: Vec::new(),
        });
        if self.listed.questions.len() == 1 {
            cx.emit(AutomationRuntimeEvent::Ask);
        }
    }

    /// Answers the question shown now; an answer to another one is ignored.
    pub fn answer_question(&mut self, id: u64, answer: ScriptAnswer, cx: &mut Context<Self>) {
        if self.question().is_none_or(|question| question.id != id) {
            return;
        }
        let Some(asked) = self.listed.questions.pop_front() else {
            return;
        };
        let more_waited = !self.listed.questions.is_empty();
        let files = &asked.question.files;
        if answer == ScriptAnswer::DontLoad {
            let document = asked.document.clone().unwrap_or_default();
            let declined = files.iter().map(|file| (document.clone(), file.clone()));
            self.listed.declined.extend(declined);
        } else {
            locked(&self.listed.approvals).approve_for_session(files);
            if asked.question.in_project || answer == ScriptAnswer::AlwaysLoad {
                self.remember(files, cx);
            }
            for file in files {
                if self.manager.host(&file.path).is_some() {
                    self.manager.reload(&file.path);
                }
            }
            for script in self.enabled_autoload(cx) {
                self.manager.load(&script);
            }
            match &asked.question.about {
                AskedAbout::NeededBy(script) => {
                    self.note_caller(script, CommandCaller::User);
                    self.load_or_reload(script);
                }
                AskedAbout::Project | AskedAbout::SubtitleFile => {}
            }
        }
        if asked.document.is_some() {
            self.take_header(cx);
        }
        for then in asked.then {
            self.go_on(then, cx);
        }
        if more_waited {
            cx.emit(AutomationRuntimeEvent::Ask);
        }
        self.refresh(cx);
    }

    fn remember(&self, files: &[AskedFile], cx: &mut Context<Self>) {
        let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
            return;
        };
        settings.update(cx, |settings, cx| {
            let mut saved = settings.list(ids::TRUST_SCRIPTS, WindowId(0));
            for file in files {
                if !saved.iter().any(|entry| entry.starts_with(&file.sha256)) {
                    saved.push(format!("{} {}", file.sha256, file.path));
                }
            }
            let _ = settings.set(ids::TRUST_SCRIPTS, saved, cx);
            settings.flush();
        });
        self.read_trust(cx);
    }

    fn header(&self, cx: &App) -> Option<Header> {
        let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let id = ws.active_document()?;
        let value = document_scripts_value(ws.session(id, cx)?.document())?;
        let destination = ws.destination(id);
        Some(Header {
            document: destination.map_or_else(|| format!("#{id:?}"), text),
            folder: destination
                .and_then(Path::parent)
                .map(text)
                .unwrap_or_default(),
            value,
        })
    }

    fn header_scripts(header: &Header) -> Vec<String> {
        let mut scripts = script_info_script_paths(&header.value, &header.folder);
        scripts.retain(|script| Path::new(script).is_absolute());
        scripts
    }

    /// Loads the scripts the active subtitle file names, asking first about those not approved.
    fn read_document(&mut self, again: bool, then: Option<Then>, cx: &mut Context<Self>) {
        let waiting = self.listed.questions.iter_mut();
        if let Some(asked) = waiting.rev().find(|asked| asked.document.is_some()) {
            asked.then.extend(then);
            return;
        }
        self.read_trust(cx);
        let header = self.header(cx);
        let unread = header
            .as_ref()
            .filter(|header| again || self.listed.document.reads(&header.value));
        if let Some(header) = unread {
            let listed = self.listed.document.scripts();
            let mut scripts = Self::header_scripts(header);
            scripts.retain(|script| !listed.contains(script));
            let mut files = self.listed.to_ask(&scripts);
            if !again {
                files.retain(|file| {
                    let key = (header.document.clone(), file.clone());
                    !self.listed.declined.contains(&key)
                });
            }
            if !files.is_empty() {
                let window = active_settings_window(cx);
                let about = ScriptQuestion::new(window, AskedAbout::SubtitleFile, files);
                self.ask(about, Some(header.document.clone()), cx);
                if let Some(asked) = self.listed.questions.back_mut() {
                    asked.then.extend(then);
                }
                return;
            }
        }
        self.take_header(cx);
        if let Some(then) = then {
            self.go_on(then, cx);
        }
    }

    fn take_header(&mut self, cx: &mut Context<Self>) {
        let Some(header) = self.header(cx) else {
            return;
        };
        self.listed.read_headers.insert(header.value.clone());
        let allowed: HashSet<String> = Self::header_scripts(&header)
            .into_iter()
            .filter(|script| Path::new(script).is_file() && self.listed.may_load(script))
            .collect();
        let mut added = Vec::new();
        self.listed.document.read_script_info(
            &header.value,
            |script| allowed.contains(script),
            Some(&mut added),
            &header.folder,
        );
        for script in added {
            self.load_or_reload(&script);
        }
        self.refresh(cx);
    }

    /// Scripts the active subtitle file names that aren't loaded, for the panel's offer.
    pub fn offered_scripts(&self, cx: &App) -> Vec<String> {
        let Some(header) = self.header(cx) else {
            return Vec::new();
        };
        let read = self.listed.read_headers.contains(&header.value);
        let declined = |script: &String| {
            let mut declined = self.listed.declined.iter();
            declined.any(|(document, file)| *document == header.document && file.path == *script)
        };
        let mut offered = Self::header_scripts(&header);
        let mut seen = HashSet::new();
        offered.retain(|script| {
            !self.listed.document.scripts().contains(script)
                && (!read || declined(script))
                && seen.insert(script.clone())
        });
        offered
    }

    pub fn ask_to_load_document_scripts(&mut self, cx: &mut Context<Self>) {
        self.read_document(true, None, cx);
    }

    fn go_on(&mut self, then: Then, cx: &mut Context<Self>) {
        match then {
            Then::AddPicked(script) => self.add_picked(&script, cx),
            Then::RunLast => self.finish_run_last(CommandCaller::User, cx),
        }
    }

    /// Loads a script the user picked; it joins the scripts the subtitle file names.
    pub fn load_script(&mut self, path: &Path, cx: &mut Context<Self>) {
        let script = text(path);
        locked(&self.listed.approvals).pick(&script);
        if self.listed.document.is_empty() {
            self.read_document(false, Some(Then::AddPicked(script)), cx);
        } else {
            self.add_picked(&script, cx);
        }
    }

    fn add_picked(&mut self, script: &str, cx: &mut Context<Self>) {
        let added = self.listed.document.add(script);
        self.load_or_reload(script);
        if added {
            self.name_in_header(script, cx);
        }
        if let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) {
            settings.update(cx, |s, cx| {
                let _ = s.set(ids::AUTOMATION_LAST_SCRIPT, script.to_owned(), cx);
            });
        }
        self.refresh(cx);
    }

    fn name_in_header(&mut self, script: &str, cx: &mut Context<Self>) {
        let session = cx
            .try_global::<SharedSessionHandle>()
            .and_then(|h| h.0.read(cx).active_session());
        let Some(session) = session else {
            return;
        };
        let (before, after) = session.update(cx, |entity, cx| {
            entity.update_session(cx, |s| {
                let before = document_scripts_value(s.document()).unwrap_or_default();
                let after = script_info_with_script(&before, script);
                let value = after.clone();
                let _ = s.run(Command::new(
                    b"Changing the subtitle header".to_vec(),
                    s.revision(),
                    Default::default(),
                    false,
                    move |document| set_document_scripts_value(document, &value),
                ));
                (before, after)
            })
        });
        if before.is_empty() || self.listed.read_headers.contains(&before) {
            self.listed.read_headers.insert(after);
        }
    }

    pub fn last_loaded_script(&self) -> Option<String> {
        self.listed.document.scripts().last().cloned()
    }

    /// Runs the first macro of the last script the subtitle file names, once it has loaded.
    pub fn run_last_loaded(&mut self, caller: CommandCaller, cx: &mut Context<Self>) {
        if self.listed.document.is_empty() && caller == CommandCaller::User {
            self.read_document(false, Some(Then::RunLast), cx);
        } else {
            self.finish_run_last(caller, cx);
        }
    }

    fn finish_run_last(&mut self, caller: CommandCaller, cx: &mut Context<Self>) {
        let Some(script) = self.last_loaded_script() else {
            cx.emit(AutomationRuntimeEvent::Notice(MacroNotice {
                title: tr(cx, LAST_SCRIPT_TITLE),
                text: tr(cx, "automation-this-subtitle-file-does-not"),
                ..MacroNotice::default()
            }));
            return;
        };
        if self.manager.modified_since_load(&script) {
            self.note_caller(&script, caller);
            let reloaded = self.manager.reload(&script);
            if !reloaded
                && caller == CommandCaller::User
                && self.ask_about_changed(from_ref(&script), false, cx)
            {
                let mut questions = self.listed.questions.iter_mut();
                let asked = questions.find(|asked| {
                    let mut files = asked.question.files.iter();
                    files.any(|file| file.path == script)
                });
                if let Some(asked) = asked
                    && !asked.then.contains(&Then::RunLast)
                {
                    asked.then.push(Then::RunLast);
                }
                return;
            }
        }
        self.listed.run_when_loaded = Some((script, caller));
        self.scripts = self.manager.scripts();
        self.continue_run_last(cx);
    }

    pub(super) fn continue_run_last(&mut self, cx: &mut Context<Self>) {
        let Some((script, caller)) = self.listed.run_when_loaded.clone() else {
            return;
        };
        let status = self.scripts.iter().find(|s| s.path == script);
        let state = status.map(|s| s.state);
        let busy = self.task.is_some() || self.manager.busy();
        if state == Some(ScriptState::Loading) || (state.is_some() && busy) {
            return;
        }
        self.listed.run_when_loaded = None;
        let title = tr(cx, LAST_SCRIPT_TITLE);
        let name = [("arg1", script_file_name(&script).to_owned())];
        let notice = match (state, status) {
            (None, _) | (_, None) => return,
            (Some(ScriptState::LoadFailed), Some(status)) => MacroNotice {
                error: true,
                title,
                text: tr_args(cx, "automation-did-not-load-its-error", &name),
                details: Some(status.error.clone()).filter(|error| !error.is_empty()),
                edit: Some(script),
            },
            (Some(_), Some(status)) if status.info.macros.is_empty() => MacroNotice {
                title,
                text: tr_args(cx, "automation-has-no-macros-to-run", &name),
                ..MacroNotice::default()
            },
            (Some(state), Some(_)) => {
                let ran = self.start(&script, 0, RunOrigin::LastScript, false, cx);
                self.note_caller(&script, caller);
                if ran || state != ScriptState::Unavailable {
                    return;
                }
                MacroNotice {
                    error: true,
                    title,
                    text: tr(cx, "automation-the-script-s-helper-ended"),
                    ..MacroNotice::default()
                }
            }
        };
        cx.emit(AutomationRuntimeEvent::Notice(notice));
    }

    /// Reads the subtitle file's scripts and loads changed ones again, as the menu opens. A changed
    /// one that isn't approved keeps running as it was loaded, and the user is asked about it.
    pub(super) fn read_scripts_for_menu(&mut self, cx: &mut Context<Self>) {
        self.read_document(false, None, cx);
        if self.running() {
            return;
        }
        let mut changed: Vec<String> = self.scripts.iter().map(|s| s.path.clone()).collect();
        changed.retain(|path| self.manager.modified_since_load(path));
        changed.retain(|path| !self.manager.reload(path));
        self.ask_about_changed(&changed, false, cx);
        self.scripts = self.manager.scripts();
    }

    /// Whether an answer about `scripts` is still open, asking about those not asked about yet.
    fn ask_about_changed(
        &mut self,
        scripts: &[String],
        again: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut files = self.listed.to_ask(scripts);
        let key = |file: &AskedFile| (String::new(), file.clone());
        if !again {
            files.retain(|file| !self.listed.declined.contains(&key(file)));
        }
        let open = !files.is_empty();
        let asked = |file: &AskedFile| {
            let mut questions = self.listed.questions.iter();
            questions.any(|asked| asked.question.files.contains(file))
        };
        files.retain(|file| !asked(file));
        let mut by_project: BTreeMap<Option<WindowId>, Vec<AskedFile>> = BTreeMap::new();
        for file in files {
            let project = project_window(&file.path, self.config.behind_drive, cx);
            by_project.entry(project).or_default().push(file);
        }
        for (project, files) in by_project {
            let window = project.unwrap_or_else(|| active_settings_window(cx));
            let about = if project.is_some() {
                AskedAbout::Project
            } else {
                AskedAbout::SubtitleFile
            };
            let question = ScriptQuestion::new(window, about, files);
            self.ask(question, Some(String::new()), cx);
        }
        open
    }

    /// Loads `path` again for the user, asking first when its new content isn't approved.
    pub fn reload(&mut self, path: &str, cx: &mut Context<Self>) -> bool {
        self.note_caller(path, CommandCaller::current(cx));
        let reloaded = self.manager.reload(path);
        if !reloaded && !self.running() {
            self.ask_about_changed(&[path.to_owned()], true, cx);
        }
        self.refresh(cx);
        reloaded
    }

    /// Unloads scripts with the built-in templater's macros, saying so once per script.
    pub(super) fn drop_builtin_clashes(&mut self, cx: &App) {
        let ready = |s: &&ScriptStatus| s.state == ScriptState::Ready;
        let mut scripts = self.scripts.iter().filter(ready);
        let Some(builtin) = scripts.find(|s| is_builtin_script(&s.path)) else {
            return;
        };
        let own: HashSet<&str> = builtin
            .info
            .macros
            .iter()
            .map(|m| m.name.as_str())
            .collect();
        let clashes: Vec<(String, String, String)> = self
            .scripts
            .iter()
            .filter(ready)
            .filter(|s| !is_builtin_script(&s.path))
            .filter_map(|s| {
                let names = s.info.macros.iter().map(|m| m.name.as_str());
                let names: Vec<&str> = names.filter(|name| own.contains(name)).collect();
                let clash = (s.path.clone(), s.info.name.clone(), names.join(", "));
                (!names.is_empty()).then_some(clash)
            })
            .collect();
        for (path, name, macros) in clashes {
            self.manager.unload(&path);
            self.listed.document.remove(&path);
            if self.listed.reported_clashes.insert(path.clone()) {
                let args = [("arg1", macros)];
                let message = tr_args(cx, "automation-not-loaded-its-macros-are", &args);
                let runs = self.progress.runs_mut();
                let id = runs.begin(&name, script_file_name(&path), "");
                runs.note(id, &message, RunLineLevel::HostError);
                runs.finish(id, "failed", &message);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wiring::show_question;
    use gpui::{
        Empty, FocusHandle, Focusable, IntoElement, PromptLevel, PromptResponse, Render,
        TestAppContext, Window,
    };
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_settings::Defaults;
    use hikari_shell::{
        ProjectsEntity, SettingsEntity, SharedSessionEntity, WorkspaceEntity,
        register_shell_window, set_project_trusted,
    };

    struct TestPrompt(FocusHandle);

    impl EventEmitter<PromptResponse> for TestPrompt {}

    impl Focusable for TestPrompt {
        fn focus_handle(&self, _: &App) -> FocusHandle {
            self.0.clone()
        }
    }

    impl Render for TestPrompt {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            Empty
        }
    }

    #[derive(Default)]
    struct ShownPrompts(Vec<WeakEntity<TestPrompt>>);

    impl Global for ShownPrompts {}

    struct World {
        folder: PathBuf,
        runtime: Entity<AutomationRuntime>,
        projects: Entity<ProjectsEntity>,
        workspace: Entity<WorkspaceEntity>,
    }

    impl World {
        fn new(tag: &str, cx: &mut App) -> Self {
            let folder =
                std::env::temp_dir().join(format!("hikari-listed-{tag}-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            let folder = text(&folder.canonicalize().unwrap());
            let folder = PathBuf::from(folder.trim_start_matches(r"\\?\"));
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(settings));
            let projects = cx.new(|_| ProjectsEntity::new());
            cx.set_global(ProjectsHandle(projects.clone()));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let shared = cx.new(|cx| {
                let mut shared = SharedSessionEntity::new();
                shared.bind_workspace(&workspace, cx);
                shared
            });
            cx.set_global(SharedSessionHandle(shared));
            let config = AutomationRuntimeConfig {
                helper_path: folder.join("no-helper"),
                shipped_dir: folder.join("shipped"),
                user_dir: Some(folder.join("user")),
                behind_drive: None,
            };
            Self {
                folder,
                runtime: cx.new(|cx| AutomationRuntime::new(config, None, cx)),
                projects,
                workspace,
            }
        }

        fn write(&self, name: &str, content: &str) -> String {
            let path: PathBuf = self.folder.join(name).components().collect();
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(&path, content).unwrap();
            text(&path)
        }

        fn open_project(&self, trusted: bool, cx: &mut App) {
            let project = OpenProject {
                root: self.folder.join("proj"),
                name: "proj".to_owned(),
                trusted,
            };
            self.projects
                .update(cx, |p, cx| p.set_project(WindowId(0), Some(project), cx));
        }

        fn close_project(&self, cx: &mut App) {
            self.projects
                .update(cx, |p, cx| p.set_project(WindowId(0), None, cx));
        }

        fn projects_changed(&self, cx: &mut App) {
            self.runtime.update(cx, |rt, cx| rt.projects_changed(cx));
        }

        fn loaded(&self, script: &str, cx: &App) -> bool {
            self.runtime
                .read(cx)
                .scripts()
                .iter()
                .any(|s| s.path == script)
        }

        fn asked(&self, cx: &App) -> Vec<String> {
            let question = self.runtime.read(cx).question();
            question.map_or_else(Vec::new, |q| {
                q.files.iter().map(|file| file.path.clone()).collect()
            })
        }

        fn answer(&self, answer: ScriptAnswer, cx: &mut App) {
            self.runtime.update(cx, |rt, cx| {
                let id = rt.question().expect("a question").id;
                rt.answer_question(id, answer, cx);
            });
        }

        fn reload(&self, caller: CommandCaller, cx: &mut App) {
            self.runtime
                .update(cx, |rt, cx| rt.reload_autoload(caller, cx));
        }
    }

    impl Drop for World {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.folder);
        }
    }

    const PROJECT_SCRIPT: &str = "proj/.hikari/automation/autoload/a.lua";

    #[gpui::test]
    fn a_question_waits_for_an_open_one_and_comes_back_when_replaced(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let window = cx.add_window(|window, cx| {
            register_shell_window(window, cx);
            Empty
        });
        let (world, script) = cx.update(|cx| {
            cx.set_prompt_builder(|_, _, _, _, handle, window, cx| {
                let prompt = cx.new(|cx| TestPrompt(cx.focus_handle()));
                cx.default_global::<ShownPrompts>()
                    .0
                    .push(prompt.downgrade());
                handle.with_view(prompt, window, cx)
            });
            let world = World::new("asking", cx);
            let script = world.write(PROJECT_SCRIPT, "-- 1");
            (world, script)
        });
        let ask_to_save = |cx: &mut TestAppContext| {
            let asked = window.update(cx, |_, window, cx| {
                window.prompt(PromptLevel::Info, "Save?", None, &["Save", "Cancel"], cx)
            });
            asked.unwrap()
        };
        let press_first = |cx: &mut TestAppContext| {
            cx.update(|cx| {
                let prompt = cx.global::<ShownPrompts>().0.last().unwrap().upgrade();
                prompt
                    .unwrap()
                    .update(cx, |_, cx| cx.emit(PromptResponse(0)));
            });
            cx.executor().advance_clock(Duration::from_secs(1));
            cx.run_until_parked();
        };

        let shown = |cx: &mut TestAppContext| cx.update(|cx| cx.global::<ShownPrompts>().0.len());

        let mut save = ask_to_save(cx);
        cx.update(|cx| {
            world.runtime.update(cx, |rt, cx| rt.autoload(cx));
            world.open_project(true, cx);
            world.projects_changed(cx);
            assert_eq!(world.asked(cx), std::slice::from_ref(&script));
            show_question(&world.runtime, cx);
        });
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!((save.try_recv(), shown(cx)), (Ok(None), 1));
        press_first(cx);
        assert_eq!((save.try_recv(), shown(cx)), (Ok(Some(0)), 2));

        let mut save = ask_to_save(cx);
        cx.executor().advance_clock(Duration::from_secs(1));
        cx.run_until_parked();
        assert_eq!((save.try_recv(), shown(cx)), (Ok(None), 3));
        assert_eq!(
            cx.update(|cx| world.asked(cx)),
            std::slice::from_ref(&script)
        );
        press_first(cx);
        assert_eq!(shown(cx), 4);
        press_first(cx);
        cx.update(|cx| {
            assert!(world.asked(cx).is_empty());
            assert!(world.loaded(&script, cx));
        });
    }

    #[gpui::test]
    fn a_projects_scripts_wait_for_one_answer_however_it_opens(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        type Open = fn(&World, &mut App);
        let ways: [(&str, Open); 3] = [
            ("restored", |world, cx| {
                world.open_project(true, cx);
                world.runtime.update(cx, |rt, cx| rt.autoload(cx));
            }),
            ("opened", |world, cx| {
                world.runtime.update(cx, |rt, cx| rt.autoload(cx));
                world.open_project(true, cx);
                world.projects_changed(cx);
            }),
            ("trusted", |world, cx| {
                world.open_project(false, cx);
                world.runtime.update(cx, |rt, cx| rt.autoload(cx));
                assert!(world.asked(cx).is_empty());
                assert_eq!(world.runtime.read(cx).locked_scripts(WindowId(0)).len(), 2);
                set_project_trusted(WindowId(0), true, cx);
                world.projects_changed(cx);
            }),
        ];
        for (way, open) in ways {
            cx.update(|cx| {
                let world = World::new(way, cx);
                let own = world.write("user/automation/Autoload/own.lua", "own");
                let first = world.write(PROJECT_SCRIPT, "1");
                let second = world.write("proj/.hikari/automation/autoload/b.lua", "2");
                let include = world.write("proj/.hikari/automation/include/c.lua", "3");
                open(&world, cx);
                assert!(world.loaded(&own, cx), "{way}");
                assert!(!world.loaded(&first, cx), "{way}");
                assert_eq!(
                    world.asked(cx),
                    [first.clone(), second.clone(), include.clone()],
                    "{way}"
                );

                world.answer(ScriptAnswer::DontLoad, cx);
                world.projects_changed(cx);
                world.reload(CommandCaller::Api, cx);
                assert!(world.asked(cx).is_empty(), "{way}");
                assert!(!world.loaded(&first, cx), "{way}");

                world.reload(CommandCaller::User, cx);
                world.answer(ScriptAnswer::Load, cx);
                assert!(
                    world.loaded(&first, cx) && world.loaded(&second, cx),
                    "{way}"
                );
                assert!(world.asked(cx).is_empty(), "{way}");

                world.close_project(cx);
                world.projects_changed(cx);
                assert!(!world.loaded(&first, cx), "{way}");
                world.write(PROJECT_SCRIPT, "changed");
                world.open_project(true, cx);
                world.projects_changed(cx);
                assert!(
                    !world.loaded(&first, cx) && world.loaded(&second, cx),
                    "{way}"
                );
                assert_eq!(world.asked(cx), [first], "{way}");
            });
        }
    }

    #[gpui::test]
    fn a_subtitle_files_script_runs_only_with_the_content_the_user_allowed(
        cx: &mut TestAppContext,
    ) {
        cx.executor().allow_parking();
        cx.update(|cx| {
            let world = World::new("header", cx);
            let script = world.write("tools/a.lua", "1");
            let mut document = SubtitleDocument::new(load_ass(b"[Script Info]\n").document);
            assert!(set_document_scripts_value(
                &mut document,
                &format!("|{script}")
            ));
            world
                .workspace
                .update(cx, |ws, cx| ws.create_unsaved(document, cx));
            world.runtime.update(cx, |rt, cx| rt.autoload(cx));
            let read = |cx: &mut App| {
                world
                    .runtime
                    .update(cx, |rt, cx| rt.read_scripts_for_menu(cx))
            };
            let offered = |cx: &App| world.runtime.read(cx).offered_scripts(cx);

            assert_eq!(offered(cx), std::slice::from_ref(&script));
            read(cx);
            world.answer(ScriptAnswer::DontLoad, cx);
            read(cx);
            assert!(world.asked(cx).is_empty() && !world.loaded(&script, cx));
            assert_eq!(offered(cx), std::slice::from_ref(&script));

            let ask = |cx: &mut App| {
                world
                    .runtime
                    .update(cx, |rt, cx| rt.ask_to_load_document_scripts(cx));
            };
            ask(cx);
            world.answer(ScriptAnswer::Load, cx);
            assert!(world.loaded(&script, cx) && offered(cx).is_empty());

            world.write("tools/a.lua", "2");
            let changed = std::time::SystemTime::now() + std::time::Duration::from_secs(60);
            let file = std::fs::File::options().write(true).open(&script).unwrap();
            file.set_modified(changed).unwrap();
            world
                .runtime
                .update(cx, |rt, cx| rt.run_last_loaded(CommandCaller::User, cx));
            assert_eq!(world.asked(cx), std::slice::from_ref(&script));
            assert!(world.runtime.read(cx).listed.run_when_loaded.is_none());
            world.runtime.update(cx, |rt, _| {
                rt.listed.questions.front_mut().unwrap().then.clear();
            });
            world.answer(ScriptAnswer::DontLoad, cx);
            read(cx);
            assert!(world.asked(cx).is_empty() && world.loaded(&script, cx));
            let reloaded = world.runtime.update(cx, |rt, cx| rt.reload(&script, cx));
            assert!(!reloaded);
            assert_eq!(world.asked(cx), std::slice::from_ref(&script));
            world.answer(ScriptAnswer::AlwaysLoad, cx);
            let settings = cx.global::<SettingsHandle>().0.read(cx);
            assert_eq!(settings.list(ids::TRUST_SCRIPTS, WindowId(0)).len(), 1);
            assert!(settings.list(ids::TRUST_FOLDERS, WindowId(0)).is_empty());
            assert!(world.runtime.update(cx, |rt, cx| rt.reload(&script, cx)));

            let needed = AskedFile {
                path: world.write("tools/part.lua", "3"),
                sha256: hikari_automation::content_sha256(b"3"),
            };
            for (caller, asks) in [(CommandCaller::Api, false), (CommandCaller::User, true)] {
                world.runtime.update(cx, |rt, cx| {
                    rt.note_caller(&script, caller);
                    rt.file_refused(&script, needed.clone());
                    rt.listed.run_when_loaded = Some((script.clone(), caller));
                    rt.ended(&script, true, cx);
                    let waits = rt.listed.questions.front_mut();
                    let waits = waits.is_some_and(|asked| asked.then.pop() == Some(Then::RunLast));
                    assert_eq!(waits, asks, "{caller:?}");
                    assert_eq!(rt.listed.run_when_loaded.take().is_none(), asks);
                });
                assert_eq!(!world.asked(cx).is_empty(), asks, "{caller:?}");
            }
            assert_eq!(world.asked(cx), std::slice::from_ref(&needed.path));
            world.answer(ScriptAnswer::Load, cx);
            let runtime = world.runtime.read(cx);
            assert!(runtime.listed.to_ask(&[needed.path]).is_empty());
        });
    }

    #[gpui::test]
    fn locale_change_reloads_loaded_scripts_and_translates_panel_texts(cx: &mut TestAppContext) {
        cx.executor().allow_parking();
        let mut repeat = AutomationRepeatController::new();
        let request = DialogRequest::default();
        let pressed_ok = DialogResult {
            pressed: 0,
            values: Vec::new(),
        };
        let answer = RecordedDialogAnswer::from_answer("/a.lua", request, pressed_ok);
        repeat.record_completed_run("/a.lua", 0, "Prefix", "a.lua-0", vec![answer], false);
        let (i18n, world, script, gen_before) = cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n.clone()));
            i18n.update(cx, |i18n, cx| {
                assert!(i18n.set_language("th-TH", cx));
            });

            let world = World::new("locale-reload", cx);
            assert_eq!(
                repeat.repeat_text(),
                "เรียกใช้ครั้งล่าสุดซ้ำ: Prefix, เป็น ตกลง ด้วยคำตอบเดิม"
            );
            let script = world.write("user/automation/Autoload/fsp.lua", "script_name = 'x'\n");
            world.runtime.update(cx, |rt, cx| rt.autoload(cx));

            let gen_before = world
                .runtime
                .read(cx)
                .scripts()
                .iter()
                .find(|s| s.path == script)
                .map(|s| s.generation)
                .expect("autoload script registered");
            (i18n, world, script, gen_before)
        });
        cx.run_until_parked();

        cx.update(|cx| {
            i18n.update(cx, |i18n, cx| {
                assert!(i18n.set_language("en", cx));
            });
        });
        cx.run_until_parked();
        assert_eq!(
            repeat.repeat_text(),
            "Repeat last run: Prefix, as OK with the same answers"
        );

        cx.read(|cx| {
            let gen_after = world
                .runtime
                .read(cx)
                .scripts()
                .iter()
                .find(|s| s.path == script)
                .map(|s| s.generation)
                .expect("autoload script still registered");
            assert!(
                gen_after > gen_before,
                "expected locale change to reload script (before={gen_before}, after={gen_after})"
            );
        });
    }
}
