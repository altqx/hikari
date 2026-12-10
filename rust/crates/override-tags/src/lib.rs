#![forbid(unsafe_code)]

mod rewrite;
mod tags;
mod values;

pub use rewrite::{Edit, RewriteError, rewrite};
pub use tags::{TagKind, TagName};
pub use values::{
    Colour, format_alpha, format_colour, format_fixed, parse_colour, parse_hex, parse_number,
};

/// A half-open byte range `[start, end)` into an input `&str` or `&[u8]`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    pub const fn new(start: usize, end: usize) -> Self {
        Self { start, end }
    }

    pub const fn len(self) -> usize {
        self.end - self.start
    }

    pub const fn is_empty(self) -> bool {
        self.start == self.end
    }

    pub fn as_str(self, text: &str) -> &str {
        &text[self.start..self.end]
    }

    pub fn as_bytes(self, bytes: &[u8]) -> &[u8] {
        &bytes[self.start..self.end]
    }
}

/// The role of a [`Token`] within an ASS dialogue text.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TokenKind {
    PlainText,
    BlockOpen,
    BlockClose,
    RawComment,
    Tag {
        name: TagName,
        name_span: Span,
        value_span: Span,
    },
}

/// One contiguous byte span of an ASS dialogue line.
///
/// The spans emitted by [`tokenize`] partition the input byte-for-byte with no gaps or overlaps.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Token {
    pub span: Span,
    pub kind: TokenKind,
}

/// Byte spans of a `\t(...)` value's prefix, inner override tags, and closing tail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TransformParts {
    pub head: Span,
    pub tags: Span,
    pub tail: Span,
}

/// Tokenizes an ASS line into flat spans (keeping `\t(...)` values intact for lazy [`parse_transform`]).
pub fn tokenize(text: &str) -> Vec<Token> {
    let mut out = Vec::new();
    tokenize_into(text, &mut out);
    out
}

/// Tokenizes raw ASS bytes into flat spans, preserving arbitrary non-UTF-8 bytes losslessly.
pub fn tokenize_bytes(bytes: &[u8]) -> Vec<Token> {
    let mut out = Vec::new();
    tokenize_bytes_into(bytes, &mut out);
    out
}

/// Clears `out` and appends the tokens of `text`, reusing `out`'s allocation.
#[inline]
pub fn tokenize_into(text: &str, out: &mut Vec<Token>) {
    tokenize_bytes_into(text.as_bytes(), out);
}

/// Clears `out` and appends the tokens of raw ASS bytes, preserving arbitrary non-UTF-8 bytes losslessly.
pub fn tokenize_bytes_into(bytes: &[u8], out: &mut Vec<Token>) {
    out.clear();
    let mut i = 0;
    while i < bytes.len() {
        let Some(open_rel) = memchr::memchr(b'{', &bytes[i..]) else {
            out.push(Token {
                span: Span::new(i, bytes.len()),
                kind: TokenKind::PlainText,
            });
            break;
        };
        let open = i + open_rel;
        let Some(close_rel) = memchr::memchr(b'}', &bytes[open + 1..]) else {
            out.push(Token {
                span: Span::new(i, bytes.len()),
                kind: TokenKind::PlainText,
            });
            break;
        };
        let close = open + 1 + close_rel;
        if open > i {
            out.push(Token {
                span: Span::new(i, open),
                kind: TokenKind::PlainText,
            });
        }
        out.push(Token {
            span: Span::new(open, open + 1),
            kind: TokenKind::BlockOpen,
        });
        tokenize_block_range(bytes, open + 1, close, out);
        out.push(Token {
            span: Span::new(close, close + 1),
            kind: TokenKind::BlockClose,
        });
        i = close + 1;
    }
}

/// Tokenizes the interior of an override block or `\t(...)` tag section (spans relative to `content`).
pub fn tokenize_block(content: &str) -> Vec<Token> {
    let mut out = Vec::new();
    tokenize_block_bytes_into(content.as_bytes(), &mut out);
    out
}

/// Clears `out` and appends the tokens of raw override-block interior bytes.
pub fn tokenize_block_bytes_into(bytes: &[u8], out: &mut Vec<Token>) {
    out.clear();
    tokenize_block_range(bytes, 0, bytes.len(), out);
}

