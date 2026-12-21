use gpui::{
    AnyView, App, AppContext as _, BorrowAppContext as _, Entity, FocusHandle, Focusable as _,
    Global, Subscription, WeakEntity, Window,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_document::Selection;
use hikari_panel_grid::{GridActiveLineEvent, GridClickEvent, GridView, PANEL_GRID};
use hikari_panel_reference::{
    AlsoInRow, LinkedSource, PANEL_REFERENCE, ReferenceNavigation, ReferencePanel,
};
use hikari_settings::WindowId;
use hikari_shell::{
    ActiveDocumentChanged, CommandAvailability, CommandError, CommandRegistry,
    DocumentSessionChanged, DocumentSessionEntity, I18nEntity, LocaleChanged, PanelAction,
    SettingsHandle, WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, request_panel,
};
use serde_json::{Value, json};

const GRID_SHOW_PREVIEW: &str = "GRID_SHOW_PREVIEW";

#[derive(Default)]
struct ReferenceState {
    navigation: ReferenceNavigation,
    grid: Option<WeakEntity<GridView>>,
    occurrences: Vec<AlsoInRow>,
    editing_session_sub: Option<Subscription>,
    reference_session_sub: Option<Subscription>,
    _workspace_subs: Vec<Subscription>,
}

impl Global for ReferenceState {}

fn workspace_entity(cx: &App) -> Option<Entity<WorkspaceEntity>> {
    cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
}

fn reference_session_entity(cx: &App) -> Option<Entity<DocumentSessionEntity>> {
    let ws = workspace_entity(cx)?;
    let ws = ws.read(cx);
    ws.session_entity(ws.reference()?)
}

fn with_linked_source<R>(cx: &App, f: impl FnOnce(&LinkedSource<'_>) -> R) -> R {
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
        comparison: None,
    })
}

fn grid_panel_open(cx: &App) -> bool {
    crate::panels::dock(cx).is_some_and(|dock| dock.read(cx).is_panel_shown(PANEL_GRID, cx))
}

fn reference_panel_open(cx: &App) -> bool {
    crate::panels::dock(cx).is_some_and(|dock| dock.read(cx).is_panel_shown(PANEL_REFERENCE, cx))
}

fn sync_reference_dock(has_reference: bool, cx: &mut App) {
    if has_reference && grid_panel_open(cx) {
        request_panel(PANEL_REFERENCE, PanelAction::Show, cx);
    } else if reference_panel_open(cx) {
        request_panel(PANEL_REFERENCE, PanelAction::Close, cx);
    }
}

fn show_reference_row(row: usize, cx: &mut App) {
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
    let grid = cx
        .try_global::<ReferenceState>()
        .and_then(|state| state.grid.as_ref()?.upgrade());
    if let Some(grid) = grid {
        grid.update(cx, |g, cx| {
            g.set_selection(selection, Some(line_id), cx);
            g.reveal_active_row(cx);
        });
    }
}

