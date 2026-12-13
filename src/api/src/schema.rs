use std::collections::HashSet;

use regex::Regex;
use serde_json::{Map, Value};

pub const MAX_JSON_DEPTH: usize = 64;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SchemaFailure {
    pub path: String,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonParseError {
    pub message: String,
}

/// Parses strict JSON matching the API v1 contract (RFC 8259, no duplicate keys, depth cap).
pub fn parse_strict_json(text: &str) -> Result<Value, JsonParseError> {
    check_strict_structure(text).map_err(|message| JsonParseError { message })?;
    serde_json::from_str(text).map_err(|err| JsonParseError {
        message: err.to_string(),
    })
}

/// Exact equality where integers and floats stay distinct (`1 != 1.0`), matching API v1 Json.
pub fn json_eq(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(xi), Some(yi)) = (x.as_i64(), y.as_i64()) {
                xi == yi
            } else if let (Some(xu), Some(yu)) = (x.as_u64(), y.as_u64()) {
                xu == yu
            } else if x.is_f64() && y.is_f64() {
                x.as_f64() == y.as_f64()
            } else {
                false
            }
        }
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(xs), Value::Array(ys)) => {
            xs.len() == ys.len() && xs.iter().zip(ys.iter()).all(|(x, y)| json_eq(x, y))
        }
        (Value::Object(xs), Value::Object(ys)) => {
            xs.len() == ys.len()
                && xs
                    .iter()
                    .all(|(k, v)| ys.get(k).is_some_and(|yv| json_eq(v, yv)))
        }
        _ => false,
    }
}

/// Validates `value` against a JSON Schema 2020-12 subset resolved against `defs`.
pub fn validate(schema: &Value, value: &Value, defs: &Map<String, Value>) -> Option<SchemaFailure> {
    let mut segments = Vec::new();
    validate_at(schema, value, defs, &mut segments, 0)
}

/// Validates `schema` itself for unsupported keywords, malformed bounds, or broken `$ref`s.
pub fn check_schema(schema: &Value, defs: &Map<String, Value>) -> Option<String> {
    check_node(schema, defs, "", 0)
}

enum PathSegment<'a> {
    Key(&'a str),
    Index(usize),
}

fn format_path(segments: &[PathSegment<'_>]) -> String {
    let mut out = String::new();
    for seg in segments {
        out.push('/');
        match seg {
            PathSegment::Key(k) => push_escaped_pointer(&mut out, k),
            PathSegment::Index(i) => {
                use std::fmt::Write as _;
                let _ = write!(&mut out, "{i}");
            }
        }
    }
    out
}

fn push_escaped_pointer(out: &mut String, key: &str) {
    for ch in key.chars() {
        match ch {
            '~' => out.push_str("~0"),
            '/' => out.push_str("~1"),
            other => out.push(other),
        }
    }
}

fn escape_pointer(key: &str) -> String {
    let mut out = String::with_capacity(key.len());
    push_escaped_pointer(&mut out, key);
    out
}

const REF_PREFIX: &str = "#/$defs/";

fn resolve_ref<'a>(ref_val: &Value, defs: &'a Map<String, Value>) -> Option<&'a Value> {
    let s = ref_val.as_str()?;
    let name = s.strip_prefix(REF_PREFIX)?;
    defs.get(name)
}

fn has_type(ty: &str, value: &Value) -> bool {
    match ty {
        "null" => value.is_null(),
        "boolean" => value.is_boolean(),
        "integer" => value.is_i64() || value.is_u64(),
        "number" => value.is_number(),
        "string" => value.is_string(),
        "array" => value.is_array(),
        "object" => value.is_object(),
        _ => false,
    }
}

fn as_f64(value: &Value) -> Option<f64> {
    value.as_f64()
}

fn compile_ecma_pattern(pattern: &str) -> Result<Regex, String> {
    let translated = translate_ecma_pattern(pattern)?;
    Regex::new(&translated).map_err(|e| e.to_string())
}

