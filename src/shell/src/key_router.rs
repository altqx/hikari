use gpui::{
    AnyWindowHandle, App, Context, FocusHandle, Global, InteractiveElement, KeyBinding, KeyContext,
    KeyDownEvent, Keystroke, ModifiersChangedEvent, Subscription, Window, WindowId,
};
#[cfg(not(target_os = "macos"))]
use gpui_component::input::Redo;
use serde_json::Value;

use crate::commands::{CommandRegistry, CommandVia, KeyDispatchContext, note_command_use};
use crate::controls::{give_key_to_quick_input, mark_focused_as_tab, tab_focused};
use crate::keymap::{HotkeyWindow, Keymap, KeymapHandle, PressDetails, command_id_of};
use crate::menu_hosts::{ShowFocusedContextMenu, context_menu_for, dialog_host_for, menu_bar_for};
use crate::pointer_focus::{note_used_text_field, run_shortcut_of_hovered_panel};
use crate::timing_keys::run_timing_key;

pub const GRID_KEY_CONTEXT: &str = "SubtitleGrid";
pub const EDITOR_KEY_CONTEXT: &str = "HikariEditor";
pub const VIDEO_KEY_CONTEXT: &str = "HikariVideo";
pub const AUDIO_KEY_CONTEXT: &str = "HikariAudio";
pub const NODE_GRAPH_KEY_CONTEXT: &str = "HikariNodeGraph";
/// Added to the key context of every element that takes typed text.
pub const TEXT_INPUT_KEY_CONTEXT: &str = "TextInput";
/// The key context `gpui-component` gives its text inputs.
const COMPONENT_INPUT_KEY_CONTEXT: &str = "Input";
/// Added to the key context of an element that takes every key. While it has focus, shortcuts,
/// F6 panel cycling and the menu bar's keys stand aside.
pub const RECORDS_KEYS_CONTEXT: &str = "HikariRecordsKeys";

/// Added to the key context of an element while Escape is for it, whatever popup is open elsewhere.
pub const TAKES_ESCAPE_KEY_CONTEXT: &str = "HikariTakesEscape";
/// Added with a value, such as `OwnAltLetters=cs`, to the key context of an element that takes
/// these letters with Alt before the menu bar does.
pub const OWN_ALT_LETTERS_CONTEXT: &str = "OwnAltLetters";

const SCOPES: [(&str, HotkeyWindow); 5] = [
    (GRID_KEY_CONTEXT, HotkeyWindow::Grid),
    (EDITOR_KEY_CONTEXT, HotkeyWindow::Editor),
    (VIDEO_KEY_CONTEXT, HotkeyWindow::Video),
    (AUDIO_KEY_CONTEXT, HotkeyWindow::Audio),
    (NODE_GRAPH_KEY_CONTEXT, HotkeyWindow::NodeGraph),
];

/// Hotkey scope and text-field flag for the focused element's key context path (innermost first).
pub fn key_dispatch_context(stack: &[KeyContext], cx: &App) -> KeyDispatchContext {
    let scope = stack
        .iter()
        .rev()
        .find_map(|ctx| {
            SCOPES
                .iter()
                .find(|(name, _)| ctx.contains(name))
                .map(|(_, scope)| *scope)
        })
        .unwrap_or(HotkeyWindow::Global);
    let in_text_field = stack.iter().any(|ctx| {
        ctx.contains(TEXT_INPUT_KEY_CONTEXT) || ctx.contains(COMPONENT_INPUT_KEY_CONTEXT)
    });
    KeyDispatchContext::from_preferences(scope, in_text_field, cx)
}

pub(crate) fn records_keys(window: &Window) -> bool {
    window
        .context_stack()
        .iter()
        .any(|ctx| ctx.contains(RECORDS_KEYS_CONTEXT))
}

struct MenuKeyInterceptor {
    _subscription: Subscription,
    menu_took_press: bool,
}

impl Global for MenuKeyInterceptor {}

