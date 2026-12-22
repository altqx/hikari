use gpui::{App, Entity};
use hikari_document::DocumentId;
use hikari_i18n::FluentArgs;
use hikari_seams::{ProblemMarker, RowMark, RowMarkKind};
use hikari_shell::{ProblemsEntity, ProblemsHandle, WorkspaceHandle};
use hikari_tools_ui::{external_sources, problem_markers, shared_problems};

use super::{AppApi, active_document, with_i18n};

const SOURCE: &str = "api";

/// The active Document's problems and plugin marks, as the Grid last got them.
#[derive(Default)]
pub(super) struct ShownInGrid {
    document: Option<DocumentId>,
    problems: bool,
    marks: bool,
}

/// Shows the active Document's problems and marks again when they or the Document changed.
pub(super) fn follow(changed: &[DocumentId], cx: &mut App) {
    let active = active_document(cx);
    let shown = cx.global::<AppApi>().in_grid.document;
    if active == shown && !active.is_some_and(|active| changed.contains(&active)) {
        return;
    }
    let Some(grid) = cx
        .try_global::<ProblemsHandle>()
        .map(|handle| handle.0.clone())
    else {
        return;
    };
    show(active, &grid, cx);
}

fn show(document: Option<DocumentId>, grid: &Entity<ProblemsEntity>, cx: &mut App) {
    let (problems, revision) = document
        .and_then(|id| problems_of(id, cx))
        .unwrap_or_default();
    let marks = document.map(|id| marks_of(id, cx)).unwrap_or_default();
    let before = std::mem::replace(
        &mut cx.global_mut::<AppApi>().in_grid,
        ShownInGrid {
            document,
            problems: !problems.is_empty(),
            marks: !marks.is_empty(),
        },
    );
    grid.update(cx, |grid, cx| {
        if before.problems || !problems.is_empty() {
            grid.replace_source(SOURCE, problems, revision, cx);
        }
        if before.marks || !marks.is_empty() {
            grid.replace_row_marks(SOURCE, marks, cx);
        }
    });
}

fn problems_of(id: DocumentId, cx: &mut App) -> Option<(Vec<ProblemMarker>, u64)> {
    let store = shared_problems(cx);
    let session = cx
        .try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .session_entity(id)?;
    let session = session.read(cx).session();
    let markers = problem_markers(
        store.read(cx).problems(),
        id,
        session.document(),
        &external_sources(cx),
    );
    Some((markers, session.revision()))
}

fn marks_of(id: DocumentId, cx: &App) -> Vec<RowMark> {
    let Some(state) = &cx.global::<AppApi>().state else {
        return Vec::new();
    };
    with_i18n(cx, |i18n| {
        state
            .marks
            .shown(id)
            .map(|shown| {
                let mut args = FluentArgs::new();
                args.set("arg1", shown.label);
                args.set("arg2", shown.mark.tooltip.as_str());
                RowMark {
                    line: shown.mark.line,
                    kind: RowMarkKind::Noted {
                        colour: shown.mark.colour,
                        note: i18n.format("grid-text-9c9b054a", &args),
                    },
                    command_id: None,
                }
            })
            .collect()
    })
}
