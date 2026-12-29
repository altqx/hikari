use std::collections::HashMap;
use std::path::Path;

use hikari_plugin_api::{
    ApiError, HikariPlugin, InitContext, Value, call, document_lines, export_plugin, json,
    serde_json,
};

enum Change {
    Added,
    Changed,
}

fn unique_places<'a>(texts: &[&'a str]) -> HashMap<&'a str, Option<usize>> {
    let mut places = HashMap::new();
    for (at, text) in texts.iter().enumerate() {
        places
            .entry(*text)
            .and_modify(|place| *place = None)
            .or_insert(Some(at));
    }
    places
}

fn longest_run_of_unique_matches(old: &[&str], new: &[&str]) -> Vec<(usize, usize)> {
    let old_places = unique_places(old);
    let new_places = unique_places(new);
    let mut shared: Vec<(usize, usize)> = new_places
        .iter()
        .filter_map(|(text, place)| Some((old_places.get(text).copied().flatten()?, (*place)?)))
        .collect();
    shared.sort_unstable_by_key(|(_, new_at)| *new_at);

    let mut ends: Vec<usize> = Vec::new();
    let mut before: Vec<Option<usize>> = Vec::new();
    for (at, (old_at, _)) in shared.iter().enumerate() {
        let length = ends.partition_point(|&end| shared[end].0 < *old_at);
        before.push(length.checked_sub(1).map(|shorter| ends[shorter]));
        match ends.get_mut(length) {
            Some(end) => *end = at,
            None => ends.push(at),
        }
    }
    let mut chain = Vec::new();
    let mut next = ends.last().copied();
    while let Some(at) = next {
        chain.push(shared[at]);
        next = before[at];
    }
    chain.reverse();
    chain
}

fn find_changes(old: &[&str], new: &[&str], first: usize, changes: &mut Vec<(usize, Change)>) {
    let head = old.iter().zip(new).take_while(|(a, b)| a == b).count();
    let (old, new, first) = (&old[head..], &new[head..], first + head);
    let ends = old.iter().rev().zip(new.iter().rev());
    let tail = ends.take_while(|(a, b)| a == b).count();
    let (old, new) = (&old[..old.len() - tail], &new[..new.len() - tail]);
    let anchors = longest_run_of_unique_matches(old, new);
    if anchors.is_empty() {
        changes.extend((0..new.len()).map(|at| {
            let change = if at < old.len() {
                Change::Changed
            } else {
                Change::Added
            };
            (first + at, change)
        }));
        return;
    }
    let (mut old_from, mut new_from) = (0, 0);
    for (old_to, new_to) in anchors.into_iter().chain([(old.len(), new.len())]) {
        find_changes(
            &old[old_from..old_to],
            &new[new_from..new_to],
            first + new_from,
            changes,
        );
        (old_from, new_from) = (old_to + 1, new_to + 1);
    }
}

fn event_text(row: &str) -> Option<&str> {
    let row = row.trim_start();
    if !row.starts_with("Dialogue") && !row.starts_with("Comment") {
        return None;
    }
    row.splitn(10, ',').nth(9).map(without_extradata_ids)
}

fn without_extradata_ids(text: &str) -> &str {
    text.strip_prefix("{=")
        .and_then(|rest| rest.split_once('}'))
        .filter(|(ids, _)| ids.chars().all(|c| c == '=' || c.is_ascii_digit()))
        .map_or(text, |(_, shown)| shown)
}

fn never_committed(error: &ApiError) -> bool {
    let data = error.data_json.as_deref().unwrap_or("null");
    let data: Value = serde_json::from_str(data).unwrap_or_default();
    matches!(data["reason"].as_str(), Some("no_file" | "no_ref"))
}

fn committed_texts() -> Result<Vec<String>, String> {
    let shown = match call("vcs.show", json!({ "ref": "HEAD" })) {
        Ok(shown) => shown,
        Err(error) if never_committed(&error) => return Ok(Vec::new()),
        Err(error) => return Err(error.message),
    };
    let extension = Path::new(shown["path"].as_str().unwrap_or("")).extension();
    let is_ass =
        extension.is_some_and(|e| e.eq_ignore_ascii_case("ass") || e.eq_ignore_ascii_case("ssa"));
    if !is_ass {
        return Err("Git line marks can compare only ASS files.".to_owned());
    }
    let text = shown["text"].as_str().unwrap_or("");
    Ok(text
        .lines()
        .filter_map(event_text)
        .map(str::to_owned)
        .collect())
}

pub struct GitLineMarksPlugin;

impl HikariPlugin for GitLineMarksPlugin {
    fn init(_ctx: InitContext) -> Result<Vec<String>, String> {
        Ok(vec!["refresh-marks".to_owned()])
    }

    fn run_command(id: &str, args: Value, _context: Value) -> Result<Value, String> {
        if id != "refresh-marks" {
            return Err(format!("unknown command {id}"));
        }
        let baseline: Vec<String> = match args.get("baseline").and_then(Value::as_array) {
            Some(texts) => texts
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            None => committed_texts()?,
        };
        let baseline: Vec<&str> = baseline.iter().map(|text| text.trim_ascii()).collect();
        let lines = document_lines().map_err(|e| e.message)?.lines;
        let texts: Vec<&str> = lines
            .iter()
            .map(|line| line["text"].as_str().unwrap_or("").trim_ascii())
            .collect();

        let mut changes = Vec::new();
        find_changes(&baseline, &texts, 0, &mut changes);
        let marks: Vec<Value> = changes
            .into_iter()
            .map(|(row, change)| {
                let (colour, tooltip) = match change {
                    Change::Added => ("success", "Git: added"),
                    Change::Changed => ("warning", "Git: changed"),
                };
                json!({ "line": lines[row]["id"], "colour": colour, "tooltip": tooltip })
            })
            .collect();
        let count = marks.len();
        call("marks.clear", json!({})).map_err(|e| e.message)?;
        if count > 0 {
            call("marks.set", json!({ "marks": marks })).map_err(|e| e.message)?;
        }
        Ok(json!({ "marked": count }))
    }
}

export_plugin!(GitLineMarksPlugin);
