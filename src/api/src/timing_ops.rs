use std::collections::{BTreeMap, BTreeSet, HashSet};

use hikari_ass::ass_time_text;
use hikari_document::{
    Command, CommandRefusal, DocumentId, DocumentSession, DocumentTime, SubtitleDocument,
};
use hikari_subtitle::{
    FrameRate, Line, LineId, Rounding, SharedLine, SubtitleFormat, TimeField, mul_div,
};
use hikari_tools::shift_times::change_tag_times;
use serde_json::{Value, json};

use crate::host::{AlignRequest, AlignResult, AlignedWord, ApiHost};
use crate::media_ops::{no_line, no_video};
use crate::operations::resolve_document;
use crate::registry::{Api, ApiError, ApiResult, Caller, errors, fail_with};
use crate::write_ops::locked_lines_error;

const MAX_REPORTED_CHANGES: usize = 500;
const MAX_ALIGN_LINES: usize = 1000;

fn ms_of(field: &TimeField) -> i64 {
    field.value.microseconds() / 1000
}

fn snap_cs(ms: i64) -> i64 {
    (ms.max(0) / 10) * 10
}

fn next_cs(ms: i64) -> i64 {
    snap_cs(ms + 9)
}

fn moved_by(ms: i64, delta_ms: i64) -> i64 {
    if delta_ms == 0 {
        ms
    } else {
        snap_cs(ms + delta_ms)
    }
}

fn time_field(ms: i64) -> TimeField {
    let clamped = snap_cs(ms);
    TimeField::new(
        DocumentTime::from_microseconds(clamped * 1000),
        ass_time_text(clamped).into_bytes(),
    )
}

fn bad_param(pointer: impl Into<String>, message: impl Into<String>) -> Box<ApiError> {
    let ptr = pointer.into();
    let why = message.into();
    Box::new(ApiError::with_data(
        errors::INVALID_PARAMS,
        format!("Parameter {ptr}: {why}."),
        json!({ "pointer": ptr }),
    ))
}

#[derive(Clone, Debug)]
struct PlannedEdit {
    line: LineId,
    before_start_ms: i64,
    before_end_ms: i64,
    after_start_ms: i64,
    after_end_ms: i64,
    new_text: Option<Vec<u8>>,
    start_keyframe: Option<i64>,
    end_keyframe: Option<i64>,
    matched_words: Option<usize>,
}

impl PlannedEdit {
    fn changed(&self) -> bool {
        self.before_start_ms != self.after_start_ms
            || self.before_end_ms != self.after_end_ms
            || self.new_text.is_some()
    }
}

fn select_target_lines(
    session: &DocumentSession,
    params: &Value,
) -> Result<Vec<(usize, Line)>, Box<ApiError>> {
    let doc = session.document();
    let start_filter = params.get("startMs").and_then(Value::as_i64);
    let end_filter = params.get("endMs").and_then(Value::as_i64);
    if let (Some(s), Some(e)) = (start_filter, end_filter)
        && e < s
    {
        return Err(bad_param("/endMs", "must not be before startMs"));
    }

    let include_comments = params
        .get("includeComments")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let styles: HashSet<String> = params
        .get("styles")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let actors: HashSet<String> = params
        .get("actors")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();

    let has_explicit_filter =
        !styles.is_empty() || !actors.is_empty() || start_filter.is_some() || end_filter.is_some();

    let allowed_ids: Option<BTreeSet<LineId>> =
        if let Some(ids) = params.get("lines").and_then(Value::as_array) {
            let mut set = BTreeSet::new();
            for raw in ids {
                let id = LineId(raw.as_u64().unwrap_or(0));
                if doc.line(id).is_none() {
                    return Err(no_line(id));
                }
                set.insert(id);
            }
            Some(set)
        } else {
            match params.get("scope").and_then(Value::as_str) {
                Some("selected") => Some(session.selection().selected.clone()),
                Some("all") => None,
                _ => {
                    if !has_explicit_filter && !session.selection().selected.is_empty() {
                        Some(session.selection().selected.clone())
                    } else {
                        None
                    }
                }
            }
        };

    let mut out = Vec::new();
    for (row, line) in doc.lines().enumerate() {
        if let Some(allowed) = &allowed_ids
            && !allowed.contains(&line.id)
        {
            continue;
        }
        if !include_comments && line.comment {
            continue;
        }
        if !styles.is_empty() {
            let style = String::from_utf8_lossy(&line.style);
            if !styles.contains(style.as_ref()) {
                continue;
            }
        }
        if !actors.is_empty() {
            let actor = String::from_utf8_lossy(&line.actor);
            if !actors.contains(actor.as_ref()) {
                continue;
            }
        }
        let line_start = ms_of(&line.start);
        let line_end = ms_of(&line.end);
        if let Some(s) = start_filter
            && line_end < s
        {
            continue;
        }
        if let Some(e) = end_filter
            && line_start > e
        {
            continue;
        }
        out.push((row, (**line).clone()));
    }
    Ok(out)
}

fn check_writable_and_revision(
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
    dry_run: bool,
) -> Result<(DocumentId, u64), Box<ApiError>> {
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
    if !dry_run {
        if session.is_protected() || docs.reference() == Some(doc_id) {
            return Err(Box::new(ApiError::new(
                errors::PROTECTED,
                "The comparison reference cannot be changed.",
            )));
        }
        if session.is_read_only() {
            return Err(Box::new(ApiError::new(
                errors::READ_ONLY,
                "The Document is read-only and cannot be changed now.",
            )));
        }
    }
    let rev = session.revision();
    if let Some(expected) = params.get("revision").and_then(Value::as_u64)
        && expected != rev
    {
        return Err(Box::new(ApiError::with_data(
            errors::STALE_REVISION,
            "The Document changed since that revision; read it again.",
            json!({ "current": rev }),
        )));
    }
    Ok((doc_id, rev))
}

