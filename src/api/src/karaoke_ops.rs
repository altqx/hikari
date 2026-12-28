use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use hikari_ass::{KaraokeProblemKind, check_karaoke_default, load_ass};
use hikari_audio_core::{
    AudioKaraoke, KaraokeCharClass, KaraokeLine, KaraokeSplitRules, ONSET_SNAP_WINDOW_MS,
    kanji_output, kanji_syllables, kanji_text, snap_to_onset, suggest_groups, suggest_readings,
};
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, SharedLuaTrust, apply_macro_result, is_karaoke_line,
    karaoke_syllables, macro_snapshot_of, script_file_name, template_preview_lines,
    template_preview_snapshot,
};
use hikari_document::{DocumentId, DocumentSession, Selection, SubtitleDocument};
use hikari_hss::{
    CompileOptions, HssBlock, IncludeResolver, NoopGeneratorProvider, compile_to_ass, parse_hss,
};
use hikari_hss_session::HssBinding;
use hikari_subtitle::{Line, LineId};
use serde_json::{Map, Value, json};

use crate::host::{AlignRequest, ApiHost, HssTemplatePreviewOutcome};
use crate::hss_patch_ops::{ConfinedIncludeResolver, DenyIncludeResolver};
use crate::media_ops::no_line;
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, errors, fail, fail_with};

const MIN_SYLLABLE_MS: i32 = 10;

fn ms_of(line_time: &hikari_subtitle::TimeField) -> i64 {
    line_time.value.microseconds() / 1000
}

fn to_u16(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes).encode_utf16().collect()
}

fn from_u16(units: &[u16]) -> String {
    String::from_utf16_lossy(units)
}

fn karaoke_line(line: &Line) -> KaraokeLine {
    KaraokeLine {
        text: to_u16(&line.text),
        start_ms: ms_of(&line.start) as i32,
        end_ms: ms_of(&line.end) as i32,
    }
}

fn no_karaoke_host() -> ApiResult {
    fail(
        errors::UNAVAILABLE,
        "The karaoke tools are not available here.",
    )
}

fn no_onsets() -> ApiResult {
    fail_with(
        errors::UNAVAILABLE,
        "No audio is open, or it is still loading.",
        json!({ "reason": "no_audio" }),
    )
}

fn no_templater() -> ApiResult {
    fail_with(
        errors::UNAVAILABLE,
        "No karaoke templater is loaded.",
        json!({ "reason": "no_templater" }),
    )
}

fn templater_failed(error: &str) -> ApiResult {
    let why = if error.is_empty() {
        "it gave no result"
    } else {
        error
    };
    fail_with(
        errors::REFUSED,
        format!("The templater stopped: {why}"),
        json!({ "reason": "templater_failed" }),
    )
}

fn lua_not_trusted() -> Box<ApiError> {
    Box::new(ApiError::with_data(
        errors::REFUSED,
        "The Document's templates hold Lua code that the user hasn't allowed to run. The user can allow it in the Template editor.",
        json!({ "reason": "lua_not_trusted" }),
    ))
}

fn lua_trust(host: &ApiHost<'_>) -> SharedLuaTrust {
    host.karaoke
        .as_deref()
        .map(|karaoke| karaoke.lua_trust())
        .unwrap_or_default()
}

fn check_templater_may_run(
    host: &ApiHost<'_>,
    session: &DocumentSession,
) -> Result<(), Box<ApiError>> {
    if lua_trust(host).borrow().templater_may_run(session) {
        Ok(())
    } else {
        Err(lua_not_trusted())
    }
}

/// The built-in templater is also a macro, so running it as one follows the same rule.
pub(crate) fn check_macro_may_run(host: &ApiHost<'_>, file: &str) -> Result<(), Box<ApiError>> {
    if script_file_name(file) != script_file_name(BUILTIN_KARAOKE_TEMPLATER) {
        return Ok(());
    }
    let target = host
        .documents
        .as_deref()
        .and_then(|docs| docs.session(docs.editing_target()?));
    match target {
        Some(session)
            if !lua_trust(host)
                .borrow()
                .templater_may_run_with_draft(session) =>
        {
            Err(lua_not_trusted())
        }
        _ => Ok(()),
    }
}

fn bad_param(pointer: impl Into<String>, why: impl Into<String>) -> ApiResult {
    let ptr = pointer.into();
    let msg = why.into();
    fail_with(
        errors::INVALID_PARAMS,
        format!("Parameter {ptr}: {msg}."),
        json!({ "pointer": ptr }),
    )
}

