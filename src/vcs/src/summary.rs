use std::collections::HashMap;
use std::path::Path;

use crate::ass_diff::{
    AssDiff, AssLineSnapshot, ChangeKind, LineDiffKind, LineDiffRow, LineField, diff_ass,
};
use crate::engine::GitEngine;
use crate::error::VcsFailure;
use crate::file_change::{Compared, FileChange, FileVersion};
use crate::guards::is_video_or_audio;
use crate::hss_changes::HssChanges;
use crate::text_diff::{diff_text, text_lines};
use crate::types::{FileStatus, FileStatusKind, RepoStatus};

const MOVED_TOGETHER: usize = 4;

/// How much of a comparison an AI gets to read.
#[derive(Debug, Clone, Copy)]
pub struct SummaryLimits {
    pub rows_in_file: usize,
    pub characters_in_value: usize,
    pub bytes: usize,
}

impl SummaryLimits {
    pub const COMMIT_MESSAGE: Self = Self {
        rows_in_file: 60,
        characters_in_value: 160,
        bytes: 24_000,
    };
    pub const REVIEW: Self = Self {
        rows_in_file: 1_500,
        characters_in_value: 600,
        bytes: 240_000,
    };
}

/// Changed files told in words, with the changes of subtitles per Line.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChangeSummary {
    pub text: String,
    /// Files that `is_kept_back` named. The text doesn't mention them.
    pub kept_back: Vec<String>,
    /// Some changes didn't fit into the limits.
    pub is_shortened: bool,
}

impl ChangeSummary {
    pub fn add(&mut self, change: &FileChange, limits: SummaryLimits) {
        let mut file = describe(change, limits);
        if self.text.len() + file.text.len() > limits.bytes {
            file = Described {
                text: format!("{} (changed, too much to show)\n", name_of(change)),
                is_shortened: true,
            };
        }
        if self.text.len() + file.text.len() > limits.bytes {
            self.is_shortened = true;
            return;
        }
        self.is_shortened |= file.is_shortened;
        self.text.push_str(&file.text);
    }
}

impl GitEngine {
    /// What Commit would commit now: the staged changes, or all of them when nothing is staged.
    pub fn summarise_next_commit(
        &self,
        repo: &Path,
        status: &RepoStatus,
        is_kept_back: impl Fn(&str) -> bool,
    ) -> Result<ChangeSummary, VcsFailure> {
        let is_staged = |entry: &&FileStatus| {
            !matches!(
                entry.kind,
                FileStatusKind::Untracked | FileStatusKind::Ignored | FileStatusKind::Unmerged
            ) && entry.index_status != '.'
        };
        let staged: Vec<&FileStatus> = status.entries.iter().filter(is_staged).collect();
        let (files, compared) = if staged.is_empty() {
            let is_offered = |entry: &&FileStatus| {
                entry.kind != FileStatusKind::Ignored && !is_video_or_audio(&entry.path)
            };
            let changed = status.entries.iter().filter(is_offered).collect();
            (changed, Compared::WorkingTree)
        } else {
            (staged, Compared::Staged)
        };
        let mut summary = ChangeSummary::default();
        for file in files {
            let was_at = file.orig_path.as_deref();
            if is_kept_back(&file.path) || was_at.is_some_and(&is_kept_back) {
                summary.kept_back.push(file.path.clone());
                continue;
            }
            let change = self.file_change(repo, &file.path, was_at, compared.clone())?;
            summary.add(&change, SummaryLimits::COMMIT_MESSAGE);
        }
        Ok(summary)
    }
}

struct Described {
    text: String,
    is_shortened: bool,
}

fn name_of(change: &FileChange) -> String {
    match &change.old_path {
        Some(old) if *old != change.path => format!("{} (was {old})", change.path),
        _ => change.path.clone(),
    }
}

