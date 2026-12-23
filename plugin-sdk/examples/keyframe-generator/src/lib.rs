use hikari_plugin_api::{HikariPlugin, InitContext, Value, call, export_plugin, json};

fn snap_to_nearest(ms: i64, keyframes: &[i64], threshold: i64) -> i64 {
    let mut best = ms;
    let mut best_dist = threshold + 1;
    for &kf in keyframes {
        let dist = (kf - ms).abs();
        if dist <= threshold && dist < best_dist {
            best = kf;
            best_dist = dist;
        }
    }
    best
}

pub struct KeyframeGeneratorPlugin;

impl HikariPlugin for KeyframeGeneratorPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["snap-keyframes".to_owned()])
    }

    fn run_command(id: &str, args: Value, _context: Value) -> Result<Value, String> {
        if id != "snap-keyframes" {
            return Err(format!("unknown command {id}"));
        }
        let threshold = args
            .get("threshold_ms")
            .and_then(Value::as_i64)
            .unwrap_or(200);
        let keyframes: Vec<i64> = args
            .get("keyframes_ms")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_i64).collect())
            .unwrap_or_else(|| vec![0, 1000, 3000, 5000]);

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
            let start = line.get("start").and_then(Value::as_i64).unwrap_or(0);
            let end = line.get("end").and_then(Value::as_i64).unwrap_or(0);
            let new_start = snap_to_nearest(start, &keyframes, threshold);
            let new_end = snap_to_nearest(end, &keyframes, threshold);
            if (new_start != start || new_end != end) && new_end > new_start {
                edits.push(json!({
                    "op": "set_line",
                    "line": line_id,
                    "fields": { "start": new_start, "end": new_end }
                }));
            }
        }
        let snapped = edits.len();
        if !edits.is_empty() {
            call(
                "document.apply",
                json!({ "revision": revision, "name": "Snap to keyframes", "edits": edits }),
            )
            .map_err(|e| e.message)?;
        }
        Ok(json!({ "snapped": snapped }))
    }
}

export_plugin!(KeyframeGeneratorPlugin);
