use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::{Arc, Mutex};

use hikari_api::{
    APP_SETTINGS, AiReviewHost, Api, ApiEvent, ApiHost, ApiResult, AutomationHost, Caller,
    CommandHost, CommandState, DocumentHost, LuaRun, MacroInfo, MacroRequest, MacroStart,
    PanelHost, PanelState, PluginCommandInfo, PluginHost, PluginReview, PluginRun, PluginState,
    SettingInfo, SettingRefusal, SettingsHost, SkillTiers, StagedFile, StatusItemChange,
    StatusItemSet, WorkspaceDocument, errors, validate,
};
use hikari_ass::load_ass;
use hikari_document::{
    ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument, same_line_fields,
};
use hikari_hss_session::open_hss_file;
use hikari_settings::{
    MemoryStorage, SETTING_DEFINITIONS, SettingDisposition, SettingScope, SettingType,
    SettingValue, Settings, UNREAD_SETTINGS,
};
use hikari_subtitle::LineId;
use serde_json::{Value, json};

const ALPHA: &[u8] = concat!(
    "[Script Info]\n",
    "Title: alpha\n",
    "ScriptType: v4.00+\n",
    "PlayResX: 1920\n",
    "\n",
    "[V4+ Styles]\n",
    "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, ",
    "Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, ",
    "MarginR, MarginV, Encoding\n",
    "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
    "Style: Sign,Verdana,32,&H0000FFFF,&H000000FF,&H00000000,&H80000000,-1,0,0,0,100,100,0,0,3,0,0,8,0,0,40,1\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:01.00,0:00:02.00,Default,Ann,0,0,0,,Hello there\n",
    "Comment: 0,0:00:03.00,0:00:04.00,Sign,,0,0,0,note,a sign note\n",
    "Dialogue: 1,0:00:05.00,0:00:06.50,Default,Bob,10,20,30,,General Kenobi\n",
)
.as_bytes();

const BETA: &[u8] = concat!(
    "[Script Info]\n",
    "Title: beta\n",
    "ScriptType: v4.00+\n",
    "\n",
    "[Events]\n",
    "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,other\n",
)
.as_bytes();

fn ai_caller() -> Caller {
    Caller {
        id: "test.ai".to_owned(),
        label: "Test AI".to_owned(),
        all_documents: true,
        skills: true,
        ..Caller::default()
    }
}

fn plugin_caller() -> Caller {
    Caller {
        id: "plugin:test".to_owned(),
        label: "Test plugin".to_owned(),
        ..Caller::default()
    }
}

struct SharedDocs {
    order: Vec<DocumentId>,
    titles: BTreeMap<DocumentId, String>,
    paths: BTreeMap<DocumentId, Option<String>>,
    sessions: BTreeMap<DocumentId, DocumentSession>,
    target: Option<DocumentId>,
    reference: Option<DocumentId>,
    commits: usize,
}

impl SharedDocs {
    fn new() -> Self {
        let mut s1 = DocumentSession::from_loaded(load_ass(ALPHA));
        s1.set_selection(Selection {
            active: Some(LineId(3)),
            selected: BTreeSet::from([LineId(1), LineId(3)]),
            anchor: Some(LineId(3)),
            extent: Some(LineId(3)),
        });
        let s2 = DocumentSession::from_loaded(load_ass(BETA));
        let mut titles = BTreeMap::new();
        titles.insert(DocumentId(1), "a.ass".to_owned());
        titles.insert(DocumentId(2), "b.ass".to_owned());
        let mut paths = BTreeMap::new();
        paths.insert(DocumentId(1), Some("/subs/a.ass".to_owned()));
        paths.insert(DocumentId(2), None);
        let mut sessions = BTreeMap::new();
        sessions.insert(DocumentId(1), s1);
        sessions.insert(DocumentId(2), s2);
        Self {
            order: vec![DocumentId(1), DocumentId(2)],
            titles,
            paths,
            sessions,
            target: Some(DocumentId(1)),
            reference: None,
            commits: 0,
        }
    }

    fn remove(&mut self, id: DocumentId) {
        self.order.retain(|&d| d != id);
        self.sessions.remove(&id);
        self.titles.remove(&id);
        self.paths.remove(&id);
        if self.target == Some(id) {
            self.target = self.order.first().copied();
        }
    }
}

struct DirectDocs {
    docs: SharedDocs,
}

impl DirectDocs {
    fn new() -> Self {
        Self {
            docs: SharedDocs::new(),
        }
    }

    fn target(&self) -> &DocumentSession {
        let id = self.docs.target.unwrap();
        self.docs.sessions.get(&id).unwrap()
    }

