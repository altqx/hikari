use hikari_document::DocumentId;
use hikari_seams::RegexEngine;
use hikari_subtitle::{
    Line, LineId, SectionKind, StyleValues, SubtitleFormat, decode_styles, style_raw_fields,
};
use hikari_tools::wx_regex::compile_wx_regex;
use serde_json::{Map, Value, json};

use crate::host::{ApiHost, DocumentHost};
use crate::operations::{can_see_document, resolve_document};
use crate::registry::{ApiError, ApiResult, Caller, err_with, errors, fail, fail_with};

fn format_name(format: SubtitleFormat) -> &'static str {
    match format {
        SubtitleFormat::Ass => "ass",
        SubtitleFormat::Srt => "srt",
        SubtitleFormat::TmPlayer => "tmplayer",
        SubtitleFormat::MicroDvd => "microdvd",
        SubtitleFormat::Mpl2 => "mpl2",
        SubtitleFormat::PlainText => "text",
    }
}

const LINE_FIELDS: &[&str] = &[
    "comment",
    "layer",
    "start",
    "end",
    "style",
    "actor",
    "marginL",
    "marginR",
    "marginV",
    "effect",
    "text",
    "translation",
    "unconfirmed",
    "generatedFrom",
];

fn line_field_value(line: &Line, field: &str) -> Value {
    match field {
        "comment" => Value::Bool(line.comment),
        "layer" => Value::from(line.layer.value),
        "start" => Value::from(line.start.value.microseconds() / 1000),
        "end" => Value::from(line.end.value.microseconds() / 1000),
        "style" => Value::String(String::from_utf8_lossy(&line.style).into_owned()),
        "actor" => Value::String(String::from_utf8_lossy(&line.actor).into_owned()),
        "marginL" => Value::from(line.margin_left.value),
        "marginR" => Value::from(line.margin_right.value),
        "marginV" => Value::from(line.margin_vertical.value),
        "effect" => Value::String(String::from_utf8_lossy(&line.effect).into_owned()),
        "text" => Value::String(String::from_utf8_lossy(&line.text).into_owned()),
        "translation" => Value::String(String::from_utf8_lossy(&line.translation).into_owned()),
        "unconfirmed" => Value::Bool(line.unconfirmed),
        "generatedFrom" => {
            if line.generated_from.0 == 0 {
                Value::Null
            } else {
                Value::from(line.generated_from.0)
            }
        }
        _ => Value::Null,
    }
}

fn requested_fields(params: &Value) -> Option<Vec<&str>> {
    params
        .get("fields")
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(Value::as_str).collect::<Vec<&str>>())
}

fn line_to_json(line: &Line, row_1based: usize, fields: Option<&[&str]>) -> Value {
    let mut obj = Map::new();
    obj.insert("id".to_owned(), Value::from(line.id.0));
    obj.insert("row".to_owned(), Value::from(row_1based as u64));
    for &field in LINE_FIELDS {
        if let Some(wanted) = fields
            && !wanted.contains(&field)
        {
            continue;
        }
        obj.insert(field.to_owned(), line_field_value(line, field));
    }
    Value::Object(obj)
}

fn document_summary(
    docs: &dyn DocumentHost,
    id: DocumentId,
    title: &str,
    path: Option<&str>,
    plugin_format: Option<&str>,
) -> Option<Value> {
    let session = docs.session(id)?;
    let target = docs.editing_target();
    let is_ref = session.is_protected() || docs.reference() == Some(id);
    let format = plugin_format
        .map(str::to_owned)
        .unwrap_or_else(|| format_name(session.document().parts().format).to_owned());
    Some(json!({
        "document": id.0,
        "title": title,
        "path": path.map(Value::from).unwrap_or(Value::Null),
        "format": format,
        "revision": session.revision(),
        "editingTarget": target == Some(id),
        "reference": is_ref,
        "dirty": session.is_dirty(),
        "readOnly": session.is_read_only() || is_ref,
    }))
}

