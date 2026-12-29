use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Context, ElementId, Entity, Focusable as _, Global,
    MouseButton, Render, SharedString, Subscription, WeakEntity, Window, div, prelude::*, px,
};
use gpui_component::Sizable as _;
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::manifest::{Manifest, Setting, SettingType};
use hikari_plugin_protocol::project_plugins::projectable;
use hikari_plugin_runtime::secrets::{PluginSecrets, SecretOwner};
use hikari_settings::{PluginCatalogueRow, search_catalogue};
use hikari_shell::controls::{
    BODY_TEXT, Button, CONTROL_HEIGHT, CheckBox, ComboBox, ControlColours, FieldLook, TextField,
    ToolButton, field_frame,
};
use hikari_shell::{
    CommandRegistry, I18nHandle, ServiceRegistryGlobal, SettingsPageId, SettingsPageMeta,
    SettingsPageRegistration, SettingsPageState, SettingsSectionMeta, SettingsTab, active_theme,
    colour_to_rgba,
};
use hikari_theme::IconBridge;
use serde_json::{Map, Value, json};

use crate::manager::PluginManagerController;
use crate::runtime::{ManagedPluginSnapshot, PluginRuntimeGlobal};
use crate::wiring::COMMAND_PLUGINS;

pub const PLUGINS_SETTINGS_PAGE_ID: &str = "plugins";
pub const PLUGINS_SETTINGS_PAGE_ORDER: u16 = 1150;
const PLUGIN_API_VERSION: i64 = 1;
const DEFAULT_LIST_LIMIT: usize = 256;
const LABEL_WIDTH: f32 = 220.0;
const NUMBER_FIELD_WIDTH: f32 = 120.0;

/// Reads and writes the plugin settings a window's Project sets in `project.toml`.
pub trait ProjectPluginSettings: Send + Sync {
    /// The values the Project at `project_root` sets for `plugin`, or `None` without a trusted Project.
    fn values(&self, project_root: &Path, plugin: &str, cx: &App) -> Option<Map<String, Value>>;
    /// Sets one value (`null` removes it); returns why it couldn't, or an empty string.
    fn set(
        &self,
        project_root: &Path,
        plugin: &str,
        setting: &str,
        json_value: &str,
        cx: &mut App,
    ) -> String;
}

#[derive(Clone)]
pub struct ProjectPluginSettingsGlobal(pub Arc<dyn ProjectPluginSettings>);

impl Global for ProjectPluginSettingsGlobal {}

/// The secret plugin settings, kept in the system keychain.
#[derive(Clone)]
pub struct PluginSecretsGlobal(pub Arc<Mutex<PluginSecrets>>);

impl Global for PluginSecretsGlobal {}

/// The app's plugin secrets, read from the system keychain on first use.
pub fn plugin_secrets(cx: &mut App) -> Option<Arc<Mutex<PluginSecrets>>> {
    if let Some(global) = cx.try_global::<PluginSecretsGlobal>() {
        return Some(global.0.clone());
    }
    let store = cx
        .try_global::<ServiceRegistryGlobal>()?
        .0
        .credential_store()
        .clone();
    let secrets = Arc::new(Mutex::new(PluginSecrets::new(store)));
    cx.set_global(PluginSecretsGlobal(secrets.clone()));
    Some(secrets)
}

fn part_id(part: &'static str, key: &str) -> ElementId {
    (ElementId::from(part), key.to_owned()).into()
}

fn tr(cx: &App, key: &str) -> SharedString {
    tr_args(cx, key, &[])
}

fn tr_args(cx: &App, key: &str, args: &[(&str, String)]) -> SharedString {
    let Some(handle) = cx.try_global::<I18nHandle>() else {
        return SharedString::from(key.to_owned());
    };
    let mut fluent = FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    SharedString::from(handle.0.read(cx).runtime().format(key, &fluent))
}

fn text_of(definition: &Value, key: &str) -> String {
    definition
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned()
}

fn note_of(setting: &Setting) -> String {
    let deprecated = text_of(&setting.definition, "deprecated");
    if deprecated.is_empty() {
        text_of(&setting.definition, "description")
    } else {
        deprecated
    }
}

fn setting_id(plugin: &str, setting: &Setting) -> String {
    format!("plugin.{plugin}.{}", setting.id)
}

fn catalogue_row(plugin: &ManagedPluginSnapshot, setting: &Setting) -> PluginCatalogueRow {
    let keywords = setting.definition.get("keywords").and_then(Value::as_array);
    PluginCatalogueRow {
        setting: setting_id(&plugin.id, setting),
        plugin: plugin.id.clone(),
        plugin_name: plugin.name.clone(),
        label: setting.title.clone(),
        description: note_of(setting),
        keywords: keywords
            .into_iter()
            .flatten()
            .filter_map(|word| word.as_str().map(str::to_owned))
            .collect(),
        projectable: projectable(setting),
    }
}

fn catalogue_rows(cx: &App) -> Vec<PluginCatalogueRow> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>() else {
        return Vec::new();
    };
    rt.with_state(|st| {
        let mut plugins: Vec<&ManagedPluginSnapshot> = st.plugins.values().collect();
        plugins.sort_by_key(|plugin| plugin.name.to_lowercase());
        plugins
            .into_iter()
            .flat_map(|plugin| {
                let settings = plugin.manifest.settings.iter();
                settings.map(move |setting| catalogue_row(plugin, setting))
            })
            .collect()
    })
}

