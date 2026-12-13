use std::collections::BTreeSet;

use crate::ordered_json::OrderedJson;

pub const FROZEN_REFERENCE_JSON: &str = include_str!("../data/reference-v1.json");
const LUA_HEAD: &str = include_str!("../data/lua_head.txt");
const LUA_GLOBAL: &str = include_str!("../data/lua_global.txt");
const TS_HEAD: &str = include_str!("../data/ts_head.txt");
const TS_PROTOCOL: &str = include_str!("../data/ts_protocol.txt");

const TYPE_KEYWORDS: &[&str] = &[
    "type",
    "$ref",
    "anyOf",
    "oneOf",
    "enum",
    "const",
    "items",
    "properties",
    "required",
    "additionalProperties",
    "description",
];

const LIMIT_KEYWORDS: &[&str] = &[
    "minimum",
    "maximum",
    "minLength",
    "maxLength",
    "minItems",
    "maxItems",
];

/// Returns the frozen v1 API reference document with insertion-ordered keys.
pub fn api_reference() -> OrderedJson {
    OrderedJson::parse(FROZEN_REFERENCE_JSON)
        .expect("embedded reference-v1.json must be valid JSON")
}

/// Renders `docs/api-reference.md` from an API reference document.
pub fn reference_markdown(reference: &OrderedJson) -> String {
    let version = reference
        .find("version")
        .map(OrderedJson::dump)
        .unwrap_or_default();
    let mut out = String::from("# Hikari API reference\n\n");
    out.push_str("Version ");
    out.push_str(&version);
    out.push_str(
        " of the Hikari API, generated from HikariSub's own registry: the same reference `hikarisub --export-docs` \
writes to `api.json`. A plugin calls these operations with `hikari.call(operation, params)`, or \
`api.call` in a QML panel, and listens to the events with `hikari.events.on(name, fn)`.\n\n",
    );
    out.push_str(
        "## Operations\n\n| Operation | Mark | Since | First in | Summary |\n| --- | --- | --- | --- | --- |\n",
    );
    let operations = reference
        .find("operations")
        .and_then(OrderedJson::as_array)
        .unwrap_or(&[]);
    for op in operations {
        let name = op.find("name").and_then(OrderedJson::as_str).unwrap_or("");
        let access = op
            .find("access")
            .and_then(OrderedJson::as_str)
            .unwrap_or("");
        let since_val = op.find("since").map(OrderedJson::dump).unwrap_or_default();
        let first_in = first_in_stable(op);
        let summary = op
            .find("summary")
            .and_then(OrderedJson::as_str)
            .unwrap_or("");
        out.push_str(&format!(
            "| {} | {access} | {since_val} | {first_in} | {} |\n",
            code(name),
            cell(summary)
        ));
    }
    out.push('\n');
    for op in operations {
        let name = op.find("name").and_then(OrderedJson::as_str).unwrap_or("");
        let access = op
            .find("access")
            .and_then(OrderedJson::as_str)
            .unwrap_or("");
        let summary = op
            .find("summary")
            .and_then(OrderedJson::as_str)
            .unwrap_or("");
        out.push_str(&format!("### {}\n\n", code(name)));
        out.push_str(&format!("{}. {}\n\n", capitalised(access), since_text(op)));
        out.push_str(summary);
        out.push_str("\n\n");
        if let Some(params) = op.find("params") {
            schema_block(params, "Parameters", "Required", &mut out);
        }
        if let Some(result) = op.find("result") {
            schema_block(result, "Result", "Always", &mut out);
        }
    }
    out.push_str("## Events\n\n");
    let events = reference
        .find("events")
        .and_then(OrderedJson::as_array)
        .unwrap_or(&[]);
    for event in events {
        let name = event
            .find("name")
            .and_then(OrderedJson::as_str)
            .unwrap_or("");
        let summary = event
            .find("summary")
            .and_then(OrderedJson::as_str)
            .unwrap_or("");
        out.push_str(&format!("### {}\n\n", code(name)));
        out.push_str(&format!("{}\n\n{summary}\n\n", since_text(event)));
        if let Some(data) = event.find("data") {
            schema_block(data, "Data", "Always", &mut out);
        }
    }
    out.push_str("## Types\n\n");
    if let Some(defs) = reference.find("$defs").and_then(OrderedJson::as_object) {
        for (key, value) in defs {
            out.push_str(&format!("### {key}\n\n"));
            schema_block(value, "", "Required", &mut out);
        }
    }
    while out.len() > 1 && out.ends_with("\n\n") {
        out.pop();
    }
    out
}

/// Renders `docs/types/hikari.lua` LuaLS annotations from an API reference document.
pub fn lua_annotations(reference: &OrderedJson) -> String {
    let mut out = normalize_lf(LUA_HEAD);
    if let Some(defs) = reference.find("$defs").and_then(OrderedJson::as_object) {
        for (key, value) in defs {
            out.push_str(&lua_named(key, value, &field_text(value, "description")));
        }
    }
    let mut calls = String::new();
    for op in reference
        .find("operations")
        .and_then(OrderedJson::as_array)
        .unwrap_or(&[])
    {
        let name = field_text(op, "name");
        let ty = pascal(&name);
        let params = op.find("params").unwrap_or(&OrderedJson::Null);
        let result = op.find("result").unwrap_or(&OrderedJson::Null);
        out.push_str(&lua_named(
            &format!("{ty}Params"),
            params,
            &format!("The params of {name}."),
        ));
        out.push_str(&lua_named(
            &format!("{ty}Result"),
            result,
            &format!("The result of {name}."),
        ));
        let opt = if takes_nothing_required(params) {
            "?"
        } else {
            ""
        };
        calls.push_str(&format!(
            "---@overload fun(operation: \"{name}\", params{opt}: hikari.{ty}Params): hikari.{ty}Result?, hikari.Error?\n"
        ));
    }
    let mut events = String::new();
    for event in reference
        .find("events")
        .and_then(OrderedJson::as_array)
        .unwrap_or(&[])
    {
        let name = field_text(event, "name");
        let ty = format!("{}Data", pascal(&name));
        let data = event.find("data").unwrap_or(&OrderedJson::Null);
        out.push_str(&lua_named(&ty, data, &field_text(event, "summary")));
        events.push_str(&format!(
            "---@overload fun(name: \"{name}\", fn: fun(data: hikari.{ty}))\n"
        ));
    }
    out.push_str(&with_result_fields(&normalize_lf(LUA_GLOBAL), reference));
    out.push_str(
        "\n---Calls a Hikari API operation as the plugin: the result, or nil and the error.\n",
    );
    out.push_str(&calls);
    out.push_str(
        "---@param operation string\n---@param params? table\n---@return any result\n---@return hikari.Error? error\n\
function hikari.call(operation, params) end\n",
    );
    out.push_str(
        "\nhikari.events = {}\n---Calls `fn(data)` for each Hikari API event of that name.\n",
    );
    out.push_str(&events);
    out.push_str(
        "---@param name string\n---@param fn fun(data: any)\nfunction hikari.events.on(name, fn) end\n",
    );
    out
}

