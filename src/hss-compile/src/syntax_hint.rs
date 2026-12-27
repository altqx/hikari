use hikari_hss::{HssDiagnosticKind, Problem, ProblemKind};

/// Inspects the 1-based `line` and surrounding block in `source` to return a specific English hint
/// for a `.hss` syntax error, or `None` when no known pattern matches.
pub fn syntax_error_hint(source: &[u8], line: usize, excerpt: &str) -> Option<String> {
    if line == 0 {
        return None;
    }
    let text = utf8_without_bom(source);
    let lines: Vec<&str> = text.map(|s| s.lines().collect()).unwrap_or_default();
    let idx = line - 1;
    let raw_line = lines.get(idx).copied().unwrap_or(excerpt);
    if raw_line.is_empty() {
        return None;
    }

    let context = enclosing_context(&lines, idx);

    if let EnclosingContext::Named {
        kind: "karaoke",
        head_idx,
    } = context
        && idx > head_idx
        && let Some(hint) = karaoke_hint(&lines, head_idx, idx, raw_line)
    {
        return Some(hint.to_owned());
    }

    if raw_line.starts_with('[') || raw_line.starts_with('@') {
        return block_header_hint(raw_line, context, idx);
    }

    if raw_line == ">" || raw_line.starts_with("> ") {
        return match context {
            EnclosingContext::Line { .. }
            | EnclosingContext::Named { kind: "note", .. } => None,
            EnclosingContext::TopLevel { .. } | EnclosingContext::FileHeader => Some(
                "Unexpected '>' text line outside a block; start a '@<id> <start> <end>' or '[note <id>]' block first."
                    .to_owned(),
            ),
            EnclosingContext::Named { .. } => Some(
                "Text lines starting with '>' are only allowed in '@<id>' line blocks and '[note]' blocks."
                    .to_owned(),
            ),
        };
    }

    if raw_line.starts_with("~ ") || raw_line == "/" {
        return Some(
            "Karaoke syllable '~' and word break '/' lines are only allowed inside [karaoke] blocks."
                .to_owned(),
        );
    }

    if raw_line.starts_with('\t') {
        return Some(
            "Tabs are not allowed for indentation; use two spaces for multi-line field bodies or karaoke syllable details."
                .to_owned(),
        );
    }
    if raw_line.starts_with(' ') {
        return match context {
            EnclosingContext::TopLevel { .. } | EnclosingContext::FileHeader => {
                Some("Unexpected indentation outside a block or multi-line field body.".to_owned())
            }
            EnclosingContext::Line { .. } | EnclosingContext::Named { .. } => Some(
                "Unexpected indentation; indent by two spaces only for multi-line field bodies (after 'key:') or karaoke syllable details."
                    .to_owned(),
            ),
        };
    }

    if let EnclosingContext::TopLevel { has_prior_block } = context {
        if let Some((key, _)) = split_field_line(raw_line)
            && is_valid_key(key)
            && has_prior_block
        {
            return Some(
                "Unexpected field line outside a block; remove the blank line above or start a block header first."
                    .to_owned(),
            );
        }
        if !raw_line.contains(':') && has_prior_block {
            return Some(
                "Unexpected line outside a block; expected a '@<id> <start> <end>' or '[kind ...]' block header."
                    .to_owned(),
            );
        }
    }

    if let Some((key, after)) = raw_line.split_once(':') {
        if !is_valid_key(key) {
            return Some(
                "Invalid field key; keys must start with a lowercase letter and contain only lowercase letters, digits, or '-' (expected 'key: value')."
                    .to_owned(),
            );
        }
        if !after.is_empty() && !after.starts_with(' ') {
            return Some(
                "Missing space after ':' on field line; expected 'key: value'.".to_owned(),
            );
        }
        return None;
    }

    if raw_line.starts_with('>') {
        return Some("Expected '> <text>' with a space after '>' for text lines.".to_owned());
    }

    let first_token = raw_line.split_whitespace().next().unwrap_or("");
    if first_token
        .as_bytes()
        .first()
        .is_some_and(u8::is_ascii_alphabetic)
        && first_token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_' || b == b'.')
    {
        return Some("Missing ':' on field line; expected 'key: value'.".to_owned());
    }

    None
}

