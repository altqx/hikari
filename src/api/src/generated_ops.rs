use hikari_document::{Command, CommandRefusal, SubtitleDocument};
use hikari_hss::GeneratorFailure;
use hikari_hss_session::{
    BlockFailure, GeneratedEditError, GeneratedView, bake, bake_all, remove_effects, reroll,
    reroll_all, update_rules,
};
use hikari_subtitle::LineId;
use serde_json::{Map, Value, json};
use std::collections::BTreeSet;

use crate::effects_ops::{check_writable, refusal_error};
use crate::host::ApiHost;
use crate::registry::{Api, ApiResult, Caller, errors, fail, fail_with};

fn sources(params: &Value) -> Option<Vec<LineId>> {
    let lines = params.get("lines")?.as_array()?;
    Some(lines.iter().filter_map(Value::as_u64).map(LineId).collect())
}

fn refused(why: &GeneratedEditError) -> ApiResult {
    let (code, message, data) = match why {
        GeneratedEditError::NotHss => (
            errors::UNAVAILABLE,
            "Only a .hss has generated Lines.",
            json!({ "reason": "not_hss" }),
        ),
        GeneratedEditError::ReadOnly => (
            errors::READ_ONLY,
            "The .hss is open read-only.",
            Value::Null,
        ),
        GeneratedEditError::Included(line) => (
            errors::REFUSED,
            "An included file has this Line, so it can only be baked there.",
            json!({ "reason": "included", "line": line.0 }),
        ),
        GeneratedEditError::NothingGenerated(line) => (
            errors::REFUSED,
            "No block of the file makes Lines from this Line that this operation can change.",
            json!({ "reason": "nothing_generated", "line": line.0 }),
        ),
        GeneratedEditError::NothingToBake => (
            errors::REFUSED,
            "The file has no generated Lines.",
            json!({ "reason": "nothing_generated" }),
        ),
        GeneratedEditError::NotMade(block) => (
            errors::REFUSED,
            "The Lines of this source aren't made for the Document as it is now. Try again in a moment.",
            json!({ "reason": "not_made", "block": block.as_str() }),
        ),
        GeneratedEditError::NoPlace(line) => (
            errors::REFUSED,
            "The block doesn't say what this Line is for, so it can only be baked.",
            json!({ "reason": "no_place", "line": line.0 }),
        ),
        GeneratedEditError::Id(_) => (
            errors::UNAVAILABLE,
            "The system gave no random numbers.",
            Value::Null,
        ),
    };
    fail_with(code, message, data)
}

fn failure_behind<'a>(
    why: &GeneratedEditError,
    view: &'a GeneratedView,
) -> Option<&'a BlockFailure> {
    let about = match why {
        GeneratedEditError::NotMade(source) => Some(source),
        GeneratedEditError::NothingToBake => None,
        _ => return None,
    };
    let failures = view.failures();
    let mut failures = failures.filter(|(source, _)| about.is_none_or(|about| about == *source));
    let first = failures.next()?.1;
    let is_waiting = |failure: &&BlockFailure| failure.failure == GeneratorFailure::LuaNotAllowed;
    let waiting = failures.map(|(_, failure)| failure).find(is_waiting);
    Some(waiting.unwrap_or(first))
}

fn block_failed(failed: &BlockFailure) -> ApiResult {
    let (reason, message) = match failed.failure {
        GeneratorFailure::LuaNotAllowed => (
            "lua_not_trusted",
            "The block that makes these Lines runs Lua that the user hasn't allowed. The user can allow it in the bar above the Document.",
        ),
        _ => (
            "block_failed",
            "The block that makes these Lines failed, so there are none to bake. The Line's row in the Grid says why.",
        ),
    };
    let data = json!({ "reason": reason, "block": failed.block.as_str() });
    fail_with(errors::REFUSED, message, data)
}

