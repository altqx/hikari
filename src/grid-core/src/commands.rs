use std::cmp::Ordering;
use std::collections::{BTreeMap, BTreeSet};

use hikari_document::{
    Command, CommandRefusal, DocumentSession, Selection, SubtitleDocument, group_depth,
};
use hikari_override_tags::{TagName, TokenKind, parse_number, tokenize_bytes};
use hikari_subtitle::{
    Arranged, DocumentTime, FrameRate, GroupMarker, Line, LineId, Rounding, SubtitleFormat,
    TimeField, mul_div,
};

use crate::doc_ext::{
    append_shared, edit_line, insert_copy_after, insert_copy_before, insert_shared_after,
    insert_shared_before, mark_line_changed, ms, ms_of, select_all_ids, select_only,
    without_blocks, zero_it,
};
use crate::line_details::selected_lines;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InsertWhere {
    Before,
    After,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameTimes {
    pub start_ms: i64,
    pub end_ms: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    Join,
    WithPrevious,
    WithNext,
    KeepFirst,
    KeepLast,
    AsKaraoke,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortKey {
    Start,
    End,
    Style,
    Actor,
    Effect,
    Layer,
    Text,
    TextWithoutTags,
}

fn neighbour<'a>(
    lines: &'a [Line],
    index: usize,
    step: isize,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Option<&'a Line> {
    let mut i = index as isize + step;
    while i >= 0 && (i as usize) < lines.len() {
        let candidate = &lines[i as usize];
        if visible.is_none_or(|f| f(candidate.id)) {
            return Some(candidate);
        }
        i += step;
    }
    None
}

fn blank_copy(line: &Line) -> Line {
    let mut copy = line.clone();
    copy.text.clear();
    copy.clear_translation();
    copy.clear_extradata_ids();
    copy.clear_extra();
    copy
}

pub fn insert_line(
    session: &mut DocumentSession,
    where_: InsertWhere,
    video_ms: Option<i64>,
) -> Result<(), CommandRefusal> {
    let active = session.selection().active.ok_or(CommandRefusal::Invalid)?;
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let index = lines
        .iter()
        .position(|l| l.id == active)
        .ok_or(CommandRefusal::Invalid)?;
    let current = &lines[index];
    let mut line = blank_copy(current);

    if let Some(vms) = video_ms {
        line.start.value = ms(zero_it(vms));
        line.end.value = ms(zero_it(vms + 4_000));
    } else if where_ == InsertWhere::Before {
        line.end.value = current.start.value;
        let prev = neighbour(&lines, index, -1, None);
        line.start.value = match prev {
            Some(p) if p.end.value > current.start.value => p.end.value,
            _ => ms(ms_of(current.start.value) - 4_000),
        };
    } else {
        line.start.value = current.end.value;
        let next = neighbour(&lines, index, 1, None);
        line.end.value = match next {
            Some(n) if n.start.value > current.end.value => n.start.value,
            _ => ms(ms_of(current.end.value) + 4_000),
        };
    }

    let at = current.id;
    let mut added: Option<LineId> = None;
    session.run(Command::new(
        b"Inserting line",
        session.revision(),
        [at].into_iter().collect(),
        true,
        |doc| {
            added = match where_ {
                InsertWhere::Before => insert_shared_before(doc, at, line.clone()),
                InsertWhere::After => insert_shared_after(doc, at, line.clone()),
            };
            added.is_some()
        },
    ))?;
    if let Some(id) = added {
        session.set_selection(select_only(id));
    }
    Ok(())
}

pub fn insert_with_frame_times(
    session: &mut DocumentSession,
    where_: InsertWhere,
    frame: FrameTimes,
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let mut chosen: Vec<&Line> = lines
        .iter()
        .filter(|l| session.selection().selected.contains(&l.id))
        .collect();
    if chosen.is_empty()
        && let Some(active) = session.selection().active
        && let Some(line) = lines.iter().find(|l| l.id == active)
    {
        chosen.push(line);
    }
    if chosen.is_empty() {
        return Err(CommandRefusal::Invalid);
    }

    let copies: Vec<Line> = chosen
        .iter()
        .map(|l| {
            let mut copy = (*l).clone();
            copy.start.value = ms(zero_it(frame.start_ms));
            copy.end.value = ms(zero_it(frame.end_ms));
            copy
        })
        .collect();
    let first = chosen
        .first()
        .map(|l| l.id)
        .ok_or(CommandRefusal::Invalid)?;
    let last = chosen.last().map(|l| l.id).ok_or(CommandRefusal::Invalid)?;
    let touches: BTreeSet<LineId> = [first, last].into_iter().collect();

    let mut added = Vec::with_capacity(copies.len());
    session.run(Command::new(
        b"Duplicating lines",
        session.revision(),
        touches,
        true,
        |doc| {
            added.clear();
            let mut prev: Option<LineId> = None;
            for copy in &copies {
                let id = match prev {
                    Some(p) => insert_copy_after(doc, p, copy.clone()),
                    None => match where_ {
                        InsertWhere::Before => insert_copy_before(doc, first, copy.clone()),
                        InsertWhere::After => insert_copy_after(doc, last, copy.clone()),
                    },
                };
                let Some(id) = id else {
                    return false;
                };
                added.push(id);
                prev = Some(id);
            }
            true
        },
    ))?;
    session.set_selection(select_all_ids(&added));
    Ok(())
}

pub fn duplicate_lines(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
    keep_selection: bool,
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let selected = &session.selection().selected;
    let start = lines
        .iter()
        .position(|l| selected.contains(&l.id))
        .ok_or(CommandRefusal::Invalid)?;

    let mut run: Vec<&Line> = Vec::new();
    let mut last_in_run = lines[start].id;
    for line in &lines[start..] {
        if selected.contains(&line.id) {
            run.push(line);
            last_in_run = line.id;
        } else if visible.is_none_or(|f| f(line.id)) {
            break;
        } else {
            last_in_run = line.id;
        }
    }

    let copies: Vec<Line> = run.iter().map(|l| (*l).clone()).collect();
    let originals: Vec<LineId> = run.iter().map(|l| l.id).collect();
    let touches: BTreeSet<LineId> = originals.iter().copied().collect();

    let mut added = Vec::with_capacity(copies.len());
    session.run(Command::new(
        b"Duplicating lines",
        session.revision(),
        touches,
        true,
        |doc| {
            added.clear();
            let mut prev = last_in_run;
            for copy in &copies {
                let Some(id) = insert_copy_after(doc, prev, copy.clone()) else {
                    return false;
                };
                added.push(id);
                prev = id;
            }
            true
        },
    ))?;
    if keep_selection {
        session.set_selection(select_all_ids(&originals));
    } else {
        session.set_selection(select_all_ids(&added));
    }
    Ok(())
}

pub fn delete_lines(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let selected = &session.selection().selected;
    let mut first: Option<usize> = None;
    let mut doomed = Vec::new();
    for (i, &id) in lines.iter().enumerate() {
        if selected.contains(&id) {
            if first.is_none() {
                first = Some(i);
            }
            doomed.push(id);
        }
    }
    let Some(first) = first else {
        return Err(CommandRefusal::Invalid);
    };
    let touches: BTreeSet<LineId> = doomed.iter().copied().collect();
    session.run_keeping_marks(Command::new(
        b"Deleting lines",
        session.revision(),
        touches,
        true,
        |doc| {
            for &id in &doomed {
                if !doc.remove_line(id) {
                    return false;
                }
            }
            if doc.lines().next().is_none() {
                let default_line = Line {
                    style: b"Default".into(),
                    end: TimeField::empty(ms(5_000)),
                    ..Line::default()
                };
                return append_shared(doc, default_line).is_some();
            }
            true
        },
    ))?;
    let after: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    if !after.is_empty() {
        let pick = after[first.min(after.len() - 1)];
        session.set_selection(select_only(pick));
    }
    Ok(())
}

fn tags_only(text: &[u8]) -> Vec<u8> {
    let tokens = tokenize_bytes(text);
    let mut out = Vec::new();
    let mut drawing = false;
    let mut in_block = false;
    for tok in tokens {
        match tok.kind {
            TokenKind::BlockOpen => {
                in_block = true;
                out.extend_from_slice(tok.span.as_bytes(text));
            }
            TokenKind::BlockClose => {
                in_block = false;
                out.extend_from_slice(tok.span.as_bytes(text));
            }
            TokenKind::RawComment => {
                out.extend_from_slice(tok.span.as_bytes(text));
            }
            TokenKind::Tag {
                name, value_span, ..
            } => {
                if name == TagName::P
                    && let Ok(val) = std::str::from_utf8(value_span.as_bytes(text))
                    && let Some(n) = parse_number(val)
                {
                    drawing = n as i64 != 0;
                }
                out.extend_from_slice(tok.span.as_bytes(text));
            }
            TokenKind::PlainText => {
                if drawing && !in_block {
                    out.extend_from_slice(tok.span.as_bytes(text));
                }
            }
        }
    }
    out
}

fn replace_shown_selected_text(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
    name: &[u8],
    transform: impl Fn(&[u8]) -> Vec<u8>,
) -> Result<(), CommandRefusal> {
    let mut replacements: BTreeMap<LineId, Vec<u8>> = BTreeMap::new();
    for line in session.document().lines() {
        if session.selection().selected.contains(&line.id) && visible.is_none_or(|f| f(line.id)) {
            replacements.insert(line.id, transform(&line.text));
        }
    }
    if replacements.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let touches: BTreeSet<LineId> = replacements.keys().copied().collect();
    session.run_on_unlocked(Command::new(
        name,
        session.revision(),
        touches,
        true,
        move |doc| {
            for (id, text) in replacements {
                if !edit_line(doc, id, |l| l.text = text) {
                    return false;
                }
            }
            true
        },
    ))
}

pub fn delete_text(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    replace_shown_selected_text(session, visible, b"Deleting text", |_| Vec::new())
}

pub fn delete_text_keep_tags(
    session: &mut DocumentSession,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    replace_shown_selected_text(session, visible, b"Deleting text, keeping tags", tags_only)
}

fn joined_text(parts: &[&Line], translation: bool) -> Vec<u8> {
    let mut out = Vec::new();
    for line in parts {
        let t = if translation {
            line.translation()
        } else {
            line.text.as_slice()
        };
        if out.is_empty() {
            out = t.to_vec();
        } else if !t.is_empty() {
            out.extend_from_slice(b"\\N");
            out.extend_from_slice(t);
        }
    }
    out
}

fn centiseconds_of(t: DocumentTime) -> i64 {
    t.microseconds() / 10_000
}

fn as_karaoke(parts: &[&Line], start: DocumentTime, translation: bool) -> Vec<u8> {
    if translation && parts.iter().all(|l| l.translation().is_empty()) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut at = centiseconds_of(start);
    for line in parts {
        let from = centiseconds_of(line.start.value);
        if from > at {
            out.extend_from_slice(format!("{{\\k{}}}", from - at).as_bytes());
            at = from;
        }
        let duration = (centiseconds_of(line.end.value) - from).max(0);
        out.extend_from_slice(format!("{{\\k{duration}}}").as_bytes());
        out.extend_from_slice(if translation {
            line.translation()
        } else {
            &line.text
        });
        at += duration;
    }
    out
}

pub fn join_lines(
    session: &mut DocumentSession,
    kind: JoinKind,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let parts: Vec<&Line> = match kind {
        JoinKind::WithPrevious | JoinKind::WithNext => {
            let active = session.selection().active.ok_or(CommandRefusal::Invalid)?;
            let index = lines
                .iter()
                .position(|l| l.id == active)
                .ok_or(CommandRefusal::Invalid)?;
            let step = if kind == JoinKind::WithPrevious {
                -1
            } else {
                1
            };
            let other = neighbour(&lines, index, step, visible).ok_or(CommandRefusal::Invalid)?;
            if kind == JoinKind::WithPrevious {
                vec![other, &lines[index]]
            } else {
                vec![&lines[index], other]
            }
        }
        _ => {
            let chosen: Vec<&Line> = lines
                .iter()
                .filter(|l| {
                    session.selection().selected.contains(&l.id) && visible.is_none_or(|f| f(l.id))
                })
                .collect();
            let limit = if kind == JoinKind::Join { 20 } else { 500 };
            if chosen.len() < 2 || chosen.len() > limit {
                return Err(CommandRefusal::Invalid);
            }
            chosen
        }
    };

    let survivor = parts[0].id;
    let mut result = parts[0].clone();
    match kind {
        JoinKind::KeepFirst | JoinKind::KeepLast => {
            result.end.value = parts
                .last()
                .map(|l| l.end.value)
                .unwrap_or(result.end.value);
            if kind == JoinKind::KeepLast
                && let Some(last) = parts.last()
            {
                result.text = last.text.clone();
                result.set_translation(last.translation().to_vec());
            }
        }
        _ => {
            let mut start = parts[0].start.value;
            let mut end = parts[0].end.value;
            for line in &parts {
                start = start.min(line.start.value);
                end = end.max(line.end.value);
            }
            result.start.value = start;
            result.end.value = end;
            if kind == JoinKind::AsKaraoke {
                result.text = as_karaoke(&parts, start, false);
                result.set_translation(as_karaoke(&parts, start, true));
            } else {
                result.text = joined_text(&parts, false);
                result.set_translation(joined_text(&parts, true));
            }
        }
    }

    let touches: BTreeSet<LineId> = parts.iter().map(|l| l.id).collect();
    let remove_ids: Vec<LineId> = parts[1..].iter().map(|l| l.id).collect();
    let name: &[u8] = match kind {
        JoinKind::WithPrevious => b"Joining line with the previous line",
        JoinKind::WithNext => b"Joining line with the next line",
        JoinKind::KeepFirst => b"Joining lines and keeping the first",
        JoinKind::KeepLast => b"Joining lines and keeping the last",
        JoinKind::AsKaraoke => b"Joining lines as karaoke",
        JoinKind::Join => b"Joining lines",
    };

    session.run(Command::new(
        name,
        session.revision(),
        touches,
        true,
        move |doc| {
            if !edit_line(doc, survivor, |l| {
                l.start.value = result.start.value;
                let tr = result.translation().to_vec();
                l.end.value = result.end.value;
                l.text = result.text;
                l.set_translation(tr);
            }) {
                return false;
            }
            for id in remove_ids {
                if !doc.remove_line(id) {
                    return false;
                }
                doc.mark_join(id, survivor);
            }
            true
        },
    ))?;
    session.set_selection(select_only(survivor));
    Ok(())
}

pub fn swap_lines(session: &mut DocumentSession) -> Result<(), CommandRefusal> {
    let lines: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let rows: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, id)| session.selection().selected.contains(id))
        .map(|(i, _)| i)
        .collect();
    if rows.len() != 2 {
        return Err(CommandRefusal::Invalid);
    }
    let first = lines[rows[0]];
    let second = lines[rows[1]];
    let active_row = session
        .selection()
        .active
        .and_then(|a| lines.iter().position(|&id| id == a));
    let after_second = lines.get(rows[1] + 1).copied();

    let version = session.next_change_version();
    session.run(Command::new(
        b"Swapping lines",
        session.revision(),
        [first, second].into_iter().collect(),
        true,
        |doc| {
            doc.move_line(second, Some(first))
                && doc.move_line(first, after_second)
                && mark_line_changed(doc, first, version)
                && mark_line_changed(doc, second, version)
        },
    ))?;

    let now: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let active = active_row.and_then(|r| now.get(r).copied());
    let selection = Selection {
        active,
        selected: [now[rows[0]], now[rows[1]]].into_iter().collect(),
        anchor: active,
        extent: None,
    };
    session.set_selection(selection);
    Ok(())
}

