use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::ass_diff::{
    AssLineSnapshot, LineDiffKind, LineField, diff_lines_q875, parse_ass_for_diff,
};
use crate::engine::GitEngine;
use crate::error::{VcsFailure, VcsProblem};

/// One commit in which a tracked subtitle Line was created or modified.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineHistoryEntry {
    pub commit: String,
    pub author: String,
    pub time: i64,
    pub summary: String,
    pub path: String,
    pub before: Option<AssLineSnapshot>,
    pub after: AssLineSnapshot,
    pub changed_fields: Vec<LineField>,
    pub converted_from: Option<String>,
}

/// Complete history trace for one subtitle Line, newest first.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineHistory {
    pub uncommitted: bool,
    pub entries: Vec<LineHistoryEntry>,
    pub stopped_unmatched: bool,
}

/// One commit metadata record paired with the file path at that commit (following renames).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileCommitRecord {
    pub commit: String,
    pub author: String,
    pub time: i64,
    pub summary: String,
    pub path: String,
    pub previous_path: Option<String>,
}

/// Traces a single subtitle Line backward across Git history using Q875 matching.
///
/// `target_line_index` is the 0-based event line index in `working_bytes`.
pub fn trace_line_history(
    engine: &GitEngine,
    repo: &Path,
    rel_path: &str,
    working_bytes: &[u8],
    target_line_index: usize,
    max_commits: usize,
) -> Result<LineHistory, VcsFailure> {
    let working = parse_ass_for_diff(working_bytes);
    let Some(target_snapshot) = working.lines.get(target_line_index).cloned() else {
        return Err(VcsFailure::new(
            VcsProblem::NoFile,
            format!("Line index {target_line_index} out of range."),
        ));
    };

    let commits = engine.file_history_commits(repo, rel_path, max_commits)?;
    if commits.is_empty() {
        return Ok(LineHistory {
            uncommitted: true,
            entries: Vec::new(),
            stopped_unmatched: false,
        });
    }

    let head_blob = engine.read_blob_at_commit(repo, &commits[0].commit, &commits[0].path)?;
    let head_parsed = parse_ass_for_diff(&head_blob);
    let head_to_work = diff_lines_q875(&head_parsed.lines, &working.lines);

    let (uncommitted, mut current_idx_in_commit) = match head_to_work
        .iter()
        .find(|row| row.new_index == Some(target_line_index))
    {
        Some(row) if row.kind == LineDiffKind::Unchanged => (false, row.old_index),
        Some(row) if row.kind == LineDiffKind::Changed => (true, row.old_index),
        _ => {
            return Ok(LineHistory {
                uncommitted: true,
                entries: Vec::new(),
                stopped_unmatched: true,
            });
        }
    };

    let mut entries = Vec::new();
    let mut stopped_unmatched = false;
    let mut cur_lines = head_parsed.lines;

    for i in 0..commits.len() {
        let Some(cur_idx) = current_idx_in_commit else {
            stopped_unmatched = true;
            break;
        };
        let cur_commit = &commits[i];
        let cur_line = cur_lines
            .get(cur_idx)
            .cloned()
            .unwrap_or_else(|| target_snapshot.clone());

        let converted_from = cur_commit.previous_path.as_ref().and_then(|prev| {
            if prev.ends_with(".ass") && cur_commit.path.ends_with(".hss") {
                Some(prev.clone())
            } else {
                None
            }
        });

        if i + 1 >= commits.len() {
            entries.push(LineHistoryEntry {
                commit: cur_commit.commit.clone(),
                author: cur_commit.author.clone(),
                time: cur_commit.time,
                summary: cur_commit.summary.clone(),
                path: cur_commit.path.clone(),
                before: None,
                after: cur_line,
                changed_fields: Vec::new(),
                converted_from,
            });
            break;
        }

        let parent = &commits[i + 1];
        let parent_blob = engine.read_blob_at_commit(repo, &parent.commit, &parent.path)?;
        let parent_parsed = parse_ass_for_diff(&parent_blob);
        let step_diff = diff_lines_q875(&parent_parsed.lines, &cur_lines);

        match step_diff.iter().find(|row| row.new_index == Some(cur_idx)) {
            Some(row) if row.kind == LineDiffKind::Unchanged => {
                current_idx_in_commit = row.old_index;
                cur_lines = parent_parsed.lines;
            }
            Some(row) if row.kind == LineDiffKind::Changed => {
                entries.push(LineHistoryEntry {
                    commit: cur_commit.commit.clone(),
                    author: cur_commit.author.clone(),
                    time: cur_commit.time,
                    summary: cur_commit.summary.clone(),
                    path: cur_commit.path.clone(),
                    before: row.old_line.clone(),
                    after: cur_line,
                    changed_fields: row.changed_fields.clone(),
                    converted_from,
                });
                current_idx_in_commit = row.old_index;
                cur_lines = parent_parsed.lines;
            }
            Some(row) if row.kind == LineDiffKind::Added => {
                entries.push(LineHistoryEntry {
                    commit: cur_commit.commit.clone(),
                    author: cur_commit.author.clone(),
                    time: cur_commit.time,
                    summary: cur_commit.summary.clone(),
                    path: cur_commit.path.clone(),
                    before: None,
                    after: cur_line,
                    changed_fields: Vec::new(),
                    converted_from,
                });
                stopped_unmatched = true;
                break;
            }
            _ => {
                stopped_unmatched = true;
                break;
            }
        }
    }

    Ok(LineHistory {
        uncommitted,
        entries,
        stopped_unmatched,
    })
}
