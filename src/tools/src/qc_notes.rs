use std::collections::{BTreeMap, BTreeSet};

use hikari_ass::ass_time_text;
use hikari_document::SubtitleDocument;
use hikari_settings::{Hub, SetError, Settings, SettingsStorage, WindowId, ids};
use hikari_subtitle::{Line, LineId, PropertyRecord, PropertySlot, Record, SectionKind};

use crate::line_runs::RunCache;

/// Default section for QC notes written before any `[Section]` header.
pub const QC_GENERAL_SECTION: &[u8] = b"General";

const KEY_PREFIX: &[u8] = b"Hikari QC ";
const NEAREST_START_LIMIT_MS: i64 = 15_000;

/// One QC note anchored to a video timestamp, section, state, and `\N`-joined text.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QcNote {
    pub ms: i64,
    pub section: Vec<u8>,
    pub done: bool,
    pub text: Vec<u8>,
}

/// Result of importing incoming QC notes into an existing note list.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct QcImport {
    pub notes: Vec<QcNote>,
    pub added: usize,
    pub skipped: usize,
}

fn is_blank_byte(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\r')
}

fn trimmed(mut s: &[u8]) -> &[u8] {
    while let Some(&first) = s.first() {
        if is_blank_byte(first) {
            s = &s[1..];
        } else {
            break;
        }
    }
    while let Some(&last) = s.last() {
        if is_blank_byte(last) {
            s = &s[..s.len() - 1];
        } else {
            break;
        }
    }
    s
}

fn parse_i64(digits: &[u8]) -> Option<i64> {
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse::<i64>().ok()
}

fn take_digits<'a>(s: &mut &'a [u8]) -> &'a [u8] {
    let n = s.iter().take_while(|b| b.is_ascii_digit()).count();
    let digits = &s[..n];
    *s = &s[n..];
    digits
}

fn take_time(s: &mut &[u8]) -> Option<i64> {
    let mut rest = *s;
    let mut parts = Vec::with_capacity(3);
    while parts.len() < 3 {
        let mut after = rest;
        if !parts.is_empty() {
            if after.first() != Some(&b':') {
                break;
            }
            after = &after[1..];
        }
        let Some(part) = parse_i64(take_digits(&mut after)) else {
            break;
        };
        parts.push(part);
        rest = after;
    }
    if parts.len() < 2 {
        return None;
    }
    let mut fraction = 0i64;
    if rest.len() > 1 && rest[0] == b'.' && rest[1].is_ascii_digit() {
        rest = &rest[1..];
        let digits = take_digits(&mut rest);
        let mut ms = [b'0'; 3];
        let copy_len = digits.len().min(3);
        ms[..copy_len].copy_from_slice(&digits[..copy_len]);
        fraction = parse_i64(&ms)?;
    }
    if parts.len() == 2 {
        parts.insert(0, 0);
    }
    *s = rest;
    Some(((parts[0] * 60 + parts[1]) * 60 + parts[2]) * 1000 + fraction)
}

fn section_name(name: &[u8]) -> Vec<u8> {
    let mut out = trimmed(name).to_vec();
    for b in &mut out {
        if *b == b',' {
            *b = b' ';
        }
    }
    if out.is_empty() {
        QC_GENERAL_SECTION.to_vec()
    } else {
        out
    }
}

fn note_text(mut rest: &[u8]) -> &[u8] {
    loop {
        rest = trimmed(rest);
        if matches!(rest.first(), Some(b'-' | b':' | b'.')) {
            rest = &rest[1..];
        } else if let Some(after) = rest
            .strip_prefix("–".as_bytes())
            .or_else(|| rest.strip_prefix("—".as_bytes()))
        {
            rest = after;
        } else {
            return rest;
        }
    }
}

fn split_lines(mut text: &[u8]) -> Vec<&[u8]> {
    let mut lines = Vec::new();
    while !text.is_empty() {
        let (mut line, next) = match text.iter().position(|&b| b == b'\n') {
            Some(pos) => (&text[..pos], &text[pos + 1..]),
            None => (text, &[][..]),
        };
        if line.ends_with(b"\r") {
            line = &line[..line.len() - 1];
        }
        lines.push(line);
        text = next;
    }
    lines
}

