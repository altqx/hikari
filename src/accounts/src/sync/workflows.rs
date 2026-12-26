use std::path::{Component, Path};

use serde_json::{Map as JsonMap, Value, json};

pub const AI_WORKFLOWS_PRESET_CATEGORY: &str = "ai-workflows";
pub const MAX_WORKFLOW_SYNC_BYTES: usize = 64 * 1024;
const WORKFLOW_SCHEMA_VERSION: u64 = 1;
const MAX_SLUG_LEN: usize = 64;
const MAX_NAME_LEN: usize = 120;
const MAX_DESC_LEN: usize = 500;
const MAX_PROMPT_LEN: usize = 16_000;
const MAX_MODEL_LEN: usize = 128;
const MAX_SKILL_REFS: usize = 16;
const MAX_SKILL_REF_LEN: usize = 96;

const VALID_WORKFLOW_MODES: [&str; 5] = ["ask", "edit", "plan", "honya", "swarm"];

const BUILTIN_WORKFLOW_IDS: [&str; 5] = [
    "full-episode-honya-typeset-swarm",
    "qc-fix-cps-overlaps",
    "typeset-signs-active-scene",
    "audit-fix-missing-fonts",
    "cut-burn-15s-preview-clip",
];

fn is_windows_reserved(name: &str) -> bool {
    let base = name.split('.').next().unwrap_or(name);
    matches!(
        base.to_ascii_uppercase().as_str(),
        "CON"
            | "PRN"
            | "AUX"
            | "NUL"
            | "COM1"
            | "COM2"
            | "COM3"
            | "COM4"
            | "COM5"
            | "COM6"
            | "COM7"
            | "COM8"
            | "COM9"
            | "LPT1"
            | "LPT2"
            | "LPT3"
            | "LPT4"
            | "LPT5"
            | "LPT6"
            | "LPT7"
            | "LPT8"
            | "LPT9"
    )
}

pub fn is_valid_workflow_slug(slug: &str) -> bool {
    if slug.is_empty()
        || slug.len() > MAX_SLUG_LEN
        || slug == "."
        || slug == ".."
        || slug.starts_with(['.', '-', '_'])
        || slug.ends_with(['.', '-', '_'])
        || !slug
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_'))
        || is_windows_reserved(slug)
        || BUILTIN_WORKFLOW_IDS.contains(&slug)
    {
        return false;
    }
    let mut comps = Path::new(slug).components();
    matches!(comps.next(), Some(Component::Normal(_))) && comps.next().is_none()
}

pub fn contains_secret_token(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    if lower.contains("-----begin ") && lower.contains("private key-----") {
        return true;
    }
    const PREFIXES: [&str; 12] = [
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-test-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "akia",
        "aiza",
    ];
    if PREFIXES.iter().any(|p| lower.contains(p)) {
        return true;
    }
    for token in text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ',' | ';')) {
        let t = token.trim_matches(|c: char| matches!(c, '(' | ')' | '[' | ']' | '{' | '}'));
        if t.starts_with("sk-")
            && t.len() >= 16
            && t[3..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return true;
        }
        if let Some((k, v)) = t.split_once('=') {
            let key_l = k.to_ascii_lowercase();
            if matches!(
                key_l.as_str(),
                "api_key"
                    | "apikey"
                    | "secret"
                    | "token"
                    | "access_token"
                    | "refresh_token"
                    | "password"
                    | "bearer"
                    | "authorization"
            ) && v.len() >= 8
            {
                return true;
            }
        }
    }
    if lower.contains("bearer ") {
        for part in lower.split("bearer ").skip(1) {
            let tok = part.split_whitespace().next().unwrap_or("");
            if tok.len() >= 12 {
                return true;
            }
        }
    }
    false
}