fn translate_ecma_pattern(pattern: &str) -> Result<String, String> {
    let bytes = pattern.as_bytes();
    let mut out = String::with_capacity(pattern.len() + 16);
    let mut i = 0;
    let mut in_class = false;

    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' {
            if i + 1 >= bytes.len() {
                return Err("trailing backslash".to_owned());
            }
            let next = bytes[i + 1];
            match next {
                b'u' => {
                    if i + 2 < bytes.len() && bytes[i + 2] == b'{' {
                        let start = i + 3;
                        let Some(rel_end) = pattern[start..].find('}') else {
                            return Err("unclosed \\u{...}".to_owned());
                        };
                        let hex = &pattern[start..start + rel_end];
                        if hex.is_empty() || !hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                            return Err("invalid \\u{...}".to_owned());
                        }
                        out.push_str("\\x{");
                        out.push_str(hex);
                        out.push('}');
                        i = start + rel_end + 1;
                    } else if i + 6 <= bytes.len()
                        && bytes[i + 2..i + 6].iter().all(|c| c.is_ascii_hexdigit())
                    {
                        out.push_str("\\x{");
                        out.push_str(&pattern[i + 2..i + 6]);
                        out.push('}');
                        i += 6;
                    } else {
                        out.push('u');
                        i += 2;
                    }
                }
                b'x' => {
                    if i + 4 <= bytes.len()
                        && bytes[i + 2..i + 4].iter().all(|c| c.is_ascii_hexdigit())
                    {
                        out.push_str(&pattern[i..i + 4]);
                        i += 4;
                    } else {
                        out.push('x');
                        i += 2;
                    }
                }
                b'w' => {
                    if in_class {
                        out.push_str("A-Za-z0-9_");
                    } else {
                        out.push_str("[A-Za-z0-9_]");
                    }
                    i += 2;
                }
                b'W' => {
                    if in_class {
                        out.push_str("\\W");
                    } else {
                        out.push_str("[^A-Za-z0-9_]");
                    }
                    i += 2;
                }
                b'd' => {
                    if in_class {
                        out.push_str("0-9");
                    } else {
                        out.push_str("[0-9]");
                    }
                    i += 2;
                }
                b'D' => {
                    if in_class {
                        out.push_str("\\D");
                    } else {
                        out.push_str("[^0-9]");
                    }
                    i += 2;
                }
                b's' => {
                    if in_class {
                        out.push_str(" \\t\\r\\n\\x0B\\x0C");
                    } else {
                        out.push_str("[ \\t\\r\\n\\x0B\\x0C]");
                    }
                    i += 2;
                }
                b'S' => {
                    if in_class {
                        out.push_str("\\S");
                    } else {
                        out.push_str("[^ \\t\\r\\n\\x0B\\x0C]");
                    }
                    i += 2;
                }
                _ => {
                    let ch = pattern[i + 1..].chars().next().unwrap();
                    out.push('\\');
                    out.push(ch);
                    i += 1 + ch.len_utf8();
                }
            }
            continue;
        }

        if !in_class && b == b'[' {
            if i + 2 < bytes.len() && bytes[i + 1] == b'^' && bytes[i + 2] == b']' {
                out.push_str("[\\s\\S]");
                i += 3;
                continue;
            }
            in_class = true;
            out.push('[');
            i += 1;
            continue;
        }

        if in_class && b == b']' {
            in_class = false;
            out.push(']');
            i += 1;
            continue;
        }

        let ch = pattern[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }

    Ok(out)
}

fn matches_ecma(pattern: &str, value: &str) -> bool {
    compile_ecma_pattern(pattern).is_ok_and(|re| re.is_match(value))
}

