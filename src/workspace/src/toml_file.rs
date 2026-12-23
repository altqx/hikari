use hikari_settings::{
    ParseFailure, SettingType, SettingValue, check_file_version, convert, line_column_at,
};
use std::collections::BTreeSet;
use std::ops::Range;

pub fn parse_toml_file(text: &str, supported: i64) -> Result<toml::Table, ParseFailure> {
    let mut table: toml::Table = text.parse().map_err(|err: toml::de::Error| {
        let (line, column) = err
            .span()
            .map(|span| line_column_at(text, span.start))
            .unwrap_or((0, 0));
        ParseFailure {
            line,
            column,
            message: err.message().to_owned(),
        }
    })?;
    let version = match table.get("version") {
        Some(toml::Value::Integer(v)) => Some(*v),
        Some(_) => {
            return Err(ParseFailure {
                line: 0,
                column: 0,
                message: String::from("Its version is not a whole number."),
            });
        }
        None => None,
    };
    if let Some(failure) = check_file_version(version, supported) {
        return Err(failure);
    }
    table.remove("version");
    Ok(table)
}

pub fn format_basic_string(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for ch in text.chars() {
        match ch {
            '\u{08}' => out.push_str("\\b"),
            '\t' => out.push_str("\\t"),
            '\n' => out.push_str("\\n"),
            '\u{0C}' => out.push_str("\\f"),
            '\r' => out.push_str("\\r"),
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            c if (c as u32) < 0x20 || c == '\u{7F}' => {
                out.push_str(&format!("\\u{:04X}", c as u32));
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn is_bare_key_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-'
}

pub fn format_key_segment(segment: &str) -> String {
    if !segment.is_empty() && segment.bytes().all(is_bare_key_char) {
        segment.to_owned()
    } else {
        format_basic_string(segment)
    }
}

pub fn format_key_path(path: &[String]) -> String {
    let mut out = String::new();
    for segment in path {
        if !out.is_empty() {
            out.push('.');
        }
        out.push_str(&format_key_segment(segment));
    }
    out
}

pub fn format_toml_value(value: &toml::Value) -> String {
    match value {
        toml::Value::Boolean(b) => if *b { "true" } else { "false" }.to_owned(),
        toml::Value::Integer(i) => i.to_string(),
        toml::Value::Float(f) => toml::Value::Float(*f).to_string(),
        toml::Value::String(s) => format_basic_string(s),
        toml::Value::Datetime(dt) => dt.to_string(),
        toml::Value::Array(items) => {
            if items.is_empty() {
                String::from("[]")
            } else {
                let parts: Vec<String> = items.iter().map(format_toml_value).collect();
                format!("[ {} ]", parts.join(", "))
            }
        }
        toml::Value::Table(table) => {
            if table.is_empty() {
                String::from("{}")
            } else {
                let parts: Vec<String> = table
                    .iter()
                    .map(|(k, v)| format!("{} = {}", format_key_segment(k), format_toml_value(v)))
                    .collect();
                format!("{{ {} }}", parts.join(", "))
            }
        }
    }
}

fn is_array_of_tables(value: &toml::Value) -> bool {
    matches!(value, toml::Value::Array(items) if !items.is_empty() && items.iter().all(toml::Value::is_table))
}

fn write_table_sections(table: &toml::Table, prefix: &[String], out: &mut String) {
    let mut scalars = Vec::new();
    let mut subtables = Vec::new();
    let mut array_tables = Vec::new();

    for (key, value) in table {
        if let toml::Value::Table(sub) = value {
            subtables.push((key, sub));
        } else if is_array_of_tables(value) {
            if let toml::Value::Array(items) = value {
                array_tables.push((key, items));
            }
        } else {
            scalars.push((key, value));
        }
    }

    let emit_header = !prefix.is_empty() && (!scalars.is_empty() || table.is_empty());
    if emit_header {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push('[');
        out.push_str(&format_key_path(prefix));
        out.push_str("]\n");
    }

    for (key, value) in scalars {
        out.push_str(&format_key_segment(key));
        out.push_str(" = ");
        out.push_str(&format_toml_value(value));
        out.push('\n');
    }

    for (key, sub) in subtables {
        let mut child_prefix = prefix.to_vec();
        child_prefix.push(key.clone());
        write_table_sections(sub, &child_prefix, out);
    }

    for (key, items) in array_tables {
        let mut child_prefix = prefix.to_vec();
        child_prefix.push(key.clone());
        write_array_of_tables(items, &child_prefix, out);
    }
}

fn write_array_of_tables(items: &[toml::Value], path: &[String], out: &mut String) {
    let header = format_key_path(path);
    for item in items.iter().filter_map(toml::Value::as_table) {
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push('\n');
        }
        out.push_str("[[");
        out.push_str(&header);
        out.push_str("]]\n");
        for (key, value) in item {
            out.push_str(&format_key_segment(key));
            out.push_str(" = ");
            out.push_str(&format_toml_value(value));
            out.push('\n');
        }
    }
}

pub fn format_toml_file(table: &toml::Table, version: i64) -> String {
    let mut out = format!("version = {version}\n");
    if !table.is_empty() {
        out.push('\n');
        write_table_sections(table, &[], &mut out);
    }
    out
}

pub fn toml_value_to_json(value: &toml::Value) -> serde_json::Value {
    match value {
        toml::Value::Boolean(b) => serde_json::Value::Bool(*b),
        toml::Value::Integer(i) => serde_json::Value::Number((*i).into()),
        toml::Value::Float(f) => serde_json::Number::from_f64(*f)
            .map(serde_json::Value::Number)
            .unwrap_or(serde_json::Value::Null),
        toml::Value::String(s) => serde_json::Value::String(s.clone()),
        toml::Value::Datetime(dt) => serde_json::Value::String(dt.to_string()),
        toml::Value::Array(items) => {
            serde_json::Value::Array(items.iter().map(toml_value_to_json).collect())
        }
        toml::Value::Table(table) => {
            let mut map = serde_json::Map::new();
            for (k, v) in table {
                map.insert(k.clone(), toml_value_to_json(v));
            }
            serde_json::Value::Object(map)
        }
    }
}

pub fn id_segments(id: &str) -> Vec<&str> {
    id.split('.').collect()
}

pub fn from_toml(node: &toml::Value) -> Option<SettingValue> {
    match node {
        toml::Value::Boolean(v) => Some(SettingValue::Bool(*v)),
        toml::Value::Integer(v) => Some(SettingValue::Int(*v)),
        toml::Value::Float(v) => Some(SettingValue::Int(v.round() as i64)),
        toml::Value::String(v) => Some(SettingValue::Text(v.clone())),
        toml::Value::Array(items) => {
            let mut out = Vec::with_capacity(items.len());
            for entry in items {
                if let Some(s) = entry.as_str() {
                    out.push(s.to_owned());
                } else if let Some(val) = from_toml(entry)
                    && !matches!(val, SettingValue::List(_))
                    && let SettingValue::Text(text) = convert(&val, SettingType::String)
                {
                    out.push(text);
                }
            }
            Some(SettingValue::List(out))
        }
        toml::Value::Datetime(_) | toml::Value::Table(_) => None,
    }
}

pub fn toml_from_setting(value: &SettingValue) -> toml::Value {
    match value {
        SettingValue::Bool(v) => toml::Value::Boolean(*v),
        SettingValue::Int(v) => toml::Value::Integer(*v),
        SettingValue::Text(v) => toml::Value::String(v.clone()),
        SettingValue::List(items) => {
            toml::Value::Array(items.iter().cloned().map(toml::Value::String).collect())
        }
    }
}

pub fn toml_parent<'a>(root: &'a toml::Table, id: &str) -> Option<&'a toml::Table> {
    let parts = id_segments(id);
    let mut table = root;
    for part in &parts[..parts.len().saturating_sub(1)] {
        table = table.get(*part)?.as_table()?;
    }
    Some(table)
}

