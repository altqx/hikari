use std::collections::{BTreeMap, BTreeSet};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use hikari_api::{
    AiReviewHost, Api, ApiEvent, ApiHost, ApiResult, AutomationHost, Caller, CommandHost,
    CommandState, DocumentHost, LuaRun, MacroInfo, MacroRequest, MacroStart, PanelHost, PanelState,
    PluginCommandInfo, PluginFile, PluginHost, PluginReview, PluginRun, PluginState,
    ScaffoldedPlugin, SettingInfo, SettingsHost, StatusItemChange, StatusItemSet,
    WorkspaceDocument, errors, validate,
};
use hikari_ass::load_ass;
use hikari_document::{
    ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument, same_line_fields,
};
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

    fn set_reference(&mut self, id: DocumentId) -> bool {
        if let Some(session) = self.sessions.get_mut(&id) {
            session.set_protected(true);
            self.reference = Some(id);
            true
        } else {
            false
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

    fn target_mut(&mut self) -> &mut DocumentSession {
        let id = self.docs.target.unwrap();
        self.docs.sessions.get_mut(&id).unwrap()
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
    undo_requested: bool,
    ran: Vec<String>,
}

impl FakeCommands {
    fn new() -> Self {
        Self {
            can_undo: false,
            undo_requested: false,
            ran: Vec::new(),
        }
    }
}

impl CommandHost for FakeCommands {
    fn list_commands(&self) -> Vec<String> {
        vec!["GLOBAL_SAVE_SUBS".to_owned(), "GLOBAL_UNDO".to_owned()]
    }

    fn state(&self, command: &str) -> Option<CommandState> {
        match command {
            "GLOBAL_SAVE_SUBS" => Some(CommandState {
                name: "Save Subtitles".to_owned(),
                window: "global".to_owned(),
                enabled: true,
                disabled_reason: String::new(),
                keys: vec!["Ctrl-S".to_owned()],
            }),
            "GLOBAL_UNDO" => Some(CommandState {
                name: "Undo".to_owned(),
                window: "global".to_owned(),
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
            self.undo_requested = true;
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
            tier: "restricted".to_owned(),
            enabled: true,
            running: true,
            commands: vec![PluginCommandInfo {
                id: "count".to_owned(),
                title: "Count words".to_owned(),
                enabled: true,
                disabled_reason: String::new(),
                keys: Vec::new(),
            }],
        }]
    }

    fn manifest(&self, _plugin: &str) -> Option<String> {
        None
    }

    fn run(&mut self, _plugin: &str, _command: &str, _via: &str) -> PluginRun {
        PluginRun {
            ok: true,
            reason: None,
            message: String::new(),
        }
    }

    fn set_status_item(&mut self, _plugin: &str, _change: &StatusItemChange) -> StatusItemSet {
        StatusItemSet::Set
    }

    fn scaffold(
        &mut self,
        _plugin: &str,
        _files: &[PluginFile],
    ) -> Result<ScaffoldedPlugin, String> {
        Err("unused".to_owned())
    }

    fn scaffolded_package(&self, _plugin: &str) -> Option<String> {
        None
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

fn is_offered_app_setting(id: &str) -> bool {
    SETTING_DEFINITIONS.iter().any(|d| {
        d.id == id && d.disposition == SettingDisposition::Mapped && !UNREAD_SETTINGS.contains(&id)
    })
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
                },
            ],
            opened: Vec::new(),
        }
    }
}

impl SettingsHost for FakeSettings {
    fn list(&self, _include_private: bool) -> Vec<SettingInfo> {
        let mut out = Vec::new();
        for def in SETTING_DEFINITIONS {
            if def.disposition != SettingDisposition::Mapped || UNREAD_SETTINGS.contains(&def.id) {
                continue;
            }
            out.push(SettingInfo {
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
                source: "app".to_owned(),
                projectable: def.projectable(),
                secret: false,
            });
        }
        for ps in &self.plugin_settings {
            if !ps.secret {
                out.push(ps.clone());
            }
        }
        out
    }

    fn get(&self, key: &str, _include_private: bool) -> Option<Value> {
        if let Some(ps) = self.plugin_settings.iter().find(|s| s.key == key) {
            return (!ps.secret).then(|| ps.value.clone());
        }
        if !is_offered_app_setting(key) {
            return None;
        }
        Some(setting_value_to_json(&self.settings.value(key)))
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), String> {
        if let Some(ps) = self.plugin_settings.iter_mut().find(|s| s.key == key) {
            ps.value = value.clone();
            return Ok(());
        }
        let Some(def) = SETTING_DEFINITIONS
            .iter()
            .find(|d| d.id == key && d.disposition == SettingDisposition::Mapped)
        else {
            return Err("No such setting.".to_owned());
        };
        let Some(sv) = json_to_setting_value(def.setting_type, value) else {
            return Err("Wrong type.".to_owned());
        };
        self.settings.set(key, sv).map_err(|e| format!("{e:?}"))
    }

    fn open(&mut self, setting: &str, project: bool) {
        self.opened.push((setting.to_owned(), project));
    }

    fn is_secret(&self, key: &str) -> bool {
        self.plugin_settings
            .iter()
            .any(|s| s.key == key && s.secret)
    }

    fn has_setting(&self, key: &str) -> bool {
        self.plugin_settings.iter().any(|s| s.key == key) || is_offered_app_setting(key)
    }

    fn setting_type(&self, key: &str) -> Option<String> {
        if let Some(ps) = self.plugin_settings.iter().find(|s| s.key == key) {
            return Some(ps.setting_type.clone());
        }
        SETTING_DEFINITIONS
            .iter()
            .find(|d| d.id == key)
            .map(|d| type_name(d.setting_type).to_owned())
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
    fn stage_file_write(&mut self, _path: &str, _bytes: &[u8]) -> Result<Value, String> {
        Ok(json!({ "staged": true }))
    }

    fn stage_document_edit(
        &mut self,
        _document: DocumentId,
        _edits: &Value,
        _summary: &str,
    ) -> Result<Value, String> {
        Ok(json!({ "staged": true }))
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
        self.commands.undo_requested = false;

        let res = {
            let mut host = ApiHost {
                documents: Some(&mut self.docs),
                commands: Some(&mut self.commands),
                panels: Some(&mut self.panels),
                settings: Some(&mut self.settings),
                automation: Some(&mut self.automation),
                plugins: Some(&mut self.plugins),
                review: Some(&mut self.review),
                ..Default::default()
            };
            self.api.call(&mut host, caller, op, params)
        };

        if self.commands.undo_requested
            && res.is_ok()
            && let Some(tid) = self.docs.docs.target
            && self.docs.docs.sessions.get_mut(&tid).unwrap().undo()
        {
            let mut host = ApiHost {
                documents: Some(&mut self.docs),
                ..Default::default()
            };
            let ai_len = self.heard_ai.lock().unwrap().len();
            let pl_len = self.heard_plugin.lock().unwrap().len();
            self.api.document_changed(&mut host, tid);
            for sink_and_prev in [(&self.heard_ai, ai_len), (&self.heard_plugin, pl_len)] {
                let mut v = sink_and_prev.0.lock().unwrap();
                if v.len() > sink_and_prev.1 && sink_and_prev.1 > 0 {
                    let doc_ev = v.pop().unwrap();
                    v.insert(sink_and_prev.1 - 1, doc_ev);
                }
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

// parity: ApiScripts.Reads
#[test]
fn reads() {
    let mut h = Harness::new();
    assert!(h.run_script("reads.jsonl", include_str!("scripts/reads.jsonl")) > 0);
}

// parity: ApiScripts.Scope
#[test]
fn scope() {
    let mut h = Harness::new();
    assert!(h.run_script("scope.jsonl", include_str!("scripts/scope.jsonl")) > 0);
}

// parity: ApiScripts.Errors
#[test]
fn errors_script() {
    let mut h = Harness::new();
    assert!(h.run_script("errors.jsonl", include_str!("scripts/errors.jsonl")) > 0);
}

// parity: ApiScripts.Writes
#[test]
fn writes() {
    let mut h = Harness::new();
    assert!(h.run_script("writes.jsonl", include_str!("scripts/writes.jsonl")) > 0);
}

// parity: ApiScripts.WriteScope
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

// parity: ApiScripts.EveryOperationAnswersEmptyParams
#[test]
fn every_operation_answers_empty_params() {
    let mut h = Harness::new();
    let mut plugin = plugin_caller();
    plugin.vcs_read = true;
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

// parity: ApiScripts.ReadsChangeNothing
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

// parity: ApiScripts.DocumentsWithoutAHost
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

// parity: ApiScripts.NoDocumentOpen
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

// parity: ApiScripts.TheDraftIsReportedNotCommitted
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

// parity: ApiScripts.OneWriteIsOneUndoStep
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

// parity: ApiScripts.AReviewedCallersWriteWaitsInTheReviewAndAPluginsDoesNot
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

// parity: ApiScripts.AnAiCallerCannotReadPrivacyOrRecentSettingsAndAPluginCan
#[test]
fn an_ai_caller_cannot_read_privacy_or_recent_settings_and_a_plugin_can() {
    let mut h = Harness::new();
    let mut ai = ai_caller();
    ai.reviewed = true;
    let list_ids = |h: &mut Harness, caller: &Caller| -> Vec<String> {
        let listed = h.call(caller, "settings.list", &json!({})).unwrap();
        listed["settings"]
            .as_array()
            .unwrap()
            .iter()
            .map(|e| e["setting"].as_str().unwrap().to_owned())
            .collect()
    };
    let hidden = |id: &String| id.starts_with("privacy.") || id.starts_with("recent.");

    let ai_ids = list_ids(&mut h, &ai);
    assert!(!ai_ids.iter().any(hidden));
    assert!(ai_ids.iter().any(|id| id == "fontCollector.directory"));

    let plugin_ids = list_ids(&mut h, &plugin_caller());
    assert!(plugin_ids.iter().any(|id| id == "privacy.usageDataId"));
    assert!(plugin_ids.iter().any(|id| id == "recent.subtitles"));

    let recent_for_ai = h
        .call(&ai, "settings.list", &json!({ "prefix": "recent." }))
        .unwrap();
    assert!(recent_for_ai["settings"].as_array().unwrap().is_empty());

    for id in ["privacy.usageDataId", "recent.subtitlesOpened"] {
        let get = json!({ "settings": ["grid.copyColumns", id] });
        let err = h.call(&ai, "settings.get", &get).unwrap_err();
        assert_eq!(err.code, errors::REFUSED, "{id}");
        assert_eq!(err.data["reason"], "private");
        assert!(err.message.contains(id), "{id}: {}", err.message);
        h.call(&plugin_caller(), "settings.get", &get).unwrap();
    }
    h.call(
        &ai,
        "settings.get",
        &json!({ "settings": ["fontCollector.directory"] }),
    )
    .unwrap();
}

// parity: ApiScripts.OnlyTheSettingsThatTheListOffersCanBeReadOrChanged
#[test]
fn only_the_settings_that_the_list_offers_can_be_read_or_changed() {
    let mut h = Harness::new();
    let mut unoffered = vec!["no.such.setting".to_owned(), "GRID_FONT".to_owned()];
    for def in SETTING_DEFINITIONS {
        if def.disposition != SettingDisposition::Mapped {
            unoffered.push(def.id.to_owned());
        }
    }
    for &id in UNREAD_SETTINGS {
        unoffered.push(id.to_owned());
    }
    assert!(unoffered.len() >= 2);

    for caller in [plugin_caller(), ai_caller()] {
        let listed = h.call(&caller, "settings.list", &json!({})).unwrap();
        for entry in listed["settings"].as_array().unwrap() {
            let id = entry["setting"].as_str().unwrap();
            assert!(!unoffered.iter().any(|u| u == id), "unexpected {id}");
        }
        for id in &unoffered {
            let set = h
                .call(
                    &caller,
                    "settings.set",
                    &json!({ "setting": id, "value": true }),
                )
                .unwrap_err();
            assert_eq!(set.code, errors::NOT_FOUND, "{id}");
            assert_eq!(set.data["setting"], id.as_str());
            assert!(!h.settings.settings.is_set(id), "{id}");
            let get = h
                .call(&caller, "settings.get", &json!({ "settings": [id] }))
                .unwrap_err();
            assert_eq!(get.code, errors::NOT_FOUND, "{id}");
        }
    }
    h.call(
        &plugin_caller(),
        "settings.set",
        &json!({ "setting": "grid.copyColumns", "value": 3 }),
    )
    .unwrap();
    assert!(h.settings.settings.is_set("grid.copyColumns"));
}

// parity: ApiScripts.SettingsOpenShowsTheSettingAndAnAiCallerCannotOpenAPrivateOne
#[test]
fn settings_open_shows_the_setting_and_an_ai_caller_cannot_open_a_private_one() {
    let mut h = Harness::new();
    h.call(
        &plugin_caller(),
        "settings.open",
        &json!({ "setting": "editor.spellchecker", "scope": "project" }),
    )
    .unwrap();
    h.call(&plugin_caller(), "settings.open", &json!({}))
        .unwrap();
    assert_eq!(
        h.settings.opened,
        vec![
            ("editor.spellchecker".to_owned(), true),
            (String::new(), false),
        ]
    );

    let mut ai = ai_caller();
    ai.reviewed = true;
    let refused = h
        .call(
            &ai,
            "settings.open",
            &json!({ "setting": "privacy.usageData" }),
        )
        .unwrap_err();
    assert_eq!(refused.code, errors::REFUSED);
    assert_eq!(refused.data["reason"], "private");
    h.call(
        &plugin_caller(),
        "settings.open",
        &json!({ "setting": "privacy.usageData" }),
    )
    .unwrap();
    assert_eq!(h.settings.opened.len(), 3);
}

// parity: ApiScripts.AStaleRevisionChangesNothing
#[test]
fn a_stale_revision_changes_nothing() {
    let mut h = Harness::new();
    let stale = h.docs.target().revision();
    h.call(
        &ai_caller(),
        "document.apply",
        &apply_at(
            stale,
            json!([{"op": "set_line", "line": 1, "fields": {"text": "first"}}]),
        ),
    )
    .unwrap();
    let after = document_text(h.docs.target());
    let steps = h.docs.target().history_size();
    let late = h
        .call(
            &ai_caller(),
            "document.apply",
            &apply_at(
                stale,
                json!([{"op": "set_line", "line": 2, "fields": {"text": "late"}}]),
            ),
        )
        .unwrap_err();
    assert_eq!(late.code, errors::STALE_REVISION);
    assert_eq!(late.data["current"], h.docs.target().revision());
    assert_eq!(document_text(h.docs.target()), after);
    assert_eq!(h.docs.target().history_size(), steps);
    assert_eq!(h.docs.docs.commits, 1);
}

// parity: ApiScripts.ARefusedEditLeavesTheDocumentAsItWas
#[test]
fn a_refused_edit_leaves_the_document_as_it_was() {
    let mut h = Harness::new();
    let before = document_text(h.docs.target());
    let rev = h.docs.target().revision();
    let err = h
        .call(
            &ai_caller(),
            "document.apply",
            &apply_at(
                rev,
                json!([
                    {"op": "set_line", "line": 1, "fields": {"text": "changed"}},
                    {"op": "delete_style", "name": "Missing"},
                ]),
            ),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::NOT_FOUND);
    assert_eq!(document_text(h.docs.target()), before);
    assert_eq!(h.docs.target().revision(), rev);
    assert_eq!(h.docs.docs.commits, 0);
}

// parity: ApiScripts.AMacroHoldsTheDocument
#[test]
fn a_macro_holds_the_document() {
    let mut h = Harness::new();
    h.docs.target_mut().set_read_only(true);
    let rev = h.docs.target().revision();
    let err = h
        .call(
            &ai_caller(),
            "document.apply",
            &apply_at(rev, json!([{"op": "delete_line", "line": 1}])),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::READ_ONLY);
    assert_eq!(h.docs.target().document().lines().count(), 3);
}

// parity: ApiScripts.TheReferenceIsProtected
#[test]
fn the_reference_is_protected() {
    let mut h = Harness::new();
    assert!(h.docs.docs.set_reference(DocumentId(2)));
    let rev = h.docs.session(DocumentId(2)).revision();
    let err = h
        .call(
            &ai_caller(),
            "document.apply",
            &json!({
                "document": 2,
                "revision": rev,
                "name": "X",
                "edits": [{"op": "delete_line", "line": 1}],
            }),
        )
        .unwrap_err();
    assert_eq!(err.code, errors::PROTECTED);
    assert_eq!(h.docs.session(DocumentId(2)).document().lines().count(), 1);
}

// parity: ApiScripts.OneWriteAppliesAtATime
#[test]
fn one_write_applies_at_a_time() {
    let mut h = Harness::new();
    let nested: Arc<Mutex<Option<ApiResult>>> = Arc::new(Mutex::new(None));
    let nested_cb = Arc::clone(&nested);
    let mut reentrant_api = h.api.share_write_and_events();
    let listener = h.api.subscribe(
        &plugin_caller(),
        ["document.changed".to_owned()],
        Box::new(move |ev: &ApiEvent| {
            let mut slot = nested_cb.lock().unwrap();
            if slot.is_some() {
                return;
            }
            let rev = ev.data()["revision"].as_u64().unwrap_or(0);
            let mut empty = ApiHost::default();
            let res = reentrant_api.call(
                &mut empty,
                &plugin_caller(),
                "document.apply",
                &apply_at(rev, json!([{"op": "delete_line", "line": 2}])),
            );
            *slot = Some(res);
        }),
    );
    assert_ne!(listener, 0);

    let rev = h.docs.target().revision();
    h.call(
        &ai_caller(),
        "document.apply",
        &apply_at(
            rev,
            json!([{"op": "set_line", "line": 1, "fields": {"text": "a"}}]),
        ),
    )
    .unwrap();

    let nested_err = nested
        .lock()
        .unwrap()
        .take()
        .expect("nested call ran")
        .unwrap_err();
    assert_eq!(nested_err.code, errors::BUSY);
    assert_eq!(h.docs.target().document().lines().count(), 3);

    let rev = h.docs.target().revision();
    h.call(
        &plugin_caller(),
        "document.apply",
        &apply_at(rev, json!([{"op": "delete_line", "line": 2}])),
    )
    .unwrap();
    h.api.unsubscribe(listener);
}

// parity: ApiScripts.ADraftOnATouchedLineIsCommittedFirstAndMakesTheWriteStale
#[test]
fn a_draft_on_a_touched_line_is_committed_first_and_makes_the_write_stale() {
    let mut h = Harness::new();
    let rev = h.docs.target().revision();
    assert!(
        h.docs
            .target_mut()
            .edit_draft_text(LineId(3), b"typing".to_vec())
    );
    h.call(
        &ai_caller(),
        "document.apply",
        &apply_at(
            rev,
            json!([{"op": "set_line", "line": 1, "fields": {"text": "x"}}]),
        ),
    )
    .unwrap();
    assert!(h.docs.target().draft_line().is_some());

    let rev2 = h.docs.target().revision();
    let touched = h
        .call(
            &ai_caller(),
            "document.apply",
            &apply_at(
                rev2,
                json!([{"op": "set_line", "line": 3, "fields": {"text": "y"}}]),
            ),
        )
        .unwrap_err();
    assert_eq!(touched.code, errors::STALE_REVISION);
    assert!(h.docs.target().draft_line().is_none());
    let third = h.docs.target().document().lines().nth(2).unwrap();
    assert_eq!(third.text, b"typing");
}

// parity: ApiScripts.SubscribingToAnUnknownEventFails
#[test]
fn subscribing_to_an_unknown_event_fails() {
    let mut h = Harness::new();
    assert_eq!(
        h.api.subscribe(
            &ai_caller(),
            ["lines.exploded".to_owned()],
            Box::new(|_| {}),
        ),
        0
    );
}

// parity: ApiScripts.AListenerMayUnsubscribeWhileHearing
#[test]
fn a_listener_may_unsubscribe_while_hearing() {
    let mut h = Harness::new();
    let heard = Arc::new(AtomicUsize::new(0));
    let heard_cb = Arc::clone(&heard);
    let self_id = Arc::new(AtomicU64::new(0));
    let self_id_cb = Arc::clone(&self_id);
    let mut bus = h.api.event_bus();
    let id = h.api.subscribe(
        &ai_caller(),
        ["command.ran".to_owned()],
        Box::new(move |_| {
            heard_cb.fetch_add(1, Ordering::Relaxed);
            bus.unsubscribe(self_id_cb.load(Ordering::Relaxed));
        }),
    );
    self_id.store(id, Ordering::Relaxed);
    h.api.command_ran("GLOBAL_SAVE_SUBS", true);
    h.api.command_ran("GLOBAL_SAVE_SUBS", true);
    assert_eq!(heard.load(Ordering::Relaxed), 1);
}

// parity: ApiScripts.AttachedDocumentsAreVisibleBesidesTheEditingTarget
#[test]
fn attached_documents_are_visible_besides_the_editing_target() {
    let mut h = Harness::new();
    let mut attaching = plugin_caller();
    attaching.attached = vec![DocumentId(2)];

    let before = h
        .call(&plugin_caller(), "lines.list", &json!({ "document": 2 }))
        .unwrap_err();
    assert_eq!(before.code, errors::NOT_GRANTED);

    let lines = h
        .call(
            &attaching,
            "lines.list",
            &json!({ "document": 2, "fields": ["text"] }),
        )
        .unwrap();
    assert_eq!(lines["lines"][0]["text"], "other");

    let listed = h.call(&attaching, "documents.list", &Value::Null).unwrap();
    assert_eq!(listed["documents"].as_array().unwrap().len(), 2);

    let heard = Arc::new(Mutex::new(Vec::<String>::new()));
    let heard_cb = Arc::clone(&heard);
    let s = h.api.subscribe(
        &attaching,
        [
            "document.changed".to_owned(),
            "documents.changed".to_owned(),
        ],
        Box::new(move |ev: &ApiEvent| {
            heard_cb
                .lock()
                .unwrap()
                .push(format!("{} {}", ev.name, ev.dumped()));
        }),
    );
    let mut host = ApiHost {
        documents: Some(&mut h.docs),
        ..Default::default()
    };
    h.api.document_changed(&mut host, DocumentId(2));
    h.api.documents_changed(&host);
    let got = heard.lock().unwrap().clone();
    assert_eq!(got.len(), 2);
    assert!(
        got[0].starts_with(r#"document.changed {"document":2,"#),
        "{}",
        got[0]
    );
    assert_eq!(
        got[1],
        r#"documents.changed {"documents":[1,2],"editingTarget":1}"#
    );
    h.api.unsubscribe(s);
}

// parity: ApiScripts.DocumentSavedSaysWhereAndWhichRevisionWithinTheCallersScope
#[test]
fn document_saved_says_where_and_which_revision_within_the_callers_scope() {
    let mut h = Harness::new();
    let ai = Arc::new(Mutex::new(Vec::<Value>::new()));
    let plugin = Arc::new(Mutex::new(Vec::<Value>::new()));
    let ai_cb = Arc::clone(&ai);
    let pl_cb = Arc::clone(&plugin);
    let a = h.api.subscribe(
        &ai_caller(),
        ["document.saved".to_owned()],
        Box::new(move |ev| ai_cb.lock().unwrap().push(ev.data().clone())),
    );
    let p = h.api.subscribe(
        &plugin_caller(),
        ["document.saved".to_owned()],
        Box::new(move |ev| pl_cb.lock().unwrap().push(ev.data().clone())),
    );
    h.api
        .document_saved(Some(DocumentId(1)), DocumentId(1), "/subs/a.ass", 4);
    h.api
        .document_saved(Some(DocumentId(1)), DocumentId(2), "/subs/b.ass", 0);
    assert_eq!(
        *ai.lock().unwrap(),
        vec![
            json!({"document": 1, "path": "/subs/a.ass", "revision": 4}),
            json!({"document": 2, "path": "/subs/b.ass", "revision": 0}),
        ]
    );
    assert_eq!(
        *plugin.lock().unwrap(),
        vec![json!({"document": 1, "path": "/subs/a.ass", "revision": 4})]
    );
    h.api.unsubscribe(a);
    h.api.unsubscribe(p);
}

// parity: ApiScripts.DocumentsChangedIsNarrowedWithoutTheGrant
#[test]
fn documents_changed_is_narrowed_without_the_grant() {
    let mut h = Harness::new();
    let ai = Arc::new(Mutex::new(Vec::<Value>::new()));
    let plugin = Arc::new(Mutex::new(Vec::<Value>::new()));
    let ai_cb = Arc::clone(&ai);
    let pl_cb = Arc::clone(&plugin);
    let a = h.api.subscribe(
        &ai_caller(),
        ["documents.changed".to_owned()],
        Box::new(move |ev| ai_cb.lock().unwrap().push(ev.data().clone())),
    );
    let p = h.api.subscribe(
        &plugin_caller(),
        ["documents.changed".to_owned()],
        Box::new(move |ev| pl_cb.lock().unwrap().push(ev.data().clone())),
    );
    let host = ApiHost {
        documents: Some(&mut h.docs),
        ..Default::default()
    };
    h.api.documents_changed(&host);
    assert_eq!(
        *ai.lock().unwrap(),
        vec![json!({"documents": [1, 2], "editingTarget": 1})]
    );
    assert_eq!(
        *plugin.lock().unwrap(),
        vec![json!({"documents": [1], "editingTarget": 1})]
    );
    h.api.unsubscribe(a);
    h.api.unsubscribe(p);
}

// parity: ApiScripts.EventDumpIsSharedAcrossSubscribers
#[test]
fn event_dump_is_shared_across_subscribers() {
    let mut api = Api::new();
    let mut docs = DirectDocs::new();
    let pointers = Arc::new(Mutex::new(Vec::<usize>::new()));
    let had_before = Arc::new(Mutex::new(Vec::<bool>::new()));
    let mut subs = Vec::new();
    for i in 0..3 {
        let mut caller = ai_caller();
        caller.id = format!("plugin:sub-{i}");
        let ptrs_cb = Arc::clone(&pointers);
        let had_cb = Arc::clone(&had_before);
        subs.push(api.subscribe(
            &caller,
            ["document.changed".to_owned()],
            Box::new(move |ev: &ApiEvent| {
                had_cb.lock().unwrap().push(ev.has_dump());
                ptrs_cb.lock().unwrap().push(ev.dumped().as_ptr() as usize);
            }),
        ));
    }
    let mut host = ApiHost {
        documents: Some(&mut docs),
        ..Default::default()
    };
    api.document_changed(&mut host, DocumentId(1));
    for id in subs {
        api.unsubscribe(id);
    }

    let ptrs = pointers.lock().unwrap();
    assert_eq!(ptrs.len(), 3);
    assert_eq!(*had_before.lock().unwrap(), vec![false, true, true]);
    assert_eq!(ptrs[0], ptrs[1]);
    assert_eq!(ptrs[1], ptrs[2]);
}
