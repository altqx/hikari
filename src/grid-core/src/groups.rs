use std::collections::{BTreeMap, BTreeSet};

use hikari_document::{
    Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument, group_contents,
    group_depth, group_memberships, group_owners,
};
use hikari_subtitle::{Arranged, GroupMarker, Line, LineId, LineVisibility};

use crate::clipboard::{clipboard_rows, translation_mode};
use crate::doc_ext::{edit_line_kept, edit_line_versioned, insert_shared_before};

fn is_description(session: &DocumentSession, id: LineId) -> bool {
    session
        .document()
        .line(id)
        .is_some_and(|l| l.group == GroupMarker::Description)
}

fn all_ids(session: &DocumentSession) -> BTreeSet<LineId> {
    session.document().lines().map(|l| l.id).collect()
}

fn regroup(
    doc: &mut SubtitleDocument,
    id: LineId,
    version: Option<u64>,
    edit: impl FnOnce(&mut Vec<GroupMarker>),
) -> bool {
    let apply = |l: &mut Line| {
        let mut markers = group_memberships(l);
        edit(&mut markers);
        let desc = l.group == GroupMarker::Description;
        l.set_group_markers(markers, desc);
    };
    match version {
        Some(v) => edit_line_versioned(doc, id, v, apply),
        None => edit_line_kept(doc, id, apply),
    }
}

fn any_closed_at(session: &DocumentSession, contents: &[LineId], level: usize) -> bool {
    contents.iter().any(|&id| {
        session
            .document()
            .line(id)
            .is_some_and(|l| group_memberships(l).get(level) == Some(&GroupMarker::Closed))
    })
}

fn keep_active_shown(session: &mut DocumentSession, description: LineId) {
    let mut selection = session.selection().clone();
    if let Some(active) = selection.active
        && session
            .document()
            .line(active)
            .is_some_and(|l| l.visibility == LineVisibility::Hidden)
    {
        selection.active = Some(description);
        session.set_selection(selection);
    }
}

struct NewGroup {
    lines: Vec<LineId>,
    level: usize,
    context: Vec<GroupMarker>,
    style: Vec<u8>,
}

pub fn make_groups(
    session: &mut DocumentSession,
    shown: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let selected = &session.selection().selected;
    let is_shown =
        |l: &Line| l.visibility != LineVisibility::Hidden && shown.is_none_or(|f| f(l.id));

    let mut runs: Vec<(usize, usize)> = Vec::new();
    let mut start = true;
    for (i, line) in lines.iter().enumerate() {
        if !is_shown(line) {
            continue;
        }
        if selected.contains(&line.id) {
            if start {
                runs.push((i, i));
            }
            if let Some(last) = runs.last_mut() {
                last.1 = i;
            }
            start = false;
        } else {
            start = true;
        }
    }
    if runs.is_empty() {
        return Err(CommandRefusal::Invalid);
    }

    let mut groups = Vec::with_capacity(runs.len());
    for (first, mut last) in runs {
        let shallowest = lines[first..=last]
            .iter()
            .filter(|l| is_shown(l))
            .min_by_key(|l| group_depth(l))
            .ok_or(CommandRefusal::Invalid)?;
        let level = group_depth(shallowest);
        let context = group_memberships(shallowest);
        let style = lines[first].style.to_vec();
        while last + 1 < lines.len()
            && !is_shown(&lines[last + 1])
            && group_depth(&lines[last + 1]) > level
        {
            last += 1;
        }
        let mut group_lines = Vec::new();
        for line in &lines[first..=last] {
            let depth = group_depth(line);
            if depth > level || (depth == level && is_shown(line)) {
                group_lines.push(line.id);
            }
        }
        groups.push(NewGroup {
            lines: group_lines,
            level,
            context,
            style,
        });
    }

    let touches = all_ids(session);
    let mut first_description: Option<LineId> = None;
    session.run_keeping_marks(Command::new(
        b"Adding tree",
        session.revision(),
        touches,
        true,
        |doc| {
            for group in &groups {
                let Some(&first_id) = group.lines.first() else {
                    return false;
                };
                let mut description = Line {
                    comment: true,
                    style: group.style.as_slice().into(),
                    ..Line::default()
                };
                description.set_group_markers(group.context.clone(), true);
                let Some(id) = insert_shared_before(doc, first_id, description) else {
                    return false;
                };
                if first_description.is_none() {
                    first_description = Some(id);
                }
                for &member in &group.lines {
                    if !regroup(doc, member, None, |m| {
                        m.insert(group.level, GroupMarker::Closed);
                    }) {
                        return false;
                    }
                }
            }
            true
        },
    ))?;

    if let Some(desc) = first_description {
        keep_active_shown(session, desc);
    }
    Ok(())
}

