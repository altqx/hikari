use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, export_plugin, json};

pub struct GitLineMarksPlugin;

impl HikariPlugin for GitLineMarksPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["refresh-marks".to_owned()])
    }

    fn run_command(id: &str, args: Value, _context: Value) -> Result<Value, String> {
        if id != "refresh-marks" {
            return Err(format!("unknown command {id}"));
        }
        let listed = call("lines.list", json!({})).map_err(|e| e.message)?;
        let lines = listed
            .get("lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let baseline: Vec<String> = args
            .get("baseline")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();

        let mut marks = Vec::new();
        for (idx, line) in lines.iter().enumerate() {
            let Some(line_id) = line.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let text = line.get("text").and_then(Value::as_str).unwrap_or("");
            let kind = match baseline.get(idx) {
                None => Some("added"),
                Some(old) if old != text => Some("changed"),
                Some(_) => None,
            };
            if let Some(k) = kind {
                marks.push(json!({
                    "line": line_id,
                    "kind": k,
                    "tooltip": format!("Git: {k}"),
                }));
            }
        }
        let count = marks.len();
        call("marks.set", json!({ "marks": marks })).map_err(|e| e.message)?;
        Ok(json!({ "marked": count }))
    }
}

export_plugin!(GitLineMarksPlugin);
