//! QC notes and srv3 options, which the tools keep in `[Script Info]` and `.hss` in blocks and fields.

use crate::binding::UnsupportedEdit;
use crate::draft::{Draft, DraftBlock};
use crate::info::{InfoPair, lost_info};
use crate::project::shown_style_name;
use crate::reconcile::text;
use hikari_hss::{
    HssBlock, HssId, IdError, NoteBlock, QcNote, StyleBlock, number_qc_notes, number_srv3_options,
    qc_note_of, qc_note_value, read_qc_note, srv3_of, srv3_value,
};
use hikari_subtitle::{DocumentTime, StyleRecord};
use std::collections::HashMap;

/// The properties the tools read, after `held`, the ones the `[ass]` block already gives.
pub(crate) fn tool_pairs(
    blocks: &[HssBlock],
    styles: &[StyleBlock],
    held: &[InfoPair],
) -> Vec<InfoPair> {
    let taken: Vec<String> = held.iter().map(|(key, _)| text(key)).collect();
    let options = styles
        .iter()
        .filter_map(|style| srv3_value(&shown_style_name(&style.name), style))
        .collect();
    let mut notes: Vec<&NoteBlock> = blocks
        .iter()
        .filter_map(|block| match block {
            HssBlock::Note(note) => Some(note),
            _ => None,
        })
        .collect();
    notes.sort_by_key(|note| note.time);
    let notes = notes.into_iter().filter_map(qc_note_value).collect();
    number_srv3_options(options, &taken)
        .into_iter()
        .chain(number_qc_notes(notes, &taken))
        .map(|(key, value)| (key.into_bytes(), value.into_bytes()))
        .collect()
}

/// The `[Script Info]` of a Document, taken apart into what each part of the file holds.
pub(crate) struct ToolInfo {
    pub notes: Vec<QcNote>,
    /// Options by the shown name of the style they are for.
    pub srv3: HashMap<String, String>,
    pub other: Vec<InfoPair>,
}

impl ToolInfo {
    /// Options follow a style in `renames`, from its new name to its old one. They go with a style that was
    /// removed, and stay ordinary properties when no style ever had their name.
    pub(crate) fn of<'a>(
        info: &[InfoPair],
        styles: impl Iterator<Item = &'a StyleRecord>,
        baseline: &[StyleRecord],
        renames: &HashMap<String, String>,
    ) -> Self {
        let styles: Vec<String> = styles.map(|style| text(&style.name)).collect();
        let mut out = Self {
            notes: Vec::new(),
            srv3: HashMap::new(),
            other: Vec::new(),
        };
        let mut left = HashMap::new();
        for (key, value) in info {
            let (name, held) = (text(key), text(value));
            if let Some(note) = qc_note_of(&name, held.trim()) {
                out.notes.push(note);
                continue;
            }
            match srv3_of(&name, held.trim()) {
                Some((style, options)) if styles.contains(&style) => {
                    out.srv3.insert(style, options);
                }
                Some((style, options)) if baseline.iter().any(|b| text(&b.name) == style) => {
                    left.insert(style, options);
                }
                _ => out.other.push((key.clone(), value.clone())),
            }
        }
        for (new, old) in renames {
            if let Some(options) = left.remove(old) {
                out.srv3.entry(new.clone()).or_insert(options);
            }
        }
        out.notes.sort_by(|a, b| {
            let key = |note: &QcNote| (note.time, note.section.clone(), note.done);
            key(a)
                .cmp(&key(b))
                .then_with(|| a.text_lines.cmp(&b.text_lines))
        });
        out
    }

    pub(crate) fn lost(&self, read_back: &Self) -> Vec<UnsupportedEdit> {
        let tools = [
            ("Hikari QC", self.notes == read_back.notes),
            ("Hikari srv3", self.srv3 == read_back.srv3),
        ];
        let lost = tools.into_iter().filter(|(_, kept)| !kept);
        lost.map(|(key, _)| UnsupportedEdit::ScriptInfoNotKept {
            key: key.to_owned(),
        })
        .chain(lost_info(&self.other, &read_back.other))
        .collect()
    }
}

/// Where a note added since the file was opened stands: its time, and its place among the others at that time.
pub(crate) type NewNote = (DocumentTime, usize);

/// Changes, adds and removes the QC notes that differ, and leaves the others as they were written.
pub(crate) fn reconcile_notes(
    hss: &mut Draft,
    mut wanted: Vec<QcNote>,
    mut id_of: impl FnMut(NewNote) -> Result<HssId, IdError>,
) -> Result<(), IdError> {
    let mut held: Vec<(usize, NoteBlock)> = Vec::new();
    for (at, block) in hss.blocks.iter().enumerate() {
        if let HssBlock::Note(note) = &**block
            && let Some(value) = qc_note_value(note)
        {
            let shown = read_qc_note(&value);
            let same = wanted.iter().position(|w| Some(w) == shown.as_ref());
            match same {
                Some(same) => drop(wanted.remove(same)),
                None => held.push((at, note.clone())),
            }
        }
    }
    let mut added: Vec<DraftBlock> = Vec::new();
    let mut at_time: HashMap<DocumentTime, usize> = HashMap::new();
    for note in wanted {
        let found = held
            .iter()
            .position(|(_, h)| qc_note_shown(h).is_some_and(|h| h.time == note.time))
            .or_else(|| {
                held.iter()
                    .position(|(_, h)| h.text_lines == note.text_lines)
            });
        if let Some(found) = found {
            let (at, before) = held.remove(found);
            hss.blocks[at] = HssBlock::Note(edited(before, note)).into();
            continue;
        }
        let nth = at_time.entry(note.time).or_default();
        let id = id_of((note.time, *nth))?;
        *nth += 1;
        added.push(HssBlock::Note(note.into_block(id)).into());
    }
    for (at, _) in held.into_iter().rev() {
        hss.blocks.remove(at);
    }
    hss.insert_in_order(added);
    Ok(())
}

/// `note` with the precision its `[Script Info]` value has.
fn qc_note_shown(note: &NoteBlock) -> Option<QcNote> {
    read_qc_note(&qc_note_value(note)?)
}

fn edited(mut note: NoteBlock, wanted: QcNote) -> NoteBlock {
    let shown = qc_note_shown(&note);
    let shown = shown.as_ref();
    if shown.is_none_or(|shown| wanted.time != shown.time) {
        note.time = Some(wanted.time);
    }
    if shown.is_none_or(|shown| wanted.section != shown.section) {
        note.section = wanted.section;
    }
    if shown.is_none_or(|shown| wanted.text_lines != shown.text_lines) {
        note.text_lines = wanted.text_lines;
    }
    note.done = wanted.done;
    note.meta.edited = true;
    note
}

/// Writes the options that differ from what each style shows; one without a style of its own stays unwritten.
pub(crate) fn reconcile_srv3(hss: &mut Draft, wanted: &HashMap<String, String>) {
    for at in 0..hss.blocks.len() {
        let HssBlock::Style(style) = &*hss.blocks[at] else {
            continue;
        };
        let name = shown_style_name(&style.name);
        let shown = srv3_value(&name, style).and_then(|value| srv3_of("Hikari srv3 1", &value));
        let shown = shown.map(|(_, options)| options);
        if shown.as_ref() != wanted.get(&name) && (shown.is_some() || wanted.contains_key(&name)) {
            let mut style = style.clone();
            style.srv3 = wanted.get(&name).cloned();
            style.meta.edited = true;
            hss.blocks[at] = HssBlock::Style(style).into();
        }
    }
}
