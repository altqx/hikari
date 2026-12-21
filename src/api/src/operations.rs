use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::path::{Path, PathBuf};

use hikari_ass::ass_time_text;
use hikari_base64::{decode as b64_decode, encode as b64_encode};
use hikari_document::{
    Command, CommandRefusal, DocumentId, DocumentTime, Selection, SubtitleDocument,
};
use hikari_seams::{RowMark, RowMarkKind};
use hikari_subtitle::{
    Colour, IntField, Line, LineId, SectionKind, SharedLine, StyleValues, SubtitleFormat,
    TimeField, decode_style, decode_styles, style_raw_fields,
};
use serde_json::{Map, Value, json};

use crate::effects_ops::{
    op_effects_apply, op_effects_edit, op_effects_graph, op_effects_graphs, op_effects_preview,
    op_effects_save,
};
use crate::folder::{
    AI_EXCLUDE_DEFAULTS, excluded_path, folder_entries, path_inside, weakly_canonical,
};
use crate::folder_skills::MAX_SKILL_MD_BYTES;
use crate::host::{
    ApiHost, DialogAnswer, DialogControlInfo, DocumentHost, LuaScript, LuaStart, MacroRequest,
    MacroStart, PanelState, PluginFile, ProgramCall, ProgramFile, StatusItemChange, StatusItemSet,
    VideoFrameRequest,
};
use crate::karaoke_ops::{
    op_karaoke_align, op_karaoke_apply_template, op_karaoke_check, op_karaoke_furigana,
    op_karaoke_kanji, op_karaoke_onsets, op_karaoke_snap, op_karaoke_split, op_karaoke_syllables,
    op_karaoke_template_preview, op_karaoke_time,
};
use crate::media_ops::{
    op_audio_info, op_audio_peaks, op_video_colours, op_video_frame, op_video_frame_at_time,
    op_video_info, op_video_ink_bounds, op_video_keyframes, op_video_time_of_frame,
};
use crate::nodes::{node_catalogue, problems_json};
use crate::problems::{
    Problem, ProblemEdit, ProblemField, ProblemFix, ProblemQuery, ProblemSeverity,
};
use crate::registry::{
    API_VERSION, Api, ApiError, ApiResult, Caller, GrantedFolder, OpKind, OwnedMark,
    PROJECT_FOLDER_HANDLE, dialog_answer_to_json, err, errors, fail, fail_with,
};
use crate::typeset_ops::{
    op_typeset_apply, op_typeset_check, op_typeset_clip, op_typeset_drawing, op_typeset_hydra,
    op_typeset_perspective, op_typeset_shift,
};
use crate::undo_groups::UndoGroupBegin;

const MAX_FILE_READ_BYTES: usize = 16 * 1024 * 1024;
const MAX_PRESENCE_CHARS: usize = 128;

const MEDIA_EXTENSIONS: &[&str] = &[
    "mkv", "mp4", "avi", "mov", "webm", "m4v", "ts", "m2ts", "wmv", "flv", "ogv", "mp3", "wav",
    "flac", "ogg", "opus", "aac", "m4a", "ac3", "dts", "png", "jpg", "jpeg", "webp", "bmp", "gif",
    "tiff", "tif", "ico",
];

#[inline]
pub(crate) fn dispatch_operation(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    kind: OpKind,
    op: &str,
    params: &Value,
) -> ApiResult {
    match kind {
        OpKind::ApiVersion => {
            let mut m = Map::new();
            m.insert("version".to_owned(), Value::from(API_VERSION));
            Ok(Value::Object(m))
        }
        OpKind::DocumentsList => op_documents_list(host, caller),
        OpKind::DocumentsGet => op_documents_get(host, caller, params),
        OpKind::LinesList => op_lines_list(host, caller, params),
        OpKind::LinesGet => op_lines_get(host, caller, params),
        OpKind::LinesFind => op_lines_find(host, caller, params),
        OpKind::StylesList => op_styles_list(host, caller, params),
        OpKind::InfoList => op_info_list(host, caller, params),
        OpKind::SelectionGet => op_selection_get(host, caller, params),
        OpKind::SelectionSet => op_selection_set(api, host, caller, params),
        OpKind::DocumentApply => op_document_apply(api, host, caller, params),
        OpKind::GroupBegin => op_group_begin(api, host, caller, params),
        OpKind::GroupEnd => op_group_end(api, host, caller),
        OpKind::FilesList => op_files_list(api, host, caller, params),
        OpKind::FilesRead => op_files_read(api, host, caller, params),
        OpKind::FilesWrite => op_files_write(api, host, caller, params),
        OpKind::SkillsList => op_skills_list(host, caller),
        OpKind::SkillsRead => op_skills_read(host, caller, params),
        OpKind::ProblemsList => op_problems_list(host, caller, params),
        OpKind::ProblemsSet => op_problems_set(host, caller, params),
        OpKind::ProblemsClear => op_problems_clear(host, caller, params),
        OpKind::ProblemsFix => op_problems_fix(host, caller, params),
        OpKind::MarksSet => op_marks_set(api, host, caller, params),
        OpKind::MarksClear => op_marks_clear(api, host, caller, params),
        OpKind::MarksList => op_marks_list(api, host, caller, params),
        OpKind::PresenceSetText => op_presence_set_text(host, caller, params),
        OpKind::VcsRefs => op_vcs_refs(host, caller, params),
        OpKind::VcsShow => op_vcs_show(host, caller, params),
        OpKind::PluginsList => op_plugins_list(host),
        OpKind::PluginsManifest => op_plugins_manifest(host, params),
        OpKind::PluginsScaffold => op_plugins_scaffold(host, params),
        OpKind::PluginsReview => op_plugins_review(host, params),
        OpKind::PluginsInstall => op_plugins_install(host, caller, params),
        OpKind::PluginsRun => op_plugins_run(host, caller, params),
        OpKind::StatusItemsSet => op_status_items_set(host, caller, params),
        OpKind::FormatsList => op_formats_list(host),
        OpKind::ProjectInfo => op_project_info(host),
        OpKind::CommandsList => op_commands_list(host, params),
        OpKind::CommandsRun => op_commands_run(api, host, caller, params),
        OpKind::PanelsList => op_panels_list(host),
        OpKind::PanelsOpen => op_panels_set_open(api, host, params, true),
        OpKind::PanelsClose => op_panels_set_open(api, host, params, false),
        OpKind::PanelsFocus => op_panels_focus(api, host, params),
        OpKind::SettingsList => op_settings_list(host, caller, params),
        OpKind::SettingsGet => op_settings_get(host, caller, params),
        OpKind::SettingsSet => op_settings_set(host, caller, params),
        OpKind::SettingsOpen => op_settings_open(host, caller, params),
        OpKind::TranslationProject => op_translation_project(host, caller, params),
        OpKind::TranslationProjectWrite => op_translation_project_write(host, caller, params),
        OpKind::ProgramsRun => op_programs_run(api, host, caller, params),
        OpKind::ProgramsStart => op_programs_start(api, host, caller, params),
        OpKind::ProgramsSend => op_programs_send(host, caller, params),
        OpKind::ProgramsStop => op_programs_stop(host, caller, params),
        OpKind::AutomationMacros => op_automation_macros(host, params),
        OpKind::AutomationRunMacro => op_automation_run_macro(host, caller, params),
        OpKind::AutomationRun => op_automation_run(host, caller, params),
        OpKind::VideoInfo => op_video_info(host),
        OpKind::VideoFrameAtTime => op_video_frame_at_time(host, params),
        OpKind::VideoTimeOfFrame => op_video_time_of_frame(host, params),
        OpKind::VideoFrame => op_video_frame(host, caller, params),
        OpKind::VideoInkBounds => op_video_ink_bounds(host, caller, params),
        OpKind::VideoColours => op_video_colours(host, params),
        OpKind::VideoKeyframes => op_video_keyframes(host, params),
        OpKind::VideoFrames => op_video_frames(host, params),
        OpKind::VideoSetKeyframes => op_video_set_keyframes(api, host, caller, params),
        OpKind::AudioInfo => op_audio_info(host),
        OpKind::AudioPeaks => op_audio_peaks(host, params),
        OpKind::NodesCatalogue => op_nodes_catalogue(params),
        OpKind::NodesValidate => op_nodes_validate(params),
        OpKind::EffectsGraphs => op_effects_graphs(host, caller, params),
        OpKind::EffectsGraph => op_effects_graph(host, caller, params),
        OpKind::EffectsEdit => op_effects_edit(params),
        OpKind::EffectsPreview => op_effects_preview(host, caller, params),
        OpKind::EffectsSave => op_effects_save(api, host, caller, params),
        OpKind::EffectsApply => op_effects_apply(api, host, caller, params),
        OpKind::TypesetPerspective => op_typeset_perspective(host, caller, params),
        OpKind::TypesetClip => op_typeset_clip(host, caller, params),
        OpKind::TypesetDrawing => op_typeset_drawing(host, caller, params),
        OpKind::TypesetShift => op_typeset_shift(host, caller, params),
        OpKind::TypesetHydra => op_typeset_hydra(host, caller, params),
        OpKind::TypesetCheck => op_typeset_check(host, caller, params),
        OpKind::TypesetApply => op_typeset_apply(api, host, caller, params),
        OpKind::KaraokeSyllables => op_karaoke_syllables(host, caller, params),
        OpKind::KaraokeSplit => op_karaoke_split(host, caller, params),
        OpKind::KaraokeTime => op_karaoke_time(host, caller, params),
        OpKind::KaraokeOnsets => op_karaoke_onsets(host, params),
        OpKind::KaraokeSnap => op_karaoke_snap(host, caller, params),
        OpKind::KaraokeKanji => op_karaoke_kanji(host, caller, params),
        OpKind::KaraokeFurigana => op_karaoke_furigana(host, caller, params),
        OpKind::KaraokeCheck => op_karaoke_check(host, caller, params),
        OpKind::KaraokeTemplatePreview => op_karaoke_template_preview(host, caller, params),
        OpKind::KaraokeApplyTemplate => op_karaoke_apply_template(api, host, caller, params),
        OpKind::KaraokeAlign => op_karaoke_align(host, caller, params),
        OpKind::Delegate => {
            if let Some(delegate) = host.delegate.as_deref_mut()
                && let Some(result) = delegate.handle(op, caller, params)
            {
                return result;
            }
            fail(
                errors::UNAVAILABLE,
                format!("Operation \"{op}\" is not wired on this host."),
            )
        }
    }
}

fn can_see_document(caller: &Caller, docs: &dyn DocumentHost, id: DocumentId) -> bool {
    caller.all_documents || docs.editing_target() == Some(id) || caller.attached.contains(&id)
}