fn settings_found(tab: SettingsTab, query: &str, cx: &App) -> BTreeSet<String> {
    let translate = |id: &'static str| -> Cow<'static, str> { tr(cx, id).to_string().into() };
    let project = tab == SettingsTab::Project;
    search_catalogue::<&str>(query, &catalogue_rows(cx), &[], project, &translate).settings
}

#[derive(Clone)]
struct Row {
    tab: SettingsTab,
    plugin: String,
    setting: Setting,
    value: Value,
    set_here: bool,
    changed: bool,
    set_in_project: bool,
}

impl Row {
    fn key(&self) -> String {
        let side = if self.tab == SettingsTab::Project {
            "p"
        } else {
            "y"
        };
        format!("{side}:{}/{}", self.plugin, self.setting.id)
    }

    fn deprecated(&self) -> String {
        text_of(&self.setting.definition, "deprecated")
    }

    fn note(&self) -> String {
        note_of(&self.setting)
    }

    fn list(&self) -> Vec<String> {
        self.value
            .as_array()
            .into_iter()
            .flatten()
            .map(|v| v.as_str().unwrap_or_default().to_owned())
            .collect()
    }

    /// What `text`, typed into the row's field or into the field of its `item`, does to the value.
    fn typed(&self, item: Option<usize>, text: String) -> Typed {
        let value = match (self.setting.setting_type, item) {
            (SettingType::List, Some(index)) => {
                let mut items = self.list();
                let Some(item) = items.get_mut(index) else {
                    return Typed::Unchanged;
                };
                *item = text;
                json!(items)
            }
            (kind @ (SettingType::Integer | SettingType::Number), _) => {
                let whole = kind == SettingType::Integer;
                let number = text.trim().parse::<f64>().ok();
                let number = number.filter(|n| n.is_finite() && (!whole || n.fract() == 0.0));
                let Some(number) = number else {
                    return Typed::NotANumber;
                };
                if self.value.as_f64() == Some(number) {
                    return Typed::Unchanged;
                }
                if whole {
                    json!(number as i64)
                } else {
                    json!(number)
                }
            }
            (SettingType::Secret, _) if text.is_empty() => Value::Null,
            _ => Value::String(text),
        };
        if value == self.value {
            Typed::Unchanged
        } else {
            Typed::Changed(value)
        }
    }
}

#[derive(Debug, PartialEq)]
enum Typed {
    Unchanged,
    Changed(Value),
    NotANumber,
}

struct Section {
    plugin: ManagedPluginSnapshot,
    groups: Vec<(String, Vec<Row>)>,
}

enum Elsewhere {
    SetInProject { link: bool },
    UsesYours,
}

/// Settings › Plugins: each plugin's own settings, on Yours and on the Project tab.
pub struct PluginsSettingsPageView {
    state: Entity<SettingsPageState>,
    texts: HashMap<String, Entity<InputState>>,
    areas: HashMap<String, Entity<TextareaState>>,
    synced: HashMap<String, String>,
    shown_secrets: HashSet<String>,
    problems: HashMap<String, String>,
    _subs: Vec<Subscription>,
}

impl PluginsSettingsPageView {
    pub fn new(state: Entity<SettingsPageState>, cx: &mut Context<Self>) -> Self {
        let observe = cx.observe(&state, |_, _, cx| cx.notify());
        let save_on_close = cx.on_release(Self::save_typed_fields);
        Self {
            state,
            texts: HashMap::new(),
            areas: HashMap::new(),
            synced: HashMap::new(),
            shown_secrets: HashSet::new(),
            problems: HashMap::new(),
            _subs: vec![observe, save_on_close],
        }
    }

    fn tab(&self, cx: &App) -> SettingsTab {
        self.state.read(cx).tab
    }

    fn project_root(&self, cx: &App) -> Option<PathBuf> {
        self.state.read(cx).project_root.clone()
    }

    fn project_values(&self, plugin: &str, cx: &App) -> Option<Map<String, Value>> {
        let root = self.project_root(cx)?;
        cx.try_global::<ProjectPluginSettingsGlobal>()?
            .0
            .values(&root, plugin, cx)
    }

