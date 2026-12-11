use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::ass_diff::{
    AssLineSnapshot, LineDiffKind, ParsedAss, ParsedStyleSection, diff_lines_q875,
    parse_ass_for_diff,
};
use crate::error::{VcsFailure, VcsProblem};

/// User choice for resolving one line conflict in the Merge tab.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ConflictResolution {
    TakeOurs,
    TakeTheirs,
    TakeBoth,
    Custom(String),
}

/// User choice for resolving one header key or style conflict.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum HeaderResolution {
    TakeOurs,
    TakeTheirs,
    Custom(String),
}

/// One conflicting line between base, ours, and theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineConflict {
    pub id: usize,
    pub base: Option<AssLineSnapshot>,
    pub ours: Option<AssLineSnapshot>,
    pub theirs: Option<AssLineSnapshot>,
}

/// One conflicting header property or style between base, ours, and theirs.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HeaderConflict {
    pub id: usize,
    pub section: String,
    pub key: String,
    pub base: Option<String>,
    pub ours: Option<String>,
    pub theirs: Option<String>,
}

#[derive(Debug, Clone)]
enum MergedEventSlot {
    Clean(String),
    Conflict(usize),
}

#[derive(Debug, Clone)]
enum MergedHeaderSlot {
    Clean(String),
    Conflict(usize),
}

#[derive(Debug, Clone)]
struct MergedSection {
    header: String,
    format_raw: Option<String>,
    entries: Vec<MergedHeaderSlot>,
}

/// Result of a 3-way per-Line ASS merge.
#[derive(Debug, Clone)]
pub struct AssMergeResult {
    pub auto_merged_lines: usize,
    pub auto_merged_headers: usize,
    pub line_conflicts: Vec<LineConflict>,
    pub header_conflicts: Vec<HeaderConflict>,
    eol: &'static str,
    header_sections: Vec<MergedSection>,
    events_header: String,
    events_format: Option<String>,
    events_prefix: Vec<String>,
    events: Vec<MergedEventSlot>,
    trailing_sections: Vec<String>,
}

impl AssMergeResult {
    pub fn is_clean(&self) -> bool {
        self.line_conflicts.is_empty() && self.header_conflicts.is_empty()
    }

    pub fn conflict_count(&self) -> usize {
        self.line_conflicts.len() + self.header_conflicts.len()
    }

    /// Renders the merged ASS file after every conflict has been given a resolution.
    pub fn render_resolved(
        &self,
        line_resolutions: &[ConflictResolution],
        header_resolutions: &[HeaderResolution],
    ) -> Result<Vec<u8>, VcsFailure> {
        if line_resolutions.len() != self.line_conflicts.len()
            || header_resolutions.len() != self.header_conflicts.len()
        {
            return Err(VcsFailure::new(
                VcsProblem::Conflict,
                "Every merge conflict must be resolved before finishing.",
            ));
        }

        let eol = self.eol;
        let mut out = String::new();

        for sec in &self.header_sections {
            if !sec.header.is_empty() {
                out.push_str(&sec.header);
                out.push_str(eol);
            }
            if let Some(fmt) = &sec.format_raw {
                out.push_str(fmt);
                out.push_str(eol);
            }
            for slot in &sec.entries {
                match slot {
                    MergedHeaderSlot::Clean(raw) => {
                        out.push_str(raw);
                        out.push_str(eol);
                    }
                    MergedHeaderSlot::Conflict(cid) => {
                        let conflict = &self.header_conflicts[*cid];
                        let chosen = match &header_resolutions[*cid] {
                            HeaderResolution::TakeOurs => conflict.ours.as_deref(),
                            HeaderResolution::TakeTheirs => conflict.theirs.as_deref(),
                            HeaderResolution::Custom(s) => Some(s.as_str()),
                        };
                        if let Some(raw) = chosen {
                            out.push_str(raw);
                            out.push_str(eol);
                        }
                    }
                }
            }
            out.push_str(eol);
        }

        out.push_str(&self.events_header);
        out.push_str(eol);
        if let Some(fmt) = &self.events_format {
            out.push_str(fmt);
            out.push_str(eol);
        }
        for extra in &self.events_prefix {
            out.push_str(extra);
            out.push_str(eol);
        }
        for slot in &self.events {
            match slot {
                MergedEventSlot::Clean(raw) => {
                    out.push_str(raw);
                    out.push_str(eol);
                }
                MergedEventSlot::Conflict(cid) => {
                    let conflict = &self.line_conflicts[*cid];
                    match &line_resolutions[*cid] {
                        ConflictResolution::TakeOurs => {
                            if let Some(o) = &conflict.ours {
                                out.push_str(&o.raw);
                                out.push_str(eol);
                            }
                        }
                        ConflictResolution::TakeTheirs => {
                            if let Some(t) = &conflict.theirs {
                                out.push_str(&t.raw);
                                out.push_str(eol);
                            }
                        }
                        ConflictResolution::TakeBoth => {
                            if let Some(o) = &conflict.ours {
                                out.push_str(&o.raw);
                                out.push_str(eol);
                            }
                            if let Some(t) = &conflict.theirs {
                                out.push_str(&t.raw);
                                out.push_str(eol);
                            }
                        }
                        ConflictResolution::Custom(s) => {
                            out.push_str(s);
                            out.push_str(eol);
                        }
                    }
                }
            }
        }
        for trailing in &self.trailing_sections {
            out.push_str(eol);
            out.push_str(trailing);
        }
        Ok(out.into_bytes())
    }

