use serde_json::{Map, Value};

pub fn canonical_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < text.len() {
        let rest = &text[i..];
        if !rest.starts_with('{') {
            if let Some(ch) = rest.chars().next() {
                out.push(ch);
                i += ch.len_utf8();
            }
            continue;
        }
        let Some(rel_close) = rest.find('}') else {
            out.push_str(rest);
            break;
        };
        let close = i + rel_close;
        let block = &text[i + 1..close];
        let mut tags: Vec<String> = Vec::new();
        let mut depth = 0i32;
        for c in block.chars() {
            if c == '\\' && depth == 0 {
                tags.push(String::new());
            }
            if tags.is_empty() {
                tags.push(String::new());
            }
            if let Some(last) = tags.last_mut() {
                last.push(c);
            }
            if c == '(' {
                depth += 1;
            } else if c == ')' && depth > 0 {
                depth -= 1;
            }
        }
        tags.sort();
        out.push('{');
        for t in tags {
            out.push_str(&t);
        }
        out.push('}');
        i = close + 1;
    }
    out
}

pub fn sorted_json(value: &Value) -> Value {
    match value {
        Value::Array(arr) => Value::Array(arr.iter().map(sorted_json).collect()),
        Value::Object(obj) => {
            let mut keys: Vec<&String> = obj.keys().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                out.insert(k.clone(), sorted_json(&obj[k]));
            }
            Value::Object(out)
        }
        other => other.clone(),
    }
}
