use std::collections::BTreeSet;

use hikari_ass::ass_time_text;
use hikari_document::{Command, CommandRefusal, DocumentTime, Selection, SubtitleDocument};
use hikari_hss_session::{HssBinding, LineKind, LineKinds};
use hikari_subtitle::{
    IntField, Line, LineId, LockReason, LockedLine, SharedLine, StyleValues, TimeField,
    decode_style, decode_styles, parse_colour, style_raw_fields,
};
use serde_json::{Map, Value, json};

use crate::document_ops::selection_in_doc_order;
use crate::host::ApiHost;
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, errors, fail, fail_with};
use crate::undo_groups::UndoGroupBegin;

pub(crate) fn locked_lines_error(locked: &[LockedLine]) -> ApiResult {
    let lines: Vec<Value> = locked
        .iter()
        .map(|locked| {
            let lock = match locked.lock {
                LockReason::Included => "include",
                LockReason::Karaoke | LockReason::KaraokePart => "karaoke",
                LockReason::Generated => "generated",
            };
            json!({ "line": locked.line.0, "lock": lock })
        })
        .collect();
    fail_with(
        errors::REFUSED,
        "The edits would change Lines from an included file, a karaoke block or a generator.",
        json!({ "reason": "locked_lines", "lines": lines }),
    )
}

pub(crate) fn op_selection_set(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, moved, revision, active_out, selected_out) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        let session = docs.session(id).unwrap();
        let doc = session.document();

        let mut selected = BTreeSet::new();
        for raw in params["selected"].as_array().into_iter().flatten() {
            let lid_raw = raw.as_u64().unwrap_or(0);
            let lid = LineId(lid_raw);
            if doc.line(lid).is_none() {
                return fail_with(
                    errors::NOT_FOUND,
                    format!("No Line has id {lid_raw}."),
                    json!({ "line": lid_raw }),
                );
            }
            selected.insert(lid);
        }

        let active = match params.get("active") {
            Some(Value::Number(n)) => {
                let lid_raw = n.as_u64().unwrap_or(0);
                let lid = LineId(lid_raw);
                if doc.line(lid).is_none() {
                    return fail_with(
                        errors::NOT_FOUND,
                        format!("No Line has id {lid_raw}."),
                        json!({ "line": lid_raw }),
                    );
                }
                Some(lid)
            }
            _ => doc.lines().find(|l| selected.contains(&l.id)).map(|l| l.id),
        };

        let sel = Selection {
            active,
            selected,
            anchor: active,
            extent: active,
        };
        let before = session.selection().clone();
        if !docs.select(id, sel) {
            return fail_with(
                errors::REFUSED,
                "The Document cannot take that selection now.",
                json!({ "reason": "selection" }),
            );
        }
        let session = docs.session(id).unwrap();
        (
            id,
            before != *session.selection(),
            session.revision(),
            session.selection().active.map(|l| l.0),
            selection_in_doc_order(session),
        )
    };
    if moved {
        api.selection_changed(host, id);
    }
    Ok(json!({
        "document": id.0,
        "revision": revision,
        "active": active_out,
        "selected": selected_out,
    }))
}

const NEW_STYLE_TEMPLATE: &[u8] = b"Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1";

fn int_field(value: i64) -> IntField {
    IntField::canonical(value)
}

fn time_field(ms: i64) -> TimeField {
    TimeField::new(
        DocumentTime::from_microseconds(ms * 1000),
        ass_time_text(ms).into_bytes(),
    )
}

fn fresh_line() -> Line {
    Line {
        layer: int_field(0),
        start: time_field(0),
        end: time_field(0),
        style: b"Default".as_slice().into(),
        margin_left: int_field(0),
        margin_right: int_field(0),
        margin_vertical: int_field(0),
        ..Line::default()
    }
}

fn on_one_line(text: &str, instead: &str) -> String {
    text.replace("\r\n", "\n").replace(['\r', '\n'], instead)
}

fn event_text(text: &str) -> String {
    on_one_line(text, "\\N")
}

pub(crate) fn column_text(text: &str) -> String {
    on_one_line(text, " ").replace(',', ";")
}

