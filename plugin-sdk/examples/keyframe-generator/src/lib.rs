use hikari_plugin_api::{
    ApiError, DocumentLines, HikariPlugin, InitContext, Value, call, document_lines, export_plugin,
    json,
};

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

fn video_keyframes() -> Result<Vec<i64>, ApiError> {
    let mut times: Vec<i64> = Vec::new();
    loop {
        let from = times.iter().max().map_or(0, |last| last + 1);
        let page = call("video.keyframes", json!({ "from": from }))?;
        let known = times.len();
        let listed = page["keyframes"].as_array().into_iter().flatten();
        times.extend(listed.filter_map(|k| k["time"].as_i64()));
        let added = times.len() - known;
        let total = page["total"].as_u64().unwrap_or_default();
        if added == 0 || total <= added as u64 {
            return Ok(times);
        }
    }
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
            .map_or_else(video_keyframes, |a| {
                Ok(a.iter().filter_map(Value::as_i64).collect())
            })
            .map_err(|e| e.message)?;

        let DocumentLines { revision, lines } = document_lines().map_err(|e| e.message)?;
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
