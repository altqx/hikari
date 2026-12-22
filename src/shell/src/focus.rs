use gpui::{App, Global, Keystroke, Subscription, Window};

use crate::commands::CommandRegistry;
use crate::hotkey_capture::HotkeyCaptureHandle;
use crate::key_router::menu_is_open;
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

fn video_is_full_screen(cx: &App) -> bool {
    cx.try_global::<CommandRegistry>()
        .is_some_and(|commands| commands.is_checked("VIDEO_FULL_SCREEN", cx))
}

fn panel_cycle_blocked(keystroke: &Keystroke, window: &Window, cx: &App) -> bool {
    claimed_by_a_shortcut(keystroke, cx)
        || capturing_a_shortcut(cx)
        || menu_is_open(window.window_handle().window_id(), cx)
        || video_is_full_screen(cx)
}

pub(crate) fn install_panel_cycle_keys(cx: &mut App) {
    if cx.has_global::<PanelCycleKeys>() {
        return;
    }
    let subscription = cx.intercept_keystrokes(|event, window, cx| {
        let Some(reverse) = panel_cycle_direction(&event.keystroke) else {
            return;
        };
        if panel_cycle_blocked(&event.keystroke, window, cx) {
            return;
        }
        if hikari_dock::cycle_panels_in(window, reverse, cx) {
            cx.stop_propagation();
        }
    });
    cx.set_global(PanelCycleKeys(subscription));
}
