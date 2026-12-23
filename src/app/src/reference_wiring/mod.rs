mod dock_panel;
mod panel;

use std::collections::HashMap;

use gpui::{App, BorrowAppContext as _, Entity, Global, Subscription, WeakEntity, Window};
use hikari_dock::DockWorkspace;
use hikari_document::{DocumentId, DocumentSession, Selection};
use hikari_panel_grid::{GridComparisonTables, GridTopRow, GridView, PANEL_GRID};
use hikari_panel_reference::{
    AlsoInRow, LinkedSource, PANEL_REFERENCE, ReferenceNavigation, ReferenceToolbar,
};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveDocumentChanged, CommandAvailability, CommandError, CommandRegistry,
    DocumentSessionChanged, DocumentSessionEntity, PanelRegistrationStore, WorkspaceChanged,
    WorkspaceEntity, WorkspaceHandle,
};
use serde_json::{Value, json};

use crate::comparison::reference_comparison;

pub(crate) use dock_panel::ReferenceRegistration;
use dock_panel::{install_menu, publish_navigation, publish_title};

const GRID_SHOW_PREVIEW: &str = "GRID_SHOW_PREVIEW";

#[derive(Default)]
pub(super) struct ReferenceState {
    pub(super) navigation: ReferenceNavigation,
    pub(super) grids: HashMap<WindowId, WeakEntity<GridView>>,
    pub(super) toolbars: HashMap<WindowId, WeakEntity<ReferenceToolbar>>,
    pub(super) occurrences: Vec<AlsoInRow>,
    editing_session_sub: Option<Subscription>,
    pub(super) reference_session_sub: Option<Subscription>,
    _workspace_subs: Vec<Subscription>,
}

impl Global for ReferenceState {}

pub(super) fn reference_grids(cx: &App) -> Vec<Entity<GridView>> {
    cx.try_global::<ReferenceState>()
        .map(|state| {
            state
                .grids
                .values()
                .filter_map(WeakEntity::upgrade)
                .collect()
        })
        .unwrap_or_default()
}

pub(super) fn workspace_entity(cx: &App) -> Option<Entity<WorkspaceEntity>> {
    cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
}

pub(super) fn reference_session_entity(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let ws = workspace_entity(cx)?;
    let ws = ws.read(cx);
    ws.session_entity(ws.reference()?)
}