pub(crate) fn resolve_document(
    docs: &dyn DocumentHost,
    caller: &Caller,
    params: &Value,
) -> Result<DocumentId, Box<ApiError>> {
    let id = match params.get("document").and_then(Value::as_u64) {
        Some(raw) => {
            let id = DocumentId(raw);
            if !can_see_document(caller, docs, id) {
                return Err(Box::new(ApiError::with_data(
                    errors::NOT_GRANTED,
                    "Only the active Document and the attached ones are available without the documents.all grant.",
                    json!({ "document": raw }),
                )));
            }
            id
        }
        None => docs
            .editing_target()
            .ok_or_else(|| err(errors::NOT_FOUND, "No Document is open."))?,
    };
    if docs.session(id).is_none() {
        return Err(Box::new(ApiError::with_data(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", id.0),
            json!({ "document": id.0 }),
        )));
    }
    Ok(id)
}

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

fn op_documents_list(host: &ApiHost<'_>, caller: &Caller) -> ApiResult {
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

fn op_documents_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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

fn op_lines_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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
    Ok(json!({
        "revision": session.revision(),
        "total": total,
        "lines": lines,
    }))
}

fn op_lines_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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
    Ok(json!({
        "revision": session.revision(),
        "lines": lines,
    }))
}

fn op_lines_find(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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
    let compiled_regex = match params.get("regex").and_then(Value::as_str) {
        Some(pat) => match regex::RegexBuilder::new(pat)
            .case_insensitive(ignore_case)
            .build()
        {
            Ok(re) => Some(re),
            Err(e) => {
                return fail_with(
                    errors::INVALID_PARAMS,
                    format!("Parameter /regex: {e}."),
                    json!({ "pointer": "/regex" }),
                );
            }
        },
        None => None,
    };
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
            && line.end.value <= DocumentTime::from_microseconds(from * 1000)
        {
            continue;
        }
        if let Some(to) = to_ms
            && line.start.value >= DocumentTime::from_microseconds(to * 1000)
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
            if let Some(ref re) = compiled_regex
                && !re.is_match(&haystack)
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

fn op_styles_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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

fn op_info_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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

fn selection_in_doc_order(session: &hikari_document::DocumentSession) -> Vec<u64> {
    let sel = session.selection();
    session
        .document()
        .lines()
        .filter(|l| sel.selected.contains(&l.id))
        .map(|l| l.id.0)
        .collect()
}

fn op_selection_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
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

fn op_selection_set(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, revision, active_out, selected_out) = {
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
            Some(Value::Null) => None,
            _ => doc.lines().find(|l| selected.contains(&l.id)).map(|l| l.id),
        };

        let sel = Selection {
            active,
            selected,
            anchor: active,
            extent: active,
        };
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
            session.revision(),
            session.selection().active.map(|l| l.0),
            selection_in_doc_order(session),
        )
    };
    api.selection_changed(host, id);
    Ok(json!({
        "document": id.0,
        "revision": revision,
        "active": active_out,
        "selected": selected_out,
    }))
}

const NEW_STYLE_TEMPLATE: &[u8] = b"Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1";

fn parse_ass_colour(text: &str) -> Colour {
    let trimmed = text.trim();
    let hex = trimmed
        .strip_prefix("&H")
        .or_else(|| trimmed.strip_prefix("&h"))
        .unwrap_or(trimmed)
        .trim_end_matches('&');
    let raw = u32::from_str_radix(hex, 16).unwrap_or(0);
    Colour {
        r: i64::from(raw & 0xFF),
        g: i64::from((raw >> 8) & 0xFF),
        b: i64::from((raw >> 16) & 0xFF),
        a: i64::from((raw >> 24) & 0xFF),
    }
}

fn int_field(value: i64) -> IntField {
    IntField {
        lexeme: value.to_string().into_bytes(),
        value,
    }
}

fn time_field(ms: i64) -> TimeField {
    TimeField {
        lexeme: ass_time_text(ms).into_bytes(),
        value: DocumentTime::from_microseconds(ms * 1000),
    }
}