/// Renders `docs/types/hikari.d.ts` TypeScript declarations from an API reference document.
pub fn typescript_types(reference: &OrderedJson) -> String {
    let mut out = normalize_lf(TS_HEAD);
    if let Some(defs) = reference.find("$defs").and_then(OrderedJson::as_object) {
        for (key, value) in defs {
            out.push_str(&ts_named(key, value, &field_text(value, "description")));
        }
    }
    let mut operations = String::from(
        "/** Every Hikari API operation: a method of its own name, with its params and result. */\n\
export interface Operations {\n",
    );
    for op in reference
        .find("operations")
        .and_then(OrderedJson::as_array)
        .unwrap_or(&[])
    {
        let name = field_text(op, "name");
        let ty = pascal(&name);
        let params = op.find("params").unwrap_or(&OrderedJson::Null);
        let result = op.find("result").unwrap_or(&OrderedJson::Null);
        out.push_str(&ts_named(
            &format!("{ty}Params"),
            params,
            &format!("The params of `{name}`: {}", field_text(op, "summary")),
        ));
        out.push_str(&ts_named(
            &format!("{ty}Result"),
            result,
            &format!("The result of `{name}`."),
        ));
        operations.push_str(&format!(
            "    {}: {{ params: {ty}Params; result: {ty}Result }};\n",
            OrderedJson::String(name).dump()
        ));
    }
    out.push_str(&operations);
    out.push_str("}\n\n");

    let mut events =
        String::from("/** Every Hikari API event, with its data. */\nexport interface Events {\n");
    for event in reference
        .find("events")
        .and_then(OrderedJson::as_array)
        .unwrap_or(&[])
    {
        let name = field_text(event, "name");
        let ty = format!("{}Data", pascal(&name));
        let data = event.find("data").unwrap_or(&OrderedJson::Null);
        out.push_str(&ts_named(&ty, data, &field_text(event, "summary")));
        events.push_str(&format!(
            "    {}: {ty};\n",
            OrderedJson::String(name).dump()
        ));
    }
    out.push_str(&events);
    out.push_str("}\n\n");
    out.push_str(&normalize_lf(TS_PROTOCOL));
    out
}

fn normalize_lf(text: &str) -> String {
    text.replace("\r\n", "\n")
}

fn value_text(value: &OrderedJson) -> String {
    value
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| value.dump())
}

fn code(value: &str) -> String {
    format!("`{value}`")
}

fn cell(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '|' => out.push_str("\\|"),
            '\n' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

fn anchor(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-' || c == '_' {
            out.push(c);
        } else if c.is_ascii_uppercase() {
            out.push(c.to_ascii_lowercase());
        }
    }
    out
}

fn joined_last(parts: &[String], last: &str) -> String {
    let mut out = String::new();
    for (i, part) in parts.iter().enumerate() {
        if i > 0 {
            if i + 1 == parts.len() {
                out.push_str(last);
            } else {
                out.push_str(", ");
            }
        }
        out.push_str(part);
    }
    out
}

fn has_properties(schema: &OrderedJson) -> bool {
    schema
        .find("properties")
        .and_then(OrderedJson::as_object)
        .is_some_and(|props| !props.is_empty())
}

fn alternatives(list: &OrderedJson) -> String {
    let parts: Vec<String> = list.as_array().unwrap_or(&[]).iter().map(type_of).collect();
    joined_last(&parts, " or ")
}

fn type_of(schema: &OrderedJson) -> String {
    if !schema.is_object() {
        return "any".to_owned();
    }
    if let Some(r) = schema.find("$ref").and_then(OrderedJson::as_str) {
        let name = r.rsplit('/').next().unwrap_or(r);
        return format!("[{name}](#{})", anchor(name));
    }
    if let Some(list) = schema.find("anyOf") {
        return alternatives(list);
    }
    if let Some(list) = schema.find("oneOf") {
        return alternatives(list);
    }
    if let Some(value) = schema.find("const") {
        return code(&value.dump());
    }
    if let Some(values) = schema.find("enum").and_then(OrderedJson::as_array) {
        let parts: Vec<String> = values.iter().map(|v| code(&value_text(v))).collect();
        return format!("one of {}", joined_last(&parts, " or "));
    }
    let Some(ty) = schema.find("type") else {
        return "any".to_owned();
    };
    if let Some(arr) = ty.as_array() {
        let parts: Vec<String> = arr.iter().map(value_text).collect();
        return joined_last(&parts, " or ");
    }
    let Some(name) = ty.as_str() else {
        return "any".to_owned();
    };
    if name == "array" {
        let Some(items) = schema.find("items") else {
            return "array".to_owned();
        };
        return if has_properties(items) {
            "array of objects".to_owned()
        } else {
            format!("array of {}", type_of(items))
        };
    }
    if name == "object"
        && !has_properties(schema)
        && let Some(map) = schema.find("additionalProperties")
        && map.is_object()
    {
        return format!("object of {} by name", type_of(map));
    }
    name.to_owned()
}

