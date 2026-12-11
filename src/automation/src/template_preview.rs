use crate::macro_transaction::{line_of_macro, macro_line_of, macro_snapshot_of};
use hikari_document::{Selection, SubtitleDocument};
use hikari_lua_protocol::{
    HostService, MacroDialogueLine, MacroResult, MacroSnapshot, MacroStyleLine,
};
use hikari_subtitle::{Line, LineId, Record, SharedLine};
use std::collections::{BTreeMap, BTreeSet, HashSet, VecDeque};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TemplateKind {
    Template,
    Code,
}

fn is_lua_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | 0x0b | 0x0c | b'\r')
}

fn first_word_lower(effect: &[u8]) -> Vec<u8> {
    let end = effect
        .iter()
        .position(|&b| is_lua_space(b))
        .unwrap_or(effect.len());
    effect[..end].iter().map(u8::to_ascii_lowercase).collect()
}

fn trim_lua_spaces(s: &str) -> &str {
    let bytes = s.as_bytes();
    let mut start = 0;
    while start < bytes.len() && is_lua_space(bytes[start]) {
        start += 1;
    }
    let mut end = bytes.len();
    while end > start && is_lua_space(bytes[end - 1]) {
        end -= 1;
    }
    &s[start..end]
}

fn line_key(line: &MacroDialogueLine) -> String {
    let fields = [
        if line.comment { "1" } else { "0" }.to_owned(),
        line.layer.to_string(),
        line.start_ms.to_string(),
        line.end_ms.to_string(),
        line.style.clone(),
        trim_lua_spaces(&line.actor).to_owned(),
        line.margin_l.to_string(),
        line.margin_r.to_string(),
        line.margin_v.to_string(),
        trim_lua_spaces(&line.effect).to_owned(),
        trim_lua_spaces(&line.text).to_owned(),
        trim_lua_spaces(&line.translation).to_owned(),
    ];
    let mut key = String::new();
    for f in fields {
        key.push_str(&f);
        key.push('\0');
    }
    key
}