fn table_at_mut<'a>(root: &'a mut toml::Table, parts: &[&str]) -> Option<&'a mut toml::Table> {
    let mut table = root;
    for part in parts {
        table = table
            .entry(*part)
            .or_insert_with(|| toml::Value::Table(toml::Table::new()))
            .as_table_mut()?;
    }
    Some(table)
}

fn set_toml_at(root: &mut toml::Table, parts: &[&str], value: &toml::Value) -> Option<()> {
    let (leaf, parents) = parts.split_last()?;
    table_at_mut(root, parents)?.insert((*leaf).to_owned(), value.clone());
    Some(())
}

pub fn toml_node<'a>(root: &'a toml::Table, id: &str) -> Option<&'a toml::Value> {
    let parts = id_segments(id);
    let parent = toml_parent(root, id)?;
    parent.get(*parts.last()?)
}

fn erase_toml_parts(table: &mut toml::Table, parts: &[&str]) -> bool {
    let Some((first, rest)) = parts.split_first() else {
        return false;
    };
    if rest.is_empty() {
        table.remove(*first);
        return table.is_empty();
    }
    let became_empty = match table.get_mut(*first).and_then(toml::Value::as_table_mut) {
        Some(child) => erase_toml_parts(child, rest),
        None => return false,
    };
    if became_empty {
        table.remove(*first);
    }
    table.is_empty()
}