fn is_mpvqc(lines: &[&[u8]]) -> bool {
    lines
        .iter()
        .any(|l| l.starts_with(b"generator") && l.windows(5).any(|w| w == b"mpvQC"))
}

fn parse_mpvqc(lines: &[&[u8]]) -> Vec<QcNote> {
    let mut notes = Vec::new();
    for &line in lines {
        let Some(mut rest) = line.strip_prefix(b"[") else {
            continue;
        };
        let Some(ms) = take_time(&mut rest) else {
            continue;
        };
        let Some(rest) = rest.strip_prefix(b"] [") else {
            continue;
        };
        let Some(close) = rest.iter().position(|&b| b == b']') else {
            continue;
        };
        notes.push(QcNote {
            ms,
            section: section_name(&rest[..close]),
            done: false,
            text: trimmed(&rest[close + 1..]).to_vec(),
        });
    }
    notes
}

fn parse_note_browser(lines: &[&[u8]]) -> Vec<QcNote> {
    let mut notes = Vec::new();
    let mut section = QC_GENERAL_SECTION.to_vec();
    let mut current: Option<QcNote> = None;
    let mut previous_indented = false;
    let mut blank_kept = false;
    for &line in lines {
        let mut rest = line;
        let ms = if line.first().is_some_and(u8::is_ascii_digit) {
            take_time(&mut rest)
        } else {
            None
        };
        if let Some(ms) = ms {
            if let Some(note) = current.take() {
                notes.push(note);
            }
            current = Some(QcNote {
                ms,
                section: section.clone(),
                done: false,
                text: note_text(rest).to_vec(),
            });
            previous_indented = false;
            blank_kept = false;
            continue;
        }
        if line.starts_with(b"[") {
            if let Some(note) = current.take() {
                notes.push(note);
            }
            if let Some(close) = line.iter().position(|&b| b == b']')
                && close + 1 == line.len()
            {
                section = section_name(&line[1..close]);
            }
            continue;
        }
        if trimmed(line).is_empty() {
            if current.is_some() && previous_indented {
                blank_kept = true;
            } else if let Some(note) = current.take() {
                notes.push(note);
            }
            continue;
        }
        let Some(note) = current.as_mut() else {
            continue;
        };
        if blank_kept {
            note.text.extend_from_slice(b"\\N");
        }
        note.text.extend_from_slice(b"\\N");
        note.text.extend_from_slice(trimmed(line));
        previous_indented = is_blank_byte(line[0]);
        blank_kept = false;
    }
    if let Some(note) = current {
        notes.push(note);
    }
    notes
}

fn is_note_key(key: &[u8]) -> bool {
    let Some(rest) = key.strip_prefix(KEY_PREFIX) else {
        return false;
    };
    !rest.is_empty() && rest.iter().all(u8::is_ascii_digit)
}

fn note_from_value(mut value: &[u8]) -> Option<QcNote> {
    let mut field = || {
        let comma = value.iter().position(|&b| b == b',')?;
        let part = &value[..comma];
        value = &value[comma + 1..];
        Some(part)
    };
    let time = field()?;
    let section = field()?;
    let state = field()?;
    let done = match state {
        b"open" => false,
        b"done" => true,
        _ => return None,
    };
    let mut t = trimmed(time);
    let ms = take_time(&mut t)?;
    if !t.is_empty() {
        return None;
    }
    Some(QcNote {
        ms,
        section: section_name(section),
        done,
        text: value.to_vec(),
    })
}

fn value_of(note: &QcNote) -> Vec<u8> {
    let mut out = ass_time_text(note.ms).into_bytes();
    out.push(b',');
    out.extend_from_slice(&section_name(&note.section));
    out.push(b',');
    out.extend_from_slice(if note.done { b"done" } else { b"open" });
    out.push(b',');
    out.extend_from_slice(&note.text);
    out
}

