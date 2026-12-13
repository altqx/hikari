use crate::text::{find_byte, trim, trim_left, valid_utf8};

use super::{
    ImportedLyrics, LATEST_LYRICS_TIME, LyricLine, LyricSheet, LyricWord, LyricsFormat,
    LyricsOptions, LyricsProblem, LyricsProblemKind, MAX_LYRICS_FILE_SIZE, MAX_LYRICS_LINES,
    clamped_number, line_at, literal_text, lyrics_budget, lyrics_document, open_end, spend,
    title_field,
};

fn lrc_time(text: &[u8]) -> Option<i64> {
    let text = trim(text);
    let mut parts: Vec<&[u8]> = text.split(|&b| b == b':').collect();
    let mut fraction: &[u8] = b"";
    if let Some(last) = parts.last_mut() {
        if let Some(dot) = find_byte(last, b'.') {
            fraction = &last[dot + 1..];
            *last = &last[..dot];
            if fraction.is_empty() {
                return None;
            }
        } else if parts.len() == 3 {
            fraction = parts.pop()?;
        }
    }
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let digits = |s: &[u8]| !s.is_empty() && s.iter().all(u8::is_ascii_digit);
    let mut ms: i64 = 0;
    for (i, &part) in parts.iter().enumerate() {
        if !digits(part) {
            return None;
        }
        let val = clamped_number(part);
        if i > 0 && val >= 60 {
            return None;
        }
        ms = ms.saturating_mul(60).saturating_add(val);
    }
    ms = ms.saturating_mul(1_000);
    if !fraction.is_empty() {
        if !digits(fraction) || fraction.len() > 3 {
            return None;
        }
        let mut f = clamped_number(fraction);
        for _ in fraction.len()..3 {
            f *= 10;
        }
        ms = ms.saturating_add(f);
    }
    (ms <= LATEST_LYRICS_TIME).then_some(ms)
}

fn stamp_shaped(text: &[u8]) -> bool {
    let text = trim_left(text);
    if text.first().is_none_or(|b| !b.is_ascii_digit()) {
        return false;
    }
    let mut n = 0;
    while n < text.len() && (text[n].is_ascii_digit() || text[n] == b':' || text[n] == b'.') {
        n += 1;
    }
    for i in 0..n.saturating_sub(1) {
        if text[i] == b':' && text[i + 1].is_ascii_digit() {
            return true;
        }
    }
    false
}

fn voice_marker(rest: &mut &[u8]) -> Option<Vec<u8>> {
    let mut n = 0usize;
    if let Some(&first) = rest.first() {
        if matches!(first, b'M' | b'F' | b'D') {
            n = 1;
        } else if first == b'v' && rest.get(1).is_some_and(u8::is_ascii_digit) {
            n = 1;
            while n < rest.len() && n <= 9 && rest[n].is_ascii_digit() {
                n += 1;
            }
        }
    }
    if n == 0 || rest.get(n) != Some(&b':') {
        return None;
    }
    let voice = rest[..n].to_vec();
    *rest = trim_left(&rest[n + 1..]);
    Some(voice)
}

struct LrcEntry {
    line_number: usize,
    times: Vec<i64>,
    words: Vec<LyricWord>,
    ended: Vec<bool>,
    text: Vec<u8>,
    actor: Vec<u8>,
    timed_words: bool,
}