    fn sections(&self, tab: SettingsTab, query: &str, cx: &mut App) -> Vec<Section> {
        let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
            return Vec::new();
        };
        let mut plugins: Vec<ManagedPluginSnapshot> = rt.with_state(|st| {
            st.plugins
                .values()
                .filter(|p| !p.manifest.settings.is_empty())
                .cloned()
                .collect()
        });
        plugins.sort_by_key(|p| p.name.to_lowercase());
        let found = (!query.is_empty()).then(|| settings_found(tab, query, cx));
        let secrets = plugin_secrets(cx);
        let mut out = Vec::new();
        for plugin in plugins {
            let owner = SecretOwner::new(&plugin.id, plugin.is_dev);
            if let Some(secrets) = &secrets {
                secrets
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .load(&owner, &plugin.manifest);
            }
            let project = self.project_values(&plugin.id, cx);
            let mut settings: Vec<&Setting> = plugin
                .manifest
                .settings
                .iter()
                .filter(|s| tab == SettingsTab::Yours || projectable(s))
                .collect();
            settings.sort_by_key(|s| {
                s.definition
                    .get("order")
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
            });
            let mut groups: Vec<(String, Vec<Row>)> = Vec::new();
            for setting in settings {
                let yours = if setting.secret() {
                    secrets
                        .as_ref()
                        .and_then(|s| {
                            s.lock()
                                .unwrap_or_else(PoisonError::into_inner)
                                .text(&owner, &setting.id)
                                .map(|t| Value::String(t.to_owned()))
                        })
                        .unwrap_or(Value::Null)
                } else {
                    plugin
                        .settings
                        .get(&setting.id)
                        .cloned()
                        .unwrap_or_else(|| setting.fallback())
                };
                let in_project = project.as_ref().and_then(|p| p.get(&setting.id)).cloned();
                let set_in_project = in_project.is_some();
                let (value, set_here, changed) = match tab {
                    SettingsTab::Project => (
                        in_project.unwrap_or_else(|| yours.clone()),
                        set_in_project,
                        set_in_project,
                    ),
                    SettingsTab::Yours => {
                        let changed = plugin.settings.contains_key(&setting.id)
                            && yours != setting.fallback();
                        (yours, true, changed)
                    }
                };
                let row = Row {
                    tab,
                    plugin: plugin.id.clone(),
                    setting: setting.clone(),
                    value,
                    set_here,
                    changed,
                    set_in_project,
                };
                if !row.deprecated().is_empty() && !row.changed {
                    continue;
                }
                let id = setting_id(&plugin.id, setting);
                if found.as_ref().is_some_and(|found| !found.contains(&id)) {
                    continue;
                }
                let group = text_of(&setting.definition, "group");
                match groups.iter_mut().find(|(name, _)| *name == group) {
                    Some((_, rows)) => rows.push(row),
                    None => groups.push((group, vec![row])),
                }
            }
            if groups.is_empty() && (tab == SettingsTab::Project || !query.is_empty()) {
                continue;
            }
            out.push(Section { plugin, groups });
        }
        out
    }

    fn row_by_key(&self, key: &str, cx: &mut App) -> Option<Row> {
        let tab = if key.starts_with("p:") {
            SettingsTab::Project
        } else {
            SettingsTab::Yours
        };
        self.sections(tab, "", cx)
            .into_iter()
            .flat_map(|s| s.groups.into_iter().flat_map(|(_, rows)| rows))
            .find(|row| row.key() == key)
    }

    fn keep(&mut self, row: &Row, value: Value, cx: &mut Context<Self>) {
        let key = row.key();
        let problem = self.store(row, value, cx);
        if problem.is_empty() {
            self.problems.remove(&key);
        } else {
            self.problems.insert(key, problem);
        }
        cx.notify();
    }

    fn store(&self, row: &Row, value: Value, cx: &mut App) -> String {
        match row.tab {
            SettingsTab::Project => self.keep_in_project(row, &value, cx),
            SettingsTab::Yours => self.keep_yours(row, value, cx),
        }
    }

    fn keep_in_project(&self, row: &Row, value: &Value, cx: &mut App) -> String {
        let (Some(root), Some(host)) = (
            self.project_root(cx),
            cx.try_global::<ProjectPluginSettingsGlobal>().cloned(),
        ) else {
            return tr(cx, "options-this-window-has-no-trusted").to_string();
        };
        host.0
            .set(&root, &row.plugin, &row.setting.id, &value.to_string(), cx)
    }

    fn keep_yours(&self, row: &Row, value: Value, cx: &mut App) -> String {
        set_plugin_setting(&row.plugin, &row.setting.id, value, cx)
            .err()
            .unwrap_or_default()
    }

    fn reset(&mut self, row: &Row, cx: &mut Context<Self>) {
        let value = match row.tab {
            SettingsTab::Project => Value::Null,
            SettingsTab::Yours => row.setting.fallback(),
        };
        self.keep(row, value, cx);
    }

    fn commit_text(&mut self, key: &str, text: String, cx: &mut Context<Self>) {
        let Some((row, item)) = self.row_of_field(key, cx) else {
            return;
        };
        match row.typed(item, text.clone()) {
            Typed::Unchanged => {
                if self.shows_stored(&row, cx) && self.problems.remove(&row.key()).is_some() {
                    cx.notify();
                }
            }
            Typed::Changed(value) => self.keep(&row, value, cx),
            Typed::NotANumber => {
                let problem = tr(cx, "options-enter-a-number").to_string();
                self.problems.insert(key.to_owned(), problem);
                cx.notify();
            }
        }
        if !self.problems.contains_key(&row.key()) {
            self.synced.insert(key.to_owned(), text);
        }
    }

    fn shows_stored(&self, row: &Row, cx: &App) -> bool {
        row.list().iter().enumerate().all(|(index, item)| {
            self.texts
                .get(&format!("{}#{index}", row.key()))
                .is_none_or(|field| field.read(cx).value().as_ref() == item.as_str())
        })
    }

    /// The row whose field has `key`, and the item the field is for when the row is a list.
    fn row_of_field(&self, key: &str, cx: &mut App) -> Option<(Row, Option<usize>)> {
        let (row_key, item) = match key.rsplit_once('#') {
            Some((row_key, item)) => (row_key, item.parse().ok()),
            None => (key, None),
        };
        Some((self.row_by_key(row_key, cx)?, item))
    }

    fn save_typed_fields(&mut self, cx: &mut App) {
        let texts = self.texts.iter();
        let texts = texts.map(|(key, field)| (key.clone(), field.read(cx).value().to_string()));
        let areas = self.areas.iter();
        let areas = areas.map(|(key, field)| (key.clone(), field.read(cx).value().to_string()));
        let mut typed: Vec<_> = texts.chain(areas).collect();
        typed.retain(|(key, text)| self.synced.get(key) != Some(text));
        for (key, text) in typed {
            let Some((row, item)) = self.row_of_field(&key, cx) else {
                continue;
            };
            if let Typed::Changed(value) = row.typed(item, text) {
                self.store(&row, value, cx);
            }
        }
    }

    fn text_state(
        &mut self,
        key: &str,
        text: &str,
        masked: bool,
        placeholder: Option<SharedString>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<InputState> {
        if let Some(state) = self.texts.get(key).cloned() {
            let focused = state.read(cx).focus_handle(cx).is_focused(window);
            if !focused && self.synced.get(key).map(String::as_str) != Some(text) {
                state.update(cx, |s, cx| {
                    s.set_value(SharedString::from(text.to_owned()), window, cx)
                });
                self.synced.insert(key.to_owned(), text.to_owned());
            }
            state.update(cx, |s, cx| {
                s.set_masked(masked, window, cx);
                if let Some(text) = placeholder
                    && *s.presentation().placeholder() != text
                {
                    s.set_placeholder(text, window, cx);
                }
            });
            return state;
        }
        let state = cx.new(|cx| {
            let mut s = InputState::new(window, cx)
                .default_value(text.to_owned())
                .masked(masked);
            if let Some(placeholder) = placeholder {
                s = s.placeholder(placeholder);
            }
            s
        });
        let owned = key.to_owned();
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let text = state.read(cx).value().to_string();
                    this.commit_text(&owned, text, cx);
                }
            },
        );
        self._subs.push(sub);
        self.texts.insert(key.to_owned(), state.clone());
        self.synced.insert(key.to_owned(), text.to_owned());
        state
    }

    fn area_state(
        &mut self,
        key: &str,
        text: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Entity<TextareaState> {
        if let Some(state) = self.areas.get(key).cloned() {
            let focused = state.read(cx).focus_handle(cx).is_focused(window);
            if !focused && self.synced.get(key).map(String::as_str) != Some(text) {
                state.update(cx, |s, cx| {
                    s.set_value(SharedString::from(text.to_owned()), window, cx)
                });
                self.synced.insert(key.to_owned(), text.to_owned());
            }
            return state;
        }
        let state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .auto_grow(1, 20)
                .default_value(text.to_owned())
        });
        let owned = key.to_owned();
        let sub = cx.subscribe_in(
            &state,
            window,
            move |this, state, event: &InputEvent, _, cx| {
                if matches!(event, InputEvent::Blur) {
                    let text = state.read(cx).value().to_string();
                    this.commit_text(&owned, text, cx);
                }
            },
        );
        self._subs.push(sub);
        self.areas.insert(key.to_owned(), state.clone());
        self.synced.insert(key.to_owned(), text.to_owned());
        state
    }

    fn control(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let key = row.key();
        let this = cx.entity().downgrade();
        let error = self.problems.contains_key(&key);
        match row.setting.setting_type {
            SettingType::Boolean => {
                let row = row.clone();
                CheckBox::new(part_id("setting", &key), row.setting.title.clone())
                    .checked(row.value == Value::Bool(true))
                    .on_toggle(move |on, _, cx| {
                        update(&this, cx, |v, cx| v.keep(&row, Value::Bool(on), cx));
                    })
                    .into_any_element()
            }
            SettingType::Choice => {
                let options: Vec<(Value, SharedString)> = row
                    .setting
                    .definition
                    .get("options")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .map(|o| {
                        let value = o.get("value").cloned().unwrap_or(Value::Null);
                        let title = o
                            .get("title")
                            .and_then(Value::as_str)
                            .map(str::to_owned)
                            .unwrap_or_else(|| value.as_str().unwrap_or_default().to_owned());
                        (value, SharedString::from(title))
                    })
                    .collect();
                let current = options.iter().position(|(v, _)| *v == row.value);
                let titles = options.iter().map(|(_, t)| t.clone()).collect();
                let row = row.clone();
                ComboBox::new(part_id("setting", &key), titles, current)
                    .aria_label(row.setting.title.clone())
                    .on_select(move |index, _, cx| {
                        if let Some((value, _)) = options.get(index) {
                            let value = value.clone();
                            update(&this, cx, |v, cx| v.keep(&row, value, cx));
                        }
                    })
                    .into_any_element()
            }
            SettingType::Integer | SettingType::Number => {
                let text = match &row.value {
                    Value::Null => String::new(),
                    other => other.to_string(),
                };
                let state = self.text_state(&key, &text, false, None, window, cx);
                div()
                    .w(px(NUMBER_FIELD_WIDTH))
                    .child(
                        TextField::new(part_id("setting", &key), &state)
                            .aria_label(row.setting.title.clone())
                            .error(error),
                    )
                    .into_any_element()
            }
            SettingType::String
                if row.setting.definition.get("multiline") == Some(&Value::Bool(true)) =>
            {
                let text = row.value.as_str().unwrap_or_default().to_owned();
                let state = self.area_state(&key, &text, window, cx);
                let colours = ControlColours::active(cx);
                let editing = state.read(cx).focus_handle(cx).is_focused(window);
                let look = FieldLook {
                    editing,
                    error,
                    ..FieldLook::default()
                };
                field_frame(look, &colours)
                    .w_full()
                    .h_auto()
                    .min_h(px(CONTROL_HEIGHT))
                    .pl(px(4.0))
                    .py(px(5.0))
                    .child(
                        Textarea::new(&state)
                            .appearance(false)
                            .xsmall()
                            .w_full()
                            .text_size(px(BODY_TEXT))
                            .aria_label(row.setting.title.clone()),
                    )
                    .into_any_element()
            }
            SettingType::String => {
                let text = row.value.as_str().unwrap_or_default().to_owned();
                let state = self.text_state(&key, &text, false, None, window, cx);
                div()
                    .flex_1()
                    .child(
                        TextField::new(part_id("setting", &key), &state)
                            .aria_label(row.setting.title.clone())
                            .error(error),
                    )
                    .into_any_element()
            }
            SettingType::List => self.list_control(row, &key, window, cx),
            SettingType::Secret => self.secret_control(row, &key, window, cx),
        }
    }

    fn list_control(
        &mut self,
        row: &Row,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let items = row.list();
        let limit = row
            .setting
            .definition
            .get("maxItems")
            .and_then(Value::as_u64)
            .map_or(DEFAULT_LIST_LIMIT, |n| n as usize);
        let this = cx.entity().downgrade();
        let mut column = div().flex().flex_col().gap(px(6.0)).flex_1();
        for (index, item) in items.iter().enumerate() {
            let item_key = format!("{key}#{index}");
            let state = self.text_state(&item_key, item, false, None, window, cx);
            let label = tr_args(
                cx,
                "options-item",
                &[
                    ("arg1", row.setting.title.clone()),
                    ("arg2", (index + 1).to_string()),
                ],
            );
            let remove = tr_args(
                cx,
                "options-remove-item",
                &[("arg1", (index + 1).to_string())],
            );
            let without: Vec<String> = items
                .iter()
                .enumerate()
                .filter(|(i, _)| *i != index)
                .map(|(_, s)| s.clone())
                .collect();
            let row_for_remove = row.clone();
            let this = this.clone();
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div().flex_1().child(
                            TextField::new(part_id("settingListItem", &item_key), &state)
                                .aria_label(label),
                        ),
                    )
                    .child(
                        Button::new(part_id("settingListRemove", &item_key), "")
                            .icon("remove")
                            .tooltip(remove)
                            .on_click(move |_, _, cx| {
                                let without = without.clone();
                                update(&this, cx, |v, cx| {
                                    v.keep(&row_for_remove, json!(without), cx)
                                });
                            }),
                    ),
            );
        }
        let mut added = items.clone();
        added.push(String::new());
        let row_for_add = row.clone();
        column
            .child(
                div().flex().child(
                    Button::new(
                        part_id("settingListAdd", key),
                        tr(cx, "options-add-40552307"),
                    )
                    .icon("add")
                    .disabled(items.len() >= limit)
                    .on_click(move |_, _, cx| {
                        let added = added.clone();
                        update(&this, cx, |v, cx| v.keep(&row_for_add, json!(added), cx));
                    }),
                ),
            )
            .into_any_element()
    }

    fn secret_control(
        &mut self,
        row: &Row,
        key: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let kept = row.value.is_string();
        let shown = self.shown_secrets.contains(key);
        let text = row.value.as_str().unwrap_or_default().to_owned();
        let placeholder = tr(cx, "options-not-set");
        let state = self.text_state(key, &text, !shown, Some(placeholder), window, cx);
        let this = cx.entity().downgrade();
        let toggle_key = key.to_owned();
        let clear_key = key.to_owned();
        let row_for_clear = row.clone();
        let this_clear = this.clone();
        div()
            .flex()
            .items_center()
            .gap(px(8.0))
            .flex_1()
            .child(
                div().flex_1().child(
                    TextField::new(part_id("setting", key), &state)
                        .aria_label(row.setting.title.clone()),
                ),
            )
            .child(
                Button::new(
                    part_id("settingSecretShow", key),
                    tr(
                        cx,
                        if shown {
                            "options-hide"
                        } else {
                            "options-show"
                        },
                    ),
                )
                .icon(if shown { "hide" } else { "show" })
                .disabled(!kept)
                .on_click(move |_, _, cx| {
                    let key = toggle_key.clone();
                    update(&this, cx, |v, cx| {
                        if !v.shown_secrets.remove(&key) {
                            v.shown_secrets.insert(key);
                        }
                        cx.notify();
                    });
                }),
            )
            .child(
                Button::new(part_id("settingSecretClear", key), tr(cx, "options-clear"))
                    .icon("clear")
                    .disabled(!kept)
                    .on_click(move |_, _, cx| {
                        let key = clear_key.clone();
                        update(&this_clear, cx, |v, cx| {
                            v.shown_secrets.remove(&key);
                            v.keep(&row_for_clear, Value::Null, cx);
                        });
                    }),
            )
            .into_any_element()
    }

    fn elsewhere(&self, row: &Row, cx: &App) -> Option<Elsewhere> {
        self.project_root(cx)?;
        match self.tab(cx) {
            SettingsTab::Yours => row
                .set_in_project
                .then_some(Elsewhere::SetInProject { link: true }),
            SettingsTab::Project if row.set_here => Some(Elsewhere::SetInProject { link: false }),
            SettingsTab::Project => Some(Elsewhere::UsesYours),
        }
    }

    fn render_row(&mut self, row: &Row, window: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let theme = active_theme(cx);
        let text = colour_to_rgba(theme.roles.text());
        let muted = colour_to_rgba(theme.roles.muted());
        let danger = colour_to_rgba(theme.roles.danger());
        let raised = colour_to_rgba(theme.roles.raised());
        let key = row.key();
        let inline = row.setting.setting_type == SettingType::Boolean;
        let mut control = Some(self.control(row, window, cx));
        let this = cx.entity().downgrade();

        let mut header = div().flex().items_center().gap(px(6.0)).w_full();
        if inline {
            header = header.children(control.take());
        } else {
            header = header.child(
                div()
                    .text_color(text)
                    .max_w(px(LABEL_WIDTH * 3.0))
                    .child(row.setting.title.clone()),
            );
        }
        if row.changed {
            let label = if row.tab == SettingsTab::Project {
                tr(cx, "options-use-yours")
            } else {
                tr_args(
                    cx,
                    "options-reset-980860cb",
                    &[("arg1", row.setting.title.clone())],
                )
            };
            let row_for_reset = row.clone();
            let this = this.clone();
            header = header
                .child(div().text_color(muted).child(tr(cx, "options-changed")))
                .child(
                    ToolButton::new(part_id("settingReset", &key), "restore-default", label)
                        .on_click(move |_, _, cx| {
                            update(&this, cx, |v, cx| v.reset(&row_for_reset, cx));
                        }),
                );
        }

        let mut column = div()
            .id(SharedString::from(format!(
                "settingRow_plugin.{}.{}",
                row.plugin, row.setting.id
            )))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .px(px(8.0))
            .mx(px(-8.0))
            .py(px(4.0))
            .my(px(-4.0))
            .rounded(px(2.0))
            .hover(move |s| s.bg(raised))
            .child(header);
        let note = row.note();
        if !note.is_empty() {
            column = column.child(div().text_size(px(12.0)).text_color(muted).child(note));
        }
        if let Some(elsewhere) = self.elsewhere(row, cx) {
            let (label, target) = match elsewhere {
                Elsewhere::SetInProject { link } => (
                    tr(cx, "project-set-in-this-project"),
                    link.then_some(SettingsTab::Project),
                ),
                Elsewhere::UsesYours => (tr(cx, "project-uses-yours"), Some(SettingsTab::Yours)),
            };
            let mut note = div()
                .id(part_id("settingElsewhere", &key))
                .text_size(px(12.0))
                .text_color(muted)
                .child(label);
            if let Some(target) = target {
                let state = self.state.clone();
                note = note.underline().cursor_pointer().on_mouse_down(
                    MouseButton::Left,
                    move |_, _, cx| {
                        state.update(cx, |s, cx| {
                            s.tab = target;
                            cx.notify();
                        });
                    },
                );
            }
            column = column.child(note);
        }
        if let Some(control) = control {
            column = column.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .mt(px(4.0))
                    .w_full()
                    .child(control),
            );
        }
        if let Some(problem) = self.problems.get(&key) {
            column = column.child(div().text_color(danger).child(problem.clone()));
        }
        column.into_any_element()
    }

    fn render_section(
        &mut self,
        section: &Section,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let theme = active_theme(cx);
        let text = colour_to_rgba(theme.roles.text());
        let muted = colour_to_rgba(theme.roles.muted());
        let plugin = &section.plugin;
        let icon = (!plugin.manifest.icon.is_empty())
            .then(|| {
                IconBridge::try_global(cx).and_then(|b| {
                    b.icon_element(
                        &plugin.icon_role,
                        px(32.0),
                        theme.roles.text(),
                        theme.roles.accent(),
                        false,
                        window,
                    )
                    .map(IntoElement::into_any_element)
                })
            })
            .flatten();
        let details = [plugin.version.clone(), plugin.manifest.description.clone()]
            .into_iter()
            .filter(|t| !t.is_empty())
            .collect::<Vec<_>>()
            .join(" · ");
        let plugin_id = plugin.id.clone();
        let mut header = div().flex().items_center().gap(px(10.0)).w_full();
        if let Some(icon) = icon {
            header = header.child(div().size(px(32.0)).child(icon));
        }
        header = header
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.0))
                    .flex_1()
                    .min_w_0()
                    .child(
                        div()
                            .font_weight(gpui::FontWeight::BOLD)
                            .text_color(text)
                            .child(plugin.name.clone()),
                    )
                    .child(div().text_color(muted).truncate().child(details)),
            )
            .child(
                Button::new(
                    part_id("pluginSettingsManage", &plugin_id),
                    tr(cx, "options-manage-plugin"),
                )
                .icon("plugins")
                .on_click(move |_, window, cx| open_plugins(Some(&plugin_id), window, cx)),
            );
        let mut column = div()
            .id(SharedString::from(format!("pluginSettings_{}", plugin.id)))
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w_full()
            .child(header);
        if !plugin.enabled {
            column = column.child(div().text_color(muted).child(tr_args(
                cx,
                "options-is-turned-off-its-settings",
                &[("arg1", plugin.name.clone())],
            )));
        }
        for (name, rows) in &section.groups {
            let mut group = div().flex().flex_col().gap(px(12.0)).w_full();
            if !name.is_empty() {
                group = group.child(
                    div()
                        .font_weight(gpui::FontWeight::BOLD)
                        .text_color(text)
                        .child(name.clone()),
                );
            }
            for row in rows {
                group = group.child(self.render_row(row, window, cx));
            }
            column = column.child(group);
        }
        column.into_any_element()
    }
}

