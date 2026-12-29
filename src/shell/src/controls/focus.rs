use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    App, ClickEvent, Div, ElementId, Entity, FocusHandle, Global, InteractiveElement, KeyBinding,
    KeyDownEvent, KeyUpEvent, KeyboardButton, KeyboardClickEvent, SharedString, Stateful,
    StatefulInteractiveElement as _, Subscription, WeakFocusHandle, Window, WindowId, accesskit,
    actions, div,
};

actions!(hikari_controls, [FocusNext, FocusPrevious]);

pub struct ControlKeysBound;

impl gpui::Global for ControlKeysBound {}

/// Key context of a surface whose controls Tab and Shift+Tab walk through, as in a Qt dialog.
pub const CONTROL_SCOPE_CONTEXT: &str = "HikariControlScope";

pub fn bind_control_keys(cx: &mut App) {
    let scope = Some(CONTROL_SCOPE_CONTEXT);
    cx.bind_keys([
        KeyBinding::new("tab", FocusNext, scope),
        KeyBinding::new("shift-tab", FocusPrevious, scope),
    ]);
}

/// Makes `element` a Tab scope: Tab and Shift+Tab move focus between its controls.
pub fn control_scope<E: InteractiveElement>(element: E) -> E {
    element
        .key_context(CONTROL_SCOPE_CONTEXT)
        .on_action(|_: &FocusNext, window, cx| {
            window.focus_next(cx);
            mark_focused_as_tab(window, cx);
        })
        .on_action(|_: &FocusPrevious, window, cx| {
            window.focus_prev(cx);
            mark_focused_as_tab(window, cx);
        })
}

/// The control's own focus handle, or one kept for `id` across frames; a Tab stop either way.
pub fn control_focus(
    id: &ElementId,
    given: Option<FocusHandle>,
    tab_stop: bool,
    window: &mut Window,
    cx: &mut App,
) -> FocusHandle {
    if let Some(handle) = given {
        return handle;
    }
    window
        .use_keyed_state(id.clone(), cx, |_, cx| cx.focus_handle().tab_stop(tab_stop))
        .read(cx)
        .clone()
}

#[derive(Default)]
struct TabFocus {
    handle: Option<FocusHandle>,
    by_key: bool,
    _leave: Option<Subscription>,
}

impl Global for TabFocus {}

/// Qt's `forceActiveFocus(Qt.TabFocusReason)`: focuses `focus` and keeps its ring showing until
/// focus leaves it, as a dialog does for its initial control or default button.
pub fn focus_as_tab(focus: &FocusHandle, window: &mut Window, cx: &mut App) {
    window.focus(focus, cx);
    mark_tab_focus(focus, false, window, cx);
}

/// Gives whatever Tab just focused Qt's Tab focus reason, so its ring shows; call after moving focus by Tab.
pub fn mark_focused_as_tab(window: &mut Window, cx: &mut App) {
    if let Some(focus) = window.focused(cx) {
        mark_tab_focus(&focus, true, window, cx);
    }
}

fn mark_tab_focus(focus: &FocusHandle, by_key: bool, window: &mut Window, cx: &mut App) {
    let leave = window.on_focus_out(focus, cx, |_, _, cx| cx.set_global(TabFocus::default()));
    cx.set_global(TabFocus {
        handle: Some(focus.clone()),
        by_key,
        _leave: Some(leave),
    });
}

/// Qt's `PopupFocusReason`: the focused control gets no ring back when its popup closes.
pub fn forget_tab_focus(cx: &mut App) {
    cx.set_global(TabFocus::default());
}

/// Focused by Tab, Shift+Tab or [`focus_as_tab`]: Qt's `visualFocus`, when a control shows its
/// focus outline.
pub fn tab_focused(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    tab_mark(focus, window, cx).is_some()
}

/// Focused by the Tab or Shift+Tab key itself, not by [`focus_as_tab`]: when qt-final's
/// `SpinBox` rings, since a dialog's initial focus lands on its inner `TextInput`.
pub fn tab_key_focused(focus: &FocusHandle, window: &Window, cx: &App) -> bool {
    tab_mark(focus, window, cx) == Some(true)
}

fn tab_mark(focus: &FocusHandle, window: &Window, cx: &App) -> Option<bool> {
    let tab = cx.try_global::<TabFocus>()?;
    (focus.is_focused(window) && tab.handle.as_ref() == Some(focus)).then_some(tab.by_key)
}

pub(crate) type Activate = Rc<dyn Fn(&mut Window, &mut App)>;

/// Whether Space is held on the control keyed by `key`; read it before drawing the pressed look.
pub(crate) fn space_held(key: &ElementId, window: &mut Window, cx: &mut App) -> Entity<bool> {
    window.use_keyed_state(ElementId::from((key.clone(), "space")), cx, |_, _| false)
}

#[derive(Default)]
struct SpacePress {
    _leave: Option<Subscription>,
}

impl Global for SpacePress {}

fn release_on_focus_out(held: &Entity<bool>, window: &mut Window, cx: &mut App) {
    let Some(focus) = window.focused(cx) else {
        return;
    };
    let held = held.downgrade();
    let leave = window.on_focus_out(&focus, cx, move |_, _, cx| {
        let _ = held.update(cx, |held, cx| {
            *held = false;
            cx.notify();
        });
        cx.set_global(SpacePress::default());
    });
    cx.set_global(SpacePress {
        _leave: Some(leave),
    });
}

