use std::collections::BTreeSet;

use hikari_document::{
    Command, CommandRefusal, DocumentSession, InvalidCommitPolicy, Selection, SubtitleDocument,
};
use hikari_subtitle::{DocumentTime, Line, LineId, Record, SubtitleFormat};

use crate::clipboard::{PasteConversion, parse_clipboard_rows};
use crate::doc_ext::{append_shared, edit_line, insert_shared_before};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MovedTags {
    pub original: Vec<u8>,
    pub translation: Vec<u8>,
    pub caret: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TranslationMove {
    DeleteTranslationLine = 0,
    JoinTranslation = 1,
    AddOriginalLine = 2,
    AddTranslationLine = 3,
    JoinOriginal = 4,
    DeleteOriginalLine = 5,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OriginalColumns {
    seen: bool,
    tl_mode: Option<Vec<u8>>,
    shown: bool,
}

impl OriginalColumns {
    pub fn new() -> Self {
        Self::default()
    }

    fn see(&mut self, document: &SubtitleDocument) {
        self.seen = true;
        self.tl_mode = document.script_info(b"TLMode").map(|b| b.to_vec());
    }

    pub fn observe(&mut self, document: &SubtitleDocument, show_original_setting: bool) -> bool {
        let tl_mode = document.script_info(b"TLMode").map(|b| b.to_vec());
        let show_tl = document.script_info(b"TLMode Showtl") == Some(b"Yes");
        let on = tl_mode.as_deref() == Some(b"Yes");
        if !self.seen {
            self.shown = on && (show_tl || show_original_setting);
        } else if tl_mode != self.tl_mode {
            self.shown = show_tl || (on && show_original_setting);
        }
        self.see(document);
        self.shown
    }

    pub fn turned_on(&mut self, after: &SubtitleDocument, show_original_setting: bool) {
        if show_original_setting {
            self.shown = true;
        }
        self.see(after);
    }

    pub fn turned_off(&mut self, after: &SubtitleDocument) {
        self.shown = false;
        self.see(after);
    }

    pub fn setting_changed(&mut self, document: &SubtitleDocument, show_original_setting: bool) {
        if document.script_info(b"TLMode") != Some(b"Yes") {
            return;
        }
        self.shown =
            show_original_setting || document.script_info(b"TLMode Showtl") == Some(b"Yes");
        self.see(document);
    }

    pub fn pasted(&mut self, after: &SubtitleDocument) {
        self.shown = true;
        self.see(after);
    }

    pub fn shown(&self) -> bool {
        self.shown
    }
}

fn translation_mode_on(document: &SubtitleDocument) -> bool {
    document.script_info(b"TLMode") == Some(b"Yes")
}

fn remove_joined_blocks(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut i = 0usize;
    while i < s.len() {
        if i + 1 < s.len() && s[i] == b'}' && s[i + 1] == b'{' {
            i += 2;
            continue;
        }
        out.push(s[i]);
        i += 1;
    }
    out
}

fn utf16_len(bytes: &[u8]) -> usize {
    let mut n = 0usize;
    for &c in bytes {
        if (c & 0xC0) != 0x80 {
            n += 1;
        }
        if (c & 0xF8) == 0xF0 {
            n += 1;
        }
    }
    n
}

pub fn move_tags_from_original(source: &[u8]) -> Option<MovedTags> {
    let text = remove_joined_blocks(source);
    let mut getr = memchr::memchr(b'}', &text)?;
    let brackets = memchr::memchr(b'{', &text);
    let mut rest = if text.len() > getr + 1 {
        &text[getr + 1..]
    } else {
        b""
    };
    let mut original = Vec::new();
    let mut translation = Vec::new();
    let mut pos = 0usize;

    if text.starts_with(b"{") {
        translation.extend_from_slice(&text[..=getr]);
        pos = translation.len();
    } else if let Some(b) = brackets
        && b > 0
    {
        original.extend_from_slice(&text[..b]);
        if getr + 1 >= b {
            translation.extend_from_slice(&text[b..=getr]);
        } else {
            translation.extend_from_slice(&text[b..]);
        }
    } else {
        original.extend_from_slice(&text[..=getr]);
    }

    loop {
        let Some(b) = memchr::memchr(b'{', rest) else {
            original.extend_from_slice(rest);
            break;
        };
        let Some(g) = memchr::memchr(b'}', rest) else {
            original.extend_from_slice(rest);
            break;
        };
        getr = g;
        original.extend_from_slice(&rest[..b]);
        if getr + 1 >= b {
            translation.extend_from_slice(&rest[b..=getr]);
        } else {
            translation.extend_from_slice(&rest[b..]);
        }
        if rest.len() > getr + 1 {
            rest = &rest[getr + 1..];
        } else {
            break;
        }
    }

    Some(MovedTags {
        caret: utf16_len(&translation[..pos]),
        original,
        translation,
    })
}

fn document_styles(doc: &SubtitleDocument) -> Vec<(Vec<u8>, Vec<Vec<u8>>)> {
    let mut out = Vec::new();
    for section in doc.parts().sections.iter() {
        for record in section.records.iter() {
            if let Record::Style(style) = record {
                out.push((style.name.clone(), style.fields.clone()));
            }
        }
    }
    out
}

pub fn turn_on_translation_mode(document: &mut SubtitleDocument) -> bool {
    if document.parts().format != SubtitleFormat::Ass {
        return false;
    }
    if document.script_info(b"TLMode").is_none() {
        let styles = document_styles(document);
        if !styles.is_empty() {
            let mut fields = styles
                .iter()
                .find(|(name, _)| name.as_slice() == b"Default")
                .map(|(_, f)| f.clone())
                .unwrap_or_else(|| styles[0].1.clone());
            let mut chosen_name: Option<Vec<u8>> = None;
            for i in 0..=styles.len() {
                let name = if i == 0 {
                    b"TLmode".to_vec()
                } else {
                    format!("TLmode{i}").into_bytes()
                };
                if !styles.iter().any(|(existing, _)| existing == &name) {
                    chosen_name = Some(name);
                    break;
                }
            }
            if let Some(name) = chosen_name {
                if !document.set_script_info(b"TLMode Style", name.clone()) {
                    return false;
                }
                if fields.is_empty() {
                    fields.push(name);
                } else {
                    fields[0] = name;
                }
                if fields.len() > 18 {
                    fields[18] = b"8".to_vec();
                }
                document.append_style(fields);
            }
        }
    }
    document.set_script_info(b"TLMode", b"Yes".to_vec())
}

pub fn turn_on_translation_mode_step(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    if translation_mode_on(session.document())
        || session.document().parts().format != SubtitleFormat::Ass
    {
        return Err(CommandRefusal::Invalid);
    }
    session.run(Command::new(
        b"Turning on translator mode",
        session.revision(),
        BTreeSet::new(),
        true,
        turn_on_translation_mode,
    ))
}

pub fn toggle_unconfirmed(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    if !translation_mode_on(session.document()) {
        return Err(CommandRefusal::Invalid);
    }
    let mut lines: BTreeSet<LineId> = session.selection().selected.iter().copied().collect();
    if let Some(active) = session.selection().active {
        lines.insert(active);
    }
    if lines.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    if let Some(draft) = session.draft_line()
        && lines.contains(&draft)
    {
        if session.draft_problem().is_some()
            && session.invalid_commit_policy() == InvalidCommitPolicy::Block
        {
            return Err(CommandRefusal::InvalidDraft);
        }
        if !session.commit_draft() && session.draft_line().is_some() {
            return Err(CommandRefusal::InvalidDraft);
        }
    }
    let touches = lines.clone();
    session.run_on_unlocked(Command::new(
        b"Mark unconfirmed",
        session.revision(),
        touches,
        true,
        move |doc| {
            for id in lines {
                if !edit_line(doc, id, |l| l.unconfirmed = !l.unconfirmed) {
                    return false;
                }
            }
            true
        },
    ))
}

pub fn turn_off_translation_mode(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    if !translation_mode_on(session.document()) {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = session
        .document()
        .lines()
        .filter(|l| !l.translation().is_empty() || l.unconfirmed || l.original_span().is_some())
        .filter(|l| session.edit_lock(l.id).is_none())
        .map(|l| l.id)
        .collect();
    let touch_list: Vec<LineId> = touches.iter().copied().collect();
    session.run(Command::new(
        b"Turning off translator mode",
        session.revision(),
        touches,
        true,
        move |doc| {
            doc.remove_script_info(b"TLMode");
            if let Some(style) = doc.script_info(b"TLMode Style").map(|b| b.to_vec()) {
                doc.remove_style(&style);
                doc.remove_script_info(b"TLMode Style");
            }
            for id in touch_list {
                if !edit_line(doc, id, |l| {
                    if !l.translation().is_empty() {
                        l.text = l.take_translation();
                    }
                    l.unconfirmed = false;
                }) {
                    return false;
                }
            }
            true
        },
    ))
}

fn trim_right_ws(mut s: &[u8]) -> &[u8] {
    while let Some(&last) = s.last() {
        if matches!(last, b' ' | b'\t' | b'\r' | b'\n') {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn is_legacy_number(s: &[u8]) -> bool {
    s.iter().all(|&b| b.is_ascii_digit())
}

fn newline_tokens(text: &[u8]) -> Vec<&[u8]> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < text.len() {
        let j = memchr::memchr(b'\n', &text[i..])
            .map(|rel| i + rel)
            .unwrap_or(text.len());
        if j > i {
            out.push(&text[i..j]);
        }
        i = j + 1;
    }
    out
}

fn pasted_entries(text: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
    let mut out = Vec::new();
    let all = newline_tokens(text);
    if extension.eq_ignore_ascii_case(b"srt") {
        let mut block: Vec<u8> = Vec::new();
        for &tok in all.iter().skip(1) {
            let line = trim_right_ws(tok);
            if is_legacy_number(line) {
                if !block.is_empty() {
                    out.push(trim_right_ws(&block).to_vec());
                    block.clear();
                }
            } else {
                block.extend_from_slice(line);
                block.extend_from_slice(b"\r\n");
            }
        }
        if !block.is_empty() {
            out.push(trim_right_ws(&block).to_vec());
        }
        return out;
    }
    for tok in all {
        if extension.eq_ignore_ascii_case(b"ass") && !tok.starts_with(b"Dialogue") {
            continue;
        }
        out.push(tok.to_vec());
    }
    out
}

fn entry_to_line(raw: &[u8], format: SubtitleFormat, conversion: &PasteConversion) -> Line {
    if (raw.starts_with(b"Dialogue:") || raw.starts_with(b"Comment:"))
        && let Some(parsed) = parse_clipboard_rows(raw, format, conversion, false)
            .into_iter()
            .next()
    {
        return parsed;
    }
    if let Some(rest) = strip_srt_timing_prefix(raw) {
        let mut line = Line {
            style: conversion.style.as_slice().into(),
            ..Line::default()
        };
        let mut text = Vec::new();
        for (idx, part) in rest.split(|&b| b == b'\n').enumerate() {
            let clean = part.strip_suffix(b"\r").unwrap_or(part);
            if idx > 0 {
                text.extend_from_slice(b"\\N");
            }
            text.extend_from_slice(clean);
        }
        line.text = text;
        return line;
    }
    let clean = raw.strip_suffix(b"\r").unwrap_or(raw);
    let mut line = Line {
        style: conversion.style.as_slice().into(),
        ..Line::default()
    };
    let mut text = conversion.prefix.clone();
    text.extend_from_slice(clean);
    line.text = text;
    line
}

fn strip_srt_timing_prefix(raw: &[u8]) -> Option<&[u8]> {
    let nl = memchr::memchr(b'\n', raw)?;
    let first = raw[..nl].strip_suffix(b"\r").unwrap_or(&raw[..nl]);
    if first.windows(5).any(|w| w == b" --> ") {
        Some(&raw[nl + 1..])
    } else {
        None
    }
}

pub fn paste_translation(
    session: &mut DocumentSession,
    file_text: &[u8],
    extension: &[u8],
    visible: Option<&dyn Fn(LineId) -> bool>,
    conversion: &PasteConversion,
) -> Result<(), CommandRefusal> {
    let format = session.document().parts().format;
    if format != SubtitleFormat::Ass {
        return Err(CommandRefusal::Invalid);
    }
    let entries = pasted_entries(file_text, extension);
    let shown: Vec<LineId> = session
        .document()
        .lines()
        .filter(|l| visible.is_none_or(|f| f(l.id)))
        .map(|l| l.id)
        .collect();

    let styles = document_styles(session.document());
    let style_name = if styles.iter().any(|(n, _)| n.as_slice() == b"Default") || styles.is_empty()
    {
        b"Default".to_vec()
    } else {
        styles[0].0.clone()
    };

    let mut translations: Vec<(LineId, Vec<u8>)> = Vec::new();
    let mut appended: Vec<Line> = Vec::new();
    let mut touches: BTreeSet<LineId> = BTreeSet::new();

    for (k, entry) in entries.iter().enumerate() {
        let mut parsed = entry_to_line(entry, format, conversion);
        if k < shown.len() {
            translations.push((shown[k], parsed.text));
            touches.insert(shown[k]);
        } else {
            parsed.start.value = DocumentTime::default();
            parsed.end.value = DocumentTime::default();
            parsed.style = style_name.as_slice().into();
            let text = std::mem::take(&mut parsed.text);
            parsed.set_translation(text);
            appended.push(parsed);
        }
    }

    session.run_on_unlocked(Command::new(
        b"Pasting translation",
        session.revision(),
        touches,
        true,
        move |doc| {
            for (id, text) in translations {
                if !edit_line(doc, id, |l| l.set_translation(text)) {
                    return false;
                }
            }
            for line in appended {
                if append_shared(doc, line).is_none() {
                    return false;
                }
            }
            turn_on_translation_mode(doc) && doc.set_script_info(b"TLMode Showtl", b"Yes".to_vec())
        },
    ))
}

#[derive(Clone)]
struct TlRow {
    id: Option<LineId>,
    line: Line,
    visible: bool,
    changed: bool,
}

fn row_with_offset(rows: &[TlRow], i: usize, delta: isize) -> Option<usize> {
    if i > rows.len() {
        return None;
    }
    if delta <= 0 {
        return (delta == 0).then_some(i);
    }
    let mut shown = 0isize;
    for (k, row) in rows.iter().enumerate().skip(i + 1) {
        if row.visible {
            shown += 1;
        }
        if shown == delta {
            return Some(k);
        }
    }
    None
}

pub fn move_translation(
    session: &mut DocumentSession,
    mv: TranslationMove,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let document = session.document();
    if document.script_info(b"TLMode") != Some(b"Yes")
        || document.script_info(b"TLMode Showtl") != Some(b"Yes")
    {
        return Err(CommandRefusal::Invalid);
    }

    let mut rows: Vec<TlRow> = Vec::new();
    let mut selected: Vec<usize> = Vec::new();
    for line in document.lines() {
        if session.selection().selected.contains(&line.id) {
            selected.push(rows.len());
        }
        rows.push(TlRow {
            id: Some(line.id),
            line: (**line).clone(),
            visible: visible.is_none_or(|f| f(line.id)),
            changed: false,
        });
    }
    if selected.is_empty() {
        return Err(CommandRefusal::Invalid);
    }

    let mode = mv as i32;
    let first = selected[0];
    let mut count: isize = if selected.len() > 1 {
        (selected[1] - first) as isize
    } else {
        1
    };

    if mode < 3 {
        if mode == 2 {
            let mut blank = rows[first].clone();
            blank.id = None;
            blank.line.text.clear();
            blank.changed = true;
            for _ in 0..count.max(0) {
                rows.insert(first, blank.clone());
            }
        }
        for i in first..rows.len() {
            if !rows[i].visible {
                continue;
            }
            let next = row_with_offset(&rows, i, 1);
            let last = row_with_offset(&rows, i, count);
            if i < first + count.max(0) as usize {
                if mode == 1 {
                    if let Some(next_idx) = next {
                        let first_tl = rows[first].line.translation().to_vec();
                        let next_tl = rows[next_idx].line.translation().to_vec();
                        let mut joined = first_tl;
                        if !joined.is_empty() && !next_tl.is_empty() {
                            joined.extend_from_slice(b"\\N");
                        }
                        joined.extend_from_slice(&next_tl);
                        rows[first].line.set_translation(joined);
                        rows[first].changed = true;
                        if i != first
                            && let Some(last_idx) = last
                        {
                            let tr = rows[last_idx].line.translation().to_vec();
                            rows[i].line.set_translation(tr);
                            rows[i].changed = true;
                        }
                    }
                } else if let Some(last_idx) = last {
                    let tr = rows[last_idx].line.translation().to_vec();
                    rows[i].line.set_translation(tr);
                    rows[i].changed = true;
                }
            } else if let Some(last_idx) = last {
                let tr = rows[last_idx].line.translation().to_vec();
                rows[i].line.set_translation(tr);
                rows[i].changed = true;
            } else if !rows[i].line.text.is_empty() {
                count -= 1;
            }
        }
        if count > 0 {
            let drop_n = (count as usize).min(rows.len());
            rows.truncate(rows.len() - drop_n);
        }
    } else {
        let tl_style = document
            .script_info(b"TLMode Style")
            .map(|b| b.to_vec())
            .unwrap_or_default();
        let blank = TlRow {
            id: None,
            line: Line {
                style: tl_style.into(),
                ..Line::default()
            },
            visible: true,
            changed: true,
        };
        for _ in 0..count.max(0) {
            rows.push(blank.clone());
        }
        let mut once = true;
        let mut i = rows.len();
        while i > first {
            i -= 1;
            if i < first + count.max(0) as usize {
                if mode == 3 {
                    rows[i].line.clear_translation();
                    rows[i].changed = true;
                } else {
                    if mode == 4 {
                        let into = first + count.max(0) as usize;
                        if once {
                            rows[into].line.start = rows[first].line.start.clone();
                            once = false;
                        }
                        let mut combined = rows[i].line.text.clone();
                        combined.extend_from_slice(b"\\N");
                        combined.extend_from_slice(&rows[into].line.text);
                        rows[into].line.text = combined;
                        rows[into].changed = true;
                        count -= 1;
                    }
                    rows.remove(i);
                }
            } else {
                let src = i - count.max(0) as usize;
                let tr = rows[src].line.translation().to_vec();
                rows[i].line.set_translation(tr);
                rows[i].changed = true;
            }
        }
    }

    let kept: BTreeSet<LineId> = rows.iter().filter_map(|r| r.id).collect();
    let mut touches: BTreeSet<LineId> = BTreeSet::new();
    for line in document.lines() {
        if !kept.contains(&line.id) {
            touches.insert(line.id);
        }
    }
    for row in &rows {
        if let Some(id) = row.id
            && row.changed
        {
            touches.insert(id);
        }
    }

    let active_row = first.min(rows.len().saturating_sub(1));
    let mut active: Option<LineId> = None;
    let touches_clone = touches.clone();
    session.run(Command::new(
        b"Moving translation text",
        session.revision(),
        touches,
        true,
        |doc| {
            for &id in &touches_clone {
                if !kept.contains(&id) && !doc.remove_line(id) {
                    return false;
                }
            }
            let mut ids: Vec<Option<LineId>> = rows.iter().map(|r| r.id).collect();
            for (i, row) in rows.iter().enumerate() {
                if let Some(id) = row.id {
                    if row.changed
                        && !edit_line(doc, id, |l| {
                            l.set_translation(row.line.translation().to_vec());
                            l.text = row.line.text.clone();
                            l.start = row.line.start.clone();
                        })
                    {
                        return false;
                    }
                    continue;
                }
                let before = ids[i + 1..].iter().flatten().next().copied();
                let added = match before {
                    Some(b) => insert_shared_before(doc, b, row.line.clone()),
                    None => append_shared(doc, row.line.clone()),
                };
                let Some(added) = added else {
                    return false;
                };
                ids[i] = Some(added);
            }
            if active_row < ids.len() {
                active = ids[active_row];
            }
            true
        },
    ))?;

    if let Some(id) = active {
        session.set_selection(Selection {
            active: Some(id),
            selected: [id].into_iter().collect(),
            anchor: Some(id),
            extent: None,
        });
    }
    Ok(())
}