pub(crate) fn install_menu_key_interceptor(cx: &mut App) {
    if cx.has_global::<MenuKeyInterceptor>() {
        return;
    }
    let subscription = cx.intercept_keystrokes(|event, window, cx| {
        if let Some(keymap) = cx.try_global::<KeymapHandle>().map(|h| h.0.clone()) {
            let details = PressDetails::of(event, window);
            keymap.update(cx, |keymap, _| keymap.set_last_press(details));
        }
        let taken = give_key_to_quick_input(&event.keystroke, window, cx) || {
            note_used_text_field(window, cx);
            menu_intercept(&event.keystroke, window, cx)
        };
        cx.global_mut::<MenuKeyInterceptor>().menu_took_press = taken;
        if taken || run_shortcut_of_hovered_panel(&event.keystroke, window, cx) {
            cx.stop_propagation();
        }
    });
    cx.set_global(MenuKeyInterceptor {
        _subscription: subscription,
        menu_took_press: false,
    });
    cx.bind_keys([
        KeyBinding::new("shift-f10", ShowFocusedContextMenu, None),
        KeyBinding::new("menu", ShowFocusedContextMenu, None),
        #[cfg(not(target_os = "macos"))]
        KeyBinding::new("ctrl-shift-z", Redo, Some(COMPONENT_INPUT_KEY_CONTEXT)),
    ]);
}

const USER_GUIDE_COMMAND: &str = "GLOBAL_HELP";
/// The Video shortcut that only the full screen window takes; its default key is Tab.
pub const FULLSCREEN_BAR_COMMAND: &str = "VIDEO_FULLSCREEN_BAR";
pub(crate) const PLAY_PAUSE_COMMAND: &str = "VIDEO_PLAY_PAUSE";

fn resolve(ks: &Keystroke, key_ctx: KeyDispatchContext, cx: &App) -> Option<String> {
    let resolve_in = |keymap: &Keymap| {
        keymap
            .resolve_keystroke(
                key_ctx.scope,
                ks,
                key_ctx.in_text_field,
                key_ctx.allow_numpad_hotkeys,
            )
            .map(str::to_owned)
    };
    match cx.try_global::<KeymapHandle>() {
        Some(handle) => resolve_in(handle.0.read(cx).keymap()),
        None => resolve_in(&Keymap::with_defaults()),
    }
}

/// Whether `keystroke` is the user's shortcut for Help > User guide, in any window.
pub fn is_user_guide_key(keystroke: &Keystroke, window: &Window, cx: &App) -> bool {
    command_of_key(keystroke, window, cx).as_deref() == Some(USER_GUIDE_COMMAND)
}

/// The command `keystroke` runs where the focus of `window` is.
pub fn command_of_key(keystroke: &Keystroke, window: &Window, cx: &App) -> Option<String> {
    let key_ctx = key_dispatch_context(&window.context_stack(), cx);
    resolve(keystroke, key_ctx, cx)
}

/// Whether a menu of `window` is open and takes the keys.
pub fn menu_is_open(window: WindowId, cx: &App) -> bool {
    context_menu_for(window, cx).is_some_and(|menu| menu.read(cx).is_open())
        || menu_bar_for(window, cx).is_some_and(|bar| bar.read(cx).is_open())
}

/// Whether a menu took the key press that key interceptors are getting now.
pub fn menu_took_press(cx: &App) -> bool {
    cx.try_global::<MenuKeyInterceptor>()
        .is_some_and(|menus| menus.menu_took_press)
}

/// Whether the Escape a key interceptor just got in `window` may close a popup that never takes the
/// focus: nothing was open over the panels, and the focused element doesn't use the key itself.
pub fn escape_is_free(stack: &[KeyContext], window: &Window, cx: &App) -> bool {
    let id = window.window_handle().window_id();
    let in_panels =
        window.focused(cx).is_none() || hikari_dock::focused_panel_in(window, cx).is_some();
    in_panels
        && !stack.iter().any(|c| c.contains(TAKES_ESCAPE_KEY_CONTEXT))
        && !menu_took_press(cx)
        && !dialog_host_for(id, cx).is_some_and(|host| host.read(cx).is_modal_open())
}