/// Runs `edit` as one undo step. What it gives becomes the answer, with the revision; `None` leaves the Document as it is.
fn change(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
    name: &str,
    edit: impl FnOnce(&mut SubtitleDocument) -> Result<Option<Map<String, Value>>, GeneratedEditError>,
) -> ApiResult {
    let id = check_writable(host, caller, params)?;
    let Some(session) = host
        .documents
        .as_deref_mut()
        .and_then(|docs| docs.session_mut(id))
    else {
        return fail(errors::NOT_FOUND, "The Document was closed.");
    };
    let before = session.document().clone();
    let previous = session.content_id();
    let mut done = None;
    let revision = session.revision();
    let command = Command::new(name, revision, BTreeSet::new(), true, |document| {
        let result = edit(document);
        let is_changed = matches!(result, Ok(Some(_)));
        done = Some(result);
        is_changed
    });
    let run = session.run(command);
    let answer = match (done, run) {
        (Some(Err(why)), _) => return refused(&why),
        (Some(Ok(Some(answer))), Ok(())) => Some(answer),
        (Some(Ok(None)), _) => None,
        (_, Err(refusal)) => return refusal_error(refusal, session),
        (None, Ok(())) => return refusal_error(CommandRefusal::Invalid, session),
    };
    let revision = session.revision();
    let Some(mut answer) = answer else {
        return Ok(json!({ "revision": revision, "changed": false }));
    };
    if caller.reviewed
        && let (Some(review), Some(docs)) = (host.review.as_deref_mut(), host.documents.as_deref())
        && let Some(session) = docs.session(id)
    {
        review.record_document_edit(
            id,
            &caller.id,
            &caller.label,
            name,
            &before,
            previous,
            session,
        );
    }
    if let Some(docs) = host.documents.as_deref_mut() {
        docs.committed(id);
    }
    api.document_changed(host, id);
    answer.insert("revision".to_owned(), json!(revision));
    Ok(Value::Object(answer))
}

fn answer<const N: usize>(entries: [(&str, Value); N]) -> Map<String, Value> {
    let entries = entries.into_iter();
    entries
        .map(|(key, value)| (key.to_owned(), value))
        .collect()
}

pub(crate) fn op_generated_bake(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let id = check_writable(host, caller, params)?;
    let docs = host.documents.as_deref();
    let view = docs.and_then(|docs| docs.generated(id)).unwrap_or_default();
    let mut failed = None;
    let answered = change(api, host, caller, params, "Bake", |document| {
        let baked = match sources(params) {
            Some(lines) => bake(document, &view, &lines),
            None => bake_all(document, &view),
        };
        let baked = baked.inspect_err(|why| failed = failure_behind(why, &view))?;
        let sources = baked.sources.iter().map(|(source, lines)| {
            let lines: Vec<u64> = lines.iter().map(|line| line.0).collect();
            json!({ "source": source.0, "lines": lines })
        });
        Ok(Some(answer([
            ("baked", sources.collect()),
            ("left", json!(baked.left)),
        ])))
    });
    failed.map_or(answered, block_failed)
}

pub(crate) fn op_generated_remove(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let lines = sources(params).unwrap_or_default();
    change(api, host, caller, params, "Remove effect", |document| {
        let removed = remove_effects(document, &lines)?;
        Ok(Some(answer([("removed", json!(removed))])))
    })
}

pub(crate) fn op_generated_reroll(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    change(api, host, caller, params, "Reroll", |document| {
        match sources(params) {
            Some(lines) => reroll(document, &lines)?,
            None => reroll_all(document)?,
        }
        Ok(Some(Map::new()))
    })
}

pub(crate) fn op_generated_update_rules(
    api: &mut Api,
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    change(api, host, caller, params, "Update rules", |document| {
        let is_changed = update_rules(document)?;
        Ok(is_changed.then(|| answer([("changed", json!(true))])))
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::HssId;
    use hikari_hss_session::SourceState;
    use std::collections::BTreeMap;
    use std::sync::Arc;

    #[test]
    fn a_bake_names_the_block_that_waits_for_the_users_yes() {
        let id = |text| HssId::parse(text).unwrap();
        let failure = |block, failure| BlockFailure {
            block: id(block),
            failure,
        };
        let failures = vec![
            failure("cccccccc", GeneratorFailure::Stopped),
            failure("dddddddd", GeneratorFailure::LuaNotAllowed),
        ];
        let view = GeneratedView {
            sources: Arc::new(BTreeMap::from([
                (id("aaaaaaaa"), SourceState::Failed(failures)),
                (id("bbbbbbbb"), SourceState::Making { expected: None }),
            ])),
            ..GeneratedView::default()
        };
        let not_made = |source| GeneratedEditError::NotMade(id(source));
        for why in [not_made("aaaaaaaa"), GeneratedEditError::NothingToBake] {
            let answer = block_failed(failure_behind(&why, &view).unwrap()).unwrap_err();
            let expected = json!({ "reason": "lua_not_trusted", "block": "dddddddd" });
            assert_eq!(answer.data, expected);
        }
        assert_eq!(failure_behind(&not_made("bbbbbbbb"), &view), None);
    }
}
