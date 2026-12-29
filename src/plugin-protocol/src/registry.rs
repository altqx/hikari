use crate::install_link::is_plugin_id;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::Path;

pub const REGISTRY_FORMAT: i64 = 1;
pub const DEV_PREFIX: &str = ".dev/";

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Source {
    #[default]
    File,
    Marketplace,
    Dev,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Revoked {
    pub reason: String,
    pub last_good: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FolderGrantRecord {
    pub path: String,
    pub writable: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct InstalledPlugin {
    pub version: String,
    pub enabled: bool,
    pub key: Option<String>,
    pub grants: BTreeMap<String, FolderGrantRecord>,
    pub settings: Map<String, Value>,
    pub source: Source,
    pub auto_update: bool,
    pub trust_tool_marks: bool,
    pub skip: String,
    pub previous: String,
    pub previous_key: Option<String>,
    pub held: String,
    pub path: String,
    pub accepted: String,
    pub installed: i64,
    pub revoked: Option<Revoked>,
}

impl Default for InstalledPlugin {
    fn default() -> Self {
        Self {
            version: String::new(),
            enabled: false,
            key: None,
            grants: BTreeMap::new(),
            settings: Map::new(),
            source: Source::File,
            auto_update: true,
            trust_tool_marks: false,
            skip: String::new(),
            previous: String::new(),
            previous_key: None,
            held: String::new(),
            path: String::new(),
            accepted: String::new(),
            installed: 0,
            revoked: None,
        }
    }
}

pub type Registry = BTreeMap<String, InstalledPlugin>;

pub fn dev_key(id: &str) -> String {
    format!("{DEV_PREFIX}{id}")
}

fn read_plugin(val: &Value) -> Option<InstalledPlugin> {
    let obj = val.as_object()?;
    let version = obj.get("version")?.as_str()?.to_owned();
    let enabled = obj.get("enabled")?.as_bool()?;
    let mut plugin = InstalledPlugin {
        version,
        enabled,
        ..Default::default()
    };
    if let Some(k) = obj.get("key") {
        plugin.key = Some(k.as_str()?.to_owned());
    }
    if let Some(k) = obj.get("previousKey") {
        plugin.previous_key = Some(k.as_str()?.to_owned());
    }
    if let Some(grants) = obj.get("grants") {
        for (gid, gval) in grants.as_object()? {
            let gobj = gval.as_object()?;
            let path = gobj.get("path")?.as_str()?.to_owned();
            let writable = gobj.get("writable")?.as_bool()?;
            plugin
                .grants
                .insert(gid.clone(), FolderGrantRecord { path, writable });
        }
    }
    if let Some(settings) = obj.get("settings") {
        plugin.settings = settings.as_object()?.clone();
    }
    if let Some(source) = obj.get("source") {
        plugin.source = match source.as_str()? {
            "file" => Source::File,
            "marketplace" => Source::Marketplace,
            "dev" => Source::Dev,
            _ => return None,
        };
    }
    if let Some(auto) = obj.get("autoUpdate") {
        plugin.auto_update = auto.as_bool()?;
    }
    if let Some(trust) = obj.get("trustToolMarks") {
        plugin.trust_tool_marks = trust.as_bool()?;
    }
    for (name, target) in [
        ("skip", &mut plugin.skip),
        ("previous", &mut plugin.previous),
        ("held", &mut plugin.held),
        ("path", &mut plugin.path),
        ("accepted", &mut plugin.accepted),
    ] {
        if let Some(v) = obj.get(name) {
            *target = v.as_str()?.to_owned();
        }
    }
    if let Some(installed) = obj.get("installed") {
        let n = installed.as_i64()?;
        if n < 1 {
            return None;
        }
        plugin.installed = n;
    }
    if let Some(revoked) = obj.get("revoked") {
        let robj = revoked.as_object()?;
        plugin.revoked = Some(Revoked {
            reason: robj.get("reason")?.as_str()?.to_owned(),
            last_good: robj.get("lastGood")?.as_str()?.to_owned(),
        });
    }
    Some(plugin)
}

fn good_entry(key: &str, plugin: &InstalledPlugin) -> bool {
    if let Some(id) = key.strip_prefix(DEV_PREFIX) {
        is_plugin_id(id) && plugin.source == Source::Dev && !plugin.path.is_empty()
    } else {
        is_plugin_id(key) && plugin.source != Source::Dev
    }
}

pub fn load_registry(file: &Path) -> Result<Registry, String> {
    if !file.exists() {
        return Ok(Registry::new());
    }
    let text = std::fs::read_to_string(file).map_err(|_| {
        format!(
            "cannot read {}",
            file.file_name().unwrap_or_default().to_string_lossy()
        )
    })?;
    let json: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    let format = json.get("format").and_then(Value::as_i64);
    let plugins = json.get("plugins").and_then(Value::as_object);
    let (Some(REGISTRY_FORMAT), Some(plugins)) = (format, plugins) else {
        return Err(format!("not a format {REGISTRY_FORMAT} plugins file"));
    };
    let mut registry = Registry::new();
    for (key, val) in plugins {
        let Some(plugin) = read_plugin(val).filter(|p| good_entry(key, p)) else {
            return Err(format!("malformed entry \"{key}\""));
        };
        registry.insert(key.clone(), plugin);
    }
    Ok(registry)
}

pub fn save_registry(file: &Path, registry: &Registry) -> Result<(), String> {
    let mut plugins = Map::new();
    for (id, plugin) in registry {
        let mut entry = Map::new();
        entry.insert("version".into(), json!(plugin.version));
        entry.insert("enabled".into(), json!(plugin.enabled));
        if let Some(key) = &plugin.key {
            entry.insert("key".into(), json!(key));
        }
        if let Some(key) = &plugin.previous_key {
            entry.insert("previousKey".into(), json!(key));
        }
        if !plugin.grants.is_empty() {
            let mut grants = Map::new();
            for (gid, g) in &plugin.grants {
                grants.insert(
                    gid.clone(),
                    json!({ "path": g.path, "writable": g.writable }),
                );
            }
            entry.insert("grants".into(), Value::Object(grants));
        }
        if !plugin.settings.is_empty() {
            entry.insert("settings".into(), Value::Object(plugin.settings.clone()));
        }
        match plugin.source {
            Source::File => {}
            Source::Marketplace => {
                entry.insert("source".into(), json!("marketplace"));
            }
            Source::Dev => {
                entry.insert("source".into(), json!("dev"));
            }
        }
        if !plugin.auto_update {
            entry.insert("autoUpdate".into(), json!(false));
        }
        if plugin.trust_tool_marks {
            entry.insert("trustToolMarks".into(), json!(true));
        }
        for (name, field) in [
            ("skip", &plugin.skip),
            ("previous", &plugin.previous),
            ("held", &plugin.held),
            ("path", &plugin.path),
            ("accepted", &plugin.accepted),
        ] {
            if !field.is_empty() {
                entry.insert(name.into(), json!(field));
            }
        }
        if plugin.installed > 0 {
            entry.insert("installed".into(), json!(plugin.installed));
        }
        if let Some(revoked) = &plugin.revoked {
            entry.insert(
                "revoked".into(),
                json!({ "reason": revoked.reason, "lastGood": revoked.last_good }),
            );
        }
        plugins.insert(id.clone(), Value::Object(entry));
    }
    let root = json!({ "format": REGISTRY_FORMAT, "plugins": plugins });
    let mut text = serde_json::to_string_pretty(&root).map_err(|e| e.to_string())?;
    text.push('\n');

    let mut partial = file.as_os_str().to_os_string();
    partial.push(".partial");
    let partial_path = std::path::PathBuf::from(partial);
    std::fs::write(&partial_path, text).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&partial_path, file) {
        let _ = std::fs::remove_file(&partial_path);
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_dev_entry_lives_only_under_its_own_key() {
        let file =
            std::env::temp_dir().join(format!("hikari-registry-test-{}.json", std::process::id()));
        let load = |plugins: &str| {
            std::fs::write(&file, format!(r#"{{"format": 1, "plugins": {plugins}}}"#)).unwrap();
            load_registry(&file)
        };
        let good = load(
            r#"{".dev/a.b": {"version": "1", "enabled": true, "source": "dev", "path": "/w/a", "accepted": "{}"}}"#,
        )
        .unwrap();
        assert_eq!(good[&dev_key("a.b")].path, "/w/a");
        save_registry(&file, &good).unwrap();
        assert_eq!(
            load_registry(&file).unwrap()[&dev_key("a.b")].accepted,
            "{}"
        );
        assert!(
            load(r#"{"a.b": {"version": "1", "enabled": true, "source": "dev", "path": "/w/a"}}"#)
                .is_err()
        );
        assert!(load(r#"{".dev/a.b": {"version": "1", "enabled": true}}"#).is_err());
        assert!(
            load(r#"{".dev/a.b": {"version": "1", "enabled": true, "source": "dev"}}"#).is_err()
        );
        let _ = std::fs::remove_file(&file);
    }
}
