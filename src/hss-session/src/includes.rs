use crate::binding::{
    HssBinding, IncludeProblem, IncludeSource, document_info, document_styles, resolve,
};
use crate::line_kinds::LineKind;
use crate::project::{
    GroupSource, Groups, IncludedContent, Origin, OriginKind, effective_styles, group_line,
    group_origin_kind, info_pairs, project_included, style_records,
};
use crate::reconcile::{same_locked_line, text};
use hikari_document::{SubtitleDocument, group_memberships};
use hikari_hss::{HssDocument, HssId, IncludeSpec};
use hikari_subtitle::{
    Arranged, GroupMarker, Line, LineId, NativeSource, SharedLine, StyleRecord, StyleSlot,
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Other `include:` entries for a `.hss` Document, with what they lead to.
#[derive(Debug, Clone)]
pub struct ChangedIncludes {
    includes: Vec<IncludeSpec>,
    included: Option<IncludedContent>,
    problems: Vec<IncludeProblem>,
}

impl ChangedIncludes {
    /// Reads what the entries of `document` lead to once `change` has changed them. `None` when it isn't an editable `.hss`.
    pub fn read(
        document: &SubtitleDocument,
        change: impl FnOnce(&mut Vec<IncludeSpec>),
        source: &IncludeSource<'_>,
    ) -> Option<Self> {
        let binding = HssBinding::of(document).filter(|it| !it.hss.is_read_only())?;
        let mut hss = HssDocument::clone(&binding.hss);
        change(&mut hss.header.includes);
        let (included, problems) = resolve(&hss, Some(source));
        Some(Self {
            includes: hss.header.includes,
            included,
            problems,
        })
    }

    pub fn problems(&self) -> &[IncludeProblem] {
        &self.problems
    }

    /// Whether the included entries, their contents or their problems differ from what `document` holds.
    pub fn differs(&self, document: &SubtitleDocument) -> bool {
        let Some(binding) = HssBinding::of(document) else {
            return false;
        };
        binding.hss.header.includes != self.includes
            || binding.included.as_deref() != self.included.as_ref()
            || binding.include_problems() != self.problems
    }

    /// Gives `document` these entries with their Lines and styles, and keeps every other edit. Run it in a Command, so
    /// that undo brings the earlier ones back. `false`, with nothing changed, when it can't be done.
    pub fn apply(self, document: &mut SubtitleDocument) -> bool {
        let Some(before) = HssBinding::of(document).cloned() else {
            return false;
        };
        let mut hss = HssDocument::clone(&before.hss);
        if hss.header.includes != self.includes {
            hss.header.includes = self.includes;
            hss.header.meta.edited = true;
        }

        let mut working = document.clone();
        let Some(origins) = arrange_lines(&mut working, &before, &hss, self.included.as_ref())
        else {
            return false;
        };
        let old_styles = effective_styles(&before.hss, before.included.as_deref());
        let new_styles = effective_styles(&hss, self.included.as_ref());
        if !working.rearrange_styles(&style_slots(
            &working,
            &style_records(&old_styles),
            &style_records(&new_styles),
        )) {
            return false;
        }
        let known: HashSet<Vec<u8>> = document_info(&working)
            .into_iter()
            .map(|(k, _)| k)
            .collect();
        let had = info_pairs(&before.hss, &old_styles);
        for pair in info_pairs(&hss, &new_styles) {
            if !had.contains(&pair) && !known.contains(&pair.0) {
                working.set_script_info(&pair.0, pair.1);
            }
        }
        let changed = before.with_includes(hss, self.included, origins, self.problems);
        working.set_native(Some(NativeSource::new(changed)));
        *document = working;
        true
    }
}

/// The styles `wanted` shows, each as `document` has it now, without the ones it removed, then its own new ones.
fn style_slots(
    document: &SubtitleDocument,
    before: &[StyleRecord],
    wanted: &[StyleRecord],
) -> Vec<StyleSlot> {
    let shown = document_styles(document);
    let mut left: Vec<usize> = (0..shown.len()).collect();
    let mut slots = Vec::new();
    let had = |name: &[u8]| before.iter().find(|style| style.name == name);
    for style in wanted {
        let at = left.iter().position(|&at| shown[at].name == style.name);
        if let Some(at) = at {
            let index = left.remove(at);
            let unchanged = had(&style.name).is_some_and(|old| old.fields == shown[index].fields);
            if unchanged && style.fields != shown[index].fields {
                slots.push(StyleSlot {
                    from: None,
                    fields: Some(style.fields.clone()),
                });
            } else {
                slots.push(StyleSlot {
                    from: Some(index),
                    fields: None,
                });
            }
        } else if had(&style.name).is_none() {
            slots.push(StyleSlot {
                from: None,
                fields: Some(style.fields.clone()),
            });
        }
    }
    let is_gone =
        |at: &usize| had(&shown[*at].name).is_some_and(|old| old.fields == shown[*at].fields);
    let own = left.into_iter().filter(|at| !is_gone(at));
    slots.extend(own.map(|at| StyleSlot {
        from: Some(at),
        fields: None,
    }));
    slots
}

#[derive(Clone, PartialEq, Eq)]
enum StackEntry {
    Included(HssId),
    Own { line: LineId, id: Option<HssId> },
}

impl StackEntry {
    fn out_key(&self) -> OutGroup {
        match self {
            Self::Included(id) | Self::Own { id: Some(id), .. } => OutGroup::ById(id.clone()),
            Self::Own { line, id: None } => OutGroup::NewOwn(*line),
        }
    }
}

#[derive(Clone, PartialEq, Eq)]
enum OutGroup {
    ById(HssId),
    NewOwn(LineId),
}

impl OutGroup {
    fn hss_id(&self) -> Option<&HssId> {
        match self {
            Self::ById(id) => Some(id),
            Self::NewOwn(_) => None,
        }
    }
}

#[derive(Clone)]
enum TargetGroup {
    Known {
        id: HssId,
        existing_header: Option<LineId>,
    },
    NewOwn(LineId),
}

impl TargetGroup {
    fn out_key(&self) -> OutGroup {
        match self {
            Self::Known { id, .. } => OutGroup::ById(id.clone()),
            Self::NewOwn(line) => OutGroup::NewOwn(*line),
        }
    }
}

enum OwnRow {
    GroupHeader {
        line_id: LineId,
        id: Option<HssId>,
        enclosing: Vec<Option<StackEntry>>,
    },
    Line {
        line_id: LineId,
        enclosing: Vec<Option<StackEntry>>,
    },
}

fn same_shown_included(held: &Line, wanted: &Line) -> bool {
    same_locked_line(held, wanted)
        && held.group_depth() == wanted.group_depth()
        && (held.group == GroupMarker::Description) == (wanted.group == GroupMarker::Description)
}

fn take_matching(
    document: &SubtitleDocument,
    pool: &mut HashMap<HssId, Vec<LineId>>,
    id: &HssId,
    wanted: &Line,
) -> Option<LineId> {
    let lines = pool.get_mut(id)?;
    let pos = lines.iter().position(|held| {
        document
            .line(*held)
            .is_some_and(|held| same_shown_included(held, wanted))
    })?;
    Some(lines.remove(pos))
}

fn expand_enclosing(enclosing: &[Option<StackEntry>], groups: &Groups<'_>) -> Vec<TargetGroup> {
    let mut out: Vec<TargetGroup> = Vec::new();
    let has = |out: &[TargetGroup], key: &OutGroup| out.iter().any(|g| g.out_key() == *key);
    for entry in enclosing.iter().flatten() {
        match entry {
            StackEntry::Included(inc_id) => {
                for gid in groups.chain(Some(inc_id)) {
                    let key = OutGroup::ById(gid.clone());
                    if !has(&out, &key) {
                        out.push(TargetGroup::Known {
                            id: gid.clone(),
                            existing_header: None,
                        });
                    }
                }
            }
            StackEntry::Own {
                line,
                id: Some(own_id),
            } => {
                let key = OutGroup::ById(own_id.clone());
                if !has(&out, &key) {
                    out.push(TargetGroup::Known {
                        id: own_id.clone(),
                        existing_header: Some(*line),
                    });
                }
            }
            StackEntry::Own { line, id: None } => {
                let key = OutGroup::NewOwn(*line);
                if !has(&out, &key) {
                    out.push(TargetGroup::NewOwn(*line));
                }
            }
        }
    }
    out
}

fn updated_markers(
    line: &Line,
    enclosing: &[Option<StackEntry>],
    target: &[TargetGroup],
) -> Option<Vec<GroupMarker>> {
    let old = group_memberships(line);
    let new: Vec<GroupMarker> = target
        .iter()
        .map(|group| {
            let key = group.out_key();
            enclosing
                .iter()
                .position(|entry| entry.as_ref().is_some_and(|e| e.out_key() == key))
                .and_then(|pos| old.get(pos).copied())
                .unwrap_or(GroupMarker::Opened)
        })
        .collect();
    (new != old).then_some(new)
}

/// Puts the Lines of `included` before the Document's own, and gives where every Line then comes from.
fn arrange_lines(
    document: &mut SubtitleDocument,
    before: &HssBinding,
    hss: &HssDocument,
    included: Option<&IncludedContent>,
) -> Option<HashMap<LineId, Origin>> {
    let is_included = |origin: &Origin| matches!(origin.kind, OriginKind::Included { .. });

    let mut had_included_headers: HashMap<HssId, Vec<LineId>> = HashMap::new();
    let mut had_included_lines: HashMap<HssId, Vec<LineId>> = HashMap::new();
    let mut had_prefix_own_headers: HashMap<HssId, Vec<LineId>> = HashMap::new();
    let mut has_included_descendant: HashSet<LineId> = HashSet::new();
    let mut has_own_descendant: HashSet<LineId> = HashSet::new();
    let mut own_rows: Vec<OwnRow> = Vec::new();
    let mut open_stack: Vec<Option<StackEntry>> = Vec::new();
    let mut seen_own_content = false;

    for line in document.lines() {
        open_stack.resize(line.group_depth(), None);
        let origin = before.origin(line.id);
        match origin.map(|origin| &origin.kind) {
            Some(OriginKind::Included { shows, .. }) => {
                let id = origin?.id.clone();
                for ancestor in open_stack.iter().flatten() {
                    if let StackEntry::Own { line: header, .. } = ancestor {
                        has_included_descendant.insert(*header);
                    }
                }
                if *shows == LineKind::Group {
                    had_included_headers
                        .entry(id.clone())
                        .or_default()
                        .push(line.id);
                    open_stack.push(Some(StackEntry::Included(id)));
                } else {
                    had_included_lines.entry(id).or_default().push(line.id);
                }
            }
            _ => {
                for ancestor in open_stack.iter().flatten() {
                    if let StackEntry::Own { line: header, .. } = ancestor {
                        has_own_descendant.insert(*header);
                    }
                }
                if line.group == GroupMarker::Description {
                    let id = origin
                        .filter(|origin| matches!(origin.kind, OriginKind::Group { .. }))
                        .map(|origin| origin.id.clone());
                    if !seen_own_content && let Some(gid) = &id {
                        had_prefix_own_headers
                            .entry(gid.clone())
                            .or_default()
                            .push(line.id);
                    }
                    own_rows.push(OwnRow::GroupHeader {
                        line_id: line.id,
                        id: id.clone(),
                        enclosing: open_stack.clone(),
                    });
                    open_stack.push(Some(StackEntry::Own { line: line.id, id }));
                } else {
                    seen_own_content = true;
                    own_rows.push(OwnRow::Line {
                        line_id: line.id,
                        enclosing: open_stack.clone(),
                    });
                }
            }
        }
    }

    let (prefix, prefix_open) = project_included(hss, included);
    let new_groups = Groups::of(hss, included);
    let mut order: Vec<Arranged<SharedLine>> = Vec::new();
    let mut new_origins: Vec<Option<(Line, Origin)>> = Vec::new();
    let mut placed_own: HashSet<LineId> = HashSet::new();
    let mut marker_updates: Vec<(LineId, Vec<GroupMarker>, bool)> = Vec::new();

    for (wanted_line, wanted_origin) in prefix {
        match &wanted_origin.kind {
            OriginKind::Included { shows, .. } => {
                let pool = if *shows == LineKind::Group {
                    &mut had_included_headers
                } else {
                    &mut had_included_lines
                };
                match take_matching(document, pool, &wanted_origin.id, &wanted_line) {
                    Some(held) => order.push(Arranged::Keep(held)),
                    None => order.push(Arranged::New(SharedLine::new(wanted_line.clone()))),
                }
                new_origins.push(Some((wanted_line, wanted_origin)));
            }
            OriginKind::Group { .. } => {
                let reused = had_prefix_own_headers
                    .get_mut(&wanted_origin.id)
                    .and_then(|ids| (!ids.is_empty()).then(|| ids.remove(0)));
                match reused {
                    Some(held) => {
                        placed_own.insert(held);
                        if let Some(current) = document.line(held)
                            && current.group_depth() != wanted_line.group_depth()
                        {
                            marker_updates.push((
                                held,
                                vec![GroupMarker::Opened; wanted_line.group_depth()],
                                true,
                            ));
                        }
                        order.push(Arranged::Keep(held));
                        new_origins.push(None);
                    }
                    None => {
                        order.push(Arranged::New(SharedLine::new(wanted_line.clone())));
                        new_origins.push(Some((wanted_line, wanted_origin)));
                    }
                }
            }
            _ => {
                order.push(Arranged::New(SharedLine::new(wanted_line.clone())));
                new_origins.push(Some((wanted_line, wanted_origin)));
            }
        }
    }

    let mut out_stack: Vec<OutGroup> = prefix_open.into_iter().map(OutGroup::ById).collect();
    let mut dropped_own_headers: HashSet<LineId> = HashSet::new();

    let enter_target = |target_chain: &[TargetGroup],
                        style: &str,
                        out_stack: &mut Vec<OutGroup>,
                        had_included_headers: &mut HashMap<HssId, Vec<LineId>>,
                        order: &mut Vec<Arranged<SharedLine>>,
                        new_origins: &mut Vec<Option<(Line, Origin)>>| {
        let shared = out_stack
            .iter()
            .zip(target_chain)
            .take_while(|(open, target)| **open == target.out_key())
            .count();
        out_stack.truncate(shared);
        for (depth, target) in (shared..).zip(&target_chain[shared..]) {
            if let TargetGroup::Known {
                id,
                existing_header,
            } = target
                && let Some((source, group_block)) = new_groups.get(id)
            {
                let mut wanted_line = group_line(group_block, style, depth);
                if let Some(header_id) = existing_header
                    && let Some(held) = document.line(*header_id)
                {
                    wanted_line.text.clone_from(&held.text);
                }
                let parent = depth
                    .checked_sub(1)
                    .and_then(|d| out_stack[d].hss_id())
                    .cloned();
                let origin = Origin {
                    id: id.clone(),
                    kind: group_origin_kind(source),
                    group: parent,
                    shown: Arc::new(wanted_line.clone()),
                };
                match source {
                    GroupSource::Included(_) => {
                        match take_matching(document, had_included_headers, id, &wanted_line) {
                            Some(held) => order.push(Arranged::Keep(held)),
                            None => order.push(Arranged::New(SharedLine::new(wanted_line.clone()))),
                        }
                    }
                    GroupSource::Own(_) => {
                        order.push(Arranged::New(SharedLine::new(wanted_line.clone())));
                    }
                }
                new_origins.push(Some((wanted_line, origin)));
            }
            out_stack.push(target.out_key());
        }
    };

    for row in own_rows {
        match row {
            OwnRow::GroupHeader {
                line_id,
                id,
                enclosing,
            } => {
                if placed_own.contains(&line_id) {
                    continue;
                }
                let is_pure_included_prefix = has_included_descendant.contains(&line_id)
                    && !has_own_descendant.contains(&line_id)
                    && before.origin(line_id).is_some_and(|origin| {
                        matches!(origin.kind, OriginKind::Group { .. })
                            && document
                                .line(line_id)
                                .is_some_and(|l| l.text == origin.shown.text)
                    });
                if is_pure_included_prefix {
                    dropped_own_headers.insert(line_id);
                    continue;
                }
                let current = document.line(line_id)?;
                let style = text(&current.style);
                let target_chain = expand_enclosing(&enclosing, &new_groups);
                enter_target(
                    &target_chain,
                    &style,
                    &mut out_stack,
                    &mut had_included_headers,
                    &mut order,
                    &mut new_origins,
                );
                if let Some(markers) = updated_markers(current, &enclosing, &target_chain) {
                    marker_updates.push((line_id, markers, true));
                }
                order.push(Arranged::Keep(line_id));
                new_origins.push(None);
                out_stack.push(match id {
                    Some(gid) => OutGroup::ById(gid),
                    None => OutGroup::NewOwn(line_id),
                });
            }
            OwnRow::Line { line_id, enclosing } => {
                let current = document.line(line_id)?;
                let style = text(&current.style);
                let target_chain = expand_enclosing(&enclosing, &new_groups);
                enter_target(
                    &target_chain,
                    &style,
                    &mut out_stack,
                    &mut had_included_headers,
                    &mut order,
                    &mut new_origins,
                );
                if let Some(markers) = updated_markers(current, &enclosing, &target_chain) {
                    marker_updates.push((line_id, markers, false));
                }
                order.push(Arranged::Keep(line_id));
                new_origins.push(None);
            }
        }
    }

    let gone: HashSet<LineId> = had_included_headers
        .into_values()
        .flatten()
        .chain(had_included_lines.into_values().flatten())
        .chain(dropped_own_headers.iter().copied())
        .collect();

    for (line_id, markers, names_one) in marker_updates {
        let mut line = Line::clone(document.line(line_id)?);
        let was_closed = line.is_in_closed_group();
        let prev_visibility = line.visibility;
        line.set_group_markers(markers, names_one);
        if !was_closed && !line.is_in_closed_group() {
            line.visibility = prev_visibility;
        }
        line.edited = true;
        if !document.replace_line(SharedLine::new(line)) {
            return None;
        }
    }

    document.remove_lines_if(|line| gone.contains(&line.id));
    if !document.arrange_lines(order) {
        return None;
    }

    let mut origins = before.opened_origins().clone();
    origins.retain(|id, origin| !is_included(origin) && !dropped_own_headers.contains(id));
    for (line, entry) in document.lines().zip(new_origins) {
        if let Some((as_read, origin)) = entry {
            let as_read = Line {
                id: line.id,
                ..as_read
            };
            origins.insert(
                line.id,
                Origin {
                    shown: Arc::new(as_read),
                    ..origin
                },
            );
        }
    }
    Some(origins)
}