fn fail(segments: &[PathSegment<'_>], message: String) -> Option<SchemaFailure> {
    Some(SchemaFailure {
        path: format_path(segments),
        message,
    })
}

fn validate_at<'a>(
    schema: &'a Value,
    value: &'a Value,
    defs: &'a Map<String, Value>,
    segments: &mut Vec<PathSegment<'a>>,
    depth: usize,
) -> Option<SchemaFailure> {
    if depth > MAX_JSON_DEPTH {
        return fail(segments, "schema nests too deeply".to_owned());
    }
    if let Some(allowed) = schema.as_bool() {
        return (!allowed).then(|| SchemaFailure {
            path: format_path(segments),
            message: "no value is allowed here".to_owned(),
        });
    }
    let obj = schema.as_object()?;

    if let Some(ref_val) = obj.get("$ref") {
        let Some(target) = resolve_ref(ref_val, defs) else {
            return fail(segments, "unresolved $ref".to_owned());
        };
        if let Some(failure) = validate_at(target, value, defs, segments, depth + 1) {
            return Some(failure);
        }
    }

    if let Some(ty) = obj.get("type") {
        let ok = if let Some(s) = ty.as_str() {
            has_type(s, value)
        } else if let Some(arr) = ty.as_array() {
            arr.iter()
                .any(|t| t.as_str().is_some_and(|s| has_type(s, value)))
        } else {
            false
        };
        if !ok {
            return fail(segments, format!("expected {ty}"));
        }
    }

    if let Some(c) = obj.get("const")
        && !json_eq(c, value)
    {
        return fail(segments, format!("expected {c}"));
    }

    if let Some(e) = obj.get("enum")
        && let Some(options) = e.as_array()
        && !options.iter().any(|opt| json_eq(opt, value))
    {
        return fail(segments, format!("expected one of {e}"));
    }

    if let Some(num) = as_f64(value) {
        if let Some(m) = obj.get("minimum")
            && as_f64(m).is_some_and(|min| num < min)
        {
            return fail(segments, format!("below the minimum {m}"));
        }
        if let Some(m) = obj.get("maximum")
            && as_f64(m).is_some_and(|max| num > max)
        {
            return fail(segments, format!("above the maximum {m}"));
        }
    }

    if let Some(s) = value.as_str() {
        let needs_len = obj.contains_key("minLength") || obj.contains_key("maxLength");
        if needs_len {
            let len = s.chars().count();
            if let Some(m) = obj.get("minLength")
                && m.as_u64().is_some_and(|min| (len as u64) < min)
            {
                return fail(segments, format!("shorter than {m} characters"));
            }
            if let Some(m) = obj.get("maxLength")
                && m.as_u64().is_some_and(|max| (len as u64) > max)
            {
                return fail(segments, format!("longer than {m} characters"));
            }
        }
        if let Some(p) = obj.get("pattern")
            && let Some(pat) = p.as_str()
            && !matches_ecma(pat, s)
        {
            return fail(segments, format!("does not match {p}"));
        }
    }

    if let Some(items) = value.as_array() {
        if let Some(m) = obj.get("minItems")
            && m.as_u64().is_some_and(|min| (items.len() as u64) < min)
        {
            return fail(segments, format!("fewer than {m} items"));
        }
        if let Some(m) = obj.get("maxItems")
            && m.as_u64().is_some_and(|max| (items.len() as u64) > max)
        {
            return fail(segments, format!("more than {m} items"));
        }
        if let Some(item_schema) = obj.get("items") {
            let resolved_item = item_schema
                .as_object()
                .filter(|m| m.len() == 1)
                .and_then(|m| m.get("$ref"))
                .and_then(|r| resolve_ref(r, defs))
                .unwrap_or(item_schema);
            if let Some((min_i, max_i)) = simple_integer_bounds(resolved_item) {
                for (i, item) in items.iter().enumerate() {
                    let Some(n) = item.as_i64() else {
                        segments.push(PathSegment::Index(i));
                        let res = validate_at(resolved_item, item, defs, segments, depth + 1);
                        segments.pop();
                        return res;
                    };
                    if min_i.is_some_and(|lo| n < lo) || max_i.is_some_and(|hi| n > hi) {
                        segments.push(PathSegment::Index(i));
                        let res = validate_at(resolved_item, item, defs, segments, depth + 1);
                        segments.pop();
                        return res;
                    }
                }
            } else {
                for (i, item) in items.iter().enumerate() {
                    segments.push(PathSegment::Index(i));
                    let result = validate_at(resolved_item, item, defs, segments, depth + 1);
                    segments.pop();
                    if result.is_some() {
                        return result;
                    }
                }
            }
        }
    }

    if let Some(map) = value.as_object() {
        if let Some(req) = obj.get("required").and_then(Value::as_array) {
            for key in req {
                if let Some(name) = key.as_str()
                    && !map.contains_key(name)
                {
                    return fail(segments, format!("missing \"{name}\""));
                }
            }
        }
        let properties = obj.get("properties").and_then(Value::as_object);
        let patterns = obj.get("patternProperties").and_then(Value::as_object);
        let additional = obj.get("additionalProperties");
        for (k, v) in map {
            segments.push(PathSegment::Key(k.as_str()));
            let mut matched = false;
            if let Some(pat_map) = patterns {
                for (pat, pat_schema) in pat_map {
                    if matches_ecma(pat, k) {
                        matched = true;
                        if let Some(failure) = validate_at(pat_schema, v, defs, segments, depth + 1)
                        {
                            segments.pop();
                            return Some(failure);
                        }
                    }
                }
            }
            if let Some(prop_schema) = properties.and_then(|props| props.get(k)) {
                if let Some(failure) = validate_at(prop_schema, v, defs, segments, depth + 1) {
                    segments.pop();
                    return Some(failure);
                }
            } else if let Some(add_schema) = additional
                && !matched
            {
                if add_schema.as_bool() == Some(false) {
                    let failure = fail(segments, "unknown property".to_owned());
                    segments.pop();
                    return failure;
                }
                if let Some(failure) = validate_at(add_schema, v, defs, segments, depth + 1) {
                    segments.pop();
                    return Some(failure);
                }
            }
            segments.pop();
        }
    }

    if let Some(any) = obj.get("anyOf").and_then(Value::as_array) {
        let mut probe = Vec::new();
        let any_ok = any
            .iter()
            .any(|opt| validate_at(opt, value, defs, &mut probe, depth + 1).is_none());
        if !any_ok {
            return fail(segments, "matches none of anyOf".to_owned());
        }
    }

    if let Some(one) = obj.get("oneOf").and_then(Value::as_array) {
        let mut probe = Vec::new();
        let matched = one
            .iter()
            .filter(|opt| {
                probe.clear();
                validate_at(opt, value, defs, &mut probe, depth + 1).is_none()
            })
            .count();
        if matched > 1 {
            return fail(segments, "matches more than one of oneOf".to_owned());
        }
        if matched == 0 {
            if let Some(chosen) = discriminated(one, value) {
                return validate_at(chosen, value, defs, segments, depth + 1);
            }
            return fail(segments, "matches none of oneOf".to_owned());
        }
    }

    None
}

