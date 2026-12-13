use std::collections::BTreeMap;

use hikari_hotkeys::hotkey_alias_of;

use crate::tables::config_alias_of;

const CRASH_MARKER: &str = "___Program Crashed___";
const CONVERTER_PROGNAME: &str = "HikariSub";

/// One parsed record from a legacy `Config.txt` or `AudioConfig.txt` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigRecord {
    pub line: usize,
    pub label: String,
    pub value: String,
    pub renamed_from: String,
}

/// Parsed contents of a legacy `Config.txt` or `AudioConfig.txt` file.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ConfigFile {
    pub header: String,
    pub converted: bool,
    pub crashed: bool,
    pub count: usize,
    pub records: Vec<ConfigRecord>,
    pub unterminated_block: String,
}

/// How empty lines inside a legacy `{ ... }` brace table are handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TableMode {
    Strtok,
    ReturnEmptyAll,
}

fn is_ascii_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0B | 0x0C | b'\r')
}

pub(crate) fn trim_left(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut start = 0;
    while start < bytes.len() && is_ascii_space(bytes[start]) {
        start += 1;
    }
    &s[start..]
}

pub(crate) fn trim_right(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut end = bytes.len();
    while end > 0 && is_ascii_space(bytes[end - 1]) {
        end -= 1;
    }
    &s[..end]
}

pub(crate) fn trim_ascii(s: &str) -> &str {
    trim_right(trim_left(s))
}

pub(crate) fn before_first(s: &str, ch: char) -> &str {
    match s.find(ch) {
        Some(idx) => &s[..idx],
        None => s,
    }
}

pub(crate) fn after_first(s: &str, ch: char) -> &str {
    match s.find(ch) {
        Some(idx) => &s[idx + ch.len_utf8()..],
        None => "",
    }
}

fn char_mid(s: &str, first: usize, count: Option<usize>) -> &str {
    let start_byte = if first == 0 {
        0
    } else {
        match s.char_indices().nth(first) {
            Some((idx, _)) => idx,
            None => return "",
        }
    };
    let rest = &s[start_byte..];
    match count {
        None => rest,
        Some(0) => "",
        Some(n) => match rest.char_indices().nth(n) {
            Some((end_byte, _)) => &rest[..end_byte],
            None => rest,
        },
    }
}

fn strtok_lines(text: &str, first_line: usize) -> Vec<(usize, String)> {
    let mut out = Vec::new();
    for (line, piece) in (first_line..).zip(text.split('\n')) {
        if !piece.is_empty() {
            out.push((line, piece.to_owned()));
        }
    }
    out
}

fn is_semver(version: &str) -> bool {
    let core = version.split(['-', '+']).next().unwrap_or("");
    let mut parts = core.split('.');
    let Some(major) = parts.next() else {
        return false;
    };
    let Some(minor) = parts.next() else {
        return false;
    };
    let Some(patch) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    let valid_part = |p: &str| {
        !p.is_empty()
            && p.bytes().all(|b| b.is_ascii_digit())
            && (p.len() == 1 || !p.starts_with('0'))
    };
    valid_part(major) && valid_part(minor) && valid_part(patch)
}

/// Returns `true` when `header` belongs to a pre-0.9 build requiring `ConfigConverter` renames.
pub fn config_needs_conversion(header: &str) -> bool {
    let version = before_first(after_first(header, 'v'), ' ');
    if is_semver(version) {
        return false;
    }
    let parts: Vec<&str> = if version.is_empty() {
        Vec::new()
    } else {
        version.split('.').collect()
    };
    if parts.len() != 4 {
        return true;
    }
    let last = trim_left(parts[3]);
    let digits = last.strip_prefix('+').unwrap_or(last);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    match digits.parse::<i64>() {
        Ok(build) => build < 1142,
        Err(_) => true,
    }
}

fn convert_config_line(token: String) -> (String, String) {
    let key = before_first(&token, '=').to_owned();
    let Some(alias) = config_alias_of(&key) else {
        return (token, String::new());
    };
    if token.starts_with("ToolbarIDs") {
        let vals = after_first(&token, '=').replace('|', "\n");
        let mut out = format!("{}={{\n", alias.to);
        for (_, id) in strtok_lines(&vals, 1) {
            let mapped = hotkey_alias_of(&id).unwrap_or(id.as_str());
            out.push('\t');
            out.push_str(mapped);
            out.push('\n');
        }
        out.push('}');
        return (out, key);
    }
    let mut converted = format!("{}{}", alias.to, &token[key.len()..]);
    if !alias.delimiter.is_empty() {
        if let Some(eq) = converted.find('=') {
            converted.replace_range(eq..eq + 1, "={\n\t");
        }
        converted = format!("{}\n}}", converted.replace(alias.delimiter, "\n\t"));
    }
    (converted, key)
}

