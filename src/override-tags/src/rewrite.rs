use std::borrow::Cow;

use crate::Span;

/// A byte-span replacement for [`rewrite`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Edit<'a> {
    pub span: Span,
    pub replacement: Cow<'a, str>,
}

/// Error returned when [`rewrite`] receives invalid, non-UTF-8-boundary or overlapping edits.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RewriteError {
    OutOfBounds,
    NotCharBoundary,
    UnsortedOrOverlapping,
}

/// Applies sorted, non-overlapping byte-span edits to `text` in a single allocation pass.
pub fn rewrite(text: &str, edits: &[Edit<'_>]) -> Result<String, RewriteError> {
    if edits.is_empty() {
        return Ok(text.to_owned());
    }
    let mut cursor = 0usize;
    let mut out_len = text.len();
    for edit in edits {
        let Span { start, end } = edit.span;
        if start > end || end > text.len() {
            return Err(RewriteError::OutOfBounds);
        }
        if start < cursor {
            return Err(RewriteError::UnsortedOrOverlapping);
        }
        if !text.is_char_boundary(start) || !text.is_char_boundary(end) {
            return Err(RewriteError::NotCharBoundary);
        }
        out_len = out_len - (end - start) + edit.replacement.len();
        cursor = end;
    }

    let mut out = String::with_capacity(out_len);
    let mut pos = 0usize;
    for edit in edits {
        out.push_str(&text[pos..edit.span.start]);
        out.push_str(&edit.replacement);
        pos = edit.span.end;
    }
    out.push_str(&text[pos..]);
    Ok(out)
}