fn simple_integer_bounds(schema: &Value) -> Option<(Option<i64>, Option<i64>)> {
    let obj = schema.as_object()?;
    if obj.get("type").and_then(Value::as_str) != Some("integer") {
        return None;
    }
    let mut min_i = None;
    let mut max_i = None;
    for (k, v) in obj {
        match k.as_str() {
            "type" | "description" | "title" | "default" => {}
            "minimum" => min_i = Some(v.as_i64()?),
            "maximum" => max_i = Some(v.as_i64()?),
            _ => return None,
        }
    }
    Some((min_i, max_i))
}

fn discriminated<'a>(options: &'a [Value], value: &Value) -> Option<&'a Value> {
    let map = value.as_object()?;
    let mut chosen: Option<&Value> = None;
    for option in options {
        let Some(properties) = option.get("properties").and_then(Value::as_object) else {
            continue;
        };
        for (prop_name, prop_schema) in properties {
            let Some(c) = prop_schema.get("const") else {
                continue;
            };
            let Some(given) = map.get(prop_name) else {
                continue;
            };
            if json_eq(c, given) {
                if chosen.is_some() {
                    return None;
                }
                chosen = Some(option);
            }
        }
    }
    chosen
}

const VALID_TYPES: &[&str] = &[
    "null", "boolean", "integer", "number", "string", "array", "object",
];

fn is_type_name(v: &Value) -> bool {
    v.as_str().is_some_and(|s| VALID_TYPES.contains(&s))
}

fn is_count(v: &Value) -> bool {
    v.as_u64().is_some()
}

