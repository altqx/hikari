use std::path::{Component, Path};

use serde_json::{Map as JsonMap, Value, json};

pub const AI_WORKFLOWS_PRESET_CATEGORY: &str = "ai-workflows";
pub const MAX_WORKFLOW_SYNC_BYTES: usize = 64 * 1024;
pub const MAX_WORKFLOW_TEMPLATES: usize = 128;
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

fn truncate_utf8_bytes(input: &str, max_bytes: usize) -> String {
    if input.len() <= max_bytes {
        return input.to_owned();
    }
    let mut end = max_bytes;
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    input[..end].to_owned()
}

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

/// Validates that an `ai-workflows` preset key name strictly has the canonical `<slug>.json` form,
/// returning the validated `<slug>` stem so `foo` and `foo.json` can never collide.
pub fn workflow_slug_from_sync_name(name: &str) -> Option<&str> {
    let stem = name.strip_suffix(".json")?;
    is_valid_workflow_slug(stem).then_some(stem)
}

fn strip_wrappers(token: &str) -> &str {
    token.trim_matches(|c: char| {
        matches!(
            c,
            '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '{' | '}' | '<' | '>' | ',' | ';'
        )
    })
}

fn is_secret_key_name(key: &str) -> bool {
    let k = strip_wrappers(key).to_ascii_lowercase();
    matches!(
        k.as_str(),
        "api_key"
            | "apikey"
            | "key"
            | "secret"
            | "token"
            | "access_token"
            | "refresh_token"
            | "id_token"
            | "auth_token"
            | "client_secret"
            | "private_key"
            | "password"
            | "passwd"
            | "pwd"
            | "bearer"
            | "authorization"
            | "sig"
            | "signature"
            | "credential"
            | "credentials"
    ) || k.ends_with("_api_key")
        || k.ends_with("_apikey")
        || k.ends_with("_token")
        || k.ends_with("_secret")
        || k.ends_with("_password")
        || k.ends_with("_passwd")
        || k.ends_with("_private_key")
}

fn has_url_secret(token: &str) -> bool {
    let t = strip_wrappers(token);
    if let Some(idx) = t.find("://") {
        let rest = &t[idx + 3..];
        let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
        if authority.contains('@') {
            return true;
        }
    }
    if let Some((_, query)) = t.split_once('?') {
        let query = query.split('#').next().unwrap_or(query);
        for pair in query.split('&') {
            if let Some((k, v)) = pair.split_once('=')
                && is_secret_key_name(k)
                && !v.is_empty()
            {
                return true;
            }
        }
    }
    false
}

fn has_pem_or_pgp_private_key(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    lower.contains("-----begin ") && lower.contains("private key")
}

fn contains_cloud_key_id(text: &str) -> bool {
    let has_key = |prefix: &str, min_len: usize, in_key: fn(u8) -> bool| {
        text.match_indices(prefix).any(|(at, _)| {
            text.as_bytes()[at + prefix.len()..]
                .iter()
                .take_while(|b| in_key(**b))
                .count()
                >= min_len
        })
    };
    let in_aws_key = |b: u8| b.is_ascii_uppercase() || b.is_ascii_digit();
    let in_google_key = |b: u8| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_');
    has_key("AKIA", 16, in_aws_key)
        || has_key("ASIA", 16, in_aws_key)
        || has_key("AIza", 15, in_google_key)
}

pub fn contains_secret_token(text: &str) -> bool {
    if has_pem_or_pgp_private_key(text) || contains_cloud_key_id(text) {
        return true;
    }
    let lower = text.to_ascii_lowercase();
    const PREFIXES: [&str; 15] = [
        "sk-ant-",
        "sk-proj-",
        "sk-live-",
        "sk-test-",
        "sk-or-",
        "ghp_",
        "gho_",
        "ghu_",
        "ghs_",
        "ghr_",
        "github_pat_",
        "xoxb-",
        "xoxp-",
        "glpat-",
        "npm_",
    ];
    if PREFIXES.iter().any(|p| {
        lower.match_indices(*p).any(|(at, _)| {
            !p.starts_with("sk-") || !lower[..at].ends_with(|c: char| c.is_ascii_alphanumeric())
        })
    }) {
        return true;
    }
    for raw in text.split(|c: char| c.is_whitespace() || matches!(c, ',' | ';')) {
        let t = strip_wrappers(raw);
        if t.is_empty() {
            continue;
        }
        if has_url_secret(t) {
            return true;
        }
        let tl = t.to_ascii_lowercase();
        if tl.starts_with("sk-")
            && t.len() >= 15
            && t[3..]
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'))
        {
            return true;
        }
        if tl.starts_with("eyj") && t.matches('.').count() == 2 && t.len() >= 24 {
            return true;
        }
        if let Some((k, v)) = t.split_once('=') {
            let v_clean = strip_wrappers(v);
            if is_secret_key_name(k) && v_clean.len() >= 4 {
                return true;
            }
            if !v_clean.is_empty()
                && (has_url_secret(v_clean)
                    || (v_clean.to_ascii_lowercase().starts_with("sk-") && v_clean.len() >= 15))
            {
                return true;
            }
        }
    }
    for scheme in ["bearer ", "basic "] {
        if lower.contains(scheme) {
            for part in lower.split(scheme).skip(1) {
                let tok = strip_wrappers(part.split_whitespace().next().unwrap_or(""));
                if tok.len() >= 8 {
                    return true;
                }
            }
        }
    }
    false
}

