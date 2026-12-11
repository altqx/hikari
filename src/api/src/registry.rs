use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::OnceLock;

use hikari_document::DocumentId;
use hikari_plugin_protocol::PluginRpcError;
use serde_json::{Map, Value};

use crate::events::{ApiEvent, EventBus, EventCallback};
use crate::host::ApiHost;
use crate::operations::dispatch_operation;
use crate::reference::FROZEN_REFERENCE_JSON;
use crate::schema::{check_schema, validate};
use crate::undo_groups::UndoGroups;

pub const API_VERSION: i64 = 1;
pub const PROJECT_FOLDER_HANDLE: &str = "project";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Access {
    Read,
    Write,
}

impl Access {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
        }
    }
}

pub mod errors {
    pub const UNKNOWN_OPERATION: &str = "unknown_operation";
    pub const INVALID_PARAMS: &str = "invalid_params";
    pub const NOT_FOUND: &str = "not_found";
    pub const NOT_GRANTED: &str = "not_granted";
    pub const UNAVAILABLE: &str = "unavailable";
    pub const STALE_REVISION: &str = "stale_revision";
    pub const READ_ONLY: &str = "read_only";
    pub const PROTECTED: &str = "protected";
    pub const REFUSED: &str = "refused";
    pub const BUSY: &str = "busy";
}

#[derive(Clone, Debug, PartialEq)]
pub struct ApiError {
    pub code: String,
    pub message: String,
    pub data: Value,
}

impl ApiError {
    pub fn new(code: impl Into<String>, message: impl Into<String>) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data: Value::Object(Map::new()),
        }
    }

    pub fn with_data(code: impl Into<String>, message: impl Into<String>, data: Value) -> Self {
        Self {
            code: code.into(),
            message: message.into(),
            data,
        }
    }

    pub fn to_rpc_error(&self) -> PluginRpcError {
        let code = match self.code.as_str() {
            errors::UNKNOWN_OPERATION => -32601,
            errors::INVALID_PARAMS => -32602,
            errors::NOT_GRANTED => -32001,
            errors::NOT_FOUND => -32004,
            errors::STALE_REVISION => -32009,
            errors::BUSY => -32010,
            _ => -32000,
        };
        PluginRpcError {
            code,
            kind: self.code.clone(),
            message: self.message.clone(),
        }
    }
}

pub type ApiResult = Result<Value, ApiError>;

pub fn fail(code: &str, message: impl Into<String>) -> ApiResult {
    Err(ApiError::new(code, message))
}

pub fn fail_with(code: &str, message: impl Into<String>, data: Value) -> ApiResult {
    Err(ApiError::with_data(code, message, data))
}

#[derive(Clone, Debug, Default)]
pub struct Caller {
    pub id: String,
    pub label: String,
    pub all_documents: bool,
    pub attached: Vec<DocumentId>,
    pub reviewed: bool,
    pub skills: bool,
    pub project: String,
    pub script_approved: bool,
    pub programs: bool,
    pub vcs_read: bool,
    pub presence: bool,
    pub approved_package: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedFile {
    pub handle: String,
    pub name: String,
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct GrantedFolder {
    pub handle: String,
    pub name: String,
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Debug)]
pub struct OperationSpec {
    pub name: String,
    pub access: Access,
    pub summary: String,
    pub since: i64,
    pub deprecated_in: Option<i64>,
    pub params: Value,
    pub result: Value,
    pub fast_empty_params: bool,
}

#[derive(Clone, Debug)]
pub struct EventSpec {
    pub name: String,
    pub summary: String,
    pub since: i64,
    pub data: Value,
}

/// Frozen API v1 schema registry loaded once from `reference-v1.json`.
pub struct Registry {
    defs: Map<String, Value>,
    operations: Vec<OperationSpec>,
    op_index: HashMap<String, usize>,
    events: Vec<EventSpec>,
    event_index: HashMap<String, usize>,
}

impl Registry {
    pub fn global() -> &'static Self {
        static REGISTRY: OnceLock<Registry> = OnceLock::new();
        REGISTRY.get_or_init(Self::load_v1)
    }

