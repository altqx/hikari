use std::collections::BTreeMap;
use std::path::Path;

use gpui::App;
use hikari_lua_protocol::{
    DialogControl, DialogRequest, DialogResult, DialogValue, DialogValueType, dialog_value_type,
    initial_dialog_result,
};
use hikari_settings::{
    ClashChoice, MemoryStorage, NamedPreset, PresetsFile, Settings, SettingsStorage, Tier,
    TieredName, TieredPresets, WindowId, ids, json_of, other_tier, presets_of, remember_save_tier,
    remembered_save_tier,
};
use hikari_shell::SettingsHandle;
use serde_json::{Map as JsonMap, Value as JsonValue};

pub const MAX_KEPT_ANSWERS: usize = 200;
const DIALOG_PRESETS_SAVE_TIER_KEY: &str = "dialogPresets";

pub type NamedDialogValues = BTreeMap<String, DialogValue>;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct LastDialogAnswer {
    pub sent: NamedDialogValues,
    pub answered: NamedDialogValues,
    pub pressed: i32,
}

pub fn dialog_value_of(control: &DialogControl, value: &DialogValue) -> Option<DialogValue> {
    match dialog_value_type(&control.kind) {
        DialogValueType::None => Some(DialogValue::None),
        DialogValueType::Text => match value {
            DialogValue::Text(s) => Some(DialogValue::Text(s.clone())),
            _ => None,
        },
        DialogValueType::Integer => {
            let raw = match value {
                DialogValue::Integer(i) => *i,
                DialogValue::Number(d)
                    if d.is_finite()
                        && d.trunc() == *d
                        && *d >= f64::from(i32::MIN)
                        && *d <= f64::from(i32::MAX) =>
                {
                    *d as i32
                }
                _ => return None,
            };
            Some(DialogValue::Integer(
                raw.max(control.int_min).min(control.int_max),
            ))
        }
        DialogValueType::Number => {
            let raw = match value {
                DialogValue::Number(d) if d.is_finite() => *d,
                DialogValue::Integer(i) => f64::from(*i),
                _ => return None,
            };
            Some(DialogValue::Number(
                raw.max(control.number_min).min(control.number_max),
            ))
        }
        DialogValueType::Boolean => match value {
            DialogValue::Boolean(b) => Some(DialogValue::Boolean(*b)),
            _ => None,
        },
    }
}

pub fn accepted_dialog_value(control: &DialogControl, value: &DialogValue) -> Option<DialogValue> {
    if control.kind == "dropdown"
        && let DialogValue::Text(s) = value
        && !control.items.iter().any(|item| item == s)
    {
        return None;
    }
    dialog_value_of(control, value)
}

pub fn named_dialog_values(request: &DialogRequest, result: &DialogResult) -> NamedDialogValues {
    let mut out = NamedDialogValues::new();
    for (i, control) in request.controls.iter().enumerate() {
        let Some(value) = result.values.get(i) else {
            continue;
        };
        if control.name.is_empty()
            || dialog_value_type(&control.kind) == DialogValueType::None
            || matches!(value, DialogValue::None)
        {
            continue;
        }
        out.insert(control.name.clone(), value.clone());
    }
    out
}

pub fn filled_by_name(
    request: &DialogRequest,
    mut base: DialogResult,
    values: &NamedDialogValues,
) -> DialogResult {
    base.values
        .resize(request.controls.len(), DialogValue::None);
    for (i, control) in request.controls.iter().enumerate() {
        if control.name.is_empty() {
            continue;
        }
        if let Some(val) = values.get(&control.name)
            && let Some(accepted) = accepted_dialog_value(control, val)
        {
            base.values[i] = accepted;
        }
    }
    base
}

pub fn last_dialog_answer(request: &DialogRequest, answer: &DialogResult) -> LastDialogAnswer {
    LastDialogAnswer {
        sent: named_dialog_values(request, &initial_dialog_result(request)),
        answered: named_dialog_values(request, answer),
        pressed: answer.pressed,
    }
}

pub fn safe_prefill(request: &DialogRequest, last: &LastDialogAnswer) -> DialogResult {
    let mut out = initial_dialog_result(request);
    for (i, control) in request.controls.iter().enumerate() {
        if control.name.is_empty() {
            continue;
        }
        let Some(prev_init) = last.sent.get(&control.name) else {
            continue;
        };
        if dialog_value_of(control, prev_init).as_ref() != Some(&out.values[i]) {
            continue;
        }
        if let Some(prev_ans) = last.answered.get(&control.name)
            && let Some(accepted) = accepted_dialog_value(control, prev_ans)
        {
            out.values[i] = accepted;
        }
    }
    out
}