fn line_text_json(id: LineId, text: &[u16]) -> Value {
    json!({
        "line": id.0,
        "text": from_u16(text),
    })
}

fn classes_of(host: &ApiHost<'_>) -> KaraokeCharClass {
    host.karaoke
        .as_deref()
        .map_or_else(KaraokeCharClass::ascii, |k| k.classes())
}

fn one_line(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
    key: &str,
) -> Result<(DocumentId, Line), Box<ApiError>> {
    let Some(docs) = host.documents.as_deref() else {
        return Err(Box::new(ApiError::new(
            errors::UNAVAILABLE,
            "No documents are available.",
        )));
    };
    let doc_id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(doc_id) else {
        return Err(Box::new(ApiError::with_data(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", doc_id.0),
            json!({ "document": doc_id.0 }),
        )));
    };
    let line_id = LineId(params[key].as_u64().unwrap_or(0));
    let Some(line) = session.document().line(line_id) else {
        return Err(no_line(line_id));
    };
    Ok((doc_id, (**line).clone()))
}

fn lines_of(document: &SubtitleDocument, ids: &Value) -> Result<Vec<Line>, Box<ApiError>> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for raw in ids.as_array().into_iter().flatten() {
        let id = LineId(raw.as_u64().unwrap_or(0));
        let Some(line) = document.line(id) else {
            return Err(no_line(id));
        };
        if seen.insert(id) {
            out.push((**line).clone());
        }
    }
    Ok(out)
}

fn without_blocks(text: &[u16]) -> Vec<u16> {
    let mut out = Vec::with_capacity(text.len());
    let mut inside = false;
    for &c in text {
        if c == u16::from(b'{') {
            inside = true;
        } else if c == u16::from(b'}') && inside {
            inside = false;
        } else if !inside {
            out.push(c);
        }
    }
    out
}

pub(crate) fn op_karaoke_syllables(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (_, line) = one_line(host, caller, params, "line")?;
    let start = ms_of(&line.start);
    let end = ms_of(&line.end);
    let raw = String::from_utf8_lossy(&line.text);
    let all = karaoke_syllables(&raw, start, end);
    let syllables: Vec<Value> = all
        .into_iter()
        .skip(1)
        .map(|s| {
            json!({
                "text": s.text,
                "stripped": s.stripped,
                "tag": s.tag,
                "start": start + i64::from(s.start),
                "end": start + i64::from(s.end),
            })
        })
        .collect();
    Ok(json!({
        "line": line.id.0,
        "syllables": syllables,
    }))
}

pub(crate) fn op_karaoke_split(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let doc_id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(doc_id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", doc_id.0),
            json!({ "document": doc_id.0 }),
        );
    };
    let lines = lines_of(session.document(), &params["lines"])?;
    let syllabic = params
        .get("bySyllable")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let setting_bool = |key: &str| {
        host.settings
            .as_deref()
            .and_then(|settings| settings.find(key))
            .and_then(|setting| setting.value.as_bool())
            .unwrap_or(false)
    };
    let rules = KaraokeSplitRules {
        every_n: setting_bool("audio.mergeEveryNWithSyllable"),
        double_consonant_apart: setting_bool("audio.karaokeDoubleConsonantApart"),
        thai_clusters: setting_bool("audio.karaokeThaiClusters"),
        hyphenation: host.karaoke.as_deref().and_then(|k| k.hyphenation()),
    };
    let classes = classes_of(host);
    let mut out = Vec::new();
    for line in &lines {
        let mut kara = AudioKaraoke::new();
        let read = karaoke_line(line);
        kara.split(&read, syllabic, &rules, &classes);
        if kara.count() == 0 {
            continue;
        }
        out.push(line_text_json(line.id, &kara.text(read.start_ms)));
    }
    Ok(json!({ "lines": out }))
}

pub(crate) fn op_karaoke_time(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let (_, line) = one_line(host, caller, params, "line")?;
    let mut kara = AudioKaraoke::new();
    let read = karaoke_line(&line);
    kara.split_tags(&read, None);
    let ends = params["ends"].as_array().cloned().unwrap_or_default();
    if kara.count() == 0 {
        return fail_with(
            errors::REFUSED,
            "The Line has no karaoke syllables; split it first.",
            json!({ "reason": "no_syllables" }),
        );
    }
    let count = kara.count() as usize;
    if ends.len() != count {
        return bad_param(
            "/ends",
            format!("the Line has {count} syllables, so give {count} ends"),
        );
    }
    let mut previous = i64::from(read.start_ms);
    for (i, raw_end) in ends.iter().enumerate() {
        let end = raw_end.as_i64().unwrap_or(0);
        if end < previous {
            return bad_param(
                format!("/ends/{i}"),
                "each end must be at or after the one before and the Line's start",
            );
        }
        kara.times_mut()[i] = end.clamp(0, i64::from(i32::MAX)) as i32;
        previous = end;
    }
    Ok(line_text_json(line.id, &kara.text(read.start_ms)))
}

