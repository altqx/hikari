use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, SharedString, Stateful, Subscription, Window,
    div, prelude::*, px,
};
use hikari_a11y::ControlA11yExt;
use hikari_shell::controls::{Button, SpinBox, SpinBoxEvent};
use hikari_shell::{
    DialogButton, DialogButtonRole, DialogSpec, DialogWindowHandle, NoticeSeverity, show_dialog,
};
use hikari_theme::ThemeMetrics;

use crate::motion_window::tr;
use crate::views::translate;
use crate::widgets::Palette;

pub(crate) type DialogHandle = Rc<RefCell<Option<DialogWindowHandle>>>;

pub(crate) fn push_button(
    id: impl Into<ElementId>,
    text: SharedString,
    primary: bool,
    enabled: bool,
    p: &Palette,
) -> Stateful<Div> {
    let (bg, fg, border) = match (primary, enabled) {
        (_, false) => (p.raised, p.disabled, p.line),
        (true, true) => (p.accent, p.on_accent, p.accent),
        (false, true) => (p.raised, p.text, p.control),
    };
    let hover = p.hover;
    div()
        .id(id)
        .h(px(28.0))
        .min_w(px(80.0))
        .px(px(14.0))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(border)
        .bg(bg)
        .text_color(fg)
        .when(primary, |d| d.font_weight(gpui::FontWeight::SEMIBOLD))
        .when(enabled && !primary, move |d| d.hover(move |s| s.bg(hover)))
        .a11y_button(text.clone())
        .child(text)
}

pub(crate) fn icon_push_button(
    id: impl Into<ElementId>,
    role: &str,
    p: &Palette,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let hover = p.hover;
    div()
        .id(id)
        .h(px(22.0))
        .w(px(38.0))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(p.control)
        .bg(p.raised)
        .hover(move |s| s.bg(hover))
        .children(crate::widgets::icon(role, 16.0, p.roles.text(), window, cx))
}

pub(crate) fn check_box(
    id: impl Into<ElementId>,
    text: SharedString,
    checked: bool,
    p: &Palette,
) -> Stateful<Div> {
    let mut mark = div()
        .w(px(16.0))
        .h(px(16.0))
        .rounded(px(3.0))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .text_size(px(12.0))
        .border_color(if checked { p.accent } else { p.control })
        .bg(if checked { p.accent } else { p.field });
    if checked {
        mark = mark.text_color(p.on_accent).child("✓");
    }
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .cursor_pointer()
        .a11y_checkbox(text.clone(), checked)
        .child(mark)
        .child(text)
}

pub(crate) fn combo_box(
    id: impl Into<ElementId>,
    text: SharedString,
    width: f32,
    open: bool,
    p: &Palette,
) -> Stateful<Div> {
    div()
        .id(id)
        .h(px(24.0))
        .w(px(width))
        .pl(px(8.0))
        .pr(px(6.0))
        .flex()
        .flex_row()
        .items_center()
        .rounded(px(ThemeMetrics::RADIUS))
        .border_1()
        .border_color(if open { p.accent } else { p.control })
        .bg(p.field)
        .cursor_pointer()
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(text),
        )
        .child(crate::widgets::chevron(p.text))
}

type NumberChanged<V> = fn(&mut V, i32, &mut Context<V>);

struct NumberBox<V> {
    spin: Entity<SpinBox>,
    changed: NumberChanged<V>,
    _changes: Subscription,
}

