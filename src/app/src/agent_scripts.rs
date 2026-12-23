use std::fs;
use std::path::{Path, PathBuf};

use hikari_automation::dependency_control_needs;
use serde_json::{Value, json};

pub(crate) fn scripts_folder(user_folder: &Path) -> PathBuf {
    user_folder.join("ai").join("scripts")
}

/// DependencyControl packs a version as major, minor and patch bytes.
fn recorded_version(version: &Value) -> String {
    let Some(packed) = version.as_f64() else {
        return version.as_str().unwrap_or_default().to_owned();
    };
    let packed = packed as i64;
    let part = |shift: i64| (packed >> shift) & 0xff;
    format!("{}.{}.{}", part(16), part(8), part(0))
}

/// The modules `script` asks DependencyControl for, with the installed version of those found.
pub(crate) fn script_needs(script: &str, user_folder: &Path, includes: &[PathBuf]) -> Value {
    let wanted = dependency_control_needs(script);
    if wanted.is_empty() {
        return json!([]);
    }
    let config = user_folder.join("config").join("l0.DependencyControl.json");
    let recorded: Value = fs::read(config)
        .ok()
        .and_then(|bytes| serde_json::from_slice(&bytes).ok())
        .unwrap_or_default();
    let needs = wanted.into_iter().map(|need| {
        let stem = need.module.replace('.', "/");
        let files = [".lua", ".moon", "/init.lua"].map(|end| format!("{stem}{end}"));
        let found = includes
            .iter()
            .any(|folder| files.iter().any(|file| folder.join(file).exists()));
        let mut entry = json!({ "module": need.module });
        if !need.version.is_empty() {
            entry["version"] = need.version.into();
        }
        if found {
            let version = &recorded["modules"][&need.module]["version"];
            entry["installed"] = recorded_version(version).into();
        }
        entry
    });
    needs.collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_script_names_its_modules_and_the_versions_installed() {
        let user = std::env::temp_dir().join(format!("hikari-needs-{}", std::process::id()));
        let include = user.join("automation").join("include");
        fs::create_dir_all(include.join("l0")).unwrap();
        fs::create_dir_all(user.join("config")).unwrap();
        fs::write(include.join("l0/Functional.moon"), "").unwrap();
        fs::write(
            user.join("config/l0.DependencyControl.json"),
            r#"{"modules": {"l0.Functional": {"version": 1538}}}"#,
        )
        .unwrap();
        let script = r#"
            local depctrl = require("l0.DependencyControl")
            local version = depctrl{
              { { "l0.Functional", version = "0.6.0" }, "a-mo.LineCollection" }
            }"#;
        assert_eq!(
            script_needs(script, &user, &[include]),
            json!([
                { "module": "l0.Functional", "version": "0.6.0", "installed": "0.6.2" },
                { "module": "a-mo.LineCollection" },
            ])
        );
        let _ = fs::remove_dir_all(&user);
    }
}