/// Applies pre-0.9 `ConfigConverter` renames to `text`, writing `[progname]` as the header.
pub fn convert_config_text(
    text: &str,
    progname: &str,
    mut renames: Option<&mut BTreeMap<usize, String>>,
) -> String {
    let mut result = format!("[{progname}]\r\n");
    let mut out_line = 2usize;
    for (_, line) in strtok_lines(text, 1) {
        let (converted, from) = convert_config_line(line);
        if let Some(map) = renames.as_deref_mut()
            && !from.is_empty()
        {
            map.insert(out_line, from);
        }
        out_line += converted.bytes().filter(|&b| b == b'\n').count() + 1;
        result.push_str(&converted);
        result.push('\n');
    }
    result
}

/// Parses a legacy `Config.txt` or `AudioConfig.txt` body as legacy `SetRawOptions` did.
pub fn read_config_file(text: &str) -> ConfigFile {
    let mut file = ConfigFile::default();
    let mut txt = text.to_owned();
    file.header = char_mid(before_first(&txt, ']'), 1, None).to_owned();
    if txt.ends_with(CRASH_MARKER) {
        txt.truncate(txt.len() - CRASH_MARKER.len());
        file.crashed = true;
    }
    let body = after_first(&txt, '\n').to_owned();

    struct Piece {
        line: usize,
        text: String,
        renamed_from: String,
        converter_header: bool,
    }
    let mut pieces = Vec::new();
    if config_needs_conversion(&file.header) {
        file.converted = true;
        pieces.push(Piece {
            line: 1,
            text: format!("[{CONVERTER_PROGNAME}]\r"),
            renamed_from: String::new(),
            converter_header: true,
        });
        for (line_no, token_text) in strtok_lines(&body, 2) {
            let (converted, from) = convert_config_line(token_text);
            for (_, sub) in strtok_lines(&converted, line_no) {
                pieces.push(Piece {
                    line: line_no,
                    text: sub,
                    renamed_from: from.clone(),
                    converter_header: false,
                });
            }
        }
    } else {
        for (line_no, token_text) in strtok_lines(&body, 2) {
            pieces.push(Piece {
                line: line_no,
                text: token_text,
                renamed_from: String::new(),
                converter_header: false,
            });
        }
    }

    let mut push_record = |line_text: &str, line_no: usize, from: &str| {
        file.records.push(ConfigRecord {
            line: line_no,
            label: trim_right(before_first(line_text, '=')).to_owned(),
            value: after_first(line_text, '=').to_owned(),
            renamed_from: from.to_owned(),
        });
    };

    let mut in_block = false;
    let mut text_block = String::new();
    let mut block_line = 0usize;
    let mut block_from = String::new();
    for piece in pieces {
        if piece.text.ends_with('{') {
            if !in_block {
                block_line = piece.line;
                block_from = piece.renamed_from;
            }
            in_block = true;
            text_block.push_str(&piece.text);
            text_block.push('\n');
            continue;
        }
        if in_block {
            if piece.text == "}" {
                text_block.push('}');
                in_block = false;
                push_record(&text_block, block_line, &block_from);
                text_block.clear();
                file.count += 1;
            } else {
                text_block.push_str(&piece.text);
                text_block.push('\n');
            }
            continue;
        }
        let trimmed = trim_ascii(&piece.text);
        if !trimmed.is_empty() {
            file.count += 1;
            if !piece.converter_header {
                push_record(trimmed, piece.line, &piece.renamed_from);
            }
        }
    }
    if in_block {
        file.unterminated_block = text_block;
    }
    file
}

/// Splits a legacy `{\n\t...\n}` brace table into entries, stripping each entry's leading character.
pub fn legacy_table(value: &str, mode: TableMode) -> Vec<String> {
    let mut out = Vec::new();
    let length = value.chars().count();
    if length <= 4 {
        return out;
    }
    let body = char_mid(value, 2, Some(length - 4));
    if mode == TableMode::ReturnEmptyAll && body.is_empty() {
        return out;
    }
    for token in body.split('\n') {
        if mode == TableMode::ReturnEmptyAll || !token.is_empty() {
            out.push(char_mid(token, 1, None).to_owned());
        }
    }
    out
}
