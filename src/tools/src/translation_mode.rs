use hikari_ass::{PasteConversion, line_from_raw};
use hikari_document::{
    Command, CommandRefusal, DocumentSession, InvalidCommitPolicy, Selection, SubtitleDocument,
};
use hikari_subtitle::{
    DocumentTime, Line, LineId, SharedLine, SubtitleFormat, decode_styles, style_raw_fields,
};
use std::collections::BTreeSet;

/// Whether each line of `document` holds an original and its translation (`TLMode: Yes`).
pub fn translation_mode_on(document: &SubtitleDocument) -> bool {
    document.script_info(b"TLMode") == Some(b"Yes")
}

/// Turns on translator mode directly on `document`: adds `TLmode` (or `TLmode1`, ...) with alignment 8 and sets `TLMode: Yes`.
pub fn turn_on_translation_mode(document: &mut SubtitleDocument) -> bool {
    if document.script_info(b"TLMode").is_none() {
        let styles = decode_styles(document);
        if !styles.is_empty() {
            let mut tl = styles
                .iter()
                .find(|s| s.name == b"Default")
                .unwrap_or(&styles[0])
                .clone();
            for i in 0..=styles.len() {
                let mut name = b"TLmode".to_vec();
                if i > 0 {
                    name.extend_from_slice(i.to_string().as_bytes());
                }
                if !styles.iter().any(|s| s.name == name) {
                    tl.name = name.clone();
                    if !document.set_script_info(b"TLMode Style", name) {
                        return false;
                    }
                    break;
                }
            }
            tl.alignment = b"8".to_vec();
            document.append_style(style_raw_fields(&tl));
        }
    }
    document.set_script_info(b"TLMode", b"Yes".to_vec())
}

/// Turns on translator mode as one undo step; refused when already on or when the format is not ASS.
pub fn turn_on_translation_mode_step(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    let doc = session.document();
    if translation_mode_on(doc) || doc.parts().format != SubtitleFormat::Ass {
        return Err(CommandRefusal::Invalid);
    }
    let revision = session.revision();
    session.run(Command {
        name: b"Turning on translator mode".to_vec(),
        expected_revision: revision,
        touches: BTreeSet::new(),
        keep_groups: true,
        apply: turn_on_translation_mode,
    })
}

