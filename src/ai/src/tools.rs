use crate::{AiApiHost, ApiCaller, api_errors};
use serde_json::{Value, json};
use std::collections::BTreeSet;
use std::sync::Mutex;

#[derive(Debug, Clone)]
pub struct ToolSpec {
    pub name: String,
    pub operation: String,
    pub description: String,
    pub read_only: bool,
    pub deferred: bool,
}

fn default_catalog() -> Vec<ToolSpec> {
    let entries: &[(&str, &str, &str, bool, bool)] = &[
        (
            "documents_list",
            "documents.list",
            "List open subtitle documents",
            true,
            false,
        ),
        (
            "documents_get",
            "documents.get",
            "Read document metadata and revision",
            true,
            false,
        ),
        (
            "lines_list",
            "lines.list",
            "List subtitle lines in a document",
            true,
            false,
        ),
        (
            "lines_get",
            "lines.get",
            "Fetch specific subtitle lines by id",
            true,
            false,
        ),
        (
            "lines_find",
            "lines.find",
            "Search subtitle lines by text or style",
            true,
            false,
        ),
        (
            "document_apply",
            "document.apply",
            "Apply edits to a subtitle document",
            false,
            false,
        ),
        (
            "styles_list",
            "styles.list",
            "List styles in a subtitle document",
            true,
            false,
        ),
        (
            "styles_get",
            "styles.get",
            "Read a named style definition",
            true,
            false,
        ),
        (
            "selection_get",
            "selection.get",
            "Read currently selected subtitle lines",
            true,
            false,
        ),
        (
            "selection_set",
            "selection.set",
            "Change selected subtitle lines",
            false,
            false,
        ),
        (
            "playback_position",
            "playback.position",
            "Read current playback time and frame",
            true,
            false,
        ),
        (
            "script_info_get",
            "script_info.get",
            "Read script header metadata",
            true,
            false,
        ),
        (
            "project_get",
            "project.get",
            "Read active project settings and paths",
            true,
            false,
        ),
        (
            "skills_list",
            "skills.list",
            "List available user and project skills",
            true,
            false,
        ),
        (
            "skills_get",
            "skills.get",
            "Read a skill document",
            true,
            false,
        ),
        (
            "search_commands",
            "commands.search",
            "Search HikariSub desktop commands",
            true,
            false,
        ),
        (
            "run_command",
            "commands.run",
            "Run a HikariSub desktop command",
            false,
            false,
        ),
        (
            "search_tools",
            "tools.search",
            "Find deferred tools by keyword",
            true,
            false,
        ),
        (
            "video_frame",
            "video.frame",
            "Capture a video frame as a PNG image",
            true,
            true,
        ),
        (
            "video_info",
            "video.info",
            "Read loaded video dimensions and framerate",
            true,
            true,
        ),
        (
            "audio_peaks",
            "audio.peaks",
            "Sample audio waveform peaks",
            true,
            true,
        ),
        (
            "keyframes_list",
            "keyframes.list",
            "List video keyframes",
            true,
            true,
        ),
        (
            "fonts_list",
            "fonts.list",
            "List fonts referenced by the script",
            true,
            true,
        ),
        (
            "attachments_list",
            "attachments.list",
            "List embedded font and graphic attachments",
            true,
            true,
        ),
        (
            "tags_parse",
            "tags.parse",
            "Parse ASS override tags in a line",
            true,
            true,
        ),
        (
            "timing_shift",
            "timing.shift",
            "Shift line start and end timestamps",
            false,
            true,
        ),
        (
            "settings_get",
            "settings.get",
            "Read an application setting",
            true,
            true,
        ),
        (
            "settings_set",
            "settings.set",
            "Update an application setting",
            false,
            true,
        ),
    ];
    entries
        .iter()
        .map(|&(name, op, desc, read_only, deferred)| ToolSpec {
            name: name.to_owned(),
            operation: op.to_owned(),
            description: desc.to_owned(),
            read_only,
            deferred,
        })
        .collect()
}

