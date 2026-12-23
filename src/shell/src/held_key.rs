use gpui::{Context, FocusHandle, Keystroke, Modifiers, Subscription, Window};

/// A key that does something until it is let go.
pub struct HeldKey {
    key: String,
    modifiers: Modifiers,
}

impl HeldKey {
    pub fn new(keystroke: &Keystroke, window: &Window) -> Self {
        Self {
            key: keystroke.key.clone(),
            modifiers: window.modifiers(),
        }
    }

    /// Whether letting go of `keystroke` ends this one. The same key has another name once Shift
    /// changes, so any key ends it when the modifiers aren't the same any more.
    pub fn ends_with(&self, keystroke: &Keystroke, window: &Window) -> bool {
        self.key == keystroke.key || self.modifiers != window.modifiers()
    }
}

/// Runs `f` when the keyboard has left `focus`. gpui reports that while it draws and drops the
/// redraws asked for then, so `f` runs right after.
pub fn after_blur<T: 'static>(
    focus: &FocusHandle,
    window: &mut Window,
    cx: &mut Context<T>,
    f: impl Fn(&mut T, &mut Context<T>) + Copy + 'static,
) -> Subscription {
    cx.on_blur(focus, window, move |_, window, cx| {
        cx.defer_in(window, move |this, _, cx| f(this, cx));
    })
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use gpui::{IntoElement, Render, TestAppContext, div, prelude::*};

    use super::*;

    struct Field {
        focus: FocusHandle,
        left: bool,
        _blur: Subscription,
    }

    impl Render for Field {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().track_focus(&self.focus)
        }
    }

    #[gpui::test]
    fn a_change_made_when_the_keyboard_leaves_reaches_its_observers(cx: &mut TestAppContext) {
        let (field, vcx) = cx.add_window_view(|window, cx| {
            let focus = cx.focus_handle();
            Field {
                _blur: after_blur(&focus, window, cx, |this: &mut Field, cx| {
                    this.left = true;
                    cx.notify();
                }),
                focus,
                left: false,
            }
        });
        let seen = Rc::new(Cell::new(false));
        let observed = Rc::clone(&seen);
        vcx.update(|_, cx| {
            cx.observe(&field, move |field, cx| observed.set(field.read(cx).left))
                .detach();
        });
        field.update_in(vcx, |field, window, cx| {
            window.activate_window();
            window.focus(&field.focus, cx);
        });
        vcx.run_until_parked();
        vcx.update(|window, cx| window.blur(cx));
        vcx.run_until_parked();
        assert!(seen.get());
    }
}
