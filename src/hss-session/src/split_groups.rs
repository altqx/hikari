use crate::binding::HssBinding;
use crate::project::OriginKind;
use hikari_document::{
    Command, CommandRefusal, DocumentSession, SubtitleDocument, group_memberships,
};
use hikari_hss::HssId;
use hikari_subtitle::{Arranged, GroupMarker, Line, LineId};
use std::collections::{BTreeSet, HashMap};
use std::ops::Range;

/// A group whose Lines aren't all next to each other, so it shows more than once.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SplitGroup {
    pub name: String,
    /// The Line that names its second part.
    pub header: LineId,
}

struct Part {
    header: LineId,
    level: usize,
    /// The header with all that is in it.
    rows: Range<usize>,
}

/// The parts of each group that has more than one, in Document order.
fn split_parts(document: &SubtitleDocument) -> Vec<Vec<Part>> {
    let Some(binding) = HssBinding::of(document) else {
        return Vec::new();
    };
    let mut headers: HashMap<&HssId, Vec<usize>> = HashMap::new();
    for (row, line) in document.lines().enumerate() {
        if line.group == GroupMarker::Description
            && let Some(origin) = binding.origin(line.id)
            && matches!(origin.kind, OriginKind::Group { .. })
        {
            headers.entry(&origin.id).or_default().push(row);
        }
    }
    headers.retain(|_, rows| rows.len() > 1);
    if headers.is_empty() {
        return Vec::new();
    }
    let lines: Vec<(LineId, usize)> = document
        .lines()
        .map(|line| (line.id, line.group_depth()))
        .collect();
    let part = |row: usize| {
        let (header, level) = lines[row];
        let inside = lines[row + 1..].iter();
        let inside = inside.take_while(|(_, depth)| *depth > level).count();
        Part {
            header,
            level,
            rows: row..row + 1 + inside,
        }
    };
    let mut split: Vec<Vec<Part>> = headers
        .into_values()
        .map(|rows| rows.into_iter().map(part).collect())
        .collect();
    split.sort_by_key(|parts| parts[0].rows.start);
    split
}

pub fn split_groups(document: &SubtitleDocument) -> Vec<SplitGroup> {
    let named = |parts: Vec<Part>| {
        let header = parts.get(1)?.header;
        let name = String::from_utf8_lossy(&document.line(header)?.text).into_owned();
        Some(SplitGroup { name, header })
    };
    split_parts(document)
        .into_iter()
        .filter_map(named)
        .collect()
}

/// Whether `header` names a part of a group that has more parts.
pub fn is_split_group(document: &SubtitleDocument, header: LineId) -> bool {
    let split = split_parts(document);
    split.iter().flatten().any(|part| part.header == header)
}

fn regroup(
    document: &mut SubtitleDocument,
    line: LineId,
    edit: impl FnOnce(&mut Vec<GroupMarker>),
) -> bool {
    let Some(mut line) = document.line(line).cloned() else {
        return false;
    };
    let before = group_memberships(&line);
    let mut markers = before.clone();
    edit(&mut markers);
    if markers == before {
        return true;
    }
    let names_one = line.group == GroupMarker::Description;
    let edited = line.make_mut();
    edited.set_group_markers(markers, names_one);
    edited.edited = true;
    line.refresh_meta();
    document.replace_line(line)
}

