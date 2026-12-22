//! The `[Script Info]` values of an `.ass` that `.hss` holds as blocks and fields: QC notes and srv3 options.

use crate::id::HssId;
use crate::model::{BlockMeta, NoteBlock, NoteKind, StyleBlock};
use hikari_ass::ass_time_text;
use hikari_subtitle::DocumentTime;

const QC_KEY: &str = "Hikari QC ";
const SRV3_KEY: &str = "Hikari srv3 ";
const GENERAL_SECTION: &str = "General";
const SHADOWS: [&str; 4] = ["glow", "soft", "hard", "bevel"];
const SRV3_COLOURS: usize = 3;

/// What a `Hikari QC <n>` property says.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QcNote {
    pub time: DocumentTime,
    pub section: Option<String>,
    pub done: bool,
    pub text_lines: Vec<String>,
}

impl QcNote {
    pub fn into_block(self, id: HssId) -> NoteBlock {
        NoteBlock {
            id,
            time: Some(self.time),
            line: None,
            kind: NoteKind::Qc,
            section: self.section,
            author: None,
            done: self.done,
            text_lines: self.text_lines,
            meta: BlockMeta::edited_default(),
        }
    }
}

fn is_numbered(key: &str, prefix: &str) -> bool {
    key.strip_prefix(prefix)
        .is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
}

/// A QC note as its `Hikari QC <n>` value: `0:12:40.50,Timing,open,text`, in centiseconds with `\N` line breaks.
pub fn qc_note_value(note: &NoteBlock) -> Option<String> {
    let time = note.time.filter(|_| note.kind == NoteKind::Qc)?;
    let section = note.section.as_deref().unwrap_or(GENERAL_SECTION);
    let state = if note.done { "done" } else { "open" };
    Some(format!(
        "{},{},{state},{}",
        ass_time_text(time.as_microseconds() / 1000),
        section.replace(',', " "),
        note.text_lines.join("\\N")
    ))
}

/// The note a `Hikari QC <n>` property holds, or `None` for any other property.
pub fn qc_note_of(key: &str, value: &str) -> Option<QcNote> {
    if is_numbered(key, QC_KEY) {
        read_qc_note(value)
    } else {
        None
    }
}

/// The note a `Hikari QC <n>` value holds.
pub fn read_qc_note(value: &str) -> Option<QcNote> {
    let mut fields = value.splitn(4, ',');
    let time = qc_time(fields.next()?.trim())?;
    let section = Some(fields.next()?.trim()).filter(|s| !s.is_empty() && *s != GENERAL_SECTION);
    let done = match fields.next()? {
        "open" => false,
        "done" => true,
        _ => return None,
    };
    Some(QcNote {
        time,
        section: section.map(str::to_owned),
        done,
        text_lines: fields.next()?.split("\\N").map(str::to_owned).collect(),
    })
}

fn qc_time(text: &str) -> Option<DocumentTime> {
    let (clock, fraction) = text.split_once('.').unwrap_or((text, "0"));
    let digits = |part: &str| {
        let plain = !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit());
        plain.then(|| part.parse::<i64>().ok()).flatten()
    };
    let parts: Vec<i64> = clock.split(':').map(digits).collect::<Option<_>>()?;
    if !(2..=3).contains(&parts.len()) {
        return None;
    }
    digits(fraction)?;
    let ms: String = fraction.chars().chain("000".chars()).take(3).collect();
    let seconds = parts
        .iter()
        .try_fold(0i64, |sum, part| sum.checked_mul(60)?.checked_add(*part))?;
    let us = seconds
        .checked_mul(1000)?
        .checked_add(digits(&ms)?)?
        .checked_mul(1000)?;
    Some(DocumentTime::from_microseconds(us))
}

fn is_shadows(text: &str) -> bool {
    text == "none" || text.split('+').all(|word| SHADOWS.contains(&word))
}

fn is_colour(text: &str) -> bool {
    text.strip_prefix('#')
        .is_some_and(|hex| hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// The options of a style shown as `shown_name`, as their `Hikari srv3 <n>` value: `Sign,glow,-,#FFE45C,,`.
pub fn srv3_value(shown_name: &str, style: &StyleBlock) -> Option<String> {
    let fields: Vec<&str> = style.srv3.as_deref()?.split_whitespace().collect();
    let [shadows, karaoke, colours @ ..] = fields.as_slice() else {
        return None;
    };
    let valid = is_shadows(shadows)
        && matches!(*karaoke, "karaoke" | "-")
        && colours.len() == SRV3_COLOURS
        && colours.iter().all(|c| *c == "-" || is_colour(c));
    let colours: Vec<&str> = colours
        .iter()
        .map(|c| if *c == "-" { "" } else { c })
        .collect();
    valid.then(|| format!("{shown_name},{shadows},{karaoke},{}", colours.join(",")))
}

/// The style name and `srv3:` field a `Hikari srv3 <n>` property holds, or `None` for any other property.
pub fn srv3_of(key: &str, value: &str) -> Option<(String, String)> {
    if !is_numbered(key, SRV3_KEY) {
        return None;
    }
    let fields: Vec<&str> = value.split(',').collect();
    let [name, shadows, karaoke, colours @ ..] = fields.as_slice() else {
        return None;
    };
    let valid = !name.is_empty()
        && is_shadows(shadows)
        && matches!(*karaoke, "karaoke" | "-")
        && colours.len() == SRV3_COLOURS
        && colours.iter().all(|c| c.is_empty() || is_colour(c));
    let colours: Vec<&str> = colours
        .iter()
        .map(|c| if c.is_empty() { "-" } else { c })
        .collect();
    valid.then(|| {
        (
            (*name).to_owned(),
            format!("{shadows} {karaoke} {}", colours.join(" ")),
        )
    })
}

/// Numbers `values` as `Hikari QC <n>` keys, past the ones `taken` holds.
pub fn number_qc_notes(values: Vec<String>, taken: &[String]) -> Vec<(String, String)> {
    numbered(QC_KEY, values, taken)
}

/// Numbers `values` as `Hikari srv3 <n>` keys, past the ones `taken` holds.
pub fn number_srv3_options(values: Vec<String>, taken: &[String]) -> Vec<(String, String)> {
    numbered(SRV3_KEY, values, taken)
}

fn numbered(prefix: &str, values: Vec<String>, taken: &[String]) -> Vec<(String, String)> {
    let keys = (1..)
        .map(|n| format!("{prefix}{n}"))
        .filter(|key| !taken.contains(key));
    keys.zip(values).collect()
}
