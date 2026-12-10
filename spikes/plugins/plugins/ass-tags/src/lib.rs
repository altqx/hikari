pub mod tags;

#[cfg(target_arch = "wasm32")]
mod guest {
use super::tags;
use hikari_plugin_api::{Guest, call_json, export_wit_plugin, t, types};
use serde::Deserialize;
use serde_json::{Value, json};
use std::collections::HashSet;

#[derive(Deserialize)]
struct ProviderRequest {
    text: String,
    offset: usize,
    #[serde(default)]
    document: Option<Value>,
}

fn style_fonts(document: Option<&Value>) -> Vec<String> {
    let params = match document {
        Some(doc) => json!({ "document": doc }),
        None => json!({}),
    };
    let Ok(listed) = call_json("styles.list", &params) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    if let Some(styles) = listed.get("styles").and_then(Value::as_array) {
        for style in styles {
            if let Some(font) = style.get("fontname").and_then(Value::as_str)
                && !font.is_empty()
                && seen.insert(font.to_owned())
            {
                out.push(font.to_owned());
            }
        }
    }
    out
}

struct AssTagsPlugin;

impl Guest for AssTagsPlugin {
    fn init(_ctx: types::InitContext) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn run_command(_id: String, _args: String, _ctx: String) -> Result<String, String> {
        Err("unknown command".into())
    }

    fn on_event(_name: String, _data: String) -> Result<(), String> {
        Ok(())
    }

    fn on_timer(_id: u64, _last: bool) -> Result<(), String> {
        Ok(())
    }

    fn provide_completion(request_json: String) -> Result<Option<String>, String> {
        let req: ProviderRequest =
            serde_json::from_str(&request_json).map_err(|e| e.to_string())?;
        let items = tags::complete(&req.text, req.offset, &t, || {
            style_fonts(req.document.as_ref())
        });
        match items {
            Some(list) => serde_json::to_string(&list)
                .map(Some)
                .map_err(|e| e.to_string()),
            None => Ok(None),
        }
    }

    fn provide_hover(request_json: String) -> Result<Option<String>, String> {
        let req: ProviderRequest =
            serde_json::from_str(&request_json).map_err(|e| e.to_string())?;
        match tags::hover(&req.text, req.offset, &t) {
            Some(info) => serde_json::to_string(&info)
                .map(Some)
                .map_err(|e| e.to_string()),
            None => Ok(None),
        }
    }

    fn export_format(_id: String, _snapshot: String, _opts: String) -> Result<Vec<u8>, String> {
        Err("unsupported export".into())
    }

    fn import_format(_id: String, _bytes: Vec<u8>, _filename: String) -> Result<String, String> {
        Err("unsupported import".into())
    }
}

export_wit_plugin!(AssTagsPlugin with_types_in hikari_plugin_api::wit);
}