/// Exposes HikariSub HA1 operations as model-callable tools with deferred discovery and
/// model-friendly error wording.
pub struct AiTools {
    specs: Vec<ToolSpec>,
    unlocked: Mutex<BTreeSet<String>>,
}

impl Default for AiTools {
    fn default() -> Self {
        Self::new()
    }
}

impl AiTools {
    pub fn new() -> Self {
        Self {
            specs: default_catalog(),
            unlocked: Mutex::new(BTreeSet::new()),
        }
    }

    pub fn specs(&self) -> &[ToolSpec] {
        &self.specs
    }

    pub fn list(&self, all: bool) -> Value {
        let unlocked = self.unlocked.lock().expect("unlocked mutex");
        let tools: Vec<Value> = self
            .specs
            .iter()
            .filter(|s| all || !s.deferred || unlocked.contains(&s.name))
            .map(|s| {
                json!({
                    "name": s.name,
                    "operation": s.operation,
                    "description": s.description,
                    "annotations": {
                        "readOnlyHint": s.read_only
                    }
                })
            })
            .collect();
        json!({ "tools": tools })
    }

    pub fn call(
        &self,
        host: &dyn AiApiHost,
        caller: &ApiCaller,
        name: &str,
        arguments: Value,
    ) -> Value {
        if name == "search_tools" {
            return self.search_tools(&arguments);
        }
        let Some(spec) = self.specs.iter().find(|s| s.name == name) else {
            return tool_error(&format!(
                "No tool is named \"{name}\". search_tools finds more tools."
            ));
        };
        if let Some(problem) = validate_arguments(name, &arguments) {
            return tool_error(&format!("Check the tool's parameters: {problem}"));
        }
        match host.call(caller, &spec.operation, arguments) {
            Ok(val) => {
                if name == "video_frame"
                    && let Some(png_b64) = val.get("pngBase64").and_then(Value::as_str)
                {
                    let meta = json!({
                        "frame": val.get("frame").cloned().unwrap_or(json!(0)),
                        "width": val.get("width").cloned().unwrap_or(json!(0)),
                        "height": val.get("height").cloned().unwrap_or(json!(0)),
                    });
                    return json!({
                        "content": [
                            { "type": "text", "text": serde_json::to_string(&meta).unwrap_or_default() },
                            { "type": "image", "mimeType": "image/png", "data": png_b64 }
                        ]
                    });
                }
                json!({
                    "content": [{
                        "type": "text",
                        "text": serde_json::to_string(&val).unwrap_or_default()
                    }]
                })
            }
            Err(err) => {
                let text = match err.code.as_str() {
                    api_errors::CONFLICT => format!(
                        "{} Call documents_get to fetch the latest revision and try again.",
                        err.message
                    ),
                    api_errors::INVALID_PARAMS => {
                        format!("Check the tool's parameters: {}", err.message)
                    }
                    api_errors::NOT_GRANTED => {
                        format!("{} Ask the user to attach this one with @.", err.message)
                    }
                    _ => err.message,
                };
                tool_error(&text)
            }
        }
    }

    fn search_tools(&self, arguments: &Value) -> Value {
        let query = arguments
            .get("query")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_ascii_lowercase();
        let terms: Vec<&str> = query.split_whitespace().collect();
        let mut unlocked = self.unlocked.lock().expect("unlocked mutex");
        let mut matches = Vec::new();
        for spec in &self.specs {
            let hay = format!(
                "{} {} {}",
                spec.name.to_ascii_lowercase(),
                spec.operation.to_ascii_lowercase(),
                spec.description.to_ascii_lowercase()
            );
            let matched = terms.is_empty() || terms.iter().all(|t| hay.contains(t));
            if matched {
                if spec.deferred {
                    unlocked.insert(spec.name.clone());
                }
                matches.push(json!({
                    "name": spec.name,
                    "description": spec.description,
                }));
            }
        }
        let payload = json!({ "tools": matches });
        json!({
            "content": [{
                "type": "text",
                "text": serde_json::to_string(&payload).unwrap_or_default()
            }]
        })
    }
}