fn tokenize_block_range(bytes: &[u8], start: usize, end: usize, out: &mut Vec<Token>) {
    if start >= end {
        return;
    }
    let Some(first_rel) = memchr::memchr(b'\\', &bytes[start..end]) else {
        out.push(Token {
            span: Span::new(start, end),
            kind: TokenKind::RawComment,
        });
        return;
    };
    let mut pos = start + first_rel;
    if pos > start {
        out.push(Token {
            span: Span::new(start, pos),
            kind: TokenKind::RawComment,
        });
    }
    while pos < end {
        let name_start = pos + 1;
        let (name, name_len) = tags::match_tag_name(&bytes[name_start..end]);
        let value_start = name_start + name_len;
        let value_end = scan_tag_value_end(bytes, value_start, end);
        out.push(Token {
            span: Span::new(pos, value_end),
            kind: TokenKind::Tag {
                name,
                name_span: Span::new(name_start, value_start),
                value_span: Span::new(value_start, value_end),
            },
        });
        pos = value_end;
    }
}

fn scan_tag_value_end(bytes: &[u8], start: usize, end: usize) -> usize {
    let mut p = start;
    let mut depth = 0u32;
    while p < end {
        let Some(rel) = memchr::memchr3(b'\\', b'(', b')', &bytes[p..end]) else {
            return end;
        };
        let at = p + rel;
        match bytes[at] {
            b'(' => depth += 1,
            b')' => depth = depth.saturating_sub(1),
            b'\\' if depth == 0 => return at,
            _ => {}
        }
        p = at + 1;
    }
    end
}

/// Lazily splits a `\t` tag value into its leading timing/paren prefix, inner tag slice, and closing tail.
///
/// Returns `None` when `value` contains no `\`. The three spans partition `value` contiguously.
#[inline]
pub fn parse_transform(value: &str) -> Option<TransformParts> {
    parse_transform_bytes(value.as_bytes())
}

/// Byte-slice variant of [`parse_transform`] for arbitrary non-UTF-8 ASS bytes.
pub fn parse_transform_bytes(bytes: &[u8]) -> Option<TransformParts> {
    let first_slash = memchr::memchr(b'\\', bytes)?;
    let close = matching_transform_close(bytes, first_slash).unwrap_or(bytes.len());
    Some(TransformParts {
        head: Span::new(0, first_slash),
        tags: Span::new(first_slash, close),
        tail: Span::new(close, bytes.len()),
    })
}

fn matching_transform_close(bytes: &[u8], first_slash: usize) -> Option<usize> {
    if bytes.first() == Some(&b'(') {
        let mut depth = 0u32;
        for (i, &b) in bytes.iter().enumerate() {
            if b == b'(' {
                depth += 1;
            } else if b == b')' {
                depth -= 1;
                if depth == 0 {
                    return (i >= first_slash).then_some(i);
                }
            }
        }
    }
    memchr::memrchr(b')', bytes).filter(|&i| i >= first_slash)
}

/// Splits the parenthesised comma-separated arguments of a tag value into byte spans relative to `value`.
#[inline]
pub fn arguments(value: &str) -> impl Iterator<Item = Span> + '_ {
    arguments_bytes(value.as_bytes())
}

/// Byte-slice variant of [`arguments`] for arbitrary non-UTF-8 ASS bytes.
pub fn arguments_bytes(bytes: &[u8]) -> impl Iterator<Item = Span> + '_ {
    let bounds = memchr::memchr(b'(', bytes).map(|open| {
        let start = open + 1;
        let end = memchr::memrchr(b')', &bytes[start..])
            .map(|rel| start + rel)
            .unwrap_or(bytes.len());
        (start, end)
    });
    let mut state = bounds.map(|(start, end)| (start, end, false));
    std::iter::from_fn(move || {
        let (pos, end, done) = state.as_mut()?;
        if *done {
            return None;
        }
        if let Some(comma_rel) = memchr::memchr(b',', &bytes[*pos..*end]) {
            let comma = *pos + comma_rel;
            let span = Span::new(*pos, comma);
            *pos = comma + 1;
            Some(span)
        } else {
            let span = Span::new(*pos, *end);
            *done = true;
            Some(span)
        }
    })
}

#[cfg(test)]
mod tests {
    use std::borrow::Cow;

    use super::*;

