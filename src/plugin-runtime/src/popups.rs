use std::collections::HashSet;
use std::sync::LazyLock;

use hikari_plugin_protocol::rpc::PluginRpcError;
use hikari_plugin_protocol::schema::validate_schema;
use regex::Regex;
use serde::Deserialize;
use serde_json::{Map, Value, json};

const DEFS: &str = r##"{
"QuickPickItem": {"type": "object", "properties": {
  "kind": {"enum": ["item", "separator"]},
  "id": {"type": "string", "minLength": 1, "maxLength": 200},
  "label": {"type": "string", "minLength": 1, "maxLength": 200},
  "description": {"type": "string", "maxLength": 200},
  "detail": {"type": "string", "maxLength": 500},
  "icon": {"type": "string", "maxLength": 68, "pattern": "^(own:)?[a-z0-9]+(-[a-z0-9]+)*$"},
  "picked": {"type": "boolean"},
  "always_show": {"type": "boolean"},
  "disabled": {"type": "string", "minLength": 1, "maxLength": 200},
  "buttons": {"type": "array", "maxItems": 2, "items": {"$ref": "#/$defs/QuickPickButton"}}},
 "required": ["label"], "additionalProperties": false},
"QuickPickButton": {"type": "object", "properties": {
  "id": {"type": "string", "pattern": "^[a-z0-9]+(-[a-z0-9]+)*$", "maxLength": 64},
  "icon": {"type": "string", "maxLength": 68, "pattern": "^(own:)?[a-z0-9]+(-[a-z0-9]+)*$"},
  "tooltip": {"type": "string", "minLength": 1, "maxLength": 100}},
 "required": ["id", "icon", "tooltip"], "additionalProperties": false},
"Step": {"type": "object", "properties": {
  "current": {"type": "integer", "minimum": 1}, "total": {"type": "integer", "minimum": 1}},
 "required": ["current", "total"], "additionalProperties": false}
}"##;

const PICK: &str = r##"{
  "title": {"type": "string", "maxLength": 100},
  "placeholder": {"type": "string", "maxLength": 200},
  "value": {"type": "string", "maxLength": 1000},
  "items": {"type": "array", "maxItems": 10000, "items": {"$ref": "#/$defs/QuickPickItem"}},
  "many": {"type": "boolean"},
  "match_on": {"type": "array", "maxItems": 2, "items": {"enum": ["description", "detail"]}},
  "keep_order": {"type": "boolean"},
  "step": {"$ref": "#/$defs/Step"},
  "back": {"type": "boolean"},
  "buttons": {"type": "array", "maxItems": 3, "items": {"$ref": "#/$defs/QuickPickButton"}}
}"##;

const LIVE_PICK: &str = r##"{
  "filter": {"enum": ["fuzzy", "none"]},
  "busy": {"type": "boolean"},
  "active": {"type": "string"}
}"##;

const BOX: &str = r##"{
  "title": {"type": "string", "maxLength": 100},
  "prompt": {"type": "string", "maxLength": 300},
  "placeholder": {"type": "string", "maxLength": 200},
  "value": {"type": "string", "maxLength": 10000},
  "selection": {"type": "object", "properties": {
    "from": {"type": "integer", "minimum": 0}, "to": {"type": "integer", "minimum": 0}},
   "required": ["from", "to"], "additionalProperties": false},
  "password": {"type": "boolean"},
  "validation": {"type": "object", "properties": {
    "pattern": {"type": "string", "maxLength": 500},
    "message": {"type": "string", "minLength": 1, "maxLength": 200},
    "min_length": {"type": "integer", "minimum": 0},
    "max_length": {"type": "integer", "minimum": 1, "maximum": 10000}},
   "required": ["message"], "additionalProperties": false},
  "step": {"$ref": "#/$defs/Step"},
  "back": {"type": "boolean"}
}"##;

const LIVE_BOX: &str = r##"{
  "message": {"oneOf": [{"type": "null"}, {"type": "object", "properties": {
    "severity": {"enum": ["error", "warning", "info"]},
    "text": {"type": "string", "minLength": 1, "maxLength": 300}},
   "required": ["severity", "text"], "additionalProperties": false}]},
  "busy": {"type": "boolean"}
}"##;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupKind {
    QuickPick,
    InputBox,
}

