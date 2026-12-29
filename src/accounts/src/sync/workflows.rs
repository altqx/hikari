use hikari_plugin_protocol::reserved_on_windows;
use hikari_settings::workflow_scrub::{
    contains_secret_token, has_workflow_slug_form, is_safe_skill_ref,
    looks_like_local_absolute_path, scrub_sync_text, truncate_utf8_bytes,
};
use serde_json::{Map as JsonMap, Value, json};

pub const AI_WORKFLOWS_PRESET_CATEGORY: &str = "ai-workflows";
pub const MAX_WORKFLOW_SYNC_BYTES: usize = 64 * 1024;
pub const MAX_WORKFLOW_TEMPLATES: usize = 128;
const WORKFLOW_SCHEMA_VERSION: u64 = 1;
const MAX_NAME_LEN: usize = 120;
const MAX_DESC_LEN: usize = 500;
const MAX_PROMPT_LEN: usize = 16_000;
const MAX_MODEL_LEN: usize = 128;
const MAX_SKILL_REFS: usize = 16;

const VALID_WORKFLOW_MODES: [&str; 5] = ["ask", "edit", "plan", "honya", "swarm"];

const BUILTIN_WORKFLOW_IDS: [&str; 5] = [
    "full-episode-honya-typeset-swarm",
    "qc-fix-cps-overlaps",
    "typeset-signs-active-scene",
    "audit-fix-missing-fonts",
    "cut-burn-15s-preview-clip",
];

pub fn is_valid_workflow_slug(slug: &str) -> bool {
    has_workflow_slug_form(slug)
        && !reserved_on_windows(slug)
        && !BUILTIN_WORKFLOW_IDS.contains(&slug)
}