    fn session(&self, id: DocumentId) -> &DocumentSession {
        self.docs.sessions.get(&id).unwrap()
    }

    fn session_mut(&mut self, id: DocumentId) -> &mut DocumentSession {
        self.docs.sessions.get_mut(&id).unwrap()
    }
}

impl DocumentHost for DirectDocs {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.docs
            .order
            .iter()
            .map(|&id| WorkspaceDocument {
                id,
                title: self.docs.titles.get(&id).cloned().unwrap_or_default(),
                path: self.docs.paths.get(&id).cloned().flatten(),
                plugin_format: None,
            })
            .collect()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.docs.target
    }

    fn reference(&self) -> Option<DocumentId> {
        self.docs.reference
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.docs.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.docs.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        if let Some(s) = self.docs.sessions.get_mut(&document) {
            s.set_selection(selection);
            true
        } else {
            false
        }
    }

    fn committed(&mut self, _document: DocumentId) {
        self.docs.commits += 1;
    }
}

struct FakeCommands {
    can_undo: bool,
    ran: Vec<String>,
}

impl FakeCommands {
    fn new() -> Self {
        Self {
            can_undo: false,
            ran: Vec::new(),
        }
    }
}

impl CommandHost for FakeCommands {
    fn state(&self, command: &str) -> Option<CommandState> {
        match command {
            "GLOBAL_SAVE_SUBS" => Some(CommandState {
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Ctrl-S".to_owned()],
            }),
            "GLOBAL_UNDO" => Some(CommandState {
                enabled: self.can_undo,
                disabled_reason: if self.can_undo {
                    String::new()
                } else {
                    "Nothing to undo".to_owned()
                },
                keys: vec!["Ctrl-Z".to_owned()],
            }),
            _ => None,
        }
    }

    fn run(&mut self, command: &str) -> bool {
        self.ran.push(command.to_owned());
        if command == "GLOBAL_UNDO" {
            return self.can_undo;
        }
        true
    }
}

struct FakePanels {
    states: Vec<PanelState>,
}

impl Default for FakePanels {
    fn default() -> Self {
        Self {
            states: vec![
                PanelState {
                    id: "Grid".to_owned(),
                    title: "Subtitles grid".to_owned(),
                    open: true,
                    floating: false,
                    focused: true,
                },
                PanelState {
                    id: "Video".to_owned(),
                    title: "Video".to_owned(),
                    open: false,
                    floating: false,
                    focused: false,
                },
            ],
        }
    }
}

impl PanelHost for FakePanels {
    fn panels(&self) -> Vec<PanelState> {
        self.states.clone()
    }

    fn set_open(&mut self, panel: &str, open: bool) -> bool {
        for p in &mut self.states {
            if p.id == panel {
                p.open = open;
                if !open {
                    p.focused = false;
                }
                return true;
            }
        }
        false
    }

    fn focus(&mut self, panel: &str) -> bool {
        let mut found = false;
        for p in &mut self.states {
            p.focused = p.id == panel;
            if p.focused {
                p.open = true;
                found = true;
            }
        }
        found
    }
}

struct FakeAutomation;

impl AutomationHost for FakeAutomation {
    fn macros(&self) -> Vec<MacroInfo> {
        vec![
            MacroInfo {
                script: "Fade signs".to_owned(),
                file: "fade.lua".to_owned(),
                macro_name: "Fade".to_owned(),
                ordinal: 0,
                description: "Fades signs in".to_owned(),
                enabled: true,
                disabled_reason: String::new(),
                keys: Vec::new(),
            },
            MacroInfo {
                script: "Fade signs".to_owned(),
                file: "fade.lua".to_owned(),
                macro_name: "Shift".to_owned(),
                ordinal: 1,
                description: "Shifts".to_owned(),
                enabled: false,
                disabled_reason: "Not shown here.".to_owned(),
                keys: Vec::new(),
            },
            MacroInfo {
                script: "Dup".to_owned(),
                file: "dup.lua".to_owned(),
                macro_name: "Go".to_owned(),
                ordinal: 0,
                description: String::new(),
                enabled: true,
                disabled_reason: String::new(),
                keys: Vec::new(),
            },
        ]
    }

    fn run_macro(&mut self, _request: MacroRequest) -> Result<LuaRun, MacroStart> {
        Ok(LuaRun {
            outcome: "applied".to_owned(),
            ..LuaRun::default()
        })
    }
}

struct FakePlugins;

impl PluginHost for FakePlugins {
    fn plugins(&self) -> Vec<PluginState> {
        vec![PluginState {
            id: "org.example.word-count".to_owned(),
            name: "Word count".to_owned(),
            version: "0.1.0".to_owned(),
            source: "file".to_owned(),
            enabled: true,
            commands: vec![PluginCommandInfo {
                id: "count".to_owned(),
                title: "Count words".to_owned(),
                enabled: true,
                disabled_reason: String::new(),
                keys: Vec::new(),
            }],
            ..Default::default()
        }]
    }

