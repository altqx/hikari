use std::collections::{BTreeMap, BTreeSet, HashSet};

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{Line, LineId, LineVisibility};

use crate::doc_ext::{edit_line_kept, edit_line_versioned, style_names};

pub mod filter_by {
    pub const STYLES: u32 = 1;
    pub const SELECTIONS: u32 = 2;
    pub const COMMENTS: u32 = 4;
    pub const UNCONFIRMED: u32 = 8;
    pub const UNTRANSLATED: u32 = 16;
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FilterSettings {
    pub filter_by: u32,
    pub styles: Vec<Vec<u8>>,
    pub invert: bool,
    pub add_to_filter: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HiddenBlockKind {
    None,
    Hidden,
    Revealed,
}

fn shown_flag(v: LineVisibility) -> bool {
    v != LineVisibility::Hidden
}

fn apply_visibility(
    session: &mut DocumentSession,
    name: &[u8],
    target: &BTreeMap<LineId, LineVisibility>,
    mark_changed: bool,
) -> Result<(), CommandRefusal> {
    let changes: Vec<(LineId, LineVisibility)> = session
        .document()
        .lines()
        .filter_map(|line| {
            target
                .get(&line.id)
                .filter(|&&vis| vis != line.visibility)
                .map(|&vis| (line.id, vis))
        })
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    let touches: BTreeSet<LineId> = changes.iter().map(|&(id, _)| id).collect();
    let version = mark_changed.then(|| session.next_change_version());
    session.run_keeping_marks(Command::new(
        name,
        session.revision(),
        touches,
        true,
        |doc| {
            for &(id, vis) in &changes {
                let ok = match version {
                    Some(v) => edit_line_versioned(doc, id, v, |line| line.visibility = vis),
                    None => edit_line_kept(doc, id, |line| line.visibility = vis),
                };
                if !ok {
                    return false;
                }
            }
            true
        },
    ))?;

    let mut selection = session.selection().clone();
    if let Some(active) = selection.active {
        let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
        if let Some(row) = lines.iter().position(|l| l.id == active)
            && !shown_flag(lines[row].visibility)
        {
            let n = lines.len() as isize;
            let row_i = row as isize;
            'search: for distance in 1..n {
                for candidate in [row_i + distance, row_i - distance] {
                    if candidate >= 0
                        && candidate < n
                        && shown_flag(lines[candidate as usize].visibility)
                    {
                        selection.active = Some(lines[candidate as usize].id);
                        break 'search;
                    }
                }
            }
            session.set_selection(selection);
        }
    }
    Ok(())
}

fn keep_blocks(
    lines: &[&Line],
    target: &mut BTreeMap<LineId, LineVisibility>,
    hide_now: &[bool],
    hidden_are_last: bool,
) {
    let mut last: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        if hide_now[i] {
            if hidden_are_last {
                last = Some(i);
            }
            continue;
        }
        let now = line.visibility;
        if let Some(prev) = last {
            if lines[prev].visibility == LineVisibility::VisibleBlock
                && now == LineVisibility::Hidden
            {
                target.insert(line.id, LineVisibility::VisibleBlock);
            } else if lines[prev].visibility == LineVisibility::Hidden
                && now == LineVisibility::VisibleBlock
            {
                target.insert(lines[prev].id, LineVisibility::VisibleBlock);
            }
        }
        last = Some(i);
    }
}

