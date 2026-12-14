use std::collections::{BTreeMap, BTreeSet};

use hikari_api::host::{DocumentHost, WorkspaceDocument};
use hikari_api::problems::{ProblemFilter, ProblemStore};
use hikari_automation::{
    DiagnosticSeverity, LanguageField, LanguageProblem, LanguageProblemFix,
    LanguageProblemsSink as _, ProblemEdit,
};
use hikari_document::{DocumentId, DocumentSession, LineId, Selection};
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{ServiceCall, ServiceReply};
use hikari_plugin_runtime::api_hosts::{PluginApiReach, PluginApiSession};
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
        error: Some(PluginRpcError {
            code: -32000,
            kind: kind.to_owned(),
            message: message.into(),
        }),
    }
}

fn answer(value: &Value) -> ServiceReply {
    ServiceReply {
        ok: true,
        payload_json: Some(value.to_string()),
        error: None,
    }
}

/// Serves a plugin's API, files and setting calls from the open documents' snapshots, its
/// folders and its programs; problems it sets join the Problems list.
pub(super) fn serve(
    shared: &Shared,
    programs: &PluginPrograms,
    plugin: &str,
    call: ServiceCall,
) -> ServiceReply {
    match call {
        ServiceCall::SettingGet { id } => match lock(&shared.plugins)
            .get(plugin)
            .and_then(|p| p.settings.get(&id).cloned())
        {
            Some(value) => answer(&value),
            None => refusal("not_found", "The setting isn’t set."),
        },
        ServiceCall::ApiCall {
            operation,
            params_json,
        } => api_call(shared, programs, plugin, &operation, &params_json),
        ServiceCall::FilesCall {
            operation,
            params_json,
        } if operation == "files.open" => {
            let Ok(params) = serde_json::from_str::<Value>(&params_json) else {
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
        ServiceCall::FilesCall {
            operation,
            params_json,
        } => api_call(shared, programs, plugin, &operation, &params_json),
        _ => ServiceReply {
            ok: false,
            payload_json: None,
            error: Some(PluginRpcError::unknown_operation("host service")),
        },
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
) -> ServiceReply {
    let Ok(params) = serde_json::from_str::<Value>(params_json) else {
        return refusal("invalid_params", "params aren't JSON");
    };
    let mut state = lock(&shared.api);
    let Some(session) = session_of(shared, &mut state, plugin) else {
        return refusal("unavailable", "Plugin is not running.");
    };
    let mut problems = ProblemStore::new();
    let result = if reaches_documents(operation) {
        let mut snapshots = lock(&shared.snapshots);
        let reach = PluginApiReach {
            documents: Some(&mut *snapshots),
            problems: Some(&mut problems),
        };
        let result = session.call(programs, reach, operation, &params);
        if result.is_ok() {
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
        result
    } else {
        session.call(programs, PluginApiReach::default(), operation, &params)
    };
    match result {
        Ok(value) => answer(&value),
        Err(err) => refusal(&err.code, err.message.clone()),
    }
}

fn source_of(plugin: &str, set: &str) -> String {
    format!("plugin:{plugin}/{set}")
}

fn set_of(params: &Value) -> Option<&str> {
    params.get("set").and_then(Value::as_str)
}

fn severity_of(name: &str) -> DiagnosticSeverity {
    match name {
        "error" => DiagnosticSeverity::Error,
        "warning" => DiagnosticSeverity::Warning,
        "info" => DiagnosticSeverity::Info,
        _ => DiagnosticSeverity::Hint,
    }
}

fn take_problems(
    shared: &Shared,
    state: &mut ApiState,
    plugin: &str,
    params: &Value,
    document: u64,
    store: &ProblemStore,
) {
    let set = set_of(params).unwrap_or("default");
    let source = source_of(plugin, set);
    let mut by_field: BTreeMap<&'static str, Vec<LanguageProblem>> =
        [("text", Vec::new()), ("translation", Vec::new())].into();
    let filter = ProblemFilter {
        include_stale: true,
        ..ProblemFilter::default()
    };
    for listed in store.list(document, &filter) {
        let field = match listed.field {
            "text" => LanguageField::Text,
            "translation" => LanguageField::Translation,
            _ => continue,
        };
        let Some(stored) = store.find_by_id(document, &format!("p{}", listed.id)) else {
            continue;
        };
        let problem = LanguageProblem {
            line: LineId(listed.line),
            field,
            from: listed.from,
            to: listed.to,
            severity: severity_of(listed.severity),
            code: listed.code.to_owned(),
            message: listed.message.to_owned(),
            against: stored.against.to_vec(),
            fixes: stored
                .fixes
                .iter()
                .map(|f| LanguageProblemFix {
                    title: f.title.clone(),
                    edits: f
                        .edits
                        .iter()
                        .map(|e| ProblemEdit {
                            from: e.from,
                            to: e.to,
                            text: e.insert.clone(),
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
