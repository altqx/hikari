use crate::text::{find, find_byte, trim, valid_utf8};

use super::{
    ImportedLyrics, LATEST_LYRICS_TIME, LyricLine, LyricSheet, LyricWord, LyricsFormat,
    LyricsProblem, LyricsProblemKind, MAX_LYRICS_FILE_SIZE, clamped_number, line_at, literal_text,
    lyrics_budget, lyrics_document, spend,
};

fn numbers(text: &[u8], count: usize) -> Option<Vec<i64>> {
    let mut out = Vec::new();
    out.try_reserve_exact(count).ok()?;
    let mut from = 0;
    while out.len() < count {
        let comma = find_byte(&text[from..], b',').map_or(text.len(), |rel| from + rel);
        let digits = trim(&text[from..comma]);
        if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
            return None;
        }
        let val = clamped_number(digits);
        if val > LATEST_LYRICS_TIME {
            return None;
        }
        out.push(val);
        if comma == text.len() {
            break;
        }
        from = comma + 1;
    }
    (out.len() == count).then_some(out)
}

fn stamp_at(
    text: &[u8],
    at: usize,
    open: u8,
    close: u8,
    count: usize,
) -> Option<(Vec<i64>, usize)> {
    if text.get(at) != Some(&open) || text.get(at + 1).is_none_or(|b| !b.is_ascii_digit()) {
        return None;
    }
    let end = find_byte(&text[at + 1..], close).map(|rel| at + 1 + rel)?;
    let values = numbers(&text[at + 1..end], count)?;
    Some((values, end + 1))
}

fn entity_text(name: &[u8]) -> Vec<u8> {
    match name {
        b"amp" => return b"&".to_vec(),
        b"lt" => return b"<".to_vec(),
        b"gt" => return b">".to_vec(),
        b"quot" => return b"\"".to_vec(),
        b"apos" => return b"'".to_vec(),
        _ => {}
    }
    if name.len() < 2 || name[0] != b'#' {
        return Vec::new();
    }
    let hex = matches!(name[1], b'x' | b'X');
    let digits = &name[if hex { 2 } else { 1 }..];
    if digits.is_empty() {
        return Vec::new();
    }
    let mut code: u32 = 0;
    for &c in digits {
        let digit = match c {
            b'0'..=b'9' => i32::from(c - b'0'),
            b'a'..=b'f' if hex => i32::from(c - b'a') + 10,
            b'A'..=b'F' if hex => i32::from(c - b'A') + 10,
            _ => -1,
        };
        if digit < 0 || code > 0x10_FFFF {
            return Vec::new();
        }
        code = code
            .saturating_mul(if hex { 16 } else { 10 })
            .saturating_add(digit as u32);
    }
    if code == 0 {
        return Vec::new();
    }
    char::from_u32(code)
        .map(|ch| ch.to_string().into_bytes())
        .unwrap_or_default()
}

struct QrcContent {
    text: Vec<u8>,
    line_before: usize,
}

fn qrc_content(text: &[u8]) -> QrcContent {
    const KEY: &[u8] = b"LyricContent=\"";
    let Some(at) = find(text, KEY) else {
        return QrcContent {
            text: text.to_vec(),
            line_before: 0,
        };
    };
    let from = at + KEY.len();
    let mut line_before = 0;
    let mut idx = 0;
    loop {
        let (_, next) = line_at(text, idx);
        if next > from {
            break;
        }
        line_before += 1;
        idx = next;
    }
    let end = find_byte(&text[from..], b'"').map_or(text.len(), |rel| from + rel);
    let mut out = Vec::new();
    let _ = out.try_reserve_exact(end - from);
    let mut i = from;
    while i < end {
        if text[i] == b'&'
            && let Some(semi_rel) = find_byte(&text[i..end], b';')
        {
            let semi = i + semi_rel;
            let decoded = entity_text(&text[i + 1..semi]);
            if !decoded.is_empty() {
                out.extend_from_slice(&decoded);
                i = semi + 1;
                continue;
            }
        }
        out.push(text[i]);
        i += 1;
    }
    QrcContent {
        text: out,
        line_before,
    }
}

struct TimedLines {
    sheet: LyricSheet,
    offset: i64,
}

impl TimedLines {
    fn new(format: LyricsFormat, file_size: usize) -> Self {
        Self {
            sheet: LyricSheet::new(format, lyrics_budget(file_size)),
            offset: 0,
        }
    }