/// The editable number boxes of the window `V`. The window limits what is typed in `changed`.
pub(crate) struct NumberBoxes<V>(HashMap<&'static str, NumberBox<V>>);

impl<V> Default for NumberBoxes<V> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

pub(crate) struct Number {
    pub(crate) id: &'static str,
    pub(crate) name_id: &'static str,
    pub(crate) value: i32,
    pub(crate) enabled: bool,
}

impl<V: 'static> NumberBoxes<V> {
    pub(crate) fn show(
        &mut self,
        number: Number,
        changed: NumberChanged<V>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Div {
        let value = i64::from(number.value);
        let shown = self.0.entry(number.id).or_insert_with(|| {
            let label = translate(cx, number.name_id);
            let spin = cx.new(|cx| {
                let mut spin = SpinBox::new(value, 0, i64::from(i32::MAX), window, cx);
                spin.set_aria_label(label, cx);
                spin
            });
            let changes = cx.subscribe(&spin, move |this, _, event: &SpinBoxEvent, cx| {
                let SpinBoxEvent::Changed(value) = event;
                if let Ok(value) = i32::try_from(*value) {
                    changed(this, value, cx);
                }
            });
            NumberBox {
                spin,
                changed,
                _changes: changes,
            }
        });
        sync_spin(&shown.spin, value, number.enabled, window, cx);
        div().w(px(96.0)).flex_none().child(shown.spin.clone())
    }

    /// The numbers typed but not confirmed yet, for a window that is about to use them.
    pub(crate) fn typed(&self, cx: &App) -> Vec<(NumberChanged<V>, i32)> {
        let typed = |number: &NumberBox<V>| {
            let spin = number.spin.read(cx);
            let value = spin
                .typed_value(cx)
                .filter(|&typed| typed != spin.value())?;
            Some((number.changed, i32::try_from(value).ok()?))
        };
        self.0.values().filter_map(typed).collect()
    }
}

pub(crate) fn sync_spin(
    spin: &Entity<SpinBox>,
    value: i64,
    enabled: bool,
    window: &mut Window,
    cx: &mut App,
) {
    spin.update(cx, |spin, cx| {
        spin.set_disabled(!enabled, cx);
        if spin.value() != value {
            spin.set_value_quiet(value, window, cx);
        }
    });
}

pub(crate) fn question_button(
    id: &'static str,
    label: &'static str,
    role: DialogButtonRole,
) -> DialogButton {
    DialogButton {
        id: id.into(),
        label_ftl: label.into(),
        role,
    }
}

/// Asks the warning `spec`, whose last button refuses, as Escape does. Returns whether it was shown.
pub(crate) fn ask<V: 'static>(
    spec: DialogSpec,
    window: &mut Window,
    cx: &mut Context<V>,
    answered: impl FnOnce(&mut V, bool, &mut Window, &mut Context<V>) + 'static,
) -> bool {
    let refusal = spec.buttons.last().map(|button| button.id.to_string());
    let (view, host) = (cx.weak_entity(), window.window_handle());
    let spec = spec
        .severity(NoticeSeverity::Warning)
        .on_close(move |answer, cx| {
            let accepted = answer.is_some_and(|answer| Some(answer) != refusal.as_deref());
            cx.defer(move |cx| {
                let _ = host.update(cx, |_, window, cx| {
                    view.update(cx, |view, cx| {
                        answered(view, accepted, window, cx);
                        cx.notify();
                    })
                });
            });
        });
    show_dialog(window, cx, spec)
}

/// qt-final `EditionUndoRedo`: `undo` and `redo` name the steps, or are `None` when there is none.
pub(crate) fn history_buttons<V: 'static>(
    id: &'static str,
    undo: Option<SharedString>,
    redo: Option<SharedString>,
    on_undo: fn(&mut V, &mut Context<V>),
    on_redo: fn(&mut V, &mut Context<V>),
    cx: &Context<V>,
) -> Vec<AnyElement> {
    let button =
        |icon: &str, label, tip, step: Option<SharedString>, act: fn(&mut V, &mut Context<V>)| {
            let button = Button::new(
                SharedString::from(format!("{id}-{icon}")),
                translate(cx, label),
            )
            .icon(icon.to_owned())
            .min_width(0.0)
            .disabled(step.is_none())
            .on_click(cx.listener(move |view, _, _, cx| act(view, cx)));
            match step {
                Some(step) => button.tooltip(tr(cx, tip, None, &[("arg1", step.to_string())])),
                None => button,
            }
            .into_any_element()
        };
    vec![
        button(
            "undo",
            "visual-tools-undo-cab41851",
            "visual-tools-undo-b8788a30",
            undo,
            on_undo,
        ),
        button(
            "redo",
            "visual-tools-redo-f18ba330",
            "visual-tools-redo-35cf688a",
            redo,
            on_redo,
        ),
    ]
}