fn fresh_line() -> Line {
    Line {
        layer: int_field(0),
        start: time_field(0),
        end: time_field(0),
        style: b"Default".to_vec(),
        margin_left: int_field(0),
        margin_right: int_field(0),
        margin_vertical: int_field(0),
        ..Line::default()
    }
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
                    && line.style.as_slice() != s.as_bytes()
                {
                    line.style = s.as_bytes().to_vec();
                    changed = true;
                }
            }
            "actor" => {
                if let Some(s) = v.as_str()
                    && line.actor.as_slice() != s.as_bytes()
                {
                    line.actor = s.as_bytes().to_vec();
                    changed = true;
                }
            }
            "effect" => {
                if let Some(s) = v.as_str()
                    && line.effect.as_slice() != s.as_bytes()
                {
                    line.effect = s.as_bytes().to_vec();
                    changed = true;
                }
            }
            "text" => {
                if let Some(s) = v.as_str()
                    && line.text.as_slice() != s.as_bytes()
                {
                    line.text = s.as_bytes().to_vec();
                    changed = true;
                }
            }
            "translation" => {
                if let Some(s) = v.as_str()
                    && line.translation.as_slice() != s.as_bytes()
                {
                    line.translation = s.as_bytes().to_vec();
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
        let bytes = || v.as_str().unwrap_or("").as_bytes().to_vec();
        match k.as_str() {
            "name" => style.name = bytes(),
            "fontname" => style.fontname = bytes(),
            "fontsize" => style.fontsize = bytes(),
            "primaryColour" => style.primary = parse_ass_colour(v.as_str().unwrap_or("")),
            "secondaryColour" => style.secondary = parse_ass_colour(v.as_str().unwrap_or("")),
            "outlineColour" => style.outline = parse_ass_colour(v.as_str().unwrap_or("")),
            "backColour" => style.back = parse_ass_colour(v.as_str().unwrap_or("")),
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

pub(crate) fn op_document_apply(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, revision, inserted, changed) = {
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
                return fail(errors::READ_ONLY, "A macro is running on the Document.");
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
                                    "cannot insert Line.".to_owned(),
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
                            let name = edit.get("name").and_then(Value::as_str).unwrap_or("");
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
                            let name = edit.get("name").and_then(Value::as_str).unwrap_or("");
                            if !doc.remove_style(name.as_bytes()) {
                                let mut d = Map::new();
                                d.insert("style".to_owned(), Value::String(name.to_owned()));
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
                            let key = edit.get("key").and_then(Value::as_str).unwrap_or("");
                            let current = doc.script_info(key.as_bytes());
                            match edit.get("value") {
                                Some(Value::String(val)) => {
                                    if current != Some(val.as_bytes()) {
                                        if !doc.set_script_info(
                                            key.as_bytes(),
                                            val.as_bytes().to_vec(),
                                        ) {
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
                docs.committed(id);
                (id, revision, inserted, true)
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
                    CommandRefusal::ReadOnly => {
                        fail(errors::READ_ONLY, "A macro is running on the Document.")
                    }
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
    Ok(json!({
        "revision": revision,
        "inserted": inserted,
        "changed": changed,
    }))
}

fn op_group_begin(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can group edits.");
    }
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let raw_name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Group");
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
        UndoGroupBegin::AlreadyOpen => fail(
            errors::INVALID_PARAMS,
            "A group is already open for this caller.",
        ),
        UndoGroupBegin::OtherCaller => fail(
            errors::BUSY,
            "Another caller has an open group on this Document.",
        ),
    }
}

fn op_group_end(api: &mut Api, host: &mut ApiHost<'_>, caller: &Caller) -> ApiResult {
    let Some(docs) = host.documents.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    match api.groups_mut().end(&caller.id, docs) {
        Some(steps) => Ok(json!({ "steps": steps })),
        None => fail(errors::INVALID_PARAMS, "No group is open."),
    }
}

fn effective_ai_excludes(host: &ApiHost<'_>, caller: &Caller) -> Vec<String> {
    let mut globs: Vec<String> = AI_EXCLUDE_DEFAULTS
        .iter()
        .map(|s| (*s).to_owned())
        .collect();
    if let Some(project) = host.project {
        globs.extend(project.ai_exclude(&caller.project));
    }
    globs
}

fn is_media_path(path: &str) -> bool {
    let Some(ext) = Path::new(path).extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    MEDIA_EXTENSIONS.contains(&lower.as_str())
}

fn resolve_folder(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    handle: &str,
) -> Option<GrantedFolder> {
    if let Some(grants) = api.caller_grants(&caller.id)
        && let Some(found) = grants.find_folder(handle)
    {
        return Some(found.clone());
    }
    if caller.reviewed && !caller.project.is_empty() && handle == PROJECT_FOLDER_HANDLE {
        let name = Path::new(&caller.project)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project")
            .to_owned();
        return Some(GrantedFolder {
            handle: PROJECT_FOLDER_HANDLE.to_owned(),
            name,
            path: caller.project.clone(),
            writable: host.review.is_some(),
        });
    }
    None
}

fn relative_from_root(root: &Path, real: &Path) -> Option<String> {
    let canon_root = std::fs::canonicalize(root).ok()?;
    let rel = real.strip_prefix(&canon_root).ok()?;
    let mut parts = Vec::new();
    for comp in rel.components() {
        parts.push(comp.as_os_str().to_str()?);
    }
    Some(parts.join("/"))
}

fn op_files_list(api: &Api, host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if let Some(folder_handle) = params.get("folder").and_then(Value::as_str) {
        let Some(folder) = resolve_folder(api, host, caller, folder_handle) else {
            return fail(
                errors::NOT_GRANTED,
                format!("Folder \"{folder_handle}\" is not granted."),
            );
        };
        let rel = params.get("path").and_then(Value::as_str).unwrap_or("");
        let real =
            path_inside(Path::new(&folder.path), rel).map_err(|msg| err(errors::REFUSED, msg))?;
        let excludes = if caller.reviewed {
            Some(effective_ai_excludes(host, caller))
        } else {
            None
        };
        if let Some(ref globs) = excludes
            && !rel.is_empty()
            && excluded_path(rel, true, globs)
        {
            return fail(errors::REFUSED, "Path is excluded for AI callers.");
        }
        let Some(listed) = folder_entries(Path::new(&folder.path), &real) else {
            return fail(errors::NOT_FOUND, "Folder path could not be listed.");
        };
        let mut entries = Vec::with_capacity(listed.entries.len());
        for entry in listed.entries {
            let child_rel = if rel.is_empty() {
                entry.name.clone()
            } else {
                format!("{rel}/{}", entry.name)
            };
            if let Some(ref globs) = excludes {
                if excluded_path(&child_rel, entry.folder, globs) {
                    continue;
                }
                if let Ok(resolved) = path_inside(Path::new(&folder.path), &child_rel)
                    && let Some(real_rel) = relative_from_root(Path::new(&folder.path), &resolved)
                    && excluded_path(&real_rel, entry.folder, globs)
                {
                    continue;
                }
            }
            entries.push(json!({
                "name": entry.name,
                "folder": entry.folder,
            }));
        }
        return Ok(json!({
            "entries": entries,
            "truncated": listed.truncated,
        }));
    }

    let mut files = Vec::new();
    let mut folders = Vec::new();
    if let Some(grants) = api.caller_grants(&caller.id) {
        for f in &grants.files {
            files.push(json!({
                "file": f.handle,
                "name": f.name,
                "access": if f.writable { "write" } else { "read" },
            }));
        }
        for d in &grants.folders {
            folders.push(json!({
                "folder": d.handle,
                "name": d.name,
                "access": if d.writable { "write" } else { "read" },
            }));
        }
    }
    if caller.reviewed && !caller.project.is_empty() {
        let name = Path::new(&caller.project)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("project");
        folders.push(json!({
            "folder": PROJECT_FOLDER_HANDLE,
            "name": name,
            "access": if host.review.is_some() { "write" } else { "read" },
        }));
    }
    Ok(json!({
        "files": files,
        "folders": folders,
    }))
}

fn op_files_read(api: &mut Api, host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(file_host) = host.files.as_deref() else {
        return fail(errors::UNAVAILABLE, "File access is not available.");
    };
    let as_base64 = params.get("encoding").and_then(Value::as_str) == Some("base64");
    let (handle, target_path) = if let Some(handle) = params.get("file").and_then(Value::as_str) {
        let Some(path) = api.granted_path(&caller.id, handle) else {
            return fail_with(
                errors::NOT_GRANTED,
                format!("No file \"{handle}\" was granted to this caller; see files.list."),
                json!({ "file": handle }),
            );
        };
        if caller.reviewed && is_media_path(path) {
            return fail_with(
                errors::REFUSED,
                "Media files are not sent as bytes to AI callers.",
                json!({ "reason": "media" }),
            );
        }
        (handle.to_owned(), path.to_owned())
    } else if let (Some(folder_handle), Some(rel)) = (
        params.get("folder").and_then(Value::as_str),
        params.get("path").and_then(Value::as_str),
    ) {
        let Some(folder) = resolve_folder(api, host, caller, folder_handle) else {
            return fail_with(
                errors::NOT_GRANTED,
                format!("Folder \"{folder_handle}\" is not granted."),
                json!({ "folder": folder_handle }),
            );
        };
        let real =
            path_inside(Path::new(&folder.path), rel).map_err(|msg| err(errors::REFUSED, msg))?;
        if caller.reviewed {
            let globs = effective_ai_excludes(host, caller);
            if excluded_path(rel, false, &globs) {
                return fail_with(
                    errors::REFUSED,
                    "Path is excluded for AI callers.",
                    json!({ "path": rel, "reason": "excluded" }),
                );
            }
            if let Some(real_rel) = relative_from_root(Path::new(&folder.path), &real)
                && excluded_path(&real_rel, false, &globs)
            {
                return fail_with(
                    errors::REFUSED,
                    "Target path is excluded for AI callers.",
                    json!({ "path": rel, "reason": "excluded" }),
                );
            }
            if is_media_path(rel) || is_media_path(&real.to_string_lossy()) {
                return fail_with(
                    errors::REFUSED,
                    "Media files are not sent as bytes to AI callers.",
                    json!({ "reason": "media" }),
                );
            }
        }
        let resolved = real.to_string_lossy().into_owned();
        let handle = api.grant_file(&caller.id, &resolved, folder.writable);
        (handle, resolved)
    } else {
        return fail_with(
            errors::INVALID_PARAMS,
            "Name a file, or a folder and a path.",
            json!({ "pointer": "" }),
        );
    };

    let Some(bytes) = file_host.read(&target_path, MAX_FILE_READ_BYTES + 1) else {
        return fail_with(
            errors::NOT_FOUND,
            "File could not be read.",
            json!({ "file": handle }),
        );
    };
    if bytes.len() > MAX_FILE_READ_BYTES {
        return fail_with(
            errors::REFUSED,
            "File is larger than 16 MiB.",
            json!({ "reason": "too_large" }),
        );
    }
    let size = bytes.len() as u64;
    if as_base64 {
        let mut obj = Map::new();
        obj.insert("file".to_owned(), Value::String(handle));
        obj.insert("size".to_owned(), Value::from(size));
        obj.insert("encoding".to_owned(), Value::String("base64".to_owned()));
        obj.insert("data".to_owned(), Value::String(b64_encode(&bytes)));
        Ok(Value::Object(obj))
    } else {
        let text = String::from_utf8(bytes).map_err(|_| {
            Box::new(ApiError::with_data(
                errors::REFUSED,
                "File is not UTF-8 text; read it as base64.",
                json!({ "reason": "not_text" }),
            ))
        })?;
        let mut obj = Map::new();
        obj.insert("file".to_owned(), Value::String(handle));
        obj.insert("size".to_owned(), Value::from(size));
        obj.insert("encoding".to_owned(), Value::String("utf8".to_owned()));
        obj.insert("data".to_owned(), Value::String(text));
        Ok(Value::Object(obj))
    }
}

fn canonical_or_raw(path: &str) -> PathBuf {
    let p = Path::new(path);
    weakly_canonical(p).unwrap_or_else(|_| p.to_path_buf())
}

fn open_in_a_tab(host: &ApiHost<'_>, path: &str) -> bool {
    let Some(docs) = host.documents.as_deref() else {
        return false;
    };
    let target = canonical_or_raw(path);
    docs.documents()
        .into_iter()
        .filter_map(|doc| doc.path)
        .any(|open| canonical_or_raw(&open) == target)
}

fn op_files_write(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let as_base64 = params.get("encoding").and_then(Value::as_str) == Some("base64");
    let raw_data = params.get("data").and_then(Value::as_str).unwrap_or("");
    let bytes = if as_base64 {
        b64_decode(raw_data.as_bytes()).ok_or_else(|| {
            Box::new(ApiError::with_data(
                errors::INVALID_PARAMS,
                "Parameter /data: not base64.",
                json!({ "pointer": "/data" }),
            ))
        })?
    } else {
        raw_data.as_bytes().to_vec()
    };
    if bytes.len() > MAX_FILE_READ_BYTES {
        return fail_with(
            errors::REFUSED,
            "The data is larger than 16 MiB.",
            json!({ "reason": "too_large" }),
        );
    }

    let (handle, file_name, target_path, via_folder) =
        if let Some(handle) = params.get("file").and_then(Value::as_str) {
            let Some(file) = api
                .caller_grants(&caller.id)
                .and_then(|g| g.find_file(handle))
            else {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!("No file \"{handle}\" was granted to this caller; see files.list."),
                    json!({ "file": handle }),
                );
            };
            if !file.writable {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!("\"{}\" was granted for reading only.", file.name),
                    json!({ "file": handle }),
                );
            }
            (
                handle.to_owned(),
                file.name.clone(),
                file.path.clone(),
                false,
            )
        } else if let (Some(folder_handle), Some(rel)) = (
            params.get("folder").and_then(Value::as_str),
            params.get("path").and_then(Value::as_str),
        ) {
            let Some(folder) = resolve_folder(api, host, caller, folder_handle) else {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!(
                        "No folder \"{folder_handle}\" was granted to this caller; see files.list."
                    ),
                    json!({ "folder": folder_handle }),
                );
            };
            if !folder.writable {
                return fail_with(
                    errors::NOT_GRANTED,
                    format!("\"{}\" was granted for reading only.", folder.name),
                    json!({ "folder": folder_handle }),
                );
            }
            let real = path_inside(Path::new(&folder.path), rel)
                .map_err(|msg| err(errors::REFUSED, msg))?;
            if caller.reviewed {
                let globs = effective_ai_excludes(host, caller);
                if excluded_path(rel, false, &globs) {
                    return fail_with(
                        errors::REFUSED,
                        "Path is excluded for AI callers.",
                        json!({ "path": rel, "reason": "excluded" }),
                    );
                }
                if let Some(real_rel) = relative_from_root(Path::new(&folder.path), &real)
                    && excluded_path(&real_rel, false, &globs)
                {
                    return fail_with(
                        errors::REFUSED,
                        "Target path is excluded for AI callers.",
                        json!({ "path": rel, "reason": "excluded" }),
                    );
                }
            }
            let resolved = real.to_string_lossy().into_owned();
            let handle = api.grant_file(&caller.id, &resolved, folder.writable);
            (handle, rel.to_owned(), resolved, true)
        } else {
            return fail_with(
                errors::INVALID_PARAMS,
                "Name a file, or a folder and a path.",
                json!({ "pointer": "" }),
            );
        };

    if caller.reviewed {
        if host.review.is_none() {
            return fail(errors::READ_ONLY, "AI writes require a review host.");
        }
        if open_in_a_tab(host, &target_path) {
            return fail_with(
                errors::REFUSED,
                format!("\"{file_name}\" is open in a tab; change it with document.apply."),
                json!({ "reason": "open_document" }),
            );
        }
        let review = host.review.as_deref_mut().expect("checked above");
        return review
            .stage_file_write(&handle, &file_name, &target_path, &bytes)
            .map_err(|msg| err(errors::REFUSED, msg));
    }

    let Some(file_host) = host.files.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "File access is not available.");
    };
    if via_folder && let Some(parent) = Path::new(&target_path).parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if !file_host.write(&target_path, &bytes) {
        return fail_with(
            errors::REFUSED,
            "File could not be written.",
            json!({ "reason": "not_written" }),
        );
    }
    Ok(json!({
        "file": handle,
        "size": bytes.len(),
    }))
}

fn op_skills_list(host: &ApiHost<'_>, caller: &Caller) -> ApiResult {
    if !caller.skills {
        return fail(errors::NOT_GRANTED, "Caller may not read skills.");
    }
    let Some(skills_host) = host.skills else {
        return fail(errors::UNAVAILABLE, "Skills are not available.");
    };
    let listed = skills_host.skills(Path::new(&caller.project));
    let out: Vec<Value> = listed
        .into_iter()
        .map(|s| {
            json!({
                "name": s.name,
                "origin": s.origin.as_str(),
                "files": s.files,
            })
        })
        .collect();
    Ok(json!({ "skills": out }))
}

fn op_skills_read(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.skills {
        return fail(errors::NOT_GRANTED, "Caller may not read skills.");
    }
    let Some(skills_host) = host.skills else {
        return fail(errors::UNAVAILABLE, "Skills are not available.");
    };
    let skill = params["skill"].as_str().unwrap_or("");
    let file = params
        .get("file")
        .and_then(Value::as_str)
        .unwrap_or("SKILL.md");
    let Some(text) = skills_host.read(
        Path::new(&caller.project),
        skill,
        file,
        MAX_SKILL_MD_BYTES + 1,
    ) else {
        return fail(errors::NOT_FOUND, "Skill file not found.");
    };
    if text.len() > MAX_SKILL_MD_BYTES {
        return fail(errors::REFUSED, "Skill file exceeds 256 KiB.");
    }
    Ok(json!({
        "skill": skill,
        "file": file,
        "text": text,
    }))
}

fn parse_problem_severity(s: &str) -> Option<ProblemSeverity> {
    match s {
        "hint" => Some(ProblemSeverity::Hint),
        "info" => Some(ProblemSeverity::Info),
        "warning" => Some(ProblemSeverity::Warning),
        "error" => Some(ProblemSeverity::Error),
        _ => None,
    }
}

fn utf16_to_byte(text: &str, offset: usize) -> Option<usize> {
    let mut u16_pos = 0usize;
    for (byte_idx, ch) in text.char_indices() {
        if u16_pos == offset {
            return Some(byte_idx);
        }
        u16_pos += ch.len_utf16();
        if u16_pos > offset {
            return None;
        }
    }
    (u16_pos == offset).then_some(text.len())
}

fn parse_problem_field(s: &str) -> ProblemField {
    match s {
        "translation" => ProblemField::Translation,
        "style" => ProblemField::Style,
        "actor" => ProblemField::Actor,
        "effect" => ProblemField::Effect,
        "timing" => ProblemField::Timing,
        _ => ProblemField::Text,
    }
}

struct FastU64Set {
    slots: Vec<u64>,
    mask: usize,
}

impl FastU64Set {
    fn from_json(arr: &[Value]) -> Self {
        let cap = (arr.len() * 2).next_power_of_two().max(8);
        let mask = cap - 1;
        let mut slots = vec![0u64; cap];
        for v in arr {
            if let Some(n) = v.as_u64()
                && n != 0
            {
                let mut i = (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) as usize) & mask;
                loop {
                    let cur = slots[i];
                    if cur == 0 || cur == n {
                        slots[i] = n;
                        break;
                    }
                    i = (i + 1) & mask;
                }
            }
        }
        Self { slots, mask }
    }

    #[inline]
    fn contains(&self, n: u64) -> bool {
        if n == 0 {
            return false;
        }
        let mut i = (n.wrapping_mul(0x9e37_79b9_7f4a_7c15) as usize) & self.mask;
        loop {
            let cur = self.slots[i];
            if cur == n {
                return true;
            }
            if cur == 0 {
                return false;
            }
            i = (i + 1) & self.mask;
        }
    }
}