fn micro_dvd_rate(document: &SubtitleDocument) -> Option<FrameRate> {
    document
        .parts()
        .frame_rate
        .filter(|rate| document.parts().format == SubtitleFormat::MicroDvd && rate.numerator > 0)
}

fn apply_frame_for_microdvd(ms: i64, rate: Option<FrameRate>) -> Option<i64> {
    let rate = rate?;
    mul_div(
        ms.max(0),
        rate.numerator,
        rate.denominator,
        1000,
        Rounding::Ceil,
    )
    .ok()
}

fn commit_timing_edits(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    doc_id: DocumentId,
    expected_rev: u64,
    raw_name: &str,
    edits: &[PlannedEdit],
) -> Result<(u64, bool), Box<ApiError>> {
    let active_edits: Vec<&PlannedEdit> = edits.iter().filter(|e| e.changed()).collect();
    if active_edits.is_empty() {
        let rev = host
            .documents
            .as_deref()
            .and_then(|d| d.session(doc_id))
            .map_or(expected_rev, DocumentSession::revision);
        return Ok((rev, false));
    }

    let step_name = if caller.label.is_empty() {
        raw_name.to_owned()
    } else {
        format!("{}: {raw_name}", caller.label)
    };

    let (revision, changed) = {
        let Some(docs) = host.documents.as_deref_mut() else {
            return Err(Box::new(ApiError::new(
                errors::UNAVAILABLE,
                "No documents are available.",
            )));
        };
        if docs.reference() == Some(doc_id) {
            return Err(Box::new(ApiError::new(
                errors::PROTECTED,
                "The comparison reference cannot be changed.",
            )));
        }
        let Some(session) = docs.session_mut(doc_id) else {
            return Err(Box::new(ApiError::new(
                errors::NOT_FOUND,
                "The Document was closed.",
            )));
        };
        if session.is_protected() {
            return Err(Box::new(ApiError::new(
                errors::PROTECTED,
                "The comparison reference cannot be changed.",
            )));
        }
        if session.is_read_only() {
            return Err(Box::new(ApiError::new(
                errors::READ_ONLY,
                "The Document is read-only and cannot be changed now.",
            )));
        }

        let before = caller.reviewed.then(|| session.document().clone());
        let previous = session.content_id();
        let rate = micro_dvd_rate(session.document());
        let version = session.next_change_version();
        let touches: BTreeSet<LineId> = active_edits.iter().map(|e| e.line).collect();

        let mut any_changed = false;
        let cmd = Command::new(
            step_name.into_bytes(),
            expected_rev,
            touches.clone(),
            false,
            |doc: &mut SubtitleDocument| {
                for edit in &active_edits {
                    let Some(existing) = doc.line(edit.line) else {
                        return false;
                    };
                    let mut updated = (**existing).clone();
                    let mut line_changed = false;

                    if edit.before_start_ms != edit.after_start_ms {
                        updated.start = time_field(edit.after_start_ms);
                        if let Some(frame) = apply_frame_for_microdvd(edit.after_start_ms, rate) {
                            updated.set_start_frame(Some(frame));
                        }
                        line_changed = true;
                    }

                    if edit.before_end_ms != edit.after_end_ms {
                        updated.end = time_field(edit.after_end_ms);
                        if let Some(frame) = apply_frame_for_microdvd(edit.after_end_ms, rate) {
                            updated.set_end_frame(Some(frame));
                        }
                        line_changed = true;
                    }

                    if let Some(text) = &edit.new_text
                        && updated.text != *text
                    {
                        updated.text.clone_from(text);
                        line_changed = true;
                    }

                    if line_changed {
                        updated.unparsed = false;
                        updated.edited = true;
                        updated.change_version = version;
                        if !doc.replace_line(SharedLine::new(updated)) {
                            return false;
                        }
                        any_changed = true;
                    }
                }
                any_changed
            },
        );

        match session.run(cmd) {
            Ok(()) => {
                if caller.reviewed
                    && let (Some(review), Some(before_doc)) =
                        (host.review.as_deref_mut(), before.as_ref())
                {
                    review.record_document_edit(
                        doc_id,
                        &caller.id,
                        &caller.label,
                        raw_name,
                        before_doc,
                        previous,
                        session,
                    );
                }
                let rev = session.revision();
                docs.committed(doc_id);
                (rev, true)
            }
            Err(CommandRefusal::Invalid) if !any_changed => (session.revision(), false),
            Err(refusal) => {
                return Err(map_command_refusal(refusal, session, &touches));
            }
        }
    };

    if changed {
        api.document_changed(host, doc_id);
    }
    Ok((revision, changed))
}