/// `recorded` as the answer to the same dialog shown again, matched by position so unnamed controls
/// keep their values.
pub fn replayed_answer(request: &DialogRequest, recorded: &DialogResult) -> DialogResult {
    let mut out = initial_dialog_result(request);
    out.pressed = recorded.pressed;
    for ((control, value), slot) in request
        .controls
        .iter()
        .zip(&recorded.values)
        .zip(&mut out.values)
    {
        if let Some(accepted) = accepted_dialog_value(control, value) {
            *slot = accepted;
        }
    }
    out
}

pub fn is_question(request: &DialogRequest) -> bool {
    request
        .controls
        .iter()
        .all(|c| dialog_value_type(&c.kind) == DialogValueType::None)
}

pub fn cancel_answer(request: &DialogRequest, pressed: i32) -> bool {
    if pressed < 0 {
        return true;
    }
    if request.buttons.is_empty() {
        return pressed == 1;
    }
    request
        .button_ids
        .get(pressed as usize)
        .is_some_and(|id| id == "cancel")
}

/// Computes the stable 16-hex-character key for `(script, request)` based on control kinds and names.
pub fn dialog_memory_key(script: &str, request: &DialogRequest) -> String {
    let mut hasher = sha1_smol::Sha1::from(script);
    for c in &request.controls {
        hasher.update(b"\n");
        hasher.update(c.kind.as_bytes());
        hasher.update(b"\t");
        hasher.update(c.name.as_bytes());
    }
    let digest = hasher.digest().bytes();
    let mut hex = String::with_capacity(16);
    for byte in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}

/// Computes the remembered-geometry dialog id (`"automation.<hex>"`), or empty when `source` is empty.
pub fn dialog_geometry_id(source: &str, request: &DialogRequest) -> String {
    if source.is_empty() {
        return String::new();
    }
    format!("automation.{}", dialog_memory_key(source, request))
}

fn to_json_map(values: &NamedDialogValues) -> JsonMap<String, JsonValue> {
    let mut out = JsonMap::new();
    for (name, value) in values {
        match value {
            DialogValue::None => {}
            DialogValue::Text(s) => {
                out.insert(name.clone(), JsonValue::String(s.clone()));
            }
            DialogValue::Integer(i) => {
                out.insert(name.clone(), JsonValue::from(*i));
            }
            DialogValue::Number(d) => {
                if let Some(n) = serde_json::Number::from_f64(*d) {
                    out.insert(name.clone(), JsonValue::Number(n));
                }
            }
            DialogValue::Boolean(b) => {
                out.insert(name.clone(), JsonValue::Bool(*b));
            }
        }
    }
    out
}

fn from_json_map(object: &JsonMap<String, JsonValue>) -> NamedDialogValues {
    let mut out = NamedDialogValues::new();
    for (name, value) in object {
        match value {
            JsonValue::String(s) => {
                out.insert(name.clone(), DialogValue::Text(s.clone()));
            }
            JsonValue::Number(n) => {
                if let Some(d) = n.as_f64() {
                    out.insert(name.clone(), DialogValue::Number(d));
                }
            }
            JsonValue::Bool(b) => {
                out.insert(name.clone(), DialogValue::Boolean(*b));
            }
            _ => {}
        }
    }
    out
}

fn find_row(rows: &[String], key: &str) -> Option<(usize, JsonValue)> {
    let prefix = format!("{key}\t");
    for (idx, row) in rows.iter().enumerate() {
        if let Some(rest) = row.strip_prefix(&prefix)
            && let Ok(parsed) = serde_json::from_str::<JsonValue>(rest)
        {
            return Some((idx, parsed));
        }
    }
    None
}

fn encode_row(key: &str, json: &JsonValue) -> String {
    let compact = serde_json::to_string(json).unwrap_or_default();
    format!("{key}\t{compact}")
}

/// Persistent per-(script, dialog) last answers and tiered presets.
pub struct ScriptDialogMemory<S: SettingsStorage = MemoryStorage> {
    settings: Settings<S>,
    project: PresetsFile,
}

const LIVE_LISTS: [&str; 3] = [
    ids::AUTOMATION_DIALOG_ANSWERS,
    ids::AUTOMATION_DIALOG_PRESETS,
    ids::WORKSPACE_SAVE_TIERS,
];

impl ScriptDialogMemory<MemoryStorage> {
    pub fn in_memory() -> Self {
        Self::new(Settings::new(MemoryStorage::default()))
    }

    /// A copy of the user's settings with the presets of the project at `project_root`; `None`
    /// without live settings.
    pub fn from_live(project_root: Option<&Path>, cx: &App) -> Option<Self> {
        let mut memory = Self::in_memory();
        if let Some(root) = project_root {
            memory.set_project_root(root);
        }
        memory.load_live(cx).then_some(memory)
    }

