use gpui::{App, Entity, FocusHandle, Global, Keystroke, Subscription, Window};
use hikari_dock::{DockWorkspace, DockWorkspaceEvent, workspace_for_window};
use hikari_settings::{WindowId, ids};
use serde_json::Value;

use crate::commands::{CommandRegistry, CommandVia, note_command_use};
use crate::controls::{popover_is_open, quick_input_is_open, tab_focused};
use crate::key_router::{
    FULLSCREEN_BAR_COMMAND, PLAY_PAUSE_COMMAND, install_menu_key_interceptor, key_dispatch_context,
    menu_is_open, records_keys,
};
use crate::keymap::{HotkeyWindow, KeymapHandle, command_id_of};
use crate::menu_hosts::{dialog_host_for, menu_bar_for};
use crate::seams_adapters::{SettingsHandle, TapTimingOn};

/// The shortcut scope of a panel, by its name.
pub type PanelScope = fn(&str) -> Option<HotkeyWindow>;

struct PanelScopes(PanelScope);

impl Global for PanelScopes {}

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
    !window.is_window_active()
        || keys_are_taken(window, cx)
        || window
            .focused(cx)
            .is_some_and(|focus| in_use(&focus, cx) || tab_focused(&focus, window, cx))
}

fn keys_are_taken(window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    records_keys(window)
        || menu_is_open(id, cx)
        || popover_is_open(cx)
        || quick_input_is_open(id, cx)
        || menu_bar_for(id, cx).is_some_and(|bar| bar.read(cx).is_keyboard_active())
        || dialog_host_for(id, cx).is_some_and(|dialogs| dialogs.read(cx).is_modal_open())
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

/// Sends keys to the shortcuts of the panel under the pointer first; [`watch_pointer`] adds a dock.
pub fn install_pointer_focus(scope_of: PanelScope, cx: &mut App) {
    install_menu_key_interceptor(cx);
    cx.set_global(PanelScopes(scope_of));
}

/// Moves the keys to the panel the pointer enters, in every window of `dock`.
pub fn watch_pointer(dock: &Entity<DockWorkspace>, cx: &mut App) {
    cx.subscribe(dock, |dock, event: &DockWorkspaceEvent, cx| match event {
        DockWorkspaceEvent::PanelHovered {
            panel_name,
            pressed: false,
        } if follows_pointer(cx) => focus_hovered(&dock, panel_name, cx),
        DockWorkspaceEvent::ClickMovedFocus { window } => {
            let _ = window.update(cx, |_, window, cx| note_used_text_field(window, cx));
        }
        _ => {}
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

enum HoveredKey {
    Run(String),
    Swallow,
}

/// Runs the shortcut that the panel under the pointer has for `ks` while another panel has the
/// focus. That other panel then gets none of its own shortcuts, only the global ones.
pub(crate) fn run_shortcut_of_hovered_panel(
    ks: &Keystroke,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let id = window.window_handle().window_id();
    let Some(dock) = workspace_for_window(id, cx) else {
        return false;
    };
    let command = match key_of_hovered_panel(dock.read(cx), ks, window, cx) {
        None => return false,
        Some(HoveredKey::Swallow) => return true,
        Some(HoveredKey::Run(command)) => command,
    };
    let run = |window: &mut Window, cx: &mut App| {
        if CommandRegistry::dispatch_global(&command, &Value::Null, Some(window), cx).is_ok() {
            note_command_use(&command, CommandVia::Key, cx);
        }
    };
    let main = dock.read(cx).main_window();
    if main.window_id() == id {
        run(window, cx);
    } else {
        let _ = main.update(cx, |_, window, cx| run(window, cx));
    }
    true
}

fn key_of_hovered_panel(
    dock: &DockWorkspace,
    ks: &Keystroke,
    window: &Window,
    cx: &App,
) -> Option<HoveredKey> {
    let hovered = dock.hovered_panel(cx)?;
    let focused = key_dispatch_context(&window.context_stack(), cx);
    if !follows_pointer(cx)
        || keys_are_taken(window, cx)
        || focused.in_text_field
        || window
            .focused(cx)
            .is_some_and(|focus| tab_focused(&focus, window, cx))
        || dock.focused_panel(window, cx).as_deref() == Some(hovered)
    {
        return None;
    }
    let keymap = cx.try_global::<KeymapHandle>()?.0.read(cx).keymap();
    let registry = cx.try_global::<CommandRegistry>()?;
    let scope_of = cx.try_global::<PanelScopes>()?.0;
    let command = scope_of(hovered)
        .and_then(|scope| keymap.resolve_in_scope(scope, ks))
        .or_else(|| {
            let command = keymap.resolve_in_scope(HotkeyWindow::Video, ks);
            command.filter(|command| *command == PLAY_PAUSE_COMMAND)
        })
        .map(command_id_of)
        .filter(|&command| command != FULLSCREEN_BAR_COMMAND && registry.has_handler(command));
    if let Some(command) = command {
        return Some(HoveredKey::Run(command.to_owned()));
    }
    if focused.scope == HotkeyWindow::Global {
        return None;
    }
    keymap.resolve_in_scope(focused.scope, ks)?;
    let numpad = focused.allow_numpad_hotkeys;
    let global = keymap.resolve_keystroke(HotkeyWindow::Global, ks, false, numpad);
    Some(global.map_or(HoveredKey::Swallow, |command| {
        HoveredKey::Run(command_id_of(command).to_owned())
    }))
}