fn check_node(
    schema: &Value,
    defs: &Map<String, Value>,
    path: &str,
    depth: usize,
) -> Option<String> {
    if depth > MAX_JSON_DEPTH {
        return Some(format!("{path}: nests too deeply"));
    }
    if schema.is_boolean() {
        return None;
    }
    let Some(obj) = schema.as_object() else {
        return Some(format!("{path}: a schema is an object or a boolean"));
    };

    for (k, v) in obj {
        let at = format!("{path}/{}", escape_pointer(k));
        match k.as_str() {
            "description" | "title" => {
                if !v.is_string() {
                    return Some(format!("{at}: not a string"));
                }
            }
            "default" | "const" => {}
            "$ref" => {
                if resolve_ref(v, defs).is_none() {
                    return Some(format!("{at}: unresolved"));
                }
            }
            "type" => {
                let ok = is_type_name(v)
                    || v.as_array()
                        .is_some_and(|arr| !arr.is_empty() && arr.iter().all(is_type_name));
                if !ok {
                    return Some(format!("{at}: not a type"));
                }
            }
            "enum" => {
                if !v.as_array().is_some_and(|arr| !arr.is_empty()) {
                    return Some(format!("{at}: not a non-empty array"));
                }
            }
            "minimum" | "maximum" => {
                if !v.is_number() {
                    return Some(format!("{at}: not a number"));
                }
            }
            "minLength" | "maxLength" | "minItems" | "maxItems" => {
                if !is_count(v) {
                    return Some(format!("{at}: not a count"));
                }
            }
            "pattern" => {
                if !v.as_str().is_some_and(|s| compile_ecma_pattern(s).is_ok()) {
                    return Some(format!("{at}: not a regular expression"));
                }
            }
            "required" => {
                if !v
                    .as_array()
                    .is_some_and(|arr| arr.iter().all(Value::is_string))
                {
                    return Some(format!("{at}: not an array of names"));
                }
            }
            "properties" => {
                let Some(props) = v.as_object() else {
                    return Some(format!("{at}: not an object"));
                };
                for (pk, pv) in props {
                    if let Some(err) =
                        check_node(pv, defs, &format!("{at}/{}", escape_pointer(pk)), depth + 1)
                    {
                        return Some(err);
                    }
                }
            }
            "patternProperties" => {
                let Some(pats) = v.as_object() else {
                    return Some(format!("{at}: not an object"));
                };
                for (pk, pv) in pats {
                    let pat_at = format!("{at}/{}", escape_pointer(pk));
                    if compile_ecma_pattern(pk).is_err() {
                        return Some(format!("{pat_at}: not a regular expression"));
                    }
                    if let Some(err) = check_node(pv, defs, &pat_at, depth + 1) {
                        return Some(err);
                    }
                }
            }
            "items" | "additionalProperties" => {
                if let Some(err) = check_node(v, defs, &at, depth + 1) {
                    return Some(err);
                }
            }
            "oneOf" | "anyOf" => {
                let Some(arr) = v.as_array() else {
                    return Some(format!("{at}: not a non-empty array"));
                };
                if arr.is_empty() {
                    return Some(format!("{at}: not a non-empty array"));
                }
                for (i, item) in arr.iter().enumerate() {
                    if let Some(err) = check_node(item, defs, &format!("{at}/{i}"), depth + 1) {
                        return Some(err);
                    }
                }
            }
            _ => return Some(format!("{at}: unsupported keyword")),
        }
    }
    None
}