    fn load_v1() -> Self {
        let root: Value =
            serde_json::from_str(FROZEN_REFERENCE_JSON).expect("embedded reference-v1.json valid");
        let defs = root
            .get("$defs")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();

        let mut operations = Vec::new();
        let mut op_index = HashMap::new();
        if let Some(ops) = root.get("operations").and_then(Value::as_array) {
            for op in ops {
                let name = op["name"].as_str().unwrap_or("").to_owned();
                let access = if op["access"].as_str() == Some("write") {
                    Access::Write
                } else {
                    Access::Read
                };
                let summary = op["summary"].as_str().unwrap_or("").to_owned();
                let since = op["since"].as_i64().unwrap_or(1);
                let deprecated_in = op.get("deprecatedIn").and_then(Value::as_i64);
                let params = op["params"].clone();
                let result = op["result"].clone();
                let fast_empty_params = accepts_empty_object(&params);
                let idx = operations.len();
                op_index.insert(name.clone(), idx);
                operations.push(OperationSpec {
                    name,
                    access,
                    summary,
                    since,
                    deprecated_in,
                    params,
                    result,
                    fast_empty_params,
                });
            }
        }

        let mut events = Vec::new();
        let mut event_index = HashMap::new();
        if let Some(evs) = root.get("events").and_then(Value::as_array) {
            for ev in evs {
                let name = ev["name"].as_str().unwrap_or("").to_owned();
                let summary = ev["summary"].as_str().unwrap_or("").to_owned();
                let since = ev["since"].as_i64().unwrap_or(1);
                let data = ev["data"].clone();
                let idx = events.len();
                event_index.insert(name.clone(), idx);
                events.push(EventSpec {
                    name,
                    summary,
                    since,
                    data,
                });
            }
        }

        Self {
            defs,
            operations,
            op_index,
            events,
            event_index,
        }
    }

    pub fn defs(&self) -> &Map<String, Value> {
        &self.defs
    }

    pub fn operations(&self) -> &[OperationSpec] {
        &self.operations
    }

    pub fn events(&self) -> &[EventSpec] {
        &self.events
    }

    #[inline]
    pub fn find(&self, name: &str) -> Option<&OperationSpec> {
        self.op_index.get(name).map(|&i| &self.operations[i])
    }

    #[inline]
    pub fn find_event(&self, name: &str) -> Option<&EventSpec> {
        self.event_index.get(name).map(|&i| &self.events[i])
    }

    pub fn check_all(&self) -> Vec<String> {
        let mut problems = Vec::new();
        for (name, schema) in &self.defs {
            if let Some(err) = check_schema(schema, &self.defs) {
                problems.push(format!("$defs/{name}: {err}"));
            }
        }
        for op in &self.operations {
            if let Some(err) = check_schema(&op.params, &self.defs) {
                problems.push(format!("{} params: {err}", op.name));
            }
            if let Some(err) = check_schema(&op.result, &self.defs) {
                problems.push(format!("{} result: {err}", op.name));
            }
        }
        for ev in &self.events {
            if let Some(err) = check_schema(&ev.data, &self.defs) {
                problems.push(format!("{} data: {err}", ev.name));
            }
        }
        problems
    }
}

fn accepts_empty_object(schema: &Value) -> bool {
    let Some(obj) = schema.as_object() else {
        return schema.as_bool() == Some(true);
    };
    if obj.contains_key("$ref")
        || obj.contains_key("oneOf")
        || obj.contains_key("anyOf")
        || obj.contains_key("const")
        || obj.contains_key("enum")
    {
        return false;
    }
    if let Some(ty) = obj.get("type") {
        let ok = ty.as_str() == Some("object")
            || ty
                .as_array()
                .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("object")));
        if !ok {
            return false;
        }
    }
    obj.get("required")
        .and_then(Value::as_array)
        .is_none_or(Vec::is_empty)
}

#[derive(Default)]
pub(crate) struct CallerGrants {
    pub files: Vec<GrantedFile>,
    pub file_by_path: HashMap<String, usize>,
    pub file_by_handle: HashMap<String, usize>,
    pub folders: Vec<GrantedFolder>,
    pub folder_by_path: HashMap<String, usize>,
    pub folder_by_handle: HashMap<String, usize>,
}

impl CallerGrants {
    #[inline]
    pub fn find_file(&self, handle: &str) -> Option<&GrantedFile> {
        self.file_by_handle.get(handle).map(|&i| &self.files[i])
    }

    #[inline]
    pub fn find_folder(&self, handle: &str) -> Option<&GrantedFolder> {
        self.folder_by_handle.get(handle).map(|&i| &self.folders[i])
    }
}

