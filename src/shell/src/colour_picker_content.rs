use gpui::{
    Context, Entity, FocusHandle, Focusable, IntoElement, Render, Subscription, Window, div,
    prelude::*,
};

use crate::colour_popover::ColourPopover;

/// The inside of [`ColourPopover`], without a frame or padding. It owns the text fields, so create
/// it in the window that shows it; the colour itself stays in `picker`.
pub struct ColourPickerContent {
    picker: Entity<ColourPopover>,
    focus: FocusHandle,
    _picker_sub: Subscription,
}

impl ColourPickerContent {
    pub fn new(
        picker: Entity<ColourPopover>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let content = cx.weak_entity();
        picker.update(cx, |picker, _| picker.set_content(content));
        let sub = cx.observe(&picker, |_, _, cx| cx.notify());
        Self {
            picker,
            focus: cx.focus_handle(),
            _picker_sub: sub,
        }
    }

    /// Takes any half-typed field, then keeps the colour, as Enter and a click outside do.
    pub fn accept(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        self.picker.update(cx, |picker, cx| picker.accept(cx));
    }
}

impl Focusable for ColourPickerContent {
    fn focus_handle(&self, _: &gpui::App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ColourPickerContent {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().track_focus(&self.focus)
    }
}
