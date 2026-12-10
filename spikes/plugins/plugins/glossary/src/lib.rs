pub mod check;

#[cfg(target_arch = "wasm32")]
mod guest {
use super::check::{self, LineInput, Rule};
use hikari_plugin_api::{Guest, call_json, export_wit_plugin, setting, subscribe, t, types};
use serde_json::{Value, json};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

const MOST: usize = 20_000;
const PAGE: usize = 5_000;

thread_local! {
    static CHECKED: RefCell<HashMap<u64, u64>> = RefCell::new(HashMap::new());
}

fn read_settings() -> (Vec<Rule>, bool, String) {
    let terms = setting("terms")
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let match_case = setting("match-case")
        .and_then(|v| v.as_bool())
        .unwrap_or(false);
    let severity = setting("severity")
        .and_then(|v| v.as_str().map(str::to_owned))
        .filter(|s| matches!(s.as_str(), "error" | "warning" | "info" | "hint"))
        .unwrap_or_else(|| "warning".into());
    (check::rules(&terms), match_case, severity)
}

fn read_lines(document: u64) -> Option<(Vec<LineInput>, u64)> {
    let mut lines = Vec::new();
    let mut offset = 0usize;
    let mut revision: Option<u64> = None;
    loop {
        let page = call_json(
            "lines.list",
            &json!({
                "document": document,
                "offset": offset,
                "limit": PAGE,
                "fields": ["text", "comment"]
            }),
        )
        .ok()?;
        let page_rev = page.get("revision").and_then(Value::as_u64)?;
        if let Some(prev) = revision
            && prev != page_rev
        {
            return None;
        }
        revision = Some(page_rev);
        let batch = page.get("lines").and_then(Value::as_array)?;
        for item in batch {
            if let Ok(line) = serde_json::from_value::<LineInput>(item.clone()) {
                lines.push(line);
            }
        }
        if batch.len() < PAGE {
            return Some((lines, page_rev));
        }
        offset += PAGE;
    }
}

fn check_document(document: u64) {
    let (rules, match_case, severity) = read_settings();
    if rules.is_empty() {
        let _ = call_json("problems.clear", &json!({ "document": document }));
        CHECKED.with(|c| c.borrow_mut().remove(&document));
        return;
    }
    let Some((lines, revision)) = read_lines(document) else {
        return;
    };
    let already = CHECKED.with(|c| c.borrow().get(&document).copied() == Some(revision));
    if already {
        return;
    }
    let found = check::problems(&lines, &rules, match_case, &severity, &t, MOST);
    let ok = call_json(
        "problems.set",
        &json!({ "document": document, "revision": revision, "problems": found }),
    )
    .is_ok();
    CHECKED.with(|c| {
        if ok {
            c.borrow_mut().insert(document, revision);
        } else {
            c.borrow_mut().remove(&document);
        }
    });
}

fn check_all() {
    CHECKED.with(|c| c.borrow_mut().clear());
    let Ok(listed) = call_json("documents.list", &json!({})) else {
        return;
    };
    if let Some(docs) = listed.get("documents").and_then(Value::as_array) {
        for d in docs {
            if let Some(id) = d.get("document").and_then(Value::as_u64) {
                check_document(id);
            }
        }
    }
}

struct GlossaryPlugin;

impl Guest for GlossaryPlugin {
    fn init(_ctx: types::InitContext) -> Result<Vec<String>, String> {
        subscribe("document.changed")?;
        subscribe("documents.changed")?;
        subscribe("plugin_settings.changed")?;
        check_all();
        Ok(vec!["check".into()])
    }

    fn run_command(id: String, _args: String, _ctx: String) -> Result<String, String> {
        if id == "check" {
            check_all();
            return Ok("null".into());
        }
        Err(format!("unknown command: {id}"))
    }

    fn on_event(name: String, data_json: String) -> Result<(), String> {
        let data: Value = serde_json::from_str(&data_json).unwrap_or(Value::Null);
        match name.as_str() {
            "document.changed" => {
                if let Some(doc) = data.get("document").and_then(Value::as_u64) {
                    check_document(doc);
                }
            }
            "documents.changed" => {
                let mut open = HashSet::new();
                if let Some(docs) = data.get("documents").and_then(Value::as_array) {
                    for v in docs {
                        if let Some(id) = v.as_u64() {
                            open.insert(id);
                            let unseen = CHECKED.with(|c| !c.borrow().contains_key(&id));
                            if unseen {
                                check_document(id);
                            }
                        }
                    }
                }
                CHECKED.with(|c| c.borrow_mut().retain(|id, _| open.contains(id)));
            }
            "plugin_settings.changed" => check_all(),
            _ => {}
        }
        Ok(())
    }

    fn on_timer(_id: u64, _last: bool) -> Result<(), String> {
        Ok(())
    }

    fn provide_completion(_req: String) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn provide_hover(_req: String) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn export_format(_id: String, _snapshot: String, _opts: String) -> Result<Vec<u8>, String> {
        Err("unsupported export".into())
    }

    fn import_format(_id: String, _bytes: Vec<u8>, _filename: String) -> Result<String, String> {
        Err("unsupported import".into())
    }
}

export_wit_plugin!(GlossaryPlugin with_types_in hikari_plugin_api::wit);
}