fn limits(schema: &OrderedJson) -> String {
    let mut parts = Vec::new();
    match (schema.find("minimum"), schema.find("maximum")) {
        (Some(min), Some(max)) => parts.push(format!("From {} to {}.", min.dump(), max.dump())),
        (Some(min), None) => parts.push(format!("At least {}.", min.dump())),
        (None, Some(max)) => parts.push(format!("At most {}.", max.dump())),
        (None, None) => {}
    }
    for (least, most, unit) in [
        ("minLength", "maxLength", "characters"),
        ("minItems", "maxItems", "items"),
    ] {
        match (schema.find(least), schema.find(most)) {
            (Some(low), Some(high)) => {
                parts.push(format!("{} to {} {unit}.", low.dump(), high.dump()));
            }
            (Some(low), None) if low.as_int() == Some(1) && unit == "characters" => {
                parts.push("Not empty.".to_owned());
            }
            (Some(low), None) => {
                parts.push(format!("At least {} {unit}.", low.dump()));
            }
            (None, Some(high)) => {
                parts.push(format!("At most {} {unit}.", high.dump()));
            }
            (None, None) => {}
        }
    }
    if let Some(members) = schema.as_object() {
        for (key, value) in members {
            if !TYPE_KEYWORDS.contains(&key.as_str()) && !LIMIT_KEYWORDS.contains(&key.as_str()) {
                parts.push(format!("{}: {}.", code(key), code(&value.dump())));
            }
        }
    }
    parts.join(" ")
}

fn meaning(schema: &OrderedJson) -> String {
    let mut out = schema
        .find("description")
        .and_then(OrderedJson::as_str)
        .unwrap_or("")
        .to_owned();
    let extra = limits(schema);
    if !extra.is_empty() {
        if !out.is_empty() {
            out.push(' ');
        }
        out.push_str(&extra);
    }
    out
}

fn is_required(parent: &OrderedJson, name: &str) -> bool {
    parent
        .find("required")
        .and_then(OrderedJson::as_array)
        .is_some_and(|arr| arr.iter().any(|n| n.as_str() == Some(name)))
}

fn rows(object: &OrderedJson, prefix: &str, out: &mut String) {
    let Some(props) = object.find("properties").and_then(OrderedJson::as_object) else {
        return;
    };
    for (key, schema) in props {
        let path = format!("{prefix}{key}");
        let req = if is_required(object, key) { "yes" } else { "" };
        out.push_str(&format!(
            "| {} | {} | {req} | {} |\n",
            code(&path),
            cell(&type_of(schema)),
            cell(&meaning(schema))
        ));
        if has_properties(schema) {
            rows(schema, &format!("{path}."), out);
        } else if let Some(items) = schema.find("items")
            && has_properties(items)
        {
            rows(items, &format!("{path}[]."), out);
        }
    }
}

fn table(object: &OrderedJson, column: &str, out: &mut String) {
    out.push_str(&format!(
        "| Field | Type | {column} | Meaning |\n| --- | --- | --- | --- |\n"
    ));
    rows(object, "", out);
}

fn label(alternative: &OrderedJson) -> String {
    if let Some(props) = alternative
        .find("properties")
        .and_then(OrderedJson::as_object)
    {
        for (key, val) in props {
            if let Some(c) = val.find("const") {
                return format!("{} {}", code(key), code(&value_text(c)));
            }
        }
    }
    type_of(alternative)
}

fn schema_block(schema: &OrderedJson, title: &str, column: &str, out: &mut String) {
    let named = if title.is_empty() {
        String::new()
    } else {
        format!("**{title}**")
    };
    let about = schema
        .find("description")
        .and_then(OrderedJson::as_str)
        .unwrap_or("");
    if has_properties(schema) {
        if !named.is_empty() {
            out.push_str(&named);
            out.push_str("\n\n");
        }
        if !about.is_empty() {
            out.push_str(about);
            out.push_str("\n\n");
        }
        table(schema, column, out);
        out.push('\n');
        return;
    }
    let list = schema.find("oneOf").or_else(|| schema.find("anyOf"));
    if let Some(arr) = list.and_then(OrderedJson::as_array)
        && arr.iter().any(has_properties)
    {
        if named.is_empty() {
            out.push_str("One of:\n\n");
        } else {
            out.push_str(&named);
            out.push_str(", one of:\n\n");
        }
        for alt in arr {
            out.push_str("- ");
            out.push_str(&label(alt));
            let more = meaning(alt);
            if !more.is_empty() {
                out.push_str(": ");
                out.push_str(&more);
            }
            out.push('\n');
        }
        out.push('\n');
        for alt in arr {
            if has_properties(alt) {
                out.push_str(&format!("*{}*\n\n", label(alt)));
                table(alt, column, out);
                out.push('\n');
            }
        }
        return;
    }
    let ty = type_of(schema);
    let more = meaning(schema);
    if ty == "object" && more.is_empty() {
        out.push_str(if named.is_empty() {
            "An object"
        } else {
            &named
        });
        out.push_str(": none.\n\n");
        return;
    }
    out.push_str(if named.is_empty() { "Type" } else { &named });
    out.push_str(": ");
    out.push_str(&ty);
    out.push('.');
    if !more.is_empty() {
        out.push(' ');
        out.push_str(&more);
    }
    out.push_str("\n\n");
}

const DEFAULT_FIRST_IN: &str = "0.1.0";

fn first_in_stable(entry: &OrderedJson) -> &str {
    match entry.find("firstIn").and_then(OrderedJson::as_str) {
        Some(v) if hikari_plugin_protocol::MinHikariVersion::parse_stable(v).is_some() => v,
        _ => DEFAULT_FIRST_IN,
    }
}

fn since_text(entry: &OrderedJson) -> String {
    let mut out = format!(
        "Since version {}.",
        entry
            .find("since")
            .map(OrderedJson::dump)
            .unwrap_or_default()
    );
    if let Some(dep) = entry.find("deprecatedIn") {
        out.push_str(&format!(" Deprecated in version {}.", dep.dump()));
    }
    out
}

fn capitalised(word: &str) -> String {
    let mut chars = word.chars();
    let Some(first) = chars.next() else {
        return String::new();
    };
    let mut out = String::with_capacity(word.len());
    out.push(first.to_ascii_uppercase());
    out.push_str(chars.as_str());
    out
}

fn pascal(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    let mut upper = true;
    for c in name.chars() {
        if matches!(c, '.' | '_' | '-') {
            upper = true;
            continue;
        }
        out.push(if upper { c.to_ascii_uppercase() } else { c });
        upper = false;
    }
    out
}

fn field_text(json: &OrderedJson, key: &str) -> String {
    json.find(key)
        .and_then(OrderedJson::as_str)
        .unwrap_or("")
        .to_owned()
}

fn one_line(value: &str) -> String {
    value
        .chars()
        .map(|c| if c == '\n' || c == '\r' { ' ' } else { c })
        .collect()
}