fn describe(change: &FileChange, limits: SummaryLimits) -> Described {
    let name = name_of(change);
    let (old, new) = match (&change.old, &change.new) {
        (FileVersion::Missing, FileVersion::Missing) => {
            return Described {
                text: String::new(),
                is_shortened: false,
            };
        }
        (FileVersion::Text(old), FileVersion::Text(new)) => (old.as_slice(), new.as_slice()),
        (FileVersion::Missing, FileVersion::Text(new)) => (&[][..], new.as_slice()),
        (FileVersion::Text(old), FileVersion::Missing) => {
            let lines = text_lines(old).len();
            return Described {
                text: format!("{name}: deleted, it had {lines} lines\n"),
                is_shortened: false,
            };
        }
        (_, FileVersion::Missing) => {
            return Described {
                text: format!("{name}: deleted\n"),
                is_shortened: false,
            };
        }
        (FileVersion::Missing, _) => {
            return Described {
                text: format!("{name}: new, not text\n"),
                is_shortened: false,
            };
        }
        _ => {
            return Described {
                text: format!("{name}: changed, not text\n"),
                is_shortened: false,
            };
        }
    };
    let is_new = change.old == FileVersion::Missing;
    let rows = rows_of(&change.path, old, new, limits.characters_in_value);
    let heading = if is_new { "new" } else { "changed" };
    let mut text = format!("{name}: {heading}\n");
    for row in rows.iter().take(limits.rows_in_file) {
        text.push_str("  ");
        text.push_str(row);
        text.push('\n');
    }
    let hidden = rows.len().saturating_sub(limits.rows_in_file);
    if hidden > 0 {
        text.push_str(&format!("  … and {hidden} more changes\n"));
    }
    Described {
        text,
        is_shortened: hidden > 0,
    }
}

fn rows_of(path: &str, old: &[u8], new: &[u8], most: usize) -> Vec<String> {
    let end = path.rsplit('.').next().unwrap_or_default();
    let is = |format: &str| end.eq_ignore_ascii_case(format);
    if is("ass") || is("ssa") {
        return subtitle_rows(&diff_ass(old, new), most);
    }
    if is("hss")
        && let Some(changes) = HssChanges::new(old, new)
    {
        return subtitle_rows(&changes.shown, most);
    }
    let (before, after) = (text_lines(old), text_lines(new));
    let mut rows = Vec::new();
    for hunk in diff_text(old, new) {
        let removed = hunk.old.map(|at| ('-', at, before[at]));
        let added = hunk.new.map(|at| ('+', at, after[at]));
        rows.extend(removed.chain(added).map(|(sign, at, line)| {
            let line = String::from_utf8_lossy(line);
            format!("{sign}{} {}", at + 1, shortened(line.trim_end(), most))
        }));
    }
    rows
}

fn subtitle_rows(diff: &AssDiff, most: usize) -> Vec<String> {
    let mut rows = Vec::new();
    for property in &diff.properties {
        let value = |value: &Option<String>| shortened(value.as_deref().unwrap_or("nothing"), most);
        let (old, new) = (value(&property.old_value), value(&property.new_value));
        rows.push(format!(
            "[{}] {}: {old} → {new}",
            property.section, property.key
        ));
    }
    for style in &diff.styles {
        let fields = style.changed_fields.iter().map(|field| {
            let (old, new) = (&field.old_value, &field.new_value);
            format!("{} {old} → {new}", field.field)
        });
        rows.push(match style.kind {
            ChangeKind::Added => format!("style “{}” added", style.name),
            ChangeKind::Removed => format!("style “{}” removed", style.name),
            ChangeKind::Changed => {
                let fields: Vec<String> = fields.collect();
                format!("style “{}”: {}", style.name, fields.join(", "))
            }
        });
    }
    let moves = moved_together(&diff.lines);
    for (by, lines) in &moves {
        let (start, end) = (seconds(by.0), seconds(by.1));
        let count = lines.len();
        rows.push(format!("{count} Lines moved: start {start} s, end {end} s"));
    }
    let is_told = |row: &LineDiffRow| {
        moved_by(row).is_some_and(|by| moves.iter().any(|(other, _)| *other == by))
    };
    let changed = diff.lines.iter().filter(|row| !is_told(row));
    rows.extend(changed.filter_map(|row| line_row(row, most)));
    rows
}

