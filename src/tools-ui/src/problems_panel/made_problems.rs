//! The blocks of a `.hss` that make no Lines, and what the panel offers for a problem of the file.

use hikari_hss::{
    BlockMeta, ChangeBlock, ChangePlace, EffectKind, HssBlock, HssDiagnosticKind, HssId,
    encode_block,
};
use hikari_hss_session::{FileProblemCause, GeneratedView, SourceState, SplitGroup, split_groups};
use hikari_shell::{current_generated_lines, generated_lines};

use super::*;
use crate::{diagnostic_text, generator_text};

const FIND_INCLUDE: &str = "app.hss.find_include";
const REMOVE_INCLUDE: &str = "app.hss.remove_include";
const MOVE_TOGETHER: &str = "app.hss.move_together";
const UNDO_CHANGE: &str = "hss.generated.undo_change";
const EDIT_LINE_EFFECT: &str = "GRID_EDIT_LINE_EFFECT";

pub(super) fn include_repairs(found: &FileProblem) -> Vec<Repair> {
    let FileProblemCause::Include(include) = &found.cause else {
        return Vec::new();
    };
    let args = json!({ "include": include.path });
    vec![
        repair("hss-bar-find-file", FIND_INCLUDE, args.clone()),
        repair("hss-bar-remove-include", REMOVE_INCLUDE, args),
    ]
}

fn repair(label: &'static str, command: &'static str, args: Value) -> Repair {
    Repair {
        label,
        command,
        args,
    }
}

fn edit_label(block: &HssBlock) -> Option<&'static str> {
    match block {
        HssBlock::Effect(effect) => match effect.kind {
            EffectKind::Gradient => Some("hss-edit-gradient"),
            EffectKind::Layers => Some("hss-edit-layers"),
            EffectKind::Frames | EffectKind::Other(_) => None,
        },
        HssBlock::Motion(_) => Some("hss-edit-motion"),
        HssBlock::Template(_) => Some("hss-edit-template"),
        HssBlock::Graph(_) => Some("hss-edit-graph"),
        _ => None,
    }
}

fn line_place(row: usize, i18n: &I18n) -> String {
    let mut args = FluentArgs::new();
    args.set("line", FluentValue::from(row as i64));
    i18n.format("qc-notes-for-line", &args)
}

fn line_entry(
    key: String,
    line: impl Into<Option<LineId>>,
    message: String,
    place: String,
    source_name: &str,
) -> ProblemListEntry {
    ProblemListEntry {
        id: key.clone(),
        key,
        kind: ProblemEntryKind::File,
        line_id: line.into(),
        line_index: None,
        row: 0,
        severity: ProblemSeverity::Warning,
        source: FILE_SOURCE.to_owned(),
        source_name: source_name.to_owned(),
        message,
        text: String::new(),
        section: String::new(),
        fixes: Vec::new(),
        note_index: None,
        ms: 0,
        time_text: String::new(),
        done: false,
        place,
        file_problem: None,
        file_note: None,
        repairs: Vec::new(),
    }
}

/// One row for each group that isn't in one piece, on the header of its second part.
pub(super) fn split_entries(
    document: &SubtitleDocument,
    source_name: &str,
    i18n: &I18n,
) -> Vec<ProblemListEntry> {
    let is_read_only = HssBinding::of(document).is_none_or(|it| it.hss().is_read_only());
    let entry = |group: SplitGroup| {
        let row = document.row(group.header)? + 1;
        let mut name = FluentArgs::new();
        name.set("name", group.name);
        let message = i18n.format("hss-problem-group-split", &name);
        let place = line_place(row, i18n);
        let key = format!("{FILE_SOURCE}:split:{}", group.header.0);
        let label = "hss-move-together";
        let repair = Repair {
            label,
            command: MOVE_TOGETHER,
            args: json!({ "line": group.header.0 }),
        };
        Some(ProblemListEntry {
            repairs: (!is_read_only).then_some(repair).into_iter().collect(),
            ..line_entry(key, group.header, message, place, source_name)
        })
    };
    let split = split_groups(document).into_iter();
    split.filter_map(entry).collect()
}