/// Gives every selected Line the style `style` in one step.
pub fn set_style(
    session: &mut DocumentSession,
    style: &[u8],
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let lines: BTreeSet<LineId> = selected_lines(session, visible)
        .filter(|line| *line.style != *style)
        .map(|line| line.id)
        .collect();
    if lines.is_empty() {
        return Ok(());
    }
    session.run_on_unlocked(Command::new(
        b"Set style",
        session.revision(),
        lines.clone(),
        true,
        |document| {
            lines
                .iter()
                .all(|&line| edit_line(document, line, |line| line.style = style.into()))
        },
    ))
}

struct LineTree {
    parent: Vec<usize>,
    span_end: Vec<usize>,
    children: BTreeMap<usize, Vec<usize>>,
}

const TREE_TOP: usize = usize::MAX;

fn tree_of(lines: &[&Line]) -> LineTree {
    let n = lines.len();
    let mut parent = vec![TREE_TOP; n];
    let mut span_end = vec![0usize; n];
    let mut children: BTreeMap<usize, Vec<usize>> = BTreeMap::new();
    let mut open: Vec<Option<usize>> = Vec::new();

    for (i, line) in lines.iter().enumerate() {
        open.resize(group_depth(line), None);
        if let Some(p) = open.iter().rev().flatten().next().copied() {
            parent[i] = p;
        }
        children.entry(parent[i]).or_default().push(i);
        if line.group == GroupMarker::Description {
            open.push(Some(i));
        }
    }
    for i in (0..n).rev() {
        span_end[i] = match children.get(&i).and_then(|c| c.last().copied()) {
            Some(last_child) => span_end[last_child],
            None => i + 1,
        };
    }
    LineTree {
        parent,
        span_end,
        children,
    }
}

