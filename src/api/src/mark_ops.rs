use hikari_document::{DocumentId, DocumentSession};
use hikari_seams::MarkColour;
use hikari_subtitle::LineId;
use serde_json::{Value, json};

use crate::host::ApiHost;
use crate::marks::RowMark;
use crate::operations::target;
use crate::registry::{ApiError, ApiResult, Caller, err, err_with, errors, fail_with};

const COLOURS: [(&str, MarkColour); 5] = [
    ("accent", MarkColour::Accent),
    ("warning", MarkColour::Warning),
    ("danger", MarkColour::Danger),
    ("success", MarkColour::Success),
    ("muted", MarkColour::Muted),
];

fn colour_name(colour: MarkColour) -> &'static str {
    COLOURS
        .iter()
        .find(|(_, c)| *c == colour)
        .map_or("accent", |(name, _)| name)
}

fn colour_of(name: &str) -> MarkColour {
    COLOURS
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(MarkColour::Accent, |(_, colour)| *colour)
}

fn mark_target<'a>(
    host: &'a ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> Result<(DocumentId, &'a DocumentSession), Box<ApiError>> {
    if !caller.is_plugin() {
        return Err(err_with(
            errors::NOT_GRANTED,
            "Only plugins mark Grid rows.",
            json!({}),
        ));
    }
    if host.marks.is_none() {
        return Err(err(errors::UNAVAILABLE, "Row marks are not available."));
    }
    target(host, caller, params)
}

pub(crate) fn op_marks_set(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let (id, session) = mark_target(host, caller, params)?;
    let mut marks = Vec::new();
    for (at, given) in params["marks"].as_array().into_iter().flatten().enumerate() {
        let line = LineId(given["line"].as_u64().unwrap_or(0));
        if session.document().line(line).is_none() {
            return fail_with(
                errors::NOT_FOUND,
                format!("No Line {} in the Document.", line.0),
                json!({ "line": line.0, "pointer": format!("/marks/{at}") }),
            );
        }
        marks.push(RowMark {
            line,
            colour: colour_of(given["colour"].as_str().unwrap_or_default()),
            tooltip: given["tooltip"].as_str().unwrap_or_default().to_owned(),
        });
    }
    let marked = marks.len();
    let held = host
        .marks
        .as_deref_mut()
        .is_some_and(|store| store.set(&caller.id, &caller.label, id, marks));
    if !held {
        return fail_with(
            errors::REFUSED,
            "A plugin marks at most 20000 Lines of a Document.",
            json!({ "reason": "too_many" }),
        );
    }
    Ok(json!({ "document": id.0, "marked": marked }))
}

pub(crate) fn op_marks_clear(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let (id, _) = mark_target(host, caller, params)?;
    let lines: Vec<LineId> = params
        .get("lines")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_u64)
        .map(LineId)
        .collect();
    if let Some(store) = host.marks.as_deref_mut() {
        store.clear(&caller.id, id, &lines);
    }
    Ok(json!({ "document": id.0 }))
}

pub(crate) fn op_marks_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let (id, session) = mark_target(host, caller, params)?;
    let marks: Vec<Value> = host
        .marks
        .as_deref()
        .into_iter()
        .flat_map(|store| store.of(&caller.id, id))
        .filter(|mark| session.document().line(mark.line).is_some())
        .map(|mark| {
            json!({
                "line": mark.line.0,
                "colour": colour_name(mark.colour),
                "tooltip": mark.tooltip,
            })
        })
        .collect();
    Ok(json!({ "document": id.0, "marks": marks }))
}
