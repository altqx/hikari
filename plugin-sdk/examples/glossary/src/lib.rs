use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, export_plugin, json};

pub struct GlossaryPlugin;

impl HikariPlugin for GlossaryPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["check-terms".to_owned()])
    }

    fn run_command(id: &str, args: Value, _context: Value) -> Result<Value, String> {
        if id != "check-terms" {
            return Err(format!("unknown command {id}"));
        }
        let terms: Vec<(String, String)> = args
            .get("terms")
            .and_then(Value::as_array)
            .map(|arr| {
                arr.iter()
                    .filter_map(|t| {
                        Some((
                            t.get("wrong")?.as_str()?.to_owned(),
                            t.get("right")?.as_str()?.to_owned(),
                        ))
                    })
                    .collect()
            })
            .unwrap_or_else(|| vec![("Hikari Sub".to_owned(), "HikariSub".to_owned())]);

        let listed = call("lines.list", json!({})).map_err(|e| e.message)?;
        let lines = listed
            .get("lines")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut findings = Vec::new();
        for line in &lines {
            let Some(line_id) = line.get("id").and_then(Value::as_u64) else {
                continue;
            };
            let text = line.get("text").and_then(Value::as_str).unwrap_or("");
            for (wrong, right) in &terms {
                if let Some(at) = text.find(wrong.as_str()).filter(|_| !wrong.is_empty()) {
                    let from = text[..at].encode_utf16().count();
                    findings.push(json!({
                        "line": line_id,
                        "from": from,
                        "to": from + wrong.encode_utf16().count(),
                        "severity": "warning",
                        "message": format!("Use '{right}' instead of '{wrong}'"),
                    }));
                }
            }
        }
        let count = findings.len();
        call(
            "problems.set",
            json!({ "revision": listed["revision"], "set": "glossary", "problems": findings }),
        )
        .map_err(|e| e.message)?;
        Ok(json!({ "matches": count }))
    }
}

export_plugin!(GlossaryPlugin);
