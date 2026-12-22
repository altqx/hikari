use gpui::{App, Entity, FocusHandle, Global, Subscription, Window};
use hikari_dock::{DockWorkspace, DockWorkspaceEvent};
use hikari_settings::{WindowId, ids};

use crate::controls::{popover_is_open, tab_focused};
use crate::key_router::{key_dispatch_context, menu_is_open, records_keys};
use crate::menu_hosts::{dialog_host_for, menu_bar_for};
use crate::seams_adapters::{SettingsHandle, TapTimingOn};

/// The focused text field the user typed in or clicked, until it loses the focus.
#[derive(Default)]
struct UsedTextField {
    focus: Option<FocusHandle>,
    _leave: Option<Subscription>,
}

impl Global for UsedTextField {}

/// Call when the user types in the focused element or clicked it: if it is a text field,
/// [`focus_stays`] keeps the focus there.
pub fn note_used_text_field(window: &mut Window, cx: &mut App) {
    let Some(focus) = window.focused(cx) else {
        return;
    };
    let in_text_field = key_dispatch_context(&window.context_stack(), cx).in_text_field;
    if !in_text_field || in_use(&focus, cx) {
        return;
    }
    let leave = window.on_focus_out(&focus, cx, |_, window, cx| {
        if window.is_window_active() {
            cx.set_global(UsedTextField::default());
        }
    });
    cx.set_global(UsedTextField {
        focus: Some(focus),
        _leave: Some(leave),
    });
}

/// Whether the pointer moving over another panel must leave the focus where it is. The caller
/// checks for held mouse buttons.
pub fn focus_stays(window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    !window.is_window_active()
        || dialog_host_for(id, cx).is_some_and(|dialogs| dialogs.read(cx).is_modal_open())
        || menu_is_open(id, cx)
        || menu_bar_for(id, cx).is_some_and(|bar| bar.read(cx).is_keyboard_active())
        || popover_is_open(cx)
        || records_keys(window)
        || window
            .focused(cx)
            .is_some_and(|focus| in_use(&focus, cx) || tab_focused(&focus, window, cx))
}

fn in_use(focus: &FocusHandle, cx: &App) -> bool {
    cx.try_global::<UsedTextField>()
        .is_some_and(|used| used.focus.as_ref() == Some(focus))
}

/// Whether the keys go to the panel under the pointer, as the user set it for Audio. Tap timing
/// keeps them.
pub fn follows_pointer(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        settings
            .0
            .read(cx)
            .boolean(ids::AUDIO_AUTO_FOCUS, WindowId(0))
    }) && !cx.try_global::<TapTimingOn>().is_some_and(|tap| tap.0)
}

/// Moves the keys to the panel the pointer enters, in every window of `dock`.
pub fn install_pointer_focus(dock: &Entity<DockWorkspace>, cx: &mut App) {
    cx.subscribe(dock, |dock, event: &DockWorkspaceEvent, cx| {
        if let DockWorkspaceEvent::PanelHovered {
            panel_name,
            pressed: false,
        } = event
            && follows_pointer(cx)
        {
            focus_hovered(&dock, panel_name, cx);
        }
    })
    .detach();
}

fn focus_hovered(dock: &Entity<DockWorkspace>, panel: &str, cx: &mut App) {
    let Some(active) = cx.active_window() else {
        return;
    };
    if !dock.read(cx).owns_window(active.window_id(), cx) {
        return;
    }
    let stays = active.update(cx, |_, window, cx| {
        focus_stays(window, cx) || dock.read(cx).focused_panel(window, cx).as_deref() == Some(panel)
    });
    if stays.unwrap_or(true) {
        return;
    }
    let main = dock.read(cx).main_window();
    let _ = main.update(cx, |_, window, cx| {
        dock.update(cx, |dock, cx| dock.focus_panel(panel, window, cx));
    });
}