    fn manifest(&self, _plugin: &str) -> Option<String> {
        None
    }

    fn run(&mut self, _plugin: &str, _command: &str, _via: &str) -> PluginRun {
        PluginRun::Ran
    }

    fn set_status_item(&mut self, _plugin: &str, _change: &StatusItemChange) -> StatusItemSet {
        StatusItemSet::Set
    }

    fn review(&mut self, _package: &str) -> Result<PluginReview, String> {
        Err("unused".to_owned())
    }

    fn install(&mut self, _package: &str, _digest: &str) -> Result<PluginReview, String> {
        Err("unused".to_owned())
    }
}

fn setting_value_to_json(val: &SettingValue) -> Value {
    match val {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(i) => Value::from(*i),
        SettingValue::Text(s) => Value::String(s.clone()),
        SettingValue::List(v) => Value::Array(v.iter().cloned().map(Value::String).collect()),
    }
}

fn json_to_setting_value(ty: SettingType, val: &Value) -> Option<SettingValue> {
    match ty {
        SettingType::Bool => val.as_bool().map(SettingValue::Bool),
        SettingType::Int => val.as_i64().map(SettingValue::Int),
        SettingType::String => val.as_str().map(|s| SettingValue::Text(s.to_owned())),
        SettingType::StringList => val.as_array().and_then(|arr| {
            arr.iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .map(SettingValue::List)
        }),
    }
}

fn scope_name(scope: SettingScope) -> &'static str {
    match scope {
        SettingScope::Profile => "profile",
        SettingScope::Collection => "collections",
        SettingScope::Workspace => "workspace",
    }
}

fn type_name(ty: SettingType) -> &'static str {
    match ty {
        SettingType::Bool => "boolean",
        SettingType::Int => "integer",
        SettingType::String => "string",
        SettingType::StringList => "stringList",
    }
}

struct FakeSettings {
    settings: Settings<MemoryStorage>,
    plugin_settings: Vec<SettingInfo>,
    opened: Vec<(String, bool)>,
}

impl Default for FakeSettings {
    fn default() -> Self {
        Self {
            settings: Settings::new(MemoryStorage::default()),
            plugin_settings: vec![
                SettingInfo {
                    key: "plugin.org.example.word-count.countSpaces".to_owned(),
                    title: "Count spaces".to_owned(),
                    value: json!(true),
                    default_value: json!(false),
                    setting_type: "boolean".to_owned(),
                    scope: "profile".to_owned(),
                    source: "org.example.word-count".to_owned(),
                    projectable: true,
                    secret: false,
                    user_only: false,
                },
                SettingInfo {
                    key: "plugin.org.example.word-count.goal".to_owned(),
                    title: "Goal".to_owned(),
                    value: json!(2.5),
                    default_value: json!(1.5),
                    setting_type: "number".to_owned(),
                    scope: "profile".to_owned(),
                    source: "org.example.word-count".to_owned(),
                    projectable: false,
                    secret: false,
                    user_only: false,
                },
                SettingInfo {
                    key: "plugin.org.example.word-count.token".to_owned(),
                    title: "Token".to_owned(),
                    value: Value::Null,
                    default_value: Value::Null,
                    setting_type: "secret".to_owned(),
                    scope: "profile".to_owned(),
                    source: "org.example.word-count".to_owned(),
                    projectable: false,
                    secret: true,
                    user_only: false,
                },
            ],
            opened: Vec::new(),
        }
    }
}

impl SettingsHost for FakeSettings {
    fn list(&self) -> Vec<SettingInfo> {
        SETTING_DEFINITIONS
            .iter()
            .filter(|def| {
                def.disposition == SettingDisposition::Mapped && !UNREAD_SETTINGS.contains(&def.id)
            })
            .map(|def| SettingInfo {
                key: def.id.to_owned(),
                title: if def.id == "grid.copyColumns" {
                    "Columns to copy".to_owned()
                } else {
                    String::new()
                },
                value: setting_value_to_json(&self.settings.value(def.id)),
                default_value: setting_value_to_json(&def.default.to_value()),
                setting_type: type_name(def.setting_type).to_owned(),
                scope: scope_name(def.scope).to_owned(),
                source: APP_SETTINGS.to_owned(),
                projectable: def.projectable(),
                secret: false,
                user_only: def.guard().is_some(),
            })
            .chain(self.plugin_settings.iter().cloned())
            .collect()
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), SettingRefusal> {
        if let Some(setting) = self.plugin_settings.iter_mut().find(|s| s.key == key) {
            if setting.setting_type == "boolean" && !value.is_boolean() {
                return Err(SettingRefusal::Invalid("expected boolean".to_owned()));
            }
            setting.value = value.clone();
            return Ok(());
        }
        SETTING_DEFINITIONS
            .iter()
            .find(|def| def.id == key)
            .and_then(|def| json_to_setting_value(def.setting_type, value))
            .and_then(|value| self.settings.set(key, value).ok())
            .ok_or(SettingRefusal::Refused)
    }