/// Returns `(code, english_message, optional_hint)` for `problem`, inspecting `source` when
/// `problem.kind` is `HssDiagnosticKind::SyntaxError`.
pub fn describe_problem_with_hint(
    problem: &Problem,
    source: Option<&[u8]>,
) -> (&'static str, String, Option<String>) {
    let (code, message) = hikari_hss::describe_problem(problem);
    let hint = match (&problem.kind, source) {
        (ProblemKind::Source(HssDiagnosticKind::SyntaxError), Some(bytes)) => {
            let excerpt = raw_source_line(bytes, problem.line).unwrap_or("");
            syntax_error_hint(bytes, problem.line, excerpt)
        }
        _ => None,
    };
    (code, message, hint)
}

/// Returns the trimmed 1-based source line from `source`, truncated to 120 characters if needed.
pub fn source_excerpt(source: &[u8], line: usize) -> Option<String> {
    let raw = raw_source_line(source, line)?;
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let mut chars = trimmed.chars();
    let excerpt: String = chars.by_ref().take(120).collect();
    if chars.next().is_some() {
        Some(format!("{excerpt}…"))
    } else {
        Some(excerpt)
    }
}

fn raw_source_line(source: &[u8], line: usize) -> Option<&str> {
    if line == 0 {
        return None;
    }
    utf8_without_bom(source)?.lines().nth(line - 1)
}

fn utf8_without_bom(source: &[u8]) -> Option<&str> {
    let rest = source.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(source);
    std::str::from_utf8(rest).ok()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum EnclosingContext<'a> {
    FileHeader,
    TopLevel { has_prior_block: bool },
    Line { head_idx: usize },
    Named { kind: &'a str, head_idx: usize },
}

fn enclosing_context<'a>(lines: &[&'a str], idx: usize) -> EnclosingContext<'a> {
    if idx >= lines.len() {
        return EnclosingContext::TopLevel {
            has_prior_block: false,
        };
    }
    let mut start = idx;
    while start > 0 {
        let prev = start - 1;
        if lines[prev].is_empty() {
            if blank_inside_multiline_body(lines, prev) {
                start = prev;
                continue;
            }
            break;
        }
        start = prev;
    }

    let head_idx = (start..=idx)
        .find(|&i| !lines[i].is_empty() && !lines[i].starts_with('#'))
        .unwrap_or(idx);

    if head_idx == 0 && lines[0].starts_with("HikariSub Source") && idx > 0 {
        return EnclosingContext::FileHeader;
    }

    if head_idx < idx {
        let head = lines[head_idx];
        if head.starts_with('@') {
            return EnclosingContext::Line { head_idx };
        }
        if let Some((kind, _, _)) = parse_named_head(head) {
            return EnclosingContext::Named { kind, head_idx };
        }
    }

    let has_prior_block = lines[..start]
        .iter()
        .any(|line| line.starts_with('@') || line.starts_with('['));
    EnclosingContext::TopLevel { has_prior_block }
}

fn blank_inside_multiline_body(lines: &[&str], blank_idx: usize) -> bool {
    let prev = (0..blank_idx).rev().find(|&i| !lines[i].is_empty());
    let next = (blank_idx + 1..lines.len()).find(|&i| !lines[i].is_empty());
    let (Some(prev), Some(next)) = (prev, next) else {
        return false;
    };
    if !lines[next].starts_with("  ") {
        return false;
    }
    lines[prev].starts_with("  ")
        || split_field_line(lines[prev]).is_some_and(|(k, v)| is_valid_key(k) && v.is_none())
}

fn karaoke_hint(
    lines: &[&str],
    head_idx: usize,
    idx: usize,
    raw_line: &str,
) -> Option<&'static str> {
    let trimmed = raw_line.trim_start();

    if trimmed.starts_with('+') {
        let mut saw_syllable = false;
        let mut saw_word_break = false;
        for &prev in lines[head_idx + 1..idx].iter().rev() {
            if prev.starts_with('#') {
                continue;
            }
            if prev == "/" {
                saw_word_break = true;
                break;
            }
            if prev.starts_with("  ") {
                continue;
            }
            if prev.starts_with("~ ") {
                saw_syllable = true;
            }
            break;
        }
        if saw_word_break || !saw_syllable {
            return Some(
                "Highlight '+' must immediately follow a '~' syllable before a '/' word break.",
            );
        }
        return Some("Expected '~ <ms> <text>' or '+ <ms>' inside [karaoke].");
    }

    if trimmed.starts_with('~') {
        return Some("Expected '~ <ms> <text>' or '+ <ms>' inside [karaoke].");
    }

    if trimmed.starts_with('/') {
        if raw_line == "/" {
            return Some("Word break '/' must follow a '~' syllable inside [karaoke].");
        }
        if trimmed == "/" {
            return Some("Word break '/' must not be indented inside [karaoke].");
        }
        return Some("Word break must be a standalone '/' line inside [karaoke].");
    }

    if raw_line.starts_with("  ") {
        for &prev in lines[head_idx + 1..idx].iter().rev() {
            if prev.starts_with('#') || prev.starts_with("  ") {
                continue;
            }
            if prev.starts_with("~ ") {
                return Some(
                    "Expected '  + <ms>' or '  key: value' under a '~' syllable inside [karaoke].",
                );
            }
            break;
        }
    }

    None
}