fn append_span(tree: &LineTree, item: usize, out: &mut Vec<usize>) {
    out.push(item);
    if let Some(kids) = tree.children.get(&item) {
        for &child in kids {
            append_span(tree, child, out);
        }
    }
}

fn moved_tree(
    session: &DocumentSession,
    lines: &[&Line],
    up: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Option<LineTree> {
    let n = lines.len();
    let mut tree = tree_of(lines);
    let mut shown_before = vec![0usize; n + 1];
    for (i, line) in lines.iter().enumerate() {
        shown_before[i + 1] = shown_before[i] + usize::from(visible.is_none_or(|f| f(line.id)));
    }
    let is_shown = |item: usize| shown_before[tree.span_end[item]] > shown_before[item];

    let mut units: BTreeSet<usize> = BTreeSet::new();
    for (i, line) in lines.iter().enumerate() {
        if !session.selection().selected.contains(&line.id) || visible.is_some_and(|f| !f(line.id))
        {
            continue;
        }
        let lifts = line.group != GroupMarker::Description && tree.parent[i] != TREE_TOP;
        units.insert(if lifts { tree.parent[i] } else { i });
    }
    let filtered_units: BTreeSet<usize> = units
        .iter()
        .copied()
        .filter(|&item| {
            let mut p = tree.parent[item];
            while p != TREE_TOP {
                if units.contains(&p) {
                    return false;
                }
                p = tree.parent[p];
            }
            true
        })
        .collect();

    let mut moved = false;
    for items in tree.children.values_mut() {
        let slots: Vec<usize> = items
            .iter()
            .enumerate()
            .filter(|&(_, &item)| is_shown(item))
            .map(|(k, _)| k)
            .collect();
        let mut seq: Vec<usize> = slots.iter().map(|&k| items[k]).collect();
        if !up {
            seq.reverse();
        }
        let mut has_prev = false;
        for k in 0..seq.len() {
            if !filtered_units.contains(&seq[k]) {
                has_prev = true;
            } else if has_prev {
                seq.swap(k - 1, k);
                moved = true;
            }
        }
        if !up {
            seq.reverse();
        }
        for (s, &slot) in slots.iter().enumerate() {
            items[slot] = seq[s];
        }
    }

    moved.then_some(tree)
}

fn moved_order(
    session: &DocumentSession,
    up: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Option<Vec<LineId>> {
    let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    let tree = moved_tree(session, &lines, up, visible)?;
    let mut rows = Vec::with_capacity(lines.len());
    if let Some(top_items) = tree.children.get(&TREE_TOP) {
        for &item in top_items {
            append_span(&tree, item, &mut rows);
        }
    }
    Some(rows.into_iter().map(|r| lines[r].id).collect())
}

pub fn can_move_lines(
    session: &DocumentSession,
    up: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> bool {
    if session.selection().selected.is_empty() {
        return false;
    }
    let lines: Vec<&Line> = session.document().lines().map(|l| &**l).collect();
    moved_tree(session, &lines, up, visible).is_some()
}

pub fn move_lines(
    session: &mut DocumentSession,
    up: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let order = moved_order(session, up, visible).ok_or(CommandRefusal::Invalid)?;
    let current_ids: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    let moved: BTreeSet<LineId> = current_ids
        .iter()
        .zip(&order)
        .filter(|(a, b)| a != b)
        .map(|(&a, _)| a)
        .collect();
    let version = session.next_change_version();
    session.run(Command::new(
        b"Moving lines",
        session.revision(),
        moved.clone(),
        true,
        move |doc| {
            let arranged: Vec<Arranged<_>> = order.iter().copied().map(Arranged::Keep).collect();
            if !doc.arrange_lines(arranged) {
                return false;
            }
            for &id in &moved {
                mark_line_changed(doc, id, version);
            }
            true
        },
    ))
}

pub fn make_continuous(
    session: &mut DocumentSession,
    with_previous: bool,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let chosen: Vec<(usize, LineId)> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| {
            session.selection().selected.contains(&l.id) && visible.is_none_or(|f| f(l.id))
        })
        .map(|(i, l)| (i, l.id))
        .collect();
    if chosen.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let mut changes: Vec<(LineId, DocumentTime)> = Vec::new();
    for &(i, id) in &chosen {
        if with_previous && i >= 1 {
            changes.push((id, lines[i - 1].end.value));
        } else if !with_previous && i + 1 < lines.len() {
            changes.push((id, lines[i + 1].start.value));
        }
    }
    let touches: BTreeSet<LineId> = chosen.iter().map(|&(_, id)| id).collect();
    let selection = session.selection().clone();
    session.run_on_unlocked(Command::new(
        b"Setting line times as continuous",
        session.revision(),
        touches,
        true,
        |doc| {
            for &(id, time) in &changes {
                if !edit_line(doc, id, |l| {
                    if with_previous {
                        l.start.value = time;
                    } else {
                        l.end.value = time;
                    }
                }) {
                    return false;
                }
            }
            true
        },
    ))?;
    session.set_selection(selection);
    Ok(())
}

pub type TextComparator<'a> = &'a dyn Fn(&[u8], &[u8]) -> Ordering;

pub fn sort_lines(
    session: &mut DocumentSession,
    key: SortKey,
    selected_only: bool,
    compare: Option<TextComparator<'_>>,
) -> Result<(), CommandRefusal> {
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let selection = session.selection().clone();
    let rows: Vec<usize> = lines
        .iter()
        .enumerate()
        .filter(|(_, l)| !selected_only || selection.selected.contains(&l.id))
        .map(|(i, _)| i)
        .collect();
    if rows.is_empty() {
        return Err(CommandRefusal::Invalid);
    }

    let cmp_text = |a: &[u8], b: &[u8]| match compare {
        Some(f) => f(a, b),
        None => a.cmp(b),
    };
    let mut stripped: BTreeMap<LineId, Vec<u8>> = BTreeMap::new();
    if key == SortKey::TextWithoutTags {
        for &row in &rows {
            stripped.insert(lines[row].id, without_blocks(&lines[row].text));
        }
    }

    let mut items: Vec<&Line> = rows.iter().map(|&r| &lines[r]).collect();
    items.sort_by(|a, b| {
        let (sa, sb) = (ms_of(a.start.value), ms_of(b.start.value));
        let (ea, eb) = (ms_of(a.end.value), ms_of(b.end.value));
        match key {
            SortKey::Start => sa.cmp(&sb).then_with(|| ea.cmp(&eb)),
            SortKey::End => ea.cmp(&eb).then_with(|| sa.cmp(&sb)),
            SortKey::Style => cmp_text(&a.style, &b.style).then_with(|| sa.cmp(&sb)),
            SortKey::Actor => cmp_text(&a.actor, &b.actor).then_with(|| sa.cmp(&sb)),
            SortKey::Effect => cmp_text(&a.effect, &b.effect).then_with(|| sa.cmp(&sb)),
            SortKey::Layer => a.layer.value.cmp(&b.layer.value).then_with(|| sa.cmp(&sb)),
            SortKey::Text => cmp_text(&a.text, &b.text),
            SortKey::TextWithoutTags => cmp_text(&stripped[&a.id], &stripped[&b.id]),
        }
    });

    let mut order: Vec<LineId> = lines.iter().map(|l| l.id).collect();
    let mut changed = false;
    for (k, &row) in rows.iter().enumerate() {
        if order[row] != items[k].id {
            changed = true;
            order[row] = items[k].id;
        }
    }
    if !changed {
        return Ok(());
    }

    let mut selected_rows: Vec<usize> = Vec::new();
    let mut active_row: Option<usize> = None;
    let mut anchor_row: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        if selection.selected.contains(&line.id) {
            selected_rows.push(i);
        }
        if selection.active == Some(line.id) {
            active_row = Some(i);
        }
        if selection.anchor == Some(line.id) {
            anchor_row = Some(i);
        }
    }
    let moved: Vec<LineId> = rows
        .iter()
        .filter(|&&r| order[r] != lines[r].id)
        .map(|&r| order[r])
        .collect();
    let touches: BTreeSet<LineId> = order.iter().copied().collect();

    let version = session.next_change_version();
    session.run(Command::new(
        b"Sorting subtitles",
        session.revision(),
        touches,
        true,
        |doc| {
            let arranged: Vec<Arranged<_>> = order.iter().copied().map(Arranged::Keep).collect();
            if !doc.arrange_lines(arranged) {
                return false;
            }
            for &id in &moved {
                if !mark_line_changed(doc, id, version) {
                    return false;
                }
            }
            true
        },
    ))?;

    let next_selection = Selection {
        active: active_row.map(|r| order[r]),
        selected: selected_rows.into_iter().map(|r| order[r]).collect(),
        anchor: anchor_row.map(|r| order[r]),
        extent: None,
    };
    session.set_selection(next_selection);
    Ok(())
}

fn microdvd_rate(doc: &SubtitleDocument) -> Result<Option<FrameRate>, CommandRefusal> {
    if doc.parts().format != SubtitleFormat::MicroDvd {
        return Ok(None);
    }
    match doc.parts().frame_rate {
        Some(rate) if rate.numerator > 0 && rate.denominator > 0 => Ok(Some(rate)),
        _ => Err(CommandRefusal::Invalid),
    }
}

fn set_new_time(
    field: &mut TimeField,
    frame: &mut Option<i64>,
    value: i64,
    rate: Option<FrameRate>,
) {
    let clamped = value.max(0);
    field.value = ms(clamped);
    if let Some(rate) = rate
        && let Ok(at) = mul_div(
            clamped,
            rate.numerator,
            rate.denominator,
            1000,
            Rounding::Ceil,
        )
    {
        *frame = Some(at);
    }
}

fn retime_all(
    session: &mut DocumentSession,
    name: &[u8],
    retime: impl Fn(i64) -> i64,
) -> Result<(), CommandRefusal> {
    let rate = microdvd_rate(session.document())?;
    let times: Vec<(LineId, i64, i64)> = session
        .document()
        .lines()
        .map(|l| {
            (
                l.id,
                retime(ms_of(l.start.value)),
                retime(ms_of(l.end.value)),
            )
        })
        .collect();
    let touches: BTreeSet<LineId> = times.iter().map(|&(id, _, _)| id).collect();
    session.run_on_unlocked(Command::new(
        name,
        session.revision(),
        touches,
        true,
        |doc| {
            for &(id, start, end) in &times {
                if !edit_line(doc, id, |l| {
                    let mut sf = l.start_frame();
                    let mut ef = l.end_frame();
                    set_new_time(&mut l.start, &mut sf, start, rate);
                    set_new_time(&mut l.end, &mut ef, end, rate);
                    l.set_start_frame(sf);
                    l.set_end_frame(ef);
                }) {
                    return false;
                }
            }
            true
        },
    ))
}

pub fn set_fps_from_video(
    session: &mut DocumentSession,
    video_ms: i64,
    visible: Option<&dyn Fn(LineId) -> bool>,
) -> Result<(), CommandRefusal> {
    let chosen: Vec<i64> = session
        .document()
        .lines()
        .filter(|l| session.selection().selected.contains(&l.id) && visible.is_none_or(|f| f(l.id)))
        .map(|l| ms_of(l.start.value))
        .collect();
    if chosen.len() != 2 {
        return Err(CommandRefusal::Invalid);
    }
    let first_time = chosen[0] as i32;
    let second_time = chosen[1] as i32;
    let diff_video = (video_ms - i64::from(second_time)) as f32;
    let diff_lines = (second_time - first_time) as f32;
    if diff_lines == 0.0 {
        return Err(CommandRefusal::Invalid);
    }
    retime_all(session, b"Setting FPS from video", move |t| {
        t + i64::from((diff_video * ((t - i64::from(first_time)) as f32 / diff_lines)) as i32)
    })
}

/// Where a time in milliseconds lands when the subtitles go from `old_fps` to `new_fps`.
pub fn time_at_new_fps(ms: i64, old_fps: f64, new_fps: f64) -> i64 {
    i64::from((ms as f64 * (old_fps / new_fps)) as i32)
}

pub fn set_new_fps(
    session: &mut DocumentSession,
    old_fps: f64,
    new_fps: f64,
) -> Result<(), CommandRefusal> {
    if !old_fps.is_finite() || !new_fps.is_finite() || old_fps <= 0.0 || new_fps <= 0.0 {
        return Err(CommandRefusal::Invalid);
    }
    retime_all(session, b"Setting custom FPS", move |t| {
        time_at_new_fps(t, old_fps, new_fps)
    })
}