fn skip_blank(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && (bytes[i] == b' ' || bytes[i] == b'\t') {
        i += 1;
    }
    i
}

fn after_line(bytes: &[u8], i: usize) -> usize {
    match bytes[i..].iter().position(|&b| b == b'\n') {
        Some(rel) => i + rel + 1,
        None => bytes.len(),
    }
}

fn read_key(text: &str, mut i: usize, out: &mut Vec<String>) -> Option<usize> {
    let bytes = text.as_bytes();
    loop {
        i = skip_blank(bytes, i);
        if i >= bytes.len() {
            return None;
        }
        if bytes[i] == b'"' || bytes[i] == b'\'' {
            let end = string_end(bytes, i)?;
            let quoted: toml::Table = format!("key = {}", &text[i..end]).parse().ok()?;
            out.push(quoted["key"].as_str()?.to_owned());
            i = end;
        } else {
            let start = i;
            while i < bytes.len() && is_bare_key_char(bytes[i]) {
                i += 1;
            }
            if i == start {
                return None;
            }
            out.push(text[start..i].to_owned());
        }
        i = skip_blank(bytes, i);
        if i >= bytes.len() || bytes[i] != b'.' {
            return Some(i);
        }
        i += 1;
    }
}

fn string_end(bytes: &[u8], i: usize) -> Option<usize> {
    let quote = bytes[i];
    if i + 3 <= bytes.len() && bytes[i + 1] == quote && bytes[i + 2] == quote {
        let mut at = i + 3;
        while at + 3 <= bytes.len() {
            if bytes[at] == quote && bytes[at + 1] == quote && bytes[at + 2] == quote {
                let mut slashes = 0usize;
                while quote == b'"' && at - slashes > i + 3 && bytes[at - slashes - 1] == b'\\' {
                    slashes += 1;
                }
                if slashes.is_multiple_of(2) {
                    at += 3;
                    while at < bytes.len() && bytes[at] == quote && at - i < 8 {
                        at += 1;
                    }
                    return Some(at);
                }
            }
            at += 1;
        }
        return None;
    }
    let mut at = i + 1;
    while at < bytes.len() && bytes[at] != b'\n' {
        if quote == b'"' && bytes[at] == b'\\' {
            at += 2;
        } else if bytes[at] == quote {
            return Some(at + 1);
        } else {
            at += 1;
        }
    }
    None
}

fn value_end(bytes: &[u8], mut i: usize) -> Option<usize> {
    let mut depth: i32 = 0;
    let mut last = i;
    while i < bytes.len() {
        let c = bytes[i];
        if c == b'"' || c == b'\'' {
            i = string_end(bytes, i)?;
            last = i;
        } else if c == b'#' || c == b'\n' || c == b'\r' {
            if depth == 0 {
                return Some(last);
            }
            if c == b'#' {
                let rel = bytes[i..].iter().position(|&b| b == b'\n')?;
                i += rel;
            } else {
                i += 1;
            }
        } else if c == b' ' || c == b'\t' {
            i += 1;
        } else {
            if c == b'[' || c == b'{' {
                depth += 1;
            } else if c == b']' || c == b'}' {
                depth -= 1;
            }
            i += 1;
            last = i;
        }
    }
    (depth == 0).then_some(last)
}

