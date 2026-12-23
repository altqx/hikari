use serde_json::{Value, json};

use crate::host::{
    ApiHost, DialogAnswer, DialogControlInfo, LuaScript, LuaStart, MacroRequest, MacroStart,
};
use crate::karaoke_ops::check_macro_may_run;
use crate::operations::can_see_document;
use crate::registry::{ApiResult, Caller, dialog_answer_to_json, errors, fail, fail_with};

fn macro_start_error(why: MacroStart, file: &str, macro_name: &str) -> ApiResult {
    let refused = |reason: &str, message: String| {
        fail_with(errors::REFUSED, message, json!({ "reason": reason }))
    };
    match why {
        MacroStart::Busy => fail(
            errors::BUSY,
            "Another macro is running; try again when it ends.",
        ),
        MacroStart::NoDocument => refused(
            "no_document",
            "Open a document to run the macro on.".to_owned(),
        ),
        MacroStart::NotFound => fail_with(
            errors::NOT_FOUND,
            format!("No loaded macro \"{macro_name}\" in {file}."),
            json!({ "file": file, "macro": macro_name }),
        ),
        MacroStart::Ambiguous => refused(
            "ambiguous",
            format!("More than one loaded script is named {file}."),
        ),
        MacroStart::Disabled => refused(
            "disabled",
            "The macro's script is not loaded or not shown in this window.".to_owned(),
        ),
        MacroStart::NotApproved => refused(
            "not_approved",
            format!("{file} changed since it was loaded; the user has to load it again."),
        ),
    }
}

pub(crate) fn op_automation_macros(host: &ApiHost<'_>, params: &Value) -> ApiResult {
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
        if !m.enabled && !m.disabled_reason.is_empty() {
            obj["disabledReason"] = Value::String(m.disabled_reason);
        }
        out.push(obj);
    }
    Ok(json!({ "macros": out }))
}

fn dialog_value(value: &Value) -> Option<Value> {
    match value {
        Value::String(_) | Value::Bool(_) => Some(value.clone()),
        Value::Number(number) => Some(
            number
                .as_i64()
                .map_or_else(|| value.clone(), |whole| Value::from(whole as i32)),
        ),
        _ => None,
    }
}

fn dialog_answer(answer: &Value) -> DialogAnswer {
    let text = |of: &Value, key: &str| of[key].as_str().unwrap_or("").to_owned();
    DialogAnswer {
        key: text(answer, "key"),
        values: answer["values"]
            .as_object()
            .into_iter()
            .flatten()
            .filter_map(|(name, value)| Some((name.clone(), dialog_value(value)?)))
            .collect(),
        button: text(answer, "button"),
        controls: answer["controls"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|control| DialogControlInfo {
                name: text(control, "name"),
                kind: text(control, "kind"),
                ..Default::default()
            })
            .collect(),
    }
}

pub(crate) fn op_automation_run_macro(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    if !caller.is_plugin() {
        return fail_with(
            errors::NOT_GRANTED,
            "Only plugins run installed macros.",
            json!({}),
        );
    }
    let file = params["file"].as_str().unwrap_or("");
    let macro_name = params["macro"].as_str().unwrap_or("");
    let request = MacroRequest {
        file: file.to_owned(),
        macro_name: macro_name.to_owned(),
        show_answered: params["show"] == "prefilled",
        answers: params["answers"]
            .as_array()
            .into_iter()
            .flatten()
            .map(dialog_answer)
            .collect(),
    };
    let automation = host.automation.as_deref();
    if !automation.is_some_and(|automation| automation.has_run_macro()) {
        check_macro_may_run(host, file)?;
    }
    let Some(automation) = host.automation.as_deref_mut() else {
        return fail(errors::UNAVAILABLE, "Automation is not available.");
    };
    let run = match automation.run_macro(request) {
        Ok(run) => run,
        Err(why) => return macro_start_error(why, file, macro_name),
    };
    let sees_document = run
        .document
        .is_some_and(|document| match host.documents.as_deref() {
            Some(documents) => can_see_document(caller, documents, document),
            None => caller.all_documents || caller.attached.contains(&document),
        });
    let mut out = json!({
        "outcome": run.outcome,
        "message": run.message,
        "log": run.log,
    });
    if sees_document {
        out["dialogs"] = run.dialogs.iter().map(dialog_answer_to_json).collect();
    }
    Ok(out)
}

pub(crate) fn op_automation_run(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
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