pub fn toggle_group(
    session: &mut DocumentSession,
    description: LineId,
) -> Result<(), CommandRefusal> {
    if !is_description(session, description) {
        return Err(CommandRefusal::Invalid);
    }
    let contents = group_contents(session.document(), description);
    if contents.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let level = group_depth(
        session
            .document()
            .line(description)
            .ok_or(CommandRefusal::Invalid)?,
    );
    let touches: BTreeSet<LineId> = contents.iter().copied().collect();
    session.run_keeping_marks(Command::new(
        b"Opening or closing tree",
        session.revision(),
        touches,
        true,
        |doc| {
            for &id in &contents {
                if !regroup(doc, id, None, |m| {
                    if let Some(slot) = m.get_mut(level) {
                        *slot = if *slot == GroupMarker::Closed {
                            GroupMarker::Opened
                        } else {
                            GroupMarker::Closed
                        };
                    }
                }) {
                    return false;
                }
            }
            true
        },
    ))?;
    keep_active_shown(session, description);
    Ok(())
}

pub fn rename_group(
    session: &mut DocumentSession,
    description: LineId,
    text: Vec<u8>,
) -> Result<(), CommandRefusal> {
    if !is_description(session, description) || text.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let version = session.next_change_version();
    session.run(Command::new(
        b"Setting tree description",
        session.revision(),
        [description].into_iter().collect(),
        true,
        move |doc| edit_line_versioned(doc, description, version, |l| l.text = text),
    ))
}

pub fn remove_group(
    session: &mut DocumentSession,
    description: LineId,
) -> Result<(), CommandRefusal> {
    if !is_description(session, description) {
        return Err(CommandRefusal::Invalid);
    }
    let contents = group_contents(session.document(), description);
    let level = group_depth(
        session
            .document()
            .line(description)
            .ok_or(CommandRefusal::Invalid)?,
    );
    let mut touches: BTreeSet<LineId> = contents.iter().copied().collect();
    touches.insert(description);
    let version = session.next_change_version();
    session.run(Command::new(
        b"Removing tree",
        session.revision(),
        touches,
        true,
        |doc| {
            for &id in &contents {
                if !regroup(doc, id, Some(version), |m| {
                    if level < m.len() {
                        m.remove(level);
                    }
                }) {
                    return false;
                }
            }
            doc.remove_line(description)
        },
    ))?;

    let mut selection = session.selection().clone();
    selection.selected.remove(&description);
    if selection.active == Some(description) {
        selection.active = contents.first().copied();
    }
    if selection.anchor == Some(description) {
        selection.anchor = selection.active;
    }
    session.set_selection(selection);
    Ok(())
}

pub fn select_group(
    session: &mut DocumentSession,
    description: LineId,
) -> Result<(), CommandRefusal> {
    if !is_description(session, description) {
        return Err(CommandRefusal::Invalid);
    }
    let contents = group_contents(session.document(), description);
    if contents.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let level = group_depth(
        session
            .document()
            .line(description)
            .ok_or(CommandRefusal::Invalid)?,
    );
    if any_closed_at(session, &contents, level) {
        let touches: BTreeSet<LineId> = contents.iter().copied().collect();
        session.run_keeping_marks(Command::new(
            b"Opening or closing tree",
            session.revision(),
            touches,
            true,
            |doc| {
                for &id in &contents {
                    if !regroup(doc, id, None, |m| {
                        if let Some(slot) = m.get_mut(level) {
                            *slot = GroupMarker::Opened;
                        }
                    }) {
                        return false;
                    }
                }
                true
            },
        ))?;
    }
    let active = session
        .selection()
        .active
        .or_else(|| contents.first().copied());
    let selection = Selection {
        active,
        selected: contents.iter().copied().collect(),
        anchor: active,
        extent: None,
    };
    session.set_selection(selection);
    Ok(())
}