fn replacement(current: &[u8], given: &str, storable: fn(&str) -> String) -> Option<Vec<u8>> {
    if current == given.as_bytes() {
        return None;
    }
    let stored = storable(given).into_bytes();
    (current != stored).then_some(stored)
}

fn apply_line_fields(line: &mut Line, obj: &Value) -> bool {
    let Some(fields) = obj.get("fields").unwrap_or(obj).as_object() else {
        return false;
    };
    let mut changed = false;
    for (k, v) in fields {
        match k.as_str() {
            "comment" => {
                if let Some(b) = v.as_bool()
                    && line.comment != b
                {
                    line.comment = b;
                    changed = true;
                }
            }
            "unconfirmed" => {
                if let Some(b) = v.as_bool()
                    && line.unconfirmed != b
                {
                    line.unconfirmed = b;
                    changed = true;
                }
            }
            "layer" => {
                if let Some(n) = v.as_i64()
                    && (line.layer.value != n || line.layer.lexeme.is_empty())
                {
                    line.layer = int_field(n);
                    changed = true;
                }
            }
            "marginL" => {
                if let Some(n) = v.as_i64()
                    && (line.margin_left.value != n || line.margin_left.lexeme.is_empty())
                {
                    line.margin_left = int_field(n);
                    changed = true;
                }
            }
            "marginR" => {
                if let Some(n) = v.as_i64()
                    && (line.margin_right.value != n || line.margin_right.lexeme.is_empty())
                {
                    line.margin_right = int_field(n);
                    changed = true;
                }
            }
            "marginV" => {
                if let Some(n) = v.as_i64()
                    && (line.margin_vertical.value != n || line.margin_vertical.lexeme.is_empty())
                {
                    line.margin_vertical = int_field(n);
                    changed = true;
                }
            }
            "start" => {
                if let Some(ms) = v.as_i64() {
                    let target = DocumentTime::from_microseconds(ms * 1000);
                    if line.start.value != target || line.start.lexeme.is_empty() {
                        line.start = time_field(ms);
                        changed = true;
                    }
                }
            }
            "end" => {
                if let Some(ms) = v.as_i64() {
                    let target = DocumentTime::from_microseconds(ms * 1000);
                    if line.end.value != target || line.end.lexeme.is_empty() {
                        line.end = time_field(ms);
                        changed = true;
                    }
                }
            }
            "style" => {
                if let Some(s) = v.as_str()
                    && let Some(stored) = replacement(line.style.as_slice(), s, column_text)
                {
                    line.style = stored.into();
                    changed = true;
                }
            }
            "actor" => {
                if let Some(s) = v.as_str()
                    && let Some(stored) = replacement(&line.actor, s, column_text)
                {
                    line.actor = stored;
                    changed = true;
                }
            }
            "effect" => {
                if let Some(s) = v.as_str()
                    && let Some(stored) = replacement(&line.effect, s, column_text)
                {
                    line.effect = stored;
                    changed = true;
                }
            }
            "text" => {
                if let Some(s) = v.as_str()
                    && let Some(stored) = replacement(&line.text, s, event_text)
                {
                    line.text = stored;
                    changed = true;
                }
            }
            "translation" => {
                if let Some(s) = v.as_str()
                    && let Some(stored) = replacement(line.translation(), s, event_text)
                {
                    line.set_translation(stored);
                    changed = true;
                }
            }
            _ => {}
        }
    }
    if changed {
        line.unparsed = false;
        line.edited = true;
    }
    changed
}

