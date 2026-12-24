use std::ops::Range;
use std::rc::Rc;

use gpui::{
    App, Context, Entity, EventEmitter, FocusHandle, Focusable, IntoElement, KeyDownEvent, Render,
    SharedString, Subscription, Window, div, prelude::*, px,
};
use gpui_component::input::{InputEvent, InputState};

use super::button::{ToolButton, icon_element};
use super::quick_frame::{
    FIELD, PADDING, QuickField, QuickPlace, SMALL_TEXT, TitleRow, announce, forget_open,
    keep_focus, place_panel, quick_panel, replace_open, text,
};
use super::style::{ControlColours, ICON, rgba};
use crate::i18n_layout::{LocaleDirectionExt as _, program_direction};
use crate::popup_kit::NoticeSeverity;

/// What an [`InputBox`] shows around its field.
#[derive(Debug, Clone, Default)]
pub struct InputBoxOptions {
    pub title: String,
    pub step: String,
    pub owner: String,
    pub placeholder: String,
    pub prompt: String,
    /// Shown in place of the prompt.
    pub message: Option<(NoticeSeverity, String)>,
    pub password: bool,
    pub busy: bool,
    pub back: bool,
    /// Pixels between the window's top edge and the box; `None` is qt-final's 8.
    pub hang_from: Option<f32>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InputBoxEvent {
    Edited(String),
    /// The box stays open until [`InputBox::finish`], so a refused value can be corrected.
    Accepted(String),
    Back,
    Cancelled,
}

/// qt-final's `InputBox`: one line of text asked for at the top of the window.
///
/// Draw it as a child of the view that owns it; it shows nothing while closed.
pub struct InputBox {
    options: InputBoxOptions,
    field: Entity<InputState>,
    open: bool,
    revealed: bool,
    return_focus: Option<FocusHandle>,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<InputBoxEvent> for InputBox {}

impl Focusable for InputBox {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.field.focus_handle(cx)
    }
}

impl InputBox {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx));
        let subscriptions = [
            cx.subscribe(&field, |this, field, event, cx| {
                if this.open && matches!(event, InputEvent::Change) {
                    cx.emit(InputBoxEvent::Edited(field.read(cx).value().to_string()));
                }
            }),
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.cancel(window, cx);
                }
            }),
        ];
        Self {
            options: InputBoxOptions::default(),
            field,
            open: false,
            revealed: false,
            return_focus: None,
            _subscriptions: subscriptions,
        }
    }

    /// Opens with `value`, selecting `selection` (UTF-8 byte offsets) or all of it.
    pub fn show(
        &mut self,
        options: InputBoxOptions,
        value: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.open {
            replace_open(
                &cx.entity(),
                self.focus_handle(cx),
                Self::cancel,
                window,
                cx,
            );
            self.return_focus = window.focused(cx);
        }
        self.open = false;
        self.revealed = false;
        self.configure(|current| *current = options, window, cx);
        self.open = true;
        self.set_text(value, selection, window, cx);
        self.field.update(cx, |field, cx| field.focus(window, cx));
    }

    /// Changes what the open box shows; a new message is read out.
    pub fn configure(
        &mut self,
        change: impl FnOnce(&mut InputBoxOptions),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let before = self.options.message.clone();
        change(&mut self.options);
        let masked = self.options.password && !self.revealed;
        let placeholder = self.options.placeholder.clone();
        self.field.update(cx, |field, cx| {
            field.set_placeholder(placeholder, window, cx);
            field.set_masked(masked, window, cx);
        });
        if let Some((severity, message)) = self.options.message.clone()
            && self.open
            && before.is_none_or(|(_, before)| before != message)
        {
            announce(message, severity == NoticeSeverity::Error, cx);
        }
        cx.notify();
    }

    pub fn set_text(
        &mut self,
        value: &str,
        selection: Option<Range<usize>>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let selection = selection.unwrap_or(0..value.len());
        let value = value.to_owned();
        self.field.update(cx, |field, cx| {
            field.set_value(value, window, cx);
            field.set_selected_range(selection, cx);
        });
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn text(&self, cx: &App) -> String {
        self.field.read(cx).value().to_string()
    }

    /// Closes after an answer.
    pub fn finish(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.open = false;
        forget_open(cx.entity_id(), cx);
        self.field
            .update(cx, |field, cx| field.set_value("", window, cx));
        if let Some(focus) = self.return_focus.take() {
            window.focus(&focus, cx);
        }
        cx.notify();
    }

    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.open {
            self.finish(window, cx);
            cx.emit(InputBoxEvent::Cancelled);
        }
    }

    fn key_down(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        let modifiers = event.keystroke.modifiers;
        let only_alt = modifiers.alt && modifiers.number_of_modifiers() == 1;
        match event.keystroke.key.as_str() {
            "enter" if !modifiers.modified() => {
                cx.emit(InputBoxEvent::Accepted(self.text(cx)));
            }
            "escape" => self.cancel(window, cx),
            "left" if only_alt && self.options.back => cx.emit(InputBoxEvent::Back),
            _ => return,
        }
        cx.stop_propagation();
    }

    fn reveal(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.revealed = !self.revealed;
        self.configure(|_| {}, window, cx);
    }

    fn line(
        &self,
        c: &ControlColours,
        window: &Window,
        cx: &App,
    ) -> Option<impl IntoElement + use<>> {
        let (severity, line) = match &self.options.message {
            Some((severity, message)) if !message.is_empty() => (Some(*severity), message),
            _ => (None, &self.options.prompt),
        };
        if line.is_empty() {
            return None;
        }
        let ink = match severity {
            None => c.muted,
            Some(NoticeSeverity::Info | NoticeSeverity::Question) => c.text,
            Some(NoticeSeverity::Warning) => c.warning,
            Some(NoticeSeverity::Error) => c.danger,
        };
        let icon = severity.and_then(|severity| {
            icon_element(severity.icon_role(), ICON, c.text, false, window, cx)
        });
        Some(
            div()
                .w_full()
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(PADDING))
                .px(px(PADDING))
                .py(px(4.0))
                .text_size(px(SMALL_TEXT))
                .text_color(rgba(ink))
                .children(icon.map(|icon| div().flex_none().child(icon)))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_align_by(line)
                        .child(SharedString::from(line.clone())),
                ),
        )
    }
}