pub(crate) fn op_karaoke_onsets(host: &mut ApiHost<'_>, params: &Value) -> ApiResult {
    let Some(karaoke) = host.karaoke.as_deref_mut() else {
        return no_karaoke_host();
    };
    let from = params["start"].as_i64().unwrap_or(0);
    let to = params["end"].as_i64().unwrap_or(0);
    let Some(all) = karaoke.onsets() else {
        return no_onsets();
    };
    let onsets: Vec<Value> = all
        .into_iter()
        .filter(|&ms| i64::from(ms) >= from && i64::from(ms) <= to)
        .map(|ms| Value::from(i64::from(ms)))
        .collect();
    Ok(json!({ "onsets": onsets }))
}

fn snap_line(id: LineId, read: &KaraokeLine, onsets: &[i32], window: i32) -> Option<Value> {
    let mut kara = AudioKaraoke::new();
    kara.split_tags(read, None);
    if kara.count() < 2 {
        return None;
    }
    let len = kara.times().len();
    let mut moved = 0u64;
    for i in 0..len - 1 {
        let low = (if i == 0 {
            read.start_ms
        } else {
            kara.times()[i - 1]
        })
        .saturating_add(MIN_SYLLABLE_MS);
        let high = kara.times()[i + 1].saturating_sub(MIN_SYLLABLE_MS);
        let cur = kara.times()[i];
        let to = snap_to_onset(onsets, cur, window, low, high);
        if to != cur {
            kara.times_mut()[i] = to;
            moved += 1;
        }
    }
    if moved == 0 {
        return None;
    }
    Some(json!({
        "line": id.0,
        "text": from_u16(&kara.text(read.start_ms)),
        "moved": moved,
    }))
}

pub(crate) fn op_karaoke_snap(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.karaoke.is_none() {
        return no_karaoke_host();
    }
    let timed: Vec<(LineId, KaraokeLine)> = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let doc_id = resolve_document(docs, caller, params)?;
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        lines_of(session.document(), &params["lines"])?
            .into_iter()
            .map(|l| (l.id, karaoke_line(&l)))
            .collect()
    };
    let window = params
        .get("window")
        .and_then(Value::as_i64)
        .map_or(ONSET_SNAP_WINDOW_MS, |v| {
            v.clamp(0, i64::from(i32::MAX)) as i32
        });
    let Some(all) = host.karaoke.as_deref_mut().and_then(|k| k.onsets()) else {
        return no_onsets();
    };
    let out: Vec<Value> = timed
        .iter()
        .filter_map(|(id, read)| snap_line(*id, read, &all, window))
        .collect();
    Ok(json!({ "lines": out }))
}

pub(crate) fn op_karaoke_kanji(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let (_, romaji) = one_line(host, caller, params, "romaji")?;
    let (_, kanji_line) = one_line(host, caller, params, "kanji")?;
    let read = karaoke_line(&romaji);
    let syllables = kanji_syllables(&read.text, read.start_ms, read.end_ms);
    if syllables.is_empty() {
        return fail_with(
            errors::REFUSED,
            "The romaji Line has no karaoke syllables; time it first.",
            json!({ "reason": "no_syllables" }),
        );
    }
    let text = kanji_text(&to_u16(&kanji_line.text));
    let classes = classes_of(host);
    let suggestion = suggest_groups(&syllables, 0, &text, 0, &classes);
    let multi = params
        .get("multi")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let rendered = kanji_output(&syllables, &text, &suggestion.groups, multi, None);
    Ok(json!({
        "line": kanji_line.id.0,
        "text": from_u16(&rendered),
        "clean": suggestion.clean,
    }))
}

