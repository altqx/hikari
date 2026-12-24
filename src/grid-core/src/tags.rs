use hikari_override_tags::{TagName, TokenKind, parse_number, tokenize};

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum GridTagsMode {
    Show,
    #[default]
    ReplaceWithSymbol,
    Hide,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DisplayRun {
    pub start: usize,
    pub end: usize,
    pub is_tag: bool,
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

/// Formats ASS dialogue text for display in the Grid according to `mode`, returning
/// the display string and byte runs distinguishing override blocks from plain text.
pub fn format_grid_text(text: &str, mode: GridTagsMode, symbol: &str) -> (String, Vec<DisplayRun>) {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut runs = Vec::new();
    let mut i = 0usize;

    while i < bytes.len() {
        let Some(open_rel) = memchr::memchr(b'{', &bytes[i..]) else {
            let start = out.len();
            out.push_str(&text[i..]);
            if out.len() > start {
                runs.push(DisplayRun {
                    start,
                    end: out.len(),
                    is_tag: false,
                });
            }
            break;
        };
        let open = i + open_rel;
        let limit = memchr::memchr(b'{', &bytes[open + 1..])
            .map_or(bytes.len(), |next_open| open + 1 + next_open);
        let Some(close_rel) = memchr::memrchr(b'}', &bytes[open + 1..limit]) else {
            let start = out.len();
            out.push_str(&text[i..limit]);
            if out.len() > start {
                runs.push(DisplayRun {
                    start,
                    end: out.len(),
                    is_tag: false,
                });
            }
            i = limit;
            continue;
        };
        let close = open + 1 + close_rel;
        if open > i {
            let start = out.len();
            out.push_str(&text[i..open]);
            runs.push(DisplayRun {
                start,
                end: out.len(),
                is_tag: false,
            });
        }
        match mode {
            GridTagsMode::Show => {
                let start = out.len();
                out.push_str(&text[open..=close]);
                runs.push(DisplayRun {
                    start,
                    end: out.len(),
                    is_tag: true,
                });
            }
            GridTagsMode::ReplaceWithSymbol => {
                if !symbol.is_empty() {
                    let start = out.len();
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
                    runs.push(DisplayRun {
                        start,
                        end: out.len(),
                        is_tag: true,
                    });
                }
            }
            GridTagsMode::Hide => {}
        }
        i = close + 1;
    }

    (out, runs)
}

/// Maps a UTF-16 code-unit range `[start, start + len)` in raw ASS `text` to the
/// corresponding UTF-16 range in the displayed string when override blocks are swapped
/// for `swap_utf16_len` code units (0 for `Hide`, `symbol.encode_utf16().count()` for `ReplaceWithSymbol`).
pub fn map_raw_utf16_span_to_display(
    text: &str,
    raw_start: usize,
    raw_len: usize,
    swap_utf16_len: Option<usize>,
) -> Option<(usize, usize)> {
    let Some(swap_len) = swap_utf16_len else {
        return Some((raw_start, raw_len));
    };
    let raw_end = raw_start + raw_len;
    let mut raw_pos = 0usize;
    let mut disp_pos = 0usize;
    let mut mapped_start: Option<usize> = None;
    let mut mapped_end: Option<usize> = None;

    let bytes = text.as_bytes();
    let mut i = 0usize;
    while i < bytes.len() {
        let open_rel = memchr::memchr(b'{', &bytes[i..]);
        let next_block = open_rel.and_then(|rel| {
            let open = i + rel;
            memchr::memchr(b'}', &bytes[open + 1..]).map(|crel| (open, open + 1 + crel))
        });

        let plain_end = next_block.map_or(bytes.len(), |(open, _)| open);
        if plain_end > i {
            let plain_utf16 = text[i..plain_end].encode_utf16().count();
            if mapped_start.is_none() && raw_start <= raw_pos + plain_utf16 {
                mapped_start = Some(disp_pos + raw_start.saturating_sub(raw_pos));
            }
            if mapped_end.is_none() && raw_end <= raw_pos + plain_utf16 {
                mapped_end = Some(disp_pos + raw_end.saturating_sub(raw_pos));
            }
            raw_pos += plain_utf16;
            disp_pos += plain_utf16;
        }

        let Some((open, close)) = next_block else {
            break;
        };
        let block_utf16 = text[open..=close].encode_utf16().count();
        if mapped_start.is_none() && raw_start < raw_pos + block_utf16 {
            mapped_start = Some(disp_pos + swap_len);
        }
        if mapped_end.is_none() && raw_end <= raw_pos + block_utf16 {
            mapped_end = Some(disp_pos);
        }
        raw_pos += block_utf16;
        disp_pos += swap_len;
        i = close + 1;
    }

    let start = mapped_start.unwrap_or(disp_pos);
    let end = mapped_end.unwrap_or(disp_pos);
    (end >= start).then_some((start, end - start))
}