fn node_at<'a>(root: &'a toml::Table, path: &[String]) -> Option<&'a toml::Value> {
    let (first, rest) = path.split_first()?;
    let mut node = root.get(first)?;
    for segment in rest {
        node = node.as_table()?.get(segment)?;
    }
    Some(node)
}

struct TomlEntry {
    path: Vec<String>,
    line_begin: usize,
    value_begin: usize,
    value_end: usize,
    line_end: usize,
}

struct TomlTableSpan {
    path: Vec<String>,
    is_array_item: bool,
    header_begin: usize,
    header_end: usize,
    end: usize,
}

struct TomlLayout {
    entries: Vec<TomlEntry>,
    tables: Vec<TomlTableSpan>,
}

impl TomlLayout {
    fn find_table(&self, path: &[String]) -> Option<&TomlTableSpan> {
        let mut tables = self.tables.iter().filter(|table| !table.is_array_item);
        tables.find(|table| table.path == path)
    }

    /// The text of all `[[path]]` sections, when nothing else is between them.
    fn array_of_tables(&self, path: &[String]) -> Option<Range<usize>> {
        let is_first = |t: &TomlTableSpan| t.is_array_item && t.path == path;
        let first = self.tables.iter().position(is_first)?;
        let is_part = |table: &&TomlTableSpan| table.path.starts_with(path);
        let last = self.tables[first..].iter().take_while(is_part).last()?;
        Some(self.tables[first].header_begin..last.end)
    }
}

fn scan_toml(text: &str) -> Option<TomlLayout> {
    let bytes = text.as_bytes();
    let mut layout = TomlLayout {
        entries: Vec::new(),
        tables: vec![TomlTableSpan {
            path: Vec::new(),
            is_array_item: false,
            header_begin: 0,
            header_end: 0,
            end: 0,
        }],
    };
    let mut i = 0usize;
    while i < bytes.len() {
        let line_begin = i;
        i = skip_blank(bytes, i);
        if i >= bytes.len() {
            break;
        }
        if bytes[i] == b'\n' || bytes[i] == b'\r' || bytes[i] == b'#' {
            i = after_line(bytes, i);
            continue;
        }
        let mut key = Vec::new();
        if bytes[i] == b'[' {
            let is_array = text[i..].starts_with("[[");
            let close = if is_array { "]]" } else { "]" };
            i = read_key(text, i + close.len(), &mut key)?;
            if !text[i..].starts_with(close) {
                return None;
            }
            i = after_line(bytes, i);
            layout.tables.push(TomlTableSpan {
                path: key,
                is_array_item: is_array,
                header_begin: line_begin,
                header_end: i,
                end: i,
            });
            continue;
        }
        i = read_key(text, i, &mut key)?;
        if i >= bytes.len() || bytes[i] != b'=' {
            return None;
        }
        let value_begin = skip_blank(bytes, i + 1);
        let end = value_end(bytes, value_begin)?;
        if end == value_begin {
            return None;
        }
        i = after_line(bytes, end);
        let owner = layout.tables.last_mut()?;
        owner.end = i;
        if owner.is_array_item {
            continue;
        }
        let mut path = owner.path.clone();
        path.extend(key);
        layout.entries.push(TomlEntry {
            path,
            line_begin,
            value_begin,
            value_end: end,
            line_end: i,
        });
    }
    Some(layout)
}

fn patch_line(text: &str, path: &[String], value: Option<&toml::Value>) -> Option<String> {
    let (key, parent) = path.split_last()?;
    let layout = scan_toml(text)?;
    let formatted = value.map(format_toml_value);
    let newline = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut out = text.to_owned();
    if let Some(entry) = layout.entries.iter().find(|e| e.path == path) {
        if let Some(val) = &formatted {
            out.replace_range(entry.value_begin..entry.value_end, val);
        } else {
            out.replace_range(entry.line_begin..entry.line_end, "");
        }
    } else if let Some(val) = &formatted {
        let line = format!("{} = {val}{newline}", format_key_segment(key));
        if let Some(table) = layout.find_table(parent) {
            let ended = table.end == 0 || text[..table.end].ends_with('\n');
            let insertion = if ended {
                line
            } else {
                format!("{newline}{line}")
            };
            out.insert_str(table.end, &insertion);
        } else {
            if !out.is_empty() && !out.ends_with('\n') {
                out.push_str(newline);
            }
            if !out.is_empty() {
                out.push_str(newline);
            }
            out.push('[');
            out.push_str(&format_key_path(parent));
            out.push(']');
            out.push_str(newline);
            out.push_str(&line);
        }
    }
    let parsed: toml::Table = out.parse().ok()?;
    (node_at(&parsed, path).map(format_toml_value) == formatted).then_some(out)
}