fn plain_space(key: &str, modifiers: &gpui::Modifiers) -> bool {
    key == "space" && !modifiers.modified()
}

/// Qt's `AbstractButton` keys: pressed while Space is held, activated on release, and the
/// key goes no further, so a panel's Space hotkey never sees it.
pub(crate) fn space_activates(
    element: Stateful<Div>,
    held: Entity<bool>,
    activate: Activate,
) -> Stateful<Div> {
    let down = held.clone();
    element
        .on_key_down(move |event: &KeyDownEvent, window, cx| {
            if !plain_space(&event.keystroke.key, &event.keystroke.modifiers) {
                return;
            }
            if !event.is_held {
                down.update(cx, |held, cx| {
                    *held = true;
                    cx.notify();
                });
                release_on_focus_out(&down, window, cx);
            }
            cx.stop_propagation();
        })
        .on_key_up(move |event: &KeyUpEvent, window, cx| {
            if event.keystroke.key != "space" || !*held.read(cx) {
                return;
            }
            held.update(cx, |held, cx| {
                *held = false;
                cx.notify();
            });
            activate(window, cx);
            cx.stop_propagation();
        })
}

/// An unstyled radio button for the caller to draw, as qt-final's bare `AbstractButton`s are,
/// with whether its focus outline shows.
pub fn drawn_radio(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    checked: bool,
    on_activate: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, bool) {
    let id = id.into();
    let button = div()
        .id(id.clone())
        .role(accesskit::Role::RadioButton)
        .aria_label(label.into())
        .aria_toggled(if checked {
            accesskit::Toggled::True
        } else {
            accesskit::Toggled::False
        });
    pressable(&id, button, on_activate, window, cx)
}

/// Makes `element` press like qt-final's `AbstractButton`: a Tab stop that the mouse and Space
/// press, while Enter stays with the dialog. The flag says whether to draw its [`focus_outline`].
///
/// [`focus_outline`]: super::focus_outline
pub fn pressable(
    id: &ElementId,
    element: Stateful<Div>,
    on_press: impl Fn(&mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> (Stateful<Div>, bool) {
    let focus = control_focus(id, None, true, window, cx);
    let ring = tab_focused(&focus, window, cx);
    let held = space_held(id, window, cx);
    let on_press: Activate = Rc::new(on_press);
    let on_space = Rc::clone(&on_press);
    let element = space_activates(element.track_focus(&focus), held, on_space).on_click(
        move |event, window, cx| {
            if !is_keyboard_click(event) {
                on_press(window, cx);
            }
        },
    );
    (element, ring)
}

/// gpui's own Space click, which [`space_activates`] replaces.
pub(crate) fn is_space_click(event: &ClickEvent) -> bool {
    matches!(
        event,
        ClickEvent::Keyboard(KeyboardClickEvent {
            button: KeyboardButton::Space,
            ..
        })
    )
}

pub(crate) fn is_keyboard_click(event: &ClickEvent) -> bool {
    matches!(event, ClickEvent::Keyboard(_))
}

#[derive(Default)]
struct FocusedPushButtons(HashMap<WindowId, WeakFocusHandle>);

impl Global for FocusedPushButtons {}

/// Records `focus` as its window's focused push button when it has focus.
pub(crate) fn note_push_button(focus: &FocusHandle, window: &Window, cx: &mut App) {
    if focus.is_focused(window) {
        let buttons = &mut cx.default_global::<FocusedPushButtons>().0;
        buttons.retain(|_, button| button.upgrade().is_some());
        buttons.insert(window.window_handle().window_id(), focus.downgrade());
    }
}

/// Whether a push button has focus, which takes Enter from its dialog's default button as in
/// qt-final's `DialogWindow.enter()`.
pub fn push_button_focused(window: &Window, cx: &App) -> bool {
    let Some(focused) = window.focused(cx) else {
        return false;
    };
    cx.try_global::<FocusedPushButtons>()
        .and_then(|buttons| buttons.0.get(&window.window_handle().window_id()))
        .is_some_and(|button| *button == focused)
}

#[cfg(test)]
mod tests {
    use gpui::{Context, IntoElement, Render, TestAppContext, WindowHandle, div};

    use super::*;

    struct Blank;

    impl Render for Blank {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[gpui::test]
    fn enter_stays_with_a_dialogs_focused_button_while_another_window_redraws(
        cx: &mut TestAppContext,
    ) {
        fn focus_a_button(window: WindowHandle<Blank>, cx: &mut TestAppContext) -> FocusHandle {
            window
                .update(cx, |_, window, cx| {
                    let button = cx.focus_handle();
                    window.focus(&button, cx);
                    note_push_button(&button, window, cx);
                    button
                })
                .unwrap()
        }
        let dialog = cx.add_window(|_, _| Blank);
        let behind = cx.add_window(|_, _| Blank);
        let _cancel = focus_a_button(dialog, cx);
        let _opener = focus_a_button(behind, cx);
        let on_button = dialog
            .update(cx, |_, window, cx| push_button_focused(window, cx))
            .unwrap();
        assert!(on_button);
    }
}
