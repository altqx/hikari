use std::collections::HashSet;
use std::fmt::Write as _;

use crate::schema::MAX_JSON_DEPTH;

#[derive(Clone, Debug, PartialEq)]
pub enum OrderedJson {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    String(String),
    Array(Vec<OrderedJson>),
    Object(Vec<(String, OrderedJson)>),
}

impl OrderedJson {
    pub fn from_value(value: &serde_json::Value) -> Self {
        match value {
            serde_json::Value::Null => Self::Null,
            serde_json::Value::Bool(b) => Self::Bool(*b),
            serde_json::Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    Self::Int(i)
                } else {
                    Self::Float(n.as_f64().unwrap_or(0.0))
                }
            }
            serde_json::Value::String(s) => Self::String(s.clone()),
            serde_json::Value::Array(items) => {
                Self::Array(items.iter().map(Self::from_value).collect())
            }
            serde_json::Value::Object(map) => Self::Object(
                map.iter()
                    .map(|(k, v)| (k.clone(), Self::from_value(v)))
                    .collect(),
            ),
        }
    }

    pub fn parse(text: &str) -> Result<Self, String> {
        let mut parser = Parser {
            bytes: text.as_bytes(),
            pos: 0,
        };
        let value = parser.parse_value(0)?;
        parser.skip_ws();
        if parser.pos != parser.bytes.len() {
            return Err("trailing characters".to_owned());
        }
        Ok(value)
    }

    pub fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub fn is_bool(&self) -> bool {
        matches!(self, Self::Bool(_))
    }

    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(b) => Some(*b),
            _ => None,
        }
    }

    pub fn is_int(&self) -> bool {
        matches!(self, Self::Int(_))
    }

    pub fn as_int(&self) -> Option<i64> {
        match self {
            Self::Int(n) => Some(*n),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(s) => Some(s.as_str()),
            _ => None,
        }
    }

    pub fn is_string(&self) -> bool {
        matches!(self, Self::String(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Self::Array(_))
    }

    pub fn as_array(&self) -> Option<&[OrderedJson]> {
        match self {
            Self::Array(items) => Some(items.as_slice()),
            _ => None,
        }
    }

    pub fn is_object(&self) -> bool {
        matches!(self, Self::Object(_))
    }

    pub fn as_object(&self) -> Option<&[(String, OrderedJson)]> {
        match self {
            Self::Object(members) => Some(members.as_slice()),
            _ => None,
        }
    }

    pub fn find(&self, key: &str) -> Option<&OrderedJson> {
        let members = self.as_object()?;
        members.iter().find(|(k, _)| k == key).map(|(_, v)| v)
    }

    pub fn dump(&self) -> String {
        let mut out = String::new();
        self.write_compact(&mut out);
        out
    }

    fn write_compact(&self, out: &mut String) {
        match self {
            Self::Null => out.push_str("null"),
            Self::Bool(true) => out.push_str("true"),
            Self::Bool(false) => out.push_str("false"),
            Self::Int(n) => {
                let _ = write!(out, "{n}");
            }
            Self::Float(f) => {
                if f.fract() == 0.0 && f.abs() < 1e15 {
                    let _ = write!(out, "{f:.1}");
                } else {
                    let _ = write!(out, "{f}");
                }
            }
            Self::String(s) => {
                if let Ok(encoded) = serde_json::to_string(s) {
                    out.push_str(&encoded);
                }
            }
            Self::Array(items) => {
                out.push('[');
                for (i, item) in items.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    item.write_compact(out);
                }
                out.push(']');
            }
            Self::Object(members) => {
                out.push('{');
                for (i, (k, v)) in members.iter().enumerate() {
                    if i > 0 {
                        out.push(',');
                    }
                    if let Ok(encoded) = serde_json::to_string(k) {
                        out.push_str(&encoded);
                    }
                    out.push(':');
                    v.write_compact(out);
                }
                out.push('}');
            }
        }
    }
}

struct Parser<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Parser<'a> {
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
                b'\\' => self.pos += 2,
                b if b < 0x20 => return Err("control character in string".to_owned()),
                _ => self.pos += 1,
            }
        }
        Err("unterminated string".to_owned())
    }

    fn parse_value(&mut self, depth: usize) -> Result<OrderedJson, String> {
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
                let mut members = Vec::new();
                if self.bytes.get(self.pos) == Some(&b'}') {
                    self.pos += 1;
                    return Ok(OrderedJson::Object(members));
                }
                let mut seen = HashSet::new();
                loop {
                    self.skip_ws();
                    let key = self.parse_string()?;
                    if !seen.insert(key.clone()) {
                        return Err(format!("duplicate key {key}"));
                    }
                    self.skip_ws();
                    if self.bytes.get(self.pos) != Some(&b':') {
                        return Err("expected ':'".to_owned());
                    }
                    self.pos += 1;
                    let value = self.parse_value(depth + 1)?;
                    members.push((key, value));
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(&b',') => self.pos += 1,
                        Some(&b'}') => {
                            self.pos += 1;
                            return Ok(OrderedJson::Object(members));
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
                let mut items = Vec::new();
                if self.bytes.get(self.pos) == Some(&b']') {
                    self.pos += 1;
                    return Ok(OrderedJson::Array(items));
                }
                loop {
                    items.push(self.parse_value(depth + 1)?);
                    self.skip_ws();
                    match self.bytes.get(self.pos) {
                        Some(&b',') => self.pos += 1,
                        Some(&b']') => {
                            self.pos += 1;
                            return Ok(OrderedJson::Array(items));
                        }
                        _ => return Err("expected ',' or ']'".to_owned()),
                    }
                }
            }
            b'"' => Ok(OrderedJson::String(self.parse_string()?)),
            b't' => {
                if self.bytes[self.pos..].starts_with(b"true") {
                    self.pos += 4;
                    Ok(OrderedJson::Bool(true))
                } else {
                    Err("invalid token".to_owned())
                }
            }
            b'f' => {
                if self.bytes[self.pos..].starts_with(b"false") {
                    self.pos += 5;
                    Ok(OrderedJson::Bool(false))
                } else {
                    Err("invalid token".to_owned())
                }
            }
            b'n' => {
                if self.bytes[self.pos..].starts_with(b"null") {
                    self.pos += 4;
                    Ok(OrderedJson::Null)
                } else {
                    Err("invalid token".to_owned())
                }
            }
            _ => {
                let start = self.pos;
                while self.pos < self.bytes.len()
                    && !matches!(
                        self.bytes[self.pos],
                        b' ' | b'\t' | b'\r' | b'\n' | b',' | b']' | b'}'
                    )
                {
                    self.pos += 1;
                }
                let raw = std::str::from_utf8(&self.bytes[start..self.pos])
                    .map_err(|_| "invalid utf-8".to_owned())?;
                let val: serde_json::Value =
                    serde_json::from_str(raw).map_err(|e| e.to_string())?;
                let Some(num) = val.as_number() else {
                    return Err("expected number".to_owned());
                };
                if !raw.contains(['.', 'e', 'E'])
                    && let Some(i) = num.as_i64()
                {
                    return Ok(OrderedJson::Int(i));
                }
                let f = num
                    .as_f64()
                    .ok_or_else(|| "out of range number".to_owned())?;
                if !f.is_finite() {
                    return Err("non-finite number".to_owned());
                }
                Ok(OrderedJson::Float(f))
            }
        }
    }
}