    /// Renders the merged ASS file with Git conflict markers around conflicting items only.
    pub fn render_with_conflict_markers(
        &self,
        ours_label: &str,
        theirs_label: &str,
        marker_size: usize,
    ) -> Vec<u8> {
        let len = marker_size.max(7);
        let open = "<".repeat(len);
        let mid = "=".repeat(len);
        let close = ">".repeat(len);
        let eol = self.eol;
        let mut out = String::new();

        for sec in &self.header_sections {
            if !sec.header.is_empty() {
                out.push_str(&sec.header);
                out.push_str(eol);
            }
            if let Some(fmt) = &sec.format_raw {
                out.push_str(fmt);
                out.push_str(eol);
            }
            for slot in &sec.entries {
                match slot {
                    MergedHeaderSlot::Clean(raw) => {
                        out.push_str(raw);
                        out.push_str(eol);
                    }
                    MergedHeaderSlot::Conflict(cid) => {
                        let c = &self.header_conflicts[*cid];
                        out.push_str(&format!("{open} {ours_label}{eol}"));
                        if let Some(o) = &c.ours {
                            out.push_str(o);
                            out.push_str(eol);
                        }
                        out.push_str(&format!("{mid}{eol}"));
                        if let Some(t) = &c.theirs {
                            out.push_str(t);
                            out.push_str(eol);
                        }
                        out.push_str(&format!("{close} {theirs_label}{eol}"));
                    }
                }
            }
            out.push_str(eol);
        }

        out.push_str(&self.events_header);
        out.push_str(eol);
        if let Some(fmt) = &self.events_format {
            out.push_str(fmt);
            out.push_str(eol);
        }
        for extra in &self.events_prefix {
            out.push_str(extra);
            out.push_str(eol);
        }
        for slot in &self.events {
            match slot {
                MergedEventSlot::Clean(raw) => {
                    out.push_str(raw);
                    out.push_str(eol);
                }
                MergedEventSlot::Conflict(cid) => {
                    let c = &self.line_conflicts[*cid];
                    out.push_str(&format!("{open} {ours_label}{eol}"));
                    if let Some(o) = &c.ours {
                        out.push_str(&o.raw);
                        out.push_str(eol);
                    }
                    out.push_str(&format!("{mid}{eol}"));
                    if let Some(t) = &c.theirs {
                        out.push_str(&t.raw);
                        out.push_str(eol);
                    }
                    out.push_str(&format!("{close} {theirs_label}{eol}"));
                }
            }
        }
        for trailing in &self.trailing_sections {
            out.push_str(eol);
            out.push_str(trailing);
        }
        out.into_bytes()
    }
}

#[derive(Debug, Clone)]
enum BaseLineOp {
    Keep,
    Replace(AssLineSnapshot),
    Delete,
}