    fn read(mut self, text: &[u8], line_before: usize) -> Result<ImportedLyrics, LyricsProblem> {
        let text = text.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(text);
        let mut line_number = line_before;
        let mut from = 0;
        while from <= text.len() {
            let (newline, next) = line_at(text, from);
            let raw = &text[from..newline];
            from = next;
            line_number += 1;
            if !valid_utf8(raw) {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::NotUtf8,
                    line_number,
                    [],
                ));
            }
            if let Some(problem) = self.line(trim(raw), line_number) {
                return Err(problem);
            }
        }
        if self.sheet.lines.is_empty() {
            return Err(LyricsProblem::new(LyricsProblemKind::NoLyrics, 0, []));
        }
        let offset = self.offset;
        for line in &mut self.sheet.lines {
            line.start = line
                .start
                .saturating_sub(offset)
                .clamp(0, LATEST_LYRICS_TIME);
            line.end = line.end.saturating_sub(offset).clamp(0, LATEST_LYRICS_TIME);
            for word in &mut line.words {
                word.begin = word
                    .begin
                    .saturating_sub(offset)
                    .clamp(0, LATEST_LYRICS_TIME);
                word.end = word.end.saturating_sub(offset).clamp(0, LATEST_LYRICS_TIME);
            }
        }
        self.sheet.lines.sort_by_key(|l| l.start);
        self.sheet.offset = self.offset;
        Ok(lyrics_document(self.sheet))
    }

    fn line(&mut self, rest: &[u8], line_number: usize) -> Option<LyricsProblem> {
        if rest.is_empty() {
            return None;
        }
        let close = find_byte(rest, b']');
        if rest.len() > 1 && rest[0] == b'[' && rest[1].is_ascii_digit() {
            let Some((values, after)) = stamp_at(rest, 0, b'[', b']', 2) else {
                let excerpt = match close {
                    Some(c) => &rest[..=c],
                    None => rest,
                };
                return Some(LyricsProblem::new(
                    LyricsProblemKind::UnreadableTime,
                    line_number,
                    excerpt,
                ));
            };
            return self.timed(values[0], values[1], &rest[after..], line_number);
        }
        let colon = find_byte(rest, b':');
        let (Some(close_idx), Some(colon_idx)) = (close, colon) else {
            return Some(LyricsProblem::new(
                LyricsProblemKind::MissingTime,
                line_number,
                rest,
            ));
        };
        if !rest.starts_with(b"[") || colon_idx > close_idx {
            return Some(LyricsProblem::new(
                LyricsProblemKind::MissingTime,
                line_number,
                rest,
            ));
        }
        let key = trim(&rest[1..colon_idx]);
        let value = trim(&rest[colon_idx + 1..close_idx]);
        if key == b"ti" && !value.is_empty() {
            self.sheet.title = Some(value.to_vec());
        } else if key == b"ar" {
            self.sheet.artist = value.to_vec();
        } else if key == b"offset" {
            let negative = value.starts_with(b"-");
            let digits = if negative || value.starts_with(b"+") {
                &value[1..]
            } else {
                value
            };
            if digits.is_empty()
                || !digits.iter().all(u8::is_ascii_digit)
                || clamped_number(digits) > LATEST_LYRICS_TIME
            {
                return Some(LyricsProblem::new(
                    LyricsProblemKind::UnreadableTime,
                    line_number,
                    &rest[..=close_idx],
                ));
            }
            let n = clamped_number(digits);
            self.offset = if negative { -n } else { n };
        }
        None
    }

    fn timed(
        &mut self,
        start: i64,
        length: i64,
        words: &[u8],
        line_number: usize,
    ) -> Option<LyricsProblem> {
        let mut line = LyricLine {
            start,
            end: start.saturating_add(length).min(LATEST_LYRICS_TIME),
            words: Vec::new(),
            text: Vec::new(),
            actor: Vec::new(),
        };
        let mut pending = Vec::new();
        let add_word = |line: &mut LyricLine, pending: &mut Vec<u8>, begin: i64, word_len: i64| {
            line.words.push(LyricWord {
                begin: begin.min(LATEST_LYRICS_TIME),
                end: begin.saturating_add(word_len).min(LATEST_LYRICS_TIME),
                text: literal_text(pending),
            });
            pending.clear();
        };
        let mut i = 0;
        if self.sheet.format == LyricsFormat::Krc {
            let mut open: Option<(i64, i64)> = None;
            while i < words.len() {
                if let Some((values, after)) = stamp_at(words, i, b'<', b'>', 3) {
                    if let Some((b, len)) = open {
                        add_word(&mut line, &mut pending, b, len);
                    } else if !trim(&pending).is_empty() {
                        add_word(&mut line, &mut pending, start, 0);
                    } else {
                        pending.clear();
                    }
                    open = Some((start.saturating_add(values[0]), values[1]));
                    i = after;
                    continue;
                }
                pending.push(words[i]);
                i += 1;
            }
            if let Some((b, len)) = open {
                add_word(&mut line, &mut pending, b, len);
            }
        } else {
            while i < words.len() {
                if let Some((values, after)) = stamp_at(words, i, b'(', b')', 2) {
                    add_word(&mut line, &mut pending, values[0], values[1]);
                    i = after;
                    continue;
                }
                pending.push(words[i]);
                i += 1;
            }
        }
        if line.words.is_empty() {
            line.text = literal_text(trim(&pending));
        } else if let Some(last) = line.words.last_mut() {
            last.text.extend_from_slice(&literal_text(&pending));
        }
        line.words.retain(|w| !w.text.is_empty());
        if line.words.is_empty() && line.text.is_empty() {
            return None;
        }
        let bytes = line.text.len() + line.words.iter().map(|w| w.text.len()).sum::<usize>();
        if !spend(&mut self.sheet, bytes, 0, line.words.len()) {
            return Some(LyricsProblem::new(
                LyricsProblemKind::TooLarge,
                line_number,
                [],
            ));
        }
        self.sheet.lines.push(line);
        None
    }
}

pub(crate) fn read_krc(bytes: &[u8]) -> Result<ImportedLyrics, LyricsProblem> {
    if bytes.len() > MAX_LYRICS_FILE_SIZE {
        return Err(LyricsProblem::new(LyricsProblemKind::TooLarge, 0, []));
    }
    TimedLines::new(LyricsFormat::Krc, bytes.len()).read(bytes, 0)
}

pub(crate) fn read_qrc(bytes: &[u8]) -> Result<ImportedLyrics, LyricsProblem> {
    if bytes.len() > MAX_LYRICS_FILE_SIZE {
        return Err(LyricsProblem::new(LyricsProblemKind::TooLarge, 0, []));
    }
    let content = qrc_content(bytes);
    TimedLines::new(LyricsFormat::Qrc, bytes.len()).read(&content.text, content.line_before)
}