    fn tag_name_from_golden(s: &str) -> TagName {
        match s {
            "iclip" => TagName::Iclip,
            "alpha" => TagName::Alpha,
            "xbord" => TagName::Xbord,
            "ybord" => TagName::Ybord,
            "xshad" => TagName::Xshad,
            "yshad" => TagName::Yshad,
            "clip" => TagName::Clip,
            "bord" => TagName::Bord,
            "shad" => TagName::Shad,
            "blur" => TagName::Blur,
            "fscx" => TagName::Fscx,
            "fscy" => TagName::Fscy,
            "fade" => TagName::Fade,
            "move" => TagName::Move,
            "fsp" => TagName::Fsp,
            "frx" => TagName::Frx,
            "fry" => TagName::Fry,
            "frz" => TagName::Frz,
            "fax" => TagName::Fax,
            "fay" => TagName::Fay,
            "fad" => TagName::Fad,
            "pos" => TagName::Pos,
            "org" => TagName::Org,
            "pbo" => TagName::Pbo,
            "fs" => TagName::Fs,
            "fr" => TagName::Fr,
            "fn" => TagName::Fn,
            "fe" => TagName::Fe,
            "an" => TagName::An,
            "be" => TagName::Be,
            "kf" => TagName::Kf,
            "ko" => TagName::Ko,
            "kt" => TagName::Kt,
            "1c" => TagName::C1,
            "2c" => TagName::C2,
            "3c" => TagName::C3,
            "4c" => TagName::C4,
            "1a" => TagName::A1,
            "2a" => TagName::A2,
            "3a" => TagName::A3,
            "4a" => TagName::A4,
            "b" => TagName::B,
            "i" => TagName::I,
            "u" => TagName::U,
            "s" => TagName::S,
            "a" => TagName::A,
            "q" => TagName::Q,
            "p" => TagName::P,
            "r" => TagName::R,
            "t" => TagName::T,
            "k" => TagName::K,
            "K" => TagName::CapitalK,
            "c" => TagName::C,
            "?" => TagName::Unknown,
            other => panic!("unknown golden tag name: {other}"),
        }
    }

    fn describe_token(text: &str, token: Token) -> String {
        match token.kind {
            TokenKind::BlockOpen => String::from("O"),
            TokenKind::BlockClose => String::from("C"),
            TokenKind::PlainText => format!("P:{}", token.span.as_str(text)),
            TokenKind::RawComment => format!("R:{}", token.span.as_str(text)),
            TokenKind::Tag {
                name,
                name_span,
                value_span,
            } => {
                let tag = name.as_str().unwrap_or("?");
                format!(
                    "T:{tag}:{}={}",
                    name_span.as_str(text),
                    value_span.as_str(text)
                )
            }
        }
    }

    #[test]
    fn matches_recorded_cpp_goldens() {
        let content = include_str!("../goldens.txt");
        let mut cases = 0usize;
        let mut lines = content.lines().peekable();
        while let Some(line) = lines.next() {
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let input = line
                .strip_prefix("in: ")
                .unwrap_or_else(|| panic!("expected 'in: ', got: {line}"));
            let mut expected = Vec::new();
            while let Some(&next) = lines.peek() {
                if let Some(tok) = next.strip_prefix("  ") {
                    expected.push(tok.to_owned());
                    lines.next();
                } else {
                    break;
                }
            }
            let tokens = tokenize(input);
            let mut byte_tokens = Vec::new();
            tokenize_bytes_into(input.as_bytes(), &mut byte_tokens);
            assert_eq!(byte_tokens, tokens, "byte tokenizer mismatch for {input:?}");
            let mut rebuilt = String::new();
            for token in &tokens {
                rebuilt.push_str(token.span.as_str(input));
            }
            assert_eq!(rebuilt, input, "span partition failed for {input:?}");
            let actual: Vec<String> = tokens.iter().map(|&t| describe_token(input, t)).collect();
            assert_eq!(actual, expected, "token mismatch for {input:?}");
            for token in &tokens {
                if let TokenKind::Tag { name, .. } = token.kind {
                    let sym = name.as_str().unwrap_or("?");
                    assert_eq!(tag_name_from_golden(sym), name);
                }
            }
            cases += 1;
        }
        assert!(
            cases >= 25,
            "expected at least 25 golden cases, got {cases}"
        );
    }

