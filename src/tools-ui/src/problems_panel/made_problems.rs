//! The blocks of a `.hss` that make no Lines, and what the panel offers for a problem of the file.

use hikari_hss::{EffectKind, HssBlock, HssId};
use hikari_hss_session::{FileProblemCause, SourceState};
use hikari_shell::generated_lines;

use super::*;
use crate::generator_text;

const FIND_INCLUDE: &str = "app.hss.find_include";
const REMOVE_INCLUDE: &str = "app.hss.remove_include";
const EDIT_LINE_EFFECT: &str = "GRID_EDIT_LINE_EFFECT";

pub(super) fn include_repairs(found: &FileProblem) -> Vec<Repair> {
    let FileProblemCause::Include(include) = &found.cause else {
        return Vec::new();
    };
    let repair = |label, command| Repair {
        label,
        command,
        args: json!({ "include": include.path }),
    };
    vec![
        repair("hss-bar-find-file", FIND_INCLUDE),
        repair("hss-bar-remove-include", REMOVE_INCLUDE),
    ]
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

fn line_text(row: usize, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("line", FluentValue::from(row as i64));
    crate::with_app_i18n(cx, |i18n| i18n.format("qc-notes-for-line", &args))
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
                id: key.clone(),
                key,
                kind: ProblemEntryKind::File,
                line_id: Some(line),
                line_index: None,
                row: 0,
                severity: ProblemSeverity::Error,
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
                place: line_text(row + 1, cx),
                file_problem: None,
                file_note: None,
                repairs: repair.into_iter().collect(),
            });
        }
    }
    entries
}