fn raw_path_looks_local(t: &str) -> bool {
    let lower = t.to_ascii_lowercase();
    if lower.starts_with("/home/")
        || lower.starts_with("/users/")
        || lower.starts_with("/root/")
        || lower.starts_with("/etc/")
        || lower.starts_with("/var/")
        || lower.starts_with("/tmp/")
        || lower.starts_with("/opt/")
        || lower.starts_with("/mnt/")
        || lower.starts_with("/volumes/")
        || lower.starts_with("/private/")
        || t.starts_with("~/")
        || t.starts_with("\\\\")
        || lower.starts_with("file://")
    {
        return true;
    }
    let bytes = t.as_bytes();
    bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/')
}

pub fn looks_like_local_absolute_path(token: &str) -> bool {
    let t = strip_wrappers(token);
    if raw_path_looks_local(t) {
        return true;
    }
    if let Some((_, rhs)) = t.split_once('=') {
        let rhs_clean = strip_wrappers(rhs);
        if raw_path_looks_local(rhs_clean) {
            return true;
        }
    }
    false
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

fn looks_like_auth_credential(token: &str, is_bearer: bool) -> bool {
    let t = strip_wrappers(token);
    if t.len() < 8 {
        return false;
    }
    if contains_secret_token(token) {
        return true;
    }
    if !t.bytes().all(|b| {
        b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'=' | b'-' | b'_' | b'.' | b':')
    }) {
        return false;
    }
    let has_digit = t.bytes().any(|b| b.is_ascii_digit());
    let has_cred_symbol = t
        .bytes()
        .any(|b| matches!(b, b'+' | b'/' | b'=' | b'_' | b':'));
    let has_lower = t.bytes().any(|b| b.is_ascii_lowercase());
    let has_inner_upper = t.as_bytes()[1..].iter().any(u8::is_ascii_uppercase);
    has_digit || has_cred_symbol || (has_lower && has_inner_upper) || (is_bearer && t.len() >= 16)
}

fn split_words_with_gaps(line: &str) -> (Vec<(&str, &str)>, &str) {
    let mut words = Vec::new();
    let mut rest = line;
    loop {
        let tail = rest.trim_start();
        let gap = &rest[..rest.len() - tail.len()];
        if tail.is_empty() {
            return (words, gap);
        }
        let end = tail.find(char::is_whitespace).unwrap_or(tail.len());
        words.push((gap, &tail[..end]));
        rest = &tail[end..];
    }
}

fn scrub_text(input: &str) -> String {
    if has_pem_or_pgp_private_key(input) {
        return String::new();
    }
    let mut out = String::with_capacity(input.len());
    let mut first_line = true;
    for line in input.lines() {
        if !first_line {
            out.push('\n');
        }
        first_line = false;
        let (tokens, trailing) = split_words_with_gaps(line);
        let indent = tokens.first().map_or("", |(gap, _)| *gap);
        let mut first_word = true;
        let mut i = 0usize;
        while i < tokens.len() {
            let (gap, word) = tokens[i];
            let clean = strip_wrappers(word);
            let clean_lower = clean.to_ascii_lowercase();
            if clean_lower == "authorization:"
                && i + 1 < tokens.len()
                && matches!(
                    strip_wrappers(tokens[i + 1].1)
                        .to_ascii_lowercase()
                        .as_str(),
                    "bearer" | "basic"
                )
            {
                i += 3;
                continue;
            }
            if matches!(clean_lower.as_str(), "bearer" | "basic")
                && i + 1 < tokens.len()
                && looks_like_auth_credential(tokens[i + 1].1, clean_lower == "bearer")
            {
                i += 2;
                continue;
            }
            if contains_secret_token(word) || looks_like_local_absolute_path(word) {
                i += 1;
                continue;
            }
            out.push_str(if first_word { indent } else { gap });
            out.push_str(word);
            first_word = false;
            i += 1;
        }
        out.push_str(trailing);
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
    let name = truncate_utf8_bytes(scrub_text(raw_name).trim(), MAX_NAME_LEN);
    if name.is_empty() {
        return None;
    }

    let raw_prompt = obj.get("promptTemplate")?.as_str()?.trim();
    let prompt = truncate_utf8_bytes(scrub_text(raw_prompt).trim(), MAX_PROMPT_LEN);
    if prompt.is_empty() {
        return None;
    }

    let description = obj
        .get("description")
        .and_then(Value::as_str)
        .map(str::trim)
        .map(|s| truncate_utf8_bytes(scrub_text(s).trim(), MAX_DESC_LEN))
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
            assert_eq!(scrub_text(kept), kept);
        }
        assert_eq!(
            scrub_text("  AKIAIOSFODNN7EXAMPLE - a\n  - b key=ASIAIOSFODNN7EXAMPLE  c"),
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