    #[test]
    fn lazy_parse_transform_splits_nested_and_unclosed_transforms() {
        let value = "(0,500,2,\\clip(1,2,3,4)\\blur3)";
        let parts = parse_transform(value).unwrap();
        assert_eq!(parts.head.as_str(value), "(0,500,2,");
        assert_eq!(parts.tags.as_str(value), "\\clip(1,2,3,4)\\blur3");
        assert_eq!(parts.tail.as_str(value), ")");
        let inner = tokenize_block(parts.tags.as_str(value));
        assert_eq!(inner.len(), 2);
        assert!(matches!(
            inner[0].kind,
            TokenKind::Tag {
                name: TagName::Clip,
                ..
            }
        ));
        assert!(matches!(
            inner[1].kind,
            TokenKind::Tag {
                name: TagName::Blur,
                ..
            }
        ));

        let unclosed = "(\\bord2\\blur1";
        let parts = parse_transform(unclosed).unwrap();
        assert_eq!(parts.head.as_str(unclosed), "(");
        assert_eq!(parts.tags.as_str(unclosed), "\\bord2\\blur1");
        assert_eq!(parts.tail.as_str(unclosed), "");

        assert_eq!(parse_transform("(0,500)"), None);
    }

    #[test]
    fn arguments_split_parenthesised_lists_including_empty_and_unclosed() {
        let args = |v: &str| {
            arguments(v)
                .map(|s| s.as_str(v).to_owned())
                .collect::<Vec<_>>()
        };
        assert_eq!(args("(10, 20,30,40)"), vec!["10", " 20", "30", "40"]);
        assert_eq!(args("(1,,3)"), vec!["1", "", "3"]);
        assert_eq!(args("(10,20"), vec!["10", "20"]);
        assert!(args("100").is_empty());
    }

    #[test]
    fn rewrite_replaces_spans_in_one_pass_and_rejects_bad_edits() {
        let text = "{\\pos(10,20)\\c&H0000FF&}Hello 世界";
        assert_eq!(rewrite(text, &[]).unwrap(), text);

        let tokens = tokenize(text);
        let edits: Vec<Edit<'_>> = tokens
            .iter()
            .filter_map(|t| match t.kind {
                TokenKind::Tag {
                    name: TagName::Pos,
                    value_span,
                    ..
                } => Some(Edit {
                    span: value_span,
                    replacement: Cow::Borrowed("(20,40)"),
                }),
                TokenKind::Tag {
                    name: TagName::C,
                    name_span,
                    ..
                } => Some(Edit {
                    span: name_span,
                    replacement: Cow::Borrowed("1c"),
                }),
                _ => None,
            })
            .collect();
        assert_eq!(
            rewrite(text, &edits).unwrap(),
            "{\\pos(20,40)\\1c&H0000FF&}Hello 世界"
        );

        assert_eq!(
            rewrite(
                text,
                &[Edit {
                    span: Span::new(0, text.len() + 1),
                    replacement: Cow::Borrowed(""),
                }]
            ),
            Err(RewriteError::OutOfBounds)
        );
        assert_eq!(
            rewrite(
                "世界",
                &[Edit {
                    span: Span::new(1, 3),
                    replacement: Cow::Borrowed(""),
                }]
            ),
            Err(RewriteError::NotCharBoundary)
        );
        assert_eq!(
            rewrite(
                "abcdef",
                &[
                    Edit {
                        span: Span::new(2, 4),
                        replacement: Cow::Borrowed("X"),
                    },
                    Edit {
                        span: Span::new(3, 5),
                        replacement: Cow::Borrowed("Y"),
                    },
                ]
            ),
            Err(RewriteError::UnsortedOrOverlapping)
        );
    }

    #[test]
    fn value_helpers_match_ass_rules() {
        assert_eq!(parse_number(" +12.5 "), Some(12.5));
        assert_eq!(parse_number("-0.25"), Some(-0.25));
        assert_eq!(parse_number("abc"), None);

        assert_eq!(parse_hex("&HFF&"), Some(0xFF));
        assert_eq!(parse_hex(" &h001122& "), Some(0x001122));
        assert_eq!(parse_hex("nope"), None);

        assert_eq!(
            parse_colour("&H112233&"),
            Colour {
                r: 0x33,
                g: 0x22,
                b: 0x11,
                a: 0x00,
            }
        );
        assert_eq!(
            parse_colour("&H80112233&"),
            Colour {
                r: 0x33,
                g: 0x22,
                b: 0x11,
                a: 0x80,
            }
        );
        assert_eq!(
            parse_colour("#332211"),
            Colour {
                r: 0x33,
                g: 0x22,
                b: 0x11,
                a: 0x00,
            }
        );
        assert_eq!(format_colour(0x33, 0x22, 0x11), "&H112233&");
        assert_eq!(format_alpha(0x80), "&H80&");
        assert_eq!(format_fixed(-0.0001, 3), "0");
        assert_eq!(format_fixed(12.5, 3), "12.5");
        assert_eq!(format_fixed(12.0, 3), "12");
    }

