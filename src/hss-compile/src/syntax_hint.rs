use hikari_hss::{HssDiagnosticKind, IncludeError, Problem, ProblemKind};

/// Pre-indexed line and enclosing-block table for O(1) syntax error hints and source excerpts.
pub struct SyntaxHintContext<'a> {
    lines: Vec<&'a str>,
    meta: Vec<LineMeta<'a>>,
}

impl<'a> SyntaxHintContext<'a> {
    /// Validates UTF-8 (stripping an optional BOM), splits lines once, and precomputes enclosing
    /// block metadata in O(N) time.
    pub fn new(source: &'a [u8]) -> Self {
        let lines: Vec<&'a str> = utf8_without_bom(source)
            .map(|text| text.lines().collect())
            .unwrap_or_default();
        let meta = precompute_line_meta(&lines);
        Self { lines, meta }
    }

    /// Inspects the 1-based `line` and its precomputed enclosing block to return a specific
    /// English hint for a `.hss` syntax error, or `None` when no known pattern matches.
    pub fn hint_for_line(&self, line: usize, excerpt: &str) -> Option<String> {
        if line == 0 {
            return None;
        }
        let idx = line - 1;
        let raw_line = self.lines.get(idx).copied().unwrap_or(excerpt);
        if raw_line.is_empty() {
            return None;
        }
        let meta = self.meta.get(idx).copied().unwrap_or(LineMeta {
            context: EnclosingContext::TopLevel {
                has_prior_block: false,
            },
            karaoke_anchor: KaraokeAnchor::None,
        });
        hint_for_meta(raw_line, idx, meta)
    }

    /// Returns `(code, english_message, optional_hint)` for `problem`, using this pre-indexed
    /// context when `problem.kind` is `HssDiagnosticKind::SyntaxError`.
    pub fn describe_problem(&self, problem: &Problem) -> (&'static str, String, Option<String>) {
        let (code, message) = normalized_problem(problem);
        let hint = if matches!(
            problem.kind,
            ProblemKind::Source(HssDiagnosticKind::SyntaxError)
        ) {
            let raw = self.raw_line(problem.line).unwrap_or("");
            self.hint_for_line(problem.line, raw)
        } else {
            None
        };
        (code, message, hint)
    }

    /// Returns the trimmed 1-based source line, truncated to 120 characters if needed.
    pub fn excerpt(&self, line: usize) -> Option<String> {
        let raw = self.raw_line(line)?;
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

    fn raw_line(&self, line: usize) -> Option<&'a str> {
        line.checked_sub(1)
            .and_then(|idx| self.lines.get(idx).copied())
    }
}

/// Inspects the 1-based `line` and surrounding block in `source` to return a specific English hint
/// for a `.hss` syntax error, or `None` when no known pattern matches.
pub fn syntax_error_hint(source: &[u8], line: usize, excerpt: &str) -> Option<String> {
    if line == 0 {
        return None;
    }
    SyntaxHintContext::new(source).hint_for_line(line, excerpt)
}

/// Returns `(code, english_message, optional_hint)` for `problem`, inspecting `source` when
/// `problem.kind` is `HssDiagnosticKind::SyntaxError`.
pub fn describe_problem_with_hint(
    problem: &Problem,
    source: Option<&[u8]>,
) -> (&'static str, String, Option<String>) {
    match source {
        Some(bytes)
            if matches!(
                problem.kind,
                ProblemKind::Source(HssDiagnosticKind::SyntaxError)
            ) =>
        {
            SyntaxHintContext::new(bytes).describe_problem(problem)
        }
        _ => {
            let (code, message) = normalized_problem(problem);
            (code, message, None)
        }
    }
}

fn normalized_problem(problem: &Problem) -> (&'static str, String) {
    match &problem.kind {
        ProblemKind::File(IncludeError::DuplicateId {
            id,
            first_file,
            second_file,
        }) => (
            "include_duplicate_id",
            format!(
                "Duplicate id `{}` across `{first_file}` and `{second_file}`.",
                id.as_str()
            ),
        ),
        _ => hikari_hss::describe_problem(problem),
    }
}

