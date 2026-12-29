use hikari_document::{Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument};
use hikari_subtitle::{DocumentTime, Line, LineId, LineVisibility, SharedLine};
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TagRemovalLines {
    Selected,
    File,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TagRemovalChange {
    pub id: LineId,
    pub row: i32,
    pub before: Vec<u8>,
    pub after: Vec<u8>,
    pub deleted: bool,
}

/// Computes preview changes using a custom cleaner callback.
pub fn tag_removal_changes_with(
    session: &DocumentSession,
    lines: TagRemovalLines,
    delete_empty_lines: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
    mut clean: impl FnMut(&[u8]) -> Vec<u8>,
) -> Vec<TagRemovalChange> {
    let mut changes = Vec::new();
    for (idx, line) in session.document().lines().enumerate() {
        let in_scope = match lines {
            TagRemovalLines::File => !line.comment,
            TagRemovalLines::Selected => {
                session.selection().selected.contains(&line.id)
                    && line.visibility != LineVisibility::Hidden
                    && visible.is_none_or(|v| v(line.id))
            }
        };
        if !in_scope {
            continue;
        }
        let after = clean(&line.text);
        let deleted = delete_empty_lines && after.is_empty();
        if after != line.text || deleted {
            changes.push(TagRemovalChange {
                id: line.id,
                row: (idx + 1) as i32,
                before: line.text.clone(),
                after,
                deleted,
            });
        }
    }
    changes
}

/// Applies tag removal with a custom cleaner callback as one `"Remove tags"` undo step.
pub fn remove_tags_with(
    session: &mut DocumentSession,
    lines: TagRemovalLines,
    delete_empty_lines: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
    clean: impl FnMut(&[u8]) -> Vec<u8>,
) -> Result<usize, CommandRefusal> {
    let changes = tag_removal_changes_with(session, lines, delete_empty_lines, visible, clean);
    if changes.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let count = changes.len();
    let mut touched = BTreeSet::new();
    let mut deleted = BTreeSet::new();
    for c in &changes {
        touched.insert(c.id);
        if c.deleted {
            deleted.insert(c.id);
        }
    }
    let before = session.selection().clone();
    let active_row = before
        .active
        .and_then(|a| session.document().lines().position(|l| l.id == a))
        .unwrap_or(0);
    let revision = session.revision();
    let change_version = session.next_change_version();
    session.run_on_unlocked_keeping_marks(Command {
        name: b"Remove tags".to_vec(),
        expected_revision: revision,
        touches: touched,
        keep_groups: true,
        apply: move |d: &mut SubtitleDocument| {
            for c in changes {
                if c.deleted {
                    if !d.remove_line(c.id) {
                        return false;
                    }
                } else {
                    let Some(existing) = d.line(c.id) else {
                        return false;
                    };
                    let mut next = (**existing).clone();
                    next.text = c.after;
                    next.edited = true;
                    next.change_version = change_version;
                    if !d.replace_line(SharedLine::new(next)) {
                        return false;
                    }
                }
            }
            if d.lines().next().is_none() {
                let line = Line {
                    style: b"Default".into(),
                    end: hikari_subtitle::TimeField::empty(DocumentTime::from_microseconds(
                        5_000_000,
                    )),
                    ..Line::default()
                };
                return d.append_line(&SharedLine::new(line)).is_some();
            }
            true
        },
    })?;
    if !deleted.is_empty() {
        let now: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
        let mut selection = Selection::default();
        for id in &before.selected {
            if !deleted.contains(id) {
                selection.selected.insert(*id);
            }
        }
        if let Some(a) = before.active
            && !deleted.contains(&a)
        {
            selection.active = Some(a);
        } else if !now.is_empty() {
            selection.active = Some(now[active_row.min(now.len() - 1)]);
        }
        if let Some(a) = selection.active {
            selection.selected.insert(a);
        }
        session.set_selection(selection);
    }
    Ok(count)
}
