use std::collections::BTreeMap;
use std::fs;
use std::sync::Arc;
use std::thread;

use futures::channel::mpsc::UnboundedSender;
use futures::channel::oneshot;
use gpui::App;
use hikari_api::registry::ApiResult;
use hikari_api::{ApiEvent, ProblemField, ProblemSeverity, Problems};
use hikari_automation::{
    DiagnosticSeverity, LanguageField, LanguageProblem, LanguageProblemFix,
    LanguageProblemsSink as _, ProblemEdit,
};
use hikari_document::DocumentId;
use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::wire::{PLUGIN_EVENTS, ServiceCall, ServiceReply};
use hikari_plugin_runtime::api_hosts::{file_in_place, plugin_caller};
use hikari_plugin_runtime::net::PluginHttpRelay;
use hikari_plugin_runtime::programs::PluginPrograms;
use hikari_plugins_ui::{PluginApi, PluginCall, PluginMarks, answer_plugin};
use hikari_shell::WorkspaceHandle;
use serde_json::{Value, json};

use super::{PluginEntry, PluginNews, Shared, lock, plugins_may_connect};
use crate::api_host::{
    PluginAnswer, call_for_plugin, clear_marks_of_caller, end_open_group, forget_caller,
    marks_of_caller, subscribe_caller, with_api_host,
};

fn refusal(kind: &str, message: impl Into<String>) -> ServiceReply {
    ServiceReply::refused(PluginRpcError::refused(kind, message))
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
        Err(err) => ServiceReply::refused(err.to_rpc_error()),
    }
}

fn caller_id(plugin: &str) -> String {
    format!("plugin:{plugin}")
}

/// Answers plugins from the app's shared API host, as the caller `plugin:<id>`.
#[derive(Clone)]
pub(super) struct AppPluginApi {
    pub shared: Arc<Shared>,
    pub programs: Arc<PluginPrograms>,
    pub relay: Arc<PluginHttpRelay>,
    pub news: UnboundedSender<PluginNews>,
}

impl PluginApi for AppPluginApi {
    fn answer(
        &self,
        call: &PluginCall,
        request: ServiceCall,
        cx: &mut App,
    ) -> Option<ServiceReply> {
        match request {
            ServiceCall::ApiCall {
                operation,
                params_json,
            }
            | ServiceCall::FilesCall {
                operation,
                params_json,
            } => {
                let (api, call) = (self.clone(), call.clone());
                cx.defer(move |cx| api.call(call, &operation, &params_json, cx));
                None
            }
            ServiceCall::NetCall {
                operation,
                params_json,
            } => self.fetch(call, &operation, &params_json, cx),
            ServiceCall::SettingGet { id } => {
                let plugins = lock(&self.shared.plugins);
                let value = plugins
                    .get(call.plugin())
                    .and_then(|entry| entry.settings.get(&id));
                Some(match value {
                    Some(value) => answer(value),
                    None => refusal("not_found", "The setting isn’t set."),
                })
            }
            _ => Some(ServiceReply::refused(PluginRpcError::unknown_operation(
                "host service",
            ))),
        }
    }

    fn subscribe(&self, plugin: &str, event: &str, cx: &mut App) -> Result<(), PluginRpcError> {
        if PLUGIN_EVENTS.contains(&event) {
            return Ok(());
        }
        let caller = lock(&self.shared.plugins)
            .get(plugin)
            .map(|entry| plugin_caller(&entry.manifest))
            .ok_or_else(|| PluginRpcError::refused("unavailable", "Plugin is not running."))?;
        let (news, plugin) = (self.news.clone(), plugin.to_owned());
        let tell = Box::new(move |event: &ApiEvent| {
            let _ = news.unbounded_send(PluginNews::Api {
                plugin: plugin.clone(),
                event: event.name.clone(),
                data: event.data().clone(),
            });
        });
        if subscribe_caller(&caller, event, tell, cx) {
            Ok(())
        } else {
            let message = format!("there is no event “{event}”");
            Err(PluginRpcError::refused("not_found", message))
        }
    }

    fn marks(&self, plugin: &str, cx: &App) -> Vec<PluginMarks> {
        marks_of_caller(&caller_id(plugin), cx)
    }

    fn clear_marks(&self, plugin: &str, document: DocumentId, cx: &mut App) {
        clear_marks_of_caller(&caller_id(plugin), document, cx);
    }

    fn unit_ended(&self, plugin: &str, cx: &mut App) {
        let caller = caller_id(plugin);
        cx.defer(move |cx| end_open_group(&caller, cx));
    }

    fn stopped(&self, plugin: &str, cx: &mut App) {
        self.relay.cancel(plugin);
        clear_problems(&self.shared, plugin, &Value::Null);
        let caller = caller_id(plugin);
        cx.defer(move |cx| forget_caller(&caller, cx));
    }
}