fn map_command_refusal(
    refusal: CommandRefusal,
    session: &DocumentSession,
    touches: &BTreeSet<LineId>,
) -> Box<ApiError> {
    match refusal {
        CommandRefusal::StaleRevision => Box::new(ApiError::with_data(
            errors::STALE_REVISION,
            "The Document changed since that revision; read it again.",
            json!({ "current": session.revision() }),
        )),
        CommandRefusal::ReadOnly => Box::new(ApiError::new(
            errors::READ_ONLY,
            "The Document is read-only and cannot be changed now.",
        )),
        CommandRefusal::Protected => Box::new(ApiError::new(
            errors::PROTECTED,
            "The comparison reference cannot be changed.",
        )),
        CommandRefusal::InvalidDraft => Box::new(ApiError::with_data(
            errors::REFUSED,
            "The Line editor holds a change that cannot be committed.",
            json!({ "reason": "invalid_draft" }),
        )),
        CommandRefusal::GroupBreak => {
            let lines: Vec<u64> = session.last_group_break().iter().map(|l| l.0).collect();
            Box::new(ApiError::with_data(
                errors::REFUSED,
                "The edits would break a Line group.",
                json!({ "reason": "group_break", "lines": lines }),
            ))
        }
        CommandRefusal::LockedLines => locked_lines_error(session.last_locked_lines()).unwrap_err(),
        CommandRefusal::UnknownLine => {
            for &lid in touches {
                if session.document().line(lid).is_none() {
                    return no_line(lid);
                }
            }
            Box::new(ApiError::new(
                errors::NOT_FOUND,
                "An edit names a Line that no longer exists.",
            ))
        }
        CommandRefusal::Invalid => Box::new(ApiError::with_data(
            errors::REFUSED,
            "The timing edits were refused.",
            json!({ "reason": "invalid" }),
        )),
    }
}

fn format_changes_json(edits: &[PlannedEdit]) -> (Vec<Value>, usize, bool) {
    let changed: Vec<&PlannedEdit> = edits.iter().filter(|e| e.changed()).collect();
    let affected = changed.len();
    let truncated = affected > MAX_REPORTED_CHANGES;
    let items = changed
        .into_iter()
        .take(MAX_REPORTED_CHANGES)
        .map(|e| {
            let mut obj = json!({
                "line": e.line.0,
                "beforeStartMs": e.before_start_ms,
                "beforeEndMs": e.before_end_ms,
                "afterStartMs": e.after_start_ms,
                "afterEndMs": e.after_end_ms,
            });
            if let Some(kf) = e.start_keyframe {
                obj["startKeyframe"] = json!(kf);
            }
            if let Some(kf) = e.end_keyframe {
                obj["endKeyframe"] = json!(kf);
            }
            if let Some(words) = e.matched_words {
                obj["matchedWords"] = json!(words);
            }
            obj
        })
        .collect();
    (items, affected, truncated)
}

fn nearest_keyframe_in_window(
    keyframes: &[(i64, i64)],
    anchor_ms: i64,
    low_ms: i64,
    high_ms: i64,
    min_allowed_ms: i64,
) -> Option<(i64, i64)> {
    if high_ms < low_ms || keyframes.is_empty() {
        return None;
    }
    let start_idx = keyframes.partition_point(|&(t, _)| t < low_ms);
    let mut best: Option<(i64, i64, i64)> = None;
    for &(kf_ms, kf_frame) in &keyframes[start_idx..] {
        if kf_ms > high_ms {
            break;
        }
        let snapped = snap_cs(kf_ms);
        if snapped < min_allowed_ms {
            continue;
        }
        let dist = (snapped - anchor_ms).abs();
        match best {
            Some((best_dist, _, _)) if dist >= best_dist => {}
            _ => best = Some((dist, snapped, kf_frame)),
        }
    }
    best.map(|(_, ms, frame)| (ms, frame))
}

pub(crate) fn op_timing_snap_to_keyframes(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (doc_id, expected_rev) = check_writable_and_revision(host, caller, params, dry_run)?;

    let keyframes: Vec<(i64, i64)> = {
        let Some(media) = host.media.as_deref() else {
            return no_video();
        };
        if !media.video_open() {
            return no_video();
        }
        let mut pairs: Vec<(i64, i64)> = media
            .keyframes()
            .unwrap_or_default()
            .into_iter()
            .filter_map(|frame| {
                let f = u64::try_from(frame).ok()?;
                let ms = media.ms_from_frame(f)?;
                Some((ms, frame))
            })
            .collect();
        pairs.sort_unstable_by_key(|&(ms, frame)| (ms, frame));
        pairs.dedup_by_key(|(ms, _)| *ms);
        pairs
    };

    let targets = {
        let session = host
            .documents
            .as_deref()
            .and_then(|d| d.session(doc_id))
            .ok_or_else(|| {
                Box::new(ApiError::new(
                    errors::NOT_FOUND,
                    "No open Document is available.",
                ))
            })?;
        select_target_lines(session, params)?
    };

    let max_snap_ms = params
        .get("maxSnapMs")
        .and_then(Value::as_i64)
        .unwrap_or(250);
    let before_start_ms = params
        .get("beforeStartMs")
        .and_then(Value::as_i64)
        .unwrap_or(max_snap_ms);
    let after_start_ms = params
        .get("afterStartMs")
        .and_then(Value::as_i64)
        .unwrap_or(max_snap_ms);
    let before_end_ms = params
        .get("beforeEndMs")
        .and_then(Value::as_i64)
        .unwrap_or(max_snap_ms);
    let after_end_ms = params
        .get("afterEndMs")
        .and_then(Value::as_i64)
        .unwrap_or(max_snap_ms);
    let lead_in_ms = params.get("leadInMs").and_then(Value::as_i64).unwrap_or(0);
    let lead_out_ms = params.get("leadOutMs").and_then(Value::as_i64).unwrap_or(0);
    let edges = params
        .get("edges")
        .and_then(Value::as_str)
        .unwrap_or("both");
    let min_duration_ms = params
        .get("minDurationMs")
        .and_then(Value::as_i64)
        .unwrap_or(100);
    let snap_start = matches!(edges, "both" | "start");
    let snap_end = matches!(edges, "both" | "end");

    let mut edits = Vec::new();
    let mut snapped_starts = 0usize;
    let mut snapped_ends = 0usize;

    for (_, line) in &targets {
        let old_start = ms_of(&line.start);
        let old_end = ms_of(&line.end);
        let orig_dur = (old_end - old_start).max(10);
        let min_dur = min_duration_ms.min(orig_dur);

        let mut new_start = old_start;
        let mut new_end = old_end;
        let mut start_kf = None;
        let mut end_kf = None;

        if snap_start {
            let low = (old_start - lead_in_ms - before_start_ms).max(0);
            let high = old_start.saturating_add(after_start_ms);
            if let Some((snapped, frame)) =
                nearest_keyframe_in_window(&keyframes, old_start, low, high, 0)
            {
                new_start = snapped;
                if new_start != old_start {
                    start_kf = Some(frame);
                }
            }
        }

        if snap_end {
            let low = (old_end - before_end_ms).max(0);
            let high = old_end
                .saturating_add(lead_out_ms)
                .saturating_add(after_end_ms);
            if let Some((snapped, frame)) =
                nearest_keyframe_in_window(&keyframes, old_end, low, high, new_start + min_dur)
            {
                new_end = snapped;
                if new_end != old_end {
                    end_kf = Some(frame);
                }
            }
        }

        if new_end < new_start + min_dur {
            new_start = old_start;
            start_kf = None;
            if new_end < new_start + min_dur {
                new_end = old_end;
                end_kf = None;
            }
        }

        if new_start != old_start {
            snapped_starts += 1;
        }
        if new_end != old_end {
            snapped_ends += 1;
        }
        edits.push(PlannedEdit {
            line: line.id,
            before_start_ms: old_start,
            before_end_ms: old_end,
            after_start_ms: new_start,
            after_end_ms: new_end,
            new_text: None,
            start_keyframe: start_kf,
            end_keyframe: end_kf,
            matched_words: None,
        });
    }

    let raw_name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Snap to keyframes");
    let (revision, changed) = if dry_run {
        (expected_rev, edits.iter().any(PlannedEdit::changed))
    } else {
        commit_timing_edits(api, host, caller, doc_id, expected_rev, raw_name, &edits)?
    };
    let (changes, affected_count, truncated) = format_changes_json(&edits);

    Ok(json!({
        "document": doc_id.0,
        "revision": revision,
        "dryRun": dry_run,
        "changed": changed,
        "scannedCount": targets.len(),
        "affectedCount": affected_count,
        "snappedStarts": snapped_starts,
        "snappedEnds": snapped_ends,
        "truncated": truncated,
        "changes": changes,
    }))
}

