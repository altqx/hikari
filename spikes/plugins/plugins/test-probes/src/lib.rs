use hikari_plugin_api::{
    Guest, WidgetTreeBuilder, call_json, export_wit_plugin, subscribe, types, ui,
};
use serde_json::{Value, json};
use std::cell::RefCell;

thread_local! {
    static SEEN: RefCell<Option<String>> = const { RefCell::new(None) };
}

fn build_widget_probe(mode: &str) -> Result<ui::WidgetTree, String> {
    let mut b = WidgetTreeBuilder::new();
    match mode {
        "ok_2000" | "over_nodes" => {
            let count = if mode == "ok_2000" { 1999 } else { 2000 };
            let mut children = Vec::with_capacity(count);
            for i in 0..count {
                let id = format!("l{i}");
                children.push(b.push(
                    Some(&id),
                    ui::WidgetKind::Label(ui::LabelWidget {
                        text: id.clone(),
                        style: None,
                        wrap: false,
                    }),
                ));
            }
            let root = b.push(Some("root"), ui::WidgetKind::Column(children));
            Ok(b.finish(root))
        }
        "ok_depth" | "over_depth" => {
            let depth = if mode == "ok_depth" { 24 } else { 25 };
            let mut current = b.push(
                Some("leaf"),
                ui::WidgetKind::Label(ui::LabelWidget {
                    text: "leaf".into(),
                    style: None,
                    wrap: false,
                }),
            );
            for d in 1..depth {
                let id = format!("c{d}");
                current = b.push(Some(&id), ui::WidgetKind::Column(vec![current]));
            }
            Ok(b.finish(current))
        }
        "ok_rows" | "over_rows" => {
            let count = if mode == "ok_rows" { 20_000 } else { 20_001 };
            let rows = (0..count)
                .map(|i| ui::ListRow {
                    id: format!("r{i}"),
                    text: format!("row {i}"),
                    detail: None,
                    icon: None,
                })
                .collect();
            let root = b.push(
                Some("list"),
                ui::WidgetKind::List(ui::ListWidget {
                    rows,
                    selected: None,
                    height: Some(200),
                }),
            );
            Ok(b.finish(root))
        }
        "ok_draw" | "over_draw" => {
            let count = if mode == "ok_draw" { 10_000 } else { 10_001 };
            let draw = (0..count)
                .map(|i| {
                    ui::DrawOp::Rect(ui::RectOp {
                        x: i as f64,
                        y: 0.0,
                        w: 1.0,
                        h: 1.0,
                        fill: Some("#fff".into()),
                        stroke: None,
                        width: None,
                        radius: None,
                    })
                })
                .collect();
            let root = b.push(
                Some("canvas"),
                ui::WidgetKind::Canvas(ui::CanvasWidget {
                    height: 100,
                    width: Some(100),
                    draw,
                    name: "probe".into(),
                    description: None,
                    hover: false,
                }),
            );
            Ok(b.finish(root))
        }
        "cycle" => {
            let a = b.push(Some("a"), ui::WidgetKind::Column(vec![1]));
            let _b = b.push(Some("b"), ui::WidgetKind::Column(vec![a]));
            Ok(b.finish(a))
        }
        "dup_id" => {
            let a = b.push(
                Some("dup"),
                ui::WidgetKind::Label(ui::LabelWidget {
                    text: "a".into(),
                    style: None,
                    wrap: false,
                }),
            );
            let c = b.push(
                Some("dup"),
                ui::WidgetKind::Label(ui::LabelWidget {
                    text: "b".into(),
                    style: None,
                    wrap: false,
                }),
            );
            let root = b.push(Some("root"), ui::WidgetKind::Row(vec![a, c]));
            Ok(b.finish(root))
        }
        "bad_choice" => {
            let options = (0..5)
                .map(|i| ui::OptionItem {
                    value: format!("{i}"),
                    label: format!("Opt {i}"),
                })
                .collect();
            let root = b.push(
                Some("c"),
                ui::WidgetKind::Choice(ui::SelectWidget {
                    options,
                    value: None,
                    label: None,
                }),
            );
            Ok(b.finish(root))
        }
        other => Err(format!("unknown widget probe mode: {other}")),
    }
}

struct ProbesPlugin;

impl Guest for ProbesPlugin {
    fn init(_ctx: types::InitContext) -> Result<Vec<String>, String> {
        subscribe("document.changed")?;
        Ok(vec![
            "greet".into(),
            "shout".into(),
            "ask".into(),
            "pick".into(),
            "seen".into(),
            "spin".into(),
            "oom".into(),
            "probe_wasi".into(),
            "render_widgets".into(),
            "ping".into(),
            "api_ping".into(),
        ])
    }

