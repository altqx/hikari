use std::sync::Arc;

use gpui::{
    AnyView, AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, ClipboardItem, Entity,
    FocusHandle, Focusable as _, Pixels, Point, SharedString, Window,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_document::Selection;
use hikari_grid_core::LineComparison;
use hikari_panel_grid::{
    GridActiveLineEvent, GridClickEvent, GridView, ScrollbarMode, copy_selected_lines,
    grid_comparison,
};
use hikari_panel_reference::{
    ReferenceAction, ReferenceMenuItem, ReferencePanel, also_in, context_menu,
};
use hikari_shell::{
    CommandRegistry, ContextMenuSpec, DocumentSessionChanged, I18nEntity, LinesToReviewHandle,
    LocaleChanged, MenuItem, SettingsHandle, panel_window, set_status_text, shell_window_of,
    show_context_menu,
};
use serde_json::{Value, json};

use super::dock_panel::{publish_navigation, publish_title};
use super::{
    ReferenceState, follow_and_show, reference_grids, reference_session_entity, show_reference_row,
    with_linked_source, workspace_entity,
};

const GRID_CUT: &str = "GRID_CUT";
const MENU_COPY: &str = "reference.copy";
const MENU_CHOOSE_OCCURRENCE: &str = "reference.choose_occurrence";

pub(super) fn bind_reference_grids(cx: &mut App) {
    follow_reference_session(cx);
    for grid in reference_grids(cx) {
        show_reference_in(&grid, cx);
    }
}

fn follow_reference_session(cx: &mut App) {
    let sub = reference_session_entity(cx).map(|entity| {
        cx.subscribe(&entity, |entity, ev: &DocumentSessionChanged, cx| {
            let (doc, sel, draft) = {
                let s = entity.read(cx);
                (
                    ev.diff.document.then(|| s.document().clone()),
                    ev.diff.selection.then(|| s.selection().clone()),
                    ev.diff.draft.then(|| s.draft_record()),
                )
            };
            let comparison = reference_marks(cx);
            for grid in reference_grids(cx) {
                grid.update(cx, |g, cx| {
                    if let Some(doc) = &doc {
                        g.set_document(doc.clone(), comparison.as_deref(), cx);
                    }
                    if let Some(sel) = &sel {
                        g.set_selection(sel.clone(), sel.anchor, cx);
                    }
                    if let Some(draft) = &draft {
                        g.set_draft(draft.clone(), cx);
                    }
                });
                mark_lines_to_review(&grid, cx);
            }
        })
    });
    if cx.has_global::<ReferenceState>() {
        cx.global_mut::<ReferenceState>().reference_session_sub = sub;
    }
}

fn show_reference_in(grid: &Entity<GridView>, cx: &mut App) {
    match reference_session_entity(cx) {
        Some(entity) => {
            let (doc, sel, draft) = {
                let s = entity.read(cx);
                (
                    s.document().clone(),
                    s.selection().clone(),
                    s.draft_record(),
                )
            };
            let anchor = sel.anchor;
            let comparison = reference_marks(cx);
            grid.update(cx, |g, cx| {
                g.start_document();
                g.set_document(doc, comparison.as_deref(), cx);
                g.set_selection(sel, anchor, cx);
                g.set_draft(draft, cx);
                g.reveal_active_row(cx);
            });
        }
        None => {
            grid.update(cx, |g, cx| g.clear_document(cx));
        }
    }
    mark_lines_to_review(&grid, cx);
}

fn mark_lines_to_review(grid: &Entity<GridView>, cx: &mut App) {
    let reference = workspace_entity(cx).and_then(|workspace| workspace.read(cx).reference());
    grid.update(cx, |grid, cx| grid.mark_lines_to_review(reference, cx));
}

fn reference_marks(cx: &App) -> Option<Arc<[LineComparison]>> {
    let reference = workspace_entity(cx)?.read(cx).reference();
    grid_comparison(reference, cx)
}

/// Repaints the reference's difference marks after a comparison started, changed or ended.
pub(super) fn refresh_reference_marks(cx: &mut App) {
    let Some(session) = reference_session_entity(cx) else {
        return;
    };
    let document = session.read(cx).document().clone();
    let comparison = reference_marks(cx);
    for grid in reference_grids(cx) {
        grid.update(cx, |g, cx| {
            g.set_document(document.clone(), comparison.as_deref(), cx);
        });
        mark_lines_to_review(&grid, cx);
    }
}

fn sync_grid_selection_to_reference(grid: &Entity<GridView>, cx: &mut App) {
    let Some(session) = reference_session_entity(cx) else {
        return;
    };
    let sel = grid.read(cx).model.selection().clone();
    session.update(cx, |s, cx| {
        s.set_selection(sel, cx);
    });
}

fn copy_reference_lines(cx: &mut App) -> bool {
    let Some(session) = reference_session_entity(cx) else {
        return false;
    };
    if session.read(cx).selection().selected.is_empty() {
        return false;
    }
    let text = copy_selected_lines(&session, cx);
    cx.write_to_clipboard(ClipboardItem::new_string(text));
    true
}

fn refuse_reference_change(i18n: &Entity<I18nEntity>, cx: &mut App) {
    let text: SharedString = i18n
        .read(cx)
        .get("reference-the-reference-is-protected-read")
        .into_owned()
        .into();
    set_status_text(text, cx);
}

fn choose_occurrence(index: usize, cx: &mut App) {
    let Some(entry) = cx
        .try_global::<ReferenceState>()
        .and_then(|state| state.occurrences.get(index).cloned())
    else {
        return;
    };
    let Some(ws) = workspace_entity(cx) else {
        return;
    };
    let (is_target, is_reference, target_line) = {
        let guard = ws.read(cx);
        let Some(session) = guard.session(entry.document, cx) else {
            return;
        };
        let is_target = guard.active_document() == Some(entry.document);
        let is_reference = guard.reference() == Some(entry.document);
        let target_line = is_target
            .then(|| {
                session
                    .document()
                    .lines()
                    .nth(entry.occurrence.row)
                    .map(|l| l.id)
            })
            .flatten();
        (is_target, is_reference, target_line)
    };
    if is_target {
        if let Some(line_id) = target_line
            && let Some(session) = ws.read(cx).session_entity(entry.document)
        {
            session.update(cx, |s, cx| {
                s.set_selection(Selection::single(line_id), cx);
            });
        }
        return;
    }
    if !is_reference && !ws.update(cx, |w, cx| w.set_tab_reference(entry.document, cx)) {
        return;
    }
    follow_and_show(false, cx);
    if cx.has_global::<ReferenceState>() {
        cx.global_mut::<ReferenceState>()
            .navigation
            .choose(entry.occurrence.row);
    }
    show_reference_row(entry.occurrence.row, cx);
    publish_navigation(cx);
}

fn open_context_menu(
    anchor: Point<Pixels>,
    i18n: &Entity<I18nEntity>,
    window: &mut Window,
    cx: &mut App,
) {
    let rows = workspace_entity(cx)
        .map(|ws| also_in(ws.read(cx), cx))
        .unwrap_or_default();
    let menu_items = context_menu(&rows, i18n, cx);
    if cx.has_global::<ReferenceState>() {
        cx.global_mut::<ReferenceState>().occurrences = rows;
    }
    let items = menu_items
        .into_iter()
        .map(|item| match item {
            ReferenceMenuItem::Copy { label, shortcut } => MenuItem::literal(MENU_COPY, label)
                .icon("edit-copy")
                .shortcut(shortcut)
                .enabled(true)
                .into(),
            ReferenceMenuItem::Separator => MenuItem::Separator,
            ReferenceMenuItem::Heading(_) => MenuItem::heading("reference-also-in"),
            ReferenceMenuItem::Occurrence {
                index,
                label,
                checked,
            } => MenuItem::literal(MENU_CHOOSE_OCCURRENCE, label)
                .args(json!(index))
                .radio(checked)
                .enabled(true)
                .closes_menu()
                .into(),
            ReferenceMenuItem::NoOccurrences(label) => {
                MenuItem::literal("", label).enabled(false).into()
            }
        })
        .collect();
    let spec = ContextMenuSpec::new(anchor, items).on_activate(|id, args, _, cx| match id {
        MENU_COPY => {
            copy_reference_lines(cx);
            true
        }
        MENU_CHOOSE_OCCURRENCE => {
            if let Some(index) = args.as_u64() {
                choose_occurrence(index as usize, cx);
            }
            true
        }
        _ => false,
    });
    show_context_menu(window, cx, spec);
}

pub(super) fn handle_action(
    action: ReferenceAction,
    i18n: &Entity<I18nEntity>,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    run_action(action, i18n, window, cx);
    publish_navigation(cx);
}

fn run_action(
    action: ReferenceAction,
    i18n: &Entity<I18nEntity>,
    window: AnyWindowHandle,
    cx: &mut App,
) {
    match action {
        ReferenceAction::Copy => {
            copy_reference_lines(cx);
        }
        ReferenceAction::Cut => {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let _ =
                        CommandRegistry::dispatch_global(GRID_CUT, &Value::Null, Some(window), cx);
                });
            });
        }
        ReferenceAction::RefuseChange => {
            refuse_reference_change(i18n, cx);
        }
        ReferenceAction::SetLinked(linked) => {
            if cx.has_global::<ReferenceState>() {
                let step = cx.update_global::<ReferenceState, _>(|state, cx| {
                    with_linked_source(cx, |source| state.navigation.set_linked(linked, source))
                });
                if let Some(row) = step.show_row {
                    show_reference_row(row, cx);
                }
            }
        }
        ReferenceAction::StepMatch(delta) => {
            if cx.has_global::<ReferenceState>() {
                let step = cx
                    .global_mut::<ReferenceState>()
                    .navigation
                    .step_match(delta);
                if let Some(row) = step.show_row {
                    show_reference_row(row, cx);
                }
            }
        }
        ReferenceAction::ShowNearest => {
            if let Some(row) = cx
                .try_global::<ReferenceState>()
                .and_then(|state| state.navigation.nearest_line())
            {
                show_reference_row(row, cx);
            }
        }
        ReferenceAction::OpenMenuFromKeyboard => {
            let anchor = cx
                .try_global::<ReferenceState>()
                .and_then(|state| {
                    let shell = shell_window_of(window.window_id(), cx)?;
                    state.grids.get(&shell)?.upgrade()
                })
                .map(|grid| grid.read(cx).keyboard_menu_anchor());
            if let Some(anchor) = anchor {
                run_action(ReferenceAction::OpenContextMenu(anchor), i18n, window, cx);
            }
        }
        ReferenceAction::OpenContextMenu(pos) => {
            let i18n = i18n.clone();
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    open_context_menu(pos, &i18n, window, cx);
                });
            });
        }
        ReferenceAction::ChooseOccurrence(index) => {
            choose_occurrence(index, cx);
        }
    }
}