fn update(
    this: &WeakEntity<PluginsSettingsPageView>,
    cx: &mut App,
    f: impl FnOnce(&mut PluginsSettingsPageView, &mut Context<PluginsSettingsPageView>),
) {
    let _ = this.update(cx, f);
}

fn open_plugins(plugin: Option<&str>, window: &mut Window, cx: &mut App) {
    let args = plugin.map_or(Value::Null, |id| json!({ "plugin": id }));
    let _ = CommandRegistry::dispatch_global(COMMAND_PLUGINS, &args, Some(window), cx);
}

impl Render for PluginsSettingsPageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = active_theme(cx);
        let text = colour_to_rgba(theme.roles.text());
        let muted = colour_to_rgba(theme.roles.muted());
        let tab = self.tab(cx);
        let query = self.state.read(cx).search_query.trim().to_owned();
        let searching = !query.is_empty();
        let sections = self.sections(tab, &query, cx);

        let page = div()
            .id("settingsPagePlugins")
            .flex()
            .flex_col()
            .gap(px(12.0))
            .w_full()
            .text_color(text);
        let mut body = div().flex().flex_col().gap(px(24.0)).w_full();
        if tab == SettingsTab::Yours && sections.is_empty() && !searching {
            body = body.child(
                div()
                    .id("settingsNoPluginSettings")
                    .flex()
                    .items_center()
                    .gap(px(8.0))
                    .child(
                        div()
                            .text_color(muted)
                            .child(tr(cx, "options-no-plugin-has-settings")),
                    )
                    .child(
                        Button::new(
                            "settingsNoPluginSettingsOpen",
                            tr(cx, "options-plugins-01e3be80"),
                        )
                        .icon("plugins")
                        .on_click(|_, window, cx| open_plugins(None, window, cx)),
                    ),
            );
        }
        for section in &sections {
            body = body.child(self.render_section(section, window, cx));
        }
        page.child(body)
    }
}