fn block_header_hint(raw_line: &str, context: EnclosingContext<'_>, idx: usize) -> Option<String> {
    let inside_other_block = matches!(
        context,
        EnclosingContext::Line { head_idx } | EnclosingContext::Named { head_idx, .. }
            if head_idx < idx
    );

    if raw_line.starts_with('@') {
        return Some(if inside_other_block {
            "Blocks must be separated by a blank line.".to_owned()
        } else {
            "Expected '@<id> <start> <end>' for a line block header.".to_owned()
        });
    }

    let rest = raw_line.strip_prefix('[')?;
    let Some(close) = rest.find(']') else {
        return Some("Unclosed '[' in block header; expected '[kind ...]'.".to_owned());
    };
    let inside = &rest[..close];
    let after = &rest[close + 1..];
    let (kind, label) = match inside.split_once(' ') {
        Some((k, l)) => (k, Some(l)),
        None => (inside, None),
    };
    if !is_valid_kind(kind) {
        return Some(
            "Invalid block header; block kind must start with a lowercase letter and use only lowercase letters, digits, or '-'."
                .to_owned(),
        );
    }
    if !after.is_empty() && !after.starts_with(' ') {
        return Some("Expected a space after ']' in block header.".to_owned());
    }
    if inside_other_block {
        return Some("Blocks must be separated by a blank line.".to_owned());
    }
    if matches!(kind, "style" | "mux-track" | "mux-attachment") && label.is_none_or(str::is_empty) {
        return Some(format!(
            "Block header '[{kind} ...]' requires a name inside the brackets."
        ));
    }
    if kind == "karaoke" {
        return Some(
            "Expected '[karaoke <id>] <start> <end>' with start and end timestamps.".to_owned(),
        );
    }
    None
}

fn parse_named_head(text: &str) -> Option<(&str, Option<&str>, Option<&str>)> {
    let rest = text.strip_prefix('[')?;
    let close = rest.find(']')?;
    let inside = &rest[..close];
    let after = &rest[close + 1..];
    let title = if after.is_empty() {
        None
    } else {
        Some(after.strip_prefix(' ')?)
    };
    let (kind, label) = match inside.split_once(' ') {
        Some((k, l)) => (k, Some(l)),
        None => (inside, None),
    };
    if !is_valid_kind(kind) {
        return None;
    }
    Some((kind, label, title))
}

fn is_valid_kind(s: &str) -> bool {
    let bytes = s.as_bytes();
    !bytes.is_empty()
        && bytes[0].is_ascii_lowercase()
        && bytes[1..]
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
}

fn is_valid_key(s: &str) -> bool {
    let (base, lang) = match s.split_once('.') {
        Some((b, l)) => (b, Some(l)),
        None => (s, None),
    };
    if !is_valid_kind(base) {
        return false;
    }
    if let Some(tag) = lang {
        let tb = tag.as_bytes();
        if tb.is_empty()
            || !tb[0].is_ascii_alphanumeric()
            || !tb.iter().all(|b| b.is_ascii_alphanumeric() || *b == b'-')
        {
            return false;
        }
    }
    true
}

