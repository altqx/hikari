use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};

use gpui::{App, Global};
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::manifest::{Manifest, setting_refusal};
use hikari_plugin_protocol::project_plugins::{ProjectPlugins, projectable};
use hikari_plugins_ui::{PluginRuntimeGlobal, ProjectPluginSettings};
use hikari_settings::WindowId;
use hikari_shell::{I18nHandle, ProjectsHandle, load_project_tier};
use hikari_workspace::project_file::ProjectFile;
use serde_json::{Map, Value};

#[derive(Default)]
pub(super) struct ProjectPluginSettingsRevision(AtomicU64);

impl Global for ProjectPluginSettingsRevision {}

impl ProjectPluginSettingsRevision {
    pub(super) fn current(cx: &App) -> u64 {
        cx.try_global::<Self>()
            .map_or(0, |r| r.0.load(Ordering::SeqCst))
    }

    pub(super) fn bump(cx: &mut App) {
        if let Some(rev) = cx.try_global::<Self>() {
            rev.0.fetch_add(1, Ordering::SeqCst);
        } else {
            cx.set_global(Self(AtomicU64::new(1)));
        }
    }
}

pub(super) struct AppProjectPluginSettings;

impl ProjectPluginSettings for AppProjectPluginSettings {
    fn values(&self, project_root: &Path, plugin: &str, cx: &App) -> Option<Map<String, Value>> {
        trusted_window(project_root, cx)?;
        let Some(manifest) = manifest(plugin, cx) else {
            return Some(Map::new());
        };
        let table = ProjectFile::open(project_root).plugins();
        let Some(json) = table.settings_json.get(plugin) else {
            return Some(Map::new());
        };
        let Ok(Value::Object(entries)) = serde_json::from_str::<Value>(json) else {
            return Some(Map::new());
        };
        let mut out = Map::new();
        for setting in &manifest.settings {
            if projectable(setting)
                && let Some(value) = entries.get(&setting.id)
            {
                out.insert(setting.id.clone(), value.clone());
            }
        }
        Some(out)
    }

    fn set(
        &self,
        project_root: &Path,
        plugin: &str,
        setting: &str,
        json_value: &str,
        cx: &mut App,
    ) -> String {
        let value = serde_json::from_str::<Value>(json_value).ok();
        let window = trusted_window(project_root, cx);
        let manifest = manifest(plugin, cx);
        let (Some(value), Some(window), Some(manifest)) = (value, window, manifest) else {
            return tr(cx, "options-this-window-has-no-trusted");
        };
        let declared = manifest.settings.iter().find(|s| s.id == setting);
        let Some(declared) = declared.filter(|s| projectable(s)) else {
            let label = declared.map_or(setting, |s| s.title.as_str());
            return tr_args(
                cx,
                "options-a-project-can-t-set-0a50e93a",
                &[("arg1", label.to_owned())],
            );
        };
        if !value.is_null()
            && let Some(refused) = setting_refusal(declared, &value)
        {
            return refused;
        }
        let node = (!value.is_null()).then(|| toml_of(&value));
        let mut file = ProjectFile::open(project_root);
        if !file.set_plugin_setting(&manifest.id, &declared.id, node.as_ref()) {
            return tr(cx, "options-project-toml-can-t-be");
        }
        load_project_tier(window, cx);
        ProjectPluginSettingsRevision::bump(cx);
        cx.refresh_windows();
        String::new()
    }
}

pub(super) fn load_project_plugins(root: &Path) -> ProjectPlugins {
    let table = ProjectFile::open(root).plugins();
    let settings = table
        .settings_json
        .into_iter()
        .filter_map(|(id, json)| serde_json::from_str::<Value>(&json).ok().map(|v| (id, v)))
        .collect();
    ProjectPlugins {
        enabled: table.enabled,
        disabled: table.disabled,
        settings,
    }
}

fn trusted_window(project_root: &Path, cx: &App) -> Option<WindowId> {
    let projects = cx.try_global::<ProjectsHandle>()?.0.read(cx);
    let window = projects.window_of(project_root)?;
    projects.project(window)?.trusted.then_some(window)
}

fn manifest(plugin: &str, cx: &App) -> Option<Manifest> {
    cx.try_global::<PluginRuntimeGlobal>()?
        .with_state(|st| st.plugins.get(plugin).map(|p| p.manifest.clone()))
}

fn toml_of(value: &Value) -> toml::Value {
    match value {
        Value::Bool(b) => toml::Value::Boolean(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                toml::Value::Integer(i)
            } else {
                toml::Value::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => toml::Value::String(s.clone()),
        Value::Array(items) => toml::Value::Array(
            items
                .iter()
                .map(|item| toml::Value::String(item.as_str().unwrap_or_default().to_owned()))
                .collect(),
        ),
        Value::Null | Value::Object(_) => toml::Value::Array(Vec::new()),
    }
}

fn tr(cx: &App, key: &str) -> String {
    tr_args(cx, key, &[])
}

fn tr_args(cx: &App, key: &str, args: &[(&str, String)]) -> String {
    let Some(handle) = cx.try_global::<I18nHandle>() else {
        return key.to_owned();
    };
    let mut fluent = FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    handle.0.read(cx).runtime().format(key, &fluent)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;
    use std::path::PathBuf;

    struct TempDir(PathBuf);

    impl TempDir {
        fn new(name: &str) -> Self {
            let dir = std::env::temp_dir().join(format!(
                "hikari-{name}-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map_or(0, |d| d.as_nanos())
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).expect("create temp dir");
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn json_settings_round_trip_through_project_toml() {
        let dir = TempDir::new("project-plugin-settings");
        let plugin = "acme.demo";
        let cases: &[(&str, Value)] = &[
            ("flag", json!(true)),
            ("count", json!(-42)),
            ("ratio", json!(2.5)),
            ("label", json!("hello \"world\"")),
            ("items", json!(["one", "two"])),
            ("empty", json!([])),
        ];

        let mut file = ProjectFile::open(&dir.0);
        for (key, value) in cases {
            let node = toml_of(value);
            assert!(file.set_plugin_setting(plugin, key, Some(&node)));
        }

        let loaded = load_project_plugins(&dir.0);
        let obj = loaded
            .settings
            .get(plugin)
            .and_then(Value::as_object)
            .expect("plugin table parsed from project.toml");
        for (key, expected) in cases {
            assert_eq!(obj.get(*key), Some(expected), "setting {key}");
        }

        assert!(file.set_plugin_setting(plugin, "count", None));
        let after_remove = load_project_plugins(&dir.0);
        let obj = after_remove
            .settings
            .get(plugin)
            .and_then(Value::as_object)
            .expect("plugin table remains after removing one key");
        assert!(!obj.contains_key("count"));
        assert_eq!(obj.get("flag"), Some(&json!(true)));
        assert_eq!(obj.get("items"), Some(&json!(["one", "two"])));
    }
}