fn sort_by_time(notes: &mut [QcNote]) {
    notes.sort_by_key(|note| note.ms);
}

fn script_info_properties(document: &SubtitleDocument) -> Vec<&PropertyRecord> {
    let mut out = Vec::new();
    for section in document.parts().sections.iter() {
        if section.kind != SectionKind::ScriptInfo {
            continue;
        }
        for record in section.records.iter() {
            if let Record::Property(property) = record {
                out.push(property.as_ref());
            }
        }
    }
    out
}

fn same_note(a: &QcNote, b: &QcNote) -> bool {
    a.ms == b.ms && a.section == b.section && a.text == b.text
}

/// Parses Note Browser or mpvQC text into time-ordered QC notes.
pub fn parse_qc_note_text(text: &[u8]) -> Vec<QcNote> {
    let lines = split_lines(text);
    let mut notes = if is_mpvqc(&lines) {
        parse_mpvqc(&lines)
    } else {
        parse_note_browser(&lines)
    };
    sort_by_time(&mut notes);
    notes
}

/// Formats QC notes in Note Browser's `[Section]` / `h:mm:ss(.cc) - text` layout.
pub fn format_qc_note_text(notes: &[QcNote]) -> Vec<u8> {
    let mut sections: Vec<Vec<u8>> = Vec::new();
    for note in notes {
        let name = section_name(&note.section);
        if !sections.contains(&name) {
            sections.push(name);
        }
    }
    let mut ordered = notes.to_vec();
    sort_by_time(&mut ordered);
    let mut out = Vec::new();
    for section in &sections {
        if !out.is_empty() {
            out.push(b'\n');
        }
        out.push(b'[');
        out.extend_from_slice(section);
        out.extend_from_slice(b"]\n");
        for note in &ordered {
            if &section_name(&note.section) != section {
                continue;
            }
            out.extend_from_slice(&qc_note_time_text(note.ms));
            out.extend_from_slice(b" - ");
            let mut rest = note.text.as_slice();
            let mut first = true;
            loop {
                let (part, next) = match rest.windows(2).position(|w| w == b"\\N") {
                    Some(pos) => (&rest[..pos], Some(&rest[pos + 2..])),
                    None => (rest, None),
                };
                if !first && !part.is_empty() {
                    out.extend_from_slice(b"    ");
                }
                out.extend_from_slice(part);
                out.push(b'\n');
                match next {
                    Some(n) => {
                        rest = n;
                        first = false;
                    }
                    None => break,
                }
            }
        }
    }
    out
}

/// Normalises a note for storage (centisecond timestamp, sanitised section, `\N`-joined trimmed text).
pub fn normalised_qc_note(mut note: QcNote) -> QcNote {
    note.ms -= note.ms % 10;
    note.section = section_name(&note.section);
    let mut text = Vec::new();
    for line in split_lines(&note.text) {
        if !text.is_empty() {
            text.extend_from_slice(b"\\N");
        }
        text.extend_from_slice(line);
    }
    note.text = trimmed(&text).to_vec();
    note
}

/// Reads valid `Hikari QC <n>` notes from `[Script Info]` in time order.
pub fn document_qc_notes(document: &SubtitleDocument) -> Vec<QcNote> {
    let mut notes = Vec::new();
    for property in script_info_properties(document) {
        if !is_note_key(&property.key) {
            continue;
        }
        if let Some(note) = note_from_value(&property.value) {
            notes.push(note);
        }
    }
    sort_by_time(&mut notes);
    notes
}