fn split_field_line(text: &str) -> Option<(&str, Option<&str>)> {
    let colon = text.find(':')?;
    let key = &text[..colon];
    let after = &text[colon + 1..];
    if after.is_empty() {
        Some((key, None))
    } else if let Some(val) = after.strip_prefix(' ') {
        Some((key, Some(val)))
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::check_source;
    use hikari_hss::parse_hss;
    use std::path::Path;

    #[test]
    fn karaoke_highlight_after_word_break_gives_exact_hint_and_excerpt() {
        let source = b"\
HikariSub Source 1

[style Default]
font: 48 Arial

[karaoke cccccccc] 0:01.000 0:03.000
style: Default
~ 0 ka
/
  + 53
";
        let parsed = parse_hss(source);
        let diag = parsed
            .diagnostics
            .iter()
            .find(|d| d.kind == HssDiagnosticKind::SyntaxError)
            .expect("expected syntax error");
        assert_eq!(diag.pos.line, 10);

        let problem = Problem::in_file(Path::new("OP2v1.hss"), source, diag.clone());
        let (code, message, hint) = describe_problem_with_hint(&problem, Some(source));
        assert_eq!(code, "syntax_error");
        assert_eq!(message, "Syntax error in .hss source.");
        assert_eq!(
            hint.as_deref(),
            Some("Highlight '+' must immediately follow a '~' syllable before a '/' word break.")
        );
        assert_eq!(
            source_excerpt(source, diag.pos.line).as_deref(),
            Some("+ 53")
        );

        let report = check_source(source, Path::new("OP2v1.hss"), None);
        assert!(!report.valid);
        let check_diag = report
            .diagnostics
            .iter()
            .find(|d| d.code == "syntax_error")
            .expect("expected syntax_error diagnostic");
        assert!(check_diag.message.contains("Highlight '+'"));
        assert_eq!(check_diag.excerpt.as_deref(), Some("  + 53"));
    }

    #[test]
    fn syntax_error_hints_cover_karaoke_headers_fields_and_unknown_patterns() {
        let cases: &[(&str, &str, Option<&str>)] = &[
            (
                "highlight_without_syllable",
                "HikariSub Source 1\n\n[karaoke cccccccc] 0:01.000 0:02.000\nstyle: Default\n  + 53\n",
                Some(
                    "Highlight '+' must immediately follow a '~' syllable before a '/' word break.",
                ),
            ),
            (
                "malformed_syllable_and_unindented_highlight",
                "HikariSub Source 1\n\n[karaoke cccccccc] 0:01.000 0:02.000\nstyle: Default\n~50 ka\n",
                Some("Expected '~ <ms> <text>' or '+ <ms>' inside [karaoke]."),
            ),
            (
                "unindented_highlight_after_syllable",
                "HikariSub Source 1\n\n[karaoke cccccccc] 0:01.000 0:02.000\nstyle: Default\n~ 0 ka\n+ 53\n",
                Some("Expected '~ <ms> <text>' or '+ <ms>' inside [karaoke]."),
            ),
            (
                "unclosed_block_header",
                "HikariSub Source 1\n\n[style Default\nfont: 48 Arial\n",
                Some("Unclosed '[' in block header; expected '[kind ...]'."),
            ),
            (
                "uppercase_block_kind",
                "HikariSub Source 1\n\n[Style Default]\nfont: 48 Arial\n",
                Some(
                    "Invalid block header; block kind must start with a lowercase letter and use only lowercase letters, digits, or '-'.",
                ),
            ),
            (
                "missing_colon_on_field",
                "HikariSub Source 1\n\n[style Default]\nfont 48 Arial\n",
                Some("Missing ':' on field line; expected 'key: value'."),
            ),
            (
                "missing_space_after_colon",
                "HikariSub Source 1\n\n[style Default]\nfont:48 Arial\n",
                Some("Missing space after ':' on field line; expected 'key: value'."),
            ),
            (
                "invalid_field_key_characters",
                "HikariSub Source 1\n\n[style Default]\nFont_Size: 48\n",
                Some(
                    "Invalid field key; keys must start with a lowercase letter and contain only lowercase letters, digits, or '-' (expected 'key: value').",
                ),
            ),
            (
                "unexpected_indentation_outside_body",
                "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n  stray\n",
                Some(
                    "Unexpected indentation; indent by two spaces only for multi-line field bodies (after 'key:') or karaoke syllable details.",
                ),
            ),
            (
                "unrecognized_punctuation_returns_none",
                "HikariSub Source 1\n\n[style Default]\n???\n",
                None,
            ),
        ];

        for &(name, text, expected) in cases {
            let source = text.as_bytes();
            let parsed = parse_hss(source);
            let diag = parsed
                .diagnostics
                .iter()
                .find(|d| d.kind == HssDiagnosticKind::SyntaxError)
                .unwrap_or_else(|| {
                    panic!("{name}: expected SyntaxError in {:?}", parsed.diagnostics)
                });
            let actual = syntax_error_hint(source, diag.pos.line, &diag.excerpt);
            assert_eq!(actual.as_deref(), expected, "{name}");
        }
    }
}