fn ms_of(line: &Line) -> (i64, i64) {
    (
        line.start.value.microseconds() / 1000,
        line.end.value.microseconds() / 1000,
    )
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct TemplatePreviewWindow {
    pub from_ms: i64,
    pub to_ms: i64,
}

fn over(line: &Line, window: TemplatePreviewWindow) -> bool {
    let (start_ms, end_ms) = ms_of(line);
    start_ms <= window.to_ms && end_ms > window.from_ms
}

pub fn template_kind_of(line: &Line) -> Option<TemplateKind> {
    if !line.comment {
        return None;
    }
    match first_word_lower(&line.effect).as_slice() {
        b"template" => Some(TemplateKind::Template),
        b"code" => Some(TemplateKind::Code),
        _ => None,
    }
}

pub fn is_karaoke_line(line: &Line) -> bool {
    if line.effect.is_empty() && !line.comment {
        return true;
    }
    std::str::from_utf8(&line.effect).is_ok_and(|e| e.contains("karaoke") || e.contains("Karaoke"))
}

pub fn is_generated_line(line: &Line) -> bool {
    !line.comment && line.effect == b"fx"
}

pub fn template_preview_source(
    doc: &SubtitleDocument,
    active: Option<LineId>,
    last: Option<LineId>,
) -> Option<LineId> {
    if let Some(id) = active
        && let Some(line) = doc.line(id)
    {
        if is_karaoke_line(line) {
            return Some(line.id);
        }
        if line.generated_from.0 != 0
            && let Some(source) = doc.line(line.generated_from)
            && is_karaoke_line(source)
        {
            return Some(source.id);
        }
    }
    if let Some(id) = last
        && let Some(line) = doc.line(id)
        && is_karaoke_line(line)
    {
        return Some(line.id);
    }
    doc.lines().find(|l| is_karaoke_line(l)).map(|l| l.id)
}

pub fn template_owners_snapshot(doc: &SubtitleDocument) -> Option<MacroSnapshot> {
    let mut plain = doc.clone();
    plain.remove_lines_if(|line| is_generated_line(line));
    let mut all = Selection::default();
    for line in plain.lines() {
        if is_karaoke_line(line) {
            all.selected.insert(line.id);
            if all.active.is_none() {
                all.active = Some(line.id);
            }
        }
    }
    if all.selected.is_empty() {
        return None;
    }
    Some(macro_snapshot_of(&plain, &all))
}

pub fn template_owners(doc: &SubtitleDocument, result: &MacroResult) -> BTreeMap<LineId, LineId> {
    let mut free: BTreeMap<String, VecDeque<LineId>> = BTreeMap::new();
    for line in doc.lines() {
        if is_generated_line(line) && line.generated_from.0 == 0 {
            free.entry(line_key(&macro_line_of(line)))
                .or_default()
                .push_back(line.id);
        }
    }
    let mut made: BTreeMap<u64, Vec<&MacroDialogueLine>> = BTreeMap::new();
    for dialogue in &result.dialogues {
        if dialogue.id == 0 && dialogue.generated_from != 0 {
            made.entry(dialogue.generated_from)
                .or_default()
                .push(dialogue);
        }
    }
    let mut marked: HashSet<LineId> = HashSet::new();
    for line in doc.lines() {
        if is_generated_line(line) && line.generated_from.0 != 0 {
            marked.insert(line.generated_from);
        }
    }
    let held: HashSet<String> = free.keys().cloned().collect();
    let mut owners = BTreeMap::new();
    for line in doc.lines() {
        let Some(lines) = made.get(&line.id.0) else {
            continue;
        };
        if marked.contains(&line.id) || !lines.iter().any(|d| held.contains(&line_key(d))) {
            continue;
        }
        for d in lines {
            let key = line_key(d);
            let Some(list) = free.get_mut(&key) else {
                return BTreeMap::new();
            };
            let Some(id) = list.pop_front() else {
                return BTreeMap::new();
            };
            owners.insert(id, line.id);
        }
    }
    owners
}

pub fn template_placeholder() -> MacroDialogueLine {
    let line = Line {
        comment: true,
        ..Line::default()
    };
    macro_line_of(&line)
}

pub fn template_preview_snapshot(
    doc: &SubtitleDocument,
    source: LineId,
    texts: &BTreeMap<LineId, Vec<u8>>,
) -> Option<MacroSnapshot> {
    let mut snapshot = macro_snapshot_of(doc, &Selection::default());
    snapshot.dialogues.clear();
    let offset = (snapshot.info.len() + snapshot.styles.len()) as i32 + 1;
    let with_text = |line: &Line| -> MacroDialogueLine {
        let Some(override_text) = texts.get(&line.id) else {
            return macro_line_of(line);
        };
        let mut edited = line.clone();
        if edited.translation.is_empty() {
            edited.text = override_text.clone();
        } else {
            edited.translation = override_text.clone();
        }
        macro_line_of(&edited)
    };

    let mut found = false;
    for line in doc.lines() {
        if line.id == source {
            found = true;
            let idx = offset + snapshot.dialogues.len() as i32;
            snapshot.active = idx;
            snapshot.selected = vec![idx];
            snapshot.dialogues.push(with_text(line));
        } else if template_kind_of(line).is_some() {
            snapshot.dialogues.push(with_text(line));
        } else if !found && !is_generated_line(line) {
            snapshot.dialogues.push(template_placeholder());
        }
    }
    found.then_some(snapshot)
}

pub fn template_preview_lines(result: &MacroResult, source: LineId) -> Vec<Line> {
    result
        .dialogues
        .iter()
        .filter(|d| d.id == 0 && d.generated_from == source.0)
        .map(line_of_macro)
        .collect()
}

pub fn template_preview_line_of(snapshot: &MacroSnapshot, number: i32) -> Option<LineId> {
    if number < 1 {
        return None;
    }
    let dialogue = snapshot.dialogues.get((number - 1) as usize)?;
    (dialogue.id != 0).then_some(LineId(dialogue.id))
}

pub fn template_preview_window(
    time_ms: i64,
    playing: bool,
    span_start: i64,
    span_end: i64,
    ends: &[i64],
) -> TemplatePreviewWindow {
    if !playing {
        return TemplatePreviewWindow {
            from_ms: time_ms,
            to_ms: time_ms,
        };
    }
    if time_ms >= span_start && time_ms < span_end {
        return TemplatePreviewWindow {
            from_ms: span_start,
            to_ms: span_end,
        };
    }
    let upper = ends.partition_point(|&e| e <= time_ms);
    TemplatePreviewWindow {
        from_ms: if upper == 0 {
            i64::MIN
        } else {
            ends[upper - 1]
        },
        to_ms: i64::MAX,
    }
}

pub fn template_preview_styles(
    snapshot: &MacroSnapshot,
    result: &MacroResult,
) -> Vec<MacroStyleLine> {
    result
        .styles
        .iter()
        .filter(|style| !snapshot.styles.contains(style))
        .cloned()
        .collect()
}

pub fn template_preview_document(
    doc: &SubtitleDocument,
    source: LineId,
    preview: &[Line],
    replaced: &BTreeSet<LineId>,
    window: TemplatePreviewWindow,
    owners: &BTreeMap<LineId, LineId>,
    styles: &[MacroStyleLine],
) -> SubtitleDocument {
    let mut out = doc.clone();
    for style in styles {
        if style.fields.is_empty() {
            continue;
        }
        let fields: Vec<Vec<u8>> = style.fields.iter().map(|f| f.as_bytes().to_vec()).collect();
        let mut index = None;
        let mut i = 0usize;
        for section in &out.parts().sections {
            for record in section.records.iter() {
                if let Record::Style(st) = record {
                    if index.is_none() && st.name == fields[0] {
                        index = Some(i);
                    }
                    i += 1;
                }
            }
        }
        if let Some(idx) = index {
            out.edit_style(idx, fields);
        } else {
            out.append_style(fields);
        }
    }

    let source_goes = !preview.is_empty();
    let replaced_here = |line: &Line| -> bool {
        (line.generated_from == source && is_generated_line(line)) || replaced.contains(&line.id)
    };
    let goes = |line: &Line| -> bool {
        line.comment
            || replaced_here(line)
            || !over(line, window)
            || (source_goes && line.id == source)
    };

    let mut place: BTreeMap<LineId, usize> = BTreeMap::new();
    for (idx, line) in doc.lines().enumerate() {
        place.insert(line.id, idx);
    }
    let replacing = doc.lines().any(|l| replaced_here(l));
    let later = |line: &Line| -> bool {
        let mut owner = line.generated_from;
        if owner.0 == 0
            && let Some(&known) = owners.get(&line.id)
        {
            owner = known;
        }
        if owner.0 == 0 {
            return false;
        }
        match (place.get(&owner), place.get(&source)) {
            (Some(&from_pos), Some(&source_pos)) => from_pos > source_pos,
            _ => false,
        }
    };

    let mut before: Option<LineId> = None;
    let mut past = false;
    for line in doc.lines() {
        if if replacing {
            replaced_here(line)
        } else {
            later(line)
        } {
            past = true;
        }
        if past && !replaced_here(line) && !goes(line) {
            before = Some(line.id);
            break;
        }
    }

    out.remove_lines_if(|line| goes(line));
    for line in preview {
        if !line.comment && over(line, window) {
            let shared = SharedLine::new(line.clone());
            if let Some(target) = before {
                out.insert_line_before(target, &shared);
            } else {
                out.append_line(&shared);
            }
        }
    }
    out
}

pub fn is_preview_service(service: HostService) -> bool {
    matches!(
        service,
        HostService::TextExtents
            | HostService::TextExtentsMany
            | HostService::TextOutline
            | HostService::FrameTimes
            | HostService::FrameFromMs
            | HostService::MsFromFrame
            | HostService::VideoSize
            | HostService::Keyframes
            | HostService::ProjectProperties
            | HostService::AudioSelection
            | HostService::DecodePath
            | HostService::FileName
            | HostService::Gettext
    )
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PreviewRun {
    pub result: Option<MacroResult>,
    pub error: String,
}

pub trait KaraokeTemplaterPort {
    fn available(&self) -> bool;
    fn preview(&mut self, snapshot: &MacroSnapshot, done: Box<dyn FnOnce(PreviewRun)>);
    fn cancel_preview(&mut self);
    fn apply(&mut self, selected_only: bool) -> bool;
}