pub(crate) fn op_timing_fix_overlaps(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (doc_id, expected_rev) = check_writable_and_revision(host, caller, params, dry_run)?;
    let targets = {
        let session = host
            .documents
            .as_deref()
            .and_then(|d| d.session(doc_id))
            .ok_or_else(|| {
                Box::new(ApiError::new(
                    errors::NOT_FOUND,
                    "No open Document is available.",
                ))
            })?;
        select_target_lines(session, params)?
    };

    let strategy = params
        .get("strategy")
        .and_then(Value::as_str)
        .unwrap_or("trim_previous");
    let min_gap_ms = snap_cs(params.get("minGapMs").and_then(Value::as_i64).unwrap_or(0));
    let max_overlap_ms = params.get("maxOverlapMs").and_then(Value::as_i64);
    let min_duration_ms = snap_cs(
        params
            .get("minDurationMs")
            .and_then(Value::as_i64)
            .unwrap_or(100),
    )
    .max(10);
    let same_style_only = params
        .get("sameStyleOnly")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let same_layer_only = params
        .get("sameLayerOnly")
        .and_then(Value::as_bool)
        .unwrap_or(true);

    struct WorkingLine {
        id: LineId,
        row: usize,
        orig_start: i64,
        orig_end: i64,
        start: i64,
        end: i64,
    }

    let mut groups: BTreeMap<(i64, Vec<u8>), Vec<WorkingLine>> = BTreeMap::new();
    for (row, line) in &targets {
        let layer_key = if same_layer_only { line.layer.value } else { 0 };
        let style_key = if same_style_only {
            line.style.as_slice().to_vec()
        } else {
            Vec::new()
        };
        let start = ms_of(&line.start);
        let end = ms_of(&line.end);
        groups
            .entry((layer_key, style_key))
            .or_default()
            .push(WorkingLine {
                id: line.id,
                row: *row,
                orig_start: start,
                orig_end: end,
                start,
                end,
            });
    }

    let mut overlaps_found = 0usize;
    let mut overlaps_fixed = 0usize;
    let mut overlaps_skipped = 0usize;
    let mut all_working: Vec<WorkingLine> = Vec::with_capacity(targets.len());

    for (_, mut track) in groups {
        track.sort_unstable_by_key(|l| (l.start, l.end, l.row));
        for i in 1..track.len() {
            let (left, right) = track.split_at_mut(i);
            let prev = &mut left[i - 1];
            let next = &mut right[0];

            let overlap = prev.end - next.start;
            let violation = prev.end - (next.start - min_gap_ms);
            if violation <= 0 {
                continue;
            }
            overlaps_found += 1;
            if let Some(max_ov) = max_overlap_ms
                && overlap > max_ov
            {
                overlaps_skipped += 1;
                continue;
            }

            let prev_min = min_duration_ms.min((prev.end - prev.start).max(10));
            let next_min = min_duration_ms.min((next.end - next.start).max(10));
            let prev_before = (prev.start, prev.end);
            let next_before = (next.start, next.end);
            let min_prev_end = snap_cs(prev.start + prev_min).min(prev.end);
            let max_next_start = snap_cs(next.end - next_min).max(next.start);

            match strategy {
                "trim_previous" => {
                    let target_end = snap_cs(next.start - min_gap_ms);
                    prev.end = target_end.max(min_prev_end).min(prev.end);
                    if prev.end + min_gap_ms > next.start {
                        let pushed = next_cs(prev.end + min_gap_ms);
                        next.start = pushed.min(max_next_start).max(next.start);
                    }
                }
                "trim_next" => {
                    let target_start = next_cs(prev.end + min_gap_ms);
                    next.start = target_start.min(max_next_start).max(next.start);
                    if prev.end + min_gap_ms > next.start {
                        prev.end = snap_cs(next.start - min_gap_ms)
                            .max(min_prev_end)
                            .min(prev.end);
                    }
                }
                "midpoint" => {
                    let mid = (prev.end + next.start) / 2;
                    let half_gap = min_gap_ms / 2;
                    let target_prev_end = snap_cs(mid - half_gap);
                    prev.end = target_prev_end.max(min_prev_end).min(prev.end);
                    let target_next_start = next_cs(prev.end + min_gap_ms);
                    next.start = target_next_start.min(max_next_start).max(next.start);
                }
                "shift_next" => {
                    let shifted = next_cs(next.start + violation);
                    let delta = shifted - next.start;
                    next.start = shifted;
                    next.end = snap_cs(next.end + delta).max(snap_cs(next.start + next_min));
                }
                _ => {}
            }

            if (prev.start, prev.end) != prev_before || (next.start, next.end) != next_before {
                overlaps_fixed += 1;
            } else {
                overlaps_skipped += 1;
            }
        }
        all_working.extend(track);
    }

    all_working.sort_unstable_by_key(|l| l.row);
    let edits: Vec<PlannedEdit> = all_working
        .into_iter()
        .map(|l| PlannedEdit {
            line: l.id,
            before_start_ms: l.orig_start,
            before_end_ms: l.orig_end,
            after_start_ms: l.start,
            after_end_ms: l.end,
            new_text: None,
            start_keyframe: None,
            end_keyframe: None,
            matched_words: None,
        })
        .collect();

    let raw_name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Fix overlaps");
    let (revision, changed) = if dry_run {
        (expected_rev, edits.iter().any(PlannedEdit::changed))
    } else {
        commit_timing_edits(api, host, caller, doc_id, expected_rev, raw_name, &edits)?
    };
    let (changes, affected_count, truncated) = format_changes_json(&edits);

    Ok(json!({
        "document": doc_id.0,
        "revision": revision,
        "dryRun": dry_run,
        "changed": changed,
        "scannedCount": targets.len(),
        "overlapsFound": overlaps_found,
        "overlapsFixed": overlaps_fixed,
        "overlapsSkipped": overlaps_skipped,
        "affectedCount": affected_count,
        "truncated": truncated,
        "changes": changes,
    }))
}