pub(crate) fn op_karaoke_furigana(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(karaoke) = host.karaoke.as_deref() else {
        return no_karaoke_host();
    };
    let (_, line) = one_line(host, caller, params, "line")?;
    let Some(analyzer) = karaoke.readings() else {
        return fail_with(
            errors::UNAVAILABLE,
            "No reading dictionary is installed.",
            json!({ "reason": "no_dictionary" }),
        );
    };
    let text = without_blocks(&to_u16(&line.text));
    let runs: Vec<Value> = suggest_readings(&text, Some(analyzer))
        .into_iter()
        .map(|run| {
            json!({
                "base": from_u16(&run.base),
                "reading": from_u16(run.reading()),
            })
        })
        .collect();
    Ok(json!({
        "line": line.id.0,
        "runs": runs,
    }))
}

fn problem_kind_name(kind: KaraokeProblemKind) -> &'static str {
    match kind {
        KaraokeProblemKind::Unclosed => "unclosed",
        KaraokeProblemKind::NotForAudioEditor => "not_for_audio_editor",
        KaraokeProblemKind::EditorOnly => "editor_only",
        KaraokeProblemKind::TotalNotDuration => "total_not_duration",
        KaraokeProblemKind::ZeroLength => "zero_length",
        KaraokeProblemKind::OutsideLine => "outside_line",
    }
}

pub(crate) fn op_karaoke_check(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let Some(docs) = host.documents.as_deref() else {
        return fail(errors::UNAVAILABLE, "No documents are available.");
    };
    let doc_id = resolve_document(docs, caller, params)?;
    let Some(session) = docs.session(doc_id) else {
        return fail_with(
            errors::NOT_FOUND,
            format!("No open Document has id {}.", doc_id.0),
            json!({ "document": doc_id.0 }),
        );
    };
    let checked = check_karaoke_default(session.document());
    let problems: Vec<Value> = checked
        .problems
        .into_iter()
        .map(|p| {
            let mut item = Map::new();
            item.insert("line".to_owned(), Value::from(p.line.0));
            item.insert(
                "kind".to_owned(),
                Value::String(problem_kind_name(p.kind).to_owned()),
            );
            if p.kind == KaraokeProblemKind::TotalNotDuration {
                item.insert("totalMs".to_owned(), Value::from(p.total_ms));
                item.insert("durationMs".to_owned(), Value::from(p.duration_ms));
            }
            if !p.syllables.is_empty() {
                item.insert(
                    "syllables".to_owned(),
                    Value::Array(
                        p.syllables
                            .into_iter()
                            .map(|n| Value::from(n as u64))
                            .collect(),
                    ),
                );
            }
            Value::Object(item)
        })
        .collect();
    Ok(json!({
        "problems": problems,
        "unlisted": checked.unlisted as u64,
    }))
}

fn preview_line_json(line: &Line) -> Value {
    json!({
        "layer": line.layer.value,
        "start": ms_of(&line.start),
        "end": ms_of(&line.end),
        "style": String::from_utf8_lossy(&line.style),
        "effect": String::from_utf8_lossy(&line.effect),
        "text": String::from_utf8_lossy(&line.text),
    })
}

