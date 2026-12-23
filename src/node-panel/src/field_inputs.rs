use std::collections::HashMap;
use std::hash::Hash;

use gpui::{
    App, Context, Div, Entity, FocusHandle, Focusable as _, Global, KeyBinding, SharedString,
    Subscription, Window, actions, div, prelude::*,
};
use gpui_component::input::{
    Enter, Escape, IndentInline, InputEvent, InputState, MoveDown, MoveUp, OutdentInline,
    TextareaState,
};
use hikari_theme::ui_font::{TypeRole, UiFont};

actions!(
    node_value_field,
    [StepUp, StepUpFine, StepDown, StepDownFine, CancelTyping]
);

/// Key context around the text of a number field, where Up and Down step the value.
pub(crate) const VALUE_FIELD_CONTEXT: &str = "NodeValueField";

struct ValueFieldKeys;

impl Global for ValueFieldKeys {}

pub(crate) fn bind_value_field_keys(cx: &mut App) {
    if cx.has_global::<ValueFieldKeys>() {
        return;
    }
    cx.set_global(ValueFieldKeys);
    let text = Some("NodeValueField > Input");
    cx.bind_keys([
        KeyBinding::new("up", StepUp, text),
        KeyBinding::new("shift-up", StepUpFine, text),
        KeyBinding::new("down", StepDown, text),
        KeyBinding::new("shift-down", StepDownFine, text),
        KeyBinding::new("escape", CancelTyping, text),
    ]);
}

/// The family and size qt-final's Node effects panels give a value.
pub(crate) fn value_font(mono: bool, cx: &App) -> (SharedString, f32) {
    let ui = UiFont::current(cx);
    let size = f32::from(ui.role_size(TypeRole::SMALL));
    (if mono { ui.mono_family } else { ui.family }, size)
}

/// A key with a meaning of its own in a search or rename field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FieldKey {
    Up,
    Down,
    Accept { shift: bool },
    Cancel,
    Tab { back: bool },
}

/// Gives `field`'s [`FieldKey`]s to `on_key` first; those it returns `false` for go to the text.
pub(crate) fn with_field_keys<V: 'static>(
    field: impl IntoElement,
    on_key: fn(&mut V, FieldKey, &mut Window, &mut Context<V>) -> bool,
    cx: &Context<V>,
) -> Div {
    let key = move |view: &mut V, key: FieldKey, window: &mut Window, cx: &mut Context<V>| {
        if on_key(view, key, window, cx) {
            cx.stop_propagation();
            cx.notify();
        }
    };
    div()
        .w_full()
        .occlude()
        .capture_action(cx.listener(move |v, _: &MoveUp, w, cx| key(v, FieldKey::Up, w, cx)))
        .capture_action(cx.listener(move |v, _: &MoveDown, w, cx| key(v, FieldKey::Down, w, cx)))
        .capture_action(cx.listener(move |v, enter: &Enter, w, cx| {
            key(v, FieldKey::Accept { shift: enter.shift }, w, cx);
        }))
        .capture_action(cx.listener(move |v, _: &Escape, w, cx| key(v, FieldKey::Cancel, w, cx)))
        .capture_action(cx.listener(move |v, _: &IndentInline, w, cx| {
            key(v, FieldKey::Tab { back: false }, w, cx);
        }))
        .capture_action(cx.listener(move |v, _: &OutdentInline, w, cx| {
            key(v, FieldKey::Tab { back: true }, w, cx);
        }))
        .child(field)
}

/// A number that can be dragged, stepped or typed, as qt-final's `ScrubField` holds it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Scrub {
    pub value: f64,
    pub blank: bool,
    pub min: Option<f64>,
    pub max: Option<f64>,
    pub step: f64,
    pub fine: f64,
    pub decimals: usize,
}

impl Scrub {
    pub fn clamped(&self, v: f64) -> f64 {
        let v = self.min.map_or(v, |m| v.max(m));
        self.max.map_or(v, |m| v.min(m))
    }

    pub fn rounded(&self, v: f64) -> f64 {
        let p = 10f64.powi(self.decimals as i32);
        (v * p).round() / p
    }

    /// The text to edit: empty while there is no value to start from.
    pub fn shown(&self) -> String {
        if self.blank {
            return String::new();
        }
        let s = format!("{:.*}", self.decimals, self.rounded(self.value));
        if s.contains('.') {
            s.trim_end_matches('0').trim_end_matches('.').to_owned()
        } else {
            s
        }
    }

    /// The value `count` steps from here, or `None` when that is the one it has.
    pub fn stepped(&self, count: f64, fine: bool) -> Option<f64> {
        let base = if self.blank {
            self.min.unwrap_or(0.0)
        } else {
            self.value
        };
        let next =
            self.rounded(self.clamped(base + count * if fine { self.fine } else { self.step }));
        (next != self.value || self.blank).then_some(next)
    }
}

#[derive(Clone)]
enum FieldState {
    Line(Entity<InputState>),
    Code(Entity<TextareaState>),
}

