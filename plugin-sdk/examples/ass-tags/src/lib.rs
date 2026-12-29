use std::ops::Range;

use hikari_plugin_api::{
    DocumentLines, HikariPlugin, InitContext, Value, call, document_lines, export_plugin, json,
};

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
    let mut rest = text;
    while let Some((shown, block)) = rest.split_once('{')
        && let Some((_, after)) = block.split_once('}')
    {
        out.push_str(shown);
        rest = after;
    }
    out.push_str(rest);
    out
}

fn byte_at_utf16(text: &str, offset: usize) -> Option<usize> {
    let mut units = 0;
    for (at, ch) in text.char_indices() {
        units += ch.len_utf16();
        if units > offset {
            return Some(at);
        }
    }
    None
}

fn tag_at(text: &str, at: usize) -> Option<Range<usize>> {
    let start = if text[at..].starts_with('\\') {
        at
    } else {
        text[..at].rfind('\\')?
    };
    let name = &text[start + 1..];
    let end = start + 1 + name.find(['\\', '}']).unwrap_or(name.len());
    (at < end).then_some(start..end)
}

fn describe_tag(tag: &str) -> Option<&'static str> {
    TAGS.iter()
        .find(|(name, _, _)| {
            tag.strip_prefix(name)
                .is_some_and(|value| !value.starts_with(|next: char| next.is_ascii_alphabetic()))
        })
        .map(|(_, _, detail)| *detail)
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
        let DocumentLines { revision, lines } = document_lines().map_err(|e| e.message)?;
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
        let offset = request.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
        let Some(tag) = byte_at_utf16(text, offset).and_then(|at| tag_at(text, at)) else {
            return Ok(None);
        };
        let from = text[..tag.start].encode_utf16().count();
        let to = from + text[tag.clone()].encode_utf16().count();
        let detail = describe_tag(&text[tag]);
        Ok(detail.map(|detail| json!({ "text": detail, "from": from, "to": to })))
    }
}

export_plugin!(AssTagsPlugin);