fn what_changed(change: &ChangeBlock) -> String {
    const NOT_WHAT_CHANGED: [&str; 4] = ["[change", "source:", "by:", "was-"];
    let without_place = ChangeBlock {
        place: ChangePlace::default(),
        meta: BlockMeta::edited_default(),
        ..change.clone()
    };
    let block = encode_block(&HssBlock::Change(without_place));
    let block = String::from_utf8_lossy(&block);
    let is_changed = |line: &&str| {
        let mut keys = NOT_WHAT_CHANGED.iter();
        !line.trim().is_empty() && !keys.any(|key| line.starts_with(key))
    };
    Vec::from_iter(block.lines().filter(is_changed)).join(" · ")
}

pub(super) fn lost_change_entries(
    id: DocumentId,
    document: &SubtitleDocument,
    source_name: &str,
    cx: &App,
) -> Vec<ProblemListEntry> {
    let Some(binding) = HssBinding::of(document).filter(|it| it.read_only().is_empty()) else {
        return Vec::new();
    };
    let view = match binding.makes_lines() {
        true => current_generated_lines(id, cx),
        false => Some(GeneratedView::default()),
    };
    let Some(view) = view else {
        return Vec::new();
    };
    let lost = Vec::from_iter(binding.changes_without_line(&view));
    if lost.is_empty() {
        return Vec::new();
    }
    let lines = binding.lines_with_ids(lost.iter().map(|change| &change.source));
    let entry = |change: &ChangeBlock| {
        let line = lines.get(&change.source).copied();
        let row = line.and_then(|line| document.row(line));
        let place = crate::with_app_i18n(cx, |i18n| match row {
            Some(row) => line_place(row + 1, i18n),
            None => i18n.get("qc-notes-whole-file").into_owned(),
        });
        let kind = HssDiagnosticKind::ChangeWithoutLine {
            change: change.id.clone(),
            source: change.source.clone(),
        };
        ProblemListEntry {
            repairs: vec![repair(
                "hss-bar-remove-include",
                UNDO_CHANGE,
                json!({ "change": change.id.as_str() }),
            )],
            ..line_entry(
                format!("{FILE_SOURCE}:change:{}", change.id),
                line,
                diagnostic_text(&kind, cx).to_string(),
                format!("{place} · {}", what_changed(change)),
                source_name,
            )
        }
    };
    lost.into_iter().map(entry).collect()
}

/// What the keys of a block's rows start with.
pub(super) fn keys_of(block: &str) -> String {
    format!("{FILE_SOURCE}:made:{block}:")
}

/// One row for each failure of a block, on the first Line it is about.
pub(super) fn entries(
    id: DocumentId,
    document: &SubtitleDocument,
    source_name: &str,
    cx: &App,
) -> Vec<ProblemListEntry> {
    let (Some(view), Some(binding)) = (generated_lines(id, cx), HssBinding::of(document)) else {
        return Vec::new();
    };
    let failed = view
        .sources
        .iter()
        .filter_map(|(source, state)| match state {
            SourceState::Failed(failures) => Some((source, failures)),
            _ => None,
        });
    let failed: Vec<_> = failed.collect();
    if failed.is_empty() {
        return Vec::new();
    }
    let lines = binding.lines_with_ids(failed.iter().map(|(source, _)| *source));
    let mut failed: Vec<(usize, LineId, _)> = failed
        .into_iter()
        .filter_map(|(source, failures)| {
            let line = *lines.get(source)?;
            Some((document.row(line)?, line, failures))
        })
        .collect();
    failed.sort_by_key(|(row, _, _)| *row);
    let mut told: Vec<(&HssId, String)> = Vec::new();
    let mut entries = Vec::new();
    for (row, line, failures) in failed {
        for failure in failures {
            let message = generator_text(&failure.failure, cx).to_string();
            let is_told =
                |(block, said): &(&HssId, String)| **block == failure.block && *said == message;
            if told.iter().any(is_told) {
                continue;
            }
            told.push((&failure.block, message.clone()));
            let mut own = binding.hss().blocks.iter();
            let block = own.find(|block| block.id() == Some(&failure.block));
            let repair = block.and_then(edit_label).map(|label| Repair {
                label,
                command: EDIT_LINE_EFFECT,
                args: Value::Null,
            });
            let key = format!("{}{}", keys_of(failure.block.as_str()), entries.len());
            entries.push(ProblemListEntry {
                severity: ProblemSeverity::Error,
                repairs: repair.into_iter().collect(),
                ..line_entry(
                    key,
                    line,
                    message,
                    crate::with_app_i18n(cx, |i18n| line_place(row + 1, i18n)),
                    source_name,
                )
            });
        }
    }
    entries
}
