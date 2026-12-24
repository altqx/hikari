use std::collections::BTreeSet;

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{DetailsChange, Extradata, Line, LineDetails, LineId, LineStatus};

use crate::doc_ext::edit_line;

const SPEAKER_KEY: &[u8] = b"_hikari_speaker";
const STATUS_KEY: &[u8] = b"_hikari_status";
const FORCED_KEY: &[u8] = b"_hikari_forced";
const SOUND_KEY: &[u8] = b"_hikari_sound";

/// The choices of a Status list, in order.
pub const STATUS_CHOICES: [Option<LineStatus>; 6] = [
    None,
    Some(LineStatus::Draft),
    Some(LineStatus::Translated),
    Some(LineStatus::Edited),
    Some(LineStatus::Checked),
    Some(LineStatus::Final),
];

/// The message with the status's name.
pub const fn status_message(status: Option<LineStatus>) -> &'static str {
    match status {
        None => "grid-none",
        Some(LineStatus::Draft) => "grid-status-draft",
        Some(LineStatus::Translated) => "grid-status-translated",
        Some(LineStatus::Edited) => "grid-status-edited",
        Some(LineStatus::Checked) => "grid-status-checked",
        Some(LineStatus::Final) => "grid-status-final",
    }
}

/// Who speaks in the file, for a list to choose from.
pub fn speakers(document: &SubtitleDocument) -> Vec<String> {
    let names: BTreeSet<String> = document
        .lines()
        .map(|line| line.speaker().into_owned())
        .filter(|name| !name.trim().is_empty())
        .collect();
    names.into_iter().collect()
}

fn selected_lines<'a>(
    session: &'a DocumentSession,
    visible: Option<&'a dyn Fn(LineId) -> bool>,
) -> impl Iterator<Item = &'a Line> {
    let selected = &session.selection().selected;
    let lines = session.document().lines().map(|line| &**line);
    lines.filter(move |line| selected.contains(&line.id) && visible.is_none_or(|f| f(line.id)))
}

/// The value every selected Line has, or `None` when they differ.
pub fn shared_detail<T: PartialEq>(
    session: &DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
    value: impl Fn(&Line) -> T,
) -> Option<T> {
    let mut values = selected_lines(session, visible).map(value);
    let first = values.next()?;
    values.all(|other| other == first).then_some(first)
}

/// Changes the details of every selected Line in one step.
pub fn set_line_details(
    session: &mut DocumentSession,
    change: &DetailsChange,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    if !session.document().keeps_line_details() {
        return Err(CommandRefusal::Invalid);
    }
    let lines: BTreeSet<LineId> = selected_lines(session, visible)
        .filter(|line| change.changes(&line.details))
        .map(|line| line.id)
        .collect();
    if lines.is_empty() {
        return Ok(());
    }
    session.run_on_unlocked(Command::new(
        b"Line details",
        session.revision(),
        lines.clone(),
        true,
        |document| {
            lines
                .iter()
                .all(|&line| edit_line(document, line, |line| change.apply(&mut line.details)))
        },
    ))
}

/// A copied Line's details, which travel with its extradata.
pub(crate) fn details_to_extradata(details: &LineDetails) -> Vec<Extradata> {
    let status = details.status.map(|status| status.as_str().to_owned());
    let flag = |on: bool| on.then(String::new);
    [
        (SPEAKER_KEY, details.speaker.clone()),
        (STATUS_KEY, status),
        (FORCED_KEY, flag(details.forced)),
        (SOUND_KEY, flag(details.sound)),
    ]
    .into_iter()
    .filter_map(|(key, value)| {
        Some(Extradata {
            key: key.to_vec(),
            value: value?.into_bytes(),
        })
    })
    .collect()
}

/// Takes the details of a copied Line back out of its extradata.
pub(crate) fn take_details(extra: &mut Vec<Extradata>) -> LineDetails {
    let mut change = DetailsChange::default();
    extra.retain(|entry| {
        let value = String::from_utf8_lossy(&entry.value);
        match entry.key.as_slice() {
            SPEAKER_KEY => change.merge(&DetailsChange::speaker(&value)),
            STATUS_KEY => change.status = Some(LineStatus::parse(&value)),
            FORCED_KEY => change.forced = Some(true),
            SOUND_KEY => change.sound = Some(true),
            _ => return true,
        }
        false
    });
    change.of_none()
}

/// Which Lines the Grid shows by what a `.hss` says about them. An empty set lets every Line through.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ShowOnly {
    pub statuses: Vec<Option<LineStatus>>,
    pub speakers: Vec<String>,
}

impl ShowOnly {
    pub fn is_empty(&self) -> bool {
        self.statuses.is_empty() && self.speakers.is_empty()
    }

    pub fn lets_through(&self, line: &Line) -> bool {
        (self.statuses.is_empty() || self.statuses.contains(&line.details.status))
            && (self.speakers.is_empty()
                || self.speakers.iter().any(|name| *name == line.speaker()))
    }
}