struct SideChanges {
    ops: Vec<BaseLineOp>,
    insertions: Vec<Vec<AssLineSnapshot>>,
}

fn project_side_changes(base: &[AssLineSnapshot], side: &[AssLineSnapshot]) -> SideChanges {
    let rows = diff_lines_q875(base, side);
    let mut ops = vec![BaseLineOp::Keep; base.len()];
    let mut insertions = vec![Vec::new(); base.len() + 1];
    let mut current_base = 0usize;

    for row in rows {
        match row.kind {
            LineDiffKind::Unchanged => {
                if let Some(idx) = row.old_index {
                    ops[idx] = BaseLineOp::Keep;
                    current_base = idx + 1;
                }
            }
            LineDiffKind::Changed => {
                if let (Some(idx), Some(new_line)) = (row.old_index, row.new_line) {
                    ops[idx] = BaseLineOp::Replace(new_line);
                    current_base = idx + 1;
                }
            }
            LineDiffKind::Removed => {
                if let Some(idx) = row.old_index {
                    ops[idx] = BaseLineOp::Delete;
                    current_base = idx + 1;
                }
            }
            LineDiffKind::Added => {
                if let Some(new_line) = row.new_line {
                    insertions[current_base].push(new_line);
                }
            }
        }
    }

    SideChanges { ops, insertions }
}

/// Performs a 3-way per-Line ASS merge across `base`, `ours`, and `theirs` per Q840/Q875.
pub fn merge_ass_three_way(base: &[u8], ours: &[u8], theirs: &[u8]) -> AssMergeResult {
    let b = parse_ass_for_diff(base);
    let o = parse_ass_for_diff(ours);
    let t = parse_ass_for_diff(theirs);

    let mut header_conflicts = Vec::new();
    let mut auto_merged_headers = 0usize;
    let mut header_sections = Vec::new();

    merge_property_sections(
        &b,
        &o,
        &t,
        &mut header_sections,
        &mut header_conflicts,
        &mut auto_merged_headers,
    );
    merge_style_sections(
        &b,
        &o,
        &t,
        &mut header_sections,
        &mut header_conflicts,
        &mut auto_merged_headers,
    );

    let ours_changes = project_side_changes(&b.lines, &o.lines);
    let theirs_changes = project_side_changes(&b.lines, &t.lines);

    let mut events = Vec::new();
    let mut line_conflicts = Vec::new();
    let mut auto_merged_lines = 0usize;

    for gap in 0..=b.lines.len() {
        merge_insertions(
            &ours_changes.insertions[gap],
            &theirs_changes.insertions[gap],
            &mut events,
            &mut auto_merged_lines,
        );

        if gap == b.lines.len() {
            break;
        }
        let base_line = &b.lines[gap];
        match (&ours_changes.ops[gap], &theirs_changes.ops[gap]) {
            (BaseLineOp::Keep, BaseLineOp::Keep) => {
                events.push(MergedEventSlot::Clean(base_line.raw.clone()));
            }
            (BaseLineOp::Keep, BaseLineOp::Replace(tl)) => {
                events.push(MergedEventSlot::Clean(tl.raw.clone()));
                auto_merged_lines += 1;
            }
            (BaseLineOp::Replace(ol), BaseLineOp::Keep) => {
                events.push(MergedEventSlot::Clean(ol.raw.clone()));
                auto_merged_lines += 1;
            }
            (BaseLineOp::Keep, BaseLineOp::Delete)
            | (BaseLineOp::Delete, BaseLineOp::Keep)
            | (BaseLineOp::Delete, BaseLineOp::Delete) => {
                auto_merged_lines += 1;
            }
            (BaseLineOp::Replace(ol), BaseLineOp::Replace(tl)) if ol.semantic_eq(tl) => {
                events.push(MergedEventSlot::Clean(ol.raw.clone()));
                auto_merged_lines += 1;
            }
            (BaseLineOp::Replace(ol), BaseLineOp::Replace(tl)) => {
                let id = line_conflicts.len();
                line_conflicts.push(LineConflict {
                    id,
                    base: Some(base_line.clone()),
                    ours: Some(ol.clone()),
                    theirs: Some(tl.clone()),
                });
                events.push(MergedEventSlot::Conflict(id));
            }
            (BaseLineOp::Replace(ol), BaseLineOp::Delete) => {
                let id = line_conflicts.len();
                line_conflicts.push(LineConflict {
                    id,
                    base: Some(base_line.clone()),
                    ours: Some(ol.clone()),
                    theirs: None,
                });
                events.push(MergedEventSlot::Conflict(id));
            }
            (BaseLineOp::Delete, BaseLineOp::Replace(tl)) => {
                let id = line_conflicts.len();
                line_conflicts.push(LineConflict {
                    id,
                    base: Some(base_line.clone()),
                    ours: None,
                    theirs: Some(tl.clone()),
                });
                events.push(MergedEventSlot::Conflict(id));
            }
        }
    }

    AssMergeResult {
        auto_merged_lines,
        auto_merged_headers,
        line_conflicts,
        header_conflicts,
        eol: o.eol,
        header_sections,
        events_header: o.events_header,
        events_format: o.events_format.or(b.events_format),
        events_prefix: o.events_prefix,
        events,
        trailing_sections: o.trailing_sections,
    }
}

