// The fold pairing ports arch1t3cht's Aegisub FoldController, under its licence:
//
// Copyright (c) 2022, arch1t3cht <arch1t3cht@gmail.com>
//
// Permission to use, copy, modify, and distribute this software for any
// purpose with or without fee is hereby granted, provided that the above
// copyright notice and this permission notice appear in all copies.
//
// THE SOFTWARE IS PROVIDED "AS IS" AND THE AUTHOR DISCLAIMS ALL WARRANTIES
// WITH REGARD TO THIS SOFTWARE INCLUDING ALL IMPLIED WARRANTIES OF
// MERCHANTABILITY AND FITNESS. IN NO EVENT SHALL THE AUTHOR BE LIABLE FOR
// ANY SPECIAL, DIRECT, INDIRECT, OR CONSEQUENTIAL DAMAGES OR ANY DAMAGES
// WHATSOEVER RESULTING FROM LOSS OF USE, DATA OR PROFITS, WHETHER IN AN
// ACTION OF CONTRACT, NEGLIGENCE OR OTHER TORTIOUS ACTION, ARISING OUT OF
// OR IN CONNECTION WITH THE USE OR PERFORMANCE OF THIS SOFTWARE.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use hikari_document::{Command, CommandRefusal, DocumentSession, SubtitleDocument};
use hikari_subtitle::{GroupMarker, Line, LineId, LineVisibility};

use crate::doc_ext::{edit_line, insert_shared_before};