pub struct Api {
    registry: &'static Registry,
    grants: HashMap<String, CallerGrants>,
    next_grant: u64,
    groups: UndoGroups,
    events: EventBus,
    writing: bool,
    writing_caller: Option<String>,
}

impl Default for Api {
    fn default() -> Self {
        Self::new()
    }
}

impl Api {
    pub fn new() -> Self {
        Self {
            registry: Registry::global(),
            grants: HashMap::new(),
            next_grant: 1,
            groups: UndoGroups::new(),
            events: EventBus::new(),
            writing: false,
            writing_caller: None,
        }
    }

    pub fn registry() -> &'static Registry {
        Registry::global()
    }

    pub fn call(
        &mut self,
        host: &mut ApiHost<'_>,
        caller: &Caller,
        operation_name: &str,
        params: &Value,
    ) -> ApiResult {
        let Some(op) = self.registry.find(operation_name) else {
            return fail(
                errors::UNKNOWN_OPERATION,
                format!("No API operation is named \"{operation_name}\"."),
            );
        };

        let is_empty_obj = params.as_object().is_some_and(Map::is_empty);
        if !(is_empty_obj && op.fast_empty_params) {
            let empty = Value::Object(Map::new());
            let given = if params.is_null() { &empty } else { params };
            if !(given.as_object().is_some_and(Map::is_empty) && op.fast_empty_params)
                && let Some(failure) = validate(&op.params, given, self.registry.defs())
            {
                return fail_with(
                    errors::INVALID_PARAMS,
                    format!(
                        "{}: {}",
                        if failure.path.is_empty() {
                            "params"
                        } else {
                            &failure.path
                        },
                        failure.message
                    ),
                    serde_json::json!({ "path": failure.path }),
                );
            }
        }

        if op.access == Access::Read {
            return dispatch_operation(self, host, caller, operation_name, params);
        }

        if self.writing {
            return fail(
                errors::BUSY,
                "Another write is applying; try again after it.",
            );
        }
        self.writing = true;
        self.writing_caller = Some(caller.id.clone());
        let result = dispatch_operation(self, host, caller, operation_name, params);
        self.writing = false;
        self.writing_caller = None;
        if let Some(docs) = host.documents.as_deref() {
            self.groups.wrote(&caller.id, docs);
        }
        result
    }

    pub fn end_group(&mut self, caller_id: &str, host: &mut ApiHost<'_>) {
        if let Some(docs) = host.documents.as_deref_mut() {
            self.groups.end(caller_id, docs);
        }
    }

    pub fn grant_file(&mut self, caller_id: &str, path: &str, writable: bool) -> String {
        let grants = self.grants.entry(caller_id.to_owned()).or_default();
        if let Some(&idx) = grants.file_by_path.get(path) {
            let file = &mut grants.files[idx];
            file.writable = writable;
            return file.handle.clone();
        }
        let handle = format!("f{}", self.next_grant);
        self.next_grant += 1;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let idx = grants.files.len();
        grants.file_by_path.insert(path.to_owned(), idx);
        grants.file_by_handle.insert(handle.clone(), idx);
        grants.files.push(GrantedFile {
            handle: handle.clone(),
            name,
            path: path.to_owned(),
            writable,
        });
        handle
    }

    pub fn grant_folder(&mut self, caller_id: &str, path: &str, writable: bool) -> String {
        let grants = self.grants.entry(caller_id.to_owned()).or_default();
        if let Some(&idx) = grants.folder_by_path.get(path) {
            let folder = &mut grants.folders[idx];
            folder.writable = writable;
            return folder.handle.clone();
        }
        let handle = format!("d{}", self.next_grant);
        self.next_grant += 1;
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path).to_owned();
        let idx = grants.folders.len();
        grants.folder_by_path.insert(path.to_owned(), idx);
        grants.folder_by_handle.insert(handle.clone(), idx);
        grants.folders.push(GrantedFolder {
            handle: handle.clone(),
            name,
            path: path.to_owned(),
            writable,
        });
        handle
    }

    pub fn revoke_files(&mut self, caller_id: &str) {
        self.grants.remove(caller_id);
    }

    #[inline]
    pub fn granted_path(&self, caller_id: &str, handle: &str) -> Option<&str> {
        self.grants
            .get(caller_id)?
            .find_file(handle)
            .map(|f| f.path.as_str())
    }

    pub fn write_target(&self, caller: &Caller, params: &Value) -> Option<String> {
        if let Some(file) = params.get("file").and_then(Value::as_str) {
            return self.granted_path(&caller.id, file).map(str::to_owned);
        }
        let folder = params.get("folder").and_then(Value::as_str)?;
        let rel = params.get("path").and_then(Value::as_str)?;
        let mut root: Option<&str> = None;
        if caller.reviewed && !caller.project.is_empty() && folder == PROJECT_FOLDER_HANDLE {
            root = Some(caller.project.as_str());
        }
        if let Some(grants) = self.grants.get(&caller.id)
            && let Some(found) = grants.find_folder(folder)
        {
            root = Some(found.path.as_str());
        }
        let root = root?;
        let mut joined = PathBuf::from(root);
        joined.push(rel);
        Some(joined.to_string_lossy().into_owned())
    }

    pub(crate) fn caller_grants(&self, caller_id: &str) -> Option<&CallerGrants> {
        self.grants.get(caller_id)
    }

    pub(crate) fn groups_mut(&mut self) -> &mut UndoGroups {
        &mut self.groups
    }

    pub fn subscribe(
        &mut self,
        caller: &Caller,
        events: impl IntoIterator<Item = String>,
        callback: EventCallback,
    ) -> u64 {
        let attached = caller.attached.iter().map(|d| d.0).collect();
        self.events.subscribe(
            caller.id.clone(),
            caller.all_documents,
            attached,
            events,
            callback,
        )
    }

    pub fn unsubscribe(&mut self, id: u64) {
        self.events.unsubscribe(id);
    }

    pub fn unsubscribe_caller(&mut self, caller_id: &str) {
        self.events.unsubscribe_caller(caller_id);
    }

    pub fn document_changed(&mut self, host: &mut ApiHost<'_>, document: DocumentId) {
        let editing_target = host
            .documents
            .as_deref()
            .and_then(|d| d.editing_target())
            .map(|d| d.0);
        if let Some(docs) = host.documents.as_deref_mut() {
            self.groups
                .changed(document, self.writing_caller.as_deref(), docs);
        }

        let mut changed_sources = Vec::new();
        if let (Some(docs), Some(problems)) =
            (host.documents.as_deref(), host.problems.as_deref_mut())
            && let Some(session) = docs.session(document)
        {
            changed_sources = problems.refresh(document, session.document());
        }

        if self.events.has_listener("document.changed")
            && let Some(docs) = host.documents.as_deref()
            && let Some(session) = docs.session(document)
        {
            let revision = session.revision();
            let step_bytes = session.step_name(session.history_cursor()).unwrap_or(&[]);
            let step = String::from_utf8_lossy(step_bytes);
            let step_json =
                serde_json::to_string(step.as_ref()).unwrap_or_else(|_| "\"\"".to_owned());
            let dumped = format!(
                "{{\"document\":{},\"revision\":{},\"step\":{}}}",
                document.0, revision, step_json
            );
            let event = ApiEvent::from_dumped("document.changed", Some(document.0), dumped);
            self.events.emit(&event, editing_target);
        }

        if !changed_sources.is_empty() && self.events.has_listener("problems.changed") {
            let event = ApiEvent::new(
                "problems.changed",
                Some(document.0),
                serde_json::json!({
                    "document": document.0,
                    "sources": changed_sources,
                }),
            );
            self.events.emit(&event, editing_target);
        }
    }

    pub fn problems_changed(
        &mut self,
        editing_target: Option<DocumentId>,
        document: DocumentId,
        sources: &[String],
    ) {
        if !self.events.has_listener("problems.changed") {
            return;
        }
        let event = ApiEvent::new(
            "problems.changed",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "sources": sources,
            }),
        );
        self.events.emit(&event, editing_target.map(|d| d.0));
    }

    pub fn selection_changed(&mut self, host: &ApiHost<'_>, document: DocumentId) {
        if !self.events.has_listener("selection.changed") {
            return;
        }
        let Some(docs) = host.documents.as_deref() else {
            return;
        };
        let Some(session) = docs.session(document) else {
            return;
        };
        let sel = session.selection();
        let selected: Vec<u64> = sel.selected.iter().map(|id| id.0).collect();
        let active = sel.active.map(|id| id.0);
        let event = ApiEvent::new(
            "selection.changed",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "revision": session.revision(),
                "active": active,
                "selected": selected,
            }),
        );
        self.events.emit(&event, docs.editing_target().map(|d| d.0));
    }

    pub fn documents_changed(&mut self, host: &ApiHost<'_>) {
        if !self.events.has_listener("documents.changed") {
            return;
        }
        let Some(docs) = host.documents.as_deref() else {
            return;
        };
        let ids: Vec<u64> = docs.documents().into_iter().map(|d| d.id.0).collect();
        let target = docs.editing_target().map(|d| d.0);
        let event = ApiEvent::new(
            "documents.changed",
            None,
            serde_json::json!({
                "documents": ids,
                "editingTarget": target,
            }),
        );
        self.events.emit(&event, target);
    }

    pub fn document_saved(
        &mut self,
        editing_target: Option<DocumentId>,
        document: DocumentId,
        path: &str,
        revision: u64,
    ) {
        if !self.events.has_listener("document.saved") {
            return;
        }
        let event = ApiEvent::new(
            "document.saved",
            Some(document.0),
            serde_json::json!({
                "document": document.0,
                "path": path,
                "revision": revision,
            }),
        );
        self.events.emit(&event, editing_target.map(|d| d.0));
    }

    pub fn program_output(
        &mut self,
        caller_id: &str,
        process: &str,
        stream: &str,
        data: &str,
        encoding: &str,
    ) {
        if !self.events.has_listener("program.output") {
            return;
        }
        let event = ApiEvent::new(
            "program.output",
            None,
            serde_json::json!({
                "process": process,
                "stream": stream,
                "data": data,
                "encoding": encoding,
            }),
        );
        self.events.emit_for_caller(caller_id, &event);
    }

    pub fn program_exited(
        &mut self,
        caller_id: &str,
        process: &str,
        exit_code: i32,
        stopped: bool,
    ) {
        if !self.events.has_listener("program.exited") {
            return;
        }
        let event = ApiEvent::new(
            "program.exited",
            None,
            serde_json::json!({
                "process": process,
                "exitCode": exit_code,
                "stopped": stopped,
            }),
        );
        self.events.emit_for_caller(caller_id, &event);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: ApiRegistry.EveryOperationIsWellFormed
    #[test]
    fn every_operation_is_well_formed() {
        let reg = Api::registry();
        assert_eq!(reg.check_all(), Vec::<String>::new());
        assert_eq!(reg.operations().len(), 93);
        let mut names = std::collections::HashSet::new();
        for op in reg.operations() {
            assert!(names.insert(op.name.as_str()), "duplicate op {}", op.name);
            assert!(!op.summary.is_empty(), "empty summary for {}", op.name);
            assert!(op.since >= 1, "bad since for {}", op.name);
        }
    }

    // parity: ApiRegistry.ReadsAreMarkedRead
    #[test]
    fn reads_are_marked_read() {
        let reg = Api::registry();
        for name in [
            "api.version",
            "documents.list",
            "documents.get",
            "lines.list",
            "lines.get",
            "lines.find",
            "styles.list",
            "info.list",
            "selection.get",
            "files.list",
            "files.read",
            "skills.list",
            "skills.read",
            "problems.list",
            "marks.list",
            "plugins.list",
            "plugins.manifest",
            "project.info",
            "vcs.refs",
            "vcs.show",
        ] {
            let op = reg.find(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(op.access, Access::Read, "{name} should be read");
        }
    }

    // parity: ApiRegistry.WritesAreMarkedWrite
    #[test]
    fn writes_are_marked_write() {
        let reg = Api::registry();
        for name in [
            "document.apply",
            "selection.set",
            "document.group_begin",
            "document.group_end",
            "files.write",
            "problems.set",
            "problems.clear",
            "problems.fix",
            "marks.set",
            "marks.clear",
            "presence.set_text",
            "plugins.install",
            "plugins.scaffold",
            "plugins.run",
            "status_items.set",
        ] {
            let op = reg.find(name).unwrap_or_else(|| panic!("missing {name}"));
            assert_eq!(op.access, Access::Write, "{name} should be write");
        }
    }

    // parity: ApiRegistry.EveryEventIsWellFormed
    #[test]
    fn every_event_is_well_formed() {
        let reg = Api::registry();
        assert_eq!(reg.events().len(), 11);
        let mut names = std::collections::HashSet::new();
        for ev in reg.events() {
            assert!(
                names.insert(ev.name.as_str()),
                "duplicate event {}",
                ev.name
            );
            assert!(!ev.summary.is_empty(), "empty summary for {}", ev.name);
            assert!(ev.since >= 1, "bad since for {}", ev.name);
        }
    }
}