pub(super) fn with_linked_source<R>(cx: &App, f: impl FnOnce(&LinkedSource<'_>) -> R) -> R {
    let Some(ws) = workspace_entity(cx) else {
        return f(&LinkedSource {
            target: None,
            reference: None,
            comparison: None,
        });
    };
    let ws = ws.read(cx);
    let target = ws
        .active_document()
        .and_then(|id| ws.session(id, cx).map(|session| (id, session)));
    let reference = ws
        .reference()
        .and_then(|id| ws.session(id, cx).map(|session| (id, session.document())));
    f(&LinkedSource {
        target,
        reference,
        comparison: reference_comparison(cx),
    })
}

/// Ends the reference, as closing its panel does in qt-final.
pub(crate) fn close_reference(cx: &mut App) {
    if let Some(workspace) = workspace_entity(cx) {
        workspace.update(cx, |workspace, cx| workspace.close_reference(cx));
    }
}

fn panel_open(window: WindowId, panel: &str, cx: &App) -> bool {
    crate::panels::dock(window, cx).is_some_and(|dock| dock.read(cx).is_panel_shown(panel, cx))
}

/// Shows the Reference panel in every window with a grid, or closes it when there is no reference.
fn sync_reference_dock(has_reference: bool, cx: &mut App) {
    for window in crate::panels::windows(cx) {
        if has_reference && panel_open(window, PANEL_GRID, cx) {
            crate::panels::in_shell_window(window, cx, show_reference_panel);
        } else if panel_open(window, PANEL_REFERENCE, cx) {
            crate::panels::in_shell_window(window, cx, |dock, window, cx| {
                crate::panels::close_unless_in_side_bar(dock, PANEL_REFERENCE, window, cx);
            });
        }
    }
}

/// Opens the panel but leaves the keyboard where it was, as qt-final does.
fn show_reference_panel(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    let focused = window.focused(cx);
    crate::panels::show_panel(dock, PANEL_REFERENCE, window, cx);
    match focused {
        Some(focused) => window.focus(&focused, cx),
        None => window.blur(cx),
    }
}

/// Shows the Reference panel again, or closes it, after another layout was applied.
pub(crate) fn follow_layout(cx: &mut App) {
    let has_reference =
        workspace_entity(cx).is_some_and(|workspace| workspace.read(cx).reference().is_some());
    let in_step = crate::panels::windows(cx).into_iter().all(|window| {
        panel_open(window, PANEL_REFERENCE, cx)
            == (has_reference && panel_open(window, PANEL_GRID, cx))
    });
    if !in_step {
        sync_reference_dock(has_reference, cx);
    }
}

pub(super) fn show_reference_row(row: usize, cx: &mut App) {
    let Some(session) = reference_session_entity(cx) else {
        return;
    };
    let Some(line_id) = session.read(cx).document().lines().nth(row).map(|l| l.id) else {
        return;
    };
    let selection = Selection::single(line_id);
    session.update(cx, |s, cx| {
        s.set_selection(selection.clone(), cx);
    });
    for grid in reference_grids(cx) {
        grid.update(cx, |g, cx| {
            g.set_selection(selection.clone(), Some(line_id), cx);
            g.reveal_active_row(cx);
        });
    }
}

pub(super) fn follow_and_show(force: bool, cx: &mut App) {
    if !cx.has_global::<ReferenceState>() {
        return;
    }
    let step = cx.update_global::<ReferenceState, _>(|state, cx| {
        with_linked_source(cx, |source| {
            state.navigation.follow_editing_line(source, force)
        })
    });
    if let Some(row) = step.show_row {
        show_reference_row(row, cx);
    }
    publish_navigation(cx);
}

/// Scrolls the linked reference in the compared grid's window along with it; its selection stays.
fn scroll_with_compared_grid(cx: &mut App) {
    let (Some(top), Some(state)) = (
        cx.try_global::<GridTopRow>().copied(),
        cx.try_global::<ReferenceState>(),
    ) else {
        return;
    };
    let grid = workspace_entity(cx)
        .and_then(|ws| ws.read(cx).window_of(top.document))
        .and_then(|window| state.grids.get(&window)?.upgrade());
    let row = with_linked_source(cx, |source| {
        let (target, _) = source.target?;
        (target == top.document)
            .then(|| state.navigation.compared_reference_row(source, top.row))
            .flatten()
    });
    if let (Some(grid), Some(row)) = (grid, row) {
        grid.update(cx, |grid, cx| grid.scroll_to_top_row(row, cx));
    }
}

fn bind_editing_session(session: Option<Entity<DocumentSessionEntity>>, cx: &mut App) {
    let sub = session.map(|entity| {
        cx.subscribe(&entity, |_, ev: &DocumentSessionChanged, cx| {
            if ev.diff.selection || ev.diff.document {
                follow_and_show(false, cx);
            }
        })
    });
    if cx.has_global::<ReferenceState>() {
        cx.global_mut::<ReferenceState>().editing_session_sub = sub;
    }
}

fn can_show_preview(cx: &App) -> bool {
    let Some(ws) = workspace_entity(cx) else {
        return false;
    };
    let ws = ws.read(cx);
    ws.active_document().is_some()
        && ws.reference().is_none()
        && ws.documents_in(ws.active_window()).count() > 1
}

fn active_row(session: &DocumentSession) -> Option<usize> {
    let active = session.selection().active?;
    session.document().lines().position(|l| l.id == active)
}

/// The compared Document when `row` has a line there, else the window's first other tab.
fn preview_document(
    target: DocumentId,
    row: usize,
    ws: &WorkspaceEntity,
    cx: &App,
) -> Option<DocumentId> {
    let comparison = reference_comparison(cx);
    match comparison.and_then(|c| Some((c, c.partner(target)?))) {
        Some((comparison, partner)) => comparison.matched_row(target, row).map(|_| partner),
        None => ws.documents_in(ws.active_window()).find(|&id| id != target),
    }
}

fn show_preview(cx: &mut App) -> Result<Value, CommandError> {
    if !can_show_preview(cx) {
        return Ok(json!({ "shown": false }));
    }
    let Some(ws) = workspace_entity(cx) else {
        return Ok(json!({ "shown": false }));
    };
    let (target, shown) = {
        let guard = ws.read(cx);
        let Some(target) = guard.active_document() else {
            return Ok(json!({ "shown": false }));
        };
        let Some(row) = guard.session(target, cx).and_then(active_row) else {
            return Ok(json!({ "shown": false }));
        };
        (target, preview_document(target, row, guard, cx))
    };
    let Some(reference) = shown else {
        return Ok(json!({ "shown": false }));
    };
    if !ws.update(cx, |w, cx| w.set_tab_reference(reference, cx)) {
        return Ok(json!({ "shown": false }));
    }
    if cx.has_global::<ReferenceState>() {
        let step = cx.update_global::<ReferenceState, _>(|state, cx| {
            state.navigation.link_for_preview();
            with_linked_source(cx, |source| {
                state.navigation.follow_editing_line(source, true)
            })
        });
        if let Some(row) = step.show_row {
            show_reference_row(row, cx);
        }
        publish_navigation(cx);
    }
    Ok(json!({
        "shown": true,
        "target": target.0,
        "reference": reference.0,
    }))
}

pub(crate) fn install(cx: &mut App) {
    if cx.has_global::<PanelRegistrationStore>() {
        cx.global_mut::<PanelRegistrationStore>()
            .register(ReferenceRegistration);
    }
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|reg, _| {
            reg.register_handler(GRID_SHOW_PREVIEW, |_args, _window, cx| show_preview(cx));
            reg.set_availability(GRID_SHOW_PREVIEW, |cx| {
                if can_show_preview(cx) {
                    CommandAvailability::Enabled
                } else {
                    CommandAvailability::Disabled(None)
                }
            });
        });
        install_menu(cx);
    }

    let mut state = ReferenceState::default();
    if let Some(ws) = workspace_entity(cx) {
        let initial_editing = ws.read(cx).active_session_entity();
        state._workspace_subs.push(cx.subscribe(
            &ws,
            |_, event: &WorkspaceChanged, cx| match event {
                WorkspaceChanged::Reference(reference) => {
                    panel::bind_reference_grids(cx);
                    follow_and_show(true, cx);
                    publish_title(cx);
                    sync_reference_dock(reference.is_some(), cx);
                }
                WorkspaceChanged::Activated(_)
                | WorkspaceChanged::Replaced { .. }
                | WorkspaceChanged::Opened(_)
                | WorkspaceChanged::Closed(_) => {
                    follow_and_show(false, cx);
                }
                WorkspaceChanged::Saved(_) | WorkspaceChanged::TabLabelsChanged => {
                    publish_title(cx);
                }
            },
        ));
        state
            ._workspace_subs
            .push(cx.subscribe(&ws, |_, event: &ActiveDocumentChanged, cx| {
                bind_editing_session(event.session.clone(), cx);
                follow_and_show(false, cx);
            }));
        state
            ._workspace_subs
            .push(cx.observe_global::<GridComparisonTables>(panel::refresh_reference_marks));
        state
            ._workspace_subs
            .push(cx.observe_global::<GridTopRow>(scroll_with_compared_grid));
        cx.set_global(state);
        bind_editing_session(initial_editing, cx);
    } else {
        cx.set_global(state);
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_panel_grid::GridPanelView;
    use hikari_settings::{Defaults, SettingValue, WindowId};
    use hikari_shell::{
        CommandAvailability, CommandRegistry, I18nEntity, SettingsEntity, SettingsHandle,
        WorkspaceEntity, install_shell_globals,
    };
    use serde_json::Value;

    use super::*;

    #[gpui::test]
    fn show_preview_links_the_other_tab_as_reference(cx: &mut TestAppContext) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);

            let (first, second) = ws.update(cx, |w, cx| (w.create_new(cx), w.create_new(cx)));
            assert_eq!(ws.read(cx).active_document(), Some(second));
            assert_eq!(
                cx.global::<CommandRegistry>()
                    .availability(GRID_SHOW_PREVIEW, cx),
                CommandAvailability::Enabled
            );

            let result =
                CommandRegistry::dispatch_global(GRID_SHOW_PREVIEW, &Value::Null, None, cx)
                    .expect("GRID_SHOW_PREVIEW dispatch");
            assert_eq!(result["shown"].as_bool(), Some(true));
            assert_eq!(ws.read(cx).reference(), Some(first));
            assert!(cx.global::<ReferenceState>().navigation.linked());
            assert_eq!(
                cx.global::<CommandRegistry>()
                    .availability(GRID_SHOW_PREVIEW, cx),
                CommandAvailability::Disabled(None)
            );
        });
    }

    #[gpui::test]
    fn show_preview_picks_the_compared_tab_when_the_active_line_has_a_match(
        cx: &mut TestAppContext,
    ) {
        cx.update(|cx| {
            install_shell_globals(cx);
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::comparison::install(cx);
            install(cx);

            let [_, compared, _] = ws.update(cx, |w, cx| [(); 3].map(|()| w.create_new(cx)));
            let run = |id: &str, args: Value, cx: &mut App| {
                CommandRegistry::dispatch_global(id, &args, None, cx).expect("runs")
            };
            let result = run("comparison.compare_with_tab", json!({ "tab": 1 }), cx);
            assert_eq!(result["compared"], json!(true));
            run(GRID_SHOW_PREVIEW, Value::Null, cx);
            assert_eq!(ws.read(cx).reference(), Some(compared));
        });
    }

    fn lines(lead: usize) -> SubtitleDocument {
        let mut ass = String::from(
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
             Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        );
        let at = |s: usize| format!("{}:{:02}:{:02}.00", s / 3600, s / 60 % 60, s % 60);
        let starts = (3000..3000 + lead).chain(10..210);
        for start in starts {
            let (start, end) = (at(start), at(start + 1));
            ass += &format!("Dialogue: 0,{start},{end},Default,,0,0,0,,line\n");
        }
        SubtitleDocument::new(load_ass(ass.as_bytes()).document)
    }

    #[gpui::test]
    fn a_linked_partner_scrolls_with_the_compared_grid(cx: &mut TestAppContext) {
        let (panel, reference, other_window) = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            settings.update(cx, |s, cx| {
                s.set("comparison.type", SettingValue::Int(1), cx)
                    .expect("compare by times");
            });
            cx.set_global(SettingsHandle(settings));
            let ws = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(ws.clone()));
            crate::comparison::install(cx);
            install(cx);

            let target = ws.update(cx, |w, cx| {
                let target = w.create_unsaved(lines(0), cx);
                w.create_unsaved(lines(5), cx);
                w.set_active(target, cx);
                target
            });
            let session = ws.read(cx).session_entity(target).expect("open");
            session.update(cx, |s, cx| {
                let first = s.document().lines().next().expect("a line").id;
                s.set_selection(Selection::single(first), cx);
            });
            let i18n = cx.new(|_| I18nEntity::bundled());
            let panel = cx.new(|cx| GridPanelView::new(&i18n, WindowId(0), cx));
            let [reference, other_window] = [WindowId(0), WindowId(1)].map(|window| {
                let grid = cx.new(GridView::new);
                let grids = &mut cx.global_mut::<ReferenceState>().grids;
                grids.insert(window, grid.downgrade());
                grid
            });
            (panel, reference, other_window)
        });
        cx.run_until_parked();
        cx.update(|cx| {
            for (id, args) in [
                ("comparison.compare_with_tab", json!({ "tab": 1 })),
                (GRID_SHOW_PREVIEW, Value::Null),
            ] {
                CommandRegistry::dispatch_global(id, &args, None, cx).expect("runs");
            }
        });
        cx.run_until_parked();

        let scroll = |row: usize, cx: &mut TestAppContext| {
            cx.update(|cx| {
                let grid = panel.read(cx).grid().clone();
                grid.update(cx, |g, cx| g.scroll_to_top_row(row, cx));
            });
            cx.run_until_parked();
            cx.read(|cx| {
                let grid = reference.read(cx);
                (grid.top_visible_row(), grid.current_row())
            })
        };
        let (_, active) = scroll(0, cx);
        assert_eq!(active, Some(5));
        let top_in_other_window =
            |cx: &mut TestAppContext| cx.read(|cx| other_window.read(cx).top_visible_row());
        let before = top_in_other_window(cx);
        assert_eq!(scroll(30, cx), (35, active));
        assert_eq!(top_in_other_window(cx), before);

        cx.update(|cx| {
            cx.update_global::<ReferenceState, _>(|state, cx| {
                with_linked_source(cx, |source| state.navigation.set_linked(false, source));
            });
        });
        assert_eq!(scroll(60, cx), (35, active));
    }
}