fn merge_insertions(
    ours: &[AssLineSnapshot],
    theirs: &[AssLineSnapshot],
    events: &mut Vec<MergedEventSlot>,
    auto_merged_lines: &mut usize,
) {
    if ours.is_empty() && theirs.is_empty() {
        return;
    }
    if theirs.is_empty() {
        for l in ours {
            events.push(MergedEventSlot::Clean(l.raw.clone()));
            *auto_merged_lines += 1;
        }
        return;
    }
    if ours.is_empty() {
        for l in theirs {
            events.push(MergedEventSlot::Clean(l.raw.clone()));
            *auto_merged_lines += 1;
        }
        return;
    }
    if ours.len() == theirs.len()
        && ours
            .iter()
            .zip(theirs.iter())
            .all(|(a, b)| a.semantic_eq(b))
    {
        for l in ours {
            events.push(MergedEventSlot::Clean(l.raw.clone()));
            *auto_merged_lines += 1;
        }
        return;
    }

    let mut combined: Vec<(i64, u8, usize, &AssLineSnapshot)> = Vec::new();
    for (idx, l) in ours.iter().enumerate() {
        combined.push((l.start_us, 0, idx, l));
    }
    for (idx, l) in theirs.iter().enumerate() {
        if !ours.iter().any(|o| o.semantic_eq(l)) {
            combined.push((l.start_us, 1, idx, l));
        }
    }
    combined.sort_by_key(|&(start_us, side, idx, _)| (start_us, side, idx));
    for (_, _, _, line) in combined {
        events.push(MergedEventSlot::Clean(line.raw.clone()));
        *auto_merged_lines += 1;
    }
}

fn merge_property_sections(
    b: &ParsedAss,
    o: &ParsedAss,
    t: &ParsedAss,
    out: &mut Vec<MergedSection>,
    conflicts: &mut Vec<HeaderConflict>,
    auto_merged: &mut usize,
) {
    let mut names: Vec<&String> = b
        .property_sections
        .keys()
        .chain(o.property_sections.keys())
        .chain(t.property_sections.keys())
        .collect();
    names.sort();
    names.dedup();

    for sec in names {
        let bm = prop_map(b.property_sections.get(sec));
        let om = prop_map(o.property_sections.get(sec));
        let tm = prop_map(t.property_sections.get(sec));

        let mut key_order: Vec<String> = Vec::new();
        for list in [
            b.property_sections.get(sec),
            o.property_sections.get(sec),
            t.property_sections.get(sec),
        ]
        .into_iter()
        .flatten()
        {
            for (k, _, _) in list {
                if !key_order.contains(k) {
                    key_order.push(k.clone());
                }
            }
        }

        let mut merger = KeyedSectionMerger {
            section: sec,
            entries: Vec::new(),
            conflicts,
            auto_merged,
        };
        for key in key_order {
            merger.push(
                &key,
                bm.get(key.as_str()).copied(),
                om.get(key.as_str()).copied(),
                tm.get(key.as_str()).copied(),
            );
        }
        out.push(MergedSection {
            header: sec.clone(),
            format_raw: None,
            entries: merger.entries,
        });
    }
}