/// Keeps one of `plugin`'s own settings, as qt-final's `PluginManager::setSetting`: a secret goes to
/// the system keychain, anything else is checked against the manifest and kept in `plugins.json`.
/// Returns why it couldn't.
pub fn set_plugin_setting(
    plugin: &str,
    setting: &str,
    value: Value,
    cx: &mut App,
) -> Result<(), String> {
    let Some(rt) = cx.try_global::<PluginRuntimeGlobal>().cloned() else {
        return Ok(());
    };
    let secret_of = rt.with_state(|st| {
        let plugin = st.plugins.get(plugin)?;
        let declared = plugin.manifest.settings.iter().find(|s| s.id == setting)?;
        let owner = SecretOwner::new(&plugin.id, plugin.is_dev);
        declared.secret().then_some(owner)
    });
    if let Some(owner) = secret_of {
        let Some(secrets) = plugin_secrets(cx) else {
            return Ok(());
        };
        return secrets
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .set(&owner, setting, &value);
    }
    let user_dir = rt.with_state(|st| st.user_dir.clone());
    if let Some(installer) = PluginManagerController::new(user_dir, PLUGIN_API_VERSION).installer()
    {
        installer.set_setting(plugin, setting, value.clone())?;
    }
    rt.with_state_mut(|st, _| st.set_plugin_setting(plugin, setting.to_owned(), value));
    Ok(())
}

