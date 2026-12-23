use gpui::{App, Global};
use hikari_settings::WindowId;
use hikari_shell::{TabId, ViewTabId, WorkspaceEntity, WorkspaceHandle, ask_view_to_close};

struct AskingViews;

impl Global for AskingViews {}

pub(super) fn is_asking(cx: &App) -> bool {
    cx.has_global::<AskingViews>()
}

fn workspace(cx: &App) -> Option<&WorkspaceEntity> {
    cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.read(cx))
}

/// The view tabs of `window`, or of every window.
pub(super) fn view_tabs(window: Option<WindowId>, cx: &App) -> Vec<ViewTabId> {
    let Some(ws) = workspace(cx) else {
        return Vec::new();
    };
    ws.tabs()
        .iter()
        .filter(|&&tab| window.is_none_or(|window| ws.tab_window(tab) == Some(window)))
        .filter_map(|tab| tab.view())
        .collect()
}

fn is_changed(view: ViewTabId, cx: &App) -> bool {
    workspace(cx)
        .and_then(|ws| ws.view_state(view))
        .is_some_and(|state| state.changed)
}

pub(super) fn any_changed(views: &[ViewTabId], cx: &App) -> bool {
    views.iter().any(|&view| is_changed(view, cx))
}

fn select(view: ViewTabId, cx: &mut App) -> Option<gpui::AnyWindowHandle> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let window = ws.read(cx).tab_window(view.into())?;
    ws.update(cx, |ws, cx| ws.select_tab(TabId::View(view), cx));
    crate::windows::handle_of(window, cx)
}

/// Shows each view tab with changes and asks it whether it may close. If all agree, runs `then`;
/// at the first that doesn't, or while other tabs are still being asked, runs `cancelled`.
/// Closes nothing itself.
pub(super) fn ask_views(
    views: Vec<ViewTabId>,
    then: impl FnOnce(&mut App) + 'static,
    cancelled: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) {
    if is_asking(cx) {
        cancelled(cx);
        return;
    }
    cx.set_global(AskingViews);
    cx.spawn(async move |cx| {
        for view in views {
            let answer = cx.update(|cx| {
                if !is_changed(view, cx) {
                    return None;
                }
                let window = select(view, cx)?;
                window
                    .update(cx, |_, window, cx| ask_view_to_close(view, window, cx))
                    .ok()?
            });
            let Some(answer) = answer else {
                continue;
            };
            let agreed = answer.await;
            if !agreed && cx.update(|cx| view_tabs(None, cx).contains(&view)) {
                cx.update(|cx| {
                    cx.remove_global::<AskingViews>();
                    cancelled(cx);
                });
                return;
            }
        }
        cx.update(|cx| {
            cx.remove_global::<AskingViews>();
            then(cx);
        });
    })
    .detach();
}
