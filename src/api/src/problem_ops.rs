use std::collections::{HashMap, HashSet};

use hikari_document::{DocumentId, DocumentSession, SubtitleDocument};
use hikari_subtitle::{Line, LineId};
use hikari_tools::problems::{
    HeldProblem, Problem, ProblemEdit, ProblemField, ProblemFix, ProblemSeverity, QC_SOURCE,
    problem_field_text,
};
use hikari_tools::qc_notes::{QcNote, document_qc_notes, qc_note_line, qc_note_time_text};
use serde_json::{Value, json};

use crate::host::ApiHost;
use crate::operations::target;
use crate::registry::{Api, ApiError, ApiResult, Caller, err, err_with, errors, fail_with};
use crate::write_ops::op_document_apply;

const SEVERITIES: [(&str, ProblemSeverity); 4] = [
    ("error", ProblemSeverity::Error),
    ("warning", ProblemSeverity::Warning),
    ("info", ProblemSeverity::Info),
    ("hint", ProblemSeverity::Hint),
];
const MOST_MESSAGE_CHARACTERS: usize = 500;
const QC_NAME: &str = "QC notes";
const QC_ID_DIGITS: usize = 16;

fn severity_name(severity: ProblemSeverity) -> &'static str {
    SEVERITIES
        .iter()
        .find(|(_, s)| *s == severity)
        .map_or("error", |(name, _)| name)
}

fn severity_of(name: &str) -> ProblemSeverity {
    SEVERITIES
        .iter()
        .find(|(n, _)| *n == name)
        .map_or(ProblemSeverity::Error, |(_, severity)| *severity)
}

fn field_name(field: ProblemField) -> &'static str {
    match field {
        ProblemField::Text => "text",
        ProblemField::Translation => "translation",
    }
}

fn source_of(caller: &Caller) -> &str {
    caller.plugin_id().unwrap_or(&caller.id)
}

fn invalid(message: impl Into<String>, pointer: String) -> Box<ApiError> {
    err_with(
        errors::INVALID_PARAMS,
        message,
        json!({ "pointer": pointer }),
    )
}

fn stale(session: &DocumentSession, message: &str) -> Box<ApiError> {
    err_with(
        errors::STALE_REVISION,
        message,
        json!({ "current": session.revision() }),
    )
}

fn offset(object: &Value, key: &str) -> Option<usize> {
    object.get(key)?.as_u64().map(|n| n as usize)
}

fn text_of(object: &Value, key: &str) -> String {
    object[key].as_str().unwrap_or_default().to_owned()
}

pub(crate) fn utf16(bytes: &[u8]) -> Vec<u16> {
    String::from_utf8_lossy(bytes).encode_utf16().collect()
}

fn problem_of(
    given: &Value,
    at: &str,
    lines: &HashMap<LineId, &Line>,
) -> Result<Problem, Box<ApiError>> {
    let Some(line_id) = given.get("line").and_then(Value::as_u64).map(LineId) else {
        return Err(invalid(
            "Each problem names its Line.",
            format!("{at}/line"),
        ));
    };
    let Some(line) = lines.get(&line_id) else {
        return Err(err_with(
            errors::NOT_FOUND,
            format!("No Line {} in the Document.", line_id.0),
            json!({ "line": line_id.0, "pointer": format!("{at}/line") }),
        ));
    };
    let field = match given.get("field").and_then(Value::as_str) {
        Some("translation") => ProblemField::Translation,
        _ => ProblemField::Text,
    };
    let against = problem_field_text(line, field).to_vec();
    let length = utf16(&against).len();
    let from = offset(given, "from");
    let to = offset(given, "to");
    match (from, to) {
        (Some(_), None) => {
            return Err(invalid("from and to come together.", format!("{at}/to")));
        }
        (None, Some(_)) => {
            return Err(invalid("from and to come together.", format!("{at}/from")));
        }
        (Some(from), Some(to)) if from > to || to > length => {
            return Err(invalid(
                format!("from <= to <= {length}, the field's length in UTF-16, is needed."),
                format!("{at}/to"),
            ));
        }
        _ => {}
    }
    let mut fixes = Vec::new();
    let given_fixes = given.get("fixes").and_then(Value::as_array);
    for (f, fix) in given_fixes.into_iter().flatten().enumerate() {
        let mut edits = Vec::new();
        for (e, edit) in fix["edits"].as_array().into_iter().flatten().enumerate() {
            let from = offset(edit, "from").unwrap_or(0);
            let to = offset(edit, "to").unwrap_or(0);
            if from > to || to > length {
                return Err(invalid(
                    format!("An edit needs from <= to <= {length}."),
                    format!("{at}/fixes/{f}/edits/{e}/to"),
                ));
            }
            edits.push(ProblemEdit {
                from,
                to,
                insert: text_of(edit, "insert"),
            });
        }
        fixes.push(ProblemFix {
            title: text_of(fix, "title"),
            edits,
        });
    }
    Ok(Problem {
        line: line_id,
        field,
        from,
        to,
        severity: severity_of(given["severity"].as_str().unwrap_or_default()),
        message: text_of(given, "message"),
        code: text_of(given, "code"),
        fixes,
        against,
    })
}