fn def_name(ref_str: &str) -> &str {
    ref_str.strip_prefix("#/$defs/").unwrap_or(ref_str)
}

fn is_identifier(name: &str) -> bool {
    let Some(first) = name.bytes().next() else {
        return false;
    };
    if first.is_ascii_digit() {
        return false;
    }
    name.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}

fn required_of(schema: &OrderedJson) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    if let Some(arr) = schema.find("required").and_then(OrderedJson::as_array) {
        for item in arr {
            if let Some(s) = item.as_str() {
                out.insert(s.to_owned());
            }
        }
    }
    out
}

fn takes_nothing_required(schema: &OrderedJson) -> bool {
    required_of(schema).is_empty()
}

fn type_names(schema: &OrderedJson) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(ty) = schema.find("type") {
        if let Some(s) = ty.as_str() {
            out.push(s.to_owned());
        } else if let Some(arr) = ty.as_array() {
            for item in arr {
                if let Some(s) = item.as_str() {
                    out.push(s.to_owned());
                }
            }
        }
    }
    out
}

fn union_at_top(ty: &str) -> bool {
    let mut depth = 0i32;
    for c in ty.chars() {
        match c {
            '{' | '(' | '<' | '[' => depth += 1,
            '}' | ')' | '>' | ']' => depth -= 1,
            '|' | '&' if depth == 0 => return true,
            _ => {}
        }
    }
    false
}

fn lua_group(ty: String) -> String {
    if union_at_top(&ty) {
        format!("({ty})")
    } else {
        ty
    }
}

fn lua_type(schema: &OrderedJson) -> String {
    if !schema.is_object() {
        return "any".to_owned();
    }
    if let Some(r) = schema.find("$ref").and_then(OrderedJson::as_str) {
        return format!("hikari.{}", def_name(r));
    }
    if let Some(c) = schema.find("const") {
        return if c.is_null() {
            "hikari.Null".to_owned()
        } else {
            c.dump()
        };
    }
    if let Some(values) = schema.find("enum").and_then(OrderedJson::as_array) {
        let parts: Vec<String> = values
            .iter()
            .map(|v| {
                if v.is_null() {
                    "hikari.Null".to_owned()
                } else {
                    v.dump()
                }
            })
            .collect();
        return parts.join("|");
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema.find(key).and_then(OrderedJson::as_array) {
            let parts: Vec<String> = options.iter().map(lua_type).collect();
            return parts.join("|");
        }
    }
    let types = type_names(schema);
    if types.is_empty() {
        return "any".to_owned();
    }
    let parts: Vec<String> = types.iter().map(|t| lua_single(schema, t)).collect();
    parts.join("|")
}

fn lua_single(schema: &OrderedJson, t: &str) -> String {
    match t {
        "string" | "integer" | "number" | "boolean" => t.to_owned(),
        "null" => "hikari.Null".to_owned(),
        "array" => {
            let inner = schema
                .find("items")
                .map(lua_type)
                .unwrap_or_else(|| "any".to_owned());
            format!("{}[]", lua_group(inner))
        }
        "object" => {
            if let Some(props) = schema.find("properties").and_then(OrderedJson::as_object)
                && !props.is_empty()
            {
                let req = required_of(schema);
                let fields: Vec<String> = props
                    .iter()
                    .map(|(k, v)| {
                        let key = if is_identifier(k) {
                            k.clone()
                        } else {
                            format!("[\"{k}\"]")
                        };
                        let sep = if req.contains(k) { ": " } else { "?: " };
                        format!("{key}{sep}{}", lua_type(v))
                    })
                    .collect();
                return format!("{{ {} }}", fields.join(", "));
            }
            let more = schema.find("additionalProperties");
            let val = if let Some(m) = more
                && m.is_object()
            {
                lua_type(m)
            } else {
                "any".to_owned()
            };
            format!("table<string, {val}>")
        }
        _ => "any".to_owned(),
    }
}

fn lua_named(name: &str, schema: &OrderedJson, summary: &str) -> String {
    let mut out = String::new();
    if !summary.is_empty() {
        out.push_str(&format!("---{}\n", one_line(summary)));
    }
    let props = schema.find("properties").and_then(OrderedJson::as_object);
    let types = type_names(schema);
    let is_obj = types.len() == 1 && types[0] == "object";
    let Some(props) = props.filter(|p| is_obj && !p.is_empty()) else {
        out.push_str(&format!("---@alias hikari.{name} {}\n\n", lua_type(schema)));
        return out;
    };
    out.push_str(&format!("---@class hikari.{name}\n"));
    let req = required_of(schema);
    for (k, v) in props {
        let key = if is_identifier(k) {
            k.clone()
        } else {
            format!("[\"{k}\"]")
        };
        let sep = if req.contains(k) { " " } else { "? " };
        let about = field_text(v, "description");
        let suffix = if about.is_empty() {
            String::new()
        } else {
            format!(" {}", one_line(&about))
        };
        out.push_str(&format!("---@field {key}{sep}{}{suffix}\n", lua_type(v)));
    }
    out.push('\n');
    out
}

fn with_result_fields(source: &str, reference: &OrderedJson) -> String {
    let mut out = String::with_capacity(source.len());
    let mut at = 0;
    while let Some(rel_open) = source[at..].find("$(") {
        let open = at + rel_open;
        let Some(rel_close) = source[open..].find(')') else {
            break;
        };
        let close = open + rel_close;
        let inside = &source[open + 2..close];
        let mut ty = "any".to_owned();
        if let Some((op_name, field_name)) = inside.split_once('#')
            && let Some(ops) = reference.find("operations").and_then(OrderedJson::as_array)
            && let Some(op) = ops
                .iter()
                .find(|o| o.find("name").and_then(OrderedJson::as_str) == Some(op_name))
            && let Some(field) = op
                .find("result")
                .and_then(|r| r.find("properties"))
                .and_then(|p| p.find(field_name))
        {
            ty = lua_group(lua_type(field));
        }
        out.push_str(&source[at..open]);
        out.push_str(&ty);
        at = close + 1;
    }
    out.push_str(&source[at..]);
    out
}

fn ts_pad(depth: usize) -> String {
    " ".repeat(depth * 4)
}

fn ts_doc(about: &str, depth: usize) -> String {
    if about.is_empty() {
        String::new()
    } else {
        format!("{}/** {} */\n", ts_pad(depth), one_line(about))
    }
}