    /// Runs `change` on the live settings' current values and stores what it changed.
    pub fn update_live<R>(&mut self, cx: &mut App, change: impl FnOnce(&mut Self) -> R) -> R {
        self.load_live(cx);
        let out = change(self);
        self.store_live(cx);
        out
    }

    fn load_live(&mut self, cx: &App) -> bool {
        let Some(live) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
            return false;
        };
        for id in LIVE_LISTS {
            let _ = self.settings.set(id, live.list(id, WindowId::YOURS));
        }
        let _ = self.settings.set(
            ids::AUTOMATION_FILL_LAST_ANSWERS,
            live.boolean(ids::AUTOMATION_FILL_LAST_ANSWERS, WindowId::YOURS),
        );
        true
    }

    fn store_live(&self, cx: &mut App) {
        let Some(live) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
            return;
        };
        live.update(cx, |live, cx| {
            for id in LIVE_LISTS {
                let rows = self.settings.list(id);
                if rows != live.list(id, WindowId::YOURS) {
                    let _ = live.set(id, rows, cx);
                }
            }
            live.flush();
        });
    }
}

impl<S: SettingsStorage> ScriptDialogMemory<S> {
    pub fn new(settings: Settings<S>) -> Self {
        Self {
            settings,
            project: PresetsFile::empty(),
        }
    }