    fn open(&mut self, setting: &str, project: bool) {
        self.opened.push((setting.to_owned(), project));
    }
}

#[derive(Clone, Debug)]
struct RecordedChange {
    document: DocumentId,
    caller: String,
    name: String,
    changed_lines: BTreeSet<LineId>,
}

#[derive(Default)]
struct FakeReview {
    files: BTreeMap<String, Vec<u8>>,
    changes: Vec<RecordedChange>,
}

impl FakeReview {
    fn changes(&self, doc: DocumentId) -> Vec<&RecordedChange> {
        self.changes.iter().filter(|c| c.document == doc).collect()
    }

    fn pending_lines(&self, doc: DocumentId) -> usize {
        let mut lines = BTreeSet::new();
        for c in self.changes(doc) {
            lines.extend(c.changed_lines.iter().copied());
        }
        lines.len()
    }
}

impl AiReviewHost for FakeReview {
    fn stage_file(&mut self, file: StagedFile<'_>) {
        self.files.insert(file.path.to_owned(), file.after.to_vec());
    }

    fn staged(&self, path: &str) -> Option<Vec<u8>> {
        self.files.get(path).cloned()
    }

    fn record_document_edit(
        &mut self,
        document: DocumentId,
        _caller_id: &str,
        caller_label: &str,
        name: &str,
        before: &SubtitleDocument,
        _previous: ContentId,
        session: &DocumentSession,
    ) {
        let mut changed_lines = BTreeSet::new();
        for after_line in session.document().lines() {
            match before.line(after_line.id) {
                None => {
                    changed_lines.insert(after_line.id);
                }
                Some(old_line) => {
                    if !same_line_fields(old_line, after_line) {
                        changed_lines.insert(after_line.id);
                    }
                }
            }
        }
        for old_line in before.lines() {
            if session.document().line(old_line.id).is_none() {
                changed_lines.insert(old_line.id);
            }
        }
        self.changes.push(RecordedChange {
            document,
            caller: caller_label.to_owned(),
            name: name.to_owned(),
            changed_lines,
        });
    }
}

struct Harness {
    api: Api,
    docs: DirectDocs,
    commands: FakeCommands,
    panels: FakePanels,
    settings: FakeSettings,
    automation: FakeAutomation,
    plugins: FakePlugins,
    review: FakeReview,
    skills: SkillTiers,
    heard_ai: Arc<Mutex<Vec<Value>>>,
    heard_plugin: Arc<Mutex<Vec<Value>>>,
    saved: BTreeMap<String, Value>,
}