/// Returns the trimmed 1-based source line from `source`, truncated to 120 characters if needed.
pub fn source_excerpt(source: &[u8], line: usize) -> Option<String> {
    if line == 0 {
        return None;
    }
    SyntaxHintContext::new(source).excerpt(line)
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum KaraokeAnchor {
    None,
    Syllable,
    WordBreak,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LineMeta<'a> {
    context: EnclosingContext<'a>,
    karaoke_anchor: KaraokeAnchor,
}

fn precompute_line_meta<'a>(lines: &[&'a str]) -> Vec<LineMeta<'a>> {
    let len = lines.len();
    let mut blank_followed_by_indented = vec![false; len];
    let mut next_non_empty_indented = false;
    for i in (0..len).rev() {
        let line = lines[i];
        if line.is_empty() {
            blank_followed_by_indented[i] = next_non_empty_indented;
        } else {
            next_non_empty_indented = line.starts_with("  ");
        }
    }

    let mut meta = Vec::with_capacity(len);
    let mut has_prior_block = false;
    let mut seen_block_start_in_group = false;
    let mut prev_non_empty_continues_body = false;
    let mut current_head_idx: Option<usize> = None;
    let mut karaoke_anchor = KaraokeAnchor::None;

    for (i, &line) in lines.iter().enumerate() {
        if line.is_empty() {
            let inside_multiline_body =
                prev_non_empty_continues_body && blank_followed_by_indented[i];
            if !inside_multiline_body {
                has_prior_block |= seen_block_start_in_group;
                seen_block_start_in_group = false;
                current_head_idx = None;
                karaoke_anchor = KaraokeAnchor::None;
            }
            meta.push(LineMeta {
                context: EnclosingContext::TopLevel { has_prior_block },
                karaoke_anchor: KaraokeAnchor::None,
            });
            continue;
        }

        if current_head_idx.is_none() && !line.starts_with('#') {
            current_head_idx = Some(i);
        }
        let head_idx = current_head_idx.unwrap_or(i);
        let context = if head_idx == 0 && lines[0].starts_with("HikariSub Source") && i > 0 {
            EnclosingContext::FileHeader
        } else if head_idx < i {
            let head = lines[head_idx];
            if head.starts_with('@') {
                EnclosingContext::Line { head_idx }
            } else if let Some((kind, _, _)) = parse_named_head(head) {
                EnclosingContext::Named { kind, head_idx }
            } else {
                EnclosingContext::TopLevel { has_prior_block }
            }
        } else {
            EnclosingContext::TopLevel { has_prior_block }
        };

        let anchor_before = karaoke_anchor;
        meta.push(LineMeta {
            context,
            karaoke_anchor: anchor_before,
        });

        if matches!(
            context,
            EnclosingContext::Named {
                kind: "karaoke",
                head_idx: h,
            } if i > h
        ) && !line.starts_with('#')
            && !line.starts_with("  ")
        {
            karaoke_anchor = if line == "/" {
                KaraokeAnchor::WordBreak
            } else if line.starts_with("~ ") {
                KaraokeAnchor::Syllable
            } else {
                KaraokeAnchor::None
            };
        }

        if line.starts_with('@') || line.starts_with('[') {
            seen_block_start_in_group = true;
        }
        prev_non_empty_continues_body = line.starts_with("  ")
            || split_field_line(line).is_some_and(|(k, v)| is_valid_key(k) && v.is_none());
    }

    meta
}