fn menu_intercept(ks: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    let id = window.window_handle().window_id();
    if let Some(menu) = context_menu_for(id, cx)
        && menu.read(cx).is_open()
    {
        if !ks.is_modifier_key() {
            menu.update(cx, |menu, cx| menu.handle_key(ks, window, cx));
        }
        return true;
    }
    if records_keys(window)
        || dialog_host_for(id, cx).is_some_and(|dialogs| dialogs.read(cx).is_modal_open())
    {
        return false;
    }
    let Some(bar) = menu_bar_for(id, cx) else {
        return false;
    };
    let m = ks.modifiers;
    if ks.key == "alt" && !m.modified() {
        bar.update(cx, |bar, cx| bar.alt_tapped(cx));
        return true;
    }
    if ks.is_modifier_key() {
        return false;
    }
    if bar.read(cx).is_open() || bar.read(cx).is_keyboard_active() {
        return bar.update(cx, |bar, cx| bar.handle_key(ks, window, cx));
    }
    let key_ctx = key_dispatch_context(&window.context_stack(), cx);
    let alt_letter = m.alt && !m.control && !m.platform && !m.shift && ks.key.chars().count() == 1;
    let taken_by_focus = window
        .context_stack()
        .iter()
        .filter_map(|ctx| ctx.get(OWN_ALT_LETTERS_CONTEXT))
        .any(|letters| letters.contains(&ks.key));
    if alt_letter && !taken_by_focus && resolve(ks, key_ctx, cx).is_none() {
        let ch = ks.key.chars().next().unwrap_or_default();
        return bar.update(cx, |bar, cx| bar.activate_mnemonic(ch, cx));
    }
    let bare_f10 = ks.key == "f10" && !m.modified();
    if bare_f10 && resolve(ks, key_ctx, cx).is_none() {
        bar.update(cx, |bar, cx| bar.toggle_keyboard_focus(cx));
        return true;
    }
    false
}

fn play_pause_from_any_panel(
    ks: &Keystroke,
    key_ctx: KeyDispatchContext,
    window: &Window,
    cx: &App,
) -> Option<String> {
    let keyboard_on_control = window
        .focused(cx)
        .is_some_and(|focus| tab_focused(&focus, window, cx));
    let in_dialog = dialog_host_for(window.window_handle().window_id(), cx)
        .is_some_and(|dialogs| dialogs.read(cx).is_modal_open());
    if key_ctx.in_text_field || keyboard_on_control || in_dialog {
        return None;
    }
    let in_video = KeyDispatchContext {
        scope: HotkeyWindow::Video,
        ..key_ctx
    };
    resolve(ks, in_video, cx).filter(|id| id == PLAY_PAUSE_COMMAND)
}

fn shortcut_command(event: &KeyDownEvent, window: &Window, cx: &App) -> Option<String> {
    if records_keys(window) {
        return None;
    }
    let key_ctx = key_dispatch_context(&window.context_stack(), cx);
    let action = resolve(&event.keystroke, key_ctx, cx)
        .or_else(|| play_pause_from_any_panel(&event.keystroke, key_ctx, window, cx))?;
    handled_command(&action, cx)
}

fn shortcut_command_in(
    key_ctx: KeyDispatchContext,
    event: &KeyDownEvent,
    cx: &App,
) -> Option<String> {
    handled_command(&resolve(&event.keystroke, key_ctx, cx)?, cx)
}

fn handled_command(action: &str, cx: &App) -> Option<String> {
    let id = command_id_of(action);
    if id == FULLSCREEN_BAR_COMMAND {
        return None;
    }
    cx.try_global::<CommandRegistry>()?
        .has_handler(id)
        .then(|| id.to_owned())
}

fn dispatch_shortcut(event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
    if !records_keys(window)
        && key_dispatch_context(&window.context_stack(), cx).scope == HotkeyWindow::Editor
        && run_timing_key(HotkeyWindow::Editor, event, window, cx)
    {
        return true;
    }
    let Some(id) = shortcut_command(event, window, cx) else {
        return false;
    };
    if CommandRegistry::dispatch_global(&id, &Value::Null, Some(window), cx).is_ok() {
        note_command_use(&id, CommandVia::Key, cx);
    }
    true
}