/// A text field on screen, and the text it last took over from its view.
struct FieldInput {
    state: FieldState,
    shown: Option<String>,
    retyped: bool,
    scrub: Option<Scrub>,
    drawn: bool,
    _events: Subscription,
}

impl FieldInput {
    fn text(&self, cx: &App) -> String {
        match &self.state {
            FieldState::Line(state) => state.read(cx).value().to_string(),
            FieldState::Code(state) => state.read(cx).value().to_string(),
        }
    }

    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match &self.state {
            FieldState::Line(state) => state.read(cx).focus_handle(cx),
            FieldState::Code(state) => state.read(cx).focus_handle(cx),
        }
    }

    fn focused(&self, window: &Window, cx: &App) -> bool {
        self.focus_handle(cx).is_focused(window)
    }

    fn set_text(&self, text: String, window: &mut Window, cx: &mut App) {
        match &self.state {
            FieldState::Line(state) => state.update(cx, |s, cx| s.set_value(text, window, cx)),
            FieldState::Code(state) => state.update(cx, |s, cx| s.set_value(text, window, cx)),
        }
    }

    fn set_placeholder(&self, text: &str, window: &mut Window, cx: &mut App) {
        let text = text.to_owned();
        match &self.state {
            FieldState::Line(state) => {
                if state.read(cx).presentation().placeholder().as_ref() != text {
                    state.update(cx, |s, cx| s.set_placeholder(text, window, cx));
                }
            }
            FieldState::Code(state) => {
                if state.read(cx).presentation().placeholder().as_ref() != text {
                    state.update(cx, |s, cx| s.set_placeholder(text, window, cx));
                }
            }
        }
    }

    /// Takes over the view's text when that has changed, as a QML binding does.
    fn follow(
        &mut self,
        shown: String,
        placeholder: &str,
        scrub: Option<Scrub>,
        window: &mut Window,
        cx: &mut App,
    ) {
        self.drawn = true;
        self.scrub = scrub;
        if self.shown.as_ref() != Some(&shown) {
            self.retyped = false;
            if self.text(cx) != shown {
                self.set_text(shown.clone(), window, cx);
            }
            self.shown = Some(shown);
        }
        let editing_number = scrub.is_some() && self.focused(window, cx);
        self.set_placeholder(if editing_number { "" } else { placeholder }, window, cx);
    }
}

/// What a field shows while nobody types in it.
#[derive(Default)]
pub(crate) struct FieldText {
    pub text: String,
    pub placeholder: String,
    pub scrub: Option<Scrub>,
}

/// Moves the focus from `left` to `home`, unless something else takes it first. gpui allows one
/// focused element in a frame, so a view must not move the focus while it draws.
pub(crate) fn focus_after_frame(
    home: &FocusHandle,
    left: FocusHandle,
    window: &Window,
    cx: &mut App,
) {
    let home = home.clone();
    window.defer(cx, move |window, cx| {
        if window.focused(cx).is_none_or(|now| now == left) {
            window.focus(&home, cx);
        }
    });
}

type FieldEvent<V, K> = fn(&mut V, &K, &InputEvent, &mut Window, &mut Context<V>);

/// The text fields a view shows, by what each one edits.
pub(crate) struct FieldInputs<K>(HashMap<K, FieldInput>);

impl<K> Default for FieldInputs<K> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