fn hint_for_meta(raw_line: &str, idx: usize, meta: LineMeta<'_>) -> Option<String> {
    let context = meta.context;

    if let EnclosingContext::Named {
        kind: "karaoke",
        head_idx,
    } = context
        && idx > head_idx
        && let Some(hint) = karaoke_hint(raw_line, meta.karaoke_anchor)
    {
        return Some(hint.to_owned());
    }

    if raw_line.starts_with('[') || raw_line.starts_with('@') {
        return block_header_hint(raw_line, context, idx);
    }

    if raw_line == ">" || raw_line.starts_with("> ") {
        return match context {
            EnclosingContext::Line { .. } | EnclosingContext::Named { kind: "note", .. } => None,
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

fn karaoke_hint(raw_line: &str, anchor: KaraokeAnchor) -> Option<&'static str> {
    let trimmed = raw_line.trim_start();

    if trimmed.starts_with('+') {
        if anchor != KaraokeAnchor::Syllable {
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

    if raw_line.starts_with("  ") && anchor == KaraokeAnchor::Syllable {
        return Some(
            "Expected '  + <ms>' or '  key: value' under a '~' syllable inside [karaoke].",
        );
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
                "text_line_inside_style_block",
                "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n> hello\n",
                Some(
                    "Text lines starting with '>' are only allowed in '@<id>' line blocks and '[note]' blocks.",
                ),
            ),
            (
                "karaoke_syllable_inside_style_block",
                "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n~ 0 ka\n",
                Some(
                    "Karaoke syllable '~' and word break '/' lines are only allowed inside [karaoke] blocks.",
                ),
            ),
            (
                "tab_indentation_inside_block",
                "HikariSub Source 1\n\n[style Default]\n\tfont: 48 Arial\n",
                Some(
                    "Tabs are not allowed for indentation; use two spaces for multi-line field bodies or karaoke syllable details.",
                ),
            ),
            (
                "missing_blank_line_between_blocks",
                "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n[style Alt]\nfont: 36 Arial\n",
                Some("Blocks must be separated by a blank line."),
            ),
            (
                "stray_line_outside_block",
                "HikariSub Source 1\n\n[style Default]\nfont: 48 Arial\n\nstray text\n",
                Some(
                    "Unexpected line outside a block; expected a '@<id> <start> <end>' or '[kind ...]' block header.",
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

    #[test]
    fn syntax_hint_context_handles_edge_cases_and_large_blank_runs() {
        let empty = SyntaxHintContext::new(b"");
        assert_eq!(empty.excerpt(0), None);
        assert_eq!(empty.excerpt(1), None);
        assert_eq!(empty.hint_for_line(0, ""), None);
        assert_eq!(empty.hint_for_line(1, ""), None);
        assert_eq!(
            empty.hint_for_line(1, "[style Default").as_deref(),
            Some("Unclosed '[' in block header; expected '[kind ...]'.")
        );

        let invalid_utf8 = SyntaxHintContext::new(&[0xFF, 0xFE, b'\n']);
        assert_eq!(invalid_utf8.excerpt(1), None);
        assert_eq!(invalid_utf8.hint_for_line(1, ""), None);

        let crlf_bom = concat!(
            "\u{FEFF}HikariSub Source 1\r\n\r\n",
            "[karaoke cccccccc] 0:01.000 0:03.000\r\n",
            "style: Default\r\n",
            "~ 0 ka\r\n",
            "/\r\n",
            "  + 53\r\n"
        );
        let crlf_ctx = SyntaxHintContext::new(crlf_bom.as_bytes());
        assert_eq!(crlf_ctx.excerpt(7).as_deref(), Some("+ 53"));
        assert_eq!(crlf_ctx.excerpt(999), None);
        assert_eq!(
            crlf_ctx.hint_for_line(7, "  + 53").as_deref(),
            Some("Highlight '+' must immediately follow a '~' syllable before a '/' word break.")
        );

        let long_utf8 = format!("HikariSub Source 1\n  {}\n", "あ".repeat(130));
        let long_ctx = SyntaxHintContext::new(long_utf8.as_bytes());
        let excerpt = long_ctx.excerpt(2).expect("non-empty excerpt");
        assert_eq!(excerpt.chars().count(), 121);
        assert!(excerpt.ends_with('…'));
        assert!(excerpt.starts_with("あああ"));

        let mut large = String::from("HikariSub Source 1\n\n[template tttttttt]\nbody:\n");
        for _ in 0..5_000 {
            large.push('\n');
        }
        large.push_str(
            "  return 1\n\n[karaoke cccccccc] 0:01.000 0:03.000\nstyle: Default\n~ 0 ka\n/\n",
        );
        let first_err_line = large.lines().count() + 1;
        for _ in 0..200 {
            large.push_str("  + 53\n");
        }
        let large_ctx = SyntaxHintContext::new(large.as_bytes());
        for offset in 0..200 {
            let line = first_err_line + offset;
            assert_eq!(large_ctx.excerpt(line).as_deref(), Some("+ 53"));
            assert_eq!(
                large_ctx.hint_for_line(line, "  + 53").as_deref(),
                Some(
                    "Highlight '+' must immediately follow a '~' syllable before a '/' word break."
                )
            );
        }
    }
}
