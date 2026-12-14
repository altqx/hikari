use gpui::{App, Global, Keystroke, Subscription};

use crate::hotkey_capture::HotkeyCaptureHandle;
use crate::keymap::{HotkeyWindow, KeymapHandle};

struct PanelCycleKeys(#[allow(dead_code)] Subscription);

impl Global for PanelCycleKeys {}

/// Returns `Some(reverse)` when `keystroke` is the panel cycle key: F6 forward, Shift+F6 back.
pub fn panel_cycle_direction(keystroke: &Keystroke) -> Option<bool> {
    let m = &keystroke.modifiers;
    if !keystroke.key.eq_ignore_ascii_case("f6") || m.control || m.alt || m.platform || m.function {
        return None;
    }
    Some(m.shift)
}

fn claimed_by_a_shortcut(keystroke: &Keystroke, cx: &App) -> bool {
    cx.try_global::<KeymapHandle>().is_some_and(|keymap| {
        keymap
            .0
            .read(cx)
            .keymap()
            .resolve_keystroke(HotkeyWindow::Global, keystroke, false, false)
            .is_some()
    })
}

fn capturing_a_shortcut(cx: &App) -> bool {
    cx.try_global::<HotkeyCaptureHandle>()
        .is_some_and(|capture| capture.0.read(cx).is_open())
}

pub(crate) fn install_panel_cycle_keys(cx: &mut App) {
    if cx.has_global::<PanelCycleKeys>() {
        return;
    }
    let subscription = cx.intercept_keystrokes(|event, window, cx| {
        let Some(reverse) = panel_cycle_direction(&event.keystroke) else {
            return;
        };
        if claimed_by_a_shortcut(&event.keystroke, cx) || capturing_a_shortcut(cx) {
            return;
        }
        if hikari_dock::cycle_panels_in(window, reverse, cx) {
            cx.stop_propagation();
        }
    });
    cx.set_global(PanelCycleKeys(subscription));
}

/// Draws Qt's focus ring: a 1px `focus`-role border, transparent while unfocused so the
/// control keeps its size.
pub fn focus_ring<E: gpui::Styled>(element: E, shown: bool, cx: &App) -> E {
    let colour: gpui::Hsla = if shown {
        crate::theme_bridge::colour_to_rgba(crate::theme_bridge::active_theme(cx).roles.focus())
            .into()
    } else {
        gpui::transparent_black()
    };
    element.border_1().border_color(colour)
}

/// Moves focus to the next (or previous) tab stop inside `scope`, wrapping inside it instead of
/// leaving it, the way a dialog window keeps Tab to itself.
pub fn cycle_tab_stops_within(
    scope: &gpui::FocusHandle,
    reverse: bool,
    window: &mut gpui::Window,
    cx: &mut App,
) {
    let mut visited = Vec::new();
    loop {
        if reverse {
            window.focus_prev(cx);
        } else {
            window.focus_next(cx);
        }
        let Some(focused) = window.focused(cx) else {
            return;
        };
        if scope.contains(&focused, window) && focused != *scope {
            return;
        }
        if visited.contains(&focused) {
            return;
        }
        visited.push(focused);
    }
}