pub(crate) fn read_lrc(
    bytes: &[u8],
    options: LyricsOptions,
) -> Result<ImportedLyrics, LyricsProblem> {
    if bytes.len() > MAX_LYRICS_FILE_SIZE {
        return Err(LyricsProblem::new(LyricsProblemKind::TooLarge, 0, []));
    }
    let all = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bytes);

    let mut sheet = LyricSheet::new(LyricsFormat::Lrc, lyrics_budget(bytes.len()));
    let mut offset: i64 = 0;
    let mut voice: Vec<u8> = Vec::new();
    let mut entries: Vec<LrcEntry> = Vec::new();
    let mut stamps: usize = 0;
    let mut line_number: usize = 0;
    let mut from: usize = 0;

    while from <= all.len() {
        let (newline, next) = line_at(all, from);
        let raw = &all[from..newline];
        from = next;
        line_number += 1;
        if !valid_utf8(raw) {
            return Err(LyricsProblem::new(
                LyricsProblemKind::NotUtf8,
                line_number,
                [],
            ));
        }
        let mut rest = trim(raw);
        if rest.is_empty() {
            continue;
        }

        let mut entry = LrcEntry {
            line_number,
            times: Vec::new(),
            words: Vec::new(),
            ended: Vec::new(),
            text: Vec::new(),
            actor: Vec::new(),
            timed_words: false,
        };

        while rest.starts_with(b"[") {
            let close = find_byte(rest, b']');
            let tag = match close {
                Some(c) => &rest[1..c],
                None => &rest[1..],
            };
            let inner = trim_left(tag);
            if stamp_shaped(inner) {
                let time = close.and_then(|_| lrc_time(tag));
                let Some(t) = time else {
                    let excerpt = match close {
                        Some(c) => &rest[..=c],
                        None => rest,
                    };
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::UnreadableTime,
                        line_number,
                        excerpt,
                    ));
                };
                entry.times.push(t);
            } else {
                let colon = find_byte(tag, b':');
                let tag_key = |key: &[u8]| {
                    !key.is_empty()
                        && key.iter().all(|&c| {
                            c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'_' || c == b'-'
                        })
                };
                let (Some(close_idx), Some(colon_idx)) = (close, colon) else {
                    break;
                };
                if !entry.times.is_empty() && !tag_key(&tag[..colon_idx]) {
                    break;
                }
                let key = trim(&tag[..colon_idx]);
                let value = trim(&tag[colon_idx + 1..]);
                if entry.times.is_empty() && key == b"ti" && !title_field(value).is_empty() {
                    sheet.title = Some(value.to_vec());
                }
                if entry.times.is_empty() && key == b"ar" {
                    sheet.artist = value.to_vec();
                }
                if entry.times.is_empty() && key == b"offset" {
                    let negative = value.starts_with(b"-");
                    let digits = if negative || value.starts_with(b"+") {
                        &value[1..]
                    } else {
                        value
                    };
                    let is_number = if digits.is_empty() {
                        digits.len() == value.len()
                    } else {
                        digits.iter().all(u8::is_ascii_digit)
                    };
                    let n = if is_number { clamped_number(digits) } else { 0 };
                    if !is_number || n > LATEST_LYRICS_TIME {
                        return Err(LyricsProblem::new(
                            LyricsProblemKind::UnreadableTime,
                            line_number,
                            &rest[..=close_idx],
                        ));
                    }
                    offset = if negative { -n } else { n };
                }
            }
            let Some(close_idx) = close else {
                break;
            };
            rest = trim_left(&rest[close_idx + 1..]);
        }

        stamps = stamps.saturating_add(entry.times.len());
        if stamps > MAX_LYRICS_LINES {
            return Err(LyricsProblem::new(
                LyricsProblemKind::TooLarge,
                line_number,
                [],
            ));
        }
        if rest.is_empty() {
            if !entry.times.is_empty() {
                entries.push(entry);
            }
            continue;
        }

        if let Some(marker) = voice_marker(&mut rest) {
            voice = marker;
        }
        entry.actor = voice.clone();

        let mut pending: Vec<u8> = Vec::new();
        let mut pending_begin: Option<i64> = None;
        let close_word = |entry: &mut LrcEntry,
                          pending: &mut Vec<u8>,
                          pending_begin: Option<i64>,
                          end: Option<i64>| {
            let word = trim_left(pending).to_vec();
            if let Some(last) = entry.words.last_mut()
                && word.len() < pending.len()
            {
                let leading_spaces = &pending[..pending.len() - word.len()];
                last.text.extend_from_slice(&literal_text(leading_spaces));
            }
            if !word.is_empty() {
                entry.words.push(LyricWord {
                    begin: pending_begin.unwrap_or(-1),
                    end: end.unwrap_or(0),
                    text: literal_text(&word),
                });
                entry.ended.push(end.is_some());
            }
            pending.clear();
        };

        let mut last_stamp: Option<i64> = None;
        let mut i = 0;
        while i < rest.len() {
            if rest[i] == b'<' && stamp_shaped(&rest[i + 1..]) {
                let close = find_byte(&rest[i..], b'>').map(|rel| i + rel);
                let Some((close_idx, t)) =
                    close.and_then(|c| lrc_time(&rest[i + 1..c]).map(|t| (c, t)))
                else {
                    let excerpt = match close {
                        Some(c) => &rest[i..=c],
                        None => &rest[i..],
                    };
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::UnreadableTime,
                        line_number,
                        excerpt,
                    ));
                };
                let leading_words =
                    last_stamp.is_none() && !trim(&pending).is_empty() && !entry.times.is_empty();
                if last_stamp.is_some_and(|prev| t < prev) || (leading_words && t < entry.times[0])
                {
                    return Err(LyricsProblem::new(
                        LyricsProblemKind::TimeGoesBack,
                        line_number,
                        &rest[i..=close_idx],
                    ));
                }
                last_stamp = Some(t);
                entry.timed_words = true;
                close_word(&mut entry, &mut pending, pending_begin, Some(t));
                pending_begin = Some(t);
                i = close_idx + 1;
                continue;
            }
            pending.push(rest[i]);
            i += 1;
        }

        if entry.timed_words {
            close_word(&mut entry, &mut pending, pending_begin, None);
            if entry.times.len() > 1 {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::RepeatedWordLine,
                    line_number,
                    trim(raw),
                ));
            }
            if entry.words.first().is_some_and(|w| w.begin < 0) && entry.times.is_empty() {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::MissingTime,
                    line_number,
                    trim(raw),
                ));
            }
        } else {
            if entry.times.is_empty() {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::MissingTime,
                    line_number,
                    trim(raw),
                ));
            }
            entry.text = literal_text(rest);
        }

        if entry.times.is_empty() && entry.words.is_empty() {
            continue;
        }
        if entry.times.is_empty() {
            entry.times.push(entry.words[0].begin);
            stamps = stamps.saturating_add(1);
            if stamps > MAX_LYRICS_LINES {
                return Err(LyricsProblem::new(
                    LyricsProblemKind::TooLarge,
                    line_number,
                    [],
                ));
            }
        }
        entries.push(entry);
    }

    let shifted = |t: i64| t.saturating_sub(offset).clamp(0, LATEST_LYRICS_TIME);
    let mut placed: Vec<(i64, usize)> = Vec::new();
    for (idx, entry) in entries.iter().enumerate() {
        for &t in &entry.times {
            placed.push((shifted(t), idx));
        }
    }
    placed.sort_by_key(|&(start, _)| start);

    let mut next_times: Vec<Option<i64>> = vec![None; placed.len()];
    for i in (1..placed.len()).rev() {
        next_times[i - 1] = if placed[i].0 > placed[i - 1].0 {
            Some(placed[i].0)
        } else {
            next_times[i]
        };
    }

    for (i, &(start, entry_idx)) in placed.iter().enumerate() {
        let entry = &entries[entry_idx];
        if entry.words.is_empty() && entry.text.is_empty() {
            continue;
        }
        let next = next_times[i];
        let word_bytes: usize = entry.words.iter().map(|w| w.text.len()).sum();
        if !spend(
            &mut sheet,
            entry.text.len() + word_bytes,
            entry.actor.len(),
            entry.words.len(),
        ) {
            return Err(LyricsProblem::new(
                LyricsProblemKind::TooLarge,
                entry.line_number,
                [],
            ));
        }
        let mut line = LyricLine {
            start,
            end: 0,
            words: Vec::new(),
            text: Vec::new(),
            actor: entry.actor.clone(),
        };
        if entry.words.is_empty() {
            line.end = open_end(line.start, next, options);
            line.text = entry.text.clone();
        } else {
            for (k, word) in entry.words.iter().enumerate() {
                let mut w = word.clone();
                w.begin = if w.begin < 0 {
                    line.start
                } else {
                    shifted(w.begin)
                };
                w.end = if entry.ended[k] { shifted(w.end) } else { -1 };
                line.words.push(w);
            }
            if let Some(first) = line.words.first() {
                line.start = line.start.min(first.begin);
            }
            if let Some(last) = line.words.last_mut()
                && last.end < 0
            {
                last.end = open_end(last.begin, next, options);
            }
            for k in 0..line.words.len().saturating_sub(1) {
                if line.words[k].end < 0 {
                    line.words[k].end = line.words[k + 1].begin;
                }
            }
            if let Some(last) = line.words.last() {
                line.end = last.end;
            }
        }
        sheet.lines.push(line);
    }

    if sheet.lines.is_empty() {
        return Err(LyricsProblem::new(LyricsProblemKind::NoLyrics, 0, []));
    }
    sheet.offset = offset;
    Ok(lyrics_document(sheet))
}
