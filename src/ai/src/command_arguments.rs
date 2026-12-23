//! What the arguments of a command an agent runs could reach.

use crate::policy::{Risk, RiskCheck, under};
use serde_json::{Map, Value};
use std::fs;
use std::path::{Path, PathBuf};

const PROJECT_FOLDER: &str = ".hikari";

/// A command whose text arguments the app knows. Any other text argument may name a file, an
/// address or a program.
struct KnownArguments {
    command: &'static str,
    /// The argument that names the file the command writes.
    writes: Option<&'static str>,
    /// Arguments that only hold words.
    words: &'static [&'static str],
}

const KNOWN_ARGUMENTS: &[KnownArguments] = &[
    KnownArguments {
        command: "GLOBAL_EXPORT_SUBS_AS",
        writes: Some("path"),
        words: &["format"],
    },
    KnownArguments {
        command: "VIDEO_SAVE_FRAME_TO_PNG",
        writes: Some("path"),
        words: &[],
    },
    KnownArguments {
        command: "VIDEO_SAVE_SUBBED_FRAME_TO_PNG",
        writes: Some("path"),
        words: &[],
    },
    KnownArguments {
        command: "VIDEO_SAVE_SUBTITLES_TO_PNG",
        writes: Some("path"),
        words: &[],
    },
    KnownArguments {
        command: "GLOBAL_FIND_REPLACE",
        writes: None,
        words: &["find", "replace", "styles"],
    },
    KnownArguments {
        command: "VIDEO_ASPECT_RATIO",
        writes: None,
        words: &["aspect"],
    },
];

fn asks(reason: impl Into<String>) -> RiskCheck {
    RiskCheck {
        risk: Risk::Files,
        reason: reason.into(),
    }
}

/// Asks before `commands.run` hands a command a file it may write, or text the app can't judge.
pub(crate) fn command_arguments_risk(
    params: &Value,
    safe_folders: &[&str],
    holds_code_or_settings: &dyn Fn(&str) -> bool,
) -> RiskCheck {
    let command = params["command"].as_str().unwrap_or_default();
    let known = KNOWN_ARGUMENTS
        .iter()
        .find(|known| known.command == command);
    for (name, value) in arguments(params) {
        if !holds_text(value) || known.is_some_and(|known| known.words.contains(&name)) {
            continue;
        }
        let written = known.and_then(|known| known.writes).filter(|w| *w == name);
        let risk = match (written, value.as_str()) {
            (Some(_), Some(path)) => {
                written_file_risk(Path::new(path), safe_folders, holds_code_or_settings)
            }
            _ => asks("It gives the command a file, an address or other text of its own."),
        };
        if risk.risk != Risk::None {
            return risk;
        }
    }
    RiskCheck::default()
}

fn arguments(params: &Value) -> impl Iterator<Item = (&str, &Value)> {
    fields(params.as_object())
        .filter(|(name, _)| *name != "command")
        .flat_map(|(name, value)| {
            let nested = fields(value.as_object());
            let own = (!value.is_object()).then_some((name, value));
            own.into_iter().chain(nested)
        })
        .map(|(name, value)| (name.as_str(), value))
}

fn fields(object: Option<&Map<String, Value>>) -> impl Iterator<Item = (&String, &Value)> {
    object.into_iter().flatten()
}

fn holds_text(value: &Value) -> bool {
    match value {
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => items.iter().any(holds_text),
        Value::Object(fields) => !fields.is_empty(),
        Value::Null | Value::Bool(_) | Value::Number(_) => false,
    }
}

fn written_file_risk(
    path: &Path,
    safe_folders: &[&str],
    holds_code_or_settings: &dyn Fn(&str) -> bool,
) -> RiskCheck {
    let Some(real) = real_path(path) else {
        return asks("It writes a file whose place HikariSub can't tell.");
    };
    if real
        .iter()
        .any(|part| part.eq_ignore_ascii_case(PROJECT_FOLDER))
    {
        return asks(
            "It changes the Project's .hikari folder, which holds the Project's settings.",
        );
    }
    let real = real.to_string_lossy();
    let safe = safe_folders.iter().any(|folder| {
        real_path(Path::new(folder)).is_some_and(|folder| under(&real, &folder.to_string_lossy()))
    });
    if !safe {
        return asks("It writes a file outside the subtitles' folders and your user folder.");
    }
    if fs::symlink_metadata(path).is_ok() {
        return asks("It replaces a file that is already there.");
    }
    if holds_code_or_settings(&real) {
        return asks("It writes a file where HikariSub keeps its settings or code.");
    }
    RiskCheck::default()
}