pub fn filter_lines(
    session: &mut DocumentSession,
    settings: &FilterSettings,
    shown: Option<&dyn Fn(LineId) -> bool>,
    after_load: bool,
) -> Result<(), CommandRefusal> {
    let mut filter_by = settings.filter_by;
    let mut styles: Vec<Vec<u8>> = Vec::new();
    if filter_by & filter_by::STYLES != 0 {
        let doc_styles = style_names(session.document());
        for name in &settings.styles {
            if doc_styles.iter().any(|s| s == name) {
                styles.push(name.clone());
            }
        }
        if styles.is_empty() {
            if filter_by == filter_by::STYLES {
                return Ok(());
            }
            filter_by ^= filter_by::STYLES;
        }
    }

    let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    let mut selected: HashSet<LineId> = HashSet::new();
    if filter_by & filter_by::SELECTIONS != 0 {
        if after_load {
            filter_by ^= filter_by::SELECTIONS;
        } else {
            for &line in &lines {
                if session.selection().selected.contains(&line.id)
                    && shown_flag(line.visibility)
                    && shown.is_none_or(|f| f(line.id))
                {
                    selected.insert(line.id);
                }
            }
        }
    }

    let hides = |l: &Line| -> bool {
        let mut result = filter_by;
        if filter_by & filter_by::SELECTIONS != 0 {
            if selected.contains(&l.id) {
                return true;
            }
            result ^= filter_by::SELECTIONS;
        }
        if filter_by & filter_by::STYLES != 0 {
            if styles.iter().any(|s| s == &l.style) {
                return true;
            }
            result ^= filter_by::STYLES;
        }
        if filter_by & filter_by::COMMENTS != 0 && !l.comment {
            result ^= filter_by::COMMENTS;
        }
        if filter_by & filter_by::UNCONFIRMED != 0 && l.unconfirmed {
            result ^= filter_by::UNCONFIRMED;
            if filter_by & filter_by::UNTRANSLATED != 0 {
                result ^= filter_by::UNTRANSLATED;
            }
        }
        if filter_by & filter_by::UNTRANSLATED != 0 && l.translation().is_empty() {
            result ^= filter_by::UNTRANSLATED;
            if filter_by & filter_by::UNCONFIRMED != 0 {
                result ^= filter_by::UNCONFIRMED;
            }
        }
        result != 0
    };

    let mut target = BTreeMap::new();
    let mut hide_now = vec![false; lines.len()];
    for (i, &line) in lines.iter().enumerate() {
        let hide = hides(line);
        if hide != settings.invert {
            target.insert(line.id, LineVisibility::Hidden);
            hide_now[i] = true;
        } else if !settings.add_to_filter && line.visibility != LineVisibility::Visible {
            target.insert(line.id, LineVisibility::Visible);
        }
    }
    if settings.add_to_filter {
        keep_blocks(&lines, &mut target, &hide_now, false);
    }
    drop(lines);
    apply_visibility(session, b"Filtering", &target, false)
}

pub fn hide_selected_lines(
    session: &mut DocumentSession,
    shown: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    let mut target = BTreeMap::new();
    let mut hide_now = vec![false; lines.len()];
    for (i, &line) in lines.iter().enumerate() {
        if session.selection().selected.contains(&line.id)
            && shown_flag(line.visibility)
            && shown.is_none_or(|f| f(line.id))
        {
            target.insert(line.id, LineVisibility::Hidden);
            hide_now[i] = true;
        }
    }
    if !hide_now.iter().any(|&h| h) {
        return Err(CommandRefusal::Invalid);
    }
    keep_blocks(&lines, &mut target, &hide_now, true);
    drop(lines);
    apply_visibility(session, b"Filtering", &target, true)
}

pub fn turn_off_filtering(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    let target: BTreeMap<LineId, LineVisibility> = session
        .document()
        .lines()
        .filter(|l| l.visibility != LineVisibility::Visible)
        .map(|l| (l.id, LineVisibility::Visible))
        .collect();
    apply_visibility(session, b"Removing filtering", &target, false)
}

pub fn toggle_hidden_block(
    session: &mut DocumentSession,
    row: isize,
) -> Result<(), CommandRefusal> {
    let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    let from = (row + 1).max(0) as usize;
    let mut target = BTreeMap::new();
    let mut hide = true;
    let mut started = false;
    for &line in lines.iter().skip(from) {
        if started && line.visibility == LineVisibility::Visible {
            break;
        }
        if !shown_flag(line.visibility) {
            hide = false;
        }
        target.insert(
            line.id,
            if hide {
                LineVisibility::Hidden
            } else {
                LineVisibility::VisibleBlock
            },
        );
        started = true;
    }
    if target.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    drop(lines);
    apply_visibility(session, b"Filtering", &target, false)
}

fn is_filter_hidden(line: &Line) -> bool {
    line.visibility == LineVisibility::Hidden && !line.is_in_closed_group()
}

pub fn is_filtered(document: &SubtitleDocument) -> bool {
    document
        .lines()
        .any(|l| l.visibility != LineVisibility::Visible && !l.is_in_closed_group())
}

pub fn hidden_block_after(document: &SubtitleDocument, row: isize) -> HiddenBlockKind {
    let lines: Vec<&Line> = document.lines().map(|l| &**l).collect();
    let size = lines.len() as isize;
    let first = row + 1;
    if first >= 0
        && first < size
        && lines[first as usize].visibility == LineVisibility::VisibleBlock
    {
        if first == 0 {
            return HiddenBlockKind::Revealed;
        }
        return if lines[(first - 1) as usize].visibility != LineVisibility::VisibleBlock {
            HiddenBlockKind::Revealed
        } else {
            HiddenBlockKind::None
        };
    }
    if row >= size {
        return HiddenBlockKind::None;
    }
    let mut hidden = 0usize;
    for line in lines.iter().skip(first.max(0) as usize) {
        if !is_filter_hidden(line) {
            return if hidden > 0 {
                HiddenBlockKind::Hidden
            } else {
                HiddenBlockKind::None
            };
        }
        hidden += 1;
    }
    if hidden > 0 {
        HiddenBlockKind::Hidden
    } else {
        HiddenBlockKind::None
    }
}
