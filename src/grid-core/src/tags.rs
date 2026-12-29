use hikari_override_tags::{TagName, TokenKind, parse_number, tokenize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GridTagsMode {
    Show,
    #[default]
    ReplaceWithSymbol,
    Hide,
}

/// What the Text cell of a generated Line shows.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MadeText {
    /// Its words, with `mark` for each tag block and without the points of a drawing.
    Words(String),
    /// Nothing but a drawing.
    Drawing,
}

pub fn made_text(text: &str, mark: &str) -> MadeText {
    let mut words = String::new();
    let (mut in_block, mut drawing) = (false, false);
    let (mut has_words, mut has_drawing) = (false, false);
    for token in tokenize(text) {
        match token.kind {
            TokenKind::BlockOpen => {
                in_block = true;
                words.push_str(mark);
            }
            TokenKind::BlockClose => in_block = false,
            TokenKind::Tag {
                name: TagName::P,
                value_span,
                ..
            } => {
                let scale = parse_number(value_span.as_str(text));
                drawing = scale.map_or(drawing, |scale| scale as i64 != 0);
            }
            TokenKind::PlainText if !in_block => {
                let plain = token.span.as_str(text);
                let is_blank = plain.trim().is_empty();
                if drawing {
                    has_drawing |= !is_blank;
                } else {
                    has_words |= !is_blank;
                    words.push_str(plain);
                }
            }
            _ => {}
        }
    }
    if has_drawing && !has_words {
        MadeText::Drawing
    } else {
        MadeText::Words(words)
    }
}

pub fn format_grid_text(text: &str, mode: GridTagsMode, symbol: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(open_rel) = memchr::memchr(b'{', &bytes[i..]) else {
            out.push_str(&text[i..]);
            break;
        };
        let open = i + open_rel;
        let limit = memchr::memchr(b'{', &bytes[open + 1..])
            .map_or(bytes.len(), |next_open| open + 1 + next_open);
        let Some(close_rel) = memchr::memrchr(b'}', &bytes[open + 1..limit]) else {
            out.push_str(&text[i..limit]);
            i = limit;
            continue;
        };
        let close = open + 1 + close_rel;
        out.push_str(&text[i..open]);
        match mode {
            GridTagsMode::Show => out.push_str(&text[open..=close]),
            GridTagsMode::ReplaceWithSymbol => {
                if symbol.contains('&') {
                    let matched = &text[open..=close];
                    for ch in symbol.chars() {
                        if ch == '&' {
                            out.push_str(matched);
                        } else {
                            out.push(ch);
                        }
                    }
                } else {
                    out.push_str(symbol);
                }
            }
            GridTagsMode::Hide => {}
        }
        i = close + 1;
    }

    out
}