impl AppPluginApi {
    fn fetch(
        &self,
        call: &PluginCall,
        operation: &str,
        params_json: &str,
        cx: &mut App,
    ) -> Option<ServiceReply> {
        if operation != "net.fetch" {
            let unknown = PluginRpcError::unknown_operation(operation);
            return Some(ServiceReply::refused(unknown));
        }
        let Ok(params) = serde_json::from_str::<Value>(params_json) else {
            return Some(refusal("invalid_params", "params aren't JSON"));
        };
        let plugin = call.plugin().to_owned();
        let hosts = lock(&self.shared.plugins)
            .get(&plugin)
            .map(|entry| entry.manifest.permissions.network_hosts.clone());
        let Some(hosts) = hosts else {
            return Some(refusal("unavailable", "Plugin is not running."));
        };
        if !plugins_may_connect(cx) {
            let message = "plugin network access is turned off in Settings";
            let refused = PluginRpcError::refused("refused", message).with_reason("network_off");
            return Some(ServiceReply::refused(refused));
        }
        let relay = Arc::clone(&self.relay);
        let send = move || match relay.fetch_api(&plugin, &hosts, &params) {
            Ok(response) => answer(&response),
            Err(error) => ServiceReply::refused(error.into_rpc_error()),
        };
        answer_later(call.clone(), send, cx);
        None
    }

    fn call(&self, call: PluginCall, operation: &str, params_json: &str, cx: &mut App) {
        let entry = lock(&self.shared.plugins).get(call.plugin()).cloned();
        let reply = match (entry, serde_json::from_str::<Value>(params_json)) {
            (None, _) => refusal("unavailable", "Plugin is not running."),
            (_, Err(_)) => refusal("invalid_params", "params aren't JSON"),
            (Some(entry), Ok(params)) if operation == "files.open" => {
                open_file(&entry, &params, cx)
            }
            (Some(entry), Ok(params)) => {
                match self.call_api(call.plugin(), &entry, operation, params, cx) {
                    PluginAnswer::Now(result) => answer_of(result),
                    PluginAnswer::Later(work) => {
                        return answer_later(call, move || answer_of(work()), cx);
                    }
                }
            }
        };
        answer_plugin(&call, &reply, cx);
    }

    // MUST KILL: a plugin's problems bypass the shared problems until the Problems panel shows those (#2379).
    fn call_api(
        &self,
        plugin: &str,
        entry: &PluginEntry,
        operation: &str,
        params: Value,
        cx: &mut App,
    ) -> PluginAnswer {
        let caller = plugin_caller(&entry.manifest);
        if !matches!(operation, "problems.set" | "problems.clear") {
            return call_for_plugin(caller, &self.programs, None, operation, params, cx);
        }
        let mut given = Problems::new();
        let outcome = call_for_plugin(
            caller,
            &self.programs,
            Some(&mut given),
            operation,
            params.clone(),
            cx,
        );
        if matches!(&outcome, PluginAnswer::Now(Ok(_))) {
            if operation == "problems.clear" {
                clear_problems(&self.shared, plugin, &params);
            } else if let Some(document) = params
                .get("document")
                .and_then(Value::as_u64)
                .or_else(|| active_document(cx))
            {
                take_problems(&self.shared, plugin, &params, document, &given);
            }
        }
        outcome
    }
}

fn active_document(cx: &App) -> Option<u64> {
    let workspace = cx.try_global::<WorkspaceHandle>()?;
    workspace.0.read(cx).active_document().map(|id| id.0)
}

fn open_file(entry: &PluginEntry, params: &Value, cx: &mut App) -> ServiceReply {
    let granted = |place: &str| {
        let (_, folder, writable) = entry.folders.iter().find(|(id, ..)| id == place)?;
        let folder = fs::canonicalize(folder).unwrap_or_else(|_| folder.clone());
        Some((folder, *writable))
    };
    match file_in_place(&entry.data_dir, granted, params) {
        Ok((path, writable)) => {
            let caller = caller_id(&entry.manifest.id);
            let path = path.to_string_lossy();
            let handle = with_api_host(cx, |api, _| api.grant_file(&caller, &path, writable));
            answer(&json!({ "file": handle }))
        }
        Err(message) => refusal("not_granted", message),
    }
}

/// Answers `call` with what `work` returns, which may block and so runs on its own thread.
fn answer_later(
    call: PluginCall,
    work: impl FnOnce() -> ServiceReply + Send + 'static,
    cx: &mut App,
) {
    let (done, ended) = oneshot::channel();
    thread::spawn(move || {
        let _ = done.send(work());
    });
    cx.spawn(async move |cx| {
        if let Ok(reply) = ended.await {
            cx.update(|cx| answer_plugin(&call, &reply, cx));
        }
    })
    .detach();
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

fn take_problems(shared: &Shared, plugin: &str, params: &Value, document: u64, given: &Problems) {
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
    lock(&shared.problem_sets)
        .entry(plugin.to_owned())
        .or_default()
        .insert(set.to_owned());
    shared.problems_changed();
}

fn clear_problems(shared: &Shared, plugin: &str, params: &Value) {
    let document = params.get("document").and_then(Value::as_u64);
    let sets: Vec<String> = match set_of(params) {
        Some(set) => vec![set.to_owned()],
        None => lock(&shared.problem_sets)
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
