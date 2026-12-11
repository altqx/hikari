use crate::manifest::{Manifest, Setting};
use crate::registry::{InstalledPlugin, Registry};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, HashSet};

#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProjectPlugins {
    pub enabled: Vec<String>,
    pub disabled: Vec<String>,
    pub settings: BTreeMap<String, Value>,
}

pub fn plugin_on(id: &str, installed: &InstalledPlugin, project: Option<&ProjectPlugins>) -> bool {
    if installed.revoked.is_some() {
        return false;
    }
    if let Some(proj) = project {
        if proj.disabled.iter().any(|x| x == id) {
            return false;
        }
        if proj.enabled.iter().any(|x| x == id) {
            return true;
        }
    }
    installed.enabled
}

pub fn plugin_runs_anywhere(
    id: &str,
    installed: &InstalledPlugin,
    windows: &[Option<&ProjectPlugins>],
) -> bool {
    if windows.is_empty() {
        return plugin_on(id, installed, None);
    }
    windows.iter().any(|proj| plugin_on(id, installed, *proj))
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

pub fn missing_plugins(project: &ProjectPlugins, registry: &Registry) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for id in &project.enabled {
        if !registry.contains_key(id) && seen.insert(id.as_str()) {
            out.push(id.clone());
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::SettingType;
    use crate::registry::Revoked;
    use serde_json::json;

    fn installed(enabled: bool) -> InstalledPlugin {
        InstalledPlugin {
            enabled,
            ..Default::default()
        }
    }

    // parity: ProjectPlugins.TheProjectOverridesTheUsersSwitchPerId
    #[test]
    fn the_project_overrides_the_users_switch_per_id() {
        let project = ProjectPlugins {
            enabled: vec!["on".into()],
            disabled: vec!["off".into()],
            settings: BTreeMap::new(),
        };
        assert!(plugin_on("on", &installed(false), Some(&project)));
        assert!(!plugin_on("off", &installed(true), Some(&project)));
        assert!(plugin_on("other", &installed(true), Some(&project)));
        assert!(!plugin_on("other", &installed(false), Some(&project)));
        assert!(!plugin_on("on", &installed(false), None));
    }

    // parity: ProjectPlugins.ARevokedPluginStaysOffWhateverTheProjectSays
    #[test]
    fn a_revoked_plugin_stays_off_whatever_the_project_says() {
        let mut revoked = installed(false);
        revoked.revoked = Some(Revoked {
            reason: "bad".into(),
            last_good: String::new(),
        });
        let project = ProjectPlugins {
            enabled: vec!["x".into()],
            ..Default::default()
        };
        assert!(!plugin_on("x", &revoked, Some(&project)));
    }

    // parity: ProjectPlugins.APluginRunsWhenAnyWindowHasItOn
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
        assert!(plugin_runs_anywhere(
            "x",
            &installed(false),
            &[Some(&off), Some(&on)]
        ));
        assert!(!plugin_runs_anywhere("x", &installed(true), &[Some(&off)]));
        assert!(plugin_runs_anywhere(
            "x",
            &installed(true),
            &[Some(&off), None]
        ));
        assert!(plugin_runs_anywhere("x", &installed(true), &[]));
        assert!(!plugin_runs_anywhere("x", &installed(false), &[]));
    }

    // parity: ProjectPlugins.ProjectSettingsOverrideTheProjectableKeysOnly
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

    // parity: ProjectPlugins.EnabledIdsThatArentInstalledAreMissing
    #[test]
    fn enabled_ids_that_arent_installed_are_missing() {
        let mut registry = Registry::new();
        registry.insert("have".into(), installed(true));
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
            missing_plugins(&project, &registry),
            vec!["gone".to_owned(), "also-gone".to_owned()]
        );
    }
}