pub(crate) fn op_documents_list(host: &ApiHost<'_>, caller: &Caller) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let mut out = Vec::new();
    for doc in docs.documents() {
        if !can_see_document(caller, docs, doc.id) {
            continue;
        }
        if let Some(entry) = document_summary(
            docs,
            doc.id,
            &doc.title,
            doc.path.as_deref(),
            doc.plugin_format.as_deref(),
        ) {
            out.push(entry);
        }
    }
    Ok(json!({ "documents": out }))
}

pub(crate) fn op_documents_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let meta = docs.documents().into_iter().find(|d| d.id == id);
    let title = meta.as_ref().map(|d| d.title.as_str()).unwrap_or("");
    let path = docs.path(id);
    let plugin_format = docs.plugin_format(id);
    let mut out =
        document_summary(docs, id, title, path.as_deref(), plugin_format.as_deref()).unwrap();
    let obj = out.as_object_mut().unwrap();
    obj.insert(
        "lineCount".to_owned(),
        Value::from(session.document().lines().count() as u64),
    );
    obj.insert(
        "styleCount".to_owned(),
        Value::from(decode_styles(session.document()).len() as u64),
    );
    obj.insert(
        "draftLine".to_owned(),
        session
            .draft_line()
            .map(|l| Value::from(l.0))
            .unwrap_or(Value::Null),
    );
    Ok(out)
}

pub(crate) fn op_lines_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(1000) as usize;
    let fields = requested_fields(params);
    let all: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    let total = all.len();
    let lines: Vec<Value> = all
        .into_iter()
        .enumerate()
        .skip(offset)
        .take(limit)
        .map(|(row, line)| line_to_json(line, row + 1, fields.as_deref()))
        .collect();
    let mut page = json!({ "revision": session.revision(), "total": total });
    page["lines"] = Value::Array(lines);
    Ok(page)
}

pub(crate) fn op_lines_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let doc = session.document();
    let fields = requested_fields(params);
    let mut lines = Vec::new();
    for raw in params["ids"].as_array().into_iter().flatten() {
        let Some(lid_raw) = raw.as_u64() else {
            continue;
        };
        let lid = LineId(lid_raw);
        let Some(line) = doc.line(lid) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No Line has id {lid_raw}."),
                json!({ "line": lid_raw }),
            );
        };
        let row = doc.row(lid).unwrap_or(0) + 1;
        lines.push(line_to_json(line, row, fields.as_deref()));
    }
    let mut found = json!({ "revision": session.revision() });
    found["lines"] = Value::Array(lines);
    Ok(found)
}

type LineMatcher = Box<dyn Fn(&str) -> bool>;

fn line_matcher(
    engine: Option<&dyn RegexEngine>,
    pattern: &str,
    ignore_case: bool,
) -> Result<LineMatcher, Box<ApiError>> {
    let compiled: Option<LineMatcher> = match engine {
        Some(engine) => compile_wx_regex(engine, pattern, !ignore_case)
            .ok()
            .map(|regex| {
                Box::new(move |text: &str| matches!(regex.find_at(text, 0), Ok(Some(_)))) as _
            }),
        None => regex::RegexBuilder::new(pattern)
            .case_insensitive(ignore_case)
            .build()
            .ok()
            .map(|regex| Box::new(move |text: &str| regex.is_match(text)) as _),
    };
    compiled.ok_or_else(|| {
        err_with(
            errors::INVALID_PARAMS,
            "The regular expression is not valid.",
            json!({ "pointer": "/regex" }),
        )
    })
}