fn op_problems_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let Some(problems) = host.problems.as_deref() else {
        return fail(errors::UNAVAILABLE, "Problems store is not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let revision = session.revision();
    let line_set = params
        .get("lines")
        .and_then(Value::as_array)
        .map(|arr| FastU64Set::from_json(arr));
    let severity = params
        .get("severity")
        .and_then(Value::as_str)
        .and_then(parse_problem_severity);
    let source = params.get("source").and_then(Value::as_str);
    let group = params.get("set").and_then(Value::as_str);
    let include_stale = params
        .get("includeStale")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    let mut out = Vec::with_capacity(problems.count_for_doc(id.0));
    problems.for_each_matching_in_doc(
        id.0,
        Some(session.document()),
        Some(revision),
        ProblemQuery {
            severity,
            source,
            group,
            include_stale,
        },
        |lid| line_set.as_ref().is_none_or(|s| s.contains(lid.0)),
        |p| {
            let mut obj = Map::new();
            obj.insert("id".to_owned(), Value::from(format!("p{}", p.id)));
            if !p.code.is_empty() {
                obj.insert("code".to_owned(), Value::from(p.code));
            }
            if p.field != "text" {
                obj.insert("field".to_owned(), Value::from(p.field));
            }
            if let Some(from) = p.from {
                obj.insert("from".to_owned(), Value::from(from));
            }
            obj.insert("line".to_owned(), Value::from(p.line));
            obj.insert("message".to_owned(), Value::from(p.message));
            obj.insert("severity".to_owned(), Value::from(p.severity));
            let mut src_obj = Map::new();
            src_obj.insert("kind".to_owned(), Value::from("plugin"));
            src_obj.insert("id".to_owned(), Value::from(p.source_id));
            src_obj.insert("set".to_owned(), Value::from(p.group));
            src_obj.insert("name".to_owned(), Value::from(p.source));
            obj.insert("source".to_owned(), Value::Object(src_obj));
            if let Some(to) = p.to {
                obj.insert("to".to_owned(), Value::from(to));
            }
            out.push(Value::Object(obj));
        },
    );
    let mut res = Map::new();
    res.insert("document".to_owned(), Value::from(id.0));
    res.insert("revision".to_owned(), Value::from(revision));
    res.insert("problems".to_owned(), Value::Array(out));
    Ok(Value::Object(res))
}

fn op_problems_set(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can set problems.");
    }
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let session = docs.session(id).unwrap();
    let current_rev = session.revision();
    if let Some(rev) = params.get("revision").and_then(Value::as_u64)
        && rev != current_rev
    {
        return fail_with(
            errors::STALE_REVISION,
            "Document revision changed.",
            json!({ "revision": current_rev }),
        );
    }
    let doc = session.document();
    let group = params
        .get("set")
        .and_then(Value::as_str)
        .unwrap_or("default")
        .to_owned();
    let mut batch = Vec::new();
    let mut rows = Vec::new();
    for item in params["problems"].as_array().into_iter().flatten() {
        let Some(raw_line) = item.get("line").and_then(Value::as_u64) else {
            return fail(errors::INVALID_PARAMS, "Problem requires a line.");
        };
        let lid = LineId(raw_line);
        let Some(line) = doc.line(lid) else {
            return fail(errors::NOT_FOUND, format!("Line {raw_line} was not found."));
        };
        let field = item
            .get("field")
            .and_then(Value::as_str)
            .map(parse_problem_field)
            .unwrap_or(ProblemField::Text);
        let field_bytes = match field {
            ProblemField::Translation => line.translation.as_slice(),
            _ => line.text.as_slice(),
        };
        let field_str = String::from_utf8_lossy(field_bytes);
        let u16_len = field_str.encode_utf16().count();
        let from = item.get("from").and_then(Value::as_u64).map(|n| n as usize);
        let to = item.get("to").and_then(Value::as_u64).map(|n| n as usize);
        match (from, to) {
            (Some(a), Some(b)) => {
                if a > b || b > u16_len {
                    return fail(
                        errors::INVALID_PARAMS,
                        "Problem range is outside the line text.",
                    );
                }
            }
            (None, None) => {}
            _ => {
                return fail(
                    errors::INVALID_PARAMS,
                    "Problem must give both from and to, or neither.",
                );
            }
        }
        let Some(severity) = item
            .get("severity")
            .and_then(Value::as_str)
            .and_then(parse_problem_severity)
        else {
            return fail(errors::INVALID_PARAMS, "Invalid problem severity.");
        };
        let mut fixes = Vec::new();
        if let Some(arr) = item.get("fixes").and_then(Value::as_array) {
            for f in arr {
                let title = f
                    .get("title")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let mut edits = Vec::new();
                for e in f["edits"].as_array().into_iter().flatten() {
                    let ef = e["from"].as_u64().unwrap_or(0) as usize;
                    let et = e["to"].as_u64().unwrap_or(0) as usize;
                    if ef > et || et > u16_len {
                        return fail(
                            errors::INVALID_PARAMS,
                            "Fix edit range is outside the line text.",
                        );
                    }
                    let insert = e["insert"].as_str().unwrap_or("").to_owned();
                    edits.push(ProblemEdit {
                        from: ef,
                        to: et,
                        insert,
                    });
                }
                fixes.push(ProblemFix { title, edits });
            }
        }
        rows.push(doc.row(lid).unwrap_or(lid.0 as usize));
        batch.push(Problem {
            line: lid,
            field,
            from,
            to,
            severity,
            message: item["message"].as_str().unwrap_or("").to_owned(),
            code: item
                .get("code")
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_owned(),
            fixes,
            against: field_bytes.to_vec(),
        });
    }
    let count = batch.len();
    let Some(problems) = host.problems.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Problems store is not available.");
    };
    let label = if caller.label.is_empty() {
        caller.id.clone()
    } else {
        caller.label.clone()
    };
    let source_key = caller.plugin_id().unwrap_or(&caller.id).to_owned();
    problems.set_with_rows(
        caller.id.clone(),
        source_key,
        label,
        id.0,
        group,
        batch,
        rows,
        Some(current_rev),
    );
    Ok(json!({ "document": id.0, "count": count }))
}

fn op_problems_clear(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can clear problems.");
    }
    let doc_id = params.get("document").and_then(Value::as_u64);
    let group = params.get("set").and_then(Value::as_str);
    let Some(problems) = host.problems.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Problems store is not available.");
    };
    let cleared = problems.clear(&caller.id, doc_id, group);
    Ok(json!({ "cleared": cleared }))
}

fn op_problems_fix(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let prob_id = params["problem"].as_str().unwrap_or("");
    let fix_idx = params["fix"].as_u64().unwrap_or(u64::MAX) as usize;
    let Some(problems) = host.problems.as_deref() else {
        return fail(errors::UNAVAILABLE, "Problems store is not available.");
    };
    let Some(found) = problems.find_by_id(id.0, prob_id) else {
        return fail(
            errors::NOT_FOUND,
            format!("Problem \"{prob_id}\" not found."),
        );
    };
    let Some(fix) = found.fixes.get(fix_idx) else {
        return fail(errors::INVALID_PARAMS, "Fix index is out of range.");
    };
    let line_id = found.line;
    let field = found.field;
    let against = found.against.to_vec();
    let was_stale = found.stale;
    let title = fix.title.clone();
    let edits = fix.edits.clone();

    let docs_mut = host.documents.as_deref_mut().unwrap();
    let session = docs_mut.session_mut(id).unwrap();
    if session.is_read_only() {
        return fail(errors::READ_ONLY, "Document is read-only.");
    }
    if session.is_protected() {
        return fail(errors::PROTECTED, "Document is protected.");
    }
    let Some(existing) = session.document().line(line_id) else {
        return fail(errors::STALE_REVISION, "Line no longer exists.");
    };
    let current_bytes = match field {
        ProblemField::Translation => existing.translation.as_slice(),
        _ => existing.text.as_slice(),
    };
    if was_stale || (!against.is_empty() && current_bytes != against.as_slice()) {
        return fail(
            errors::STALE_REVISION,
            "Line changed since problem was set.",
        );
    }
    let current_str = std::str::from_utf8(current_bytes)
        .map_err(|_| err(errors::INVALID_PARAMS, "Line text is not valid UTF-8."))?;
    let mut byte_edits: Vec<(usize, usize, &str)> = Vec::with_capacity(edits.len());
    for e in &edits {
        let Some(bs) = utf16_to_byte(current_str, e.from) else {
            return fail(errors::INVALID_PARAMS, "Fix start offset is invalid.");
        };
        let Some(be) = utf16_to_byte(current_str, e.to) else {
            return fail(errors::INVALID_PARAMS, "Fix end offset is invalid.");
        };
        if bs > be {
            return fail(errors::INVALID_PARAMS, "Fix range is inverted.");
        }
        byte_edits.push((bs, be, e.insert.as_str()));
    }
    byte_edits.sort_by_key(|&(bs, be, _)| (bs, be));
    for w in byte_edits.windows(2) {
        if w[0].1 > w[1].0 {
            return fail(errors::INVALID_PARAMS, "Fix edits overlap.");
        }
    }
    let mut new_text = current_str.to_owned();
    for (bs, be, insert) in byte_edits.into_iter().rev() {
        new_text.replace_range(bs..be, insert);
    }
    let rev = session.revision();
    let mut touches = BTreeSet::new();
    touches.insert(line_id);
    let cmd = Command::new(
        title.into_bytes(),
        rev,
        touches,
        false,
        |doc: &mut SubtitleDocument| {
            let Some(existing) = doc.line(line_id) else {
                return false;
            };
            let mut updated = (**existing).clone();
            match field {
                ProblemField::Translation => {
                    if updated.translation == new_text.as_bytes() {
                        return false;
                    }
                    updated.translation = new_text.into_bytes();
                }
                _ => {
                    if updated.text == new_text.as_bytes() {
                        return false;
                    }
                    updated.text = new_text.into_bytes();
                }
            }
            updated.edited = true;
            updated.unparsed = false;
            doc.replace_line(SharedLine::new(updated))
        },
    );
    let changed = session.run(cmd).is_ok();
    let new_rev = session.revision();
    if changed {
        docs_mut.committed(id);
    }
    Ok(json!({
        "revision": new_rev,
        "inserted": [],
        "changed": changed,
    }))
}