pub fn looks_like_local_absolute_path(token: &str) -> bool {
    let t = token.trim_matches(|c: char| matches!(c, '"' | '\'' | '(' | ')' | '[' | ']' | ','));
    if t.starts_with("/home/")
        || t.starts_with("/Users/")
        || t.starts_with("/root/")
        || t.starts_with("/etc/")
        || t.starts_with("/var/")
        || t.starts_with("/tmp/")
        || t.starts_with("~/")
        || t.starts_with("\\\\")
        || t.starts_with("file://")
    {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

fn is_safe_skill_ref(skill: &str) -> bool {
    let trimmed = skill.trim();
    !trimmed.is_empty()
        && trimmed.len() <= MAX_SKILL_REF_LEN
        && !trimmed.starts_with(['/', '\\', '~'])
        && !trimmed.contains("..")
        && !trimmed.contains(':')
        && !trimmed
            .bytes()
            .any(|b| b < 0x20 || b == 0x7f || matches!(b, b'/' | b'\\'))
        && !contains_secret_token(trimmed)
}

fn scrub_text(input: &str) -> String {
    if input.contains("-----BEGIN ") && input.contains("PRIVATE KEY-----") {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    let mut first_line = true;
    for line in input.lines() {
        if !first_line {
            out.push('\n');
        }
        first_line = false;
        let mut words = Vec::new();
        let mut skip_next_bearer = false;
        for word in line.split_whitespace() {
            if skip_next_bearer {
                skip_next_bearer = false;
                continue;
            }
            if word.eq_ignore_ascii_case("bearer") {
                skip_next_bearer = true;
                continue;
            }
            if contains_secret_token(word) || looks_like_local_absolute_path(word) {
                continue;
            }
            words.push(word);
        }
        out.push_str(&words.join(" "));
    }
    out
}

/// Validates and scrubs a workflow template JSON body using a strict field allowlist so API keys,
/// credentials, arbitrary extra fields, and local absolute paths are never synced.
pub fn sanitize_workflow_template_value(slug: &str, raw: &Value) -> Option<Value> {
    if !is_valid_workflow_slug(slug) {
        return None;
    }
    let obj = raw.as_object()?;
    if let Some(ver) = obj.get("schemaVersion").and_then(Value::as_u64)
        && ver != WORKFLOW_SCHEMA_VERSION
    {
        return None;
    }
    if let Some(id) = obj.get("id").and_then(Value::as_str)
        && !id.is_empty()
        && id != slug
    {
        return None;
    }

    let raw_name = obj.get("name")?.as_str()?.trim();
    let name = scrub_text(raw_name);
    if name.is_empty() || name.len() > MAX_NAME_LEN {
        return None;
    }

    let raw_prompt = obj.get("promptTemplate")?.as_str()?.trim();
    let prompt = scrub_text(raw_prompt);
    if prompt.is_empty() || prompt.len() > MAX_PROMPT_LEN {
        return None;
    }

    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(scrub_text)
        .unwrap_or_default();
    let description: String = if description.len() > MAX_DESC_LEN {
        description.chars().take(MAX_DESC_LEN).collect()
    } else {
        description
    };

    let workflow_mode = obj
        .get("workflowMode")
        .and_then(Value::as_str)
        .map(|m| m.trim().to_ascii_lowercase())
        .filter(|m| VALID_WORKFLOW_MODES.contains(&m.as_str()))
        .unwrap_or_else(|| "edit".to_owned());

    let preferred_model = obj
        .get("preferredModel")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|m| {
            !m.is_empty()
                && m.len() <= MAX_MODEL_LEN
                && !m.bytes().any(|b| (b < 0x20 && b != b'\t') || b == 0x7f)
                && !contains_secret_token(m)
                && !looks_like_local_absolute_path(m)
        })
        .map(str::to_owned);

    let skill_refs: Vec<String> = obj
        .get("skillRefs")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| is_safe_skill_ref(s))
                .take(MAX_SKILL_REFS)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let swarm_preset = obj
        .get("swarmPreset")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|p| {
            !p.is_empty()
                && p.len() <= MAX_SLUG_LEN
                && p.bytes().all(|b| {
                    b.is_ascii_lowercase() || b.is_ascii_digit() || matches!(b, b'-' | b'_')
                })
                && !p.starts_with(['-', '_'])
                && !p.ends_with(['-', '_'])
        })
        .map(str::to_owned);

    let mut clean = JsonMap::new();
    clean.insert("schemaVersion".to_owned(), json!(WORKFLOW_SCHEMA_VERSION));
    clean.insert("id".to_owned(), json!(slug));
    clean.insert("name".to_owned(), json!(name));
    clean.insert("description".to_owned(), json!(description));
    clean.insert("workflowMode".to_owned(), json!(workflow_mode));
    if let Some(model) = preferred_model {
        clean.insert("preferredModel".to_owned(), json!(model));
    }
    if !skill_refs.is_empty() {
        clean.insert("skillRefs".to_owned(), json!(skill_refs));
    }
    clean.insert("promptTemplate".to_owned(), json!(prompt));
    if let Some(preset) = swarm_preset {
        clean.insert("swarmPreset".to_owned(), json!(preset));
    }
    let out = Value::Object(clean);
    let encoded_len = serde_json::to_vec(&out).ok()?.len();
    (encoded_len <= MAX_WORKFLOW_SYNC_BYTES).then_some(out)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;

    use super::*;
    use crate::sync::{PresetsSyncKind, SyncEntry, SyncKind as _, SyncPayload};

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "hikari-accounts-wf-{}-{}-{}",
            tag,
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn workflow_sync_scrubs_secrets_paths_and_unknown_fields_in_presets_adapter() {
        let root = temp_dir("scrub");
        let wf_dir = root.join("presets").join(AI_WORKFLOWS_PRESET_CATEGORY);
        fs::create_dir_all(&wf_dir).unwrap();
        fs::write(
            wf_dir.join("honya-pass.json"),
            serde_json::to_vec_pretty(&json!({
                "schemaVersion": 1,
                "id": "honya-pass",
                "name": "Honya pass sk-ant-secret987654321",
                "description": "Checks /home/user/private.ass with ghp_secret1234567890",
                "workflowMode": "honya",
                "preferredModel": "sk-proj-leakedkey123456789",
                "skillRefs": ["episode-swarm", "/Users/alice/secret.md", "../escape"],
                "promptTemplate": "Polish lines Bearer tok_verysecretvalue123456 api_key=abc123456789 C:\\Users\\dev\\a.ass",
                "swarmPreset": "episode-swarm",
                "apiKey": "must-be-dropped",
                "localPath": "/etc/passwd",
                "builtIn": true
            }))
            .unwrap(),
        )
        .unwrap();

        let adapter = PresetsSyncKind::new(root.clone());
        let local = adapter.read_local().unwrap();
        let entry = local
            .get("ai-workflows:honya-pass.json")
            .expect("sanitized workflow exported");
        let serialized = serde_json::to_string(entry).unwrap();
        for forbidden in [
            "sk-ant-",
            "sk-proj-",
            "ghp_secret",
            "tok_verysecret",
            "abc123456789",
            "must-be-dropped",
            "/home/user",
            "/Users/alice",
            "/etc/passwd",
            "C:\\Users",
            "apiKey",
            "localPath",
            "builtIn",
        ] {
            assert!(
                !serialized.contains(forbidden),
                "leaked {forbidden} in synced payload: {serialized}"
            );
        }
        assert_eq!(entry["body"]["id"], "honya-pass");
        assert_eq!(entry["body"]["workflowMode"], "honya");
        assert_eq!(entry["body"]["skillRefs"], json!(["episode-swarm"]));
        assert_eq!(entry["body"]["swarmPreset"], "episode-swarm");

        let mut remote_entries = std::collections::BTreeMap::new();
        remote_entries.insert(
            "ai-workflows:remote-flow.json".to_owned(),
            SyncEntry::active(
                json!({
                    "format": "json",
                    "ext": "json",
                    "body": {
                        "schemaVersion": 1,
                        "id": "remote-flow",
                        "name": "Remote QC",
                        "description": "Clean",
                        "workflowMode": "edit",
                        "promptTemplate": "Run QC on active script api_key=leak99999999",
                        "extraSecretField": "should-never-land"
                    }
                }),
                100,
            ),
        );
        remote_entries.insert(
            "ai-workflows:../evil.json".to_owned(),
            SyncEntry::active(
                json!({
                    "format": "json",
                    "ext": "json",
                    "body": { "schemaVersion": 1, "id": "evil", "name": "Evil", "promptTemplate": "x" }
                }),
                100,
            ),
        );
        let remote = SyncPayload::new(remote_entries);
        let sanitized_remote = adapter.sanitize_remote(&remote);
        assert_eq!(sanitized_remote.entries.len(), 1);
        let cleaned = &sanitized_remote.entries["ai-workflows:remote-flow.json"].value;
        let cleaned_str = serde_json::to_string(cleaned).unwrap();
        assert!(!cleaned_str.contains("leak99999999"));
        assert!(!cleaned_str.contains("extraSecretField"));

        let dest = temp_dir("apply");
        let dest_adapter = PresetsSyncKind::new(dest.clone());
        dest_adapter.apply_local(&sanitized_remote).unwrap();
        let written =
            fs::read_to_string(dest.join("presets/ai-workflows/remote-flow.json")).unwrap();
        assert!(written.contains("Remote QC"));
        assert!(!written.contains("extraSecretField"));

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&dest);
    }
}