fn apply_style_fields(style: &mut StyleValues, fields: &Value) {
    let Some(map) = fields.as_object() else {
        return;
    };
    for (k, v) in map {
        let bytes = || column_text(v.as_str().unwrap_or("")).into_bytes();
        match k.as_str() {
            "name" => style.name = bytes(),
            "fontname" => style.fontname = bytes(),
            "fontsize" => style.fontsize = bytes(),
            "primaryColour" => style.primary = parse_colour(v.as_str().unwrap_or("").as_bytes()),
            "secondaryColour" => {
                style.secondary = parse_colour(v.as_str().unwrap_or("").as_bytes())
            }
            "outlineColour" => style.outline = parse_colour(v.as_str().unwrap_or("").as_bytes()),
            "backColour" => style.back = parse_colour(v.as_str().unwrap_or("").as_bytes()),
            "bold" => {
                if let Some(b) = v.as_bool() {
                    style.bold = b;
                }
            }
            "italic" => {
                if let Some(b) = v.as_bool() {
                    style.italic = b;
                }
            }
            "underline" => {
                if let Some(b) = v.as_bool() {
                    style.underline = b;
                }
            }
            "strikeOut" => {
                if let Some(b) = v.as_bool() {
                    style.strike_out = b;
                }
            }
            "scaleX" => style.scale_x = bytes(),
            "scaleY" => style.scale_y = bytes(),
            "spacing" => style.spacing = bytes(),
            "angle" => style.angle = bytes(),
            "borderStyle" => {
                if let Some(n) = v.as_i64() {
                    style.border_style = n as i32;
                }
            }
            "outline" => style.outline_width = bytes(),
            "shadow" => style.shadow = bytes(),
            "alignment" => style.alignment = bytes(),
            "marginL" => style.margin_left = bytes(),
            "marginR" => style.margin_right = bytes(),
            "marginV" => style.margin_vertical = bytes(),
            "encoding" => style.encoding = bytes(),
            _ => {}
        }
    }
}

fn edit_refuse(
    edit_idx: usize,
    code: &str,
    message: String,
    mut data: Map<String, Value>,
) -> Box<ApiError> {
    data.insert("edit".to_owned(), Value::from(edit_idx as u64));
    Box::new(ApiError::with_data(
        code,
        format!("Edit {edit_idx}: {message}"),
        Value::Object(data),
    ))
}

fn edits_of_lines(edits: &[Value]) -> impl Iterator<Item = u64> {
    let set = edits.iter().filter(|edit| edit["op"] == "set_line");
    set.filter_map(|edit| edit["line"].as_u64())
}

fn idle_templates(document: &SubtitleDocument, edited: impl Iterator<Item = u64>) -> BTreeSet<u64> {
    if HssBinding::of(document).is_none() {
        return BTreeSet::new();
    }
    let kinds = LineKinds::of(document);
    let is_template = |line: &SharedLine| kinds.kind(line) == LineKind::Template;
    edited
        .filter(|&id| document.line(LineId(id)).is_some_and(is_template))
        .collect()
}