fn validate_arguments(name: &str, arguments: &Value) -> Option<&'static str> {
    if !arguments.is_object() {
        return Some("arguments must be an object");
    }
    if name == "lines_get" {
        let ids = arguments.get("ids")?;
        if !ids.is_array() || !ids.as_array().unwrap().iter().all(Value::is_u64) {
            return Some("ids must be an array of line ids");
        }
    }
    None
}

fn tool_error(text: &str) -> Value {
    json!({
        "isError": true,
        "content": [{ "type": "text", "text": text }]
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ApiError;
    use std::collections::BTreeMap;

    const TINY_PNG_B64: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";

    struct FakeDocument {
        revision: u64,
        lines: Vec<(u64, String)>,
    }

    struct FakeApiHost {
        active_doc: u64,
        docs: Mutex<BTreeMap<u64, FakeDocument>>,
        commits: Mutex<usize>,
        ran: Mutex<Vec<String>>,
    }

    impl FakeApiHost {
        fn new() -> Self {
            let mut docs = BTreeMap::new();
            docs.insert(
                1,
                FakeDocument {
                    revision: 1,
                    lines: vec![
                        (1, "Hello".to_owned()),
                        (2, "World".to_owned()),
                        (3, "General Kenobi".to_owned()),
                    ],
                },
            );
            docs.insert(
                2,
                FakeDocument {
                    revision: 1,
                    lines: vec![(1, "other".to_owned())],
                },
            );
            Self {
                active_doc: 1,
                docs: Mutex::new(docs),
                commits: Mutex::new(0),
                ran: Mutex::new(Vec::new()),
            }
        }

        fn visible(&self, caller: &ApiCaller, doc_id: u64) -> bool {
            caller.all_documents || doc_id == self.active_doc || caller.attached.contains(&doc_id)
        }
    }

    impl AiApiHost for FakeApiHost {
        fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
            let doc_id = params
                .get("document")
                .and_then(Value::as_u64)
                .unwrap_or(self.active_doc);
            match method {
                "documents.list" => {
                    let docs = self.docs.lock().unwrap();
                    let list: Vec<Value> = docs
                        .keys()
                        .filter(|&&id| self.visible(caller, id))
                        .map(|&id| json!({ "id": id }))
                        .collect();
                    Ok(json!({ "documents": list }))
                }
                "documents.get" => {
                    if !self.visible(caller, doc_id) {
                        return Err(ApiError::new(
                            api_errors::NOT_GRANTED,
                            "Document not attached.",
                        ));
                    }
                    let docs = self.docs.lock().unwrap();
                    let doc = docs
                        .get(&doc_id)
                        .ok_or_else(|| ApiError::new(api_errors::NOT_FOUND, "missing"))?;
                    Ok(json!({ "id": doc_id, "revision": doc.revision }))
                }
                "lines.list" => {
                    if !self.visible(caller, doc_id) {
                        return Err(ApiError::new(
                            api_errors::NOT_GRANTED,
                            "Document not attached.",
                        ));
                    }
                    let docs = self.docs.lock().unwrap();
                    let doc = docs.get(&doc_id).unwrap();
                    let lines: Vec<Value> = doc
                        .lines
                        .iter()
                        .map(|(id, text)| json!({ "id": id, "text": text }))
                        .collect();
                    Ok(json!({ "lines": lines }))
                }
                "lines.find" => {
                    let needle = params.get("text").and_then(Value::as_str).unwrap_or("");
                    let docs = self.docs.lock().unwrap();
                    let doc = docs.get(&doc_id).unwrap();
                    let found: Vec<Value> = doc
                        .lines
                        .iter()
                        .filter(|(_, text)| text.contains(needle))
                        .map(|(id, text)| json!({ "id": id, "text": text }))
                        .collect();
                    Ok(json!({ "total": found.len(), "lines": found }))
                }
                "document.apply" => {
                    let rev = params.get("revision").and_then(Value::as_u64).unwrap_or(0);
                    let mut docs = self.docs.lock().unwrap();
                    let doc = docs.get_mut(&doc_id).unwrap();
                    if rev != doc.revision {
                        return Err(ApiError::new(api_errors::CONFLICT, "Document changed."));
                    }
                    if let Some(edits) = params.get("edits").and_then(Value::as_array) {
                        for edit in edits {
                            let line_id = edit.get("line").and_then(Value::as_u64).unwrap_or(0);
                            if let Some(text) = edit
                                .get("fields")
                                .and_then(|f| f.get("text"))
                                .and_then(Value::as_str)
                                && let Some((_, slot)) =
                                    doc.lines.iter_mut().find(|(id, _)| *id == line_id)
                            {
                                *slot = text.to_owned();
                            }
                        }
                    }
                    doc.revision += 1;
                    *self.commits.lock().unwrap() += 1;
                    Ok(json!({ "revision": doc.revision }))
                }
                "commands.search" => {
                    let q = params.get("query").and_then(Value::as_str).unwrap_or("");
                    let mut out = Vec::new();
                    if q.to_ascii_lowercase().contains("save") {
                        out.push(json!({ "command": "GLOBAL_SAVE_SUBS" }));
                    }
                    Ok(json!({ "commands": out }))
                }
                "commands.run" => {
                    let cmd = params
                        .get("command")
                        .and_then(Value::as_str)
                        .unwrap_or("")
                        .to_owned();
                    self.ran.lock().unwrap().push(cmd);
                    Ok(json!({ "ok": true }))
                }
                "video.frame" => Ok(json!({
                    "frame": params.get("frame").cloned().unwrap_or(json!(0)),
                    "width": 64,
                    "height": 36,
                    "pngBase64": TINY_PNG_B64,
                })),
                _ => Err(ApiError::new(api_errors::NOT_FOUND, "unknown operation")),
            }
        }
    }

    fn text_of(result: &Value) -> String {
        result["content"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|c| c.get("text").and_then(Value::as_str))
            .collect::<Vec<_>>()
            .join("")
    }

    fn is_error(result: &Value) -> bool {
        result
            .get("isError")
            .and_then(Value::as_bool)
            .unwrap_or(false)
    }

    fn answer(
        tools: &AiTools,
        host: &FakeApiHost,
        caller: &ApiCaller,
        name: &str,
        args: Value,
    ) -> Value {
        let res = tools.call(host, caller, name, args);
        assert!(!is_error(&res), "unexpected error: {}", text_of(&res));
        serde_json::from_str(&text_of(&res)).expect("json text")
    }

    // parity: AiToolsTest.EveryToolCarriesItsOperationsReadOrWriteMarkFromHa1
    #[test]
    fn ai_tools_every_tool_carries_read_or_write_mark() {
        let tools = AiTools::new();
        let all = tools.list(true);
        let all_arr = all["tools"].as_array().unwrap();
        assert!(all_arr.len() >= 25);
        for spec in tools.specs() {
            let entry = all_arr
                .iter()
                .find(|t| t["name"] == json!(spec.name))
                .expect("tool listed");
            assert_eq!(entry["annotations"]["readOnlyHint"], json!(spec.read_only));
        }
        let offered = tools.list(false);
        let count = offered["tools"].as_array().unwrap().len();
        assert!((15..=25).contains(&count), "offered count={count}");
    }

    // parity: AiToolsTest.AScriptedAgentReadsEditsAndRunsACommandThroughTheTools
    #[test]
    fn ai_tools_scripted_agent_reads_edits_and_runs_command() {
        let host = FakeApiHost::new();
        let tools = AiTools::new();
        let caller = ApiCaller::new("ai", "Hikari AI", false);

        let docs = answer(&tools, &host, &caller, "documents_list", json!({}));
        assert_eq!(docs["documents"].as_array().unwrap().len(), 1);

        let found = answer(
            &tools,
            &host,
            &caller,
            "lines_find",
            json!({ "text": "Kenobi" }),
        );
        assert_eq!(found["total"], json!(1));
        let line_id = found["lines"][0]["id"].clone();
        let rev = answer(&tools, &host, &caller, "documents_get", json!({}))["revision"].clone();

        let applied = tools.call(
            &host,
            &caller,
            "document_apply",
            json!({
                "revision": rev,
                "name": "Finish the greeting",
                "edits": [{ "op": "set_line", "line": line_id, "fields": { "text": "Hello there, General Kenobi" } }]
            }),
        );
        assert!(!is_error(&applied));
        assert_eq!(
            host.docs.lock().unwrap()[&1].lines[2].1,
            "Hello there, General Kenobi"
        );
        assert_eq!(*host.commits.lock().unwrap(), 1);

        let stale = tools.call(
            &host,
            &caller,
            "document_apply",
            json!({ "revision": rev, "edits": [] }),
        );
        assert!(is_error(&stale));
        assert!(text_of(&stale).contains("documents_get"));
        assert_eq!(*host.commits.lock().unwrap(), 1);

        let cmds = answer(
            &tools,
            &host,
            &caller,
            "search_commands",
            json!({ "query": "save subs" }),
        );
        assert_eq!(cmds["commands"][0]["command"], json!("GLOBAL_SAVE_SUBS"));
        let _ = answer(
            &tools,
            &host,
            &caller,
            "run_command",
            json!({ "command": "GLOBAL_SAVE_SUBS" }),
        );
        assert_eq!(*host.ran.lock().unwrap(), vec!["GLOBAL_SAVE_SUBS"]);
    }

    // parity: AiToolsTest.SearchToolsOffersADeferredToolThatAnswersAnImage
    #[test]
    fn ai_tools_search_tools_offers_deferred_tool_returning_image() {
        let host = FakeApiHost::new();
        let tools = AiTools::new();
        let caller = ApiCaller::new("ai", "Hikari AI", false);

        let found = answer(
            &tools,
            &host,
            &caller,
            "search_tools",
            json!({ "query": "video frame" }),
        );
        assert_eq!(found["tools"][0]["name"], json!("video_frame"));

        let offered = tools.list(false);
        assert!(
            offered["tools"]
                .as_array()
                .unwrap()
                .iter()
                .any(|t| t["name"] == json!("video_frame"))
        );

        let frame = tools.call(
            &host,
            &caller,
            "video_frame",
            json!({ "frame": 4, "maxEdge": 64 }),
        );
        assert!(!is_error(&frame));
        let image = &frame["content"][1];
        assert_eq!(image["type"], json!("image"));
        assert_eq!(image["mimeType"], json!("image/png"));
        assert!(image["data"].as_str().unwrap().starts_with("iVBORw0KGgo"));
    }

    // parity: AiToolsTest.ToolsReachTheActiveDocumentAndTheAttachedOnesOnly
    #[test]
    fn ai_tools_reach_active_and_attached_documents_only() {
        let host = FakeApiHost::new();
        let tools = AiTools::new();
        let mut caller = ApiCaller::new("ai", "Hikari AI", false);

        let refused = tools.call(&host, &caller, "lines_list", json!({ "document": 2 }));
        assert!(is_error(&refused));
        assert!(text_of(&refused).contains("attach this one with @"));

        caller.attached = vec![2];
        let lines = answer(
            &tools,
            &host,
            &caller,
            "lines_list",
            json!({ "document": 2 }),
        );
        assert_eq!(lines["lines"][0]["text"], json!("other"));
        let docs = answer(&tools, &host, &caller, "documents_list", json!({}));
        assert_eq!(docs["documents"].as_array().unwrap().len(), 2);
    }

    // parity: AiToolsTest.AnUnknownToolAndBadArgumentsComeBackWordedForTheModel
    #[test]
    fn ai_tools_unknown_tool_and_bad_arguments_worded_for_model() {
        let host = FakeApiHost::new();
        let tools = AiTools::new();
        let caller = ApiCaller::new("ai", "Hikari AI", false);

        let unknown = tools.call(&host, &caller, "format_disk", json!({}));
        assert!(is_error(&unknown));
        assert_eq!(
            text_of(&unknown),
            "No tool is named \"format_disk\". search_tools finds more tools."
        );

        let bad = tools.call(&host, &caller, "lines_get", json!({ "ids": "three" }));
        assert!(is_error(&bad));
        assert!(text_of(&bad).contains("Check the tool's parameters"));
    }
}