pub const FOLD_KEY: &[u8] = b"_aegi_folddata";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AegisubFold {
    pub opener: LineId,
    pub ender: LineId,
    pub collapsed: bool,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AegisubFolds {
    pub folds: Vec<AegisubFold>,
    pub dropped: Vec<LineId>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FoldConversion {
    pub converted: usize,
    pub skipped: usize,
}

#[derive(Debug, Clone, Copy)]
struct Delimiter {
    line: LineId,
    row: usize,
    ender: bool,
    collapsed: bool,
    id: i32,
}

fn parse_fold_int(bytes: &[u8]) -> Option<i32> {
    let text = std::str::from_utf8(bytes).ok()?;
    let stripped = text.strip_prefix('+').unwrap_or(text);
    if stripped.is_empty() {
        return None;
    }
    stripped.parse::<i32>().ok()
}

fn parse_delimiter(line: &Line, row: usize) -> Option<Delimiter> {
    let entry = line.extra().iter().find(|e| e.key.as_slice() == FOLD_KEY)?;
    let fields: Vec<&[u8]> = entry.value.split(|&b| b == b';').collect();
    if fields.len() != 3 {
        return None;
    }
    let side = parse_fold_int(fields[0])?;
    let collapsed = parse_fold_int(fields[1])?;
    let id = parse_fold_int(fields[2])?;
    Some(Delimiter {
        line: line.id,
        row,
        ender: side != 0,
        collapsed: collapsed != 0,
        id,
    })
}

pub fn aegisub_folds(document: &SubtitleDocument) -> AegisubFolds {
    let mut delimiters: Vec<Delimiter> = document
        .lines()
        .enumerate()
        .filter_map(|(row, line)| parse_delimiter(line, row))
        .collect();
    let mut max_id = delimiters.iter().map(|d| d.id).fold(0, i32::max);

    let mut out = AegisubFolds::default();
    let mut folds: Vec<(AegisubFold, usize)> = Vec::new();
    let mut stack: Vec<Delimiter> = Vec::new();
    let mut heads: BTreeSet<i32> = BTreeSet::new();
    let mut completed: BTreeSet<i32> = BTreeSet::new();
    let mut remap: BTreeMap<i32, i32> = BTreeMap::new();

    for d in &mut delimiters {
        while let Some(&mapped) = remap.get(&d.id) {
            d.id = mapped;
        }
        if completed.contains(&d.id) {
            max_id += 1;
            remap.insert(d.id, max_id);
            d.id = max_id;
        }
        if !d.ender {
            if heads.contains(&d.id) {
                out.dropped.push(d.line);
            } else {
                heads.insert(d.id);
                stack.push(*d);
            }
            continue;
        }
        completed.insert(d.id);
        if !heads.contains(&d.id) {
            out.dropped.push(d.line);
            continue;
        }
        let Some(at) = stack.iter().rposition(|opener| opener.id == d.id) else {
            out.dropped.push(d.line);
            continue;
        };
        for inner in &stack[at + 1..] {
            completed.insert(inner.id);
            out.dropped.push(inner.line);
        }
        folds.push((
            AegisubFold {
                opener: stack[at].line,
                ender: d.line,
                collapsed: stack[at].collapsed,
            },
            stack[at].row,
        ));
        stack.truncate(at);
    }
    for d in &stack {
        out.dropped.push(d.line);
    }
    folds.sort_by_key(|&(_, opener_row)| opener_row);
    out.folds = folds.into_iter().map(|(fold, _)| fold).collect();
    out
}

struct PlannedFold {
    from: usize,
    to: usize,
    state: GroupMarker,
}

struct FoldPlan {
    folds: Vec<PlannedFold>,
    skipped: usize,
}

fn plan_folds(document: &SubtitleDocument) -> FoldPlan {
    let found = aegisub_folds(document);
    let mut plan = FoldPlan {
        folds: Vec::new(),
        skipped: found.dropped.len(),
    };
    if found.folds.is_empty() {
        return plan;
    }
    let lines: Vec<&Line> = document.lines().map(|l| &**l).collect();
    let rows: HashMap<LineId, usize> = lines.iter().enumerate().map(|(r, l)| (l.id, r)).collect();
    for fold in found.folds {
        let from = rows[&fold.opener];
        let to = rows[&fold.ender];
        let grouped = lines[from..=to]
            .iter()
            .any(|l| l.group != GroupMarker::None);
        if grouped {
            plan.skipped += 1;
        } else {
            plan.folds.push(PlannedFold {
                from,
                to,
                state: if fold.collapsed {
                    GroupMarker::Closed
                } else {
                    GroupMarker::Opened
                },
            });
        }
    }
    plan
}

pub fn without_override_blocks(text: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len());
    let mut i = 0usize;
    while i < text.len() {
        if text[i] == b'{'
            && let Some(rel) = memchr::memchr(b'}', &text[i + 1..])
        {
            i += 2 + rel;
            continue;
        }
        out.push(text[i]);
        i += 1;
    }
    out
}

pub fn fold_conversion(document: &SubtitleDocument) -> FoldConversion {
    let plan = plan_folds(document);
    FoldConversion {
        converted: plan.folds.len(),
        skipped: plan.skipped,
    }
}

pub fn convert_folds_to_groups(
    session: &mut DocumentSession,
) -> Result<FoldConversion, CommandRefusal> {
    let plan = plan_folds(session.document());
    if plan.folds.is_empty() {
        return Err(CommandRefusal::Invalid);
    }
    let lines: Vec<Line> = session.document().lines().map(|l| (**l).clone()).collect();
    let mut memberships: Vec<Vec<GroupMarker>> = vec![Vec::new(); lines.len()];
    let mut outer_of: Vec<Vec<GroupMarker>> = vec![Vec::new(); plan.folds.len()];
    for (f, fold) in plan.folds.iter().enumerate() {
        outer_of[f] = memberships[fold.from].clone();
        for m in &mut memberships[fold.from..=fold.to] {
            m.push(fold.state);
        }
    }
    let touches: BTreeSet<LineId> = lines.iter().map(|l| l.id).collect();
    let mut first_description: Option<LineId> = None;
    session.run(Command::new(
        b"Converting folds to line groups",
        session.revision(),
        touches,
        true,
        |doc| {
            for (r, line) in lines.iter().enumerate() {
                if memberships[r].is_empty() {
                    continue;
                }
                let markers = memberships[r].clone();
                if !edit_line(doc, line.id, |l| l.set_group_markers(markers, false)) {
                    return false;
                }
            }
            for (f, fold) in plan.folds.iter().enumerate() {
                for r in [fold.from, fold.to] {
                    if !edit_line(doc, lines[r].id, |l| {
                        let kept = l
                            .extra()
                            .iter()
                            .filter(|e| e.key.as_slice() != FOLD_KEY)
                            .cloned()
                            .collect();
                        l.set_extra(kept);
                    }) {
                        return false;
                    }
                }
                let opener = &lines[fold.from];
                let mut description = Line {
                    comment: true,
                    style: opener.style.clone(),
                    text: without_override_blocks(&opener.text),
                    ..Line::default()
                };
                description.set_group_markers(outer_of[f].clone(), true);
                let Some(id) = insert_shared_before(doc, opener.id, description) else {
                    return false;
                };
                if first_description.is_none() {
                    first_description = Some(id);
                }
            }
            true
        },
    ))?;

    let mut selection = session.selection().clone();
    if let Some(active) = selection.active
        && session
            .document()
            .line(active)
            .is_some_and(|l| l.visibility == LineVisibility::Hidden)
    {
        selection.active = first_description;
        session.set_selection(selection);
    }
    Ok(FoldConversion {
        converted: plan.folds.len(),
        skipped: plan.skipped,
    })
}
