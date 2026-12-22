use serde_json::{Value, json};

use crate::host::ApiHost;
use crate::registry::{ApiResult, Caller, errors, fail};

pub(crate) fn op_presence_set_text(
    host: &mut ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let Some(plugin) = caller.plugin_id().filter(|_| caller.presence) else {
        return fail(
            errors::NOT_GRANTED,
            "Only a plugin whose manifest asks for presence may set Discord status text.",
        );
    };
    let Some(presence) = host.presence.as_deref_mut() else {
        return fail(
            errors::UNAVAILABLE,
            "Discord presence isn't available here.",
        );
    };
    presence.set_plugin_text(plugin, params["text"].as_str().unwrap_or(""));
    Ok(json!({}))
}