fn check_strict_structure(text: &str) -> Result<(), String> {
    struct Scanner<'a> {
        bytes: &'a [u8],
        pos: usize,
    }
    impl<'a> Scanner<'a> {
        fn skip_ws(&mut self) {
            while self.pos < self.bytes.len()
                && matches!(self.bytes[self.pos], b' ' | b'\t' | b'\r' | b'\n')
            {
                self.pos += 1;
            }
        }
        fn parse_string(&mut self) -> Result<String, String> {
            let start = self.pos;
            if self.bytes.get(self.pos) != Some(&b'"') {
                return Err("expected string".to_owned());
            }
            self.pos += 1;
            while self.pos < self.bytes.len() {
                match self.bytes[self.pos] {
                    b'"' => {
                        self.pos += 1;
                        let raw = std::str::from_utf8(&self.bytes[start..self.pos])
                            .map_err(|_| "invalid utf-8".to_owned())?;
                        return serde_json::from_str::<String>(raw).map_err(|e| e.to_string());
                    }
                    b'\\' => {
                        self.pos += 2;
                    }
                    b if b < 0x20 => return Err("control character in string".to_owned()),
                    _ => self.pos += 1,
                }
            }
            Err("unterminated string".to_owned())
        }
        fn scan_value(&mut self, depth: usize) -> Result<(), String> {
            self.skip_ws();
            let Some(&b) = self.bytes.get(self.pos) else {
                return Err("unexpected end of input".to_owned());
            };
            match b {
                b'{' => {
                    if depth >= MAX_JSON_DEPTH {
                        return Err("nests too deeply".to_owned());
                    }
                    self.pos += 1;
                    self.skip_ws();
                    if self.bytes.get(self.pos) == Some(&b'}') {
                        self.pos += 1;
                        return Ok(());
                    }
                    let mut seen = HashSet::new();
                    loop {
                        self.skip_ws();
                        let key = self.parse_string()?;
                        if !seen.insert(key) {
                            return Err("duplicate object key".to_owned());
                        }
                        self.skip_ws();
                        if self.bytes.get(self.pos) != Some(&b':') {
                            return Err("expected ':'".to_owned());
                        }
                        self.pos += 1;
                        self.scan_value(depth + 1)?;
                        self.skip_ws();
                        match self.bytes.get(self.pos) {
                            Some(&b',') => self.pos += 1,
                            Some(&b'}') => {
                                self.pos += 1;
                                return Ok(());
                            }
                            _ => return Err("expected ',' or '}'".to_owned()),
                        }
                    }
                }
                b'[' => {
                    if depth >= MAX_JSON_DEPTH {
                        return Err("nests too deeply".to_owned());
                    }
                    self.pos += 1;
                    self.skip_ws();
                    if self.bytes.get(self.pos) == Some(&b']') {
                        self.pos += 1;
                        return Ok(());
                    }
                    loop {
                        self.scan_value(depth + 1)?;
                        self.skip_ws();
                        match self.bytes.get(self.pos) {
                            Some(&b',') => self.pos += 1,
                            Some(&b']') => {
                                self.pos += 1;
                                return Ok(());
                            }
                            _ => return Err("expected ',' or ']'".to_owned()),
                        }
                    }
                }
                b'"' => {
                    let _ = self.parse_string()?;
                    Ok(())
                }
                _ => {
                    while self.pos < self.bytes.len()
                        && !matches!(
                            self.bytes[self.pos],
                            b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}'
                        )
                    {
                        self.pos += 1;
                    }
                    Ok(())
                }
            }
        }
    }
    let mut scanner = Scanner {
        bytes: text.as_bytes(),
        pos: 0,
    };
    scanner.scan_value(0)?;
    scanner.skip_ws();
    if scanner.pos != scanner.bytes.len() {
        return Err("trailing characters".to_owned());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn j(text: &str) -> Value {
        parse_strict_json(text).unwrap_or_else(|e| panic!("failed to parse {text}: {}", e.message))
    }

    fn defs() -> Map<String, Value> {
        j(r#"{"Id": {"type": "integer", "minimum": 1}}"#)
            .as_object()
            .unwrap()
            .clone()
    }

    fn failure_path(schema: &str, value: &str) -> String {
        validate(&j(schema), &j(value), &defs())
            .map(|f| f.path)
            .unwrap_or_else(|| "none".to_owned())
    }

    // parity: Schema.Types
    #[test]
    fn schema_types() {
        assert_eq!(failure_path(r#"{"type": "integer"}"#, "3"), "none");
        assert_eq!(failure_path(r#"{"type": "integer"}"#, "3.0"), "");
        assert_eq!(failure_path(r#"{"type": "number"}"#, "3"), "none");
        assert_eq!(
            failure_path(r#"{"type": ["string", "null"]}"#, "null"),
            "none"
        );
        assert_eq!(failure_path(r#"{"type": ["string", "null"]}"#, "1"), "");
    }

    // parity: Schema.ObjectsRequiredAndAdditional
    #[test]
    fn schema_objects_required_and_additional() {
        let schema = concat!(
            r#"{"type": "object", "properties": {"a": {"type": "string"}, "b/c": {"type": "boolean"}},"#,
            r#" "required": ["a"], "additionalProperties": false}"#,
        );
        assert_eq!(failure_path(schema, r#"{"a": "x"}"#), "none");
        assert_eq!(failure_path(schema, r#"{}"#), "");
        assert_eq!(failure_path(schema, r#"{"a": 1}"#), "/a");
        assert_eq!(failure_path(schema, r#"{"a": "x", "b/c": 1}"#), "/b~1c");
        assert_eq!(failure_path(schema, r#"{"a": "x", "z": 1}"#), "/z");
        assert_eq!(
            failure_path(
                r#"{"additionalProperties": {"type": "integer"}}"#,
                r#"{"k": "v"}"#
            ),
            "/k"
        );
    }

    // parity: Schema.PatternPropertiesCheckMatchingNamesBeforeAdditional
    #[test]
    fn schema_pattern_properties() {
        let schema = concat!(
            r#"{"type": "object", "patternProperties": {"^[1-9][0-9]*$": {"type": "string"}},"#,
            r#" "additionalProperties": false}"#,
        );
        assert_eq!(
            failure_path(schema, r#"{"1": "0.2.0", "12": "1.0.0"}"#),
            "none"
        );
        assert_eq!(failure_path(schema, r#"{"1": 2}"#), "/1");
        assert_eq!(failure_path(schema, r#"{"01": "x"}"#), "/01");
        assert_eq!(check_schema(&j(schema), &defs()), None);
        assert!(check_schema(&j(r#"{"patternProperties": {"(": {}}}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"patternProperties": []}"#), &defs()).is_some());
    }

    // parity: Schema.ArraysAndBounds
    #[test]
    fn schema_arrays_and_bounds() {
        let schema =
            r##"{"type": "array", "items": {"$ref": "#/$defs/Id"}, "minItems": 1, "maxItems": 2}"##;
        assert_eq!(failure_path(schema, "[1, 2]"), "none");
        assert_eq!(failure_path(schema, "[]"), "");
        assert_eq!(failure_path(schema, "[1, 2, 3]"), "");
        assert_eq!(failure_path(schema, "[1, 0]"), "/1");
        assert_eq!(failure_path(r#"{"maximum": 5}"#, "6"), "");
        assert_eq!(failure_path(r#"{"minLength": 2}"#, "\"\u{3042}\""), "");
        assert_eq!(failure_path(r#"{"maxLength": 1}"#, "\"\u{3042}\""), "none");
    }

    // parity: Schema.PatternSearchesUnanchored
    #[test]
    fn schema_pattern_searches_unanchored() {
        assert_eq!(failure_path(r#"{"pattern": "b+"}"#, "\"abbc\""), "none");
        assert_eq!(failure_path(r#"{"pattern": "^b+$"}"#, "\"abbc\""), "");
        assert_eq!(failure_path(r#"{"pattern": "^[a-z]+$"}"#, "3"), "none");
    }

    // parity: Schema.PatternsAreEcmaScriptNotPcre
    #[test]
    fn schema_patterns_are_ecmascript() {
        assert_eq!(failure_path(r#"{"pattern": "^\\u0041$"}"#, "\"A\""), "none");
        assert_eq!(
            failure_path(r#"{"pattern": "^\\u{3042}$"}"#, "\"\u{3042}\""),
            "none"
        );
        assert_eq!(failure_path(r#"{"pattern": "^\\x{2}$"}"#, "\"xx\""), "none");
        assert_eq!(
            failure_path(r#"{"pattern": "^\\x{2}$"}"#, "\"\\u0002\""),
            ""
        );
        assert_eq!(failure_path(r#"{"pattern": "^a$"}"#, "\"a\\n\""), "");
        assert_eq!(failure_path(r#"{"pattern": "^[^]$"}"#, "\"\\n\""), "none");
        assert_eq!(
            failure_path(r#"{"pattern": "^.$"}"#, "\"\u{3042}\""),
            "none"
        );
        assert_eq!(failure_path(r#"{"pattern": "^\\w$"}"#, "\"\u{00e9}\""), "");
        assert!(check_schema(&j(r#"{"pattern": "^\\u0041$"}"#), &defs()).is_none());
    }

    // parity: Schema.EnumConstAndCombinators
    #[test]
    fn schema_enum_const_and_combinators() {
        assert_eq!(failure_path(r#"{"enum": ["a", 1]}"#, "1"), "none");
        assert_eq!(failure_path(r#"{"enum": ["a", 1]}"#, "\"b\""), "");
        assert_eq!(
            failure_path(r#"{"const": {"x": 1}}"#, r#"{"x": 1}"#),
            "none"
        );
        assert_eq!(
            failure_path(
                r#"{"anyOf": [{"type": "string"}, {"type": "null"}]}"#,
                "null"
            ),
            "none"
        );
        assert_eq!(
            failure_path(r#"{"anyOf": [{"type": "string"}, {"type": "null"}]}"#, "1"),
            ""
        );
        assert_eq!(
            failure_path(
                r#"{"oneOf": [{"type": "integer"}, {"type": "number"}]}"#,
                "1"
            ),
            ""
        );
        assert_eq!(
            failure_path(
                r#"{"oneOf": [{"type": "integer"}, {"type": "number"}]}"#,
                "1.5"
            ),
            "none"
        );
        assert_eq!(failure_path("false", "1"), "");
        assert_eq!(failure_path("true", "1"), "none");
    }

    // parity: Schema.CheckFindsUnsupportedOrBrokenSchemas
    #[test]
    fn schema_check_finds_unsupported_or_broken() {
        assert!(
            check_schema(
                &j(concat!(
                    r##"{"type": "object", "properties": {"a": {"$ref": "#/$defs/Id"}},"##,
                    r##" "required": ["a"], "additionalProperties": false, "description": "d"}"##,
                )),
                &defs()
            )
            .is_none()
        );
        assert_eq!(
            check_schema(
                &j(r#"{"properties": {"a": {"uniqueItems": true}}}"#),
                &defs()
            )
            .as_deref(),
            Some("/properties/a/uniqueItems: unsupported keyword")
        );
        assert_eq!(
            check_schema(&j(r#"{"pattern": "("}"#), &defs()).as_deref(),
            Some("/pattern: not a regular expression")
        );
        assert!(check_schema(&j(r##"{"$ref": "#/$defs/Nope"}"##), &defs()).is_some());
        assert!(check_schema(&j(r#"{"type": "text"}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"minItems": -1}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"required": [1]}"#), &defs()).is_some());
        assert!(check_schema(&j(r#"{"anyOf": []}"#), &defs()).is_some());
        assert!(check_schema(&j("3"), &defs()).is_some());
    }

    // parity: Json.ReadsEveryKind
    #[test]
    fn json_reads_every_kind() {
        let v =
            j(r#" {"a": null, "b": true, "c": -12, "d": 0.5, "e": "x", "f": [1, 2], "g": {}} "#);
        assert!(v.is_object());
        assert!(v["a"].is_null());
        assert_eq!(v["b"].as_bool(), Some(true));
        assert_eq!(v["c"].as_i64(), Some(-12));
        assert_eq!(v["d"].as_f64(), Some(0.5));
        assert_eq!(v["e"].as_str(), Some("x"));
        assert_eq!(v["f"].as_array().unwrap().len(), 2);
        assert!(v["g"].is_object());
        assert!(v.get("missing").is_none());
    }

    // parity: Json.KeepsKeyOrderAndRoundTrips
    #[test]
    fn json_round_trips() {
        let text =
            r#"{"a":[true,false,null],"big":9007199254740993,"m":{"k":"v"},"n":-0.25,"z":1}"#;
        assert_eq!(serde_json::to_string(&j(text)).unwrap(), text);
    }

    // parity: Json.IntegersStayExactAndDiffersFromDouble
    #[test]
    fn json_integers_stay_exact_and_differ_from_double() {
        assert_eq!(
            j("9223372036854775807").as_i64(),
            Some(9_223_372_036_854_775_807)
        );
        assert!(j("1.0").is_f64());
        assert!(!json_eq(&j("1"), &j("1.0")));
        assert!(j("1e2").is_f64());
    }

    // parity: Json.EscapesAndUnicode
    #[test]
    fn json_escapes_and_unicode() {
        assert_eq!(
            j(r#""\u00e9\ud83d\ude00\n\"\\\/""#).as_str(),
            Some("\u{00e9}\u{1f600}\n\"\\/")
        );
        assert_eq!(
            serde_json::to_string(&Value::String("a\x01\"\n".to_owned())).unwrap(),
            r#""a\u0001\"\n""#
        );
        assert_eq!(
            serde_json::to_string(&Value::String("\u{3042}".to_owned())).unwrap(),
            "\"\u{3042}\""
        );
    }

    // parity: Json.RefusesMalformedText
    #[test]
    fn json_refuses_malformed_text() {
        for bad in [
            "",
            "{",
            "[1,]",
            r#"{"a":1,}"#,
            r#"{"a" 1}"#,
            "01",
            "1.",
            "-",
            "tru",
            "\"\\x\"",
            "\"\\ud800\"",
            "\"\\udc00\"",
            "\"a\nb\"",
            "1 2",
            r#"{"a":1,"a":2}"#,
            "nan",
            "1e999",
        ] {
            assert!(
                parse_strict_json(bad).is_err(),
                "expected failure for {bad:?}"
            );
        }
    }

    // parity: Json.RefusesDeepNesting
    #[test]
    fn json_refuses_deep_nesting() {
        let ok = format!(
            "{}{}",
            "[".repeat(MAX_JSON_DEPTH),
            "]".repeat(MAX_JSON_DEPTH)
        );
        let too_deep = format!(
            "{}{}",
            "[".repeat(MAX_JSON_DEPTH + 2),
            "]".repeat(MAX_JSON_DEPTH + 2)
        );
        assert!(parse_strict_json(&ok).is_ok());
        assert!(parse_strict_json(&too_deep).is_err());
    }

    // parity: Json.BuildsAndIndents
    #[test]
    fn json_builds_and_indents() {
        let v = serde_json::json!({ "list": [1, { "k": false }], "name": "x" });
        assert_eq!(
            serde_json::to_string(&v).unwrap(),
            r#"{"list":[1,{"k":false}],"name":"x"}"#
        );
        assert_eq!(
            serde_json::to_string_pretty(&serde_json::json!([])).unwrap(),
            "[]"
        );
    }
}