/// Writes `notes` as `Hikari QC <n>` keys in time order at the end of `[Script Info]`.
pub fn set_document_qc_notes(document: &mut SubtitleDocument, mut notes: Vec<QcNote>) -> bool {
    if script_info_properties(document).is_empty()
        && !notes.is_empty()
        && !document.set_script_info(b"ScriptType", b"v4.00+".to_vec())
    {
        return false;
    }
    let mut taken: BTreeSet<i64> = BTreeSet::new();
    let mut existing: BTreeMap<Vec<u8>, Vec<usize>> = BTreeMap::new();
    let mut slots: Vec<PropertySlot> = Vec::new();
    for (i, property) in script_info_properties(document).into_iter().enumerate() {
        if is_note_key(&property.key) && note_from_value(&property.value).is_some() {
            let mut key_val = property.key.clone();
            key_val.push(b':');
            key_val.extend_from_slice(&property.value);
            existing.entry(key_val).or_default().push(i);
            continue;
        }
        if is_note_key(&property.key)
            && let Some(num) = parse_i64(&property.key[KEY_PREFIX.len()..])
        {
            taken.insert(num);
        }
        slots.push(PropertySlot {
            from: Some(i),
            property: None,
        });
    }
    if existing.is_empty() && notes.is_empty() {
        return true;
    }
    for note in &mut notes {
        *note = normalised_qc_note(std::mem::take(note));
    }
    sort_by_time(&mut notes);
    let mut n = 0i64;
    for note in &notes {
        loop {
            n += 1;
            if !taken.contains(&n) {
                break;
            }
        }
        let mut key = KEY_PREFIX.to_vec();
        key.extend_from_slice(n.to_string().as_bytes());
        let value = value_of(note);
        let mut lookup = key.clone();
        lookup.push(b':');
        lookup.extend_from_slice(&value);
        if let Some(indices) = existing.get_mut(&lookup)
            && let Some(idx) = indices.pop()
        {
            slots.push(PropertySlot {
                from: Some(idx),
                property: None,
            });
        } else {
            slots.push(PropertySlot {
                from: None,
                property: Some((key, value)),
            });
        }
    }
    document.rearrange_script_info(&slots)
}

/// Merges or replaces `current` QC notes with `incoming`, skipping duplicates and sorting by time.
pub fn import_qc_notes(mut current: Vec<QcNote>, incoming: &[QcNote], replace: bool) -> QcImport {
    let mut out = QcImport::default();
    if replace {
        current.clear();
    }
    let before = current.len();
    for note in incoming {
        let note = normalised_qc_note(note.clone());
        if current[..before].iter().any(|n| same_note(n, &note)) {
            out.skipped += 1;
            continue;
        }
        current.push(note);
        out.added += 1;
    }
    sort_by_time(&mut current);
    out.notes = current;
    out
}

/// Finds the dialogue line anchored to a QC note at `ms` (latest active line, else nearest start within 15 s).
pub fn qc_note_line<'a>(lines: impl IntoIterator<Item = &'a Line>, ms: i64) -> Option<LineId> {
    qc_note_lines(lines, &[ms])
        .pop()
        .flatten()
        .map(|at| at.line)
}

/// The line a QC note belongs to: its row from 0, and its times.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct QcNoteLine {
    pub line: LineId,
    pub row: usize,
    pub start_ms: i64,
    pub end_ms: i64,
}

/// The best Lines for one note so far: the one on screen, and the one that starts nearest.
#[derive(Clone, Copy, Default)]
struct BestLine {
    shown: Option<QcNoteLine>,
    nearest: Option<QcNoteLine>,
}

impl BestLine {
    fn offer_shown(&mut self, at: QcNoteLine) {
        if self.shown.is_none_or(|best| at.start_ms > best.start_ms) {
            self.shown = Some(at);
        }
    }

    fn offer_nearest(&mut self, at: QcNoteLine, time: i64) {
        let distance = (at.start_ms - time).abs();
        if self
            .nearest
            .is_none_or(|best| distance < (best.start_ms - time).abs())
        {
            self.nearest = Some(at);
        }
    }

    fn line(self) -> Option<QcNoteLine> {
        self.shown.or(self.nearest)
    }
}