fn parse_mark_kind(colour: &str) -> RowMarkKind {
    match colour {
        "warning" | "muted" => RowMarkKind::Changed,
        "danger" => RowMarkKind::Removed,
        "success" => RowMarkKind::Added,
        _ => RowMarkKind::ReviewThread {
            thread_id: colour.to_owned(),
        },
    }
}

fn op_marks_set(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can set row marks.");
    }
    let doc_id = if let Some(docs) = host.documents.as_deref() {
        let id = resolve_document(docs, caller, params)?;
        let doc = docs.session(id).unwrap().document();
        for item in params["marks"].as_array().into_iter().flatten() {
            let line = LineId(item["line"].as_u64().unwrap_or(0));
            if doc.line(line).is_none() {
                return fail(errors::NOT_FOUND, format!("Line {} was not found.", line.0));
            }
        }
        id
    } else {
        DocumentId(params.get("document").and_then(Value::as_u64).unwrap_or(0))
    };
    let Some(marks) = host.marks.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Row marks are not available.");
    };
    let mut owned = Vec::new();
    let mut new_marks = Vec::new();
    for item in params["marks"].as_array().into_iter().flatten() {
        let line_num = item["line"].as_u64().unwrap_or(0);
        let colour = item["colour"].as_str().unwrap_or("accent").to_owned();
        let tooltip = item
            .get("tooltip")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let kind = parse_mark_kind(&colour);
        owned.push(OwnedMark {
            line: line_num,
            colour,
            tooltip: tooltip.clone(),
        });
        new_marks.push(RowMark {
            line: LineId(line_num),
            kind,
            command_id: (!tooltip.is_empty()).then_some(Cow::Owned(tooltip)),
        });
    }
    let count = owned.len();
    api.marks_mut().insert((caller.id.clone(), doc_id.0), owned);
    marks.replace_source(caller.id.clone(), new_marks);
    Ok(json!({ "document": doc_id.0, "marked": count }))
}

fn op_marks_clear(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can clear row marks.");
    }
    let doc_id = if let Some(docs) = host.documents.as_deref() {
        resolve_document(docs, caller, params)?
    } else {
        DocumentId(params.get("document").and_then(Value::as_u64).unwrap_or(0))
    };
    let Some(marks) = host.marks.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Row marks are not available.");
    };
    if let Some(lines) = params.get("lines").and_then(Value::as_array) {
        let remove: HashSet<u64> = lines.iter().filter_map(Value::as_u64).collect();
        let entry = api
            .marks_mut()
            .entry((caller.id.clone(), doc_id.0))
            .or_default();
        entry.retain(|m| !remove.contains(&m.line));
        let kept: Vec<RowMark> = entry
            .iter()
            .map(|m| RowMark {
                line: LineId(m.line),
                kind: parse_mark_kind(&m.colour),
                command_id: (!m.tooltip.is_empty()).then_some(Cow::Owned(m.tooltip.clone())),
            })
            .collect();
        marks.replace_source(caller.id.clone(), kept);
    } else {
        api.marks_mut().remove(&(caller.id.clone(), doc_id.0));
        marks.clear_source(&caller.id);
    }
    Ok(json!({ "document": doc_id.0 }))
}

fn op_marks_list(api: &Api, host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can list row marks.");
    }
    if host.marks.is_none() {
        return fail(errors::UNAVAILABLE, "Row marks are not available.");
    }
    let doc_id = if let Some(docs) = host.documents.as_deref() {
        resolve_document(docs, caller, params)?
    } else {
        DocumentId(params.get("document").and_then(Value::as_u64).unwrap_or(0))
    };
    let out: Vec<Value> = api
        .marks_ref()
        .get(&(caller.id.clone(), doc_id.0))
        .into_iter()
        .flatten()
        .map(|m| {
            json!({
                "line": m.line,
                "colour": m.colour,
                "tooltip": m.tooltip,
            })
        })
        .collect();
    Ok(json!({ "document": doc_id.0, "marks": out }))
}

fn op_presence_set_text(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.presence {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have presence permission.",
        );
    }
    let Some(presence) = host.presence.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Presence is not available.");
    };
    let text = params.get("text").and_then(Value::as_str).unwrap_or("");
    if text.chars().any(|c| c.is_control()) {
        return fail(
            errors::INVALID_PARAMS,
            "Presence text must be a single line.",
        );
    }
    let truncated: String = text.chars().take(MAX_PRESENCE_CHARS).collect();
    presence.set_plugin_text(&caller.id, &truncated);
    Ok(json!({ "text": truncated }))
}

fn is_safe_vcs_ref(r: &str) -> bool {
    !r.is_empty()
        && !r.starts_with('-')
        && !r.contains("..")
        && !r.contains('\0')
        && !r.contains('\\')
        && !r.starts_with('/')
        && !r.chars().any(|c| c.is_whitespace() || c.is_control())
}

fn op_vcs_refs(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.vcs_read {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have vcs.read permission.",
        );
    }
    let Some(vcs) = host.vcs else {
        return fail(errors::UNAVAILABLE, "Git / VCS is not available.");
    };
    let root = if let Some(docs) = host.documents.as_deref()
        && let Ok(id) = resolve_document(docs, caller, params)
        && let Some(path) = docs.path(id)
    {
        Path::new(&path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_else(|| caller.project.clone())
    } else if !caller.project.is_empty() {
        caller.project.clone()
    } else if let Some(proj) = host.project.and_then(|p| p.project()) {
        proj.root
    } else {
        return fail(errors::NOT_FOUND, "No repository folder found.");
    };
    let refs = vcs.refs(&root).map_err(|msg| err(errors::REFUSED, msg))?;
    let out: Vec<Value> = refs
        .into_iter()
        .map(|r| json!({ "name": r.name, "commit": r.commit, "kind": r.kind }))
        .collect();
    Ok(json!({ "refs": out }))
}

fn op_vcs_show(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.vcs_read {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have vcs.read permission.",
        );
    }
    let Some(vcs) = host.vcs else {
        return fail(errors::UNAVAILABLE, "Git / VCS is not available.");
    };
    let rev = params["ref"].as_str().unwrap_or("");
    if !is_safe_vcs_ref(rev) {
        return fail(errors::INVALID_PARAMS, "Ref is refused.");
    }
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(doc_path) = docs.path(id) else {
        return fail(errors::NOT_FOUND, "Document has not been saved.");
    };
    let root = if !caller.project.is_empty() {
        caller.project.clone()
    } else {
        Path::new(&doc_path)
            .parent()
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default()
    };
    let bytes = vcs
        .show(&root, rev, &doc_path)
        .map_err(|msg| err(errors::REFUSED, msg))?;
    let text = String::from_utf8_lossy(&bytes).into_owned();
    Ok(json!({ "ref": rev, "text": text }))
}

fn op_plugins_list(host: &ApiHost<'_>) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    let out: Vec<Value> = plugins
        .plugins()
        .into_iter()
        .map(|p| {
            let cmds: Vec<Value> = p
                .commands
                .into_iter()
                .map(|c| {
                    let cmd_id = if c.id.starts_with("plugin.") {
                        c.id
                    } else {
                        format!("plugin.{}.{}", p.id, c.id)
                    };
                    json!({ "command": cmd_id, "title": c.title })
                })
                .collect();
            let tier = if p.tier == "unrestricted" {
                "unrestricted"
            } else {
                "restricted"
            };
            json!({
                "id": p.id,
                "name": p.name,
                "version": p.version,
                "description": "",
                "source": "file",
                "signed": false,
                "enabled": p.enabled,
                "tier": tier,
                "revoked": false,
                "commands": cmds,
            })
        })
        .collect();
    Ok(json!({ "plugins": out }))
}

fn op_plugins_manifest(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    let id = params["plugin"].as_str().unwrap_or("");
    let Some(manifest) = plugins.manifest(id) else {
        return fail(
            errors::NOT_FOUND,
            format!("Plugin \"{id}\" is not installed."),
        );
    };
    Ok(json!({ "plugin": id, "manifest": manifest }))
}

fn op_plugins_scaffold(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    let id = params["plugin"].as_str().unwrap_or("");
    let files: Vec<PluginFile> = params
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|f| {
            Some(PluginFile {
                path: f.get("path")?.as_str()?.to_owned(),
                content: f
                    .get("text")
                    .or_else(|| f.get("content"))?
                    .as_str()?
                    .to_owned(),
            })
        })
        .collect();
    let res = plugins
        .scaffold(id, &files)
        .map_err(|msg| err(errors::REFUSED, msg))?;
    Ok(json!({
        "id": res.id,
        "package": res.package,
        "digest": res.digest,
    }))
}

fn review_to_json(r: crate::host::PluginReview) -> Value {
    let files: Vec<Value> = r
        .files
        .into_iter()
        .map(|f| json!({ "path": f.path, "content": f.content }))
        .collect();
    json!({
        "id": r.id,
        "name": r.name,
        "version": r.version,
        "change": r.change,
        "installedVersion": r.installed_version,
        "fullTrust": r.full_trust,
        "needsRetrust": r.needs_retrust,
        "keyId": r.key_id,
        "pinnedKeyId": r.pinned_key_id,
        "permissions": r.permissions,
        "commands": r.commands,
        "files": files,
        "digest": r.digest,
    })
}

fn op_plugins_review(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    let package = if let Some(pkg) = params.get("package").and_then(Value::as_str) {
        pkg.to_owned()
    } else if let Some(id) = params.get("plugin").and_then(Value::as_str) {
        let Some(pkg) = plugins.scaffolded_package(id) else {
            return fail(errors::NOT_FOUND, "No scaffolded package for that plugin.");
        };
        pkg
    } else {
        return fail(errors::INVALID_PARAMS, "Provide package or plugin.");
    };
    let review = plugins
        .review(&package)
        .map_err(|msg| err(errors::REFUSED, msg))?;
    Ok(review_to_json(review))
}

fn op_plugins_install(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    if caller.approved_package.is_empty() {
        return fail(
            errors::NOT_GRANTED,
            "User approval is required to install a plugin package.",
        );
    }
    let package = if let Some(pkg) = params.get("file").and_then(Value::as_str) {
        pkg.to_owned()
    } else if let Some(id) = params.get("plugin").and_then(Value::as_str) {
        let Some(pkg) = plugins.scaffolded_package(id) else {
            return fail(errors::NOT_FOUND, "No scaffolded package for that plugin.");
        };
        pkg
    } else {
        return fail(errors::INVALID_PARAMS, "Provide file or plugin.");
    };
    let review = plugins
        .install(&package, &caller.approved_package)
        .map_err(|msg| err(errors::REFUSED, msg))?;
    Ok(review_to_json(review))
}

