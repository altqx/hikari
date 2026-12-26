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
            "audio_silence_segments",
            "audio.silence_segments",
            "Detect speech and silence segments in audio",
            true,
            true,
        ),
        (
            "timing_snap_to_keyframes",
            "timing.snap_to_keyframes",
            "Snap subtitle lines to nearby video keyframes",
            false,
            true,
        ),
        (
            "timing_fix_overlaps",
            "timing.fix_overlaps",
            "Resolve unintentional subtitle dialogue overlaps",
            false,
            true,
        ),
        (
            "timing_apply_lead",
            "timing.apply_lead",
            "Apply lead-in, lead-out, minimum gap, or shift to subtitle lines",
            false,
            true,
        ),
        (
            "align_run",
            "align.run",
            "Run external forced alignment on subtitle lines",
            false,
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
            "List available system, project, and attached fonts",
            true,
            true,
        ),
        (
            "fonts_audit",
            "fonts.audit",
            "Audit document fonts for missing families, glyphs, faux styles, and unused attachments",
            true,
            true,
        ),
        (
            "fonts_check_coverage",
            "fonts.check_coverage",
            "Check font glyph coverage for text or scripts",
            true,
            true,
        ),
        (
            "fonts_search",
            "fonts.search",
            "Search available fonts by name, script coverage, and traits",
            true,
            true,
        ),
        (
            "fonts_collect",
            "fonts.collect",
            "Collect required fonts into a confined workspace font folder",
            false,
            true,
        ),
        (
            "fonts_attach",
            "fonts.attach",
            "Attach or prune embedded fonts on the active document",
            false,
            true,
        ),
        (
            "qc_audit",
            "qc.audit",
            "Run deterministic subtitle quality checks (CPS, CPL, lines, duration, overlaps, tags, styles, positioning, duplicates)",
            true,
            true,
        ),
        (
            "spelling_check",
            "spelling.check",
            "Check subtitle lines for spelling errors with tag-stripped offsets and ranked suggestions",
            true,
            true,
        ),
        (
            "grammar_check",
            "grammar.check",
            "Check subtitle lines for grammar issues with tag-stripped offsets, rule IDs, and suggestions",
            true,
            true,
        ),
        (
            "japanese_tokenize",
            "japanese.tokenize",
            "Tokenize Japanese text or lines via MeCab into readings, lemmas, POS, furigana, and karaoke syllables",
            true,
            true,
        ),
        (
            "document_compare",
            "document.compare",
            "Semantically compare a subtitle document against another open tab or confined workspace file",
            true,
            true,
        ),
        (
            "visual_sample_frame_color",
            "visual.sample_frame_color",
            "Sample exact sRGB, ASS color, and WCAG contrast from a video frame pixel or rectangle",
            true,
            true,
        ),
        (
            "visual_measure_text_bbox",
            "visual.measure_text_bbox",
            "Measure rendered subtitle bounding box, overflow, and collisions offscreen at script resolution",
            true,
            true,
        ),
        (
            "visual_solve_perspective",
            "visual.solve_perspective",
            "Solve exact ASS perspective override tags from a 4-point target quad",
            true,
            true,
        ),
        (
            "motion_inspect",
            "motion.inspect",
            "Inspect attached motion tracks, frame ranges, channels, and stats",
            true,
            true,
        ),
        (
            "motion_apply_tracking",
            "motion.apply_tracking",
            "Apply 2D or 4-point perspective motion tracking to target lines atomically",
            false,
            true,
        ),
        (
            "node_trace_image",
            "node.trace_image",
            "Trace a confined workspace image into ASS vector drawings or a node graph",
            false,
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
        (
            "project_status",
            "project.status",
            "Read active project root, open tabs, and media/font associations",
            true,
            true,
        ),
        (
            "project_list_files",
            "project.list_files",
            "List files inside the confined project root",
            true,
            true,
        ),
        (
            "project_open_document",
            "project.open_document",
            "Switch to an open tab or open a confined subtitle file",
            false,
            true,
        ),
        (
            "document_resample",
            "document.resample",
            "Resample script resolution, borders, margins, drawings, and YCbCr matrix",
            false,
            true,
        ),
        (
            "document_export",
            "document.export",
            "Export active subtitle document to ASS, SRT, WebVTT, or SRV3",
            false,
            true,
        ),
        (
            "vcs_status",
            "vcs.status",
            "Read confined Git repository status, branch, and changed files",
            true,
            true,
        ),
        (
            "vcs_diff",
            "vcs.diff",
            "Read semantic ASS/HSS subtitle diff or bounded text diff",
            true,
            true,
        ),
        (
            "vcs_stage",
            "vcs.stage",
            "Stage confined project files for commit (always asks user)",
            false,
            true,
        ),
        (
            "vcs_commit",
            "vcs.commit",
            "Create a Git commit from staged files (always asks user)",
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
}