/// Registers the Settings › Plugins page (`order: 1150`, directly after Automation and before Shortcuts).
pub struct PluginsSettingsPageRegistration;

impl SettingsPageRegistration for PluginsSettingsPageRegistration {
    fn meta(&self) -> SettingsPageMeta {
        SettingsPageMeta {
            id: SettingsPageId::new(PLUGINS_SETTINGS_PAGE_ID),
            title_ftl: Cow::Borrowed("plugins-plugins"),
            icon: Some(Cow::Borrowed("plugins")),
            order: PLUGINS_SETTINGS_PAGE_ORDER,
            supports_project_tab: true,
            sections: vec![SettingsSectionMeta {
                id: Cow::Borrowed("plugins.installed"),
                title_ftl: Cow::Borrowed("plugins-installed-plugins"),
                literal_title: None,
                keywords_ftl: None,
                project: true,
                setting_ids: Vec::new(),
            }],
        }
    }

    fn build(
        &self,
        state: Entity<SettingsPageState>,
        _window: &mut Window,
        cx: &mut App,
    ) -> AnyView {
        cx.new(|cx| PluginsSettingsPageView::new(state, cx)).into()
    }

    fn live_sections(&self, cx: &App) -> Option<Vec<SettingsSectionMeta>> {
        let rt = cx.try_global::<PluginRuntimeGlobal>()?;
        let mut plugins: Vec<_> = rt.with_state(|st| {
            st.plugins
                .values()
                .filter(|plugin| !plugin.manifest.settings.is_empty())
                .map(|plugin| (plugin.name.clone(), plugin.manifest.clone()))
                .collect()
        });
        plugins.sort_by_key(|(name, _)| name.to_lowercase());
        let section = |(name, manifest): (String, Manifest)| SettingsSectionMeta {
            id: format!("plugins.{}", manifest.id).into(),
            title_ftl: "plugins-plugins".into(),
            literal_title: Some(name.into()),
            keywords_ftl: None,
            project: manifest.settings.iter().any(projectable),
            setting_ids: manifest
                .settings
                .iter()
                .map(|setting| setting_id(&manifest.id, setting).into())
                .collect(),
        };
        Some(plugins.into_iter().map(section).collect())
    }