/// Runs a shortcut that works everywhere, for a pop-up over a panel whose own shortcuts must wait.
pub fn dispatch_global_shortcut(event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
    let everywhere = KeyDispatchContext::from_preferences(HotkeyWindow::Global, false, cx);
    let Some(id) = shortcut_command_in(everywhere, event, cx) else {
        return false;
    };
    let _ = CommandRegistry::dispatch_global(&id, &Value::Null, Some(window), cx);
    true
}

/// Runs a shortcut pressed in a floated panel's window in the main window it belongs to.
pub fn dispatch_floating_shortcut(
    event: &KeyDownEvent,
    main_window: AnyWindowHandle,
    floating_window: &Window,
    cx: &mut App,
) -> bool {
    let Some(id) = shortcut_command(event, floating_window, cx) else {
        return false;
    };
    main_window
        .update(cx, |_, window, cx| {
            let _ = CommandRegistry::dispatch_global(&id, &Value::Null, Some(window), cx);
        })
        .is_ok()
}

fn show_mnemonics(event: &ModifiersChangedEvent, window: &mut Window, cx: &mut App) {
    let m = event.modifiers;
    let only_alt = m.alt && !m.control && !m.shift && !m.platform && !m.function;
    if let Some(bar) = menu_bar_for(window.window_handle().window_id(), cx) {
        bar.update(cx, |bar, cx| bar.alt_changed(only_alt, cx));
    }
}

/// Moves the focus for a plain Tab or Shift+Tab, as Qt's controls do; `false` for any other key.
pub fn move_focus_by_tab(event: &KeyDownEvent, window: &mut Window, cx: &mut App) -> bool {
    let m = event.keystroke.modifiers;
    if event.keystroke.key != "tab"
        || m.control
        || m.alt
        || m.platform
        || m.function
        || records_keys(window)
    {
        return false;
    }
    if m.shift {
        window.focus_prev(cx);
    } else {
        window.focus_next(cx);
    }
    mark_focused_as_tab(window, cx);
    true
}

/// Dispatches keymap shortcuts the focused panel left unhandled, once, moves the focus for a Tab
/// or Shift+Tab that nothing else took, and underlines menu bar mnemonics while Alt is held. Menu
/// navigation, Alt+mnemonic, F10 and an Alt tap are taken before key bindings by an interceptor
/// the menu hosts install.
pub fn route_shell_keys<E: InteractiveElement>(element: E) -> E {
    element
        .capture_any_mouse_down(|_, window, cx| {
            let before = window.focused(cx);
            window.defer(cx, move |window, cx| {
                if window.focused(cx) != before {
                    note_used_text_field(window, cx);
                }
            });
        })
        .on_key_down(|event, window, cx| {
            if dispatch_shortcut(event, window, cx) || move_focus_by_tab(event, window, cx) {
                cx.stop_propagation();
            }
        })
        .on_modifiers_changed(show_mnemonics)
}

/// Gives `fallback` the focus while the window is active and no drawn element has it. Without a
/// focused element GPUI sends keys to the window's root only, so [`route_shell_keys`] would get
/// none. `fallback` must be tracked by an element inside the routed one.
pub fn keep_shell_keys_reachable<T: 'static>(
    fallback: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<T>,
) -> Subscription {
    let after_loss = fallback.clone();
    let focus_lost = cx.on_focus_lost(window, move |_, window, cx| {
        if window.is_window_active() {
            window.focus(&after_loss, cx);
        } else {
            window.blur(cx);
        }
        window.defer(cx, |window, _| window.refresh());
    });
    focus_if_none(fallback, window, cx);
    let fallback = fallback.clone();
    let activation = cx.observe_window_activation(window, move |_, window, cx| {
        if !window.is_window_active() {
            if fallback.is_focused(window) {
                window.blur(cx);
            }
            return;
        }
        focus_if_none(&fallback, window, cx);
    });
    Subscription::join(focus_lost, activation)
}

fn focus_if_none(fallback: &FocusHandle, window: &mut Window, cx: &mut App) {
    let fallback = fallback.clone();
    window.defer(cx, move |window, cx| {
        if window.is_window_active() && window.focused(cx).is_none() {
            window.focus(&fallback, cx);
        }
    });
}
