use hikari_plugin_api::{
    ApiError, HikariPlugin, InitContext, Value, call, events, export_plugin, json, notify_info,
};

const PANEL: &str = "summary";

struct FirstPlugin;

impl HikariPlugin for FirstPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        events::subscribe("panel.event")?;
        events::subscribe("document.changed")?;
        Ok(vec!["count".to_owned(), "unbreak".to_owned()])
    }

    fn run_command(id: &str, _args: Value, context: Value) -> Result<Value, String> {
        match id {
            "count" => count(&context),
            "unbreak" => unbreak(),
            _ => Err(format!("unknown command {id}")),
        }
    }

    fn on_event(name: &str, data: Value) -> Result<(), String> {
        if name == "panel.event" && data["kind"] == "click" && data["widget"] == "unbreak" {
            unbreak()?;
        }
        draw()
    }
}

fn count(context: &Value) -> Result<Value, String> {
    let file = call("documents.get", json!({})).map_err(text)?;
    let lines = &file["lineCount"];
    if context["via"] != "ai" {
        let title = file["title"].as_str().unwrap_or_default();
        notify_info(true, &format!("{title} has {lines} lines."));
    }
    Ok(json!({ "lineCount": lines }))
}

fn unbreak() -> Result<Value, String> {
    let selection = call("selection.get", json!({})).map_err(text)?;
    let selected = selection["selected"].as_array().cloned();
    let mut edits = Vec::new();
    let mut revision = Value::Null;
    for ids in selected.unwrap_or_default().chunks(5000) {
        let found = call("lines.get", json!({ "ids": ids, "fields": ["text"] })).map_err(text)?;
        for line in found["lines"].as_array().into_iter().flatten() {
            let broken = line["text"].as_str().unwrap_or_default();
            if broken.contains("\\N") {
                let fields = json!({ "text": broken.replace("\\N", " ") });
                edits.push(json!({ "op": "set_line", "line": line["id"], "fields": fields }));
            }
        }
        if revision.is_null() {
            revision = found["revision"].clone();
        }
    }
    if edits.is_empty() {
        notify_info(true, "The selected lines have no line breaks.");
        return Ok(json!({ "joined": 0 }));
    }
    let joined = edits.len();
    let change = json!({ "name": "Join line breaks", "revision": revision, "edits": edits });
    call("document.apply", change).map_err(text)?;
    Ok(json!({ "joined": joined }))
}

fn draw() -> Result<(), String> {
    let file = call("documents.get", json!({})).map_err(text)?;
    let tree = json!({ "kind": "column", "children": [
        { "kind": "label", "style": "heading", "text": format!("{} lines", file["lineCount"]) },
        { "kind": "button", "id": "unbreak", "text": "Join line breaks", "style": "primary" },
    ]});
    call("panels.render", json!({ "panel": PANEL, "tree": tree })).map_err(text)?;
    Ok(())
}

fn text(error: ApiError) -> String {
    error.message
}

export_plugin!(FirstPlugin);
