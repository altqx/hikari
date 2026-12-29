use std::collections::HashSet;
use std::sync::Arc;

use futures::StreamExt as _;
use futures::channel::mpsc::unbounded;
use gpui::{App, Entity, SharedString};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::follow::{FollowDispatch, UiFocusHint};
use hikari_document::{DocumentId, LineId, Selection};
use hikari_i18n::FluentArgs;
use hikari_node_panel::{NodeEffects, NodeEffectsEvent};
use hikari_panel_grid::{GridPanelView, PANEL_GRID};
use hikari_settings::WindowId;
use hikari_shell::{
    I18nHandle, WorkspaceHandle, open_shell_windows, register_manual_user_input_observer,
    show_line_in_grid,
};
use hikari_tools_ui::style_manager_window::focus_open_style_manager;

use crate::{panels, window_media};

/// Connects Follow AI dispatch and manual user-input auto-yield across all panels.
pub(crate) fn install(agent: AgentController, cx: &mut App) {
    let pause_agent = agent.clone();
    register_manual_user_input_observer(
        Arc::new(move |_| {
            pause_agent.pause_follow_by_user();
        }),
        cx,
    );

    let (tx, mut rx) = unbounded::<FollowDispatch>();
    agent.on_follow_dispatch(Arc::new(move |dispatch| {
        let _ = tx.unbounded_send(dispatch);
    }));
    cx.spawn(async move |cx| {
        while let Some(dispatch) = rx.next().await {
            cx.update(|cx| handle_follow_dispatch(dispatch, cx));
        }
    })
    .detach();
}

pub(crate) fn handle_follow_dispatch(dispatch: FollowDispatch, cx: &mut App) {
    match dispatch {
        FollowDispatch::Clear => clear_grid_ai_highlights(cx),
        FollowDispatch::Focus(hint) if is_about_active_document(&hint, cx) => {
            apply_focus_hint(hint, cx);
        }
        FollowDispatch::Focus(_) => {}
    }
}

fn is_about_active_document(hint: &UiFocusHint, cx: &App) -> bool {
    hint.document().is_none_or(|document| {
        cx.try_global::<WorkspaceHandle>()
            .and_then(|h| h.0.read(cx).active_document())
            == Some(DocumentId(document))
    })
}

fn grid_panel_in(window: WindowId, cx: &App) -> Option<Entity<GridPanelView>> {
    let dock = panels::dock(window, cx)?;
    let view = dock.read(cx).catalog().get(PANEL_GRID)?.any_view();
    view.downcast::<GridPanelView>().ok()
}

fn clear_grid_ai_highlights(cx: &mut App) {
    let mut windows = open_shell_windows(cx);
    let media_win = window_media::media_window(cx);
    if !windows.contains(&media_win) {
        windows.push(media_win);
    }
    for window in windows {
        if let Some(grid) = grid_panel_in(window, cx) {
            grid.update(cx, |panel, cx| {
                panel.clear_ai_active_lines(cx);
            });
        }
    }
}

fn ai_active_badge_label(worker: Option<&str>, cx: &App) -> Option<SharedString> {
    let i18n = cx.try_global::<I18nHandle>()?.0.read(cx);
    let text = match worker {
        Some(name) if !name.is_empty() => {
            let mut args = FluentArgs::new();
            args.set("arg1", name);
            i18n.format("agent-ai-active-worker", &args)
        }
        _ => i18n.get("agent-ai-active").into_owned(),
    };
    Some(SharedString::from(text))
}

fn resolve_line_ids(
    document: DocumentId,
    raw_ids: &[i64],
    scroll_to: Option<i64>,
    cx: &App,
) -> (HashSet<LineId>, Option<LineId>) {
    let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).session_entity(document))
    else {
        return (HashSet::new(), None);
    };
    let existing: HashSet<LineId> = session
        .read(cx)
        .document()
        .lines()
        .map(|line| line.id)
        .collect();
    let resolve_one = |raw: i64| -> Option<LineId> {
        let candidate = u64::try_from(raw).ok().map(LineId)?;
        existing.contains(&candidate).then_some(candidate)
    };
    let mut resolved_set = HashSet::new();
    let mut first = None;
    for &raw in raw_ids {
        if let Some(id) = resolve_one(raw) {
            if first.is_none() {
                first = Some(id);
            }
            resolved_set.insert(id);
        }
    }
    let scroll_target = scroll_to.and_then(resolve_one).or(first);
    (resolved_set, scroll_target)
}