pub(crate) fn op_karaoke_template_preview(
    api: &Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (doc_id, line) = one_line(host, caller, params, "line")?;
    let source = line.id;

    let hss_context = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        HssBinding::of(session.document()).map(|binding| {
            let bytes = binding
                .encode(session.document())
                .map(|save| save.bytes)
                .unwrap_or_else(|_| binding.hss().source.to_vec());
            let block_id = binding.hss_id(source);
            let doc_path = docs.path(doc_id).map(PathBuf::from);
            let project_root = host
                .project
                .and_then(|proj| proj.project_of(doc_id))
                .map(|state| PathBuf::from(state.root));
            let has_pending_review = caller.reviewed
                && host
                    .review
                    .as_deref()
                    .is_some_and(|review| review.has_pending_document_edits(doc_id, session));
            (bytes, block_id, doc_path, project_root, has_pending_review)
        })
    };

    if let Some((source_bytes, block_id, doc_path, project_root, has_pending_review)) = hss_context
    {
        if has_pending_review {
            return Err(lua_not_trusted());
        }
        let resolver = doc_path.as_deref().map(|path| {
            ConfinedIncludeResolver::build(
                api,
                host,
                caller,
                &source_bytes,
                path,
                project_root.as_deref(),
            )
        });
        let resolver_ref: &dyn IncludeResolver = match resolver.as_ref() {
            Some(r) => r,
            None => &DenyIncludeResolver,
        };
        if let Some(hss_templates) = host.hss_templates.as_deref_mut() {
            let Some(outcome) = hss_templates.preview_karaoke_line(
                doc_id,
                &source_bytes,
                doc_path.as_deref(),
                project_root.as_deref(),
                resolver_ref,
                block_id.as_ref(),
            ) else {
                return fail(
                    errors::UNAVAILABLE,
                    "Template preview is waiting for the host.",
                );
            };
            return match outcome {
                HssTemplatePreviewOutcome::Lines(lines) => Ok(json!({
                    "line": source.0,
                    "lines": lines.iter().map(preview_line_json).collect::<Vec<_>>(),
                })),
                HssTemplatePreviewOutcome::Untrusted => Err(lua_not_trusted()),
                HssTemplatePreviewOutcome::Failed(error) => templater_failed(&error),
            };
        }

        let has_legacy_templater = host
            .karaoke
            .as_deref_mut()
            .and_then(|k| k.templater())
            .is_some_and(|t| t.available());
        if !has_legacy_templater {
            let parsed = parse_hss(&source_bytes);
            let has_generators = parsed.document.blocks.iter().any(|b| {
                matches!(
                    b,
                    HssBlock::Template(_)
                        | HssBlock::Graph(_)
                        | HssBlock::Effect(_)
                        | HssBlock::Motion(_)
                )
            });
            if !has_generators {
                let root_path = doc_path
                    .as_deref()
                    .and_then(Path::file_name)
                    .and_then(|n| n.to_str())
                    .unwrap_or("untitled.hss");
                let options = CompileOptions {
                    app_version: env!("CARGO_PKG_VERSION"),
                    root_path,
                    ..CompileOptions::default()
                };
                if let Ok(compiled) = compile_to_ass(
                    &parsed.document,
                    Some(resolver_ref),
                    &NoopGeneratorProvider,
                    &options,
                ) {
                    let ass_doc = SubtitleDocument::new(load_ass(&compiled.ass_bytes).document);
                    let matched: Vec<Value> = ass_doc
                        .lines()
                        .zip(&compiled.sources)
                        .filter(|(_, src)| {
                            !src.is_for_aegisub
                                && block_id.as_ref().is_none_or(|bid| &src.block == bid)
                        })
                        .map(|(l, _)| preview_line_json(l))
                        .collect();
                    return Ok(json!({
                        "line": source.0,
                        "lines": matched,
                    }));
                }
            }
            return no_templater();
        }
    }

    let available = host
        .karaoke
        .as_deref_mut()
        .and_then(|k| k.templater())
        .is_some_and(|t| t.available());
    if !available {
        return no_templater();
    }
    let snapshot = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        check_templater_may_run(host, session)?;
        let empty = BTreeMap::new();
        template_preview_snapshot(session.document(), source, &empty)
    };
    let Some(snapshot) = snapshot else {
        return Err(no_line(source));
    };
    let outcome = host
        .karaoke
        .as_deref_mut()
        .and_then(|k| k.templater())
        .map(|t| t.preview(&snapshot))
        .unwrap_or_default();
    let Some(result) = outcome.result else {
        return templater_failed(&outcome.error);
    };
    let lines: Vec<Value> = template_preview_lines(&result, source)
        .iter()
        .map(preview_line_json)
        .collect();
    Ok(json!({
        "line": source.0,
        "lines": lines,
    }))
}

