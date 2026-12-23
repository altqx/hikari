use std::collections::{HashMap, HashSet};
use std::path::Path;

use hikari_hss_session::{HssBinding, OpenBlock};
use hikari_subtitle::DocumentTime;
use serde_json::{Value, json};

use crate::file_ops::may_read;
use crate::host::ApiHost;
use crate::operations::target;
use crate::registry::{Api, ApiResult, Caller, err_with, errors, fail_with};

const MAX_FIELD_BYTES: usize = 4 * 1024 * 1024;

fn names<'a>(params: &'a Value, key: &str) -> Option<HashSet<&'a str>> {
    let list = params.get(key)?.as_array()?;
    Some(list.iter().filter_map(Value::as_str).collect())
}

fn id_of(open: &OpenBlock) -> Option<&str> {
    open.block.id().map(|id| id.as_str())
}

fn block_to_json(open: &OpenBlock) -> Value {
    let ms = |time: Option<DocumentTime>| time.map(|time| time.microseconds() / 1000);
    let (start, end) = open.block.head_times();
    json!({
        "id": id_of(open),
        "kind": open.block.kind_name(),
        "name": open.block.head_name(),
        "start": ms(start),
        "end": ms(end),
        "line": open.line.map(|line| line.0),
        "includedFrom": open.included_from,
    })
}

pub(crate) fn op_blocks_list(
    api: &Api,
    host: &ApiHost<'_>,
    caller: &Caller,
    params: &Value,
) -> ApiResult {
    let (id, session) = target(host, caller, params)?;
    let blocks = match HssBinding::of(session.document()) {
        Some(binding) => binding.open_blocks(session.document()).map_err(|_| {
            err_with(
                errors::REFUSED,
                "The .hss can't hold a change in this Document. The user sees which one when they save.",
                json!({ "document": id.0, "reason": "not_saveable" }),
            )
        })?,
        None => Vec::new(),
    };
    let kinds = names(params, "kinds");
    let ids = names(params, "ids");
    let known: HashSet<&str> = blocks.iter().filter_map(id_of).collect();
    if let Some(missing) = ids.iter().flatten().find(|id| !known.contains(*id)) {
        return fail_with(
            errors::NOT_FOUND,
            format!("No block has id {missing}."),
            json!({ "block": missing }),
        );
    }
    let is_wanted = |open: &&OpenBlock| {
        let Some(kind) = open.block.kind_name() else {
            return false;
        };
        kinds.as_ref().is_none_or(|kinds| kinds.contains(kind))
            && (ids.as_ref()).is_none_or(|ids| id_of(open).is_some_and(|id| ids.contains(id)))
    };
    let wanted: Vec<&OpenBlock> = blocks.iter().filter(is_wanted).collect();

    let path = host.documents.as_deref().and_then(|docs| docs.path(id));
    let folder = path.as_deref().and_then(|path| Path::new(path).parent());
    let mut readable: HashMap<&str, bool> = HashMap::new();
    let mut may_read_included = |file| {
        *readable.entry(file).or_insert_with(|| {
            folder.is_some_and(|folder| may_read(api, host, caller, &folder.join(file)))
        })
    };

    let number = |key, default| params.get(key).and_then(Value::as_u64).unwrap_or(default) as usize;
    let mut page = Vec::new();
    let mut bytes = 0;
    for open in wanted
        .iter()
        .skip(number("offset", 0))
        .take(number("limit", 1000))
    {
        let mut entry = block_to_json(open);
        if (open.included_from.as_deref()).is_none_or(&mut may_read_included) {
            let fields = open.block.fields();
            let sizes = fields
                .iter()
                .map(|field| field.key.len() + field.value.as_ref().map_or(0, String::len));
            let size: usize = sizes.sum();
            if size <= MAX_FIELD_BYTES {
                if bytes + size > MAX_FIELD_BYTES {
                    break;
                }
                bytes += size;
                let fields = fields.into_iter().map(|field| {
                    json!({ "key": field.key, "value": field.value.map_or(json!(true), Value::from) })
                });
                entry["fields"] = fields.collect();
            }
        }
        page.push(entry);
    }
    Ok(json!({ "revision": session.revision(), "total": wanted.len(), "blocks": page }))
}
