use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, Focusable as _, SharedString, Stateful,
    Subscription, Window, WindowId, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, SpinBox, SpinBoxEvent, TextField, body_text,
    padded_text_area, rgba,
};
use hikari_shell::{
    DialogButton, DialogButtonRole, DialogSpec, DialogWindowHandle, NoticeSeverity, TextMenu,
    show_dialog,
};

use crate::motion_window::tr;
use crate::views::translate;

pub(crate) type DialogHandle = Rc<RefCell<Option<DialogWindowHandle>>>;

pub(crate) fn push_button(
    id: impl Into<ElementId>,
    text: SharedString,
    primary: bool,
    enabled: bool,
) -> Button {
    let button = Button::new(id, text).disabled(!enabled);
    if primary { button.primary() } else { button }
}

/// qt-final's `IconButton`: `name` is its tooltip and what a screen reader says.
pub(crate) fn icon_push_button(id: impl Into<ElementId>, role: &str, name: SharedString) -> Button {
    Button::new(id, "").icon(role.to_owned()).tooltip(name)
}

pub(crate) fn check_box<V: 'static>(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    checked: bool,
    cx: &Context<V>,
    flip: impl Fn(&mut V, &mut Context<V>) + 'static,
) -> CheckBox {
    CheckBox::new(id, text)
        .checked(checked)
        .on_toggle(flipping(cx, flip))
}

pub(crate) fn flipping<V, F>(
    cx: &Context<V>,
    flip: F,
) -> impl Fn(bool, &mut Window, &mut App) + use<V, F>
where
    V: 'static,
    F: Fn(&mut V, &mut Context<V>) + 'static,
{
    let view = cx.weak_entity();
    move |_, _, cx| {
        let _ = view.update(cx, |view, cx| flip(view, cx));
    }
}

pub(crate) struct Choices {
    pub(crate) id: &'static str,
    pub(crate) name: SharedString,
    pub(crate) items: Vec<SharedString>,
    pub(crate) current: usize,
    pub(crate) width: f32,
}

pub(crate) fn combo_box<V: 'static>(
    choices: Choices,
    cx: &Context<V>,
    choose: impl Fn(&mut V, usize, &mut Context<V>) + 'static,
) -> Div {
    let view = cx.weak_entity();
    let combo = ComboBox::new(choices.id, choices.items, Some(choices.current))
        .aria_label(choices.name)
        .min_width(choices.width)
        .on_select(move |index, _, cx| {
            let _ = view.update(cx, |view, cx| choose(view, index, cx));
        });
    div().w(px(choices.width)).flex_none().child(combo)
}

/// GPUI tells an input about focus only in the window that made it, and a dialog's first drawing
/// is in its opener, which measures it.
#[derive(Default)]
pub(crate) struct InputsHome(Option<WindowId>);

impl InputsHome {
    /// Whether the inputs have to be made for `window`: they were made for another one, or not yet.
    pub(crate) fn moves_to(&mut self, window: &Window) -> bool {
        let here = window.window_handle().window_id();
        self.0.replace(here) != Some(here)
    }
}

type TextChanged<K, V> = fn(&mut V, K, String, &mut Context<V>);

/// The text fields of the window `V`. What is typed goes to `changed`.
pub(crate) struct TextBoxes<K, V> {
    home: InputsHome,
    boxes: HashMap<K, (Entity<InputState>, Subscription)>,
    changed: TextChanged<K, V>,
}

impl<K: Copy + Eq + Hash + 'static, V: 'static> TextBoxes<K, V> {
    pub(crate) fn new(changed: TextChanged<K, V>) -> Self {
        Self {
            home: InputsHome::default(),
            boxes: HashMap::new(),
            changed,
        }
    }

    pub(crate) fn show(
        &mut self,
        key: K,
        id: impl Into<ElementId>,
        text: &str,
        placeholder: SharedString,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> TextField {
        if self.home.moves_to(window) {
            self.boxes.clear();
        }
        let changed = self.changed;
        let (input, _) = self.boxes.entry(key).or_insert_with(|| {
            let input = cx.new(|cx| InputState::new(window, cx).placeholder(placeholder));
            let edits = cx.subscribe(&input, move |view, input, event: &InputEvent, cx| {
                if matches!(event, InputEvent::Change) {
                    let text = input.read(cx).value().to_string();
                    changed(view, key, text, cx);
                }
            });
            (input, edits)
        });
        if *input.read(cx).value() != *text {
            let text = text.to_owned();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        TextField::new(id, input)
    }
}

/// Where data is pasted or typed as many lines of plain text.
pub(crate) fn data_area(
    id: impl Into<ElementId>,
    state: &Entity<TextareaState>,
    name: SharedString,
    height: f32,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let colours = ControlColours::active(cx);
    let menu = TextMenu::new(state, window, cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let input = padded_text_area(Textarea::new(state))
        .appearance(false)
        .bordered(false)
        .selection_colors(rgba(colours.accent), rgba(colours.on_accent))
        .text_size(body_text(cx))
        .text_color(rgba(colours.text))
        .font_family("monospace")
        .aria_label(name)
        .h_full();
    let frame = div()
        .h(px(height))
        .w_full()
        .bg(rgba(colours.field))
        .border_1()
        .border_color(rgba(if focused { colours.focus } else { colours.line }))
        .child(input);
    menu.attach(frame, cx).id(id)
}

type NumberChanged<V> = fn(&mut V, i32, &mut Context<V>);

struct NumberBox<V> {
    spin: Entity<SpinBox>,
    changed: NumberChanged<V>,
    _changes: Subscription,
}

/// The editable number boxes of the window `V`. The window limits what is typed in `changed`.
pub(crate) struct NumberBoxes<V> {
    home: InputsHome,
    boxes: HashMap<&'static str, NumberBox<V>>,
}

impl<V> Default for NumberBoxes<V> {
    fn default() -> Self {
        Self {
            home: InputsHome::default(),
            boxes: HashMap::new(),
        }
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
        if self.home.moves_to(window) {
            self.boxes.clear();
        }
        let value = i64::from(number.value);
        let shown = self.boxes.entry(number.id).or_insert_with(|| {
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
        self.boxes.values().filter_map(typed).collect()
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

type HistoryStep<V> = fn(&mut V, &mut Window, &mut Context<V>);

/// qt-final `EditionUndoRedo`: `undo` and `redo` name the steps, or are `None` when there is none.
pub(crate) fn history_buttons<V: 'static>(
    id: &'static str,
    undo: Option<SharedString>,
    redo: Option<SharedString>,
    on_undo: HistoryStep<V>,
    on_redo: HistoryStep<V>,
    cx: &Context<V>,
) -> Vec<AnyElement> {
    let button = |icon: &str, label, tip, step: Option<SharedString>, act: HistoryStep<V>| {
        let button = Button::new(
            SharedString::from(format!("{id}-{icon}")),
            translate(cx, label),
        )
        .icon(icon.to_owned())
        .min_width(0.0)
        .disabled(step.is_none())
        .on_click(cx.listener(move |view, _, window, cx| act(view, window, cx)));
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
