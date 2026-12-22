use gpui::{
    App, IntoElement, MouseDownEvent, MouseExitEvent, MouseMoveEvent, Styled as _, Window, canvas,
};

use crate::focus::workspace_for_window;
use crate::workspace::DockWorkspaceEvent;

/// Fills a panel body and tells the workspace when the pointer enters or leaves it, in any of
/// the workspace's windows.
pub(crate) fn pointer_tracker(panel: String) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let left = panel.clone();
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase.capture() {
                    let inside = bounds.contains(&event.position);
                    let pressed = event.pressed_button.is_some();
                    report(&panel, inside, pressed, window, cx);
                }
            });
            window.on_mouse_event(move |event: &MouseExitEvent, phase, window, cx| {
                if phase.capture() {
                    report(&left, false, event.pressed_button.is_some(), window, cx);
                }
            });
        },
    )
    .absolute()
    .inset_0()
}

fn report(panel: &str, inside: bool, pressed: bool, window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if let Some(workspace) = workspace_for_window(id, cx) {
        workspace.update(cx, |workspace, cx| {
            workspace.pointer_at_panel(id, panel, inside, pressed, cx);
        });
    }
}

/// Tells the workspace when a click moves the focus. For the root element of each of its windows.
pub(crate) fn report_moved_focus(_: &MouseDownEvent, window: &mut Window, cx: &mut App) {
    let before = window.focused(cx);
    window.defer(cx, move |window, cx| {
        let at = window.window_handle();
        if window.focused(cx) != before
            && let Some(workspace) = workspace_for_window(at.window_id(), cx)
        {
            workspace.update(cx, |_, cx| {
                cx.emit(DockWorkspaceEvent::ClickMovedFocus { window: at });
            });
        }
    });
}