fn op_plugins_run(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    let id = params["plugin"].as_str().unwrap_or("");
    let command = params["command"].as_str().unwrap_or("");
    let via = if caller.reviewed || caller.id.starts_with("ai:") {
        "ai"
    } else {
        "api"
    };
    let res = plugins.run(id, command, via);
    if !res.ok {
        return match res.reason {
            Some(reason) => fail_with(errors::REFUSED, res.message, json!({ "reason": reason })),
            None => fail(errors::REFUSED, res.message),
        };
    }
    Ok(json!({ "ok": true, "message": res.message }))
}

fn op_status_items_set(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can set status items.");
    }
    let Some(plugins) = host.plugins.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Plugins are not available.");
    };
    let item_id = params["item"].as_str().unwrap_or("").to_owned();
    let change = StatusItemChange {
        id: item_id.clone(),
        text: params
            .get("text")
            .and_then(Value::as_str)
            .map(str::to_owned),
        icon: params
            .get("icon")
            .and_then(Value::as_str)
            .map(str::to_owned),
        tooltip: params
            .get("tooltip")
            .and_then(Value::as_str)
            .map(str::to_owned),
        tone: params
            .get("tone")
            .and_then(Value::as_str)
            .map(str::to_owned),
        visible: params.get("visible").and_then(Value::as_bool),
    };
    match plugins.set_status_item(&caller.id, &change) {
        StatusItemSet::Set => Ok(json!({ "item": item_id })),
        StatusItemSet::NotRunning => fail(errors::UNAVAILABLE, "Plugin is not running."),
        StatusItemSet::UnknownItem => fail(errors::NOT_FOUND, "Unknown status item."),
        StatusItemSet::Empty => fail(errors::INVALID_PARAMS, "Status item change is empty."),
    }
}

fn op_formats_list(host: &ApiHost<'_>) -> ApiResult {
    let out: Vec<Value> = crate::formats::all_formats(host)
        .into_iter()
        .map(|f| {
            let mut obj = json!({
                "id": f.id,
                "title": f.name,
                "extensions": f.extensions,
                "import": f.can_import,
                "export": f.can_export,
            });
            if !f.plugin.is_empty() {
                obj["plugin"] = Value::String(f.plugin);
            }
            obj
        })
        .collect();
    Ok(json!({ "formats": out }))
}

fn op_project_info(host: &ApiHost<'_>) -> ApiResult {
    let Some(project) = host.project else {
        return fail(errors::UNAVAILABLE, "Project information is not available.");
    };
    match project.project() {
        Some(state) => Ok(json!({
            "project": {
                "name": state.name,
                "hasProjectFile": state.has_project_file,
            }
        })),
        None => Ok(json!({ "project": null })),
    }
}

fn op_commands_list(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(commands) = host.commands.as_deref() else {
        return fail(errors::UNAVAILABLE, "Commands are not available.");
    };
    let window_filter = params.get("window").and_then(Value::as_str);
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let matches_query = |id: &str, name: &str| -> bool {
        let Some(q) = &query else {
            return true;
        };
        id.to_ascii_lowercase().contains(q) || name.to_ascii_lowercase().contains(q)
    };

    let mut out = Vec::new();
    for id in commands.list_commands() {
        let Some(st) = commands.state(&id) else {
            continue;
        };
        let win = if st.window.is_empty() {
            "global"
        } else {
            st.window.as_str()
        };
        if window_filter.is_some_and(|w| w != win) {
            continue;
        }
        let name = if st.name.is_empty() {
            id.as_str()
        } else {
            st.name.as_str()
        };
        if !matches_query(&id, name) {
            continue;
        }
        let mut obj = json!({
            "command": id,
            "name": name,
            "window": win,
            "enabled": st.enabled,
            "keys": st.keys,
            "kind": "hotkey",
        });
        if !st.enabled && !st.disabled_reason.is_empty() {
            obj["disabledReason"] = Value::String(st.disabled_reason);
        }
        out.push(obj);
    }

    if window_filter.is_none_or(|w| w == "global") {
        if let Some(automation) = host.automation.as_deref() {
            for m in automation.macros() {
                let cmd_id = format!("macro:{}:{}", m.file, m.ordinal);
                if !matches_query(&cmd_id, &m.macro_name) {
                    continue;
                }
                let mut obj = json!({
                    "command": cmd_id,
                    "name": m.macro_name,
                    "window": "global",
                    "enabled": m.enabled,
                    "keys": m.keys,
                    "kind": "macro",
                    "file": m.file,
                    "macro": m.macro_name,
                });
                if !m.enabled && !m.disabled_reason.is_empty() {
                    obj["disabledReason"] = Value::String(m.disabled_reason);
                }
                out.push(obj);
            }
        }
        if let Some(plugins) = host.plugins.as_deref() {
            for p in plugins.plugins() {
                if !p.enabled {
                    continue;
                }
                for c in p.commands {
                    let cmd_id = format!("plugin.{}.{}", p.id, c.id);
                    if !matches_query(&cmd_id, &c.title) {
                        continue;
                    }
                    let mut obj = json!({
                        "command": cmd_id,
                        "name": c.title,
                        "window": "global",
                        "enabled": c.enabled,
                        "keys": c.keys,
                        "kind": "plugin",
                    });
                    if !c.enabled && !c.disabled_reason.is_empty() {
                        obj["disabledReason"] = Value::String(c.disabled_reason);
                    }
                    out.push(obj);
                }
            }
        }
    }
    Ok(json!({ "commands": out }))
}

fn op_commands_run(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let id = params["command"].as_str().unwrap_or("");
    if let Some(rest) = id.strip_prefix("macro:") {
        let Some((file, ord_str)) = rest.rsplit_once(':') else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown macro command \"{id}\"."),
                json!({ "command": id }),
            );
        };
        let Ok(ordinal) = ord_str.parse::<usize>() else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown macro command \"{id}\"."),
                json!({ "command": id }),
            );
        };
        let Some(automation) = host.automation.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "Automation is not available.");
        };
        let Some(found) = automation
            .macros()
            .into_iter()
            .find(|m| m.file == file && m.ordinal == ordinal)
        else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown macro command \"{id}\"."),
                json!({ "command": id }),
            );
        };
        let req = MacroRequest {
            file: found.file,
            macro_name: found.macro_name,
            show_answered: false,
            answers: Vec::new(),
        };
        return match automation.run_macro(req) {
            Ok(_) => Ok(json!({ "command": id, "ran": true })),
            Err(why) => macro_start_error(why),
        };
    }

    if let Some(rest) = id.strip_prefix("plugin.") {
        let Some((plugin_id, cmd_name)) = rest.rsplit_once('.') else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown plugin command \"{id}\"."),
                json!({ "command": id }),
            );
        };
        if caller.plugin_id() == Some(plugin_id) {
            return fail(
                errors::REFUSED,
                "A plugin cannot run its own command through commands.run.",
            );
        }
        let Some(plugins) = host.plugins.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "Plugins are not available.");
        };
        let via = if caller.reviewed || caller.id.starts_with("ai:") {
            "ai"
        } else {
            "api"
        };
        let res = plugins.run(plugin_id, cmd_name, via);
        if !res.ok {
            return match res.reason {
                Some(reason) => {
                    fail_with(errors::REFUSED, res.message, json!({ "reason": reason }))
                }
                None => fail(errors::REFUSED, res.message),
            };
        }
        return Ok(json!({ "command": id, "ran": true }));
    }

    let before_target = host.documents.as_deref().and_then(|docs| {
        let tid = docs.editing_target()?;
        let rev = docs.session(tid)?.revision();
        Some((tid, rev))
    });
    let ran = {
        let Some(commands) = host.commands.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "Commands are not available.");
        };
        let Some(st) = commands.state(id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown command \"{id}\"."),
                json!({ "command": id }),
            );
        };
        if !st.enabled {
            return fail_with(
                errors::REFUSED,
                st.disabled_reason,
                json!({ "reason": "disabled" }),
            );
        }
        commands.run(id)
    };
    if let Some((tid, rev_before)) = before_target
        && let Some(docs) = host.documents.as_deref()
        && docs
            .session(tid)
            .is_some_and(|s| s.revision() != rev_before)
    {
        api.document_changed(host, tid);
    }
    api.command_ran(id, ran);
    if !ran {
        return fail(errors::REFUSED, format!("Command \"{id}\" did not run."));
    }
    Ok(json!({ "command": id, "ran": true }))
}

fn panel_to_json(p: &PanelState) -> Value {
    json!({
        "panel": p.id,
        "title": p.title,
        "open": p.open,
        "floating": p.floating,
        "focused": p.focused,
    })
}

fn op_panels_list(host: &ApiHost<'_>) -> ApiResult {
    let Some(panels) = host.panels.as_deref() else {
        return fail(errors::UNAVAILABLE, "Panels are not available.");
    };
    let out: Vec<Value> = panels.panels().iter().map(panel_to_json).collect();
    Ok(json!({ "panels": out }))
}

fn op_panels_set_open(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    params: &Value,
    open: bool,
) -> ApiResult {
    let id = params["panel"].as_str().unwrap_or("");
    let (changed, state) = {
        let Some(panels) = host.panels.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "Panels are not available.");
        };
        let before = panels.panels();
        if !panels.set_open(id, open) {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown panel \"{id}\"."),
                json!({ "panel": id }),
            );
        }
        let after = panels.panels();
        let mut changed = Vec::new();
        for p in &after {
            if before.iter().find(|b| b.id == p.id) != Some(p) {
                changed.push(p.id.clone());
            }
        }
        let Some(state) = after.into_iter().find(|p| p.id == id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown panel \"{id}\"."),
                json!({ "panel": id }),
            );
        };
        (changed, state)
    };
    for panel_id in &changed {
        api.panel_changed(host, panel_id);
    }
    Ok(panel_to_json(&state))
}

fn op_panels_focus(api: &mut Api, host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let id = params["panel"].as_str().unwrap_or("");
    let (changed, state) = {
        let Some(panels) = host.panels.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "Panels are not available.");
        };
        let before = panels.panels();
        if !panels.focus(id) {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown panel \"{id}\"."),
                json!({ "panel": id }),
            );
        }
        let after = panels.panels();
        let mut changed = Vec::new();
        for p in &after {
            if before.iter().find(|b| b.id == p.id) != Some(p) {
                changed.push(p.id.clone());
            }
        }
        let Some(state) = after.into_iter().find(|p| p.id == id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("Unknown panel \"{id}\"."),
                json!({ "panel": id }),
            );
        };
        (changed, state)
    };
    for panel_id in &changed {
        api.panel_changed(host, panel_id);
    }
    Ok(panel_to_json(&state))
}

fn is_hidden_setting_for_ai(key: &str) -> bool {
    key.starts_with("privacy.") || key.starts_with("recent.")
}