    fn plugin_rows(&self, cx: &App) -> Vec<PluginCatalogueRow> {
        catalogue_rows(cx)
    }

    fn has_project_content(&self, cx: &App) -> bool {
        cx.try_global::<PluginRuntimeGlobal>().is_some_and(|rt| {
            rt.with_state(|st| {
                st.plugins
                    .values()
                    .any(|plugin| plugin.manifest.settings.iter().any(projectable))
            })
        })
    }
}

#[cfg(test)]
mod tests {
    use gpui::TestAppContext;
    use hikari_plugin_protocol::registry::InstalledPlugin;
    use hikari_shell::SettingsPageRegistry;

    use super::*;
    use crate::runtime::PluginRuntimeState;

    fn install_plugin(cx: &mut TestAppContext) -> PluginRuntimeGlobal {
        cx.update(|cx| {
            gpui_component::init(cx);
            hikari_shell::install_shell_globals(cx);
            let manifest = Manifest {
                id: "p".to_owned(),
                settings: vec![Setting {
                    id: "terms".to_owned(),
                    title: "Terms".to_owned(),
                    definition: json!({}),
                    setting_type: SettingType::List,
                }],
                ..Manifest::default()
            };
            let installed = InstalledPlugin::default();
            let mut plugin = PluginRuntimeState::snapshot_from_installed(
                "p",
                &installed,
                manifest,
                "/data".into(),
            );
            plugin
                .settings
                .insert("terms".to_owned(), json!(["first", ""]));
            let runtime = PluginRuntimeGlobal::new(None);
            runtime.with_state_mut(|st, bridge| {
                st.register_plugin(bridge, plugin, "/p".into(), None);
            });
            cx.set_global(runtime.clone());
            runtime
        })
    }