type MovedBy = (i64, i64);

fn moved_by(row: &LineDiffRow) -> Option<MovedBy> {
    let is_time = |field: &LineField| matches!(field, LineField::Start | LineField::End);
    let only_times = !row.changed_fields.is_empty() && row.changed_fields.iter().all(is_time);
    let (old, new) = (row.old_line.as_ref()?, row.new_line.as_ref()?);
    only_times.then_some((new.start_us - old.start_us, new.end_us - old.end_us))
}

fn moved_together(rows: &[LineDiffRow]) -> Vec<(MovedBy, Vec<usize>)> {
    let mut moves: HashMap<MovedBy, Vec<usize>> = HashMap::new();
    for (index, row) in rows.iter().enumerate() {
        if let Some(by) = moved_by(row) {
            moves.entry(by).or_default().push(index);
        }
    }
    let mut moves: Vec<_> = moves
        .into_iter()
        .filter(|(_, lines)| lines.len() >= MOVED_TOGETHER)
        .collect();
    moves.sort_by_key(|(_, lines)| lines[0]);
    moves
}

pub(crate) fn whole_line(line: &AssLineSnapshot, most: usize) -> String {
    let (start, end) = (time(line.start_us), time(line.end_us));
    let text = shortened(&line.text, most);
    format!("{start}–{end} {} “{text}”", line.style)
}

fn line_row(row: &LineDiffRow, most: usize) -> Option<String> {
    let whole = |line: &AssLineSnapshot| whole_line(line, most);
    match row.kind {
        LineDiffKind::Unchanged => None,
        LineDiffKind::Added => {
            let (line, index) = (row.new_line.as_ref()?, row.new_index?);
            Some(format!("+ #{} {}", index + 1, whole(line)))
        }
        LineDiffKind::Removed => {
            let (line, index) = (row.old_line.as_ref()?, row.old_index?);
            Some(format!("- old #{} {}", index + 1, whole(line)))
        }
        LineDiffKind::Changed => {
            let (old, new) = (row.old_line.as_ref()?, row.new_line.as_ref()?);
            let fields: Vec<String> = row
                .changed_fields
                .iter()
                .map(|&field| {
                    let (name, old) = value_of(old, field);
                    let (_, new) = value_of(new, field);
                    format!(
                        "{name} {} → {}",
                        shortened(&old, most),
                        shortened(&new, most)
                    )
                })
                .collect();
            let told = if fields.is_empty() {
                "changed".to_owned()
            } else {
                fields.join(", ")
            };
            Some(format!("#{} {told}", row.new_index? + 1))
        }
    }
}

fn value_of(line: &AssLineSnapshot, field: LineField) -> (&'static str, String) {
    match field {
        LineField::Comment => ("comment", line.comment.to_string()),
        LineField::Layer => ("layer", line.layer.to_string()),
        LineField::Start => ("start", time(line.start_us)),
        LineField::End => ("end", time(line.end_us)),
        LineField::Style => ("style", line.style.clone()),
        LineField::Actor => ("actor", line.actor.clone()),
        LineField::MarginL => ("left margin", line.margin_l.to_string()),
        LineField::MarginR => ("right margin", line.margin_r.to_string()),
        LineField::MarginV => ("vertical margin", line.margin_v.to_string()),
        LineField::Effect => ("effect", line.effect.clone()),
        LineField::Text => ("text", format!("“{}”", line.text)),
    }
}

fn shortened(text: &str, most: usize) -> String {
    match text.char_indices().nth(most) {
        Some((end, _)) => format!("{}…", &text[..end]),
        None => text.to_owned(),
    }
}

fn time(us: i64) -> String {
    let ms = us.max(0) / 1_000;
    let (hours, minutes) = (ms / 3_600_000, ms / 60_000 % 60);
    format!(
        "{hours}:{minutes:02}:{:02}.{:03}",
        ms / 1_000 % 60,
        ms % 1_000
    )
}

fn seconds(us: i64) -> String {
    format!("{:+.3}", us as f64 / 1e6)
}