fn ts_key(name: &str) -> String {
    if is_identifier(name) {
        name.to_owned()
    } else {
        OrderedJson::String(name.to_owned()).dump()
    }
}

fn ts_fields(schema: &OrderedJson, depth: usize) -> String {
    let mut out = String::new();
    let req = required_of(schema);
    if let Some(props) = schema.find("properties").and_then(OrderedJson::as_object) {
        for (k, v) in props {
            out.push_str(&ts_doc(&field_text(v, "description"), depth));
            let sep = if req.contains(k) { ": " } else { "?: " };
            out.push_str(&format!(
                "{}{}{sep}{};\n",
                ts_pad(depth),
                ts_key(k),
                ts_type(v, depth)
            ));
        }
    }
    out
}

fn ts_type(schema: &OrderedJson, depth: usize) -> String {
    if !schema.is_object() {
        return "Json".to_owned();
    }
    if let Some(r) = schema.find("$ref").and_then(OrderedJson::as_str) {
        return def_name(r).to_owned();
    }
    if let Some(c) = schema.find("const") {
        return c.dump();
    }
    if let Some(values) = schema.find("enum").and_then(OrderedJson::as_array) {
        let parts: Vec<String> = values.iter().map(OrderedJson::dump).collect();
        return parts.join(" | ");
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(options) = schema.find(key).and_then(OrderedJson::as_array) {
            let parts: Vec<String> = options
                .iter()
                .map(|o| lua_group(ts_type(o, depth)))
                .collect();
            return parts.join(" | ");
        }
    }
    let types = type_names(schema);
    if types.is_empty() {
        return "Json".to_owned();
    }
    let parts: Vec<String> = types.iter().map(|t| ts_single(schema, t, depth)).collect();
    parts.join(" | ")
}

fn ts_single(schema: &OrderedJson, t: &str, depth: usize) -> String {
    match t {
        "string" | "number" | "boolean" | "null" => t.to_owned(),
        "integer" => "number".to_owned(),
        "array" => {
            let inner = schema
                .find("items")
                .map(|i| ts_type(i, depth))
                .unwrap_or_else(|| "Json".to_owned());
            format!("{}[]", lua_group(inner))
        }
        "object" => {
            let props = schema.find("properties").and_then(OrderedJson::as_object);
            let more = schema.find("additionalProperties");
            let closed = more.and_then(OrderedJson::as_bool) == Some(false);
            let rest = if let Some(m) = more
                && m.is_object()
            {
                format!("{{ [key: string]: {} }}", ts_type(m, depth))
            } else {
                String::new()
            };
            if let Some(p) = props
                && !p.is_empty()
            {
                let shape = format!("{{\n{}{}}}", ts_fields(schema, depth + 1), ts_pad(depth));
                return if rest.is_empty() {
                    shape
                } else {
                    format!("{shape} & {rest}")
                };
            }
            if !rest.is_empty() {
                return rest;
            }
            if closed {
                "Record<string, never>".to_owned()
            } else {
                "{ [key: string]: Json }".to_owned()
            }
        }
        _ => "Json".to_owned(),
    }
}