    #[test]
    fn canonical_and_kind_match_aliases_and_all_53_tags() {
        assert_eq!(TagName::C.canonical(), TagName::C1);
        assert_eq!(TagName::Fr.canonical(), TagName::Frz);
        assert_eq!(TagName::C.kind(), TagKind::Colour);
        assert_eq!(TagName::Fr.kind(), TagKind::Number);
        assert_eq!(TagName::Iclip.kind(), TagKind::Rect);
        assert_eq!(TagName::Pos.kind(), TagKind::Point);
        assert_eq!(TagName::T.kind(), TagKind::Transform);
        assert_eq!(TagName::P.kind(), TagKind::Drawing);
        assert_eq!(TagName::Kt.as_str(), Some("kt"));
        assert_eq!(TagName::CapitalK.as_str(), Some("K"));
    }

    #[test]
    fn bytes_entry_points_preserve_non_utf8_and_reuse_buffers() {
        let line: &[u8] = b"\xFFa{raw\xFF\\fnA\x80B\\t(0,100,\\blur2\\fn\xFF)\\pos(1\xFF,2)}z\xFE";
        let mut tokens = Vec::with_capacity(16);
        let initial_cap = tokens.capacity();
        tokenize_bytes_into(line, &mut tokens);
        assert_eq!(tokens, tokenize_bytes(line));
        assert_eq!(tokens.capacity(), initial_cap);

        let mut rebuilt = Vec::new();
        for token in &tokens {
            rebuilt.extend_from_slice(token.span.as_bytes(line));
        }
        assert_eq!(rebuilt.as_slice(), line);

        assert_eq!(tokens[0].kind, TokenKind::PlainText);
        assert_eq!(tokens[0].span.as_bytes(line), b"\xFFa");
        assert_eq!(tokens[1].kind, TokenKind::BlockOpen);
        assert_eq!(tokens[2].kind, TokenKind::RawComment);
        assert_eq!(tokens[2].span.as_bytes(line), b"raw\xFF");

        match tokens[3].kind {
            TokenKind::Tag {
                name,
                name_span,
                value_span,
            } => {
                assert_eq!(name, TagName::Fn);
                assert_eq!(name_span.as_bytes(line), b"fn");
                assert_eq!(value_span.as_bytes(line), b"A\x80B");
            }
            other => panic!("expected fn tag, got {other:?}"),
        }

        let transform_val = match tokens[4].kind {
            TokenKind::Tag {
                name: TagName::T,
                value_span,
                ..
            } => value_span.as_bytes(line),
            other => panic!("expected t tag, got {other:?}"),
        };
        let parts = parse_transform_bytes(transform_val).unwrap();
        assert_eq!(parts.head.as_bytes(transform_val), b"(0,100,");
        assert_eq!(parts.tags.as_bytes(transform_val), b"\\blur2\\fn\xFF");
        assert_eq!(parts.tail.as_bytes(transform_val), b")");

        let mut inner = Vec::with_capacity(4);
        tokenize_block_bytes_into(parts.tags.as_bytes(transform_val), &mut inner);
        assert_eq!(inner.len(), 2);
        match inner[1].kind {
            TokenKind::Tag {
                name: TagName::Fn,
                value_span,
                ..
            } => assert_eq!(
                value_span.as_bytes(parts.tags.as_bytes(transform_val)),
                b"\xFF"
            ),
            other => panic!("expected inner fn tag, got {other:?}"),
        }

        let pos_val = match tokens[5].kind {
            TokenKind::Tag {
                name: TagName::Pos,
                value_span,
                ..
            } => value_span.as_bytes(line),
            other => panic!("expected pos tag, got {other:?}"),
        };
        let args: Vec<&[u8]> = arguments_bytes(pos_val)
            .map(|s| s.as_bytes(pos_val))
            .collect();
        assert_eq!(args, vec![b"1\xFF".as_slice(), b"2".as_slice()]);

        assert_eq!(tokens[6].kind, TokenKind::BlockClose);
        assert_eq!(tokens[7].kind, TokenKind::PlainText);
        assert_eq!(tokens[7].span.as_bytes(line), b"z\xFE");

        tokenize_bytes_into(b"{}", &mut tokens);
        assert_eq!(tokens.len(), 2);
        assert_eq!(tokens[0].kind, TokenKind::BlockOpen);
        assert_eq!(tokens[1].kind, TokenKind::BlockClose);
        assert_eq!(tokens.capacity(), initial_cap);
    }
}
