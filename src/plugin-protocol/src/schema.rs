use regex::Regex;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

const MAX_DEPTH: usize = 64;
const REF_PREFIX: &str = "#/$defs/";
const TYPES: [&str; 7] = [
    "null", "boolean", "integer", "number", "string", "array", "object",
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaFailure {
    pub path: String,
    pub detail: String,
}

enum PathSegment<'a> {
    Root,
    Key(&'a PathSegment<'a>, &'a str),
    Index(&'a PathSegment<'a>, usize),
}

impl<'a> PathSegment<'a> {
    fn render(&self) -> String {
        let mut parts = Vec::new();
        let mut cur = self;
        loop {
            match cur {
                PathSegment::Root => break,
                PathSegment::Key(parent, k) => {
                    parts.push(escape_pointer(k));
                    cur = parent;
                }
                PathSegment::Index(parent, i) => {
                    parts.push(i.to_string());
                    cur = parent;
                }
            }
        }
        parts.reverse();
        let mut out = String::new();
        for p in parts {
            out.push('/');
            out.push_str(&p);
        }
        out
    }
}

fn escape_pointer(key: &str) -> String {
    if !key.contains('~') && !key.contains('/') {
        return key.to_owned();
    }
    let mut out = String::with_capacity(key.len() + 4);
    for ch in key.chars() {
        match ch {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            _ => out.push(ch),
        }
    }
    out
}

fn ecma_to_rust_regex(pattern: &str) -> String {
    let bytes = pattern.as_bytes();
    let mut out = String::with_capacity(pattern.len() + 8);
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'u'
                && i + 6 <= bytes.len()
                && bytes[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
            {
                out.push_str("\\u{");
                out.push_str(&pattern[i + 2..i + 6]);
                out.push('}');
                i += 6;
                continue;
            }
            let ch = pattern[i + 1..].chars().next().unwrap();
            out.push('\\');
            out.push(ch);
            i += 1 + ch.len_utf8();
            continue;
        }
        let ch = pattern[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

fn compile_cached(pattern: &str) -> Result<Regex, regex::Error> {
    static CACHE: OnceLock<Mutex<HashMap<String, Regex>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock()
        && let Some(re) = guard.get(pattern)
    {
        return Ok(re.clone());
    }
    let translated = ecma_to_rust_regex(pattern);
    let re = Regex::new(&translated)?;
    if let Ok(mut guard) = cache.lock() {
        guard.insert(pattern.to_owned(), re.clone());
    }
    Ok(re)
}

fn matches_pattern(pattern: &str, value: &str) -> bool {
    compile_cached(pattern).is_ok_and(|re| re.is_match(value))
}

fn resolve<'a>(ref_val: &Value, defs: &'a Value) -> Option<&'a Value> {
    let s = ref_val.as_str()?;
    let name = s.strip_prefix(REF_PREFIX)?;
    defs.as_object()?.get(name)
}

fn is_json_int(value: &Value) -> bool {
    match value {
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn has_type(ty: &str, value: &Value) -> bool {
    match ty {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => is_json_int(value),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    }
}

fn json_number(value: &Value) -> Option<f64> {
    value.as_f64()
}

fn validate_node(
    schema: &Value,
    value: &Value,
    defs: &Value,
    path: &PathSegment<'_>,
    depth: usize,
) -> Option<SchemaFailure> {
    if depth > MAX_DEPTH {
        return Some(SchemaFailure {
            path: path.render(),
            detail: "schema nests too deeply".into(),
        });
    }
    if let Some(allowed) = schema.as_bool() {
        return (!allowed).then(|| SchemaFailure {
            path: path.render(),
            detail: "no value is allowed here".into(),
        });
    }
    let obj = schema.as_object()?;
    if let Some(ref_val) = obj.get("$ref") {
        let Some(target) = resolve(ref_val, defs) else {
            return Some(SchemaFailure {
                path: path.render(),
                detail: "unresolved $ref".into(),
            });
        };
        if let Some(fail) = validate_node(target, value, defs, path, depth + 1) {
            return Some(fail);
        }
    }
    if let Some(ty) = obj.get("type") {
        let ok = if let Some(s) = ty.as_str() {
            has_type(s, value)
        } else if let Some(arr) = ty.as_array() {
            arr.iter()
                .filter_map(Value::as_str)
                .any(|s| has_type(s, value))
        } else {
            false
        };
        if !ok {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("expected {ty}"),
            });
        }
    }
    if let Some(c) = obj.get("const")
        && c != value
    {
        return Some(SchemaFailure {
            path: path.render(),
            detail: format!("expected {c}"),
        });
    }
    if let Some(e) = obj.get("enum").and_then(Value::as_array)
        && !e.iter().any(|opt| opt == value)
    {
        return Some(SchemaFailure {
            path: path.render(),
            detail: format!("expected one of {}", obj["enum"]),
        });
    }
    if let Some(num) = json_number(value) {
        if let Some(min) = obj.get("minimum")
            && min.as_f64().is_some_and(|m| num < m)
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("below the minimum {min}"),
            });
        }
        if let Some(max) = obj.get("maximum")
            && max.as_f64().is_some_and(|m| num > m)
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("above the maximum {max}"),
            });
        }
    }
    if let Some(s) = value.as_str() {
        let len = s.chars().count();
        if let Some(min) = obj.get("minLength")
            && min.as_u64().is_some_and(|m| len < m as usize)
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("shorter than {min} characters"),
            });
        }
        if let Some(max) = obj.get("maxLength")
            && max.as_u64().is_some_and(|m| len > m as usize)
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("longer than {max} characters"),
            });
        }
        if let Some(pat) = obj.get("pattern")
            && pat.as_str().is_some_and(|p| !matches_pattern(p, s))
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("does not match {pat}"),
            });
        }
    }
    if let Some(items) = value.as_array() {
        if let Some(min) = obj.get("minItems")
            && min.as_u64().is_some_and(|m| items.len() < m as usize)
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("fewer than {min} items"),
            });
        }
        if let Some(max) = obj.get("maxItems")
            && max.as_u64().is_some_and(|m| items.len() > m as usize)
        {
            return Some(SchemaFailure {
                path: path.render(),
                detail: format!("more than {max} items"),
            });
        }
        if let Some(item_schema) = obj.get("items") {
            for (i, item) in items.iter().enumerate() {
                let child_path = PathSegment::Index(path, i);
                if let Some(fail) = validate_node(item_schema, item, defs, &child_path, depth + 1) {
                    return Some(fail);
                }
            }
        }
    }
    if let Some(map) = value.as_object() {
        if let Some(req) = obj.get("required").and_then(Value::as_array) {
            for key in req {
                if let Some(k) = key.as_str()
                    && !map.contains_key(k)
                {
                    return Some(SchemaFailure {
                        path: path.render(),
                        detail: format!("missing \"{k}\""),
                    });
                }
            }
        }
        let props = obj.get("properties").and_then(Value::as_object);
        let pat_props = obj.get("patternProperties").and_then(Value::as_object);
        let add_props = obj.get("additionalProperties");
        for (k, v) in map {
            let child_path = PathSegment::Key(path, k);
            let mut matched = false;
            if let Some(ps) = props
                && let Some(sub) = ps.get(k)
            {
                matched = true;
                if let Some(fail) = validate_node(sub, v, defs, &child_path, depth + 1) {
                    return Some(fail);
                }
            }
            if let Some(pps) = pat_props {
                for (pat, sub) in pps {
                    if matches_pattern(pat, k) {
                        matched = true;
                        if let Some(fail) = validate_node(sub, v, defs, &child_path, depth + 1) {
                            return Some(fail);
                        }
                    }
                }
            }
            if !matched && let Some(add) = add_props {
                if add.as_bool() == Some(false) {
                    return Some(SchemaFailure {
                        path: child_path.render(),
                        detail: format!("unexpected property \"{k}\""),
                    });
                }
                if let Some(fail) = validate_node(add, v, defs, &child_path, depth + 1) {
                    return Some(fail);
                }
            }
        }
    }
    if let Some(options) = obj.get("oneOf").and_then(Value::as_array) {
        if let Some(chosen) = choose_tagged(options, value) {
            if let Some(fail) = validate_node(chosen, value, defs, path, depth + 1) {
                return Some(fail);
            }
        } else {
            let matches = options
                .iter()
                .filter(|opt| validate_node(opt, value, defs, path, depth + 1).is_none())
                .count();
            if matches == 0 {
                return Some(SchemaFailure {
                    path: path.render(),
                    detail: "matches none of the oneOf branches".into(),
                });
            }
            if matches > 1 {
                return Some(SchemaFailure {
                    path: path.render(),
                    detail: "matches more than one oneOf branch".into(),
                });
            }
        }
    }
    if let Some(options) = obj.get("anyOf").and_then(Value::as_array) {
        if let Some(chosen) = choose_tagged(options, value) {
            if let Some(fail) = validate_node(chosen, value, defs, path, depth + 1) {
                return Some(fail);
            }
        } else {
            let matched = options
                .iter()
                .any(|opt| validate_node(opt, value, defs, path, depth + 1).is_none());
            if !matched {
                return Some(SchemaFailure {
                    path: path.render(),
                    detail: "matches none of the anyOf branches".into(),
                });
            }
        }
    }
    None
}