fn apply_focus_hint(hint: UiFocusHint, cx: &mut App) {
    match hint {
        UiFocusHint::SeekVideo { time_ms, frame, .. } => {
            let window = window_media::media_window(cx);
            window_media::for_window(window, cx, |cx| {
                if let Some(video) = window_media::window_video_panel(cx) {
                    video.update(cx, |video, cx| {
                        if let Some(frame) = frame {
                            video.follow_seek_to_frame(frame, cx);
                        } else {
                            video.follow_seek_to_ms(time_ms, cx);
                        }
                    });
                }
            });
        }
        UiFocusHint::HighlightLines {
            line_ids,
            scroll_to,
            worker,
            ..
        } => {
            let Some(document) = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|h| h.0.read(cx).active_document())
            else {
                return;
            };
            let (resolved, target) = resolve_line_ids(document, &line_ids, scroll_to, cx);
            if resolved.is_empty() {
                return;
            }
            let badge = ai_active_badge_label(worker.as_deref(), cx);
            let window = cx
                .try_global::<WorkspaceHandle>()
                .and_then(|h| h.0.read(cx).window_of(document))
                .unwrap_or_else(|| window_media::media_window(cx));
            let highlight_changed = grid_panel_in(window, cx).is_some_and(|grid| {
                grid.update(cx, |panel, cx| {
                    panel.set_ai_active_lines(resolved, badge, cx)
                })
            });
            if let Some(line_id) = target {
                let mut selection_changed = false;
                if let Some(session) = cx
                    .try_global::<WorkspaceHandle>()
                    .and_then(|h| h.0.read(cx).session_entity(document))
                {
                    let already_selected =
                        session.read(cx).session().selection() == &Selection::single(line_id);
                    if !already_selected {
                        session.update(cx, |session, cx| {
                            session.set_selection(Selection::single(line_id), cx);
                        });
                        selection_changed = true;
                    }
                }
                if highlight_changed || selection_changed {
                    show_line_in_grid(document, line_id, cx);
                }
            }
        }
        UiFocusHint::FocusAudioRange {
            start_ms, end_ms, ..
        } => {
            let window = window_media::media_window(cx);
            window_media::for_window(window, cx, |cx| {
                if let Some(audio) = window_media::window_audio_panel(cx) {
                    audio.update(cx, |audio, cx| {
                        let start = start_ms.clamp(0, i64::from(i32::MAX)) as i32;
                        let end = end_ms.clamp(0, i64::from(i32::MAX)) as i32;
                        audio.follow_focus_range_ms(start, end, cx);
                    });
                }
            });
        }
        UiFocusHint::FocusNodeGraph {
            graph_id, node_id, ..
        } => {
            let Some(effects) = NodeEffects::active(cx) else {
                return;
            };
            let target_line = {
                let ctrl = effects.read(cx).controller();
                ctrl.graphs()
                    .into_iter()
                    .find(|g| g.name == graph_id || g.line.0.to_string() == graph_id)
                    .map(|g| g.line)
            };
            let Some(line_id) = target_line else {
                return;
            };
            effects.update(cx, |effects, cx| {
                let mut changed = false;
                if effects.controller().current() != Some(line_id) {
                    effects.edit(cx, |ctrl, session| ctrl.set_current(line_id, session));
                    changed = true;
                }
                if let Some(node) = node_id.as_deref()
                    && effects.controller().selected() != Some(node)
                {
                    effects
                        .controller_mut(cx)
                        .set_selection(vec![node.to_owned()]);
                    changed = true;
                }
                if changed && effects.mode_on() {
                    effects.request(NodeEffectsEvent::FocusGraph, cx);
                }
            });
        }
        UiFocusHint::FocusStyle { style_name, .. } => {
            focus_open_style_manager(&style_name, cx);
        }
    }
}