pub(crate) fn op_document_apply(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, revision, inserted, idle, changed) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let id = resolve_document(docs, caller, params)?;
        {
            let session = docs.session(id).unwrap();
            if session.is_protected() || docs.reference() == Some(id) {
                return fail(
                    errors::PROTECTED,
                    "The comparison reference cannot be changed.",
                );
            }
            if session.is_read_only() {
                return fail(
                    errors::READ_ONLY,
                    "The Document is read-only: a macro is running on it, or HikariSub can't write its file again.",
                );
            }
        }

        let raw_name = params
            .get("name")
            .or_else(|| params.get("summary"))
            .and_then(Value::as_str)
            .unwrap_or("API edit");
        let step_name = if caller.label.is_empty() {
            raw_name.to_owned()
        } else {
            format!("{}: {raw_name}", caller.label)
        };

        let edits = params["edits"].as_array().cloned().unwrap_or_default();
        let mut touches = BTreeSet::new();
        for edit in &edits {
            for key in ["line", "after", "before"] {
                if let Some(lid) = edit.get(key).and_then(Value::as_u64).map(LineId) {
                    touches.insert(lid);
                }
            }
        }
        let expected_rev = params
            .get("revision")
            .and_then(Value::as_u64)
            .unwrap_or_else(|| docs.session(id).unwrap().revision());

        let before = caller
            .reviewed
            .then(|| docs.session(id).unwrap().document().clone());
        let previous = docs.session(id).unwrap().content_id();

        let mut inserted = Vec::new();
        let mut changed = false;
        let mut problem: Option<Box<ApiError>> = None;

        let cmd = Command::new(
            step_name.into_bytes(),
            expected_rev,
            touches.clone(),
            false,
            |doc: &mut SubtitleDocument| {
                for (edit_idx, edit) in edits.iter().enumerate() {
                    let op_kind = edit.get("op").and_then(Value::as_str).unwrap_or("");
                    match op_kind {
                        "set_line" => {
                            let lid_raw = edit.get("line").and_then(Value::as_u64).unwrap_or(0);
                            let lid = LineId(lid_raw);
                            let Some(existing) = doc.line(lid) else {
                                let mut d = Map::new();
                                d.insert("line".to_owned(), Value::from(lid_raw));
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::NOT_FOUND,
                                    format!("no Line has id {lid_raw}."),
                                    d,
                                ));
                                return false;
                            };
                            let mut updated = (**existing).clone();
                            if apply_line_fields(&mut updated, edit) {
                                if !doc.replace_line(SharedLine::new(updated)) {
                                    return false;
                                }
                                changed = true;
                            }
                        }
                        "insert_line" => {
                            let mut line = fresh_line();
                            if edit.get("fields").is_some() {
                                apply_line_fields(&mut line, edit);
                            }
                            let new_id = if let Some(after_raw) =
                                edit.get("after").and_then(Value::as_u64)
                            {
                                let after = LineId(after_raw);
                                if doc.line(after).is_none() {
                                    let mut d = Map::new();
                                    d.insert("line".to_owned(), Value::from(after_raw));
                                    problem = Some(edit_refuse(
                                        edit_idx,
                                        errors::NOT_FOUND,
                                        format!("no Line has id {after_raw}."),
                                        d,
                                    ));
                                    return false;
                                }
                                doc.insert_line_after(after, &SharedLine::new(line))
                            } else if let Some(before_raw) =
                                edit.get("before").and_then(Value::as_u64)
                            {
                                let before = LineId(before_raw);
                                if doc.line(before).is_none() {
                                    let mut d = Map::new();
                                    d.insert("line".to_owned(), Value::from(before_raw));
                                    problem = Some(edit_refuse(
                                        edit_idx,
                                        errors::NOT_FOUND,
                                        format!("no Line has id {before_raw}."),
                                        d,
                                    ));
                                    return false;
                                }
                                doc.insert_line_before(before, &SharedLine::new(line))
                            } else {
                                doc.append_line(&SharedLine::new(line))
                            };
                            let Some(nid) = new_id else {
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::REFUSED,
                                    "the Document cannot take a Line here.".to_owned(),
                                    Map::new(),
                                ));
                                return false;
                            };
                            inserted.push(nid.0);
                            changed = true;
                        }
                        "delete_line" => {
                            let lid_raw = edit.get("line").and_then(Value::as_u64).unwrap_or(0);
                            let lid = LineId(lid_raw);
                            if !doc.remove_line(lid) {
                                let mut d = Map::new();
                                d.insert("line".to_owned(), Value::from(lid_raw));
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::NOT_FOUND,
                                    format!("no Line has id {lid_raw}."),
                                    d,
                                ));
                                return false;
                            }
                            changed = true;
                        }
                        "move_line" => {
                            let lid_raw = edit.get("line").and_then(Value::as_u64).unwrap_or(0);
                            let lid = LineId(lid_raw);
                            if doc.line(lid).is_none() {
                                let mut d = Map::new();
                                d.insert("line".to_owned(), Value::from(lid_raw));
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::NOT_FOUND,
                                    format!("no Line has id {lid_raw}."),
                                    d,
                                ));
                                return false;
                            }
                            let before = match edit.get("before") {
                                Some(Value::Number(n)) => {
                                    let braw = n.as_u64().unwrap_or(0);
                                    let bid = LineId(braw);
                                    if doc.line(bid).is_none() {
                                        let mut d = Map::new();
                                        d.insert("line".to_owned(), Value::from(braw));
                                        problem = Some(edit_refuse(
                                            edit_idx,
                                            errors::NOT_FOUND,
                                            format!("no Line has id {braw}."),
                                            d,
                                        ));
                                        return false;
                                    }
                                    Some(bid)
                                }
                                _ => None,
                            };
                            let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
                            let pos = ids.iter().position(|&x| x == lid).unwrap();
                            let next = ids.get(pos + 1).copied();
                            let in_place = next == before || before == Some(lid);
                            if !in_place {
                                if !doc.move_line(lid, before) {
                                    return false;
                                }
                                changed = true;
                            }
                        }
                        "set_style" => {
                            let name =
                                column_text(edit.get("name").and_then(Value::as_str).unwrap_or(""));
                            let styles = decode_styles(doc);
                            let found_idx = styles
                                .iter()
                                .position(|s| s.name.as_slice() == name.as_bytes());
                            let mut values = match found_idx {
                                Some(idx) => styles[idx].clone(),
                                None => decode_style(NEW_STYLE_TEMPLATE, false),
                            };
                            values.name = name.as_bytes().to_vec();
                            if let Some(fields) = edit.get("fields") {
                                apply_style_fields(&mut values, fields);
                            }
                            if values.name.is_empty() {
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::INVALID_PARAMS,
                                    "a Style needs a name.".to_owned(),
                                    Map::new(),
                                ));
                                return false;
                            }
                            if values.name.as_slice() != name.as_bytes()
                                && styles.iter().any(|s| s.name == values.name)
                            {
                                let clash = String::from_utf8_lossy(&values.name).into_owned();
                                let mut d = Map::new();
                                d.insert("style".to_owned(), Value::String(clash.clone()));
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::REFUSED,
                                    format!("a Style is already named \"{clash}\"."),
                                    d,
                                ));
                                return false;
                            }
                            let raw_fields = style_raw_fields(&values);
                            if let Some(idx) = found_idx {
                                if raw_fields != style_raw_fields(&styles[idx]) {
                                    if !doc.edit_style(idx, raw_fields) {
                                        problem = Some(edit_refuse(
                                            edit_idx,
                                            errors::REFUSED,
                                            "the Style cannot be changed.".to_owned(),
                                            Map::new(),
                                        ));
                                        return false;
                                    }
                                    changed = true;
                                }
                            } else {
                                if !doc.append_style(raw_fields) {
                                    problem = Some(edit_refuse(
                                        edit_idx,
                                        errors::REFUSED,
                                        "the Document has no Styles section.".to_owned(),
                                        Map::new(),
                                    ));
                                    return false;
                                }
                                changed = true;
                            }
                        }
                        "delete_style" => {
                            let name =
                                column_text(edit.get("name").and_then(Value::as_str).unwrap_or(""));
                            if !doc.remove_style(name.as_bytes()) {
                                let mut d = Map::new();
                                d.insert("style".to_owned(), Value::String(name.clone()));
                                problem = Some(edit_refuse(
                                    edit_idx,
                                    errors::NOT_FOUND,
                                    format!("no Style is named \"{name}\"."),
                                    d,
                                ));
                                return false;
                            }
                            changed = true;
                        }
                        "set_info" => {
                            let key = on_one_line(
                                edit.get("key").and_then(Value::as_str).unwrap_or(""),
                                " ",
                            );
                            let current = doc.script_info(key.as_bytes());
                            match edit.get("value") {
                                Some(Value::String(val)) => {
                                    let stored = on_one_line(val, " ").into_bytes();
                                    if current != Some(stored.as_slice()) {
                                        if !doc.set_script_info(key.as_bytes(), stored) {
                                            problem = Some(edit_refuse(
                                                edit_idx,
                                                errors::REFUSED,
                                                "only ASS Documents have Script Info.".to_owned(),
                                                Map::new(),
                                            ));
                                            return false;
                                        }
                                        changed = true;
                                    }
                                }
                                _ => {
                                    if current.is_some() {
                                        if !doc.remove_script_info(key.as_bytes()) {
                                            return false;
                                        }
                                        changed = true;
                                    }
                                }
                            }
                        }
                        _ => {
                            problem = Some(edit_refuse(
                                edit_idx,
                                errors::INVALID_PARAMS,
                                "unknown op.".to_owned(),
                                Map::new(),
                            ));
                            return false;
                        }
                    }
                }
                changed
            },
        );

        let session = docs.session_mut(id).unwrap();
        match session.run(cmd) {
            Ok(()) => {
                if caller.reviewed
                    && let (Some(review), Some(before_doc)) =
                        (host.review.as_deref_mut(), before.as_ref())
                {
                    review.record_document_edit(
                        id,
                        &caller.id,
                        &caller.label,
                        raw_name,
                        before_doc,
                        previous,
                        session,
                    );
                }
                let revision = session.revision();
                let edited = edits_of_lines(&edits).chain(inserted.iter().copied());
                let idle = idle_templates(session.document(), edited);
                docs.committed(id);
                (id, revision, inserted, idle, true)
            }
            Err(refusal) => {
                if let Some(err) = problem {
                    return Err(err);
                }
                if refusal == CommandRefusal::Invalid && !changed {
                    return Ok(json!({
                        "revision": session.revision(),
                        "inserted": [],
                        "changed": false,
                    }));
                }
                return match refusal {
                    CommandRefusal::StaleRevision => fail_with(
                        errors::STALE_REVISION,
                        "The Document changed since that revision; read it again.",
                        json!({ "current": session.revision() }),
                    ),
                    CommandRefusal::ReadOnly => fail(
                        errors::READ_ONLY,
                        "The Document is read-only: a macro is running on it, or HikariSub can't write its file again.",
                    ),
                    CommandRefusal::Protected => fail(
                        errors::PROTECTED,
                        "The comparison reference cannot be changed.",
                    ),
                    CommandRefusal::InvalidDraft => fail_with(
                        errors::REFUSED,
                        "The Line editor holds a change that cannot be committed.",
                        json!({ "reason": "invalid_draft" }),
                    ),
                    CommandRefusal::GroupBreak => {
                        let lines: Vec<u64> =
                            session.last_group_break().iter().map(|l| l.0).collect();
                        fail_with(
                            errors::REFUSED,
                            "The edits would break a Line group.",
                            json!({ "reason": "group_break", "lines": lines }),
                        )
                    }
                    CommandRefusal::LockedLines => locked_lines_error(session.last_locked_lines()),
                    CommandRefusal::UnknownLine => {
                        for lid in touches {
                            if session.document().line(lid).is_none() {
                                return fail_with(
                                    errors::NOT_FOUND,
                                    format!("No Line has id {}.", lid.0),
                                    json!({ "line": lid.0 }),
                                );
                            }
                        }
                        fail(
                            errors::NOT_FOUND,
                            "An edit names a Line that no longer exists.",
                        )
                    }
                    CommandRefusal::Invalid => fail_with(
                        errors::REFUSED,
                        "The edits were refused.",
                        json!({ "reason": "invalid" }),
                    ),
                };
            }
        }
    };

    if changed {
        api.document_changed(host, id);
    }
    let mut answer = json!({
        "revision": revision,
        "inserted": inserted,
        "changed": changed,
    });
    if !idle.is_empty() {
        answer["idleTemplates"] = json!(idle);
    }
    Ok(answer)
}