pub(crate) fn op_timing_apply_lead(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let lead_in_ms = params.get("leadInMs").and_then(Value::as_i64).unwrap_or(0);
    let lead_out_ms = params.get("leadOutMs").and_then(Value::as_i64).unwrap_or(0);
    let shift_ms = params.get("shiftMs").and_then(Value::as_i64).unwrap_or(0);
    let min_gap_ms = params.get("minGapMs").and_then(Value::as_i64).map(snap_cs);
    let max_gap_close_ms = params
        .get("maxGapCloseMs")
        .and_then(Value::as_i64)
        .map(snap_cs);
    if lead_in_ms == 0
        && lead_out_ms == 0
        && shift_ms == 0
        && min_gap_ms.is_none()
        && max_gap_close_ms.is_none()
    {
        return Err(bad_param(
            "",
            "provide at least one of leadInMs, leadOutMs, shiftMs, minGapMs, or maxGapCloseMs",
        ));
    }

    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (doc_id, expected_rev) = check_writable_and_revision(host, caller, params, dry_run)?;
    let (targets, immutable_by_layer) = {
        let session = host
            .documents
            .as_deref()
            .and_then(|d| d.session(doc_id))
            .ok_or_else(|| {
                Box::new(ApiError::new(
                    errors::NOT_FOUND,
                    "No open Document is available.",
                ))
            })?;
        let targets = select_target_lines(session, params)?;
        let target_ids: BTreeSet<LineId> = targets.iter().map(|(_, l)| l.id).collect();
        let include_comments = params
            .get("includeComments")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let mut by_layer: BTreeMap<i64, Vec<(i64, i64)>> = BTreeMap::new();
        for line in session.document().lines() {
            if target_ids.contains(&line.id) || (!include_comments && line.comment) {
                continue;
            }
            by_layer
                .entry(line.layer.value)
                .or_default()
                .push((ms_of(&line.start), ms_of(&line.end)));
        }
        (targets, by_layer)
    };

    let prevent_overlaps = params
        .get("preventOverlaps")
        .and_then(Value::as_bool)
        .unwrap_or(true);
    let min_duration_ms = snap_cs(
        params
            .get("minDurationMs")
            .and_then(Value::as_i64)
            .unwrap_or(100),
    )
    .max(10);
    let shift_tag_times = params
        .get("shiftTagTimes")
        .and_then(Value::as_bool)
        .unwrap_or(false);

    struct LeadLine {
        id: LineId,
        row: usize,
        orig_start: i64,
        orig_end: i64,
        shifted_start: i64,
        shifted_end: i64,
        start: i64,
        end: i64,
        immutable_next_start: Option<i64>,
        text: Vec<u8>,
    }

    let required_gap = min_gap_ms.unwrap_or(0);
    let mut groups: BTreeMap<i64, Vec<LeadLine>> = BTreeMap::new();
    for (row, line) in &targets {
        let orig_start = ms_of(&line.start);
        let orig_end = ms_of(&line.end);
        let min_dur = min_duration_ms.min((orig_end - orig_start).max(10));
        let shifted_start = moved_by(orig_start, shift_ms);
        let shifted_end = moved_by(orig_end, shift_ms).max(snap_cs(shifted_start + min_dur));
        let mut start = moved_by(shifted_start, -lead_in_ms);
        let mut end = moved_by(shifted_end, lead_out_ms).max(snap_cs(start + min_dur));

        let mut immutable_next_start = None;
        if let Some(neighbors) = immutable_by_layer.get(&line.layer.value) {
            let prev_bound = neighbors
                .iter()
                .filter(|&&(_, u_end)| {
                    u_end <= shifted_start && (shift_ms != 0 || u_end <= orig_start)
                })
                .map(|&(_, u_end)| u_end)
                .max();
            let next_bound = neighbors
                .iter()
                .filter(|&&(u_start, _)| {
                    u_start >= shifted_end && (shift_ms != 0 || u_start >= orig_end)
                })
                .map(|&(u_start, _)| u_start)
                .min();
            immutable_next_start = next_bound;

            if prevent_overlaps || min_gap_ms.is_some() {
                if let Some(p_end) = prev_bound
                    && start < p_end + required_gap
                    && (start < shifted_start || min_gap_ms.is_some())
                {
                    start = next_cs(p_end + required_gap)
                        .min(snap_cs(end - min_dur))
                        .max(start);
                }
                if let Some(n_start) = next_bound
                    && end + required_gap > n_start
                    && (end > shifted_end || min_gap_ms.is_some())
                {
                    end = snap_cs(n_start - required_gap)
                        .min(end)
                        .max(snap_cs(start + min_dur));
                }
            }
        }

        groups.entry(line.layer.value).or_default().push(LeadLine {
            id: line.id,
            row: *row,
            orig_start,
            orig_end,
            shifted_start,
            shifted_end,
            start,
            end,
            immutable_next_start,
            text: line.text.clone(),
        });
    }

    let mut all_lines: Vec<LeadLine> = Vec::with_capacity(targets.len());

    for (_, mut track) in groups {
        track.sort_unstable_by_key(|l| (l.orig_start, l.orig_end, l.row));

        for i in 1..track.len() {
            let (left, right) = track.split_at_mut(i);
            let prev = &mut left[i - 1];
            let next = &mut right[0];
            let was_overlapping = prev.orig_end > next.orig_start;

            if (min_gap_ms.is_some() || (prevent_overlaps && !was_overlapping))
                && prev.end + required_gap > next.start
            {
                let prev_min = min_duration_ms.min((prev.orig_end - prev.orig_start).max(10));
                let next_min = min_duration_ms.min((next.orig_end - next.orig_start).max(10));
                let prev_wanted = prev.end;
                let next_wanted = next.start;
                let prev_expanded = prev_wanted > prev.shifted_end;
                let next_expanded = next_wanted < next.shifted_start;
                let min_prev_end = snap_cs(prev.start + prev_min);
                let max_next_start = snap_cs(next.end - next_min);

                if prev_expanded && next_expanded && prev.shifted_end <= next.shifted_start {
                    let mid = (prev.shifted_end + next.shifted_start) / 2;
                    let half = required_gap / 2;
                    let cand_prev = snap_cs(mid - half);
                    let cand_next = snap_cs(cand_prev + required_gap);

                    if cand_next < next_wanted {
                        next.start = next_wanted;
                        prev.end = snap_cs(next.start - required_gap)
                            .min(prev_wanted)
                            .max(min_prev_end);
                    } else if cand_prev > prev_wanted {
                        prev.end = prev_wanted;
                        next.start = next_cs(prev.end + required_gap)
                            .min(max_next_start)
                            .max(next_wanted);
                    } else {
                        prev.end = cand_prev.min(prev_wanted).max(min_prev_end);
                        next.start = next_cs(prev.end + required_gap)
                            .min(max_next_start)
                            .max(next_wanted);
                    }
                } else if prev_expanded {
                    prev.end = snap_cs(next.start - required_gap)
                        .min(prev_wanted)
                        .max(min_prev_end);
                } else if next_expanded {
                    next.start = next_cs(prev.end + required_gap)
                        .min(max_next_start)
                        .max(next_wanted);
                } else {
                    prev.end = snap_cs(next.start - required_gap)
                        .min(prev_wanted)
                        .max(min_prev_end);
                }
            }
        }

        if let Some(close_max) = max_gap_close_ms {
            for i in 0..track.len() {
                let next_start = track.get(i + 1).map(|next| next.start);
                let line = &mut track[i];
                let bounds = next_start.into_iter().chain(line.immutable_next_start);
                let Some(bound_start) = bounds.min() else {
                    continue;
                };
                let gap = bound_start - line.end;
                if gap > required_gap && gap <= close_max {
                    line.end = snap_cs(bound_start - required_gap).max(line.end);
                }
            }
        }
        all_lines.extend(track);
    }

    all_lines.sort_unstable_by_key(|l| l.row);
    let edits: Vec<PlannedEdit> = all_lines
        .into_iter()
        .map(|l| {
            let new_text = if shift_tag_times {
                let start_adj = (l.shifted_start - l.start)
                    .clamp(i64::from(i32::MIN), i64::from(i32::MAX))
                    as i32;
                if start_adj != 0 {
                    let updated = change_tag_times(&l.text, start_adj, start_adj);
                    (updated != l.text).then_some(updated)
                } else {
                    None
                }
            } else {
                None
            };
            PlannedEdit {
                line: l.id,
                before_start_ms: l.orig_start,
                before_end_ms: l.orig_end,
                after_start_ms: l.start,
                after_end_ms: l.end,
                new_text,
                start_keyframe: None,
                end_keyframe: None,
                matched_words: None,
            }
        })
        .collect();

    let raw_name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Apply timing lead");
    let (revision, changed) = if dry_run {
        (expected_rev, edits.iter().any(PlannedEdit::changed))
    } else {
        commit_timing_edits(api, host, caller, doc_id, expected_rev, raw_name, &edits)?
    };
    let (changes, affected_count, truncated) = format_changes_json(&edits);

    Ok(json!({
        "document": doc_id.0,
        "revision": revision,
        "dryRun": dry_run,
        "changed": changed,
        "scannedCount": targets.len(),
        "affectedCount": affected_count,
        "truncated": truncated,
        "changes": changes,
    }))
}