/// The best line for every note time in `times`, and how many lines there were.
fn best_lines<'a>(
    lines: impl IntoIterator<Item = &'a Line>,
    times: &[i64],
) -> (Vec<BestLine>, usize) {
    debug_assert!(times.is_sorted());
    let mut best = vec![BestLine::default(); times.len()];
    let mut rows = 0;
    for (row, line) in lines.into_iter().enumerate() {
        rows = row + 1;
        if line.comment || line.unparsed {
            continue;
        }
        let at = QcNoteLine {
            line: line.id,
            row,
            start_ms: line.start.value.microseconds() / 1000,
            end_ms: line.end.value.microseconds() / 1000,
        };
        let first_from = |ms: i64| times.partition_point(|&time| time < ms);
        let from = first_from(at.start_ms);
        for best in &mut best[from..first_from(at.end_ms).max(from)] {
            best.offer_shown(at);
        }
        let near = first_from(at.start_ms - NEAREST_START_LIMIT_MS + 1)
            ..first_from(at.start_ms + NEAREST_START_LIMIT_MS);
        for (best, &time) in best[near.clone()].iter_mut().zip(&times[near]) {
            best.offer_nearest(at, time);
        }
    }
    (best, rows)
}

/// [`qc_note_line`] for every note time in `times`, which must be sorted, in one pass over `lines`.
pub fn qc_note_lines<'a>(
    lines: impl IntoIterator<Item = &'a Line>,
    times: &[i64],
) -> Vec<Option<QcNoteLine>> {
    let (best, _) = best_lines(lines, times);
    best.into_iter().map(BestLine::line).collect()
}

struct RunBest {
    rows: usize,
    notes: Vec<(usize, BestLine)>,
}

/// [`qc_note_lines`] of a Document that is asked for again after each edit.
#[derive(Default)]
pub struct QcNoteLines {
    times: Vec<i64>,
    runs: RunCache<RunBest>,
}

impl QcNoteLines {
    pub fn find(
        &mut self,
        document: &SubtitleDocument,
        times: Vec<i64>,
    ) -> Vec<Option<QcNoteLine>> {
        if times != self.times {
            self.runs.clear();
            self.times = times;
        }
        let times = &self.times;
        let mut best = vec![BestLine::default(); times.len()];
        let mut first_row = 0;
        for run in self.runs.refresh(document, |lines| {
            let (best, rows) = best_lines(lines, times);
            let notes = best
                .into_iter()
                .enumerate()
                .filter(|(_, best)| best.line().is_some())
                .collect();
            RunBest { rows, notes }
        }) {
            let in_document = |at: QcNoteLine| QcNoteLine {
                row: first_row + at.row,
                ..at
            };
            for (note, found) in &run.notes {
                if let Some(at) = found.shown {
                    best[*note].offer_shown(in_document(at));
                }
                if let Some(at) = found.nearest {
                    best[*note].offer_nearest(in_document(at), times[*note]);
                }
            }
            first_row += run.rows;
        }
        best.into_iter().map(BestLine::line).collect()
    }
}

/// Formats `ms` as `h:mm:ss` for whole seconds, or `h:mm:ss.cc` otherwise.
pub fn qc_note_time_text(ms: i64) -> Vec<u8> {
    let mut text = ass_time_text(ms).into_bytes();
    if ms % 1000 < 10 {
        text.truncate(text.len().saturating_sub(3));
    }
    text
}

/// Persisted QC notes view preferences stored in `qcNotes.{hideDone,lastSection}`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QcNotesPreferences {
    pub hide_done: bool,
    pub last_section: String,
}

impl Default for QcNotesPreferences {
    fn default() -> Self {
        Self {
            hide_done: false,
            last_section: "General".to_owned(),
        }
    }
}

fn normalize_qc_section(raw: &str) -> String {
    let section = section_name(raw.as_bytes());
    String::from_utf8_lossy(&section).into_owned()
}

/// Reads `qcNotes.{hideDone,lastSection}` fresh from `settings`.
pub fn load_qc_notes_preferences<S: SettingsStorage>(settings: &Settings<S>) -> QcNotesPreferences {
    QcNotesPreferences {
        hide_done: settings.boolean(ids::QC_NOTES_HIDE_DONE),
        last_section: normalize_qc_section(&settings.text(ids::QC_NOTES_LAST_SECTION)),
    }
}