impl Render for InputBox {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.open {
            return div().into_any_element();
        }
        keep_focus(window, cx);
        let c = ControlColours::active(cx);
        let place = QuickPlace::Top {
            hang_from: self.options.hang_from.unwrap_or(8.0),
        };
        let width = place.width(window);
        let this = cx.entity().downgrade();
        let title = TitleRow {
            title: &self.options.title,
            step: &self.options.step,
            owner: &self.options.owner,
            back: self.options.back.then(|| {
                Rc::new(move |_: &_, _: &mut Window, cx: &mut App| {
                    let _ = this.update(cx, |_, cx| cx.emit(InputBoxEvent::Back));
                }) as _
            }),
            trailing: Vec::new(),
            end_margin: PADDING,
        };
        let title = title.is_shown().then(|| title.render(&c, cx));
        let label = if self.options.title.is_empty() {
            &self.options.prompt
        } else {
            &self.options.title
        };
        let message = self.options.message.as_ref().map(|(_, message)| message);
        let show = self.options.password.then(|| {
            let (icon, label) = if self.revealed {
                ("hide", "quick-pick-hide")
            } else {
                ("show", "quick-pick-show")
            };
            ToolButton::new("inputBoxShow", icon, text(cx, label))
                .checked(self.revealed)
                .no_focus()
                .on_click(cx.listener(|this, _, window, cx| this.reveal(window, cx)))
                .into_any_element()
        });
        let field = QuickField {
            id: "inputBoxField",
            state: &self.field,
            label: label.clone().into(),
            description: message.unwrap_or(&self.options.prompt).clone().into(),
            busy: self.options.busy,
            error: matches!(self.options.message, Some((NoticeSeverity::Error, _))),
            trailing: show,
        }
        .render(&c, window, cx);
        let panel = quick_panel("inputBox", width, &c, cx)
            .capture_key_down(cx.listener(Self::key_down))
            .on_mouse_down_out(cx.listener(|this, _, window, cx| this.cancel(window, cx)))
            .children(title)
            .child(field)
            .children(self.line(&c, window, cx));
        place_panel(panel, place, width, FIELD + 2.0 * PADDING, window)
    }
}