/// Brings the other parts of the group that `header` names to the end of its first one, as one undo step called `name`.
pub fn move_together(
    session: &mut DocumentSession,
    name: &str,
    header: LineId,
) -> Result<(), CommandRefusal> {
    let document = session.document();
    let split = split_parts(document);
    let parts = split
        .iter()
        .find(|parts| parts.iter().any(|part| part.header == header));
    let (first, others) = parts
        .and_then(|parts| parts.split_first())
        .ok_or(CommandRefusal::Invalid)?;
    let around = document.line(first.header);
    let around = around.map_or_else(Vec::new, |line| group_memberships(line));

    let lines: Vec<LineId> = document.lines().map(|line| line.id).collect();
    let moved: Vec<(LineId, usize)> = others
        .iter()
        .flat_map(|part| lines[part.rows.clone()].iter().map(|&it| (it, part.level)))
        .collect();
    let touches: BTreeSet<LineId> = moved.iter().map(|(line, _)| *line).collect();
    let (before, after) = lines.split_at(first.rows.end);
    let order: Vec<_> = before
        .iter()
        .chain(moved.iter().map(|(line, _)| line))
        .chain(after.iter().filter(|line| !touches.contains(line)))
        .map(|&line| Arranged::Keep(line))
        .collect();
    let revision = session.revision();
    session.run(Command::new(name, revision, touches, true, |document| {
        let is_regrouped = moved.iter().all(|&(line, level)| {
            regroup(document, line, |markers| {
                markers.splice(..level, around.iter().copied());
            })
        });
        is_regrouped && document.arrange_lines(order)
    }))
}

/// Gives a group one header again where an edit brought its parts together or left one of them empty, as reading the
/// saved file would.
pub(crate) fn join_parts(before: &SubtitleDocument, after: &mut SubtitleDocument) -> bool {
    let depth = |document: &SubtitleDocument, line| document.line(line).map(|it| it.group_depth());
    let may_join = after.reordered()
        || after
            .touched()
            .iter()
            .any(|&line| depth(before, line) != depth(after, line));
    if !may_join {
        return true;
    }
    loop {
        let split = split_parts(after);
        let Some((kept, dropped)) = split.iter().find_map(|parts| joining(parts)) else {
            return true;
        };
        if !join(after, kept, dropped) {
            return false;
        }
    }
}

/// The part to keep and the one whose header goes.
fn joining(parts: &[Part]) -> Option<(&Part, &Part)> {
    parts.windows(2).find_map(|pair| {
        let [first, next] = pair else {
            return None;
        };
        let is_inside = next.rows.start < first.rows.end;
        let follows = next.rows.start == first.rows.end && next.level == first.level;
        if is_inside || follows || next.rows.len() == 1 {
            Some((first, next))
        } else {
            (first.rows.len() == 1).then_some((next, first))
        }
    })
}

fn join(document: &mut SubtitleDocument, kept: &Part, dropped: &Part) -> bool {
    let lines: Vec<LineId> = document.lines().map(|line| line.id).collect();
    let is_inside = kept.rows.contains(&dropped.rows.start);
    if is_inside {
        for &line in &lines[dropped.rows.start + 1..dropped.rows.end] {
            if !regroup(document, line, |markers| {
                markers.remove(dropped.level);
            }) {
                return false;
            }
        }
    }
    if !keep_new_name(document, kept.header, dropped.header) {
        return false;
    }
    document.mark_join(dropped.header, kept.header);
    if !document.remove_line(dropped.header) {
        return false;
    }

    let end = if kept.rows.end == dropped.rows.start {
        dropped.rows.end
    } else {
        kept.rows.end
    };
    let held = lines[kept.rows.start + 1..end].iter();
    let held: Vec<LineId> = held.copied().filter(|it| *it != dropped.header).collect();
    let fold = |line: &LineId| {
        let line: &Line = document.line(*line)?;
        group_memberships(line).get(kept.level).copied()
    };
    let is_open = held
        .iter()
        .any(|line| fold(line) == Some(GroupMarker::Opened));
    !is_open
        || held.iter().all(|&line| {
            regroup(document, line, |markers| {
                if let Some(marker) = markers.get_mut(kept.level) {
                    *marker = GroupMarker::Opened;
                }
            })
        })
}

fn keep_new_name(document: &mut SubtitleDocument, kept: LineId, dropped: LineId) -> bool {
    let new_name = |header: LineId| {
        let read = HssBinding::of(document)?.opened_as(header)?;
        let now = &document.line(header)?.text;
        (*now != read.text).then(|| now.clone())
    };
    let (None, Some(name)) = (new_name(kept), new_name(dropped)) else {
        return true;
    };
    let Some(mut line) = document.line(kept).cloned() else {
        return false;
    };
    let edited = line.make_mut();
    edited.text = name;
    edited.edited = true;
    line.refresh_meta();
    document.replace_line(line)
}