    #[gpui::test]
    fn the_settings_search_finds_a_plugins_settings_by_its_filter(cx: &mut TestAppContext) {
        install_plugin(cx);
        cx.update(|cx| {
            let mut registry = SettingsPageRegistry::new();
            registry.register(PluginsSettingsPageRegistration);
            let rows = registry.plugin_rows(cx);
            assert_eq!(rows.len(), 1);
            assert_eq!(rows[0].plugin, "p");
            let page = BTreeSet::from(["plugin.p.terms".to_owned()]);
            let found = |query: &str| settings_found(SettingsTab::Yours, query, cx);
            assert_eq!(found("@plugin:p"), page);
            assert_eq!(found("@plugin:p TERMS"), page);
            assert_eq!(found("@plugin:p other"), BTreeSet::new());
            assert_eq!(found("@plugin:other"), BTreeSet::new());
        });
    }

    #[gpui::test]
    fn text_typed_into_a_setting_is_kept_when_the_window_closes(cx: &mut TestAppContext) {
        let runtime = install_plugin(cx);
        for (typed, tab_at_close) in [
            ("second", SettingsTab::Yours),
            ("third", SettingsTab::Project),
        ] {
            let window = cx.add_window(|_, cx| {
                let state = cx.new(|_| SettingsPageState::default());
                PluginsSettingsPageView::new(state, cx)
            });
            cx.run_until_parked();

            window
                .update(cx, |page, window, cx| {
                    let field = page.texts["y:p/terms#1"].clone();
                    field.update(cx, |field, cx| {
                        field.focus(window, cx);
                        field.set_value(typed, window, cx);
                    });
                    page.state.update(cx, |state, _| state.tab = tab_at_close);
                    window.remove_window();
                })
                .expect("open window");
            cx.run_until_parked();

            let kept = runtime.with_state(|st| st.plugins["p"].settings["terms"].clone());
            assert_eq!(kept, json!(["first", typed]), "{tab_at_close:?}");
        }
    }
}