/// Turns off translator mode, promoting each translation into `text`, clearing `unconfirmed`, and removing `TLMode` / its style.
pub fn turn_off_translation_mode(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    if !translation_mode_on(session.document()) {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = session
        .document()
        .lines()
        .filter(|line| {
            let translated = !line.translation().is_empty()
                || line.unconfirmed
                || line.original_span().is_some();
            translated && session.edit_lock(line.id).is_none()
        })
        .map(|line| line.id)
        .collect();
    let revision = session.revision();
    let change_version = session.next_change_version();
    let touches_for_apply = touches.clone();
    session.run(Command {
        name: b"Turning off translator mode".to_vec(),
        expected_revision: revision,
        touches,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            d.remove_script_info(b"TLMode");
            if let Some(style) = d.script_info(b"TLMode Style").map(|s| s.to_vec()) {
                d.remove_style(&style);
                d.remove_script_info(b"TLMode Style");
            }
            for id in touches_for_apply {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                if !next.translation().is_empty() {
                    next.text = next.take_translation();
                }
                next.unconfirmed = false;
                next.edited = true;
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })
}

/// Flips `unconfirmed` on every active/selected line in one undo step, committing any overlapping draft first.
pub fn toggle_unconfirmed(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    if !translation_mode_on(session.document()) {
        return Err(CommandRefusal::Invalid);
    }
    let mut lines: BTreeSet<LineId> = session.selection().selected.clone();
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
    let revision = session.revision();
    let change_version = session.next_change_version();
    let lines_for_apply = lines.clone();
    session.run_on_unlocked(Command {
        name: b"Mark unconfirmed".to_vec(),
        expected_revision: revision,
        touches: lines,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            for id in lines_for_apply {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.unconfirmed = !next.unconfirmed;
                next.edited = true;
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            true
        },
    })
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

fn pasted_entries(text: &[u8], extension: &[u8]) -> Vec<Vec<u8>> {
    let mut all: Vec<&[u8]> = Vec::new();
    let mut i = 0;
    while i < text.len() {
        let j = memchr::memchr(b'\n', &text[i..])
            .map(|r| i + r)
            .unwrap_or(text.len());
        if j > i {
            all.push(&text[i..j]);
        }
        i = j + 1;
    }
    let mut out = Vec::new();
    if extension.eq_ignore_ascii_case(b"srt") {
        let mut block = Vec::new();
        for &raw in all.iter().skip(1) {
            let line = trim_right_ws(raw);
            if line.iter().all(u8::is_ascii_digit) {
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
    for token in all {
        if !(extension.eq_ignore_ascii_case(b"ass") && !token.starts_with(b"Dialogue")) {
            out.push(token.to_vec());
        }
    }
    out
}

/// Pastes translation lines onto the shown lines (appending leftovers), turning on translator mode with `TLMode Showtl: Yes`.
pub fn paste_translation(
    session: &mut DocumentSession,
    file_text: &[u8],
    extension: &[u8],
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    if session.document().parts().format != SubtitleFormat::Ass {
        return Err(CommandRefusal::Invalid);
    }
    let entries = pasted_entries(file_text, extension);
    let shown: Vec<LineId> = session
        .document()
        .lines()
        .filter(|l| visible.is_none_or(|v| v(l.id)))
        .map(|l| l.id)
        .collect();
    let styles = decode_styles(session.document());
    let style_name = if styles.iter().any(|s| s.name == b"Default") || styles.is_empty() {
        b"Default".to_vec()
    } else {
        styles[0].name.clone()
    };
    let conversion = PasteConversion::default();
    let mut translations: Vec<(LineId, Vec<u8>)> = Vec::new();
    let mut appended: Vec<Line> = Vec::new();
    let mut touched = BTreeSet::new();
    for (k, entry) in entries.iter().enumerate() {
        let mut parsed = line_from_raw(entry, SubtitleFormat::Ass, &conversion);
        if k < shown.len() {
            translations.push((shown[k], parsed.text));
            touched.insert(shown[k]);
        } else {
            parsed.start.value = DocumentTime::default();
            parsed.end.value = DocumentTime::default();
            parsed.style = style_name.as_slice().into();
            let text = std::mem::take(&mut parsed.text);
            parsed.set_translation(text);
            appended.push(parsed);
        }
    }
    let revision = session.revision();
    let change_version = session.next_change_version();
    let appended: Vec<SharedLine> = appended
        .into_iter()
        .map(|line| {
            SharedLine::new(Line {
                change_version,
                ..line
            })
        })
        .collect();
    session.run_on_unlocked(Command {
        name: b"Pasting translation".to_vec(),
        expected_revision: revision,
        touches: touched,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            for (id, text) in translations {
                let Some(existing) = d.line(id) else {
                    return false;
                };
                let mut next = (**existing).clone();
                next.set_translation(text);
                next.edited = true;
                next.change_version = change_version;
                if !d.replace_line(SharedLine::new(next)) {
                    return false;
                }
            }
            if !appended.is_empty() && d.append_lines(&appended).is_none() {
                return false;
            }
            turn_on_translation_mode(d) && d.set_script_info(b"TLMode Showtl", b"Yes".to_vec())
        },
    })
}

/// Result of splitting override blocks from an original line into a translation box; `caret` is in UTF-16 code units.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MovedTags {
    pub original: Vec<u8>,
    pub translation: Vec<u8>,
    pub caret: usize,
}

fn mid_slice(s: &[u8], first: usize, count: Option<usize>) -> &[u8] {
    if first > s.len() {
        return &[];
    }
    match count {
        Some(n) => &s[first..first.saturating_add(n).min(s.len())],
        None => &s[first..],
    }
}

fn sub_string_wx(s: &[u8], from: usize, to: usize) -> &[u8] {
    let count = if to + 1 >= from {
        Some(to + 1 - from)
    } else {
        None
    };
    mid_slice(s, from, count)
}

fn remove_joined_blocks(s: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut at = 0;
    while at < s.len() {
        if let Some(pos) = s[at..].windows(2).position(|w| w == b"}{") {
            out.extend_from_slice(&s[at..at + pos]);
            at += pos + 2;
        } else {
            out.extend_from_slice(&s[at..]);
            break;
        }
    }
    out
}

fn utf16_length(s: &[u8]) -> usize {
    let mut n = 0usize;
    for &c in s {
        if (c & 0xC0) != 0x80 {
            n += 1;
        }
        if (c & 0xF8) == 0xF0 {
            n += 1;
        }
    }
    n
}

/// Splits override blocks into `translation` and the rest into `original`; returns `None` when `source` holds no `}`.
pub fn move_tags_from_original(source: &[u8]) -> Option<MovedTags> {
    let text = remove_joined_blocks(source);
    let mut getr = memchr::memchr(b'}', &text)?;
    let mut brackets = memchr::memchr(b'{', &text);
    let mut rest = if text.len() > getr + 1 {
        text[getr + 1..].to_vec()
    } else {
        Vec::new()
    };
    let mut out = MovedTags::default();
    let mut pos = 0usize;
    if text.starts_with(b"{") {
        out.translation.extend_from_slice(&text[..=getr]);
        pos = out.translation.len();
    } else if let Some(b) = brackets
        && b > 0
    {
        out.original.extend_from_slice(&text[..b]);
        out.translation
            .extend_from_slice(sub_string_wx(&text, b, getr));
    } else {
        out.original.extend_from_slice(&text[..=getr]);
    }
    loop {
        brackets = memchr::memchr(b'{', &rest);
        let next_getr = memchr::memchr(b'}', &rest);
        let (Some(b), Some(g)) = (brackets, next_getr) else {
            out.original.extend_from_slice(&rest);
            break;
        };
        getr = g;
        out.original.extend_from_slice(&rest[..b]);
        out.translation
            .extend_from_slice(sub_string_wx(&rest, b, getr));
        if rest.len() > getr + 1 {
            rest = rest[getr + 1..].to_vec();
        } else {
            break;
        }
    }
    out.caret = utf16_length(&out.translation[..pos]);
    Some(out)
}

/// Tracks whether the Grid shows `"Original text"` and `"Translation"` columns in place of `"Text"`.
#[derive(Debug, Clone, Default)]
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
        self.tl_mode = document.script_info(b"TLMode").map(|v| v.to_vec());
    }

    pub fn observe(&mut self, document: &SubtitleDocument, show_original_setting: bool) -> bool {
        let tl_mode = document.script_info(b"TLMode").map(|v| v.to_vec());
        let showtl = document.script_info(b"TLMode Showtl") == Some(b"Yes");
        let on = tl_mode.as_deref() == Some(b"Yes");
        if !self.seen {
            self.shown = on && (showtl || show_original_setting);
        } else if tl_mode != self.tl_mode {
            self.shown = showtl || (on && show_original_setting);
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

    pub const fn shown(&self) -> bool {
        self.shown
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(i32)]
pub enum TranslationMove {
    DeleteTranslationLine = 0,
    JoinTranslation = 1,
    AddOriginalLine = 2,
    AddTranslationLine = 3,
    JoinOriginal = 4,
    DeleteOriginalLine = 5,
}

#[derive(Clone)]
struct MoveRow {
    id: Option<LineId>,
    line: Line,
    visible: bool,
    changed: bool,
}

fn row_with_offset(rows: &[MoveRow], i: usize, delta: i32) -> Option<usize> {
    if i > rows.len() {
        return None;
    }
    if delta <= 0 {
        return (delta == 0).then_some(i);
    }
    let mut shown = 0i32;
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

/// Shifts/joins/adds/deletes original or translation rows while in translator mode with original columns shown.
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
    let mut rows: Vec<MoveRow> = Vec::new();
    let mut selected: Vec<usize> = Vec::new();
    for line in document.lines() {
        if session.selection().selected.contains(&line.id) {
            selected.push(rows.len());
        }
        rows.push(MoveRow {
            id: Some(line.id),
            line: (**line).clone(),
            visible: visible.is_none_or(|v| v(line.id)),
            changed: false,
        });
    }
    if selected.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let mode = mv as i32;
    let first = selected[0];
    let mut count = if selected.len() > 1 {
        (selected[1] - first) as i32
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
        let span = count.max(0) as usize;
        for i in first..rows.len() {
            if !rows[i].visible {
                continue;
            }
            let next = row_with_offset(&rows, i, 1);
            let last = row_with_offset(&rows, i, count);
            if i < first + span {
                if mode == 1 {
                    if let Some(n) = next {
                        let mut combined = rows[first].line.translation().to_vec();
                        if !combined.is_empty() && !rows[n].line.translation().is_empty() {
                            combined.extend_from_slice(b"\\N");
                        }
                        combined.extend_from_slice(rows[n].line.translation());
                        rows[first].line.set_translation(combined);
                        rows[first].changed = true;
                        if i != first
                            && let Some(l) = last
                        {
                            let tr = rows[l].line.translation().to_vec();
                            rows[i].line.set_translation(tr);
                            rows[i].changed = true;
                        }
                    }
                } else if let Some(l) = last {
                    let tr = rows[l].line.translation().to_vec();
                    rows[i].line.set_translation(tr);
                    rows[i].changed = true;
                }
            } else if let Some(l) = last {
                let tr = rows[l].line.translation().to_vec();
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
        let mut blank = MoveRow {
            id: None,
            line: Line::default(),
            visible: true,
            changed: true,
        };
        blank.line.style = document
            .script_info(b"TLMode Style")
            .unwrap_or_default()
            .into();
        for _ in 0..count.max(0) {
            rows.push(blank.clone());
        }
        let mut once = true;
        let mut i = rows.len();
        while i > first {
            i -= 1;
            let span = count.max(0) as usize;
            if i < first + span {
                if mode == 3 {
                    rows[i].line.clear_translation();
                    rows[i].changed = true;
                } else {
                    if mode == 4 {
                        let into = first + span;
                        if once {
                            rows[into].line.start = rows[first].line.start.clone();
                            once = false;
                        }
                        let mut merged = rows[i].line.text.clone();
                        merged.extend_from_slice(b"\\N");
                        merged.extend_from_slice(&rows[into].line.text);
                        rows[into].line.text = merged;
                        rows[into].changed = true;
                        count -= 1;
                    }
                    rows.remove(i);
                }
            } else {
                let src = rows[i - span].line.translation().to_vec();
                rows[i].line.set_translation(src);
                rows[i].changed = true;
            }
        }
    }
    let mut kept = BTreeSet::new();
    let mut touched = BTreeSet::new();
    for r in &rows {
        if let Some(id) = r.id {
            kept.insert(id);
            if r.changed {
                touched.insert(id);
            }
        }
    }
    for line in document.lines() {
        if !kept.contains(&line.id) {
            touched.insert(line.id);
        }
    }
    let active_row = first.min(rows.len().saturating_sub(1));
    let mut active_out: Option<LineId> = None;
    let revision = session.revision();
    let change_version = session.next_change_version();
    let touched_for_apply = touched.clone();
    session.run(Command {
        name: b"Moving translation text".to_vec(),
        expected_revision: revision,
        touches: touched,
        keep_groups: true,
        apply: |d: &mut SubtitleDocument| {
            for id in &touched_for_apply {
                if !kept.contains(id) && !d.remove_line(*id) {
                    return false;
                }
            }
            let mut ids: Vec<Option<LineId>> = rows.iter().map(|r| r.id).collect();
            for (i, r) in rows.iter().enumerate() {
                if let Some(id) = r.id {
                    if r.changed {
                        let Some(existing) = d.line(id) else {
                            return false;
                        };
                        let mut next = (**existing).clone();
                        next.set_translation(r.line.translation().to_vec());
                        next.text = r.line.text.clone();
                        next.start = r.line.start.clone();
                        next.edited = true;
                        next.change_version = change_version;
                        if !d.replace_line(SharedLine::new(next)) {
                            return false;
                        }
                    }
                    continue;
                }
                let before = ids[i + 1..].iter().find_map(|&id| id);
                let mut new_line = r.line.clone();
                new_line.change_version = change_version;
                let shared = SharedLine::new(new_line);
                let added = match before {
                    Some(b) => d.insert_line_before(b, &shared),
                    None => d.append_line(&shared),
                };
                let Some(new_id) = added else {
                    return false;
                };
                ids[i] = Some(new_id);
            }
            if active_row < ids.len() {
                active_out = ids[active_row];
            }
            true
        },
    })?;
    if let Some(active) = active_out {
        session.set_selection(Selection {
            active: Some(active),
            selected: BTreeSet::from([active]),
            anchor: Some(active),
            extent: None,
        });
    }
    Ok(())
}