pub(super) fn build_reference_panel(
    i18n: &Entity<I18nEntity>,
    window: &mut Window,
    cx: &mut App,
) -> (AnyView, FocusHandle) {
    let shell_window = panel_window(window, cx);
    let grid = cx.new(GridView::new);
    let announcements = cx
        .try_global::<AnnouncementHostHandle>()
        .map(|h| h.0.clone());
    let settings = cx.try_global::<SettingsHandle>().map(|h| h.0.clone());
    grid.update(cx, |g, cx| {
        g.set_i18n(i18n.clone(), cx);
        g.set_own_menus(false);
        g.set_muted_number_and_times(true, cx);
        g.set_scrollbar_mode(ScrollbarMode::Standard, cx);
        if let Some(host) = announcements {
            g.set_announcements(host);
        }
        if let Some(settings) = settings {
            g.bind_settings(settings, shell_window, cx);
        }
    });

    cx.subscribe(&grid, |grid, _: &GridActiveLineEvent, cx| {
        sync_grid_selection_to_reference(&grid, cx);
    })
    .detach();
    cx.subscribe(&grid, |grid, _: &GridClickEvent, cx| {
        sync_grid_selection_to_reference(&grid, cx);
    })
    .detach();

    if let Some(lines) = cx.try_global::<LinesToReviewHandle>().map(|h| h.0.clone()) {
        let marked = grid.downgrade();
        cx.observe(&lines, move |_, cx| {
            if let Some(grid) = marked.upgrade() {
                mark_lines_to_review(&grid, cx);
            }
        })
        .detach();
    }

    let grid_for_locale = grid.downgrade();
    cx.subscribe(i18n, move |i18n, _: &LocaleChanged, cx| {
        let i18n_gen = i18n.read(cx).generation();
        let _ = grid_for_locale.update(cx, |g, cx| {
            g.refresh_headers_from_i18n(i18n.read(cx).runtime(), i18n_gen);
            cx.notify();
        });
        // MUST KILL: the shell puts the registered title back on a locale change, in no fixed order.
        cx.defer(publish_title);
    })
    .detach();

    if !cx.has_global::<ReferenceState>() {
        cx.set_global(ReferenceState::default());
    }
    cx.global_mut::<ReferenceState>()
        .grids
        .insert(shell_window, grid.downgrade());
    show_reference_in(&grid, cx);

    let i18n_for_panel = i18n.clone();
    let grid_view: AnyView = grid.into();
    let panel = cx.new(|cx| ReferencePanel::new(i18n_for_panel, grid_view, cx));

    let win = window.window_handle();
    let i18n_for_actions = i18n.clone();
    cx.subscribe(&panel, move |_, action: &ReferenceAction, cx| {
        handle_action(*action, &i18n_for_actions, win, cx);
    })
    .detach();

    (panel.clone().into(), panel.read(cx).focus_handle(cx))
}
