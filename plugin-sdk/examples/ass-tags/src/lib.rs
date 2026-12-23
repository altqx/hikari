use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, export_plugin, json};

const TAGS: &[(&str, &str, &str)] = &[
    ("\\fad", "\\fad(100,100)", "Fade in and out (ms)"),
    ("\\pos", "\\pos(640,360)", "Absolute position (x, y)"),
    ("\\an", "\\an8", "Numpad alignment (1..9)"),
    ("\\blur", "\\blur1.5", "Gaussian edge blur"),
    ("\\bord", "\\bord2", "Outline border width"),
    ("\\shad", "\\shad1", "Drop shadow depth"),
    ("\\fs", "\\fs48", "Font size"),
    ("\\c", "\\c&HFFFFFF&", "Primary fill colour"),
    ("\\alpha", "\\alpha&H80&", "Overall alpha transparency"),
    ("\\move", "\\move(0,0,100,100)", "Linear movement"),
];

fn strip_ass_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut depth = 0usize;
    for ch in text.chars() {
        match ch {
            '{' => depth += 1,
            '}' if depth > 0 => depth -= 1,
            _ if depth == 0 => out.push(ch),
            _ => {}
        }
    }
    out
}

pub struct AssTagsPlugin;

impl HikariPlugin for AssTagsPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["strip-tags".to_owned()])
    }

    fn run_command(id: &str, _args: Value, _context: Value) -> Result<Value, String> {
        if id != "strip-tags" {
            return Err(format!("unknown command {id}"));
        }
        let listed = call("lines.list", json!({})).map_err(|e| e.message)?;
        let revision = listed.get("revision").and_then(Value::as_u64).unwrap_or(1);
        let lines = listed
            .get("lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut edits = Vec::new();
        for line in &lines {
            let Some(line_id) = line.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let text = line.get("text").and_then(Value::as_str).unwrap_or("");
            let stripped = strip_ass_tags(text);
            if stripped != text {
                edits.push(json!({
                    "op": "set_line",
                    "line": line_id,
                    "fields": { "text": stripped }
                }));
            }
        }
        let changed = edits.len();
        if !edits.is_empty() {
            call(
                "document.apply",
                json!({ "revision": revision, "name": "Strip override tags", "edits": edits }),
            )
            .map_err(|e| e.message)?;
        }
        Ok(json!({ "stripped": changed }))
    }

    fn provide_completion(request: Value) -> Result<Option<Value>, String> {
        let text = request.get("text").and_then(Value::as_str).unwrap_or("");
        let caret = request.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        let typed: Vec<u16> = text.encode_utf16().take(caret).collect();
        let typed = String::from_utf16_lossy(&typed);
        let Some(tag_start) = typed.rfind('\\') else {
            return Ok(None);
        };
        let prefix = &typed[tag_start..];
        let from = typed[..tag_start].encode_utf16().count();
        let items: Vec<Value> = TAGS
            .iter()
            .filter(|(name, _, _)| name.starts_with(prefix))
            .map(|(name, insert, detail)| {
                json!({
                    "label": name,
                    "insert": insert,
                    "detail": detail,
                    "from": from,
                    "to": caret,
                })
            })
            .collect();
        Ok(Some(json!({ "items": items })))
    }

    fn provide_hover(request: Value) -> Result<Option<Value>, String> {
        let text = request.get("text").and_then(Value::as_str).unwrap_or("");
        for (name, _, detail) in TAGS {
            if text.contains(name) {
                return Ok(Some(json!({ "text": detail })));
            }
        }
        Ok(None)
    }
}

export_plugin!(AssTagsPlugin);