fn follow_and_show(force: bool, cx: &mut App) {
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

fn bind_reference_grid(cx: &mut App) {
    let Some(grid) = cx
        .try_global::<ReferenceState>()
        .and_then(|state| state.grid.as_ref()?.upgrade())
    else {
        return;
    };
    let session = reference_session_entity(cx);
    let grid_weak = grid.downgrade();
    let sub = session.as_ref().map(|entity| {
        cx.subscribe(entity, move |entity, ev: &DocumentSessionChanged, cx| {
            let Some(grid) = grid_weak.upgrade() else {
                return;
            };
            let (doc, sel, draft) = {
                let s = entity.read(cx);
                (
                    ev.diff.document.then(|| s.document().clone()),
                    ev.diff.selection.then(|| s.selection().clone()),
                    ev.diff.draft.then(|| s.draft_record()),
                )
            };
            grid.update(cx, |g, cx| {
                if let Some(doc) = doc {
                    g.set_document(doc, None, cx);
                }
                if let Some(sel) = sel {
                    let anchor = sel.anchor;
                    g.set_selection(sel, anchor, cx);
                }
                if let Some(draft) = draft {
                    g.set_draft(draft, cx);
                }
            });
        })
    });
    if cx.has_global::<ReferenceState>() {
        cx.global_mut::<ReferenceState>().reference_session_sub = sub;
    }

    match session {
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
            grid.update(cx, |g, cx| {
                g.reset_original_columns();
                g.set_document(doc, None, cx);
                g.set_selection(sel, anchor, cx);
                g.set_draft(draft, cx);
                g.reveal_active_row(cx);
            });
        }
        None => {
            grid.update(cx, |g, cx| g.clear_document(cx));
        }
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

fn can_show_preview(cx: &App) -> bool {
    let Some(ws) = workspace_entity(cx) else {
        return false;
    };
    let ws = ws.read(cx);
    ws.active_document().is_some() && ws.reference().is_none() && ws.open_documents().len() > 1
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
        if guard
            .session(target, cx)
            .and_then(|s| s.selection().active)
            .is_none()
        {
            return Ok(json!({ "shown": false }));
        }
        let shown = guard
            .open_documents()
            .iter()
            .copied()
            .find(|&id| id != target);
        (target, shown)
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
    }
    Ok(json!({
        "shown": true,
        "target": target.0,
        "reference": reference.0,
    }))
}

pub(crate) fn install(cx: &mut App) {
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
    }

    let mut state = ReferenceState::default();
    if let Some(ws) = workspace_entity(cx) {
        let initial_editing = ws.read(cx).active_session_entity();
        state._workspace_subs.push(cx.subscribe(
            &ws,
            |_, event: &WorkspaceChanged, cx| match event {
                WorkspaceChanged::Reference(reference) => {
                    bind_reference_grid(cx);
                    follow_and_show(true, cx);
                    sync_reference_dock(reference.is_some(), cx);
                }
                WorkspaceChanged::Activated(_)
                | WorkspaceChanged::Opened(_)
                | WorkspaceChanged::Closed(_) => {
                    follow_and_show(false, cx);
                }
                WorkspaceChanged::Saved(_) | WorkspaceChanged::TabLabelsChanged => {}
            },
        ));
        state._workspace_subs.push(cx.subscribe(
            &ws,
            |_, event: &ActiveDocumentChanged, cx| {
                bind_editing_session(event.session.clone(), cx);
                follow_and_show(false, cx);
            },
        ));
        cx.set_global(state);
        bind_editing_session(initial_editing, cx);
    } else {
        cx.set_global(state);
    }
}

pub(crate) fn build_reference_panel(
    i18n: &Entity<I18nEntity>,
    _window: &mut Window,
    cx: &mut App,
) -> (AnyView, FocusHandle) {
    let grid = cx.new(GridView::new);
    let announcements = cx
        .try_global::<AnnouncementHostHandle>()
        .map(|h| h.0.clone());
    let settings = cx.try_global::<SettingsHandle>().map(|h| h.0.clone());
    grid.update(cx, |g, cx| {
        g.set_i18n(i18n.clone(), cx);
        if let Some(host) = announcements {
            g.set_announcements(host);
        }
        if let Some(settings) = settings {
            g.bind_settings(settings, WindowId(0), cx);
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

    let grid_for_locale = grid.downgrade();
    cx.subscribe(i18n, move |i18n, _: &LocaleChanged, cx| {
        let i18n_gen = i18n.read(cx).generation();
        let _ = grid_for_locale.update(cx, |g, cx| {
            g.refresh_headers_from_i18n(i18n.read(cx).runtime(), i18n_gen);
            cx.notify();
        });
    })
    .detach();

    if !cx.has_global::<ReferenceState>() {
        cx.set_global(ReferenceState::default());
    }
    cx.global_mut::<ReferenceState>().grid = Some(grid.downgrade());
    bind_reference_grid(cx);

    let i18n_for_panel = i18n.clone();
    let grid_view: AnyView = grid.into();
    let panel = cx.new(|cx| ReferencePanel::new(i18n_for_panel, grid_view, cx));
    (panel.clone().into(), panel.read(cx).focus_handle(cx))
}