fn prop_map(list: Option<&Vec<(String, String, String)>>) -> BTreeMap<&str, (&str, &str)> {
    list.into_iter()
        .flatten()
        .map(|(k, v, raw)| (k.as_str(), (v.as_str(), raw.as_str())))
        .collect()
}

fn merge_style_sections(
    b: &ParsedAss,
    o: &ParsedAss,
    t: &ParsedAss,
    out: &mut Vec<MergedSection>,
    conflicts: &mut Vec<HeaderConflict>,
    auto_merged: &mut usize,
) {
    let mut names: Vec<&String> = b
        .style_sections
        .keys()
        .chain(o.style_sections.keys())
        .chain(t.style_sections.keys())
        .collect();
    names.sort();
    names.dedup();

    for sec in names {
        let bs = b.style_sections.get(sec);
        let os = o.style_sections.get(sec);
        let ts = t.style_sections.get(sec);

        let bm = style_map(bs);
        let om = style_map(os);
        let tm = style_map(ts);

        let mut order: Vec<String> = Vec::new();
        for s in [bs, os, ts].into_iter().flatten() {
            for (name, _, _) in &s.styles {
                if !order.contains(name) {
                    order.push(name.clone());
                }
            }
        }

        let mut merger = KeyedSectionMerger {
            section: sec,
            entries: Vec::new(),
            conflicts,
            auto_merged,
        };
        for name in order {
            merger.push(
                &name,
                bm.get(name.as_str()).copied(),
                om.get(name.as_str()).copied(),
                tm.get(name.as_str()).copied(),
            );
        }

        let format_raw = os
            .and_then(|s| s.format_raw.clone())
            .or_else(|| bs.and_then(|s| s.format_raw.clone()))
            .or_else(|| ts.and_then(|s| s.format_raw.clone()));
        out.push(MergedSection {
            header: sec.clone(),
            format_raw,
            entries: merger.entries,
        });
    }
}

fn style_map(sec: Option<&ParsedStyleSection>) -> BTreeMap<&str, (&str, &str)> {
    sec.into_iter()
        .flat_map(|s| s.styles.iter())
        .map(|(name, _, raw)| (name.as_str(), (raw.as_str(), raw.as_str())))
        .collect()
}

struct KeyedSectionMerger<'a> {
    section: &'a str,
    entries: Vec<MergedHeaderSlot>,
    conflicts: &'a mut Vec<HeaderConflict>,
    auto_merged: &'a mut usize,
}

impl KeyedSectionMerger<'_> {
    fn push(
        &mut self,
        key: &str,
        bv: Option<(&str, &str)>,
        ov: Option<(&str, &str)>,
        tv: Option<(&str, &str)>,
    ) {
        let b_val = bv.map(|(v, _)| v);
        let o_val = ov.map(|(v, _)| v);
        let t_val = tv.map(|(v, _)| v);

        if o_val == t_val {
            if let Some((_, raw)) = ov {
                self.entries.push(MergedHeaderSlot::Clean(raw.to_owned()));
            }
            if o_val != b_val {
                *self.auto_merged += 1;
            }
            return;
        }
        if o_val == b_val {
            if let Some((_, raw)) = tv {
                self.entries.push(MergedHeaderSlot::Clean(raw.to_owned()));
            }
            *self.auto_merged += 1;
            return;
        }
        if t_val == b_val {
            if let Some((_, raw)) = ov {
                self.entries.push(MergedHeaderSlot::Clean(raw.to_owned()));
            }
            *self.auto_merged += 1;
            return;
        }

        let id = self.conflicts.len();
        self.conflicts.push(HeaderConflict {
            id,
            section: self.section.to_owned(),
            key: key.to_owned(),
            base: bv.map(|(_, r)| r.to_owned()),
            ours: ov.map(|(_, r)| r.to_owned()),
            theirs: tv.map(|(_, r)| r.to_owned()),
        });
        self.entries.push(MergedHeaderSlot::Conflict(id));
    }
}