pub(crate) fn op_karaoke_apply_template(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let available = host
        .karaoke
        .as_deref_mut()
        .and_then(|k| k.templater())
        .is_some_and(|t| t.available());
    if !available {
        return no_templater();
    }
    let (doc_id, snapshot) = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let doc_id = resolve_document(docs, caller, params)?;
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        if session.is_protected() || session.is_read_only() || docs.reference() == Some(doc_id) {
            return fail(errors::READ_ONLY, "The Document cannot be changed now.");
        }
        let revision = params["revision"].as_u64().unwrap_or(0);
        if revision != session.revision() {
            return fail_with(
                errors::STALE_REVISION,
                "The Document changed since that revision; read it again.",
                json!({ "current": session.revision() }),
            );
        }
        let document = session.document();
        let mut selection = Selection::default();
        if let Some(ids) = params.get("lines") {
            for line in lines_of(document, ids)? {
                selection.selected.insert(line.id);
            }
        } else {
            for line in document.lines() {
                if is_karaoke_line(line) {
                    selection.selected.insert(line.id);
                }
            }
        }
        if selection.selected.is_empty() {
            return fail_with(
                errors::REFUSED,
                "There are no karaoke Lines to apply the templates to.",
                json!({ "reason": "no_karaoke_lines" }),
            );
        }
        check_templater_may_run(host, session)?;
        selection.active = selection.selected.iter().next().copied();
        let mut snapshot = macro_snapshot_of(document, &selection);
        snapshot.revision = revision;
        (doc_id, snapshot)
    };

    let name = params
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("Apply karaoke template");
    let outcome = host
        .karaoke
        .as_deref_mut()
        .and_then(|k| k.templater())
        .map(|t| t.preview(&snapshot))
        .unwrap_or_default();
    let Some(result) = outcome.result else {
        return templater_failed(&outcome.error);
    };

    let (revision, changed, before, previous) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let Some(session) = docs.session_mut(doc_id) else {
            return fail(errors::NOT_FOUND, "The Document was closed.");
        };
        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        let was = session.revision();
        let prefix = if caller.label.is_empty() {
            String::new()
        } else {
            format!("{}: ", caller.label)
        };
        if apply_macro_result(session, &snapshot, &result, name, &prefix).is_err() {
            return fail_with(
                errors::STALE_REVISION,
                "The Document changed while the templater ran; read it again.",
                json!({ "current": session.revision() }),
            );
        }
        (
            session.revision(),
            session.revision() != was,
            before,
            previous,
        )
    };

    if changed {
        if let (Some(before_doc), Some(review), Some(docs)) = (
            before,
            host.review.as_deref_mut(),
            host.documents.as_deref(),
        ) && let Some(session) = docs.session(doc_id)
        {
            review.record_document_edit(
                doc_id,
                &caller.id,
                &caller.label,
                name,
                &before_doc,
                previous,
                session,
            );
        }
        if let Some(docs) = host.documents.as_deref_mut() {
            docs.committed(doc_id);
        }
        api.document_changed(host, doc_id);
    }

    Ok(json!({
        "revision": revision,
        "changed": changed,
    }))
}

pub(crate) fn op_karaoke_align(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if host.karaoke.is_none() {
        return no_karaoke_host();
    }
    let lines = {
        let Some(docs) = host.documents.as_deref() else {
            return fail(errors::UNAVAILABLE, "No documents are available.");
        };
        let doc_id = resolve_document(docs, caller, params)?;
        let Some(session) = docs.session(doc_id) else {
            return fail_with(
                errors::NOT_FOUND,
                format!("No open Document has id {}.", doc_id.0),
                json!({ "document": doc_id.0 }),
            );
        };
        lines_of(session.document(), &params["lines"])?
    };
    let mut request = AlignRequest {
        program: params["program"].as_str().unwrap_or("").to_owned(),
        start_ms: i64::MAX,
        end_ms: 0,
        ..AlignRequest::default()
    };
    for line in &lines {
        request.start_ms = request.start_ms.min(ms_of(&line.start));
        request.end_ms = request.end_ms.max(ms_of(&line.end));
        let words = from_u16(&without_blocks(&to_u16(&line.text)));
        if !request.text.is_empty() {
            request.text.push('\n');
        }
        request.text.push_str(&words);
    }
    if request.end_ms <= request.start_ms {
        return bad_param("/lines", "the Lines last no time");
    }
    if let Some(v) = params.get("language").and_then(Value::as_str) {
        request.language = v.to_owned();
    }
    if let Some(v) = params.get("dictionary").and_then(Value::as_str) {
        request.dictionary = v.to_owned();
    }
    if let Some(v) = params.get("acousticModel").and_then(Value::as_str) {
        request.acoustic_model = v.to_owned();
    }
    for (ptr, value) in [
        ("/language", &request.language),
        ("/dictionary", &request.dictionary),
        ("/acousticModel", &request.acoustic_model),
    ] {
        if value.starts_with('-') {
            return bad_param(ptr, "must not start with -");
        }
    }
    if request.program == "mfa"
        && (request.dictionary.is_empty() || request.acoustic_model.is_empty())
    {
        return bad_param(
            "/dictionary",
            "MFA needs dictionary and acousticModel, such as english_mfa",
        );
    }
    let Some(karaoke) = host.karaoke.as_deref_mut() else {
        return no_karaoke_host();
    };
    let result = karaoke.align(&request);
    if result.outcome != "aligned" {
        let code = if result.outcome == "failed" {
            errors::REFUSED
        } else {
            errors::UNAVAILABLE
        };
        return fail_with(code, result.message, json!({ "reason": result.outcome }));
    }
    let words: Vec<Value> = result
        .words
        .into_iter()
        .map(|w| {
            json!({
                "text": w.text,
                "start": w.start_ms,
                "end": w.end_ms,
            })
        })
        .collect();
    Ok(json!({ "words": words }))
}