impl<K: Clone + Eq + Hash + 'static> FieldInputs<K> {
    /// The one-line field for `key`, showing `text`, or `scrub`'s value.
    pub fn line<V: 'static>(
        &mut self,
        key: &K,
        FieldText {
            text,
            placeholder,
            scrub,
        }: FieldText,
        on_event: FieldEvent<V, K>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Entity<InputState> {
        let shown = scrub.map_or(text, |scrub| scrub.shown());
        if let Some(field) = self.0.get_mut(key)
            && let FieldState::Line(state) = field.state.clone()
        {
            field.follow(shown, &placeholder, scrub, window, cx);
            return state;
        }
        let state = cx.new(|cx| {
            InputState::new(window, cx)
                .context_menu(false)
                .default_value(shown.clone())
                .placeholder(placeholder)
        });
        let events = cx.subscribe_in(&state, window, {
            let key = key.clone();
            move |view, _, event: &InputEvent, window, cx| on_event(view, &key, event, window, cx)
        });
        self.keep(key, FieldState::Line(state.clone()), shown, scrub, events);
        state
    }

    /// Like [`Self::line`], for a field that takes the keys as it appears, with its text selected
    /// when `select` is set.
    pub fn opened<V: 'static>(
        &mut self,
        key: &K,
        text: FieldText,
        select: bool,
        on_event: FieldEvent<V, K>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Entity<InputState> {
        let opens = !self.0.contains_key(key);
        let state = self.line(key, text, on_event, window, cx);
        if opens {
            let opened = state.clone();
            window.defer(cx, move |window, cx| {
                opened.update(cx, |state, cx| {
                    state.focus(window, cx);
                    if select {
                        state.select_all(window, cx);
                    } else {
                        let end = state.value().len();
                        state.set_selections(vec![(end..end, false)], cx);
                    }
                });
            });
        }
        state
    }

    /// The field for `key` with several lines that don't wrap.
    pub fn code<V: 'static>(
        &mut self,
        key: &K,
        FieldText {
            text, placeholder, ..
        }: FieldText,
        on_event: FieldEvent<V, K>,
        window: &mut Window,
        cx: &mut Context<V>,
    ) -> Entity<TextareaState> {
        if let Some(field) = self.0.get_mut(key)
            && let FieldState::Code(state) = field.state.clone()
        {
            field.follow(text, &placeholder, None, window, cx);
            return state;
        }
        let state = cx.new(|cx| {
            TextareaState::new(window, cx)
                .soft_wrap(false)
                .default_value(text.clone())
                .placeholder(placeholder)
        });
        let events = cx.subscribe_in(&state, window, {
            let key = key.clone();
            move |view, _, event: &InputEvent, window, cx| on_event(view, &key, event, window, cx)
        });
        self.keep(key, FieldState::Code(state.clone()), text, None, events);
        state
    }

    fn keep(
        &mut self,
        key: &K,
        state: FieldState,
        shown: String,
        scrub: Option<Scrub>,
        events: Subscription,
    ) {
        self.0.insert(
            key.clone(),
            FieldInput {
                state,
                shown: Some(shown),
                retyped: false,
                scrub,
                drawn: true,
                _events: events,
            },
        );
    }

    /// Drops the fields that weren't asked for since the last call. `home` takes the keys of one
    /// that had them.
    pub fn drop_undrawn(&mut self, home: &FocusHandle, window: &mut Window, cx: &mut App) {
        let mut left = None;
        self.0.retain(|_, field| {
            let drawn = std::mem::take(&mut field.drawn);
            if !drawn && field.focused(window, cx) {
                left = Some(field.focus_handle(cx));
            }
            drawn
        });
        if let Some(left) = left {
            focus_after_frame(home, left, window, cx);
        }
    }

    /// Every field takes the view's text again, whatever was typed.
    pub fn restart(&mut self) {
        for field in self.0.values_mut() {
            field.shown = None;
            field.retyped = false;
        }
    }

    pub fn typing(&self, window: &Window, cx: &App) -> bool {
        self.0.values().any(|field| field.focused(window, cx))
    }

    pub fn text(&self, key: &K, cx: &App) -> Option<String> {
        self.0.get(key).map(|field| field.text(cx))
    }

    pub fn focus(&self, key: &K, window: &mut Window, cx: &mut App) {
        match self.0.get(key).map(|field| &field.state) {
            Some(FieldState::Line(state)) => state.update(cx, |s, cx| s.focus(window, cx)),
            Some(FieldState::Code(state)) => state.update(cx, |s, cx| s.focus(window, cx)),
            None => {}
        }
    }

    pub fn mark_retyped(&mut self, key: &K) {
        if let Some(field) = self.0.get_mut(key) {
            field.retyped = true;
        }
    }

    /// Ends the typing in `key`'s field: its text, if the user changed it since the last time.
    pub fn take_retyped(&mut self, key: &K, cx: &App) -> Option<String> {
        let field = self.0.get_mut(key)?;
        std::mem::take(&mut field.retyped).then(|| field.text(cx))
    }

    pub fn retyped(&self) -> Vec<K> {
        self.0
            .iter()
            .filter(|(_, field)| field.retyped)
            .map(|(key, _)| key.clone())
            .collect()
    }

    /// A number field shows its value again, whatever was typed. `true` if it held typed text.
    pub fn show_value(&mut self, key: &K, window: &mut Window, cx: &mut App) -> bool {
        let Some(field) = self.0.get_mut(key) else {
            return false;
        };
        if let Some(scrub) = field.scrub {
            field.set_text(scrub.shown(), window, cx);
        }
        std::mem::take(&mut field.retyped)
    }

    /// Starts typing in a number field: its value is selected, or it is empty.
    pub fn start_typing_value(&mut self, key: &K, window: &mut Window, cx: &mut App) {
        let Some(FieldInput {
            state: FieldState::Line(state),
            scrub: Some(scrub),
            ..
        }) = self.0.get(key)
        else {
            return;
        };
        let text = scrub.shown();
        state.update(cx, |state, cx| {
            state.set_placeholder("", window, cx);
            state.set_value(text, window, cx);
            state.select_all(window, cx);
        });
    }

    /// Moves a number field's value, for the caller to write to the graph.
    pub fn step(&mut self, key: &K, count: f64, fine: bool) -> Option<f64> {
        let scrub = self.0.get_mut(key)?.scrub.as_mut()?;
        let next = scrub.stepped(count, fine)?;
        scrub.value = next;
        scrub.blank = false;
        Some(next)
    }
}