/// Reads `qcNotes.{hideDone,lastSection}` fresh from `hub` for `window`.
pub fn load_qc_notes_preferences_for_window(hub: &Hub, window: WindowId) -> QcNotesPreferences {
    QcNotesPreferences {
        hide_done: hub.boolean(ids::QC_NOTES_HIDE_DONE, window),
        last_section: normalize_qc_section(&hub.text(ids::QC_NOTES_LAST_SECTION, window)),
    }
}

/// Persists `qcNotes.{hideDone,lastSection}` into `settings`.
pub fn save_qc_notes_preferences<S: SettingsStorage>(
    settings: &mut Settings<S>,
    prefs: &QcNotesPreferences,
) -> Result<(), SetError> {
    settings.set(ids::QC_NOTES_HIDE_DONE, prefs.hide_done)?;
    settings.set(
        ids::QC_NOTES_LAST_SECTION,
        normalize_qc_section(&prefs.last_section),
    )
}

/// Persists `qcNotes.{hideDone,lastSection}` into `hub`.
pub fn save_qc_notes_preferences_for_hub(
    hub: &mut Hub,
    prefs: &QcNotesPreferences,
) -> Result<(), SetError> {
    hub.set(ids::QC_NOTES_HIDE_DONE, prefs.hide_done)?;
    hub.set(
        ids::QC_NOTES_LAST_SECTION,
        normalize_qc_section(&prefs.last_section),
    )
}

/// Filters `notes` according to `prefs.hide_done`.
pub fn filter_qc_notes<'a>(notes: &'a [QcNote], prefs: &QcNotesPreferences) -> Vec<&'a QcNote> {
    notes
        .iter()
        .filter(|note| !prefs.hide_done || !note.done)
        .collect()
}

#[cfg(test)]
mod tests {
    use hikari_settings::{Defaults, Hub, MemoryStorage, Settings, WindowId, ids};

    use super::{
        QcNote, QcNotesPreferences, filter_qc_notes, load_qc_notes_preferences,
        load_qc_notes_preferences_for_window, save_qc_notes_preferences,
        save_qc_notes_preferences_for_hub,
    };

    #[test]
    fn qc_notes_preferences_filter_done_and_normalize_section() {
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        assert_eq!(
            load_qc_notes_preferences(&settings),
            QcNotesPreferences::default()
        );

        let notes = vec![
            QcNote {
                ms: 1000,
                section: b"Timing".to_vec(),
                done: false,
                text: b"open".to_vec(),
            },
            QcNote {
                ms: 2000,
                section: b"Timing".to_vec(),
                done: true,
                text: b"resolved".to_vec(),
            },
        ];

        save_qc_notes_preferences(
            &mut settings,
            &QcNotesPreferences {
                hide_done: true,
                last_section: "  ".to_owned(),
            },
        )
        .unwrap();
        let prefs = load_qc_notes_preferences(&settings);
        assert!(prefs.hide_done);
        assert_eq!(prefs.last_section, "General");
        let shown = filter_qc_notes(&notes, &prefs);
        assert_eq!(shown.len(), 1);
        assert_eq!(shown[0].text, b"open");

        let mut hub = Hub::new(Defaults::default());
        let window = WindowId(1);
        hub.open_window(window, None, false);
        save_qc_notes_preferences_for_hub(
            &mut hub,
            &QcNotesPreferences {
                hide_done: false,
                last_section: "Typesetting".to_owned(),
            },
        )
        .unwrap();
        let hub_prefs = load_qc_notes_preferences_for_window(&hub, window);
        assert!(!hub_prefs.hide_done);
        assert_eq!(hub_prefs.last_section, "Typesetting");
        assert_eq!(filter_qc_notes(&notes, &hub_prefs).len(), 2);
        assert_eq!(hub.text(ids::QC_NOTES_LAST_SECTION, window), "Typesetting");
    }
}