    pub fn settings(&self) -> &Settings<S> {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut Settings<S> {
        &mut self.settings
    }

    pub fn fill_last_answers(&self) -> bool {
        self.settings.boolean(ids::AUTOMATION_FILL_LAST_ANSWERS)
    }

    pub fn set_project_root(&mut self, root: impl AsRef<Path>) {
        let root = root.as_ref();
        if root != self.project.root() {
            self.project = PresetsFile::open(root);
        }
    }

    pub fn clear_project_root(&mut self) {
        self.project = PresetsFile::empty();
    }

    pub fn has_project(&self) -> bool {
        !self.project.root().as_os_str().is_empty()
    }

    pub fn last_answer(&self, key: &str) -> Option<LastDialogAnswer> {
        let rows = self.settings.list(ids::AUTOMATION_DIALOG_ANSWERS);
        let (_, json) = find_row(&rows, key)?;
        let obj = json.as_object()?;
        let sent = obj
            .get("sent")
            .and_then(JsonValue::as_object)
            .map(from_json_map)
            .unwrap_or_default();
        let answered = obj
            .get("answered")
            .and_then(JsonValue::as_object)
            .map(from_json_map)
            .unwrap_or_default();
        let pressed = obj
            .get("button")
            .and_then(JsonValue::as_i64)
            .and_then(|v| i32::try_from(v).ok())
            .unwrap_or(-1);
        Some(LastDialogAnswer {
            sent,
            answered,
            pressed,
        })
    }

    pub fn remember(&mut self, key: &str, answer: &LastDialogAnswer) {
        let mut rows = self.settings.list(ids::AUTOMATION_DIALOG_ANSWERS);
        if let Some((idx, _)) = find_row(&rows, key) {
            rows.remove(idx);
        }
        let mut obj = JsonMap::new();
        obj.insert(
            "sent".to_owned(),
            JsonValue::Object(to_json_map(&answer.sent)),
        );
        obj.insert(
            "answered".to_owned(),
            JsonValue::Object(to_json_map(&answer.answered)),
        );
        obj.insert("button".to_owned(), JsonValue::from(answer.pressed));
        rows.insert(0, encode_row(key, &JsonValue::Object(obj)));
        rows.truncate(MAX_KEPT_ANSWERS);
        let _ = self.settings.set(ids::AUTOMATION_DIALOG_ANSWERS, rows);
    }

    fn tiered(&self, key: &str) -> TieredPresets {
        let mut out = TieredPresets::default();
        let mine_rows = self.settings.list(ids::AUTOMATION_DIALOG_PRESETS);
        if let Some((_, JsonValue::Array(arr))) = find_row(&mine_rows, key) {
            *out.of_mut(Tier::Mine) = presets_of(&arr);
        }
        let project_rows = self.project.list(ids::AUTOMATION_DIALOG_PRESETS);
        if let Some((_, JsonValue::Array(arr))) = find_row(&project_rows, key) {
            *out.of_mut(Tier::Project) = presets_of(&arr);
        }
        out
    }

    fn store_tier(&mut self, key: &str, presets: &TieredPresets, tier: Tier) {
        let with_row = |mut rows: Vec<String>| -> Vec<String> {
            let list = json_of(presets.of(tier));
            let existing = find_row(&rows, key).map(|(idx, _)| idx);
            if list.is_empty() {
                if let Some(idx) = existing {
                    rows.remove(idx);
                }
            } else {
                let encoded = encode_row(key, &JsonValue::Array(list));
                if let Some(idx) = existing {
                    rows[idx] = encoded;
                } else {
                    rows.push(encoded);
                }
            }
            rows
        };

        if tier == Tier::Project {
            let before = self.project.list(ids::AUTOMATION_DIALOG_PRESETS);
            let after = with_row(before.clone());
            if after != before {
                self.project.set(ids::AUTOMATION_DIALOG_PRESETS, &after);
            }
            return;
        }
        let before = self.settings.list(ids::AUTOMATION_DIALOG_PRESETS);
        let after = with_row(before);
        let _ = self.settings.set(ids::AUTOMATION_DIALOG_PRESETS, after);
    }

    pub fn presets(&self, key: &str) -> Vec<String> {
        self.tiered(key)
            .rows()
            .into_iter()
            .filter(|row| !row.hidden)
            .map(|row| row.name)
            .collect()
    }

    pub fn preset_rows(&self, key: &str) -> Vec<TieredName> {
        self.tiered(key).rows()
    }

    pub fn preset(&self, key: &str, name: &str, tier: Option<Tier>) -> Option<NamedDialogValues> {
        let tiered = self.tiered(key);
        let found = tiered.preset(name, tier)?;
        Some(from_json_map(&found.values))
    }

    pub fn save_preset(&mut self, key: &str, name: &str, values: &NamedDialogValues, tier: Tier) {
        if name.is_empty() || (tier == Tier::Project && !self.has_project()) {
            return;
        }
        let mut tiered = self.tiered(key);
        tiered.save(
            tier,
            NamedPreset {
                name: name.to_owned(),
                values: to_json_map(values),
            },
        );
        self.store_tier(key, &tiered, tier);
    }

    pub fn delete_preset(&mut self, key: &str, name: &str, tier: Option<Tier>) {
        let mut tiered = self.tiered(key);
        let Some(at) = tiered.find(name, tier) else {
            return;
        };
        if tiered.hidden(name, at) || !tiered.remove(at, name) {
            return;
        }
        self.store_tier(key, &tiered, at);
    }

    pub fn preset_clash(&self, key: &str, name: &str, from: Tier) -> Option<String> {
        self.tiered(key).clash(name, from)
    }

    pub fn send_preset(
        &mut self,
        key: &str,
        name: &str,
        from: Tier,
        choice: &ClashChoice,
        move_item: bool,
    ) -> Option<String> {
        if !self.has_project() {
            return None;
        }
        let mut tiered = self.tiered(key);
        let landed = tiered.send(name, from, choice, move_item)?;
        self.store_tier(key, &tiered, other_tier(from));
        if move_item {
            self.store_tier(key, &tiered, from);
        }
        Some(landed)
    }

    pub fn preferred_save_tier(&self) -> Tier {
        if !self.has_project() {
            return Tier::Mine;
        }
        let rows = self.settings.list(ids::WORKSPACE_SAVE_TIERS);
        remembered_save_tier(&rows, DIALOG_PRESETS_SAVE_TIER_KEY).unwrap_or(Tier::Project)
    }

    pub fn set_preferred_save_tier(&mut self, tier: Tier) {
        let rows = self.settings.list(ids::WORKSPACE_SAVE_TIERS);
        let rows = remember_save_tier(rows, DIALOG_PRESETS_SAVE_TIER_KEY, tier);
        let _ = self.settings.set(ids::WORKSPACE_SAVE_TIERS, rows);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::Defaults;
    use hikari_shell::SettingsEntity;

    #[test]
    fn dialog_keys_find_what_the_qt_app_saved() {
        let control = |kind: &str, name: &str| DialogControl {
            kind: kind.into(),
            name: name.into(),
            ..Default::default()
        };
        let request = DialogRequest {
            controls: vec![control("dropdown", "pick"), control("edit", "name")],
            ..Default::default()
        };
        assert_eq!(
            dialog_memory_key("/scripts/a.lua", &request),
            "1ae80748d1cf681a"
        );
    }

    #[gpui::test]
    fn open_dialogs_keep_each_others_answers(cx: &mut TestAppContext) {
        cx.update(|cx| {
            let live = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            cx.set_global(SettingsHandle(live));
            let answer = LastDialogAnswer::default();
            let mut first = ScriptDialogMemory::from_live(None, cx).unwrap();
            let mut second = ScriptDialogMemory::from_live(None, cx).unwrap();
            first.update_live(cx, |m| m.remember("one", &answer));
            second.update_live(cx, |m| m.remember("two", &answer));
            let now = ScriptDialogMemory::from_live(None, cx).unwrap();
            assert_eq!(now.last_answer("one"), Some(answer.clone()));
            assert_eq!(now.last_answer("two"), Some(answer));
        });
    }
}