pub(crate) fn path_of(id: &str) -> Vec<String> {
    id_segments(id).into_iter().map(str::to_owned).collect()
}

/// Returns `text` with the dotted `id` set to `value`, or removed when `None`; every other byte
/// stays, comments included. Returns `None` when the file's layout cannot take the change in place.
pub fn patch_toml_setting(text: &str, id: &str, value: Option<&SettingValue>) -> Option<String> {
    patch_toml_node(text, id, value.map(toml_from_setting).as_ref())
}

/// [`patch_toml_setting`] for any TOML value, such as an inline table.
pub fn patch_toml_node(text: &str, id: &str, value: Option<&toml::Value>) -> Option<String> {
    patch_toml_path(text, &path_of(id), value)
}

/// [`patch_toml_node`] with the key given segment by segment, for keys containing dots.
pub fn patch_toml_path(text: &str, path: &[String], value: Option<&toml::Value>) -> Option<String> {
    patch_line(text, path, value)
        .or_else(|| patch_inside_inline_table(text, path, value))
        .or_else(|| patch_section(text, path, value))
}

/// [`patch_toml_path`] that changes nothing but the value: `None` when a comment or another key
/// would go away with it. The comment behind a removed key stays.
pub fn patch_toml_value_only(
    text: &str,
    path: &[String],
    value: Option<&toml::Value>,
) -> Option<String> {
    let layout = scan_toml(text)?;
    let patched = match layout.entries.iter().find(|entry| entry.path == path) {
        Some(entry) if has_comment(&text[entry.value_begin..entry.value_end]) => return None,
        Some(entry) if value.is_none() => {
            let behind = text[entry.value_end..entry.line_end].trim_start_matches([' ', '\t']);
            let end = if behind.starts_with('#') {
                entry.line_end - behind.len()
            } else {
                entry.line_end
            };
            let mut out = text.to_owned();
            out.replace_range(entry.line_begin..end, "");
            out
        }
        _ => patch_line(text, path, value)
            .or_else(|| patch_array_of_tables(text, path, value))
            .or_else(|| patch_inside_inline_table(text, path, value))?,
    };
    if value.is_none() && node_at(&patched.parse().ok()?, path).is_some() {
        return None;
    }
    let mut wanted: toml::Table = text.parse().ok()?;
    let parts: Vec<&str> = path.iter().map(String::as_str).collect();
    match value {
        Some(value) => set_toml_at(&mut wanted, &parts, value)?,
        None => {
            erase_toml_parts(&mut wanted, &parts);
        }
    }
    let mut now: toml::Table = patched.parse().ok()?;
    if value.is_none() {
        erase_toml_parts(&mut now, &parts);
    }
    (now == wanted).then_some(patched)
}

/// Turns the keys of the table at `place` from `old` into `new`, each with
/// [`patch_toml_value_only`].
pub fn patch_toml_keys(
    text: &str,
    place: &[String],
    old: &toml::Table,
    new: &toml::Table,
) -> Option<String> {
    let keys: BTreeSet<&String> = old.keys().chain(new.keys()).collect();
    let mut changed = keys
        .into_iter()
        .filter(|key| old.get(*key) != new.get(*key));
    changed.try_fold(text.to_owned(), |text, key| {
        let path = [place, std::slice::from_ref(key)].concat();
        patch_toml_value_only(&text, &path, new.get(key))
    })
}