pub(crate) fn strip_ass_text(raw: &[u8]) -> String {
    let text = String::from_utf8_lossy(raw);
    let mut out = String::with_capacity(text.len());
    let mut in_block = false;
    let last_close = text.rfind('}');
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c == '{' && last_close.is_some_and(|close| at < close) {
            in_block = true;
            continue;
        }
        if c == '}' && in_block {
            in_block = false;
            continue;
        }
        if in_block {
            continue;
        }
        if c == '\\'
            && let Some(&(_, next)) = chars.peek()
            && matches!(next, 'N' | 'n' | 'h')
        {
            chars.next();
            out.push(' ');
            continue;
        }
        out.push(c);
    }
    out
}

fn normalize_word_token(raw: &str) -> String {
    raw.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

fn line_tokens(text: &str) -> Vec<String> {
    let mut tokens: Vec<String> = text
        .split_whitespace()
        .map(normalize_word_token)
        .filter(|s| !s.is_empty())
        .collect();
    if tokens.is_empty() {
        let fallback = normalize_word_token(text);
        if !fallback.is_empty() {
            tokens.push(fallback);
        }
    }
    tokens
}

fn map_words_to_lines(
    lines: &[(usize, Line)],
    words: &[AlignedWord],
    padding_ms: i64,
    min_duration_ms: i64,
) -> Vec<PlannedEdit> {
    if lines.is_empty() || words.is_empty() {
        return Vec::new();
    }
    if lines.len() == 1 {
        let (_, line) = &lines[0];
        let old_start = ms_of(&line.start);
        let old_end = ms_of(&line.end);
        let first_ms = words.iter().map(|w| w.start_ms).min().unwrap_or(old_start);
        let last_ms = words.iter().map(|w| w.end_ms).max().unwrap_or(old_end);
        let after_start = snap_cs(first_ms.saturating_sub(padding_ms));
        let after_end =
            snap_cs(last_ms.saturating_add(padding_ms)).max(after_start + min_duration_ms);
        return vec![PlannedEdit {
            line: line.id,
            before_start_ms: old_start,
            before_end_ms: old_end,
            after_start_ms: after_start,
            after_end_ms: after_end,
            new_text: None,
            start_keyframe: None,
            end_keyframe: None,
            matched_words: Some(words.len()),
        }];
    }

    let word_norms: Vec<String> = words
        .iter()
        .map(|w| normalize_word_token(&w.text))
        .collect();
    let line_tok_lists: Vec<Vec<String>> = lines
        .iter()
        .map(|(_, l)| line_tokens(&strip_ass_text(&l.text)))
        .collect();
    let total_expected: usize = line_tok_lists.iter().map(|t| t.len().max(1)).sum();

    let mut edits = Vec::with_capacity(lines.len());
    let mut cursor = 0usize;

    for (idx, ((_, line), tokens)) in lines.iter().zip(&line_tok_lists).enumerate() {
        let old_start = ms_of(&line.start);
        let old_end = ms_of(&line.end);
        if cursor >= words.len() {
            edits.push(PlannedEdit {
                line: line.id,
                before_start_ms: old_start,
                before_end_ms: old_end,
                after_start_ms: old_start,
                after_end_ms: old_end,
                new_text: None,
                start_keyframe: None,
                end_keyframe: None,
                matched_words: Some(0),
            });
            continue;
        }

        let remaining_lines = lines.len() - idx - 1;
        let max_end_idx = words.len().saturating_sub(remaining_lines);
        let expected_count = if remaining_lines == 0 {
            words.len() - cursor
        } else {
            let scaled = (tokens.len().max(1) * words.len()).div_ceil(total_expected.max(1));
            scaled.max(1).min(max_end_idx.saturating_sub(cursor).max(1))
        };

        let start_idx = cursor;
        let mut end_idx = (start_idx + expected_count).min(words.len());

        if remaining_lines > 0 && !tokens.is_empty() {
            let mut matched_end = start_idx;
            let mut probe = start_idx;
            let lookahead_limit = (start_idx + tokens.len() + 3)
                .min(max_end_idx.max(start_idx + 1))
                .min(word_norms.len());
            let mut hits = 0usize;
            for tok in tokens {
                if probe >= lookahead_limit {
                    break;
                }
                if let Some(rel) = word_norms[probe..lookahead_limit].iter().position(|w| {
                    !w.is_empty()
                        && (w == tok || w.contains(tok.as_str()) || tok.contains(w.as_str()))
                }) {
                    probe += rel + 1;
                    matched_end = probe;
                    hits += 1;
                }
            }
            if hits > 0 {
                end_idx = matched_end.max(start_idx + 1).min(lookahead_limit);
            }
        }

        let slice = &words[start_idx..end_idx];
        cursor = end_idx;

        let first_ms = slice.iter().map(|w| w.start_ms).min().unwrap_or(old_start);
        let last_ms = slice.iter().map(|w| w.end_ms).max().unwrap_or(old_end);
        let after_start = snap_cs(first_ms.saturating_sub(padding_ms));
        let after_end =
            snap_cs(last_ms.saturating_add(padding_ms)).max(after_start + min_duration_ms);
        edits.push(PlannedEdit {
            line: line.id,
            before_start_ms: old_start,
            before_end_ms: old_end,
            after_start_ms: after_start,
            after_end_ms: after_end,
            new_text: None,
            start_keyframe: None,
            end_keyframe: None,
            matched_words: Some(slice.len()),
        });
    }

    edits
}

pub(crate) fn op_align_run(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let dry_run = params
        .get("dryRun")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let (doc_id, expected_rev) = check_writable_and_revision(host, caller, params, dry_run)?;

    let requested_program = params
        .get("program")
        .and_then(Value::as_str)
        .unwrap_or("auto");

    let resolved_program = if requested_program == "auto" {
        let available = host
            .align
            .as_deref()
            .map(|a| a.available_programs())
            .unwrap_or_default();
        if available.iter().any(|p| p == "whisperx") {
            "whisperx".to_owned()
        } else if available.iter().any(|p| p == "mfa") {
            "mfa".to_owned()
        } else {
            return fail_with(
                errors::UNAVAILABLE,
                "No external forced aligner (whisperx or mfa) is configured on PATH.",
                json!({ "reason": "missing" }),
            );
        }
    } else {
        requested_program.to_owned()
    };

    if host.align.is_none() && host.karaoke.is_none() {
        return fail_with(
            errors::UNAVAILABLE,
            "No external forced aligner host is available.",
            json!({ "reason": "missing" }),
        );
    }

    let language = params
        .get("language")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let dictionary = params
        .get("dictionary")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let acoustic_model = params
        .get("acousticModel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();

    for (ptr, value) in [
        ("/language", &language),
        ("/dictionary", &dictionary),
        ("/acousticModel", &acoustic_model),
    ] {
        if value.starts_with('-') {
            return Err(bad_param(ptr, "must not start with -"));
        }
    }

    if resolved_program == "mfa" && (dictionary.is_empty() || acoustic_model.is_empty()) {
        return Err(bad_param(
            "/dictionary",
            "MFA requires both dictionary and acousticModel (such as english_mfa)",
        ));
    }

    let targets = {
        let session = host
            .documents
            .as_deref()
            .and_then(|d| d.session(doc_id))
            .ok_or_else(|| {
                Box::new(ApiError::new(
                    errors::NOT_FOUND,
                    "No open Document is available.",
                ))
            })?;
        select_target_lines(session, params)?
    };

    if targets.is_empty() {
        return fail_with(
            errors::REFUSED,
            "No matching Lines were selected for forced alignment.",
            json!({ "reason": "no_lines" }),
        );
    }
    if targets.len() > MAX_ALIGN_LINES {
        return Err(bad_param(
            "/lines",
            format!("align.run supports at most {MAX_ALIGN_LINES} Lines per call"),
        ));
    }

    let mut request = AlignRequest {
        program: resolved_program.clone(),
        start_ms: i64::MAX,
        end_ms: 0,
        language,
        dictionary,
        acoustic_model,
        text: String::new(),
    };
    for (_, line) in &targets {
        request.start_ms = request.start_ms.min(ms_of(&line.start));
        request.end_ms = request.end_ms.max(ms_of(&line.end));
        let clean = strip_ass_text(&line.text);
        if !request.text.is_empty() {
            request.text.push('\n');
        }
        request.text.push_str(clean.trim());
    }
    if request.end_ms <= request.start_ms {
        return Err(bad_param(
            "/lines",
            "the selected Lines cover zero duration",
        ));
    }

    let result: AlignResult = if let Some(align) = host.align.as_deref_mut() {
        align.align(&request)
    } else if let Some(karaoke) = host.karaoke.as_deref_mut() {
        karaoke.align(&request)
    } else {
        return fail_with(
            errors::UNAVAILABLE,
            "No external forced aligner host is available.",
            json!({ "reason": "missing" }),
        );
    };

    if result.outcome != "aligned" {
        let code = if result.outcome == "failed" {
            errors::REFUSED
        } else {
            errors::UNAVAILABLE
        };
        let message = if result.message.is_empty() {
            "Forced alignment did not complete.".to_owned()
        } else {
            result.message
        };
        return fail_with(code, message, json!({ "reason": result.outcome }));
    }

    let padding_ms = params.get("paddingMs").and_then(Value::as_i64).unwrap_or(0);
    let min_duration_ms = snap_cs(
        params
            .get("minDurationMs")
            .and_then(Value::as_i64)
            .unwrap_or(100),
    )
    .max(10);

    let edits = map_words_to_lines(&targets, &result.words, padding_ms, min_duration_ms);
    let raw_name = params
        .get("name")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or("Forced alignment");

    let (revision, changed) = if dry_run {
        (expected_rev, edits.iter().any(PlannedEdit::changed))
    } else {
        commit_timing_edits(api, host, caller, doc_id, expected_rev, raw_name, &edits)?
    };
    let (changes, affected_count, truncated) = format_changes_json(&edits);
    let words_json: Vec<Value> = result
        .words
        .iter()
        .map(|w| {
            let start_ms = w.start_ms.max(0);
            let end_ms = w.end_ms.max(start_ms);
            json!({
                "text": w.text,
                "startMs": start_ms,
                "endMs": end_ms,
            })
        })
        .collect();

    Ok(json!({
        "document": doc_id.0,
        "revision": revision,
        "program": resolved_program,
        "dryRun": dry_run,
        "changed": changed,
        "scannedCount": targets.len(),
        "affectedCount": affected_count,
        "truncated": truncated,
        "words": words_json,
        "changes": changes,
    }))
}