fn setting_value_matches_type(value: &Value, expected: &str) -> bool {
    match expected {
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "stringList" => value
            .as_array()
            .is_some_and(|arr| arr.iter().all(Value::is_string)),
        _ => true,
    }
}

fn op_settings_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(settings) = host.settings.as_deref() else {
        return fail(errors::UNAVAILABLE, "Settings are not available.");
    };
    let prefix = params.get("prefix").and_then(Value::as_str).unwrap_or("");
    let out: Vec<Value> = settings
        .list(!caller.reviewed)
        .into_iter()
        .filter(|s| {
            !s.secret
                && s.key.starts_with(prefix)
                && (!caller.reviewed || !is_hidden_setting_for_ai(&s.key))
        })
        .map(|s| {
            let scope = if s.scope.is_empty() {
                "profile"
            } else {
                s.scope.as_str()
            };
            let source = if s.source.is_empty() {
                "app"
            } else {
                s.source.as_str()
            };
            let mut obj = json!({
                "setting": s.key,
                "type": s.setting_type,
                "scope": scope,
                "default": s.default_value,
                "value": s.value,
                "source": source,
                "projectable": s.projectable,
            });
            if !s.title.is_empty() {
                obj["title"] = Value::String(s.title);
            }
            obj
        })
        .collect();
    Ok(json!({ "settings": out }))
}

fn op_settings_get(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(settings) = host.settings.as_deref() else {
        return fail(errors::UNAVAILABLE, "Settings are not available.");
    };
    let mut values = Map::new();
    for raw in params["settings"].as_array().into_iter().flatten() {
        let key = raw.as_str().unwrap_or("");
        if settings.is_secret(key) {
            return fail_with(
                errors::REFUSED,
                format!("\"{key}\" is a secret; only its plugin reads it."),
                json!({ "setting": key, "reason": "private" }),
            );
        }
        if !settings.has_setting(key) {
            return fail_with(
                errors::NOT_FOUND,
                format!("No setting is named \"{key}\"."),
                json!({ "setting": key }),
            );
        }
        if caller.reviewed && is_hidden_setting_for_ai(key) {
            return fail_with(
                errors::REFUSED,
                format!(
                    "AI callers can't read \"{key}\": privacy.* and recent.* settings stay private."
                ),
                json!({ "setting": key, "reason": "private" }),
            );
        }
        let Some(val) = settings.get(key, !caller.reviewed) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No setting is named \"{key}\"."),
                json!({ "setting": key }),
            );
        };
        values.insert(key.to_owned(), val);
    }
    Ok(json!({ "values": values }))
}

fn op_settings_set(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(settings) = host.settings.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Settings are not available.");
    };
    let key = params["setting"].as_str().unwrap_or("");
    if caller.reviewed && key == "ai.exclude" {
        return fail(
            errors::NOT_GRANTED,
            "AI callers may not modify this setting.",
        );
    }
    if settings.is_secret(key) {
        return fail_with(
            errors::REFUSED,
            format!("\"{key}\" is a secret; only its plugin changes it."),
            json!({ "setting": key, "reason": "private" }),
        );
    }
    if !settings.has_setting(key) {
        return fail_with(
            errors::NOT_FOUND,
            format!("No setting is named \"{key}\"."),
            json!({ "setting": key }),
        );
    }
    if caller.reviewed && is_hidden_setting_for_ai(key) {
        return fail_with(
            errors::REFUSED,
            format!(
                "AI callers can't change \"{key}\": privacy.* and recent.* settings stay private."
            ),
            json!({ "setting": key, "reason": "private" }),
        );
    }
    let val = &params["value"];
    if let Some(expected_type) = settings.setting_type(key)
        && !setting_value_matches_type(val, &expected_type)
    {
        return fail_with(
            errors::INVALID_PARAMS,
            format!("Setting \"{key}\" expects {expected_type}."),
            json!({ "pointer": "/value" }),
        );
    }
    settings
        .set(key, val)
        .map_err(|msg| err(errors::REFUSED, msg))?;
    Ok(json!({ "setting": key, "value": val }))
}

fn op_settings_open(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(settings) = host.settings.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "The Settings window isn't available.");
    };
    if !settings.can_open_window() {
        return fail(errors::UNAVAILABLE, "The Settings window isn't available.");
    }
    let setting = params.get("setting").and_then(Value::as_str).unwrap_or("");
    if !setting.is_empty() {
        if !settings.is_secret(setting) && !settings.has_setting(setting) {
            return fail_with(
                errors::NOT_FOUND,
                format!("No setting is named \"{setting}\"."),
                json!({ "setting": setting }),
            );
        }
        if caller.reviewed && is_hidden_setting_for_ai(setting) {
            return fail_with(
                errors::REFUSED,
                format!(
                    "AI callers can't open \"{setting}\": privacy.* and recent.* settings stay private."
                ),
                json!({ "setting": setting, "reason": "private" }),
            );
        }
    }
    let project = params.get("scope").and_then(Value::as_str) == Some("project");
    settings.open(setting, project);
    Ok(json!({ "opened": true }))
}

const HONYA_FILES: &[&str] = &["PROJECT.md", "GLOSSARY.md", "CHARACTERS.md", "STYLE.md"];

fn op_translation_project(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let Some(tr) = host.translation else {
        return fail(errors::UNAVAILABLE, "Translation project is not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(folder) = tr.project_folder(id) else {
        return Ok(json!({ "hasProject": false, "files": {} }));
    };
    let mut files = BTreeMap::new();
    for name in HONYA_FILES {
        if let Ok(path) = path_inside(Path::new(&folder), name)
            && let Ok(text) = std::fs::read_to_string(&path)
        {
            files.insert((*name).to_owned(), Value::String(text));
        }
    }
    Ok(json!({ "hasProject": true, "files": files }))
}

fn op_translation_project_write(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "Documents are not available.");
    };
    let Some(tr) = host.translation else {
        return fail(errors::UNAVAILABLE, "Translation project is not available.");
    };
    let id = resolve_document(docs, caller, params)?;
    let Some(folder) = tr.project_folder(id) else {
        return fail(errors::NOT_FOUND, "Document has no translation project.");
    };
    let file = params["file"].as_str().unwrap_or("");
    if !HONYA_FILES.contains(&file) {
        return fail(errors::REFUSED, "Only Honya project files may be written.");
    }
    let path = path_inside(Path::new(&folder), file).map_err(|msg| err(errors::REFUSED, msg))?;
    let content = params["data"].as_str().unwrap_or("");
    if caller.reviewed {
        let Some(review) = host.review.as_deref_mut() else {
            return fail(errors::READ_ONLY, "AI writes require a review host.");
        };
        return review
            .stage_file_write(file, file, &path.to_string_lossy(), content.as_bytes())
            .map_err(|msg| err(errors::REFUSED, msg));
    }
    std::fs::write(&path, content).map_err(|e| err(errors::REFUSED, e.to_string()))?;
    Ok(json!({ "written": content.len() }))
}

fn build_program_call(
    api: &Api,
    caller: &Caller,
    params: &Value,
) -> Result<ProgramCall, Box<ApiError>> {
    let program = params["program"].as_str().unwrap_or("").to_owned();
    let args: Vec<String> = params
        .get("args")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()
        })
        .unwrap_or_default();
    let mut files = Vec::new();
    for handle in params
        .get("files")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let Some(h) = handle.as_str() else {
            continue;
        };
        let Some(grants) = api.caller_grants(&caller.id) else {
            return Err(err(errors::NOT_GRANTED, "File handle is not granted."));
        };
        if let Some(f) = grants.find_file(h) {
            files.push(ProgramFile {
                path: f.path.clone(),
                writable: f.writable,
            });
        } else if let Some(d) = grants.find_folder(h) {
            files.push(ProgramFile {
                path: d.path.clone(),
                writable: d.writable,
            });
        } else {
            return Err(err(
                errors::NOT_GRANTED,
                format!("Handle \"{h}\" is not granted."),
            ));
        }
    }
    let encoding = params
        .get("encoding")
        .and_then(Value::as_str)
        .unwrap_or("text");
    let base64 = encoding == "base64";
    let input = match params.get("stdin").and_then(Value::as_str) {
        Some(s) if base64 => b64_decode(s.as_bytes())
            .ok_or_else(|| err(errors::INVALID_PARAMS, "Invalid base64 stdin."))?,
        Some(s) => s.as_bytes().to_vec(),
        None => Vec::new(),
    };
    let timeout_ms = params
        .get("timeout")
        .and_then(Value::as_i64)
        .unwrap_or(60_000) as i32;
    Ok(ProgramCall {
        program,
        args,
        files,
        input,
        base64,
        timeout_ms,
    })
}

fn op_programs_run(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.programs {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have programs permission.",
        );
    }
    let Some(programs) = host.programs.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Programs are not available.");
    };
    let call = build_program_call(api, caller, params)?;
    programs.run(caller, call)
}

fn op_programs_start(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.programs {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have programs permission.",
        );
    }
    let Some(programs) = host.programs.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Programs are not available.");
    };
    let call = build_program_call(api, caller, params)?;
    programs.start(caller, call)
}

fn op_programs_send(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.programs {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have programs permission.",
        );
    }
    let Some(programs) = host.programs.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Programs are not available.");
    };
    let process = params["process"].as_str().unwrap_or("");
    let data = params.get("data").and_then(Value::as_str).unwrap_or("");
    let close = params
        .get("close")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    programs.send(caller, process, data, close)
}

fn op_programs_stop(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.programs {
        return fail(
            errors::NOT_GRANTED,
            "Caller does not have programs permission.",
        );
    }
    let Some(programs) = host.programs.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Programs are not available.");
    };
    let process = params["process"].as_str().unwrap_or("");
    programs.stop(caller, process)
}

fn macro_start_error(why: MacroStart) -> ApiResult {
    match why {
        MacroStart::Busy => fail(errors::BUSY, "Another macro is already running."),
        MacroStart::NotFound => fail(errors::NOT_FOUND, "Macro was not found."),
        MacroStart::NoDocument => fail_with(
            errors::REFUSED,
            "No document is open.",
            json!({ "reason": "no_document" }),
        ),
        MacroStart::Ambiguous => fail_with(
            errors::REFUSED,
            "Multiple macros match that name.",
            json!({ "reason": "ambiguous" }),
        ),
        MacroStart::Disabled => fail_with(
            errors::REFUSED,
            "Macro is disabled.",
            json!({ "reason": "disabled" }),
        ),
    }
}

fn op_automation_macros(host: &ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(automation) = host.automation.as_deref() else {
        return fail(errors::UNAVAILABLE, "Automation is not available.");
    };
    let query = params
        .get("query")
        .and_then(Value::as_str)
        .map(str::to_ascii_lowercase);
    let mut out = Vec::new();
    for m in automation.macros() {
        if let Some(q) = &query
            && !m.macro_name.to_ascii_lowercase().contains(q)
            && !m.script.to_ascii_lowercase().contains(q)
            && !m.file.to_ascii_lowercase().contains(q)
        {
            continue;
        }
        let mut obj = json!({
            "script": m.script,
            "file": m.file,
            "macro": m.macro_name,
            "ordinal": m.ordinal,
            "description": m.description,
            "enabled": m.enabled,
        });
        if !m.disabled_reason.is_empty() {
            obj["disabledReason"] = Value::String(m.disabled_reason);
        }
        out.push(obj);
    }
    Ok(json!({ "macros": out }))
}