impl PopupKind {
    /// The name an id of this kind has in parameters, results and events.
    pub fn key(self) -> &'static str {
        match self {
            Self::QuickPick => "pick",
            Self::InputBox => "box",
        }
    }

    fn event_name(self) -> &'static str {
        match self {
            Self::QuickPick => "quick_pick.event",
            Self::InputBox => "input_box.event",
        }
    }

    fn closed(self) -> PluginRpcError {
        let message = match self {
            Self::QuickPick => "that quick pick has closed",
            Self::InputBox => "that input box has closed",
        };
        PluginRpcError::refused("not_found", message)
    }
}

/// How a call uses its popup, which decides the fields it may carry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PopupUse {
    Ask,
    Open,
    Update,
}

struct Schemas {
    defs: Value,
    pick: Map<String, Value>,
    live_pick: Map<String, Value>,
    input: Map<String, Value>,
    live_input: Map<String, Value>,
}

static SCHEMAS: LazyLock<Schemas> = LazyLock::new(|| {
    let read = |text: &str| serde_json::from_str(text).expect("the popup schemas are valid JSON");
    Schemas {
        defs: serde_json::from_str(DEFS).expect("the popup schemas are valid JSON"),
        pick: read(PICK),
        live_pick: read(LIVE_PICK),
        input: read(BOX),
        live_input: read(LIVE_BOX),
    }
});

