#![no_main]

use std::borrow::Cow;

use hikari_override_tags::{
    Edit, TokenKind, arguments, parse_transform, rewrite, tokenize, tokenize_block,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Ok(text) = std::str::from_utf8(input) else {
        return;
    };
    let tokens = tokenize(text);
    let mut cursor = 0usize;
    let mut edits = Vec::new();
    for token in &tokens {
        assert_eq!(token.span.start, cursor);
        assert!(token.span.end >= token.span.start);
        assert!(token.span.end <= text.len());
        cursor = token.span.end;
        if let TokenKind::Tag {
            name_span,
            value_span,
            ..
        } = token.kind
        {
            assert_eq!(name_span.start, token.span.start + 1);
            assert_eq!(name_span.end, value_span.start);
            assert_eq!(value_span.end, token.span.end);
            let value = value_span.as_str(text);
            for arg in arguments(value) {
                let _ = arg.as_str(value);
            }
            if let Some(parts) = parse_transform(value) {
                assert_eq!(parts.head.start, 0);
                assert_eq!(parts.head.end, parts.tags.start);
                assert_eq!(parts.tags.end, parts.tail.start);
                assert_eq!(parts.tail.end, value.len());
                let inner = tokenize_block(parts.tags.as_str(value));
                let mut inner_cursor = 0usize;
                for inner_tok in inner {
                    assert_eq!(inner_tok.span.start, inner_cursor);
                    inner_cursor = inner_tok.span.end;
                }
                assert_eq!(inner_cursor, parts.tags.len());
            }
            edits.push(Edit {
                span: value_span,
                replacement: Cow::Borrowed(value),
            });
        }
    }
    assert_eq!(cursor, text.len());
    assert_eq!(rewrite(text, &[]).unwrap(), text);
    assert_eq!(rewrite(text, &edits).unwrap(), text);
});