fn parse_dialog_answers(params: &Value) -> Result<Vec<DialogAnswer>, Box<ApiError>> {
    let mut out = Vec::new();
    for item in params
        .get("answers")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
    {
        let key = item
            .get("key")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let controls: Vec<DialogControlInfo> = item
            .get("controls")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .map(|c| DialogControlInfo {
                name: c["name"].as_str().unwrap_or("").to_owned(),
                kind: c["kind"].as_str().unwrap_or("").to_owned(),
                label: c
                    .get("label")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                hint: c
                    .get("hint")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned(),
                items: c
                    .get("items")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect(),
                min: c.get("min").and_then(Value::as_f64),
                max: c.get("max").and_then(Value::as_f64),
                step: c.get("step").and_then(Value::as_f64),
            })
            .collect();
        if key.is_empty() && controls.is_empty() {
            return Err(err(
                errors::INVALID_PARAMS,
                "Dialog answer requires key or controls.",
            ));
        }
        let values = item
            .get("values")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let button = item
            .get("button")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        out.push(DialogAnswer {
            key,
            values,
            button,
            controls,
        });
    }
    Ok(out)
}

fn op_automation_run_macro(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.is_plugin() {
        return fail(errors::NOT_GRANTED, "Only plugins can run macros.");
    }
    let answers = parse_dialog_answers(params)?;
    let req = MacroRequest {
        file: params["file"].as_str().unwrap_or("").to_owned(),
        macro_name: params["macro"].as_str().unwrap_or("").to_owned(),
        show_answered: params.get("show").and_then(Value::as_str) == Some("prefilled"),
        answers,
    };
    let Some(automation) = host.automation.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Automation is not available.");
    };
    let run = match automation.run_macro(req) {
        Ok(r) => r,
        Err(why) => return macro_start_error(why),
    };
    let can_see = match (run.document, host.documents.as_deref()) {
        (Some(doc_id), Some(docs)) => can_see_document(caller, docs, doc_id),
        (None, _) => true,
        (Some(_), None) => caller.all_documents,
    };
    let mut res = json!({
        "outcome": run.outcome,
        "message": run.message,
        "log": run.log,
    });
    if can_see && !run.dialogs.is_empty() {
        res["dialogs"] = Value::Array(run.dialogs.iter().map(dialog_answer_to_json).collect());
    }
    Ok(res)
}

fn op_automation_run(host: &mut ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    if !caller.script_approved {
        return fail(
            errors::NOT_GRANTED,
            "Only a Lua script the user approved in HikariSub runs.",
        );
    }
    let Some(automation) = host.automation.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Automation is not available.");
    };
    let script = LuaScript {
        name: params["name"].as_str().unwrap_or("").to_owned(),
        text: params["script"].as_str().unwrap_or("").to_owned(),
        macro_name: params
            .get("macro")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned(),
    };
    match automation.run_script(script) {
        Ok(ran) => Ok(json!({
            "file": ran.file,
            "outcome": ran.outcome,
            "message": ran.message,
            "log": ran.log,
        })),
        Err(LuaStart::Started) => fail(errors::UNAVAILABLE, "Automation run did not finish."),
        Err(LuaStart::Busy) => fail(
            errors::BUSY,
            "Another macro is running; try again when it ends.",
        ),
        Err(LuaStart::NoDocument) => fail_with(
            errors::REFUSED,
            "Open a document to run the macro on.",
            json!({ "reason": "no_document" }),
        ),
        Err(LuaStart::NotSaved) => fail_with(
            errors::REFUSED,
            "The script could not be saved to the AI scripts folder.",
            json!({ "reason": "not_saved" }),
        ),
    }
}

fn scaled_dimensions(src_w: u32, src_h: u32, max_edge: u32) -> (u32, u32) {
    if src_w == 0 || src_h == 0 {
        return (1, 1);
    }
    if src_w >= src_h {
        let out_w = max_edge.min(src_w).max(1);
        let out_h = ((u64::from(src_h) * u64::from(out_w) + u64::from(src_w) / 2)
            / u64::from(src_w))
        .max(1) as u32;
        (out_w, out_h)
    } else {
        let out_h = max_edge.min(src_h).max(1);
        let out_w = ((u64::from(src_w) * u64::from(out_h) + u64::from(src_h) / 2)
            / u64::from(src_h))
        .max(1) as u32;
        (out_w, out_h)
    }
}

fn shrink_bgra_frame(
    bgra: &[u8],
    src_w: u32,
    src_h: u32,
    out_w: u32,
    out_h: u32,
    luma: bool,
) -> Vec<u8> {
    let mut out =
        Vec::with_capacity((out_w as usize) * (out_h as usize) * if luma { 1 } else { 4 });
    for y in 0..out_h {
        let sy = ((u64::from(y) * u64::from(src_h)) / u64::from(out_h)) as usize;
        for x in 0..out_w {
            let sx = ((u64::from(x) * u64::from(src_w)) / u64::from(out_w)) as usize;
            let off = (sy * (src_w as usize) + sx) * 4;
            let b = bgra.get(off).copied().unwrap_or(0);
            let g = bgra.get(off + 1).copied().unwrap_or(0);
            let r = bgra.get(off + 2).copied().unwrap_or(0);
            let a = bgra.get(off + 3).copied().unwrap_or(255);
            if luma {
                let y_val =
                    ((77u32 * u32::from(r) + 150u32 * u32::from(g) + 29u32 * u32::from(b) + 128)
                        >> 8) as u8;
                out.push(y_val);
            } else {
                out.extend_from_slice(&[b, g, r, a]);
            }
        }
    }
    out
}

fn op_video_frames(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    const MAX_FRAMES: u64 = 256;
    const MAX_FRAME_BYTES: u64 = 16 * 1024 * 1024;
    let Some(media) = host.media.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Video is not available.");
    };
    if !media.video_open() {
        return fail(errors::UNAVAILABLE, "No video is open.");
    }
    let from = params["from"].as_u64().unwrap_or(0);
    let to = params["to"].as_u64().unwrap_or(0);
    let stride = params.get("stride").and_then(Value::as_u64).unwrap_or(1);
    let raw_max_edge = params.get("maxEdge").and_then(Value::as_u64).unwrap_or(64);
    let Ok(max_edge) = u32::try_from(raw_max_edge) else {
        return fail(
            errors::INVALID_PARAMS,
            "Parameter /maxEdge is out of range.",
        );
    };
    let luma = params
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or("luma")
        == "luma";
    let subtitles = params
        .get("subtitles")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if stride == 0 || to < from {
        return fail(
            errors::INVALID_PARAMS,
            "Parameter /to must not be before from and stride must be positive.",
        );
    }
    let Some(count) = ((to - from) / stride).checked_add(1) else {
        return fail(
            errors::INVALID_PARAMS,
            "At most 256 frames and 16 MiB of pixels come in one call.",
        );
    };
    let (src_w, src_h) = media.video_size();
    let (out_w, out_h) = scaled_dimensions(src_w, src_h, max_edge);
    let per_frame = u64::from(out_w) * u64::from(out_h) * if luma { 1 } else { 4 };
    if count > MAX_FRAMES || count.saturating_mul(per_frame) > MAX_FRAME_BYTES {
        return fail(
            errors::INVALID_PARAMS,
            "At most 256 frames and 16 MiB of pixels come in one call.",
        );
    }
    let total_frames = media.frame_count();
    if to >= total_frames {
        return fail_with(
            errors::UNAVAILABLE,
            format!("Frame {to} could not be decoded."),
            json!({ "frame": to }),
        );
    }

    let format_str = if luma { "luma" } else { "bgra" };
    if !subtitles {
        let req = VideoFrameRequest {
            from,
            to,
            stride,
            width: out_w,
            height: out_h,
            luma,
        };
        if let Some(batch) = media.small_frames(req) {
            let frames: Vec<Value> = batch
                .into_iter()
                .map(|f| {
                    json!({
                        "frame": f.frame,
                        "data": b64_encode(&f.bytes),
                    })
                })
                .collect();
            return Ok(json!({
                "width": out_w,
                "height": out_h,
                "format": format_str,
                "frames": frames,
            }));
        }
    }

    let mut frames = Vec::with_capacity(count as usize);
    let mut idx = from;
    while idx <= to {
        let Some(bgra) = media.frame_bgra(idx, subtitles) else {
            return fail_with(
                errors::UNAVAILABLE,
                format!("Frame {idx} could not be decoded."),
                json!({ "frame": idx }),
            );
        };
        let bytes = shrink_bgra_frame(&bgra, src_w, src_h, out_w, out_h, luma);
        frames.push(json!({
            "frame": idx,
            "data": b64_encode(&bytes),
        }));
        match idx.checked_add(stride) {
            Some(next) => idx = next,
            None => break,
        }
    }
    Ok(json!({
        "width": out_w,
        "height": out_h,
        "format": format_str,
        "frames": frames,
    }))
}

fn op_video_set_keyframes(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let mut frames: Vec<i64> = params["frames"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_i64)
        .collect();
    frames.sort_unstable();
    frames.dedup();

    let mut write_path: Option<(String, String)> = None;
    if let Some(handle) = params.get("file").and_then(Value::as_str) {
        let Some(granted) = api
            .caller_grants(&caller.id)
            .and_then(|g| g.find_file(handle))
        else {
            return fail_with(
                errors::NOT_GRANTED,
                "The file isn't granted to the caller.",
                json!({ "file": handle }),
            );
        };
        if !granted.writable {
            return fail(errors::READ_ONLY, "The file is granted read-only.");
        }
        write_path = Some((handle.to_owned(), granted.path.clone()));
    }

    let Some(keyframes) = host.keyframes.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Keyframes cannot be set here.");
    };
    if let Some((_, ref path)) = write_path
        && let Err(msg) = keyframes.write_keyframes(path, &frames)
    {
        return fail_with(errors::REFUSED, msg, json!({ "reason": "not_set" }));
    }
    if let Err(msg) = keyframes.set_keyframes(&frames) {
        return fail_with(errors::REFUSED, msg, json!({ "reason": "not_set" }));
    }
    let mut res = json!({ "count": frames.len() });
    if let Some((handle, _)) = write_path {
        res["file"] = Value::String(handle);
    }
    Ok(res)
}

fn op_nodes_catalogue(params: &Value) -> ApiResult {
    let category = params.get("category").and_then(Value::as_str);
    let nodes = node_catalogue()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .to_json(category);
    Ok(json!({ "nodes": nodes }))
}

fn op_nodes_validate(params: &Value) -> ApiResult {
    let problems = match hikari_node_effects::graph_from_json(&params["graph"]) {
        Ok(graph) => hikari_node_effects::validate_graph(&graph),
        Err(problem) => vec![problem],
    };
    Ok(json!({
        "valid": problems.is_empty(),
        "problems": problems_json(&problems),
    }))
}