pub(crate) fn op_lines_find(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let text_needle = params.get("text").and_then(Value::as_str);
    let ignore_case = params
        .get("ignoreCase")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let compiled_regex = params
        .get("regex")
        .and_then(Value::as_str)
        .map(|pattern| line_matcher(host.regex, pattern, ignore_case))
        .transpose()?;
    let search_in = params.get("in").and_then(Value::as_str).unwrap_or("text");
    let style_filter = params.get("style").and_then(Value::as_str);
    let actor_filter = params.get("actor").and_then(Value::as_str);
    let effect_filter = params.get("effect").and_then(Value::as_str);
    let comment_filter = params.get("comment").and_then(Value::as_bool);
    let from_ms = params.get("from").and_then(Value::as_i64);
    let to_ms = params.get("to").and_then(Value::as_i64);
    let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(500) as usize;
    let fields = requested_fields(params);

    let mut total = 0usize;
    let mut matches = Vec::new();
    for (row, line) in session.document().lines().enumerate() {
        if let Some(style) = style_filter
            && line.style.as_slice() != style.as_bytes()
        {
            continue;
        }
        if let Some(actor) = actor_filter
            && line.actor.as_slice() != actor.as_bytes()
        {
            continue;
        }
        if let Some(effect) = effect_filter
            && line.effect.as_slice() != effect.as_bytes()
        {
            continue;
        }
        if let Some(comment) = comment_filter
            && line.comment != comment
        {
            continue;
        }
        if let Some(from) = from_ms
            && line.end.value.microseconds() / 1000 <= from
        {
            continue;
        }
        if let Some(to) = to_ms
            && line.start.value.microseconds() / 1000 >= to
        {
            continue;
        }
        if text_needle.is_some() || compiled_regex.is_some() {
            let haystack_bytes = match search_in {
                "translation" => line.translation.as_slice(),
                "actor" => line.actor.as_slice(),
                "effect" => line.effect.as_slice(),
                "style" => line.style.as_slice(),
                _ => line.text.as_slice(),
            };
            let haystack = String::from_utf8_lossy(haystack_bytes);
            if let Some(needle) = text_needle
                && !haystack.contains(needle)
            {
                continue;
            }
            if let Some(matches) = &compiled_regex
                && !matches(&haystack)
            {
                continue;
            }
        }
        total += 1;
        if matches.len() < limit {
            matches.push(line_to_json(line, row + 1, fields.as_deref()));
        }
    }
    Ok(json!({
        "revision": session.revision(),
        "total": total,
        "lines": matches,
    }))
}

fn style_to_json(style: &StyleValues) -> Value {
    let raw = style_raw_fields(style);
    let s = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    json!({
        "name": s(&style.name),
        "fontname": s(&style.fontname),
        "fontsize": s(&style.fontsize),
        "primaryColour": s(&raw[3]),
        "secondaryColour": s(&raw[4]),
        "outlineColour": s(&raw[5]),
        "backColour": s(&raw[6]),
        "bold": style.bold,
        "italic": style.italic,
        "underline": style.underline,
        "strikeOut": style.strike_out,
        "scaleX": s(&style.scale_x),
        "scaleY": s(&style.scale_y),
        "spacing": s(&style.spacing),
        "angle": s(&style.angle),
        "borderStyle": style.border_style,
        "outline": s(&style.outline_width),
        "shadow": s(&style.shadow),
        "alignment": s(&style.alignment),
        "marginL": s(&style.margin_left),
        "marginR": s(&style.margin_right),
        "marginV": s(&style.margin_vertical),
        "encoding": s(&style.encoding),
    })
}

pub(crate) fn op_styles_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let styles: Vec<Value> = decode_styles(session.document())
        .iter()
        .map(style_to_json)
        .collect();
    Ok(json!({
        "revision": session.revision(),
        "styles": styles,
    }))
}

pub(crate) fn op_info_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let mut info = Vec::new();
    for section in &session.parts().sections {
        if section.kind == SectionKind::ScriptInfo {
            for rec in section.records.iter() {
                if let hikari_subtitle::Record::Property(p) = rec {
                    info.push(json!({
                        "key": String::from_utf8_lossy(&p.key),
                        "value": String::from_utf8_lossy(&p.value),
                    }));
                }
            }
        }
    }
    Ok(json!({
        "revision": session.revision(),
        "info": info,
    }))
}

pub(crate) fn selection_in_doc_order(session: &hikari_document::DocumentSession) -> Vec<u64> {
    let sel = session.selection();
    session
        .document()
        .lines()
        .filter(|l| sel.selected.contains(&l.id))
        .map(|l| l.id.0)
        .collect()
}

pub(crate) fn op_selection_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let sel = session.selection();
    Ok(json!({
        "document": id.0,
        "revision": session.revision(),
        "active": sel.active.map(|l| l.0),
        "selected": selection_in_doc_order(session),
    }))
}