impl Harness {
    fn new() -> Self {
        let mut api = Api::new();
        let heard_ai = Arc::new(Mutex::new(Vec::new()));
        let heard_plugin = Arc::new(Mutex::new(Vec::new()));

        for (caller, sink) in [
            (ai_caller(), Arc::clone(&heard_ai)),
            (plugin_caller(), Arc::clone(&heard_plugin)),
        ] {
            api.subscribe(
                &caller,
                Vec::<String>::new(),
                Box::new(move |ev: &ApiEvent| {
                    let reg = Api::registry();
                    let ev_spec = reg
                        .find_event(&ev.name)
                        .unwrap_or_else(|| panic!("unknown event {}", ev.name));
                    if let Some(failure) = validate(&ev_spec.data, ev.data(), reg.defs()) {
                        panic!(
                            "event {} breaks schema at {}: {}",
                            ev.name, failure.path, failure.message
                        );
                    }
                    sink.lock()
                        .unwrap()
                        .push(json!({ "event": ev.name, "data": ev.data() }));
                }),
            );
        }

        Self {
            api,
            docs: DirectDocs::new(),
            commands: FakeCommands::new(),
            panels: FakePanels::default(),
            settings: FakeSettings::default(),
            automation: FakeAutomation,
            plugins: FakePlugins,
            review: FakeReview::default(),
            skills: SkillTiers::new(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/skills")),
            heard_ai,
            heard_plugin,
            saved: BTreeMap::new(),
        }
    }

    fn call(&mut self, caller: &Caller, op: &str, params: &Value) -> ApiResult {
        self.commands.can_undo = self
            .docs
            .docs
            .target
            .and_then(|id| self.docs.docs.sessions.get(&id))
            .is_some_and(DocumentSession::can_undo);
        let ran_before = self.commands.ran.len();
        let panels_before = self.panels.states.clone();

        let mut host = ApiHost {
            documents: Some(&mut self.docs),
            commands: Some(&mut self.commands),
            panels: Some(&mut self.panels),
            settings: Some(&mut self.settings),
            automation: Some(&mut self.automation),
            plugins: Some(&mut self.plugins),
            review: Some(&mut self.review),
            skills: Some(&self.skills),
            ..Default::default()
        };
        let res = self.api.call(&mut host, caller, op, params);

        if let Some(command) = self.commands.ran.get(ran_before).cloned() {
            if command == "GLOBAL_UNDO"
                && let Some(target) = self.docs.docs.target
                && let Some(session) = self.docs.docs.sessions.get_mut(&target)
                && session.undo()
            {
                let mut host = ApiHost {
                    documents: Some(&mut self.docs),
                    ..Default::default()
                };
                self.api.document_changed(&mut host, target);
            }
            self.api.command_ran(&command, res.is_ok());
        }
        for before in panels_before {
            if !self.panels.states.contains(&before) {
                let host = ApiHost {
                    panels: Some(&mut self.panels),
                    ..Default::default()
                };
                self.api.panel_changed(&host, &before.id);
            }
        }

        if let Ok(ref value) = res {
            let reg = Api::registry();
            if let Some(spec) = reg.find(op)
                && let Some(failure) = validate(&spec.result, value, reg.defs())
            {
                panic!(
                    "{op} result breaks schema at {}: {}\n{}",
                    failure.path,
                    failure.message,
                    serde_json::to_string_pretty(value).unwrap()
                );
            }
        }
        res
    }

    fn substitute(&self, value: &Value) -> Value {
        match value {
            Value::String(s) if s.starts_with('$') => self
                .saved
                .get(&s[1..])
                .cloned()
                .unwrap_or_else(|| value.clone()),
            Value::Array(arr) => Value::Array(arr.iter().map(|v| self.substitute(v)).collect()),
            Value::Object(obj) => Value::Object(
                obj.iter()
                    .map(|(k, v)| (k.clone(), self.substitute(v)))
                    .collect(),
            ),
            _ => value.clone(),
        }
    }

    fn run_script(&mut self, name: &str, text: &str) -> usize {
        let mut steps = 0;
        for (idx, raw_line) in text.lines().enumerate() {
            if raw_line.trim().is_empty() {
                continue;
            }
            let where_at = format!("{name}:{}", idx + 1);
            let line: Value =
                serde_json::from_str(raw_line).unwrap_or_else(|e| panic!("{where_at}: {e}"));
            if let Some(expected_events) = line.get("events") {
                let is_plugin = line.get("as").and_then(Value::as_str) == Some("plugin");
                let sink = if is_plugin {
                    &self.heard_plugin
                } else {
                    &self.heard_ai
                };
                let heard = Value::Array(std::mem::take(&mut *sink.lock().unwrap()));
                let expected = self.substitute(expected_events);
                if let Some(prob) = subset_mismatch(&expected, &heard) {
                    panic!(
                        "{where_at} events: {prob}\nexpected: {expected}\nactual: {}",
                        serde_json::to_string_pretty(&heard).unwrap()
                    );
                }
                steps += 1;
                continue;
            }

            let op = line["call"]
                .as_str()
                .unwrap_or_else(|| panic!("{where_at}: missing call"));
            let caller = if line.get("as").and_then(Value::as_str) == Some("plugin") {
                plugin_caller()
            } else {
                ai_caller()
            };
            let params = line
                .get("params")
                .map(|p| self.substitute(p))
                .unwrap_or(Value::Null);
            let result = self.call(&caller, op, &params);
            let what = format!("{where_at} {op}");

            if let Some(code) = line.get("error").and_then(Value::as_str) {
                let err = result.unwrap_err_or_else(|v| {
                    panic!("{what}: expected error {code}, got {v}");
                });
                assert_eq!(err.code, code, "{what}: {}", err.message);
                assert!(!err.message.is_empty(), "{what}: empty error message");
                if let Some(expected_data) = line.get("errorData") {
                    let expected = self.substitute(expected_data);
                    if let Some(prob) = subset_mismatch(&expected, &err.data) {
                        panic!("{what}: errorData {prob}\nactual: {}", err.data);
                    }
                }
                steps += 1;
                continue;
            }

            let val = result.unwrap_or_else(|e| panic!("{what}: {}: {}", e.code, e.message));
            if let Some(expected) = line.get("result") {
                let sub = self.substitute(expected);
                if let Some(prob) = subset_mismatch(&sub, &val) {
                    panic!(
                        "{what}: {prob}\nexpected: {sub}\nactual: {}",
                        serde_json::to_string_pretty(&val).unwrap()
                    );
                }
            }
            if let Some(exact) = line.get("exact") {
                let sub = self.substitute(exact);
                assert_eq!(val, sub, "{what}");
            }
            if let Some(save) = line.get("save").and_then(Value::as_object) {
                for (k, ptr) in save {
                    let p = ptr.as_str().unwrap();
                    let found = val
                        .pointer(p)
                        .unwrap_or_else(|| panic!("{what}: nothing at {p} to save in {val}"));
                    self.saved.insert(k.clone(), found.clone());
                }
            }
            steps += 1;
        }
        steps
    }
}

trait UnwrapErrOrElse<T, E> {
    fn unwrap_err_or_else(self, f: impl FnOnce(T) -> E) -> E;
}

impl<T, E> UnwrapErrOrElse<T, E> for Result<T, E> {
    fn unwrap_err_or_else(self, f: impl FnOnce(T) -> E) -> E {
        match self {
            Ok(v) => f(v),
            Err(e) => e,
        }
    }
}

fn subset_mismatch(expected: &Value, actual: &Value) -> Option<String> {
    match (expected, actual) {
        (Value::Object(exp), Value::Object(act)) => {
            for (k, ev) in exp {
                let Some(av) = act.get(k) else {
                    return Some(format!("missing key \"{k}\""));
                };
                if let Some(sub) = subset_mismatch(ev, av) {
                    return Some(format!("/{k}{sub}"));
                }
            }
            None
        }
        (Value::Array(exp), Value::Array(act)) => {
            if exp.len() != act.len() {
                return Some(format!("expected {} items, got {}", exp.len(), act.len()));
            }
            for (i, (ev, av)) in exp.iter().zip(act.iter()).enumerate() {
                if let Some(sub) = subset_mismatch(ev, av) {
                    return Some(format!("/{i}{sub}"));
                }
            }
            None
        }
        _ => {
            if expected == actual {
                None
            } else {
                Some(format!(" expected {expected}, got {actual}"))
            }
        }
    }
}

fn document_text(session: &DocumentSession) -> String {
    let mut out = String::new();
    for line in session.document().lines() {
        out.push_str(&String::from_utf8_lossy(&line.text));
        out.push('|');
        out.push_str(&line.start.value.microseconds().to_string());
        out.push('\n');
    }
    out
}

fn apply_at(revision: u64, edits: Value) -> Value {
    json!({
        "revision": revision,
        "name": "Batch",
        "edits": edits,
    })
}

#[test]
fn write_scope() {
    let mut h = Harness::new();
    assert!(
        h.run_script(
            "scope_writes.jsonl",
            include_str!("scripts/scope_writes.jsonl")
        ) > 0
    );
}

#[test]
fn every_operation_answers_empty_params() {
    let mut h = Harness::new();
    let mut plugin = plugin_caller();
    plugin.vcs_read = true;
    plugin.vcs_write = true;
    plugin.hosts = true;
    let names: Vec<String> = Api::registry()
        .operations()
        .iter()
        .map(|op| op.name.clone())
        .collect();
    for name in names {
        let as_plugin = h.call(&plugin, &name, &json!({}));
        let result = h.call(&ai_caller(), &name, &json!({}));
        let plugin_allowed = match &as_plugin {
            Ok(_) => true,
            Err(e) => e.code == errors::UNAVAILABLE,
        };
        if let Err(err) = result
            && !(plugin_allowed && err.code == errors::NOT_GRANTED)
            && err.code != errors::UNAVAILABLE
        {
            assert_eq!(err.code, errors::INVALID_PARAMS, "{name}: {}", err.message);
        }
    }
}

#[test]
fn reads_change_nothing() {
    let mut h = Harness::new();
    let rev = h.docs.session(DocumentId(1)).revision();
    let hist = h.docs.session(DocumentId(1)).history_size();
    let sel = h.docs.session(DocumentId(1)).selection().clone();
    h.run_script("reads.jsonl", include_str!("scripts/reads.jsonl"));
    assert_eq!(h.docs.session(DocumentId(1)).revision(), rev);
    assert_eq!(h.docs.session(DocumentId(1)).history_size(), hist);
    assert_eq!(h.docs.session(DocumentId(1)).selection(), &sel);
}

#[test]
fn skills_script() {
    let mut h = Harness::new();
    assert!(h.run_script("skills.jsonl", include_str!("scripts/skills.jsonl")) > 0);
}

#[test]
fn documents_without_a_host() {
    let mut api = Api::new();
    let mut bare = ApiHost::default();
    for name in [
        "documents.list",
        "lines.list",
        "commands.list",
        "panels.list",
        "settings.list",
    ] {
        let err = api
            .call(&mut bare, &ai_caller(), name, &Value::Null)
            .unwrap_err();
        assert_eq!(err.code, errors::UNAVAILABLE, "{name}");
    }
}

#[test]
fn no_document_open() {
    let mut h = Harness::new();
    h.docs.docs.remove(DocumentId(1));
    h.docs.docs.remove(DocumentId(2));
    let err = h
        .call(&ai_caller(), "lines.list", &Value::Null)
        .unwrap_err();
    assert_eq!(err.code, errors::NOT_FOUND);
}

#[test]
fn the_draft_is_reported_not_committed() {
    let mut h = Harness::new();
    assert!(
        h.docs
            .session_mut(DocumentId(1))
            .edit_draft_text(LineId(3), b"typing".to_vec())
    );
    let summary = h.call(&ai_caller(), "documents.get", &Value::Null).unwrap();
    assert_eq!(summary["draftLine"], 3);
    let line = h
        .call(
            &ai_caller(),
            "lines.get",
            &json!({ "ids": [3], "fields": ["text"] }),
        )
        .unwrap();
    assert_eq!(line["lines"][0]["text"], "General Kenobi");
    assert!(h.docs.session(DocumentId(1)).draft_line().is_some());
}

#[test]
fn one_write_is_one_undo_step() {
    let mut h = Harness::new();
    let before = document_text(h.docs.target());
    let steps = h.docs.target().history_size();
    let rev = h.docs.target().revision();
    let applied = h
        .call(
            &ai_caller(),
            "document.apply",
            &apply_at(
                rev,
                json!([
                    {"op": "set_line", "line": 1, "fields": {"text": "one"}},
                    {"op": "set_line", "line": 2, "fields": {"start": 0}},
                    {"op": "insert_line", "before": 1, "fields": {"text": "zero"}},
                    {"op": "delete_line", "line": 3},
                    {"op": "set_info", "key": "Title", "value": "t"},
                ]),
            ),
        )
        .unwrap();
    assert_eq!(applied["changed"], true);
    assert_eq!(h.docs.target().history_size(), steps + 1);
    assert_eq!(
        h.docs.target().history_steps().last().unwrap().name,
        b"Test AI: Batch"
    );
    assert_eq!(h.docs.docs.commits, 1);
    assert_ne!(document_text(h.docs.target()), before);
    h.call(
        &ai_caller(),
        "commands.run",
        &json!({ "command": "GLOBAL_UNDO" }),
    )
    .unwrap();
    assert_eq!(document_text(h.docs.target()), before);
    assert_eq!(
        h.docs.target().document().script_info(b"Title"),
        Some(&b"alpha"[..])
    );
    assert!(!h.docs.target().can_undo());
}

#[test]
fn a_reviewed_callers_write_waits_in_the_review_and_a_plugins_does_not() {
    let mut h = Harness::new();
    let target = h.docs.docs.target.unwrap();
    let mut reviewed = ai_caller();
    reviewed.reviewed = true;
    let rev = h.docs.target().revision();
    h.call(
        &reviewed,
        "document.apply",
        &apply_at(
            rev,
            json!([{"op": "set_line", "line": 1, "fields": {"text": "one"}}]),
        ),
    )
    .unwrap();
    let changes = h.review.changes(target);
    assert_eq!(changes.len(), 1);
    assert_eq!(changes[0].caller, "Test AI");
    assert_eq!(changes[0].name, "Batch");
    assert_eq!(h.review.pending_lines(target), 1);

    let rev = h.docs.target().revision();
    h.call(
        &plugin_caller(),
        "document.apply",
        &apply_at(
            rev,
            json!([{"op": "set_line", "line": 2, "fields": {"text": "two"}}]),
        ),
    )
    .unwrap();
    assert_eq!(h.review.changes(target).len(), 1);
}

#[test]
fn blocks_list_gives_a_hss_as_it_is_now_and_keeps_unreadable_includes_back() {
    const EPISODE: &str = "HikariSub Source 1
include: op.hss 0:10
include: .env.hss

[style Default]
font: 48 Arial

[group g4h2k7ma] Cold open

@k3m5x2qa 1 2.5
style: Default
speaker: Hana
group: g4h2k7ma
forced
x-tool: a: b
> Hello

# a comment
[karaoke r6m2q4za] 5 8
style: Default
~ 0 hi
  + 20 |し
  fx: paint
/
~ 100 ka
kanji-style: Default
kanji:
  2 光

[graph h3m6k2qa] Sparkles
body:
  {

    \"nodes\": []
  }
";
    let include =
        |id: &str| format!("HikariSub Source 1\n\n@{id} 1 2\nstyle: Default\nsound\n> La\n");
    let folder = std::env::temp_dir().join(format!("hikari-api-blocks-{}", std::process::id()));
    std::fs::create_dir_all(&folder).unwrap();
    std::fs::write(folder.join("op.hss"), include("b2b3c4d5")).unwrap();
    std::fs::write(folder.join(".env.hss"), include("c2b3c4d5")).unwrap();
    let path = folder.join("ep.hss");
    let mut h = Harness::new();
    let opened = open_hss_file(EPISODE.as_bytes(), &path, None);
    let docs = &mut h.docs.docs;
    (docs.sessions).insert(DocumentId(1), DocumentSession::from_loaded(opened));
    (docs.paths).insert(DocumentId(1), Some(path.to_string_lossy().into_owned()));

    let ai = Caller {
        reviewed: true,
        project: folder.to_string_lossy().into_owned(),
        ..ai_caller()
    };
    let all = h.call(&ai, "blocks.list", &Value::Null).unwrap();
    let blocks = all["blocks"].as_array().unwrap();
    let heads: Vec<_> = blocks
        .iter()
        .map(|b| {
            json!([
                b["kind"],
                b["name"],
                b["start"],
                b["line"],
                b["includedFrom"]
            ])
        })
        .collect();
    assert_eq!(
        json!(heads),
        json!([
            ["line", null, 11000, 1, "op.hss"],
            ["line", null, 1000, 2, ".env.hss"],
            ["style", "Default", null, null, null],
            ["group", "Cold open", null, 3, null],
            ["line", null, 1000, 4, null],
            ["karaoke", null, 5000, 5, null],
            ["graph", "Sparkles", null, null, null],
        ])
    );
    assert_eq!(
        blocks[0]["fields"][1],
        json!({ "key": "sound", "value": true })
    );
    assert!(
        blocks[1].get("fields").is_none(),
        "ai.exclude keeps it back"
    );
    let fields = |block: &Value| -> Vec<Value> {
        let fields = block["fields"].as_array().unwrap().iter();
        fields.map(|f| json!([f["key"], f["value"]])).collect()
    };
    assert_eq!(
        json!(fields(&blocks[5])),
        json!([
            ["style", "Default"],
            ["~", "0 hi"],
            ["+", "20 |し"],
            ["fx", "paint"],
            ["/", true],
            ["~", "100 ka"],
            ["kanji-style", "Default"],
            ["kanji", "2 光"],
        ])
    );
    assert_eq!(
        json!(fields(&blocks[6])),
        json!([["body", "{\n\n  \"nodes\": []\n}"]])
    );

    let edit = json!([{ "op": "set_line", "line": 4, "fields": { "text": "Bye: now" } }]);
    h.call(
        &ai_caller(),
        "document.apply",
        &apply_at(all["revision"].as_u64().unwrap(), edit),
    )
    .unwrap();
    let line = json!({ "ids": ["k3m5x2qa"] });
    let edited = h.call(&ai, "blocks.list", &line).unwrap();
    assert_eq!(edited["total"], 1);
    assert_eq!(
        json!(fields(&edited["blocks"][0])),
        json!([
            ["style", "Default"],
            ["speaker", "Hana"],
            ["group", "g4h2k7ma"],
            ["forced", true],
            ["x-tool", "a: b"],
            [">", "Bye: now"],
        ])
    );

    let page = json!({ "kinds": ["line"], "offset": 0, "limit": 1 });
    let plugin = plugin_caller();
    let first = h.call(&plugin, "blocks.list", &page).unwrap();
    assert_eq!(
        (&first["total"], first["blocks"].as_array().unwrap().len()),
        (&json!(3), 1)
    );
    assert!(first["blocks"][0].get("fields").is_none(), "no grant");
    h.api
        .grant_folder(&plugin.id, &folder.to_string_lossy(), false);
    let granted = h.call(&plugin, "blocks.list", &page).unwrap();
    assert!(granted["blocks"][0].get("fields").is_some());

    for (params, code) in [
        (json!({ "kinds": ["lines"] }), errors::INVALID_PARAMS),
        (json!({ "ids": ["zzzzzzzz"] }), errors::NOT_FOUND),
    ] {
        assert_eq!(h.call(&ai, "blocks.list", &params).unwrap_err().code, code);
    }
    let ass = h
        .call(&ai, "blocks.list", &json!({ "document": 2 }))
        .unwrap();
    assert_eq!(ass["total"], 0);
    std::fs::remove_dir_all(&folder).unwrap();
}