fn choose_tagged<'a>(options: &'a [Value], value: &Value) -> Option<&'a Value> {
    let map = value.as_object()?;
    let mut chosen: Option<&'a Value> = None;
    for opt in options {
        let Some(props) = opt.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (k, prop_schema) in props {
            if let Some(c) = prop_schema.get("const")
                && let Some(given) = map.get(k)
                && c == given
            {
                if chosen.is_some() {
                    return None;
                }
                chosen = Some(opt);
            }
        }
    }
    chosen
}

fn is_type_name(v: &Value) -> bool {
    v.as_str().is_some_and(|s| TYPES.contains(&s))
}

fn is_count(v: &Value) -> bool {
    v.as_u64().is_some()
}

fn check_node(
    schema: &Value,
    defs: &Value,
    path: &PathSegment<'_>,
    depth: usize,
) -> Option<String> {
    if depth > MAX_DEPTH {
        return Some(format!("{}: nests too deeply", path.render()));
    }
    if schema.is_boolean() {
        return None;
    }
    let Some(obj) = schema.as_object() else {
        return Some(format!(
            "{}: a schema is an object or a boolean",
            path.render()
        ));
    };
    for (k, v) in obj {
        let at_seg = PathSegment::Key(path, k);
        match k.as_str() {
            "description" | "title" => {
                if !v.is_string() {
                    return Some(format!("{}: not a string", at_seg.render()));
                }
            }
            "default" | "const" => {}
            "$ref" => {
                if resolve(v, defs).is_none() {
                    return Some(format!("{}: unresolved", at_seg.render()));
                }
            }
            "type" => {
                let ok = is_type_name(v)
                    || v.as_array()
                        .is_some_and(|a| !a.is_empty() && a.iter().all(is_type_name));
                if !ok {
                    return Some(format!("{}: not a type", at_seg.render()));
                }
            }
            "enum" => {
                if !v.as_array().is_some_and(|a| !a.is_empty()) {
                    return Some(format!("{}: not a non-empty array", at_seg.render()));
                }
            }
            "minimum" | "maximum" => {
                if !v.is_number() {
                    return Some(format!("{}: not a number", at_seg.render()));
                }
            }
            "minLength" | "maxLength" | "minItems" | "maxItems" => {
                if !is_count(v) {
                    return Some(format!("{}: not a count", at_seg.render()));
                }
            }
            "pattern" => {
                if !v.as_str().is_some_and(|p| compile_cached(p).is_ok()) {
                    return Some(format!("{}: not a regular expression", at_seg.render()));
                }
            }
            "required" => {
                if !v.as_array().is_some_and(|a| a.iter().all(Value::is_string)) {
                    return Some(format!("{}: not an array of names", at_seg.render()));
                }
            }
            "properties" => {
                let Some(props) = v.as_object() else {
                    return Some(format!("{}: not an object", at_seg.render()));
                };
                for (pk, pv) in props {
                    let sub_path = PathSegment::Key(&at_seg, pk);
                    if let Some(problem) = check_node(pv, defs, &sub_path, depth + 1) {
                        return Some(problem);
                    }
                }
            }
            "patternProperties" => {
                let Some(props) = v.as_object() else {
                    return Some(format!("{}: not an object", at_seg.render()));
                };
                for (pk, pv) in props {
                    let sub_path = PathSegment::Key(&at_seg, pk);
                    if compile_cached(pk).is_err() {
                        return Some(format!("{}: not a regular expression", sub_path.render()));
                    }
                    if let Some(problem) = check_node(pv, defs, &sub_path, depth + 1) {
                        return Some(problem);
                    }
                }
            }
            "items" | "additionalProperties" => {
                if let Some(problem) = check_node(v, defs, &at_seg, depth + 1) {
                    return Some(problem);
                }
            }
            "oneOf" | "anyOf" => {
                let Some(arr) = v.as_array().filter(|a| !a.is_empty()) else {
                    return Some(format!("{}: not a non-empty array", at_seg.render()));
                };
                for (i, item) in arr.iter().enumerate() {
                    let sub_path = PathSegment::Index(&at_seg, i);
                    if let Some(problem) = check_node(item, defs, &sub_path, depth + 1) {
                        return Some(problem);
                    }
                }
            }
            _ => return Some(format!("{}: unsupported keyword", at_seg.render())),
        }
    }
    None
}

/// Validates `value` against `schema` using `$defs` from `defs`.
pub fn validate_schema(schema: &Value, value: &Value, defs: &Value) -> Option<SchemaFailure> {
    validate_node(schema, value, defs, &PathSegment::Root, 0)
}

/// Verifies `schema` uses only HikariSub's supported JSON Schema subset.
pub fn check_schema(schema: &Value, defs: &Value) -> Option<String> {
    check_node(schema, defs, &PathSegment::Root, 0)
}