/// Validates that an `ai-workflows` preset key name strictly has the canonical `<slug>.json` form,
/// returning the validated `<slug>` stem so `foo` and `foo.json` can never collide.
pub fn workflow_slug_from_sync_name(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".json")?;
    is_valid_workflow_slug(stem).then_some(stem)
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
    let name = truncate_utf8_bytes(scrub_sync_text(raw_name).trim(), MAX_NAME_LEN);
    if name.is_empty() {
        return None;
    }

    let raw_prompt = obj.get("promptTemplate")?.as_str()?.trim();
    let prompt = truncate_utf8_bytes(scrub_sync_text(raw_prompt).trim(), MAX_PROMPT_LEN);
    if prompt.is_empty() {
        return None;
    }

    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(|s| truncate_utf8_bytes(scrub_sync_text(s).trim(), MAX_DESC_LEN))
        .unwrap_or_default();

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
        .filter(|p| has_workflow_slug_form(p))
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

    use serde_json::json;

    use super::*;
    use crate::sync::tests::temp_dir;
    use crate::sync::{PresetsSyncKind, SyncEntry, SyncKind as _, SyncPayload};

    #[test]
    fn workflow_sync_scrubs_secrets_urls_headers_paths_and_unknown_fields_in_presets_adapter() {
        let root = temp_dir("scrub");
        let wf_dir = root.join("presets").join(AI_WORKFLOWS_PRESET_CATEGORY);
        fs::create_dir_all(&wf_dir).unwrap();
        fs::write(
            wf_dir.join("honya-pass.json"),
            serde_json::to_vec_pretty(&json!({
                "schemaVersion": 1,
                "id": "honya-pass",
                "name": "Honya pass SK-ANT-SECRET987654321",
                "description": concat!(
                    "Checks `/home/user/private.ass` path=/Users/bob/p.ass ",
                    "`C:\\Users\\dev\\a.ass` /opt/x /mnt/y /Volumes/z /private/a \\\\srv\\share ",
                    "with GHP_secret1234567890"
                ),
                "workflowMode": "honya",
                "preferredModel": "sk-proj-leakedkey123456789",
                "skillRefs": ["episode-swarm", "/Users/alice/secret.md", "../escape"],
                "promptTemplate": concat!(
                    "Polish lines https://u:p4ss@ex.com/a?api_key=qsec1&token=qtok2 ",
                    "OPENAI_API_KEY=envsec123 PASSWORD=pass1234 Authorization: Basic dXNlcjpwYXNz ",
                    "\"Bearer quotetok12345\" AIzaSyTestKey123456 cleanly."
                ),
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
            "SK-ANT-",
            "sk-proj-",
            "GHP_secret",
            "p4ss",
            "qsec1",
            "qtok2",
            "envsec123",
            "pass1234",
            "dXNlcjpwYXNz",
            "quotetok12345",
            "AIzaSy",
            "must-be-dropped",
            "/home/user",
            "/Users/alice",
            "/Users/bob",
            "/etc/passwd",
            "/opt/x",
            "/mnt/y",
            "/Volumes/z",
            "/private/a",
            "\\\\srv",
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

        let basic_english = sanitize_workflow_template_value(
            "basic-qc",
            &json!({
                "schemaVersion": 1,
                "id": "basic-qc",
                "name": "Basic QC",
                "description": "Basic formatting and Basic Settings",
                "workflowMode": "edit",
                "promptTemplate": "Run basic checks on the dialogue; drop Authorization: Basic dXNlcjpwYXNz Basic dXNlcjpwYXNz Bearer eyJhbGciOiJIUzI1NiJ9.eyJzdWIiOiIxIn0.sig"
            }),
        )
        .expect("ordinary English 'basic' must remain valid");
        assert_eq!(basic_english["name"], "Basic QC");
        assert_eq!(
            basic_english["description"],
            "Basic formatting and Basic Settings"
        );
        let basic_prompt = basic_english["promptTemplate"].as_str().unwrap();
        assert!(basic_prompt.contains("Run basic checks on the dialogue;"));
        for kept in [
            "Follow East Asian line breaking for the Slovakian dub by Aizawa",
            "ASIA, SLOVAKIAN and Caucasian accents",
            "A risk-or-reward scene, mode=ask-or-answer",
            "Steps:\n  - check  signs\n\t- check fonts  \n\nDone",
        ] {
            assert_eq!(scrub_sync_text(kept), kept);
        }
        assert_eq!(
            scrub_sync_text("  AKIAIOSFODNN7EXAMPLE - a\n  - b key=ASIAIOSFODNN7EXAMPLE  c"),
            "  - a\n  - b  c"
        );
        assert!(!basic_prompt.contains("dXNlcjpwYXNz"));
        assert!(!basic_prompt.contains("eyJhbGci"));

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
            "ai-workflows:remote-flow".to_owned(),
            SyncEntry::active(
                json!({
                    "format": "json",
                    "ext": "json",
                    "body": {
                        "schemaVersion": 1,
                        "id": "remote-flow",
                        "name": "Collision without ext",
                        "promptTemplate": "must be rejected"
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
        assert_eq!(
            sanitized_remote.entries.len(),
            1,
            "non-canonical ai-workflows:remote-flow without .json must be rejected to prevent collision"
        );
        assert!(
            sanitized_remote
                .entries
                .contains_key("ai-workflows:remote-flow.json")
        );

        let dest = temp_dir("apply");
        let dest_wf_dir = dest.join("presets").join(AI_WORKFLOWS_PRESET_CATEGORY);
        fs::create_dir_all(&dest_wf_dir).unwrap();
        let oversized_path = dest_wf_dir.join("local-oversized.json");
        fs::write(&oversized_path, "x".repeat(MAX_WORKFLOW_SYNC_BYTES + 4096)).unwrap();
        let invalid_path = dest_wf_dir.join("local-invalid.json");
        fs::write(&invalid_path, "{ not valid json").unwrap();

        let dest_adapter = PresetsSyncKind::new(dest.clone());
        dest_adapter.apply_local(&sanitized_remote).unwrap();
        assert!(dest_wf_dir.join("remote-flow.json").is_file());
        assert!(
            oversized_path.is_file(),
            "apply_local must never delete local >64 KiB workflow files"
        );
        assert!(
            invalid_path.is_file(),
            "apply_local must never delete local invalid workflow files"
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&dest);
    }

    #[test]
    fn workflow_sync_enforces_entry_cap_and_refuses_symlinked_presets_dir() {
        let root = temp_dir("cap-sym");
        let adapter = PresetsSyncKind::new(root.clone());

        let mut remote_entries = std::collections::BTreeMap::new();
        for i in 0..(MAX_WORKFLOW_TEMPLATES + 10) {
            let slug = format!("flow-{i:03}");
            remote_entries.insert(
                format!("ai-workflows:{slug}.json"),
                SyncEntry::active(
                    json!({
                        "format": "json",
                        "ext": "json",
                        "body": {
                            "schemaVersion": 1,
                            "id": slug,
                            "name": format!("Flow {i}"),
                            "promptTemplate": "Run check"
                        }
                    }),
                    100,
                ),
            );
        }
        let sanitized = adapter.sanitize_remote(&SyncPayload::new(remote_entries));
        assert_eq!(sanitized.entries.len(), MAX_WORKFLOW_TEMPLATES);

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let outside = temp_dir("outside");
            let real_presets = outside.join("real-presets");
            fs::create_dir_all(real_presets.join(AI_WORKFLOWS_PRESET_CATEGORY)).unwrap();
            fs::write(
                real_presets
                    .join(AI_WORKFLOWS_PRESET_CATEGORY)
                    .join("secret.json"),
                serde_json::to_vec(&json!({
                    "schemaVersion": 1,
                    "id": "secret",
                    "name": "Secret",
                    "promptTemplate": "hi"
                }))
                .unwrap(),
            )
            .unwrap();

            let sym_user = temp_dir("sym-user");
            symlink(&real_presets, sym_user.join("presets")).unwrap();
            let sym_adapter = PresetsSyncKind::new(sym_user.clone());
            assert!(
                sym_adapter.read_local().unwrap().is_empty(),
                "read_local must refuse symlinked presets/ directory"
            );
            sym_adapter.apply_local(&sanitized).unwrap();
            assert!(
                !real_presets
                    .join(AI_WORKFLOWS_PRESET_CATEGORY)
                    .join("flow-000.json")
                    .exists(),
                "apply_local must refuse writing into symlinked presets/ directory"
            );

            let _ = fs::remove_dir_all(&outside);
            let _ = fs::remove_dir_all(&sym_user);
        }

        let _ = fs::remove_dir_all(&root);
    }
}