/// `path` with every link and `..` resolved, also when its last parts don't exist yet.
fn real_path(path: &Path) -> Option<PathBuf> {
    if !path.is_absolute() {
        return None;
    }
    if let Ok(real) = fs::canonicalize(path) {
        return Some(real);
    }
    if fs::symlink_metadata(path).is_ok() {
        return None;
    }
    Some(real_path(path.parent()?)?.join(path.file_name()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hotkeys::{hotkey_names, hotkey_symbol};
    use serde_json::json;

    #[test]
    fn a_command_writes_a_named_file_unasked_only_as_a_new_file_beside_the_subtitles() {
        let dir = std::env::temp_dir().join(format!("hikari-command-args-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let subs = dir.join("subs");
        fs::create_dir_all(subs.join(".hikari")).unwrap();
        fs::write(subs.join("there.srt"), "1").unwrap();
        let safe = subs.to_string_lossy().into_owned();
        let risk = |command: &str, arguments: Value| {
            let params = json!({ "command": command, "arguments": arguments });
            let automation = |path: &str| path.contains("autoload");
            command_arguments_risk(&params, &[&safe], &automation).risk
        };
        let export = |path: PathBuf| {
            risk(
                "GLOBAL_EXPORT_SUBS_AS",
                json!({ "path": path, "format": "srt" }),
            )
        };
        assert_eq!(export(subs.join("new.srt")), Risk::None);
        for asked in [
            subs.join("there.srt"),
            subs.join("../elsewhere.srt"),
            subs.join(".hikari/project.toml"),
            subs.join(".HIKARI/new.toml"),
            subs.join("missing/../../elsewhere.srt"),
            subs.join("autoload/new.srt"),
            dir.join("elsewhere.srt"),
            PathBuf::from("relative.srt"),
        ] {
            assert_eq!(export(asked.clone()), Risk::Files, "{}", asked.display());
        }
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&dir, subs.join("out")).unwrap();
            std::os::unix::fs::symlink(dir.join("gone"), subs.join("dangling.srt")).unwrap();
            assert_eq!(export(subs.join("out/new.srt")), Risk::Files);
            assert_eq!(export(subs.join("dangling.srt")), Risk::Files);
        }

        let new = subs.join("new.srt");
        for (arguments, expected) in [
            (
                json!({ "find": "a/b", "replace": "c", "regex": true }),
                Risk::None,
            ),
            (json!({ "find": "a", "path": new }), Risk::Files),
        ] {
            assert_eq!(risk("GLOBAL_FIND_REPLACE", arguments), expected);
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn every_other_command_asks_before_it_takes_a_path_address_or_program() {
        let temp = std::env::temp_dir();
        let safe = temp.to_string_lossy();
        let new = temp.join("hikari-not-there.txt");
        let writers: Vec<&str> = KNOWN_ARGUMENTS
            .iter()
            .filter(|known| known.writes.is_some())
            .map(|known| known.command)
            .collect();
        let commands = hotkey_names().into_keys().filter_map(hotkey_symbol);
        for command in commands.chain(["A_COMMAND_ADDED_LATER", "file.open_recent"]) {
            if writers.contains(&command) {
                continue;
            }
            for params in [
                json!({ "command": command, "path": new }),
                json!({ "command": command, "arguments": { "url": "https://example.com" } }),
                json!({ "command": command, "arguments": { "files": [new] } }),
                json!({ "command": command, "arguments": { "run": { "program": "sh" } } }),
                json!({ "command": command, "arguments": ["sh"] }),
            ] {
                let risk = command_arguments_risk(&params, &[&safe], &|_| false);
                assert_eq!(risk.risk, Risk::Files, "{params}");
            }
            let bare = json!({ "command": command, "count": 2 });
            let risk = command_arguments_risk(&bare, &[&safe], &|_| false);
            assert_eq!(risk.risk, Risk::None);
        }
    }
}