fn may_set(host: &ApiHost<'_>, caller: &Caller) -> Result<(), Box<ApiError>> {
    if !caller.is_plugin() {
        return Err(err_with(
            errors::NOT_GRANTED,
            "Only plugins set problems.",
            json!({}),
        ));
    }
    if host.problems.is_none() {
        return Err(err(errors::UNAVAILABLE, "Problems are not available."));
    }
    Ok(())
}

pub(crate) fn op_problems_set(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    may_set(host, caller)?;
    let (id, session) = target(host, caller, params)?;
    if params["revision"].as_u64() != Some(session.revision()) {
        return Err(stale(
            session,
            "The Document changed since that revision; read it again.",
        ));
    }
    let lines: HashMap<LineId, &Line> = session
        .document()
        .lines()
        .map(|line| (line.id, &**line))
        .collect();
    let mut problems = Vec::new();
    for (i, given) in params["problems"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
    {
        problems.push(problem_of(given, &format!("/problems/{i}"), &lines)?);
    }
    let set = params
        .get("set")
        .and_then(Value::as_str)
        .unwrap_or("default");
    let count = problems.len();
    let held = host.problems.as_deref_mut().is_some_and(|store| {
        store.set(
            &caller.id,
            source_of(caller),
            &caller.label,
            id.0,
            set,
            problems,
        )
    });
    if !held {
        return fail_with(
            errors::REFUSED,
            "A plugin holds at most 20000 problems per Document.",
            json!({ "reason": "too_many" }),
        );
    }
    Ok(json!({ "document": id.0, "count": count }))
}

pub(crate) fn op_problems_clear(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    may_set(host, caller)?;
    let document = match params.get("document") {
        Some(_) => Some(target(host, caller, params)?.0.0),
        None => None,
    };
    let set = params.get("set").and_then(Value::as_str);
    let cleared = host
        .problems
        .as_deref_mut()
        .map_or(0, |store| store.clear(source_of(caller), document, set));
    Ok(json!({ "cleared": cleared }))
}

struct QcProblem {
    id: String,
    note: QcNote,
    line: Option<LineId>,
}

fn note_hash(note: &QcNote) -> u64 {
    const PRIME: u64 = 0x0100_0000_01b3;
    let ms = note.ms.to_string();
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    for part in [ms.as_bytes(), &note.section, &note.text] {
        for &byte in part.iter().chain([&0xff]) {
            hash = (hash ^ u64::from(byte)).wrapping_mul(PRIME);
        }
    }
    hash
}

fn qc_problems(document: &SubtitleDocument) -> Vec<QcProblem> {
    let mut seen: HashMap<u64, usize> = HashMap::new();
    document_qc_notes(document)
        .into_iter()
        .filter(|note| !note.done)
        .map(|note| {
            let hash = note_hash(&note);
            let again = seen.entry(hash).or_insert(0);
            let id = match *again {
                0 => format!("q{hash:016x}"),
                n => format!("q{hash:016x}-{n}"),
            };
            *again += 1;
            let line = qc_note_line(document.lines().map(|line| &**line), note.ms);
            QcProblem { id, note, line }
        })
        .collect()
}

fn is_qc_id(id: &str) -> bool {
    let Some((digits, again)) = id
        .strip_prefix('q')
        .and_then(|rest| rest.split_at_checked(QC_ID_DIGITS))
    else {
        return false;
    };
    let is_count = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    digits.bytes().all(|b| b.is_ascii_hexdigit())
        && (again.is_empty() || again.strip_prefix('-').is_some_and(is_count))
}

fn qc_message(note: &QcNote) -> String {
    let text = String::from_utf8_lossy(&note.text).replace("\\N", "\n");
    if text.is_empty() {
        return String::from_utf8_lossy(&qc_note_time_text(note.ms)).into_owned();
    }
    text.chars().take(MOST_MESSAGE_CHARACTERS).collect()
}

fn qc_json(qc: &QcProblem) -> Value {
    let mut out = json!({
        "id": qc.id,
        "time": qc.note.ms,
        "severity": "info",
        "message": qc_message(&qc.note),
        "source": {
            "kind": "qc",
            "id": QC_SOURCE,
            "set": String::from_utf8_lossy(&qc.note.section),
            "name": QC_NAME,
        },
    });
    if let Some(line) = qc.line {
        out["line"] = json!(line.0);
    }
    out
}

fn problem_json(held: &HeldProblem, name: &str) -> Value {
    let problem = &held.problem;
    let mut out = json!({
        "id": held.id,
        "line": problem.line.0,
        "field": field_name(problem.field),
        "severity": severity_name(problem.severity),
        "message": problem.message,
        "source": {
            "kind": "plugin",
            "id": held.source,
            "set": held.set,
            "name": name,
        },
    });
    if let (Some(from), Some(to)) = (problem.from, problem.to) {
        out["from"] = json!(from);
        out["to"] = json!(to);
    }
    if !problem.code.is_empty() {
        out["code"] = json!(problem.code);
    }
    if !problem.fixes.is_empty() {
        out["fixes"] = problem
            .fixes
            .iter()
            .map(|fix| {
                let edits: Vec<Value> = fix
                    .edits
                    .iter()
                    .map(|edit| json!({ "from": edit.from, "to": edit.to, "insert": edit.insert }))
                    .collect();
                json!({ "title": fix.title, "edits": edits })
            })
            .collect();
    }
    out
}

fn is_current(held: &HeldProblem, document: &SubtitleDocument) -> bool {
    document.line(held.problem.line).is_some_and(|line| {
        problem_field_text(line, held.problem.field) == held.problem.against.as_slice()
    })
}

pub(crate) fn op_problems_list(host: &ApiHost<'_>, caller: &Caller, params: &Value) -> ApiResult {
    let (id, session) = target(host, caller, params)?;
    let document = session.document();
    let only: Option<HashSet<u64>> = params
        .get("lines")
        .and_then(Value::as_array)
        .map(|lines| lines.iter().filter_map(Value::as_u64).collect());
    let least = params
        .get("severity")
        .and_then(Value::as_str)
        .map_or(ProblemSeverity::Hint, severity_of);
    let source = params.get("source").and_then(Value::as_str);
    let wanted = |line: Option<LineId>, severity: ProblemSeverity, from: &str| {
        source.is_none_or(|source| source == from)
            && severity <= least
            && only
                .as_ref()
                .is_none_or(|only| line.is_some_and(|line| only.contains(&line.0)))
    };

    let mut rows: Vec<(usize, usize, Value)> = Vec::new();
    if source.is_none_or(|source| source == QC_SOURCE) && ProblemSeverity::Info <= least {
        for qc in qc_problems(document) {
            if wanted(qc.line, ProblemSeverity::Info, QC_SOURCE) {
                let row = qc.line.and_then(|line| document.row(line));
                rows.push((row.unwrap_or(usize::MAX), 0, qc_json(&qc)));
            }
        }
    }
    if let Some(store) = host.problems.as_deref() {
        store.for_each(id.0, |held, name| {
            let problem = &held.problem;
            if !wanted(Some(problem.line), problem.severity, &held.source)
                || !is_current(held, document)
            {
                return;
            }
            if let Some(row) = document.row(problem.line) {
                rows.push((row, problem.from.unwrap_or(0), problem_json(held, name)));
            }
        });
    }
    rows.sort_by_key(|(row, from, _)| (*row, *from));
    let problems: Vec<Value> = rows.into_iter().map(|(_, _, problem)| problem).collect();
    Ok(json!({
        "document": id.0,
        "revision": session.revision(),
        "problems": problems,
    }))
}

fn fixed_text(against: &[u8], fix: &ProblemFix) -> Result<String, Box<ApiError>> {
    let mut edits: Vec<&ProblemEdit> = fix.edits.iter().collect();
    edits.sort_by_key(|edit| edit.from);
    if edits.windows(2).any(|pair| pair[1].from < pair[0].to) {
        return Err(invalid("The fix's edits overlap.", "/fix".to_owned()));
    }
    let before = utf16(against);
    let mut after: Vec<u16> = Vec::with_capacity(before.len());
    let mut at = 0;
    for edit in edits {
        after.extend_from_slice(&before[at..edit.from]);
        after.extend(edit.insert.encode_utf16());
        at = edit.to;
    }
    after.extend_from_slice(&before[at..]);
    Ok(String::from_utf16_lossy(&after))
}

fn fix_edits(
    host: &ApiHost<'_>,
    id: DocumentId,
    session: &DocumentSession,
    params: &Value,
) -> Result<(Value, String), Box<ApiError>> {
    let problem = params["problem"].as_str().unwrap_or_default();
    let index = params["fix"].as_u64().unwrap_or(u64::MAX) as usize;
    if is_qc_id(problem) {
        if qc_problems(session.document())
            .iter()
            .any(|qc| qc.id == problem)
        {
            return Err(invalid("A QC note has no quick fixes.", "/fix".to_owned()));
        }
        return Err(stale(
            session,
            "That QC note changed or is done; list the problems again.",
        ));
    }
    let store = host.problems.as_deref();
    let Some((store, held)) = store.and_then(|store| Some((store, store.find(id.0, problem)?)))
    else {
        if store.is_some_and(|store| store.gave(problem)) {
            return Err(stale(
                session,
                "That problem is gone; list the problems again.",
            ));
        }
        return Err(err_with(
            errors::NOT_FOUND,
            format!("No problem has id {problem}."),
            json!({ "problem": problem }),
        ));
    };
    let fixes = &held.problem.fixes;
    let Some(fix) = fixes.get(index) else {
        return Err(invalid(
            format!("The problem has {} fixes.", fixes.len()),
            "/fix".to_owned(),
        ));
    };
    if !is_current(held, session.document()) {
        return Err(stale(
            session,
            "The Line changed since the problem was set; list the problems again.",
        ));
    }
    let mut fields = serde_json::Map::new();
    fields.insert(
        field_name(held.problem.field).to_owned(),
        Value::String(fixed_text(&held.problem.against, fix)?),
    );
    let apply = json!({
        "document": id.0,
        "revision": session.revision(),
        "name": fix.title,
        "edits": [{ "op": "set_line", "line": held.problem.line.0, "fields": fields }],
    });
    Ok((apply, store.name(&held.source).to_owned()))
}

pub(crate) fn op_problems_fix(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, session) = target(host, caller, params)?;
    let (apply, source_name) = fix_edits(host, id, session, params)?;
    let named = Caller {
        label: source_name,
        ..caller.clone()
    };
    op_document_apply(api, host, &named, &apply)
}