pub fn add_lines_to_group(
    session: &mut DocumentSession,
    description: LineId,
) -> Result<(), CommandRefusal> {
    if !is_description(session, description) {
        return Err(CommandRefusal::Invalid);
    }
    let document = session.document();
    let target = document.line(description).ok_or(CommandRefusal::Invalid)?;
    let level = group_depth(target);
    let contents = group_contents(document, description);
    let in_group: BTreeSet<LineId> = contents.iter().copied().collect();
    let mut context = group_memberships(target);
    context.push(if any_closed_at(session, &contents, level) {
        GroupMarker::Closed
    } else {
        GroupMarker::Opened
    });
    let owners = group_owners(document);
    let owner_of = |id: LineId| owners.get(&id).copied().flatten();
    let target_owner = owner_of(description);

    let all_lines: Vec<Line> = document.lines().map(|l| (**l).clone()).collect();
    let mut before: Vec<LineId> = Vec::new();
    let mut after: Vec<LineId> = Vec::new();
    let mut taken: BTreeSet<LineId> = BTreeSet::new();
    let mut rebased: BTreeMap<LineId, Vec<GroupMarker>> = BTreeMap::new();
    let mut passed = false;

    for line in &all_lines {
        if line.id == description {
            passed = true;
            continue;
        }
        if !session.selection().selected.contains(&line.id)
            || in_group.contains(&line.id)
            || taken.contains(&line.id)
        {
            continue;
        }
        let mut unit = vec![line.id];
        if line.group == GroupMarker::Description {
            unit.extend(group_contents(document, line.id));
        }
        if unit.contains(&description) {
            return Err(CommandRefusal::Invalid);
        }
        for &id in &unit {
            taken.insert(id);
        }
        if passed {
            after.extend_from_slice(&unit);
        } else {
            before.extend_from_slice(&unit);
        }
        if owner_of(line.id) != target_owner {
            continue;
        }
        let base = group_depth(line);
        for &id in &unit {
            let own = document
                .line(id)
                .map(|l| group_memberships(l))
                .unwrap_or_default();
            let mut markers = context.clone();
            if base <= own.len() {
                markers.extend_from_slice(&own[base..]);
            }
            rebased.insert(id, markers);
        }
    }

    if before.is_empty() && after.is_empty() {
        return Err(CommandRefusal::Invalid);
    }

    let mut touches = taken.clone();
    touches.insert(description);
    let last_of_group = contents.last().copied().unwrap_or(description);
    let mut order: Vec<LineId> = Vec::with_capacity(all_lines.len());
    for line in &all_lines {
        if taken.contains(&line.id) {
            continue;
        }
        order.push(line.id);
        if line.id == description {
            order.extend_from_slice(&before);
        }
        if line.id == last_of_group {
            order.extend_from_slice(&after);
        }
    }

    let version = session.next_change_version();
    session.run(Command::new(
        b"Adding line to tree",
        session.revision(),
        touches,
        true,
        |doc| {
            for (&id, markers) in &rebased {
                let m = markers.clone();
                if !regroup(doc, id, Some(version), |cur| *cur = m) {
                    return false;
                }
            }
            let arranged: Vec<Arranged<_>> = order.iter().copied().map(Arranged::Keep).collect();
            doc.arrange_lines(arranged)
        },
    ))?;

    keep_active_shown(session, description);
    Ok(())
}

pub fn copy_group(session: &DocumentSession, description: LineId) -> Vec<u8> {
    if !is_description(session, description) {
        return Vec::new();
    }
    let mut ids = vec![description];
    ids.extend(group_contents(session.document(), description));
    clipboard_rows(session.document(), &ids, translation_mode(session), true)
}
