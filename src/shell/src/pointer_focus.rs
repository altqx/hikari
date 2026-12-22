use gpui::{App, FocusHandle, Global, Subscription, Window};

use crate::controls::{popover_is_open, tab_focused};
use crate::key_router::{key_dispatch_context, menu_is_open, records_keys};
use crate::menu_hosts::dialog_host_for;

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
    let leave = window.on_focus_out(&focus, cx, |_, _, cx| {
        cx.set_global(UsedTextField::default());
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