fn patch_array_of_tables(
    text: &str,
    path: &[String],
    value: Option<&toml::Value>,
) -> Option<String> {
    let place = scan_toml(text)?.array_of_tables(path)?;
    let above = text[..place.start].lines().last().unwrap_or_default();
    if above.trim_start().starts_with('#') || has_comment(&text[place.clone()]) {
        return None;
    }
    let mut out = text.to_owned();
    match value {
        Some(toml::Value::Array(items)) if value.is_some_and(is_array_of_tables) => {
            let mut sections = String::new();
            write_array_of_tables(items, path, &mut sections);
            out.replace_range(place, &sections);
            Some(out)
        }
        _ => {
            out.replace_range(place, "");
            patch_line(&out, path, value)
        }
    }
}

fn has_comment(value: &str) -> bool {
    let bytes = value.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        i = match bytes[i] {
            b'#' => return true,
            b'"' | b'\'' => string_end(bytes, i).unwrap_or(bytes.len()),
            _ => i + 1,
        };
    }
    false
}

/// Returns the file `text` with `path` set to `value`, or removed when `None`. Changes it in place
/// when the layout allows, else writes it again without its comments. Returns `None` when the file
/// can't be read, or when another value stands where `path` needs a table.
pub fn edit_toml_file(
    text: &str,
    version: i64,
    path: &[String],
    value: Option<&toml::Value>,
) -> Option<String> {
    if let Some(patched) = patch_toml_path(text, path, value) {
        return Some(patched);
    }
    let mut table = parse_toml_file(text, version).ok()?;
    let parts: Vec<&str> = path.iter().map(String::as_str).collect();
    match value {
        Some(value) => set_toml_at(&mut table, &parts, value)?,
        None => {
            erase_toml_parts(&mut table, &parts);
        }
    }
    Some(format_toml_file(&table, version))
}

fn patch_inside_inline_table(
    text: &str,
    path: &[String],
    value: Option<&toml::Value>,
) -> Option<String> {
    let layout = scan_toml(text)?;
    let entry = layout
        .entries
        .iter()
        .find(|e| e.path.len() < path.len() && path.starts_with(&e.path))?;
    let parsed: toml::Table = text.parse().ok()?;
    let mut inline = node_at(&parsed, &entry.path)?.as_table()?.clone();
    let inner: Vec<&str> = path[entry.path.len()..]
        .iter()
        .map(String::as_str)
        .collect();
    match value {
        Some(value) => set_toml_at(&mut inline, &inner, value)?,
        None => {
            erase_toml_parts(&mut inline, &inner);
        }
    }
    let inline = (!inline.is_empty()).then_some(toml::Value::Table(inline));
    patch_line(text, &entry.path, inline.as_ref())
}

fn patch_section(text: &str, path: &[String], value: Option<&toml::Value>) -> Option<String> {
    let parsed: toml::Table = text.parse().ok()?;
    let current = node_at(&parsed, path)?.as_table()?;
    let Some(value) = value else {
        return remove_section(text, path);
    };
    patch_section_keys(text, path, current, value.as_table()?)
        .or_else(|| patch_line(&remove_section(text, path)?, path, Some(value)))
}

fn patch_section_keys(
    text: &str,
    path: &[String],
    current: &toml::Table,
    wanted: &toml::Table,
) -> Option<String> {
    let mut out = text.to_owned();
    let keys: BTreeSet<&String> = current.keys().chain(wanted.keys()).collect();
    for key in keys {
        if current.get(key) != wanted.get(key) {
            let mut child = path.to_vec();
            child.push(key.clone());
            out = patch_toml_path(&out, &child, wanted.get(key))?;
        }
    }
    let parsed: toml::Table = out.parse().ok()?;
    (node_at(&parsed, path)?.as_table()? == wanted).then_some(out)
}

fn remove_section(text: &str, path: &[String]) -> Option<String> {
    let layout = scan_toml(text)?;
    let headers = layout
        .tables
        .iter()
        .filter(|t| !t.is_array_item && t.path.starts_with(path))
        .map(|t| t.header_begin..t.header_end);
    let lines = layout
        .entries
        .iter()
        .filter(|e| e.path.starts_with(path))
        .map(|e| e.line_begin..e.line_end);
    let mut removed: Vec<_> = headers.chain(lines).collect();
    removed.sort_by_key(|range| range.start);
    let mut out = text.to_owned();
    for range in removed.into_iter().rev() {
        out.replace_range(range, "");
    }
    let parsed: toml::Table = out.parse().ok()?;
    node_at(&parsed, path).is_none().then_some(out)
}
