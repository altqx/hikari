use hikari_subtitle::{Document, FxHashMap, GroupMarker, Line, LineId, LinePayload};

fn is_member(marker: GroupMarker) -> bool {
    matches!(marker, GroupMarker::Opened | GroupMarker::Closed)
}

/// One `[tree_opened]` / `[tree_closed]` marker per group the line is inside, outermost first.
pub fn group_memberships(line: &Line) -> Vec<GroupMarker> {
    let mut out = line.outer_groups().to_vec();
    if is_member(line.group) {
        out.push(line.group);
    }
    out
}

pub fn group_depth(line: &Line) -> usize {
    line.group_depth()
}

fn walk_groups<L: LinePayload + std::ops::Deref<Target = Line>>(
    document: &Document<L>,
    mut visit: impl FnMut(&Line, &[Option<LineId>]),
) {
    let mut open: Vec<Option<LineId>> = Vec::new();
    for line in document.lines() {
        let line: &Line = line;
        open.resize(group_depth(line), None);
        visit(line, &open);
        if line.group == GroupMarker::Description {
            open.push(Some(line.id));
        }
    }
}

/// The description of each line's innermost group, or `None` for an orphan. Unboxed lines are absent.
pub fn group_owners<L: LinePayload + std::ops::Deref<Target = Line>>(
    document: &Document<L>,
) -> FxHashMap<LineId, Option<LineId>> {
    let mut owners = FxHashMap::default();
    walk_groups(document, |line, enclosing| {
        if let Some(&owner) = enclosing.last() {
            owners.insert(line.id, owner);
        }
    });
    owners
}

/// Lines `after` breaks: a new orphan, or a line whose markers did not change yet landed in another group.
pub fn group_breaks<L: LinePayload + std::ops::Deref<Target = Line>>(
    before: &Document<L>,
    after: &Document<L>,
) -> Vec<LineId> {
    let now = group_owners(after);
    if now.is_empty() {
        return Vec::new();
    }
    let was = group_owners(before);
    let mut broken = Vec::new();
    for line in after.lines() {
        let line: &Line = line;
        let Some(&current) = now.get(&line.id) else {
            continue;
        };
        let old = was.get(&line.id).copied();
        let was_orphan = matches!(old, Some(None));
        match current {
            None => {
                if !was_orphan {
                    broken.push(line.id);
                }
            }
            Some(current_owner) => {
                if let Some(Some(old_owner)) = old
                    && old_owner != current_owner
                {
                    let regrouped = before.line(line.id).is_some_and(|prev| {
                        let prev: &Line = prev;
                        prev.group != line.group || prev.outer_groups() != line.outer_groups()
                    });
                    if !regrouped {
                        broken.push(line.id);
                    }
                }
            }
        }
    }
    broken
}

/// A description's direct members and inner descriptions, in document order.
pub fn group_members<L: LinePayload + std::ops::Deref<Target = Line>>(
    document: &Document<L>,
    description: LineId,
) -> Vec<LineId> {
    let mut out = Vec::new();
    walk_groups(document, |line, enclosing| {
        if enclosing.last().copied() == Some(Some(description)) {
            out.push(line.id);
        }
    });
    out
}

/// Every line inside a description's group at any depth, in document order.
pub fn group_contents<L: LinePayload + std::ops::Deref<Target = Line>>(
    document: &Document<L>,
    description: LineId,
) -> Vec<LineId> {
    let mut out = Vec::new();
    walk_groups(document, |line, enclosing| {
        if enclosing.contains(&Some(description)) {
            out.push(line.id);
        }
    });
    out
}
