use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use gpui::App;
use hikari_api::registry::{ApiResult, fail};
use hikari_api::{
    Api, ApiError, ApiEvent, ApiHost, Caller, DocumentHost, EventCallback, Problems, ProgramHost,
    ProjectHost, ProjectList, ProjectState, Registry, errors, project_of_call,
};
use hikari_document::DocumentId;
use hikari_plugin_runtime::api_hosts::ProgramsPort;
use hikari_plugin_runtime::programs::PluginPrograms;
use hikari_plugins_ui::PluginMarks;
use hikari_shell::WorkspaceHandle;
use serde_json::{Value, json};

use super::plugin_git::{is_git_operation, withdraw_plugin_question};
use super::ports::DocumentsPort;
use super::{AppApi, PluginReach, chosen_git, with_api_host, with_plugin_reach};

/// What a plugin's call came to: its answer, or work that takes too long for the window's thread.
pub(crate) enum PluginAnswer {
    Now(ApiResult),
    Later(Box<dyn FnOnce() -> ApiResult + Send>),
    /// The call needs slow work of the app: make it again through [`super::call_slowly`].
    Slow(Box<Caller>, Value),
}

/// The Project of the one call it is made for.
struct ProjectOfCall(Option<ProjectState>);

impl ProjectHost for ProjectOfCall {
    fn project(&self) -> Option<ProjectState> {
        self.0.clone()
    }

    fn project_of(&self, _: DocumentId) -> Option<ProjectState> {
        self.0.clone()
    }

    fn kept_from_ai(&self, _: &Path) -> ProjectList {
        ProjectList::NoProject
    }

    fn unreadable_settings(&self, _: &Path) -> String {
        String::new()
    }
}

fn copy_to_read(documents: &dyn DocumentHost) -> DocumentsPort {
    let listed = documents.documents();
    let sessions: HashMap<_, _> = listed
        .iter()
        .filter_map(|doc| Some((doc.id, documents.session(doc.id)?.read_only_copy())))
        .collect();
    DocumentsPort {
        documents: listed,
        editing_target: documents.editing_target(),
        reference: documents.reference(),
        sessions,
        generated: HashMap::new(),
    }
}

/// Git may take its time, so it reads a copy of what is open.
fn read_git(caller: Caller, operation: String, params: Value, cx: &mut App) -> PluginAnswer {
    let (documents, project) = with_api_host(cx, |_, host| {
        let project = host
            .project
            .and_then(|projects| project_of_call(projects, &params));
        (host.documents.as_deref().map(copy_to_read), project)
    });
    let git = chosen_git(cx);
    PluginAnswer::Later(Box::new(move || {
        let mut documents = documents;
        let project = ProjectOfCall(project);
        let mut host = ApiHost {
            documents: documents.as_mut().map(|port| port as &mut dyn DocumentHost),
            project: Some(&project),
            vcs: Some(&git),
            ..ApiHost::default()
        };
        Api::new().call(&mut host, &caller, &operation, &params)
    }))
}

/// Makes an API call for a plugin. `problems` stands in for the app's problems when given.
pub(crate) fn call_for_plugin(
    caller: Caller,
    programs: &Arc<PluginPrograms>,
    problems: Option<&mut Problems>,
    operation: &str,
    params: Value,
    cx: &mut App,
) -> PluginAnswer {
    if matches!(operation, "vcs.refs" | "vcs.show") {
        return read_git(caller, operation.to_owned(), params, cx);
    }
    if is_git_operation(operation) {
        return PluginAnswer::Slow(Box::new(caller), params);
    }
    if operation == "karaoke.align" {
        let why = "The user approves every run of an aligner, and a plugin can't ask for that.";
        return PluginAnswer::Now(fail(errors::REFUSED, why));
    }
    let slow = RefCell::default();
    let mut port = ProgramsPort::new(programs);
    let reach = PluginReach {
        programs: Some(&mut port as &mut dyn ProgramHost),
        problems,
        packages: None,
        slow: Some(&slow),
    };
    let result = with_plugin_reach(cx, reach, |api, host| {
        api.call(host, &caller, operation, &params)
    });
    if slow.borrow_mut().take_missing().is_some() {
        return PluginAnswer::Slow(Box::new(caller), params);
    }
    match port.waiting {
        Some(program) => {
            let programs = Arc::clone(programs);
            PluginAnswer::Later(Box::new(move || program.answer(&programs)))
        }
        None => PluginAnswer::Now(result),
    }
}

