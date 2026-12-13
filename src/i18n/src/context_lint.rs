use std::collections::{BTreeMap, BTreeSet};

/// One message extracted from a translation catalogue for context validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedMessage {
    pub source: String,
    pub locations: Vec<(String, usize)>,
}

/// One context group in an extracted translation catalogue.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExtractedContext {
    pub name: String,
    pub messages: Vec<ExtractedMessage>,
}

/// One source file path and contents passed to [`lint_contexts`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SourceSnippet {
    pub path: String,
    pub content: String,
}

fn is_ident_char(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_'
}

fn line_at(src: &[u8], pos: usize) -> usize {
    let end = pos.min(src.len());
    src[..end].iter().filter(|&&b| b == b'\n').count() + 1
}

fn mask_code(src: &str, is_cpp: bool) -> Vec<u8> {
    let bytes = src.as_bytes();
    let mut out = bytes.to_vec();
    let len = bytes.len();
    let mut i = 0usize;
    while i < len {
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'/' {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            while i < len && bytes[i] != b'\n' {
                out[i] = b' ';
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'/' && i + 1 < len && bytes[i + 1] == b'*' {
            out[i] = b' ';
            out[i + 1] = b' ';
            i += 2;
            while i < len {
                if bytes[i] == b'*' && i + 1 < len && bytes[i + 1] == b'/' {
                    out[i] = b' ';
                    out[i + 1] = b' ';
                    i += 2;
                    break;
                }
                if bytes[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
            }
            continue;
        }
        if is_cpp && bytes[i] == b'R' && i + 1 < len && bytes[i + 1] == b'"' {
            let prev_ident = i > 0 && is_ident_char(bytes[i - 1]);
            if !prev_ident {
                let delim_start = i + 2;
                let mut d = delim_start;
                while d < len && bytes[d] != b'(' && bytes[d] != b'\n' && d - delim_start <= 16 {
                    d += 1;
                }
                if d < len && bytes[d] == b'(' {
                    let delim = &bytes[delim_start..d];
                    let mut end_marker = Vec::with_capacity(delim.len() + 2);
                    end_marker.push(b')');
                    end_marker.extend_from_slice(delim);
                    end_marker.push(b'"');
                    let body_start = d + 1;
                    let mut j = body_start;
                    let mut found_end = len;
                    while j + end_marker.len() <= len {
                        if &bytes[j..j + end_marker.len()] == end_marker.as_slice() {
                            found_end = j + end_marker.len();
                            break;
                        }
                        j += 1;
                    }
                    for slot in &mut out[i..found_end] {
                        if *slot != b'\n' {
                            *slot = b' ';
                        }
                    }
                    i = found_end;
                    continue;
                }
            }
        }
        if bytes[i] == b'"' {
            out[i] = b' ';
            i += 1;
            while i < len {
                if bytes[i] == b'\\' && i + 1 < len {
                    if out[i] != b'\n' {
                        out[i] = b' ';
                    }
                    if out[i + 1] != b'\n' {
                        out[i + 1] = b' ';
                    }
                    i += 2;
                    continue;
                }
                let ch = bytes[i];
                if out[i] != b'\n' {
                    out[i] = b' ';
                }
                i += 1;
                if ch == b'"' {
                    break;
                }
            }
            continue;
        }
        if bytes[i] == b'\'' {
            let is_digit_sep = is_cpp
                && i > 0
                && i + 1 < len
                && bytes[i - 1].is_ascii_hexdigit()
                && bytes[i + 1].is_ascii_hexdigit();
            if !is_digit_sep {
                out[i] = b' ';
                i += 1;
                while i < len {
                    if bytes[i] == b'\\' && i + 1 < len {
                        if out[i] != b'\n' {
                            out[i] = b' ';
                        }
                        if out[i + 1] != b'\n' {
                            out[i + 1] = b' ';
                        }
                        i += 2;
                        continue;
                    }
                    let ch = bytes[i];
                    if out[i] != b'\n' {
                        out[i] = b' ';
                    }
                    i += 1;
                    if ch == b'\'' {
                        break;
                    }
                }
                continue;
            }
        }
        i += 1;
    }
    out
}

fn skip_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && bytes[i].is_ascii_whitespace() {
        i += 1;
    }
    i
}

fn parse_string_literal(bytes: &[u8], start: usize) -> Option<(String, usize)> {
    let i = skip_ws(bytes, start);
    if i >= bytes.len() || bytes[i] != b'"' {
        return None;
    }
    let mut j = i + 1;
    let mut text = Vec::new();
    while j < bytes.len() {
        if bytes[j] == b'\\' && j + 1 < bytes.len() {
            text.push(bytes[j + 1]);
            j += 2;
            continue;
        }
        if bytes[j] == b'"' {
            let s = String::from_utf8_lossy(&text).into_owned();
            return Some((s, j + 1));
        }
        text.push(bytes[j]);
        j += 1;
    }
    None
}

fn parse_second_arg_is_literal(bytes: &[u8], after_first: usize) -> bool {
    let i = skip_ws(bytes, after_first);
    if i >= bytes.len() || bytes[i] != b',' {
        return false;
    }
    let mut pos = skip_ws(bytes, i + 1);
    let Some((_, next)) = parse_string_literal(bytes, pos) else {
        return false;
    };
    pos = skip_ws(bytes, next);
    while let Some((_, more)) = parse_string_literal(bytes, pos) {
        pos = skip_ws(bytes, more);
    }
    pos < bytes.len() && matches!(bytes[pos], b',' | b')')
}

fn find_call_positions(masked: &[u8], ident: &[u8]) -> Vec<usize> {
    let mut out = Vec::new();
    if ident.is_empty() || masked.len() < ident.len() {
        return out;
    }
    let mut i = 0usize;
    while i + ident.len() <= masked.len() {
        if &masked[i..i + ident.len()] == ident {
            let before_ok = i == 0 || !is_ident_char(masked[i - 1]);
            let after_ws = skip_ws(masked, i + ident.len());
            let after_ok = after_ws < masked.len() && masked[after_ws] == b'(';
            if before_ok && after_ok {
                out.push(i);
            }
            i += ident.len();
        } else {
            i += 1;
        }
    }
    out
}

fn lint_qml(
    registry: &BTreeMap<String, String>,
    path: &str,
    src: &str,
    problems: &mut Vec<String>,
) {
    let bytes = src.as_bytes();
    let masked = mask_code(src, false);

    let mut marked_contexts = BTreeSet::new();
    for pos in find_call_positions(&masked, b"qsTranslateNoOp") {
        let paren = skip_ws(bytes, pos + b"qsTranslateNoOp".len());
        if let Some((ctx, _)) = parse_string_literal(bytes, paren + 1) {
            marked_contexts.insert(ctx);
        }
    }

    let mut line_start = 0usize;
    for (idx, raw_line) in src.split_inclusive('\n').enumerate() {
        let line = raw_line.trim_end_matches(['\r', '\n']);
        let masked_line = String::from_utf8_lossy(
            &masked[line_start..(line_start + line.len()).min(masked.len())],
        );
        if let Some(col) = masked_line.find("pragma Translator:") {
            let after = line_start + col + "pragma Translator:".len();
            if let Some((ctx, _)) = parse_string_literal(bytes, after)
                && !registry.contains_key(&ctx)
            {
                problems.push(format!(
                    "{path}:{}: pragma Translator names the unregistered context \"{ctx}\"",
                    idx + 1
                ));
            }
        }
        line_start = (line_start + raw_line.len()).min(bytes.len());
    }

    for pos in find_call_positions(&masked, b"qsTranslate") {
        let paren = skip_ws(bytes, pos + b"qsTranslate".len());
        let line = line_at(bytes, pos);
        if let Some((ctx, after_ctx)) = parse_string_literal(bytes, paren + 1) {
            if !registry.contains_key(&ctx) {
                problems.push(format!(
                    "{path}:{line}: qsTranslate names the unregistered context \"{ctx}\""
                ));
            }
            if !parse_second_arg_is_literal(bytes, after_ctx) && !marked_contexts.contains(&ctx) {
                problems.push(format!(
                    "{path}:{line}: qsTranslate looks up a computed text in \"{ctx}\""
                ));
            }
        }
    }
}

fn lint_cpp(
    registry: &BTreeMap<String, String>,
    path: &str,
    src: &str,
    problems: &mut Vec<String>,
) {
    let bytes = src.as_bytes();
    let masked = mask_code(src, true);

    let mut marked_contexts = BTreeSet::new();
    for pos in find_call_positions(&masked, b"QT_TRANSLATE_NOOP") {
        let paren = skip_ws(bytes, pos + b"QT_TRANSLATE_NOOP".len());
        if let Some((ctx, _)) = parse_string_literal(bytes, paren + 1) {
            if !registry.contains_key(&ctx) {
                let line = line_at(bytes, pos);
                problems.push(format!(
                    "{path}:{line}: QT_TRANSLATE_NOOP names the unregistered context \"{ctx}\""
                ));
            }
            marked_contexts.insert(ctx);
        }
    }

    for pos in find_call_positions(&masked, b"tr") {
        let line = line_at(bytes, pos);
        problems.push(format!(
            "{path}:{line}: tr() uses an implicit class context"
        ));
    }

    for pos in find_call_positions(&masked, b"QT_TR_NOOP") {
        let line = line_at(bytes, pos);
        problems.push(format!(
            "{path}:{line}: QT_TR_NOOP() uses an implicit class context"
        ));
    }

    for pos in find_call_positions(&masked, b"translate") {
        let paren = skip_ws(bytes, pos + b"translate".len());
        let line = line_at(bytes, pos);
        if let Some((ctx, after_ctx)) = parse_string_literal(bytes, paren + 1) {
            if !registry.contains_key(&ctx) {
                problems.push(format!(
                    "{path}:{line}: translate names the unregistered context \"{ctx}\""
                ));
            }
            if !parse_second_arg_is_literal(bytes, after_ctx) && !marked_contexts.contains(&ctx) {
                problems.push(format!(
                    "{path}:{line}: translate looks up a computed text in \"{ctx}\""
                ));
            }
        }
    }
}

/// Validates extracted message contexts and source-file translation calls against `registry`.
pub fn lint_contexts(
    registry: &BTreeMap<String, String>,
    extracted: &[ExtractedContext],
    sources: &[SourceSnippet],
) -> Vec<String> {
    let mut problems = Vec::new();
    for ctx in extracted {
        if registry.contains_key(&ctx.name) {
            continue;
        }
        for msg in &ctx.messages {
            if let Some((file, line)) = msg.locations.first() {
                problems.push(format!("{file}:{line}: {} \"{}\"", ctx.name, msg.source));
            } else {
                problems.push(format!("{} \"{}\"", ctx.name, msg.source));
            }
        }
    }
    for source in sources {
        if source.path.ends_with(".qml") {
            lint_qml(registry, &source.path, &source.content, &mut problems);
        } else {
            lint_cpp(registry, &source.path, &source.content, &mut problems);
        }
    }
    problems
}