fn schema(kind: PopupKind, used: PopupUse) -> Value {
    let (base, live) = match kind {
        PopupKind::QuickPick => (&SCHEMAS.pick, &SCHEMAS.live_pick),
        PopupKind::InputBox => (&SCHEMAS.input, &SCHEMAS.live_input),
    };
    let mut properties = base.clone();
    if used != PopupUse::Ask {
        properties.extend(live.clone());
    }
    let mut required = Vec::new();
    if used == PopupUse::Update {
        properties.insert(kind.key().to_owned(), json!({ "type": "string" }));
        required.push(kind.key());
    } else if used == PopupUse::Ask && kind == PopupKind::QuickPick {
        required.push("items");
    }
    json!({
        "type": "object",
        "properties": properties,
        "required": required,
        "additionalProperties": false,
    })
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
pub struct QuickPickButton {
    pub id: String,
    pub icon: String,
    pub tooltip: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(default)]
pub struct QuickPickItem {
    pub kind: String,
    pub id: String,
    pub label: String,
    pub description: String,
    pub detail: String,
    pub icon: String,
    pub picked: bool,
    pub always_show: bool,
    /// Why the item can't be picked.
    pub disabled: Option<String>,
    pub buttons: Vec<QuickPickButton>,
}

impl QuickPickItem {
    pub fn is_separator(&self) -> bool {
        self.kind == "separator"
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Severity {
    Error,
    Warning,
    Info,
}

#[derive(Clone, Debug)]
struct Validation {
    pattern: Option<Regex>,
    message: String,
    min_length: usize,
    max_length: Option<usize>,
}

fn utf16_length(text: &str) -> usize {
    text.encode_utf16().count()
}

impl Validation {
    fn read(spec: &Value) -> Result<Self, PluginRpcError> {
        let length = |key: &str| spec.get(key).and_then(Value::as_u64).map(|n| n as usize);
        let pattern = spec.get("pattern").and_then(Value::as_str).map(|pattern| {
            Regex::new(&format!("^(?:{pattern})$")).map_err(|_| {
                PluginRpcError::invalid_params("/validation/pattern: not a valid expression")
            })
        });
        Ok(Self {
            pattern: pattern.transpose()?,
            message: string(spec, "message"),
            min_length: length("min_length").unwrap_or_default(),
            max_length: length("max_length"),
        })
    }

    fn fails(&self, value: &str) -> bool {
        let length = utf16_length(value);
        length < self.min_length
            || self.max_length.is_some_and(|most| length > most)
            || self.pattern.as_ref().is_some_and(|p| !p.is_match(value))
    }
}

/// An open quick pick or input box, as its plugin described it and the user changed it.
#[derive(Clone, Debug)]
pub struct Popup {
    pub id: String,
    pub plugin: String,
    pub kind: PopupKind,
    /// A live popup sends events until it closes; an asked one answers once.
    pub live: bool,
    pub title: String,
    pub placeholder: String,
    pub prompt: String,
    pub value: String,
    pub step: Option<(u64, u64)>,
    pub back: bool,
    pub busy: bool,
    pub items: Vec<QuickPickItem>,
    pub buttons: Vec<QuickPickButton>,
    pub many: bool,
    pub match_on: Vec<String>,
    pub keep_order: bool,
    pub filtering: bool,
    pub active: String,
    pub password: bool,
    /// UTF-16 offsets in `value`; all of it is selected when there are none.
    pub selection: Option<(usize, usize)>,
    validation: Option<Validation>,
    notice: Option<(Severity, String)>,
    accept_waits: bool,
}

fn string(value: &Value, key: &str) -> String {
    let text = value.get(key).and_then(Value::as_str);
    text.unwrap_or_default().to_owned()
}

fn pair(value: &Value, first: &str, second: &str) -> (u64, u64) {
    let number = |key: &str| value.get(key).and_then(Value::as_u64).unwrap_or_default();
    (number(first), number(second))
}

fn list<T: for<'de> Deserialize<'de>>(value: &Value) -> Result<Vec<T>, PluginRpcError> {
    Vec::deserialize(value).map_err(|err| PluginRpcError::invalid_params(err.to_string()))
}

fn item_problem(items: &[QuickPickItem]) -> Option<String> {
    let mut ids = HashSet::new();
    items.iter().enumerate().find_map(|(index, item)| {
        let at = format!("/items/{index}");
        if item.is_separator() {
            let bare = item.id.is_empty() && item.buttons.is_empty();
            return (!bare).then(|| format!("{at}: a separator has only a label"));
        }
        if item.id.is_empty() {
            return Some(format!("{at}: an item needs an id"));
        }
        let fresh = ids.insert(item.id.as_str());
        (!fresh).then(|| format!("{at}/id: \"{}\" is already an item's id", item.id))
    })
}

impl Popup {
    fn new(id: String, plugin: &str, kind: PopupKind, live: bool) -> Self {
        Self {
            id,
            plugin: plugin.to_owned(),
            kind,
            live,
            title: String::new(),
            placeholder: String::new(),
            prompt: String::new(),
            value: String::new(),
            step: None,
            back: false,
            busy: false,
            items: Vec::new(),
            buttons: Vec::new(),
            many: false,
            match_on: Vec::new(),
            keep_order: false,
            filtering: true,
            active: String::new(),
            password: false,
            selection: None,
            validation: None,
            notice: None,
            accept_waits: false,
        }
    }

    fn apply(&mut self, spec: &Map<String, Value>) -> Result<(), PluginRpcError> {
        for (key, value) in spec {
            let text = || value.as_str().unwrap_or_default().to_owned();
            let on = || value.as_bool().unwrap_or_default();
            match key.as_str() {
                "title" => self.title = text(),
                "placeholder" => self.placeholder = text(),
                "prompt" => self.prompt = text(),
                "value" => self.value = text(),
                "step" => self.step = Some(pair(value, "current", "total")),
                "back" => self.back = on(),
                "busy" => self.busy = on(),
                "many" => self.many = on(),
                "keep_order" => self.keep_order = on(),
                "password" => self.password = on(),
                "filter" => self.filtering = value == "fuzzy",
                "active" => self.active = text(),
                "match_on" => self.match_on = list(value)?,
                "buttons" => self.buttons = list(value)?,
                "items" => {
                    let items = list(value)?;
                    if let Some(problem) = item_problem(&items) {
                        return Err(PluginRpcError::invalid_params(problem));
                    }
                    self.items = items;
                }
                "selection" => {
                    let (from, to) = pair(value, "from", "to");
                    if from > to {
                        return Err(PluginRpcError::invalid_params(
                            "/selection: from is after to",
                        ));
                    }
                    self.selection = Some((from as usize, to as usize));
                }
                "validation" => self.validation = Some(Validation::read(value)?),
                "message" => {
                    let severity = match value.get("severity").and_then(Value::as_str) {
                        Some("error") => Some(Severity::Error),
                        Some("warning") => Some(Severity::Warning),
                        Some(_) => Some(Severity::Info),
                        None => None,
                    };
                    self.notice = severity.map(|severity| (severity, string(value, "text")));
                }
                _ => {}
            }
        }
        if spec.contains_key("value") && !spec.contains_key("selection") {
            self.selection = None;
        }
        Ok(())
    }

    /// What shows under an input box: a failed `validation` before the plugin's own message.
    pub fn message(&self) -> Option<(Severity, &str)> {
        if let Some(check) = self.validation.as_ref().filter(|v| v.fails(&self.value)) {
            return Some((Severity::Error, &check.message));
        }
        self.notice.as_ref().map(|(s, text)| (*s, text.as_str()))
    }

    fn event(&self, kind: &str, mut data: Value) -> PopupOutcome {
        data["kind"] = json!(kind);
        data[self.kind.key()] = json!(self.id);
        PopupOutcome::Event {
            plugin: self.plugin.clone(),
            name: self.kind.event_name(),
            data,
            coalesce: (kind == "value").then(|| format!("{}:value", self.id)),
        }
    }

    fn answer(&self, cancelled: bool, mut data: Value) -> PopupOutcome {
        data["cancelled"] = json!(cancelled);
        PopupOutcome::Answer {
            popup: self.id.clone(),
            result: data,
        }
    }
}

/// What the plugin must hear after the user, the plugin or HikariSub changed a popup.
#[derive(Clone, Debug, PartialEq)]
pub enum PopupOutcome {
    Event {
        plugin: String,
        name: &'static str,
        data: Value,
        /// A waiting event with the same key is replaced by this one.
        coalesce: Option<String>,
    },
    /// Answers the `ask` that opened `popup`.
    Answer { popup: String, result: Value },
}

/// The one quick pick or input box that plugins have open.
#[derive(Default)]
pub struct PopupController {
    next_id: u64,
    shown: Option<Popup>,
    outcomes: Vec<PopupOutcome>,
}

impl PopupController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shown(&self) -> Option<&Popup> {
        self.shown.as_ref()
    }

    pub fn take_outcomes(&mut self) -> Vec<PopupOutcome> {
        std::mem::take(&mut self.outcomes)
    }

    fn checked(
        kind: PopupKind,
        used: PopupUse,
        params: &Value,
    ) -> Result<Map<String, Value>, PluginRpcError> {
        if let Some(failed) = validate_schema(&schema(kind, used), params, &SCHEMAS.defs) {
            let message = format!("{}: {}", failed.path, failed.detail);
            return Err(PluginRpcError::invalid_params(message));
        }
        Ok(params.as_object().cloned().unwrap_or_default())
    }

    /// Opens a popup in place of any other and returns its id.
    pub fn open(
        &mut self,
        plugin: &str,
        kind: PopupKind,
        live: bool,
        params: &Value,
        answers_user: bool,
    ) -> Result<String, PluginRpcError> {
        let used = if live { PopupUse::Open } else { PopupUse::Ask };
        let spec = Self::checked(kind, used, params)?;
        let prefix = match kind {
            PopupKind::QuickPick => 'q',
            PopupKind::InputBox => 'b',
        };
        let id = format!("{prefix}{}", self.next_id + 1);
        let mut popup = Popup::new(id.clone(), plugin, kind, live);
        popup.apply(&spec)?;
        if !answers_user {
            return Err(PluginRpcError::refused(
                "refused",
                "a plugin opens a quick pick or input box only while it answers the user",
            )
            .with_reason("not_user_initiated"));
        }
        self.end(true);
        self.next_id += 1;
        self.shown = Some(popup);
        Ok(id)
    }

    fn own(
        &mut self,
        plugin: &str,
        kind: PopupKind,
        params: &Value,
    ) -> Result<&mut Popup, PluginRpcError> {
        let id = params.get(kind.key()).and_then(Value::as_str);
        self.shown
            .as_mut()
            .filter(|p| p.live && p.kind == kind && p.plugin == plugin && Some(&*p.id) == id)
            .ok_or_else(|| kind.closed())
    }

    pub fn update(
        &mut self,
        plugin: &str,
        kind: PopupKind,
        params: &Value,
    ) -> Result<Value, PluginRpcError> {
        let spec = Self::checked(kind, PopupUse::Update, params)?;
        let popup = self.own(plugin, kind, params)?;
        let mut changed = popup.clone();
        changed.apply(&spec)?;
        *popup = changed;
        let accepts = !popup.busy && std::mem::take(&mut popup.accept_waits);
        let result = json!({ kind.key(): popup.id });
        if accepts {
            self.accept_box();
        }
        Ok(result)
    }

    pub fn close(
        &mut self,
        plugin: &str,
        kind: PopupKind,
        params: &Value,
    ) -> Result<Value, PluginRpcError> {
        let result = json!({ kind.key(): self.own(plugin, kind, params)?.id });
        self.end(true);
        Ok(result)
    }

    fn end(&mut self, tells_plugin: bool) {
        let Some(popup) = self.shown.take() else {
            return;
        };
        if !popup.live {
            self.outcomes.push(popup.answer(true, json!({})));
        } else if tells_plugin {
            self.outcomes.push(popup.event("hide", json!({})));
        }
    }

    fn answer(&mut self, cancelled: bool, data: Value) {
        if let Some(popup) = self.shown.take() {
            self.outcomes.push(popup.answer(cancelled, data));
        }
    }

    pub fn edit(&mut self, value: &str) {
        let Some(popup) = self.shown.as_mut().filter(|p| p.value != value) else {
            return;
        };
        value.clone_into(&mut popup.value);
        if popup.live {
            let event = popup.event("value", json!({ "value": value }));
            self.outcomes.push(event);
        }
    }

    pub fn activate(&mut self, item: &str) {
        let live = |p: &&Popup| p.live && p.kind == PopupKind::QuickPick;
        if let Some(popup) = self.shown.as_ref().filter(live)
            && !item.is_empty()
        {
            let event = popup.event("active", json!({ "item": item }));
            self.outcomes.push(event);
        }
    }

    /// Takes the ids the user picked, in list order. An item that is greyed or gone isn't taken.
    pub fn accept_picks(&mut self, picked: &[String]) {
        let Some(popup) = self
            .shown
            .as_ref()
            .filter(|p| p.kind == PopupKind::QuickPick)
        else {
            return;
        };
        let items: Vec<&str> = popup
            .items
            .iter()
            .filter(|i| !i.is_separator() && i.disabled.is_none() && picked.contains(&i.id))
            .map(|i| i.id.as_str())
            .collect();
        let data = json!({ "items": items });
        if popup.live {
            let event = popup.event("accept", data);
            self.outcomes.push(event);
        } else {
            self.answer(false, data);
        }
    }

    /// Enter in an input box: refused while its message is an error, and kept while it is busy.
    pub fn accept_box(&mut self) {
        let Some(popup) = self
            .shown
            .as_mut()
            .filter(|p| p.kind == PopupKind::InputBox)
        else {
            return;
        };
        if matches!(popup.message(), Some((Severity::Error, _))) {
            return;
        }
        popup.accept_waits = popup.busy;
        if popup.busy {
            return;
        }
        let data = json!({ "value": popup.value });
        if popup.live {
            let event = popup.event("accept", data);
            self.outcomes.push(event);
        } else {
            self.answer(false, data);
        }
    }

    pub fn press(&mut self, button: &str, item: Option<&str>) {
        let Some(popup) = self.shown.as_ref() else {
            return;
        };
        let mut data = json!({ "button": button });
        if !popup.live {
            self.answer(true, data);
            return;
        }
        if let Some(item) = item {
            data["item"] = json!(item);
        }
        let event = popup.event("button", data);
        self.outcomes.push(event);
    }

    pub fn go_back(&mut self) {
        let Some(popup) = self.shown.as_ref().filter(|p| p.back) else {
            return;
        };
        if popup.live {
            let event = popup.event("back", json!({}));
            self.outcomes.push(event);
        } else {
            self.answer(true, json!({ "back": true }));
        }
    }

    /// Esc, a click outside, or another window taking over.
    pub fn dismiss(&mut self) {
        self.end(true);
    }

    pub fn close_of(&mut self, plugin: &str) {
        if self.shown.as_ref().is_some_and(|p| p.plugin == plugin) {
            self.end(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use PopupKind::{InputBox, QuickPick};

    fn answers(popups: &mut PopupController) -> Vec<Value> {
        let outcomes = popups.take_outcomes().into_iter();
        outcomes
            .map(|outcome| match outcome {
                PopupOutcome::Event { data, .. } => data,
                PopupOutcome::Answer { result, .. } => result,
            })
            .collect()
    }

    #[test]
    fn an_ask_answers_once_however_it_ends() {
        let spec = json!({"back": true, "items": [
            {"id": "a", "label": "A"},
            {"kind": "separator", "label": "More"},
            {"id": "b", "label": "B", "disabled": "Needs a selection"},
            {"id": "c", "label": "C"},
        ]});
        type End = fn(&mut PopupController);
        let ends: [(End, Value); 6] = [
            (
                |p| p.accept_picks(&["c".into(), "b".into(), "a".into(), "x".into()]),
                json!({"cancelled": false, "items": ["a", "c"]}),
            ),
            (
                |p| p.press("new", None),
                json!({"cancelled": true, "button": "new"}),
            ),
            (
                PopupController::go_back,
                json!({"cancelled": true, "back": true}),
            ),
            (PopupController::dismiss, json!({"cancelled": true})),
            (|p| p.close_of("tidy"), json!({"cancelled": true})),
            (
                |p| {
                    p.open("other", InputBox, true, &json!({}), true).unwrap();
                },
                json!({"cancelled": true}),
            ),
        ];
        for (end, expected) in ends {
            let mut popups = PopupController::new();
            popups.open("tidy", QuickPick, false, &spec, true).unwrap();
            end(&mut popups);
            popups.close_of("tidy");
            assert_eq!(answers(&mut popups), [expected]);
        }
    }

    #[test]
    fn enter_waits_for_the_check_and_never_passes_an_error() {
        let mut popups = PopupController::new();
        let spec = json!({"value": "ab", "validation": {"pattern": "[a-z]+", "max_length": 3, "message": "Too long"}});
        let id = popups.open("tidy", InputBox, true, &spec, true).unwrap();
        let update = |popups: &mut PopupController, mut change: Value| {
            change["box"] = json!(id);
            popups.update("tidy", InputBox, &change).unwrap();
        };
        update(
            &mut popups,
            json!({"busy": true, "message": {"severity": "info", "text": "Checking"}}),
        );
        popups.accept_box();
        assert_eq!(answers(&mut popups), [] as [Value; 0]);
        update(&mut popups, json!({"busy": false}));
        assert_eq!(
            answers(&mut popups),
            [json!({"kind": "accept", "box": id, "value": "ab"})]
        );

        update(&mut popups, json!({"busy": true}));
        popups.accept_box();
        update(
            &mut popups,
            json!({"busy": false, "message": {"severity": "error", "text": "Taken"}}),
        );
        popups.edit("abc");
        popups.take_outcomes();
        update(&mut popups, json!({"message": null}));
        assert_eq!(answers(&mut popups), [] as [Value; 0]);

        popups.edit("abcd");
        assert_eq!(
            popups.shown().unwrap().message(),
            Some((Severity::Error, "Too long"))
        );
        popups.take_outcomes();
        popups.accept_box();
        assert_eq!(answers(&mut popups), [] as [Value; 0]);
    }

    #[test]
    fn only_its_own_plugin_reaches_a_popup_and_only_for_the_user() {
        let mut popups = PopupController::new();
        let refused = popups
            .open("tidy", QuickPick, true, &json!({}), false)
            .unwrap_err();
        assert_eq!(refused.kind, "refused");
        assert_eq!(
            refused.data.as_deref(),
            Some(&json!({"reason": "not_user_initiated"}))
        );
        assert!(popups.shown().is_none());

        let id = popups
            .open("tidy", QuickPick, true, &json!({}), true)
            .unwrap();
        for (plugin, kind) in [("other", QuickPick), ("tidy", InputBox)] {
            let params = json!({ kind.key(): id });
            assert_eq!(
                popups.update(plugin, kind, &params).unwrap_err().kind,
                "not_found"
            );
            assert_eq!(
                popups.close(plugin, kind, &params).unwrap_err().kind,
                "not_found"
            );
        }
        assert!(popups.shown().is_some());
    }

    #[test]
    fn a_bad_spec_changes_nothing() {
        let mut popups = PopupController::new();
        let id = popups
            .open("tidy", InputBox, true, &json!({"title": "Name"}), true)
            .unwrap();
        let bad =
            json!({"box": id, "title": "Other", "validation": {"pattern": "(", "message": "x"}});
        assert_eq!(
            popups.update("tidy", InputBox, &bad).unwrap_err().kind,
            "invalid_params"
        );
        assert_eq!(popups.shown().unwrap().title, "Name");

        for (kind, spec) in [
            (QuickPick, json!({})),
            (QuickPick, json!({"items": [{"label": "No id"}]})),
            (
                QuickPick,
                json!({"items": [{"id": "a", "label": "A"}, {"id": "a", "label": "B"}]}),
            ),
            (QuickPick, json!({"items": [], "busy": true})),
            (
                QuickPick,
                json!({"items": vec![json!({"kind": "separator", "label": "x"}); 10_001]}),
            ),
            (InputBox, json!({"selection": {"from": 4, "to": 2}})),
            (InputBox, json!({"titel": "x"})),
        ] {
            let refused = popups.open("tidy", kind, false, &spec, true).unwrap_err();
            assert_eq!(refused.kind, "invalid_params");
        }
        assert_eq!(popups.shown().unwrap().title, "Name");
    }
}