/// Calls `callback` for each `event`, until [`forget_caller`]. Fails for an event that the API
/// doesn't have or that `caller` may not hear.
pub(crate) fn subscribe_caller(
    caller: &Caller,
    event: &str,
    callback: EventCallback,
    cx: &App,
) -> Result<(), Box<ApiError>> {
    let no_event = || {
        let message = format!("there is no event “{event}”");
        Box::new(ApiError::new(errors::NOT_FOUND, message))
    };
    let app_api = cx.try_global::<AppApi>().ok_or_else(no_event)?;
    Registry::global().find_event(event).ok_or_else(no_event)?;
    if !caller.may_hear(event) {
        let message = format!("the manifest doesn't ask for the permission to hear “{event}”");
        return Err(Box::new(ApiError::new(errors::NOT_GRANTED, message)));
    }
    app_api.events.clone().subscribe(
        caller.id.clone(),
        caller.all_documents,
        Vec::new(),
        [event.to_owned()],
        callback,
    );
    Ok(())
}

/// Tells the plugins that may know it that the repository in this folder changed.
pub(crate) fn tell_repository_changed(event: &str, repository: &Path, cx: &App) {
    let app_api = cx.try_global::<AppApi>();
    if let Some(app_api) = app_api.filter(|it| it.events.has_listener(event)) {
        let data = json!({ "repository": repository.to_string_lossy() });
        let event = ApiEvent::new(event, None, data);
        app_api.events.clone().emit(&event, None);
    }
}

pub(crate) fn marks_of_caller(caller: &str, cx: &App) -> Vec<PluginMarks> {
    let marks = cx
        .try_global::<AppApi>()
        .and_then(|app_api| app_api.state.as_ref())
        .map(|state| &state.marks);
    marks
        .into_iter()
        .flat_map(|marks| marks.documents_of(caller))
        .map(|(document, first, lines)| PluginMarks {
            document,
            file: cx
                .try_global::<WorkspaceHandle>()
                .and_then(|workspace| workspace.0.read(cx).tab_text(document, cx))
                .map(|text| text.name)
                .unwrap_or_default(),
            colour: first.colour,
            lines,
        })
        .collect()
}

pub(crate) fn clear_marks_of_caller(caller: &str, document: DocumentId, cx: &mut App) {
    with_api_host(cx, |_, host| {
        if let Some(marks) = host.marks.as_deref_mut() {
            marks.clear(caller, document, &[]);
        }
    });
}

/// Folds the steps `caller` left in an open group.
pub(crate) fn end_open_group(caller: &str, cx: &mut App) {
    let is_open = cx
        .try_global::<AppApi>()
        .and_then(|app_api| app_api.state.as_ref())
        .is_some_and(|state| state.api.has_open_group(caller));
    if is_open {
        with_api_host(cx, |api, host| api.end_group(caller, host));
    }
}

/// Takes back all a stopped plugin held: its events, file handles, open group, marks and problems.
pub(crate) fn forget_caller(caller: &str, cx: &mut App) {
    withdraw_plugin_question(caller, cx);
    with_api_host(cx, |api, host| {
        api.end_group(caller, host);
        api.revoke_files(caller);
        api.unsubscribe_caller(caller);
        if let Some(marks) = host.marks.as_deref_mut() {
            marks.clear_owner(caller);
        }
        if let Some(problems) = host.problems.as_deref_mut() {
            problems.clear_owner(caller);
        }
    });
}
