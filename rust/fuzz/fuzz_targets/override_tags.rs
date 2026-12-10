#![no_main]

use std::borrow::Cow;

use hikari_override_tags::{
    Edit, TokenKind, arguments, arguments_bytes, parse_transform, parse_transform_bytes, rewrite,
    tokenize, tokenize_block, tokenize_block_bytes_into, tokenize_bytes_into,
};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let mut byte_tokens = Vec::new();
    tokenize_bytes_into(input, &mut byte_tokens);
    let mut byte_cursor = 0usize;
    let mut inner_bytes = Vec::new();
    for token in &byte_tokens {
        assert_eq!(token.span.start, byte_cursor);
        assert!(token.span.end >= token.span.start);
        assert!(token.span.end <= input.len());
        let _ = token.span.as_bytes(input);
        byte_cursor = token.span.end;
        if let TokenKind::Tag {
            name_span,
            value_span,
            ..
        } = token.kind
        {
            assert_eq!(name_span.start, token.span.start + 1);
            assert_eq!(name_span.end, value_span.start);
            assert_eq!(value_span.end, token.span.end);
            let value = value_span.as_bytes(input);
            for arg in arguments_bytes(value) {
                let _ = arg.as_bytes(value);
            }
            if let Some(parts) = parse_transform_bytes(value) {
                assert_eq!(parts.head.start, 0);
                assert_eq!(parts.head.end, parts.tags.start);
                assert_eq!(parts.tags.end, parts.tail.start);
                assert_eq!(parts.tail.end, value.len());
                tokenize_block_bytes_into(parts.tags.as_bytes(value), &mut inner_bytes);
                let mut inner_cursor = 0usize;
                for inner_tok in &inner_bytes {
                    assert_eq!(inner_tok.span.start, inner_cursor);
                    inner_cursor = inner_tok.span.end;
                }
                assert_eq!(inner_cursor, parts.tags.len());
            }
        }
    }
    assert_eq!(byte_cursor, input.len());

    let Ok(text) = std::str::from_utf8(input) else {
        return;
    };
    let tokens = tokenize(text);
    assert_eq!(tokens, byte_tokens);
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