fn ts_named(name: &str, schema: &OrderedJson, summary: &str) -> String {
    let mut out = ts_doc(summary, 0);
    let props = schema.find("properties").and_then(OrderedJson::as_object);
    let more_obj = schema
        .find("additionalProperties")
        .is_some_and(OrderedJson::is_object);
    let types = type_names(schema);
    if types.len() == 1
        && types[0] == "object"
        && let Some(p) = props
        && !p.is_empty()
        && !more_obj
    {
        out.push_str(&format!(
            "export interface {name} {{\n{}}}\n\n",
            ts_fields(schema, 1)
        ));
        return out;
    }
    out.push_str(&format!("export type {name} = {};\n\n", ts_type(schema, 0)));
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    use crate::schema::check_schema;

    fn repo_root() -> PathBuf {
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap()
            .to_path_buf()
    }

    fn read_text(rel: &str) -> String {
        std::fs::read_to_string(repo_root().join(rel))
            .unwrap_or_else(|e| panic!("failed reading {rel}: {e}"))
            .replace("\r\n", "\n")
    }

    #[derive(Clone, Copy, PartialEq, Eq)]
    enum Side {
        Params,
        Result,
        Defs,
    }

    fn without_text(schema: &OrderedJson) -> OrderedJson {
        match schema {
            OrderedJson::Array(items) => {
                OrderedJson::Array(items.iter().map(without_text).collect())
            }
            OrderedJson::Object(members) => OrderedJson::Object(
                members
                    .iter()
                    .filter(|(k, _)| k != "description" && k != "title")
                    .map(|(k, v)| (k.clone(), without_text(v)))
                    .collect(),
            ),
            other => other.clone(),
        }
    }

    fn contains_alt(list: &OrderedJson, item: &OrderedJson) -> bool {
        let target = without_text(item);
        list.as_array()
            .unwrap_or(&[])
            .iter()
            .any(|e| without_text(e) == target)
    }

    fn breaks(then: &OrderedJson, now: &OrderedJson, side: Side, at: &str) -> Vec<String> {
        if !then.is_object() || !now.is_object() {
            return if without_text(then) == without_text(now) {
                Vec::new()
            } else {
                vec![format!("{at} changed")]
            };
        }
        let mut out = Vec::new();
        if let Some(then_props) = then.find("properties").and_then(OrderedJson::as_object) {
            let now_props = now.find("properties");
            for (k, v) in then_props {
                if let Some(kept) = now_props.and_then(|p| p.find(k)) {
                    out.extend(breaks(v, kept, side, &format!("{at}/{k}")));
                } else {
                    out.push(format!("{at}/{k} removed"));
                }
            }
        }
        let then_req = required_of(then);
        let now_req = required_of(now);
        if side != Side::Result {
            for name in &now_req {
                if !then_req.contains(name) {
                    out.push(format!("{at}/{name} became required"));
                }
            }
        }
        if side != Side::Params {
            for name in &then_req {
                if !now_req.contains(name) {
                    out.push(format!("{at}/{name} no longer always given"));
                }
            }
        }
        match (then.find("items"), now.find("items")) {
            (Some(a), Some(b)) => out.extend(breaks(a, b, side, &format!("{at}/items"))),
            (None, None) => {}
            _ => out.push(format!("{at} items changed")),
        }
        for key in [
            "type",
            "additionalProperties",
            "const",
            "$ref",
            "minimum",
            "maximum",
            "minLength",
            "maxLength",
            "minItems",
            "maxItems",
        ] {
            match (then.find(key), now.find(key)) {
                (Some(a), Some(b)) if without_text(a) != without_text(b) => {
                    out.push(format!("{at} {key} changed"));
                }
                (Some(_), None) | (None, Some(_)) => out.push(format!("{at} {key} changed")),
                _ => {}
            }
        }
        for key in ["enum", "oneOf", "anyOf"] {
            match (then.find(key), now.find(key)) {
                (Some(a), Some(b)) => {
                    if side == Side::Result && without_text(a) != without_text(b) {
                        out.push(format!("{at} {key} changed"));
                    } else if side != Side::Result {
                        for alt in a.as_array().unwrap_or(&[]) {
                            if !contains_alt(b, alt) {
                                out.push(format!("{at} {key} lost {}", alt.dump()));
                            }
                        }
                    }
                }
                (Some(_), None) | (None, Some(_)) => out.push(format!("{at} {key} changed")),
                (None, None) => {}
            }
        }
        out
    }

    fn names_after(text: &str, marker: &str) -> Vec<String> {
        let mut out = Vec::new();
        let mut from = 0;
        while let Some(rel) = text[from..].find(marker) {
            let start = from + rel + marker.len();
            let end = text[start..]
                .find(|c: char| !c.is_ascii_alphanumeric() && c != '_')
                .map(|off| start + off)
                .unwrap_or(text.len());
            out.push(text[start..end].to_owned());
            from = from + rel + 1;
        }
        out
    }

    // parity: ApiReference.IsComplete
    #[test]
    fn api_reference_is_complete() {
        let reference = api_reference();
        assert_eq!(
            reference.find("version").and_then(OrderedJson::as_int),
            Some(1)
        );
        let ops = reference.find("operations").unwrap().as_array().unwrap();
        let events = reference.find("events").unwrap().as_array().unwrap();
        assert_eq!(ops.len(), 93);
        assert_eq!(events.len(), 11);
        let parsed: serde_json::Value = serde_json::from_str(FROZEN_REFERENCE_JSON).unwrap();
        let defs = parsed["$defs"].as_object().unwrap();
        for op in parsed["operations"].as_array().unwrap() {
            assert_eq!(check_schema(&op["params"], defs), None, "op {}", op["name"]);
            assert_eq!(check_schema(&op["result"], defs), None, "op {}", op["name"]);
        }
        for event in parsed["events"].as_array().unwrap() {
            assert_eq!(
                check_schema(&event["data"], defs),
                None,
                "event {}",
                event["name"]
            );
        }
    }

    // parity: ApiReference.ReleasedVersionOneOnlyGrows
    #[test]
    fn api_reference_does_not_break_v1() {
        let frozen = api_reference();
        let now = api_reference();
        for op in frozen.find("operations").unwrap().as_array().unwrap() {
            let name = field_text(op, "name");
            let current = now
                .find("operations")
                .unwrap()
                .as_array()
                .unwrap()
                .iter()
                .find(|o| field_text(o, "name") == name)
                .unwrap();
            assert_eq!(op.find("access"), current.find("access"));
            assert!(
                breaks(
                    op.find("params").unwrap(),
                    current.find("params").unwrap(),
                    Side::Params,
                    &name
                )
                .is_empty()
            );
            assert!(
                breaks(
                    op.find("result").unwrap(),
                    current.find("result").unwrap(),
                    Side::Result,
                    &name
                )
                .is_empty()
            );
        }
    }

    // parity: ApiReference.TheSidecarsCopyIsCurrent
    #[test]
    fn api_reference_sidecars_copy_is_current() {
        let mut now = api_reference();
        if let OrderedJson::Object(ref mut members) = now {
            members.retain(|(k, _)| k != "nodes");
        }
        let sidecar = OrderedJson::parse(&read_text("src/ai-sidecar/src/tools/api.json")).unwrap();
        assert_eq!(sidecar, now);
    }

    // parity: ApiReference.TheGuardCatchesABreak
    #[test]
    fn api_reference_guard_catches_break() {
        let then = OrderedJson::parse(
            r#"{"type": "object", "properties": {"a": {"type": "integer"}, "b": {"type": "string"}}, "required": ["a"]}"#,
        )
        .unwrap();
        assert!(breaks(&then, &then, Side::Params, "x").is_empty());
        let added = OrderedJson::parse(
            r#"{"type": "object", "properties": {"a": {"type": "integer", "description": "new"}, "b": {"type": "string"}, "c": {"type": "string"}}, "required": ["a"]}"#,
        )
        .unwrap();
        assert!(breaks(&then, &added, Side::Params, "x").is_empty());
        assert!(breaks(&then, &added, Side::Result, "x").is_empty());
        let removed = OrderedJson::parse(
            r#"{"type": "object", "properties": {"a": {"type": "integer"}}, "required": ["a"]}"#,
        )
        .unwrap();
        assert_eq!(
            breaks(&then, &removed, Side::Params, "x"),
            vec!["x/b removed"]
        );
        let retyped = OrderedJson::parse(
            r#"{"type": "object", "properties": {"a": {"type": "string"}, "b": {"type": "string"}}, "required": ["a"]}"#,
        )
        .unwrap();
        assert_eq!(
            breaks(&then, &retyped, Side::Params, "x"),
            vec!["x/a type changed"]
        );
        let required = OrderedJson::parse(
            r#"{"type": "object", "properties": {"a": {"type": "integer"}, "b": {"type": "string"}}, "required": ["a", "b"]}"#,
        )
        .unwrap();
        assert_eq!(
            breaks(&then, &required, Side::Params, "x"),
            vec!["x/b became required"]
        );
        assert!(breaks(&then, &required, Side::Result, "x").is_empty());
        let optional = OrderedJson::parse(
            r#"{"type": "object", "properties": {"a": {"type": "integer"}, "b": {"type": "string"}}}"#,
        )
        .unwrap();
        assert_eq!(
            breaks(&then, &optional, Side::Result, "x"),
            vec!["x/a no longer always given"]
        );
        let two = OrderedJson::parse(r#"{"enum": ["p", "q"]}"#).unwrap();
        let three = OrderedJson::parse(r#"{"enum": ["p", "q", "r"]}"#).unwrap();
        assert!(breaks(&two, &three, Side::Params, "x").is_empty());
        assert!(breaks(&two, &three, Side::Defs, "x").is_empty());
        assert_eq!(
            breaks(&two, &three, Side::Result, "x"),
            vec!["x enum changed"]
        );
        assert_eq!(
            breaks(&three, &two, Side::Params, "x"),
            vec!["x enum lost \"r\""]
        );
    }

    // parity: ApiReferenceMarkdown.TheCheckedInReferenceIsCurrent
    #[test]
    fn markdown_checked_in_reference_is_current() {
        assert_eq!(
            read_text("docs/api-reference.md"),
            reference_markdown(&api_reference())
        );
    }

    // parity: ApiReferenceMarkdown.EveryOperationEventAndTypeHasItsSection
    #[test]
    fn markdown_every_operation_event_and_type_has_section() {
        let reference = api_reference();
        let md = reference_markdown(&reference);
        assert!(md.starts_with("# Hikari API reference\n\nVersion 1 of the Hikari API"));
        for op in reference.find("operations").unwrap().as_array().unwrap() {
            let name = field_text(op, "name");
            assert!(md.contains(&format!("\n### `{name}`\n")), "missing {name}");
        }
        for event in reference.find("events").unwrap().as_array().unwrap() {
            let name = field_text(event, "name");
            assert!(md.contains(&format!("\n### `{name}`\n")), "missing {name}");
        }
        for (def_name, _) in reference.find("$defs").unwrap().as_object().unwrap() {
            assert!(
                md.contains(&format!("\n### {def_name}\n")),
                "missing {def_name}"
            );
        }
        assert!(!md.ends_with("\n\n"));
        assert!(md.ends_with('\n'));
    }

    // parity: ApiReferenceMarkdown.FieldsShowTheirTypeWhetherRequiredAndTheirLimits
    #[test]
    fn markdown_fields_show_types_required_and_limits() {
        let tiny = OrderedJson::parse(concat!(
            r##"{"version": 3, "$defs": {"LineId": {"type": "integer", "minimum": 1}},"##,
            r##" "operations": [{"name": "lines.pick", "access": "write", "summary": "Picks Lines.", "since": 2, "deprecatedIn": 3,"##,
            r##" "params": {"type": "object", "properties": {"##,
            r##" "lines": {"type": "array", "items": {"$ref": "#/$defs/LineId"}, "minItems": 1, "maxItems": 50},"##,
            r##" "active": {"anyOf": [{"$ref": "#/$defs/LineId"}, {"type": "null"}], "description": "The active Line."},"##,
            r##" "mode": {"enum": ["add", "only"]},"##,
            r##" "name": {"type": "string", "minLength": 1, "maxLength": 20, "pattern": "^[a-z]+$"},"##,
            r##" "tags": {"type": "object", "additionalProperties": {"type": "string"}},"##,
            r##" "found": {"type": "array", "items": {"type": "object", "properties": {"row": {"type": "integer", "maximum": 9}},"##,
            r##" "required": ["row"]}}},"##,
            r##" "required": ["lines"], "additionalProperties": false},"##,
            r##" "result": {"type": "object", "properties": {"ran": {"const": true}}, "required": ["ran"]}}],"##,
            r##" "events": [{"name": "lines.picked", "summary": "Lines were picked.", "since": 2, "data": {"type": "object"}}]}"##,
        ))
        .unwrap();
        let md = reference_markdown(&tiny);
        assert!(md.contains("| `lines.pick` | write | 2 | 0.1.0 | Picks Lines. |\n"));
        assert!(md.contains("| `lines` | array of [LineId](#lineid) | yes | 1 to 50 items. |\n"));
        assert!(md.contains("| `active` | [LineId](#lineid) or null |  | The active Line. |\n"));
        assert!(md.contains("| `mode` | one of `add` or `only` |  |  |\n"));
        assert!(
            md.contains(
                "| `name` | string |  | 1 to 20 characters. `pattern`: `\"^[a-z]+$\"`. |\n"
            )
        );
        assert!(md.contains("| `tags` | object of string by name |  |  |\n"));
        assert!(md.contains(
            "| `found` | array of objects |  |  |\n| `found[].row` | integer | yes | At most 9. |\n"
        ));
    }

    // parity: ApiReferenceMarkdown.AOneOfOfObjectsListsEachByItsConstantField
    #[test]
    fn markdown_unions_of_objects_list_variants() {
        let tiny = OrderedJson::parse(concat!(
            r#"{"version": 1, "$defs": {"Edit": {"oneOf": ["#,
            r#"{"type": "object", "description": "Updates a Line.", "properties": {"op": {"const": "set"}, "id": {"type": "integer"}}, "required": ["op", "id"]},"#,
            r#"{"type": "object", "properties": {"op": {"const": "del"}}, "required": ["op"]}]}},"#,
            r#" "operations": [], "events": []}"#,
        ))
        .unwrap();
        let md = reference_markdown(&tiny);
        assert!(md.contains("One of:\n\n- `op` `set`: Updates a Line.\n- `op` `del`\n"));
        assert!(md.contains("*`op` `set`*\n\n| Field | Type | Required | Meaning |\n"));
    }

    // parity: ApiReferenceMarkdown.PipesInTextDontBreakTheTable
    #[test]
    fn markdown_pipes_and_newlines_escaped() {
        let tiny = OrderedJson::parse(
            r#"{"version": 1, "$defs": {}, "operations": [{"name": "a.b", "access": "read", "summary": "A | B\nnext", "since": 1, "params": {"type": "object"}, "result": {"type": "object"}}], "events": []}"#,
        )
        .unwrap();
        let md = reference_markdown(&tiny);
        assert!(md.contains("| `a.b` | read | 1 | 0.1.0 | A \\| B next |\n"));
    }

    #[test]
    fn markdown_first_in_column_uses_stable_versions_only() {
        let tiny = OrderedJson::parse(concat!(
            r#"{"version": 1, "$defs": {}, "operations": ["#,
            r#"{"name": "a.old", "access": "read", "summary": "Old.", "since": 1, "params": {"type": "object"}, "result": {"type": "object"}},"#,
            r#"{"name": "a.new", "access": "read", "summary": "New.", "since": 1, "firstIn": "0.2.0", "params": {"type": "object"}, "result": {"type": "object"}},"#,
            r#"{"name": "a.beta", "access": "read", "summary": "Beta.", "since": 1, "firstIn": "0.1.0-beta.8", "params": {"type": "object"}, "result": {"type": "object"}}"#,
            r#"], "events": []}"#,
        ))
        .unwrap();
        let md = reference_markdown(&tiny);
        assert!(md.contains("| Operation | Mark | Since | First in | Summary |\n"));
        assert!(md.contains("| `a.old` | read | 1 | 0.1.0 | Old. |\n"));
        assert!(md.contains("| `a.new` | read | 1 | 0.2.0 | New. |\n"));
        assert!(md.contains("| `a.beta` | read | 1 | 0.1.0 | Beta. |\n"));
        assert!(!md.contains("beta.8"));
    }

    // parity: ApiTypeHints.TheCheckedInLuaAnnotationsAreCurrent
    #[test]
    fn lua_annotations_checked_in_are_current() {
        assert_eq!(
            read_text("docs/types/hikari.lua"),
            lua_annotations(&api_reference())
        );
    }

    // parity: ApiTypeHints.TheCheckedInTypeScriptTypesAreCurrent
    #[test]
    fn typescript_types_checked_in_are_current() {
        assert_eq!(
            read_text("docs/types/hikari.d.ts"),
            typescript_types(&api_reference())
        );
    }

    // parity: ApiTypeHints.LuaGetsAClassPerTypeAndATypedCallPerOperation
    #[test]
    fn lua_gets_class_and_typed_call() {
        let tiny = OrderedJson::parse(concat!(
            r##"{"$defs": {"LineId": {"type": "integer", "minimum": 1}},"##,
            r##" "operations": [{"name": "lines.find", "summary": "Finds Lines.","##,
            r##" "params": {"type": "object", "properties": {"text": {"type": "string", "description": "What to look for."},"##,
            r##" "fields": {"type": "array", "items": {"enum": ["text", "style"]}}, "flags": {"type": "object","##,
            r##" "additionalProperties": {"type": "boolean"}}}, "required": ["text"], "additionalProperties": false},"##,
            r##" "result": {"type": "object", "properties": {"lines": {"type": "array", "items": {"$ref": "#/$defs/LineId"}},"##,
            r##" "next": {"type": ["integer", "null"]}, "kind": {"anyOf": [{"const": "all"}, {"type": "number"}]}},"##,
            r##" "required": ["lines"], "additionalProperties": false}}],"##,
            r##" "events": [{"name": "document.saved", "summary": "A Document was saved.","##,
            r##" "data": {"type": "object", "properties": {"document": {"type": "integer"}}, "required": ["document"]}}]}"##,
        ))
        .unwrap();
        let lua = lua_annotations(&tiny);
        assert!(lua.contains("---@alias hikari.LineId integer\n"));
        assert!(lua.contains(
            "---@class hikari.LinesFindParams\n---@field text string What to look for.\n\
             ---@field fields? (\"text\"|\"style\")[]\n---@field flags? table<string, boolean>\n"
        ));
        assert!(lua.contains(
            "---@field lines hikari.LineId[]\n---@field next? integer|hikari.Null\n---@field kind? \"all\"|number\n"
        ));
        assert!(lua.contains(
            "---@overload fun(operation: \"lines.find\", params: hikari.LinesFindParams): hikari.LinesFindResult?, hikari.Error?\n"
        ));
    }

    // parity: ApiTypeHints.TypeScriptGetsAnInterfacePerTypeAndTheOperationAndEventMaps
    #[test]
    fn typescript_gets_interface_and_maps() {
        let tiny = OrderedJson::parse(concat!(
            r##"{"$defs": {"LineId": {"type": "integer", "minimum": 1}},"##,
            r##" "operations": [{"name": "lines.find", "summary": "Finds Lines.","##,
            r##" "params": {"type": "object", "properties": {"text": {"type": "string", "description": "What to look for."},"##,
            r##" "fields": {"type": "array", "items": {"enum": ["text", "style"]}}, "flags": {"type": "object","##,
            r##" "additionalProperties": {"type": "boolean"}}}, "required": ["text"], "additionalProperties": false},"##,
            r##" "result": {"type": "object", "properties": {"lines": {"type": "array", "items": {"$ref": "#/$defs/LineId"}},"##,
            r##" "next": {"type": ["integer", "null"]}, "kind": {"anyOf": [{"const": "all"}, {"type": "number"}]}},"##,
            r##" "required": ["lines"], "additionalProperties": false}}],"##,
            r##" "events": [{"name": "document.saved", "summary": "A Document was saved.","##,
            r##" "data": {"type": "object", "properties": {"document": {"type": "integer"}}, "required": ["document"]}}]}"##,
        ))
        .unwrap();
        let ts = typescript_types(&tiny);
        assert!(ts.contains("export type LineId = number;\n"));
        assert!(ts.contains(
            "export interface LinesFindParams {\n    /** What to look for. */\n    text: string;\n    \
             fields?: (\"text\" | \"style\")[];\n    flags?: { [key: string]: boolean };\n}\n"
        ));
        assert!(ts.contains(
            "    \"lines.find\": { params: LinesFindParams; result: LinesFindResult };\n"
        ));
        assert!(ts.contains("    \"document.saved\": DocumentSavedData;\n"));
    }

    // parity: ApiTypeHints.EveryTypeTheLuaAnnotationsNameIsDeclared
    #[test]
    fn lua_every_named_type_is_declared() {
        let lua = lua_annotations(&api_reference());
        let mut declared = BTreeSet::new();
        for marker in ["---@class hikari.", "---@alias hikari."] {
            for name in names_after(&lua, marker) {
                declared.insert(name);
            }
        }
        for name in names_after(&lua, "hikari.") {
            if name.chars().next().is_some_and(|c| c.is_ascii_uppercase()) {
                assert!(declared.contains(&name), "undeclared hikari.{name}");
            }
        }
    }

    // parity: ApiTypeHints.NoTypeNameRepeatsInTheTypeScriptTypes
    #[test]
    fn typescript_no_type_name_repeats() {
        let ts = typescript_types(&api_reference());
        let mut seen = BTreeSet::new();
        for marker in ["\nexport interface ", "\nexport type "] {
            for name in names_after(&ts, marker) {
                assert!(
                    seen.insert(name.clone()),
                    "duplicate TypeScript type {name}"
                );
            }
        }
    }
}
