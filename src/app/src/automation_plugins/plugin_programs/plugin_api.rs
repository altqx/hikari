use std::collections::{BTreeMap, BTreeSet};

use hikari_api::host::{DocumentHost, WorkspaceDocument};
use hikari_api::registry::ApiResult;
use hikari_api::{AppPlaces, ProblemField, ProblemSeverity, Problems};
use hikari_automation::{
    DiagnosticSeverity, LanguageField, LanguageProblem, LanguageProblemFix,
    LanguageProblemsSink as _, ProblemEdit,
};
use hikari_document::{DocumentId, DocumentSession, Selection};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{ServiceCall, ServiceReply};
use hikari_plugin_runtime::api_hosts::{
    PluginApiReach, PluginApiSession, PluginCallOutcome, ProgramRunCall,
};
use hikari_plugin_runtime::programs::PluginPrograms;
use serde_json::Value;

use super::{Shared, lock};

pub(super) struct SnapshotDocument {
    pub session: DocumentSession,
    pub title: String,
    pub path: Option<String>,
}

/// The open documents as plugins last saw them, refreshed on the UI thread.
#[derive(Default)]
pub(super) struct Snapshots {
    pub docs: BTreeMap<u64, SnapshotDocument>,
    pub active: Option<u64>,
}

impl DocumentHost for Snapshots {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.docs
            .iter()
            .map(|(&id, doc)| WorkspaceDocument {
                id: DocumentId(id),
                title: doc.title.clone(),
                path: doc.path.clone(),
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.active.map(DocumentId)
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.docs.get(&document.0).map(|d| &d.session)
    }

    fn session_mut(&mut self, _document: DocumentId) -> Option<&mut DocumentSession> {
        None
    }

    fn select(&mut self, _document: DocumentId, _selection: Selection) -> bool {
        false
    }

    fn committed(&mut self, _document: DocumentId) {}
}

#[derive(Default)]
pub(super) struct ApiState {
    sessions: BTreeMap<String, PluginApiSession>,
    sets: BTreeMap<String, BTreeSet<String>>,
}

impl ApiState {
    pub fn forget(&mut self, plugin: &str) {
        self.sessions.remove(plugin);
    }
}

fn refusal(kind: &str, message: impl Into<String>) -> ServiceReply {
    ServiceReply {
        ok: false,
        payload_json: None,
        error: Some(PluginRpcError::refused(kind, message)),
    }
}

fn answer(value: &Value) -> ServiceReply {
    ServiceReply {
        ok: true,
        payload_json: Some(value.to_string()),
        error: None,
    }
}

fn answer_of(result: ApiResult) -> ServiceReply {
    match result {
        Ok(value) => answer(&value),
        Err(err) => refusal(&err.code, err.message.clone()),
    }
}

pub(super) enum Served {
    Now(ServiceReply),
    Run(ProgramRunCall),
}

/// Runs a program to its end; this blocks, so never on the UI thread.
pub(super) fn run_program(run: ProgramRunCall, programs: &PluginPrograms) -> ServiceReply {
    answer_of(run.run(programs))
}

/// Serves a plugin's API, files and setting calls from the open documents' snapshots, its
/// folders and its programs; problems it sets join the Problems list.
pub(super) fn serve(
    shared: &Shared,
    programs: &PluginPrograms,
    plugin: &str,
    call: ServiceCall,
    app_places: &dyn Fn() -> AppPlaces,
) -> Served {
    match call {
        ServiceCall::FilesCall {
            operation,
            params_json,
        } if operation == "files.open" => Served::Now(open_file(shared, plugin, &params_json)),
        ServiceCall::ApiCall {
            operation,
            params_json,
        }
        | ServiceCall::FilesCall {
            operation,
            params_json,
        } => api_call(
            shared,
            programs,
            plugin,
            &operation,
            &params_json,
            app_places,
        ),
        ServiceCall::SettingGet { id } => Served::Now(
            match lock(&shared.plugins)
                .get(plugin)
                .and_then(|p| p.settings.get(&id).cloned())
            {
                Some(value) => answer(&value),
                None => refusal("not_found", "The setting isn’t set."),
            },
        ),
        _ => Served::Now(ServiceReply {
            ok: false,
            payload_json: None,
            error: Some(PluginRpcError::unknown_operation("host service")),
        }),
    }
}

fn open_file(shared: &Shared, plugin: &str, params_json: &str) -> ServiceReply {
    let Ok(params) = serde_json::from_str::<Value>(params_json) else {
        return refusal("invalid_params", "params aren't JSON");
    };
    let mut state = lock(&shared.api);
    let Some(session) = session_of(shared, &mut state, plugin) else {
        return refusal("unavailable", "Plugin is not running.");
    };
    match session.open(&params) {
        Ok(value) => answer(&value),
        Err(message) => refusal("not_granted", message),
    }
}

fn session_of<'a>(
    shared: &Shared,
    state: &'a mut ApiState,
    plugin: &str,
) -> Option<&'a mut PluginApiSession> {
    if !state.sessions.contains_key(plugin) {
        let plugins = lock(&shared.plugins);
        let entry = plugins.get(plugin)?;
        let mut session = PluginApiSession::new(&entry.manifest, entry.data_dir.clone());
        for (permission, folder, writable) in &entry.folders {
            session.grant(permission, folder, *writable);
        }
        state.sessions.insert(plugin.to_owned(), session);
    }
    state.sessions.get_mut(plugin)
}

