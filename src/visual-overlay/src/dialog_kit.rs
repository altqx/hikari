use std::cell::RefCell;
use std::collections::HashMap;
use std::hash::Hash;
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Div, ElementId, Entity, EntityId, FocusHandle, Focusable as _,
    SharedString, Stateful, Subscription, Window, WindowId, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState, Textarea, TextareaState};
pub(crate) use hikari_shell::controls::push_button;
use hikari_shell::controls::{
    Button, CheckBox, ComboBox, ControlColours, SpinBox, SpinBoxEvent, TextField, body_text,
    padded_text_area, rgba,
};
use hikari_shell::{
    DialogAction, DialogButton, DialogButtonRole, DialogSpec, DialogWindowHandle, NoticeSeverity,
    TextMenu, WorkspaceHandle, dialog_text_size, show_dialog,
};

use crate::host::editable_session_entity;
use crate::motion_window::tr;
use crate::views::translate;
use crate::widgets::Palette;

pub(crate) type DialogHandle = Rc<RefCell<Option<DialogWindowHandle>>>;

pub(crate) fn accept_dialog(handle: &DialogHandle, cx: &mut App) {
    if let Some(handle) = handle.borrow().clone() {
        handle.accept(cx);
    }
}

pub(crate) fn reject_dialog(handle: &DialogHandle, cx: &mut App) {
    if let Some(handle) = handle.borrow().clone() {
        handle.reject(cx);
    }
}

pub(crate) fn reject_when_session_changes<V: 'static>(
    shell: hikari_settings::WindowId,
    session: EntityId,
    handle: &DialogHandle,
    cx: &mut Context<V>,
) -> Option<Subscription> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let handle = handle.clone();
    Some(cx.observe(&workspace, move |_, _, cx| {
        if editable_session_entity(shell, cx).map(|e| e.entity_id()) != Some(session) {
            reject_dialog(&handle, cx);
        }
    }))
}

pub(crate) fn on_enter<V: 'static>(
    view: &Entity<V>,
    act: fn(&mut V, &mut Context<V>),
) -> Option<DialogAction> {
    let view = view.downgrade();
    Some(Rc::new(move |_, cx| {
        let _ = view.update(cx, act);
    }))
}

pub(crate) fn footer_note(text: impl Into<SharedString>, cx: &App) -> AnyElement {
    div()
        .text_size(dialog_text_size(12.0, cx))
        .text_color(Palette::of(cx).muted)
        .child(text.into())
        .into_any_element()
}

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
        let shown = input.read(cx);
        if !shown.is_composing() && *shown.value() != *text {
            let text = text.to_owned();
            input.update(cx, |input, cx| input.set_value(text, window, cx));
        }
        TextField::new(id, input)
    }
}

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
        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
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

    pub(crate) fn focus_handle(&self, id: &str, cx: &App) -> Option<FocusHandle> {
        Some(self.boxes.get(id)?.spin.focus_handle(cx))
    }

    /// The numbers in the boxes, for a window that is about to use them: Enter reaches the window
    /// before a box reports what was typed in it.
    pub(crate) fn typed(&self, cx: &App) -> Vec<(NumberChanged<V>, i32)> {
        let typed = |number: &NumberBox<V>| {
            let value = number.spin.read(cx).typed_value(cx)?;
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

#[cfg(test)]
mod tests {
    use gpui::{Render, TestAppContext, VisualTestContext};
    use hikari_shell::{
        DialogContent, DialogHost, DialogWindowSpec, I18nEntity, I18nHandle, install_shell_globals,
        open_dialog_window,
    };

    use super::*;

    struct Opener(Entity<DialogHost>);

    impl Render for Opener {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div().size_full().child(self.0.clone())
        }
    }

    struct FramesDialog {
        numbers: NumberBoxes<Self>,
        frames: i32,
        applied: Option<i32>,
    }

    impl FramesDialog {
        fn apply(&mut self, cx: &mut Context<Self>) {
            for (changed, value) in self.numbers.typed(cx) {
                changed(self, value, cx);
            }
            self.applied = Some(self.frames);
        }
    }

    impl Render for FramesDialog {
        fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
            let frames = Number {
                id: "frames",
                name_id: "tracking-frames-to-add",
                value: self.frames,
                enabled: true,
            };
            let changed: NumberChanged<Self> = |dialog, frames, cx| {
                dialog.frames = frames;
                cx.notify();
            };
            self.numbers.show(frames, changed, window, cx)
        }
    }

    impl DialogContent for FramesDialog {}

    #[gpui::test]
    fn enter_in_a_number_box_applies_the_number_just_typed(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
        });
        let opener = cx.add_window(|_, cx| {
            let i18n = cx.global::<I18nHandle>().0.clone();
            Opener(cx.new(|_| DialogHost::new(i18n)))
        });
        cx.run_until_parked();

        let dialog = cx.new(|_| FramesDialog {
            numbers: NumberBoxes::default(),
            frames: 5,
            applied: None,
        });
        let entered = dialog.clone();
        let mut spec = DialogWindowSpec::new("frames", "Frames");
        spec.on_enter = Some(Rc::new(move |_, cx| {
            entered.update(cx, |dialog, cx| dialog.apply(cx));
        }));
        let opened = opener
            .update(cx, |_, window, cx| {
                open_dialog_window(window, cx, dialog.clone(), spec)
            })
            .expect("opener")
            .expect("dialog");
        cx.run_until_parked();

        let window = cx.update(|cx| opened.window(cx)).expect("dialog window");
        let cx = &mut VisualTestContext::from_window(window, cx);
        cx.update(|window, cx| {
            let frames = dialog.read(cx).numbers.focus_handle("frames", cx);
            window.focus(&frames.expect("number box"), cx);
        });
        cx.simulate_keystrokes("ctrl-a");
        cx.simulate_input("20");
        cx.simulate_keystrokes("enter");
        assert_eq!(dialog.read_with(cx, |dialog, _| dialog.applied), Some(20));
    }
}
