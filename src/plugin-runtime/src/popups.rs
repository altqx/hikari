use regex::Regex;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPickButton {
    pub id: String,
    #[serde(default)]
    pub icon: String,
    #[serde(default)]
    pub tooltip: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuickPickItem {
    #[serde(default)]
    pub kind: String,
    #[serde(default)]
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub description: String,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub picked: bool,
    #[serde(default)]
    pub always_show: bool,
    #[serde(default)]
    pub disabled: Option<String>,
    #[serde(default)]
    pub buttons: Vec<QuickPickButton>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickPickState {
    pub id: String,
    pub plugin_id: String,
    pub live: bool,
    pub title: String,
    pub placeholder: String,
    pub value: String,
    pub items: Vec<QuickPickItem>,
    pub many: bool,
    pub keep_order: bool,
    pub back: bool,
    pub busy: bool,
    pub active: Option<String>,
    pub buttons: Vec<QuickPickButton>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct InputBoxState {
    pub id: String,
    pub plugin_id: String,
    pub live: bool,
    pub title: String,
    pub prompt: String,
    pub placeholder: String,
    pub value: String,
    pub password: bool,
    pub back: bool,
    pub busy: bool,
    pub selection_from: i32,
    pub selection_to: i32,
    pub min_length: Option<usize>,
    pub max_length: Option<usize>,
    pub pattern: Option<String>,
    pub validation_message: Option<String>,
    pub explicit_severity: String,
    pub explicit_message: String,
    pub pending_accept: bool,
}

impl InputBoxState {
    pub fn severity(&self) -> &str {
        if !self.explicit_severity.is_empty() {
            return &self.explicit_severity;
        }
        if self.validation_error(&self.value).is_some() {
            return "error";
        }
        ""
    }

    pub fn message(&self) -> String {
        if !self.explicit_message.is_empty() {
            return self.explicit_message.clone();
        }
        self.validation_error(&self.value).unwrap_or_default()
    }

    pub fn validation_error(&self, text: &str) -> Option<String> {
        let len = text.chars().count();
        if let Some(min) = self.min_length
            && len < min
        {
            return Some(
                self.validation_message
                    .clone()
                    .unwrap_or_else(|| format!("must be at least {min} characters")),
            );
        }
        if let Some(max) = self.max_length
            && len > max
        {
            return Some(
                self.validation_message
                    .clone()
                    .unwrap_or_else(|| format!("must be at most {max} characters")),
            );
        }
        if let Some(pat) = &self.pattern
            && let Ok(re) = Regex::new(&format!("^(?:{pat})$"))
            && !re.is_match(text)
        {
            return Some(
                self.validation_message
                    .clone()
                    .unwrap_or_else(|| "does not match the required pattern".to_owned()),
            );
        }
        None
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ActivePopup {
    QuickPick(QuickPickState),
    InputBox(InputBoxState),
}

impl ActivePopup {
    pub fn id(&self) -> &str {
        match self {
            Self::QuickPick(q) => &q.id,
            Self::InputBox(b) => &b.id,
        }
    }

    pub fn plugin_id(&self) -> &str {
        match self {
            Self::QuickPick(q) => &q.plugin_id,
            Self::InputBox(b) => &b.plugin_id,
        }
    }

    pub fn is_live(&self) -> bool {
        match self {
            Self::QuickPick(q) => q.live,
            Self::InputBox(b) => b.live,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct DeliveredPopupEvent {
    pub plugin_id: String,
    pub event: String,
    pub data: Value,
    pub coalesce_key: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct AskAnswer {
    pub id: String,
    pub plugin_id: String,
    pub result: Value,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum PopupError {
    InvalidParams(String),
    NotFound(String),
    Refused(String),
}

impl PopupError {
    pub fn code(&self) -> &'static str {
        match self {
            Self::InvalidParams(_) => "invalid_params",
            Self::NotFound(_) => "not_found",
            Self::Refused(_) => "refused",
        }
    }
}

/// L0 controller for plugin quick picks and input boxes (single active popup, decoupled from GPUI).
#[derive(Default)]
pub struct PopupController {
    next_id: u64,
    shown: Option<ActivePopup>,
    delivered: Vec<DeliveredPopupEvent>,
    answers: Vec<AskAnswer>,
}

impl PopupController {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn shown(&self) -> Option<&ActivePopup> {
        self.shown.as_ref()
    }

    pub fn take_delivered(&mut self) -> Vec<DeliveredPopupEvent> {
        std::mem::take(&mut self.delivered)
    }

    pub fn take_answers(&mut self) -> Vec<AskAnswer> {
        std::mem::take(&mut self.answers)
    }

    fn replace_shown(&mut self, emit_hide_for_live: bool) {
        let Some(prev) = self.shown.take() else {
            return;
        };
        if !prev.is_live() {
            self.answers.push(AskAnswer {
                id: prev.id().to_owned(),
                plugin_id: prev.plugin_id().to_owned(),
                result: json!({ "cancelled": true }),
            });
        } else if emit_hide_for_live {
            self.emit_hide(&prev);
        }
    }

    fn emit_hide(&mut self, popup: &ActivePopup) {
        let (event, key_name) = match popup {
            ActivePopup::QuickPick(_) => (format!("quick_pick:{}", popup.id()), "pick"),
            ActivePopup::InputBox(_) => (format!("input_box:{}", popup.id()), "box"),
        };
        self.delivered.push(DeliveredPopupEvent {
            plugin_id: popup.plugin_id().to_owned(),
            event,
            data: json!({ key_name: popup.id(), "kind": "hide" }),
            coalesce_key: String::new(),
        });
    }

    pub fn open_quick_pick(
        &mut self,
        plugin_id: &str,
        spec: &Value,
        live: bool,
        answering_user: bool,
    ) -> Result<String, PopupError> {
        if !answering_user {
            return Err(PopupError::Refused(
                "only a plugin answering the user may open a popup".to_owned(),
            ));
        }
        validate_quick_pick_spec(spec, !live)?;
        self.replace_shown(true);
        self.next_id += 1;
        let id = format!("q{}", self.next_id);
        let mut state = QuickPickState {
            id: id.clone(),
            plugin_id: plugin_id.to_owned(),
            live,
            title: String::new(),
            placeholder: String::new(),
            value: String::new(),
            items: Vec::new(),
            many: false,
            keep_order: false,
            back: false,
            busy: false,
            active: None,
            buttons: Vec::new(),
        };
        apply_quick_pick_patch(&mut state, spec)?;
        self.shown = Some(ActivePopup::QuickPick(state));
        Ok(id)
    }

    pub fn update_quick_pick(
        &mut self,
        plugin_id: &str,
        id: &str,
        patch: &Value,
    ) -> Result<(), PopupError> {
        validate_quick_pick_spec(patch, false)?;
        let Some(ActivePopup::QuickPick(state)) = self.shown.as_mut() else {
            return Err(PopupError::NotFound("no matching quick pick".to_owned()));
        };
        if !state.live || state.id != id || state.plugin_id != plugin_id {
            return Err(PopupError::NotFound("no matching quick pick".to_owned()));
        }
        apply_quick_pick_patch(state, patch)
    }

    pub fn close_quick_pick(&mut self, plugin_id: &str, id: &str) -> Result<Value, PopupError> {
        let matches = matches!(
            &self.shown,
            Some(ActivePopup::QuickPick(q)) if q.live && q.id == id && q.plugin_id == plugin_id
        );
        if !matches {
            return Err(PopupError::NotFound("no matching quick pick".to_owned()));
        }
        self.replace_shown(true);
        Ok(json!({ "pick": id }))
    }

    pub fn open_input_box(
        &mut self,
        plugin_id: &str,
        spec: &Value,
        live: bool,
        answering_user: bool,
    ) -> Result<String, PopupError> {
        if !answering_user {
            return Err(PopupError::Refused(
                "only a plugin answering the user may open a popup".to_owned(),
            ));
        }
        validate_input_box_spec(spec)?;
        self.replace_shown(true);
        self.next_id += 1;
        let id = format!("b{}", self.next_id);
        let mut state = InputBoxState {
            id: id.clone(),
            plugin_id: plugin_id.to_owned(),
            live,
            title: String::new(),
            prompt: String::new(),
            placeholder: String::new(),
            value: String::new(),
            password: false,
            back: false,
            busy: false,
            selection_from: -1,
            selection_to: -1,
            min_length: None,
            max_length: None,
            pattern: None,
            validation_message: None,
            explicit_severity: String::new(),
            explicit_message: String::new(),
            pending_accept: false,
        };
        apply_input_box_patch(&mut state, spec)?;
        self.shown = Some(ActivePopup::InputBox(state));
        Ok(id)
    }

    pub fn update_input_box(
        &mut self,
        plugin_id: &str,
        id: &str,
        patch: &Value,
    ) -> Result<(), PopupError> {
        validate_input_box_spec(patch)?;
        let Some(ActivePopup::InputBox(state)) = self.shown.as_mut() else {
            return Err(PopupError::NotFound("no matching input box".to_owned()));
        };
        if !state.live || state.id != id || state.plugin_id != plugin_id {
            return Err(PopupError::NotFound("no matching input box".to_owned()));
        }
        apply_input_box_patch(state, patch)?;
        let should_fire_accept = !state.busy && state.pending_accept && state.severity() != "error";
        if should_fire_accept {
            state.pending_accept = false;
            let event = DeliveredPopupEvent {
                plugin_id: state.plugin_id.clone(),
                event: format!("input_box:{}", state.id),
                data: json!({
                    "box": state.id,
                    "kind": "accept",
                    "value": state.value,
                }),
                coalesce_key: String::new(),
            };
            self.delivered.push(event);
        }
        Ok(())
    }

    pub fn close_input_box(&mut self, plugin_id: &str, id: &str) -> Result<Value, PopupError> {
        let matches = matches!(
            &self.shown,
            Some(ActivePopup::InputBox(b)) if b.live && b.id == id && b.plugin_id == plugin_id
        );
        if !matches {
            return Err(PopupError::NotFound("no matching input box".to_owned()));
        }
        self.replace_shown(true);
        Ok(json!({ "box": id }))
    }

    pub fn edit_value(&mut self, value: &str) {
        let Some(popup) = self.shown.as_mut() else {
            return;
        };
        match popup {
            ActivePopup::QuickPick(q) => {
                q.value = value.to_owned();
                if q.live {
                    self.delivered.push(DeliveredPopupEvent {
                        plugin_id: q.plugin_id.clone(),
                        event: format!("quick_pick:{}", q.id),
                        data: json!({ "pick": q.id, "kind": "value", "value": q.value }),
                        coalesce_key: format!("quick_pick:{}:value", q.id),
                    });
                }
            }
            ActivePopup::InputBox(b) => {
                b.value = value.to_owned();
                if b.live {
                    self.delivered.push(DeliveredPopupEvent {
                        plugin_id: b.plugin_id.clone(),
                        event: format!("input_box:{}", b.id),
                        data: json!({ "box": b.id, "kind": "value", "value": b.value }),
                        coalesce_key: format!("input_box:{}:value", b.id),
                    });
                }
            }
        }
    }

    pub fn set_active_item(&mut self, item_id: &str) {
        let Some(ActivePopup::QuickPick(q)) = self.shown.as_mut() else {
            return;
        };
        q.active = Some(item_id.to_owned());
        if q.live {
            self.delivered.push(DeliveredPopupEvent {
                plugin_id: q.plugin_id.clone(),
                event: format!("quick_pick:{}", q.id),
                data: json!({ "pick": q.id, "kind": "active", "item": item_id }),
                coalesce_key: String::new(),
            });
        }
    }

    pub fn trigger_button(&mut self, button_id: &str, item_id: Option<&str>) {
        let Some(ActivePopup::QuickPick(q)) = self.shown.as_ref() else {
            return;
        };
        if q.live {
            let mut data = json!({
                "pick": q.id,
                "kind": "button",
                "button": button_id,
            });
            if let Some(it) = item_id {
                data["item"] = Value::String(it.to_owned());
            }
            self.delivered.push(DeliveredPopupEvent {
                plugin_id: q.plugin_id.clone(),
                event: format!("quick_pick:{}", q.id),
                data,
                coalesce_key: String::new(),
            });
        } else {
            let id = q.id.clone();
            let plugin_id = q.plugin_id.clone();
            let mut result = json!({ "button": button_id });
            if let Some(it) = item_id {
                result["item"] = Value::String(it.to_owned());
            }
            self.shown = None;
            self.answers.push(AskAnswer {
                id,
                plugin_id,
                result,
            });
        }
    }

    pub fn trigger_back(&mut self) {
        let Some(popup) = self.shown.as_ref() else {
            return;
        };
        match popup {
            ActivePopup::QuickPick(q) if q.live => {
                self.delivered.push(DeliveredPopupEvent {
                    plugin_id: q.plugin_id.clone(),
                    event: format!("quick_pick:{}", q.id),
                    data: json!({ "pick": q.id, "kind": "back" }),
                    coalesce_key: String::new(),
                });
            }
            ActivePopup::InputBox(b) if b.live => {
                self.delivered.push(DeliveredPopupEvent {
                    plugin_id: b.plugin_id.clone(),
                    event: format!("input_box:{}", b.id),
                    data: json!({ "box": b.id, "kind": "back" }),
                    coalesce_key: String::new(),
                });
            }
            other => {
                let id = other.id().to_owned();
                let plugin_id = other.plugin_id().to_owned();
                self.shown = None;
                self.answers.push(AskAnswer {
                    id,
                    plugin_id,
                    result: json!({ "back": true }),
                });
            }
        }
    }

    pub fn accept_quick_pick(&mut self, chosen: Vec<String>) {
        let Some(ActivePopup::QuickPick(q)) = self.shown.as_ref() else {
            return;
        };
        let valid: Vec<String> = chosen
            .into_iter()
            .filter(|cid| {
                q.items
                    .iter()
                    .any(|it| it.id == *cid && it.kind != "separator" && it.disabled.is_none())
            })
            .collect();
        if q.live {
            self.delivered.push(DeliveredPopupEvent {
                plugin_id: q.plugin_id.clone(),
                event: format!("quick_pick:{}", q.id),
                data: json!({ "pick": q.id, "kind": "accept", "items": valid }),
                coalesce_key: String::new(),
            });
        } else {
            let id = q.id.clone();
            let plugin_id = q.plugin_id.clone();
            self.shown = None;
            self.answers.push(AskAnswer {
                id,
                plugin_id,
                result: json!({ "items": valid }),
            });
        }
    }

    pub fn accept_input_box(&mut self) {
        let Some(ActivePopup::InputBox(b)) = self.shown.as_mut() else {
            return;
        };
        if b.severity() == "error" {
            return;
        }
        if b.busy {
            b.pending_accept = true;
            return;
        }
        if b.live {
            let event = DeliveredPopupEvent {
                plugin_id: b.plugin_id.clone(),
                event: format!("input_box:{}", b.id),
                data: json!({ "box": b.id, "kind": "accept", "value": b.value }),
                coalesce_key: String::new(),
            };
            self.delivered.push(event);
        } else {
            let id = b.id.clone();
            let plugin_id = b.plugin_id.clone();
            let value = b.value.clone();
            self.shown = None;
            self.answers.push(AskAnswer {
                id,
                plugin_id,
                result: json!({ "value": value }),
            });
        }
    }

    pub fn dismiss_shown(&mut self) {
        self.replace_shown(true);
    }

    pub fn close_of(&mut self, plugin_id: &str) {
        if self
            .shown
            .as_ref()
            .is_some_and(|p| p.plugin_id() == plugin_id)
        {
            self.replace_shown(false);
        }
    }
}

fn validate_quick_pick_spec(spec: &Value, require_items: bool) -> Result<(), PopupError> {
    let Some(obj) = spec.as_object() else {
        return Err(PopupError::InvalidParams(
            "quick pick spec must be an object".to_owned(),
        ));
    };
    if require_items && !obj.contains_key("items") {
        return Err(PopupError::InvalidParams("missing items".to_owned()));
    }
    if let Some(items) = obj.get("items") {
        let Some(arr) = items.as_array() else {
            return Err(PopupError::InvalidParams(
                "items must be an array".to_owned(),
            ));
        };
        for item in arr {
            let Some(io) = item.as_object() else {
                return Err(PopupError::InvalidParams(
                    "item must be an object".to_owned(),
                ));
            };
            let kind = io.get("kind").and_then(Value::as_str).unwrap_or("");
            if kind != "separator"
                && io
                    .get("id")
                    .and_then(Value::as_str)
                    .is_none_or(str::is_empty)
            {
                return Err(PopupError::InvalidParams("item missing id".to_owned()));
            }
            if io
                .get("label")
                .and_then(Value::as_str)
                .is_none_or(str::is_empty)
            {
                return Err(PopupError::InvalidParams("item missing label".to_owned()));
            }
        }
    }
    Ok(())
}

fn validate_input_box_spec(spec: &Value) -> Result<(), PopupError> {
    let Some(obj) = spec.as_object() else {
        return Err(PopupError::InvalidParams(
            "input box spec must be an object".to_owned(),
        ));
    };
    if let Some(val) = obj.get("validation") {
        let Some(vobj) = val.as_object() else {
            return Err(PopupError::InvalidParams(
                "validation must be an object".to_owned(),
            ));
        };
        if let Some(pat) = vobj.get("pattern") {
            let Some(ps) = pat.as_str() else {
                return Err(PopupError::InvalidParams(
                    "validation.pattern must be a string".to_owned(),
                ));
            };
            if Regex::new(ps).is_err() {
                return Err(PopupError::InvalidParams(
                    "validation.pattern is not a valid regex".to_owned(),
                ));
            }
        }
    }
    if let Some(sel) = obj.get("selection") {
        let Some(sobj) = sel.as_object() else {
            return Err(PopupError::InvalidParams(
                "selection must be an object".to_owned(),
            ));
        };
        let from = sobj.get("from").and_then(Value::as_i64);
        let to = sobj.get("to").and_then(Value::as_i64);
        match (from, to) {
            (Some(f), Some(t)) if f >= 0 && t >= f => {}
            _ => {
                return Err(PopupError::InvalidParams(
                    "selection must have 0 <= from <= to".to_owned(),
                ));
            }
        }
    }
    Ok(())
}

fn apply_quick_pick_patch(state: &mut QuickPickState, patch: &Value) -> Result<(), PopupError> {
    if let Some(s) = patch.get("title").and_then(Value::as_str) {
        state.title = s.to_owned();
    }
    if let Some(s) = patch.get("placeholder").and_then(Value::as_str) {
        state.placeholder = s.to_owned();
    }
    if let Some(s) = patch.get("value").and_then(Value::as_str) {
        state.value = s.to_owned();
    }
    if let Some(b) = patch.get("many").and_then(Value::as_bool) {
        state.many = b;
    }
    if let Some(b) = patch.get("keep_order").and_then(Value::as_bool) {
        state.keep_order = b;
    }
    if let Some(b) = patch.get("back").and_then(Value::as_bool) {
        state.back = b;
    }
    if let Some(b) = patch.get("busy").and_then(Value::as_bool) {
        state.busy = b;
    }
    if let Some(s) = patch.get("active").and_then(Value::as_str) {
        state.active = Some(s.to_owned());
    }
    if let Some(items_val) = patch.get("items") {
        state.items = serde_json::from_value(items_val.clone())
            .map_err(|e| PopupError::InvalidParams(e.to_string()))?;
    }
    if let Some(btns_val) = patch.get("buttons") {
        state.buttons = serde_json::from_value(btns_val.clone())
            .map_err(|e| PopupError::InvalidParams(e.to_string()))?;
    }
    Ok(())
}

fn apply_input_box_patch(state: &mut InputBoxState, patch: &Value) -> Result<(), PopupError> {
    if let Some(s) = patch.get("title").and_then(Value::as_str) {
        state.title = s.to_owned();
    }
    if let Some(s) = patch.get("prompt").and_then(Value::as_str) {
        state.prompt = s.to_owned();
    }
    if let Some(s) = patch.get("placeholder").and_then(Value::as_str) {
        state.placeholder = s.to_owned();
    }
    if let Some(s) = patch.get("value").and_then(Value::as_str) {
        state.value = s.to_owned();
    }
    if let Some(b) = patch.get("password").and_then(Value::as_bool) {
        state.password = b;
    }
    if let Some(b) = patch.get("back").and_then(Value::as_bool) {
        state.back = b;
    }
    if let Some(b) = patch.get("busy").and_then(Value::as_bool) {
        state.busy = b;
    }
    if let Some(sel) = patch.get("selection").and_then(Value::as_object) {
        if let Some(f) = sel.get("from").and_then(Value::as_i64) {
            state.selection_from = f as i32;
        }
        if let Some(t) = sel.get("to").and_then(Value::as_i64) {
            state.selection_to = t as i32;
        }
    }
    if let Some(msg) = patch.get("message") {
        if msg.is_null() {
            state.explicit_severity.clear();
            state.explicit_message.clear();
        } else if let Some(mobj) = msg.as_object() {
            state.explicit_severity = mobj
                .get("severity")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            state.explicit_message = mobj
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
        }
    }
    if let Some(val) = patch.get("validation").and_then(Value::as_object) {
        state.min_length = val
            .get("min_length")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        state.max_length = val
            .get("max_length")
            .and_then(Value::as_u64)
            .map(|n| n as usize);
        state.pattern = val
            .get("pattern")
            .and_then(Value::as_str)
            .map(str::to_owned);
        state.validation_message = val
            .get("message")
            .and_then(Value::as_str)
            .map(str::to_owned);
    }
    Ok(())
}