fn reaches_documents(operation: &str) -> bool {
    !(operation.starts_with("programs.") || operation.starts_with("files."))
}

fn api_call(
    shared: &Shared,
    programs: &PluginPrograms,
    plugin: &str,
    operation: &str,
    params_json: &str,
    app_places: &dyn Fn() -> AppPlaces,
) -> Served {
    let Ok(params) = serde_json::from_str::<Value>(params_json) else {
        return Served::Now(refusal("invalid_params", "params aren't JSON"));
    };
    let mut state = lock(&shared.api);
    let Some(session) = session_of(shared, &mut state, plugin) else {
        return Served::Now(refusal("unavailable", "Plugin is not running."));
    };
    let mut problems = Problems::new();
    let outcome = if reaches_documents(operation) {
        let mut snapshots = lock(&shared.snapshots);
        let reach = PluginApiReach {
            app_places,
            documents: Some(&mut *snapshots),
            problems: Some(&mut problems),
        };
        let outcome = session.call(programs, reach, operation, &params);
        if matches!(&outcome, PluginCallOutcome::Done(Ok(_))) {
            let document = params
                .get("document")
                .and_then(Value::as_u64)
                .or(snapshots.active);
            match operation {
                "problems.set" => {
                    if let Some(document) = document {
                        take_problems(shared, &mut state, plugin, &params, document, &problems);
                    }
                }
                "problems.clear" => clear_problems(shared, &mut state, plugin, &params),
                _ => {}
            }
        }
        outcome
    } else {
        let reach = PluginApiReach {
            app_places,
            documents: None,
            problems: None,
        };
        session.call(programs, reach, operation, &params)
    };
    match outcome {
        PluginCallOutcome::Done(result) => Served::Now(answer_of(result)),
        PluginCallOutcome::Run(run) => Served::Run(run),
    }
}

fn source_of(plugin: &str, set: &str) -> String {
    format!("plugin:{plugin}/{set}")
}

fn set_of(params: &Value) -> Option<&str> {
    params.get("set").and_then(Value::as_str)
}

fn severity_of(severity: ProblemSeverity) -> DiagnosticSeverity {
    match severity {
        ProblemSeverity::Error => DiagnosticSeverity::Error,
        ProblemSeverity::Warning => DiagnosticSeverity::Warning,
        ProblemSeverity::Info => DiagnosticSeverity::Info,
        ProblemSeverity::Hint => DiagnosticSeverity::Hint,
    }
}

fn take_problems(
    shared: &Shared,
    state: &mut ApiState,
    plugin: &str,
    params: &Value,
    document: u64,
    given: &Problems,
) {
    let set = set_of(params).unwrap_or("default");
    let source = source_of(plugin, set);
    let mut by_field: BTreeMap<&'static str, Vec<LanguageProblem>> =
        [("text", Vec::new()), ("translation", Vec::new())].into();
    for held in given.of(document) {
        let field = match held.problem.field {
            ProblemField::Text => LanguageField::Text,
            ProblemField::Translation => LanguageField::Translation,
        };
        let problem = LanguageProblem {
            line: held.problem.line,
            field,
            from: held.problem.from,
            to: held.problem.to,
            severity: severity_of(held.problem.severity),
            code: held.problem.code,
            message: held.problem.message,
            against: held.problem.against,
            fixes: held
                .problem
                .fixes
                .into_iter()
                .map(|fix| LanguageProblemFix {
                    title: fix.title,
                    edits: fix
                        .edits
                        .into_iter()
                        .map(|edit| ProblemEdit {
                            from: edit.from,
                            to: edit.to,
                            text: edit.insert,
                        })
                        .collect(),
                })
                .collect(),
        };
        if let Some(list) = by_field.get_mut(field.as_str()) {
            list.push(problem);
        }
    }
    let name = lock(&shared.plugins)
        .get(plugin)
        .map_or_else(|| plugin.to_owned(), |p| p.name.clone());
    for (field, problems) in by_field {
        shared
            .problems
            .set(plugin, &source, &name, document, field, problems);
    }
    state
        .sets
        .entry(plugin.to_owned())
        .or_default()
        .insert(set.to_owned());
    shared.problems_changed();
}

fn clear_problems(shared: &Shared, state: &mut ApiState, plugin: &str, params: &Value) {
    let document = params.get("document").and_then(Value::as_u64);
    let sets: Vec<String> = match set_of(params) {
        Some(set) => vec![set.to_owned()],
        None => state
            .sets
            .get(plugin)
            .map(|s| s.iter().cloned().collect())
            .unwrap_or_default(),
    };
    for set in sets {
        shared
            .problems
            .clear(&source_of(plugin, &set), document, None);
    }
    shared.problems_changed();
}