pub(crate) fn op_group_begin(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.is_plugin() {
        return fail_with(
            errors::NOT_GRANTED,
            "Only plugins group their steps.",
            json!({}),
        );
    }
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let Some((id, session)) = docs
        .editing_target()
        .and_then(|id| Some((id, docs.session(id)?)))
    else {
        return fail_with(
            errors::REFUSED,
            "Open a document to group the steps on.",
            json!({ "reason": "no_document" }),
        );
    };
    let raw_name = params["name"].as_str().unwrap_or_default();
    let name = if caller.label.is_empty() {
        raw_name.to_owned()
    } else {
        format!("{}: {raw_name}", caller.label)
    };
    match api
        .groups_mut()
        .begin(&caller.id, id, name, session.content_id())
    {
        UndoGroupBegin::Opened => Ok(json!({ "document": id.0 })),
        UndoGroupBegin::AlreadyOpen => fail_with(
            errors::INVALID_PARAMS,
            "A group is already open; end it first.",
            json!({}),
        ),
        UndoGroupBegin::OtherCaller => fail_with(
            errors::BUSY,
            "Another plugin is grouping its steps on this document; try again when it ends.",
            json!({}),
        ),
    }
}

pub(crate) fn op_group_end(api: &mut Api, host: &mut ApiHost<'_>, caller: &Caller) -> ApiResult {
    let Some(docs) = host.documents.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    match api.groups_mut().end(&caller.id, docs) {
        Some(steps) => Ok(json!({ "steps": steps })),
        None => fail_with(errors::INVALID_PARAMS, "No group is open.", json!({})),
    }
}
