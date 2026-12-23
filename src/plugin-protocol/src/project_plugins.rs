use crate::manifest::{Manifest, Setting};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectPlugins {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
    pub settings: BTreeMap<String, Value>,
}

/// Whether a plugin is on in a window. `switched_on` is the user's own switch.
pub fn plugin_on(id: &str, switched_on: bool, project: Option<&ProjectPlugins>) -> bool {
    let named = |ids: &[String]| ids.iter().any(|named| named == id);
    match project {
        Some(project) if named(&project.disabled) => false,
        Some(project) if named(&project.enabled) => true,
        _ => switched_on,
    }
}

/// Whether a plugin is on in one of the `windows`, or by the user's own switch while none is open.
pub fn plugin_runs_anywhere<'a>(
    id: &str,
    switched_on: bool,
    windows: impl IntoIterator<Item = Option<&'a ProjectPlugins>>,
) -> bool {
    let mut windows = windows.into_iter().peekable();
    if windows.peek().is_none() {
        return switched_on;
    }
    windows.any(|project| plugin_on(id, switched_on, project))
}

pub fn projectable(setting: &Setting) -> bool {
    if setting.secret() {
        return false;
    }
    setting
        .definition
        .get("projectable")
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

pub fn project_settings(
    manifest: &Manifest,
    stored: &Value,
    project: Option<&ProjectPlugins>,
) -> Value {
    let Some(overrides) = project
        .and_then(|p| p.settings.get(&manifest.id))
        .and_then(Value::as_object)
    else {
        return stored.clone();
    };
    let mut out = stored.as_object().cloned().unwrap_or_else(Map::new);
    for setting in &manifest.settings {
        if projectable(setting)
            && let Some(val) = overrides.get(&setting.id)
        {
            out.insert(setting.id.clone(), val.clone());
        }
    }
    Value::Object(out)
}

/// The plugins the Project turns on that aren't installed, each once.
pub fn missing_plugins(
    project: &ProjectPlugins,
    is_installed: impl Fn(&str) -> bool,
) -> Vec<String> {
    let mut seen = HashSet::new();
    let missing = project.enabled.iter();
    missing
        .filter(|id| !is_installed(id) && seen.insert(id.as_str()))
        .cloned()
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::SettingType;
    use serde_json::json;

    #[test]
    fn the_project_overrides_the_users_switch_per_id() {
        let project = ProjectPlugins {
            enabled: vec!["on".into()],
            disabled: vec!["off".into()],
            settings: BTreeMap::new(),
        };
        assert!(plugin_on("on", false, Some(&project)));
        assert!(!plugin_on("off", true, Some(&project)));
        assert!(plugin_on("other", true, Some(&project)));
        assert!(!plugin_on("other", false, Some(&project)));
        assert!(!plugin_on("on", false, None));
    }

    #[test]
    fn a_plugin_runs_when_any_window_has_it_on() {
        let on = ProjectPlugins {
            enabled: vec!["x".into()],
            ..Default::default()
        };
        let off = ProjectPlugins {
            disabled: vec!["x".into()],
            ..Default::default()
        };
        assert!(plugin_runs_anywhere("x", false, [Some(&off), Some(&on)]));
        assert!(!plugin_runs_anywhere("x", true, [Some(&off)]));
        assert!(plugin_runs_anywhere("x", true, [Some(&off), None]));
        assert!(plugin_runs_anywhere("x", true, []));
        assert!(!plugin_runs_anywhere("x", false, []));
    }

    #[test]
    fn project_settings_override_the_projectable_keys_only() {
        let mut x = Manifest {
            id: "x".into(),
            ..Default::default()
        };
        x.settings = vec![
            Setting {
                id: "size".into(),
                title: "Size".into(),
                definition: json!({"type": "integer"}),
                setting_type: SettingType::Integer,
            },
            Setting {
                id: "name".into(),
                title: "Name".into(),
                definition: json!({"type": "string"}),
                setting_type: SettingType::String,
            },
            Setting {
                id: "host".into(),
                title: "Host".into(),
                definition: json!({"type": "string", "projectable": false}),
                setting_type: SettingType::String,
            },
            Setting {
                id: "token".into(),
                title: "Token".into(),
                definition: json!({"type": "secret"}),
                setting_type: SettingType::Secret,
            },
        ];
        let stored = json!({"size": 12, "name": "mine", "host": "a.example"});
        let mut project = ProjectPlugins::default();
        project.settings.insert(
            "x".into(),
            json!({"size": 20, "extra": true, "host": "b.example", "token": "from the project"}),
        );
        let merged = project_settings(&x, &stored, Some(&project));
        assert_eq!(
            merged,
            json!({"size": 20, "name": "mine", "host": "a.example"})
        );
        assert!(projectable(&x.settings[0]));
        assert!(!projectable(&x.settings[2]));
        assert!(!projectable(&x.settings[3]));

        let mut y = x.clone();
        y.id = "y".into();
        assert_eq!(project_settings(&y, &stored, Some(&project)), stored);
        assert_eq!(project_settings(&x, &stored, None), stored);
    }

    #[test]
    fn enabled_ids_that_arent_installed_are_missing() {
        let project = ProjectPlugins {
            enabled: vec![
                "have".into(),
                "gone".into(),
                "also-gone".into(),
                "gone".into(),
            ],
            disabled: vec!["off-missing".into()],
            settings: BTreeMap::new(),
        };
        assert_eq!(
            missing_plugins(&project, |id| id == "have"),
            vec!["gone".to_owned(), "also-gone".to_owned()]
        );
    }
}