    fn run_command(id: String, args_json: String, _ctx: String) -> Result<String, String> {
        let args: Value = serde_json::from_str(&args_json).unwrap_or(Value::Null);
        match id.as_str() {
            "greet" => {
                let name = args.get("name").and_then(Value::as_str).unwrap_or("you");
                Ok(json!({ "hello": name }).to_string())
            }
            "shout" => {
                let listed = call_json("lines.list", &json!({})).map_err(|e| e.code)?;
                let revision = listed.get("revision").and_then(Value::as_u64).unwrap_or(0);
                let lines = listed
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut edits = Vec::with_capacity(lines.len());
                for line in lines {
                    let Some(line_id) = line.get("id").and_then(Value::as_u64) else {
                        continue;
                    };
                    let text = line.get("text").and_then(Value::as_str).unwrap_or("");
                    edits.push(json!({
                        "op": "set_line",
                        "line": line_id,
                        "fields": { "text": text.to_uppercase() }
                    }));
                }
                call_json(
                    "document.apply",
                    &json!({ "revision": revision, "name": "Shout", "edits": edits }),
                )
                .map_err(|e| e.code)?;
                Ok("null".into())
            }
            "ask" => ui::input_box(r#"{"title":"Name"}"#),
            "pick" => ui::quick_pick(
                r#"{"title":"Colour","items":[{"id":"red","label":"Red"},{"id":"blue","label":"Blue"}]}"#,
            ),
            "seen" => {
                let val = SEEN.with(|s| s.borrow().clone());
                Ok(serde_json::to_string(&val).unwrap_or_else(|_| "null".into()))
            }
            "spin" => {
                let mut x = 0u64;
                loop {
                    x = std::hint::black_box(x.wrapping_add(1));
                }
            }
            "oom" => {
                let mut chunks: Vec<Vec<u8>> = Vec::new();
                loop {
                    let mut chunk = vec![0u8; 1024 * 1024];
                    for byte in chunk.iter_mut().step_by(4096) {
                        *byte = 0xA5;
                    }
                    chunks.push(std::hint::black_box(chunk));
                }
            }
            "probe_wasi" => {
                let fs_passwd_denied = std::fs::read("/etc/passwd").is_err();
                let fs_cwd_denied = std::fs::read_dir(".").is_err();
                let env_home_denied = std::env::var("HOME").is_err();
                let env_path_denied = std::env::var("PATH").is_err();
                let net_denied = std::net::TcpStream::connect("127.0.0.1:80").is_err();
                Ok(json!({
                    "fs_passwd_denied": fs_passwd_denied,
                    "fs_cwd_denied": fs_cwd_denied,
                    "env_home_denied": env_home_denied,
                    "env_path_denied": env_path_denied,
                    "net_denied": net_denied,
                })
                .to_string())
            }
            "render_widgets" => {
                let mode = args
                    .get("mode")
                    .and_then(Value::as_str)
                    .unwrap_or("ok_2000");
                let tree = build_widget_probe(mode)?;
                ui::panel_render("probe", &tree)?;
                Ok(json!({ "rendered": mode }).to_string())
            }
            "ping" => Ok(r#""pong""#.into()),
            "api_ping" => {
                let res = call_json("documents.list", &json!({})).map_err(|e| e.code)?;
                Ok(res.to_string())
            }
            other => Err(format!("unknown command: {other}")),
        }
    }

    fn on_event(name: String, data_json: String) -> Result<(), String> {
        if name == "document.changed"
            && let Ok(val) = serde_json::from_str::<Value>(&data_json)
            && let Some(step) = val.get("step").and_then(Value::as_str)
        {
            SEEN.with(|s| *s.borrow_mut() = Some(step.to_owned()));
        }
        Ok(())
    }

    fn on_timer(_id: u64, _last: bool) -> Result<(), String> {
        Ok(())
    }

    fn provide_completion(request_json: String) -> Result<Option<String>, String> {
        let req: Value = serde_json::from_str(&request_json).map_err(|e| e.to_string())?;
        let offset = req.get("offset").and_then(Value::as_u64).unwrap_or(1);
        let items = json!([{
            "label": "\\fad",
            "insert": "\\fad(200,200)",
            "from": offset.saturating_sub(1),
            "to": offset,
        }]);
        Ok(Some(items.to_string()))
    }

    fn provide_hover(_req: String) -> Result<Option<String>, String> {
        Ok(None)
    }

    fn export_format(
        id: String,
        snapshot_json: String,
        _opts: String,
    ) -> Result<Vec<u8>, String> {
        if id != "cues" {
            return Err(format!("unsupported export: {id}"));
        }
        let doc: Value = serde_json::from_str(&snapshot_json).map_err(|e| e.to_string())?;
        let lines = doc
            .get("lines")
            .and_then(Value::as_array)
            .ok_or_else(|| "snapshot missing lines".to_owned())?;
        let mut out = String::new();
        for line in lines {
            let start = line.get("start").and_then(Value::as_i64).unwrap_or(0);
            let end = line.get("end").and_then(Value::as_i64).unwrap_or(0);
            let text = line.get("text").and_then(Value::as_str).unwrap_or("");
            out.push_str(&format!("{start}|{end}|{text}\n"));
        }
        Ok(out.into_bytes())
    }

    fn import_format(_id: String, _bytes: Vec<u8>, _filename: String) -> Result<String, String> {
        Err("unsupported import".into())
    }
}

#[cfg(target_arch = "wasm32")]
export_wit_plugin!(ProbesPlugin with_types_in hikari_plugin_api::wit);
