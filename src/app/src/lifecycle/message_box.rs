use std::iter;
use std::rc::Rc;

use gpui::{
    AnyElement, App, AppContext as _, Context, FocusHandle, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, Render, SharedString, Styled as _, Window, div,
    prelude::FluentBuilder as _, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::controls::FooterRole;
use hikari_shell::{DialogContent, DialogWindowSpec, Modality, dialog_text_size};

use super::dialog_window::{
    accept, body_text, close, danger_button, default_button, footer, icon, open_hosted, palette,
    plain_button, row,
};
use super::saving::{Answered, Then};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Severity {
    Info,
    Warning,
    Error,
}

/// The button Enter presses.
#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum DefaultButton {
    Accept,
    Reject,
}

/// qt-final's `MessageBox.qml` with one or two buttons.
pub(super) struct Message {
    pub(super) id: &'static str,
    pub(super) severity: Severity,
    pub(super) title: SharedString,
    pub(super) text: SharedString,
    pub(super) detail: Vec<SharedString>,
    pub(super) accept: SharedString,
    pub(super) reject: Option<SharedString>,
    pub(super) default: DefaultButton,
    pub(super) destructive: bool,
}

struct MessageView {
    message: Message,
    default: FocusHandle,
    other: Option<(SharedString, Option<Then>)>,
    answered: Option<Answered>,
}

fn answer(view: &gpui::Entity<MessageView>, yes: bool, cx: &mut App) {
    let id = view.read(cx).message.id;
    if yes {
        accept(id, cx);
    }
    if let Some(answered) = view.update(cx, |view, _| view.answered.take()) {
        cx.defer(move |cx| answered(yes, cx));
    }
}

fn choose_other(view: &gpui::Entity<MessageView>, cx: &mut App) {
    let chosen = view.update(cx, |view, _| {
        view.answered = None;
        view.other.as_mut().and_then(|(_, then)| then.take())
    });
    accept(view.read(cx).message.id, cx);
    if let Some(then) = chosen {
        cx.defer(then);
    }
}

/// Asks over the main window; closing the box answers no.
pub(super) fn ask(message: Message, answered: Answered, cx: &mut App) {
    open(message, None, answered, cx);
}

/// As [`ask`], with one more button that runs `then` instead of answering.
pub(super) fn ask_or(
    message: Message,
    label: SharedString,
    then: Then,
    answered: Answered,
    cx: &mut App,
) {
    open(message, Some((label, Some(then))), answered, cx);
}

fn open(
    message: Message,
    other: Option<(SharedString, Option<Then>)>,
    answered: Answered,
    cx: &mut App,
) {
    open_hosted(message.id, cx, move |_, cx| {
        let default = cx.focus_handle().tab_stop(true);
        let mut spec = DialogWindowSpec::new("", message.title.clone());
        spec.modality = Modality::Window;
        spec.spoken_message = Some(spoken_message(&message.text, &message.detail));
        spec.default_button = Some(default.clone());
        let view = cx.new(|_| MessageView {
            message,
            default,
            other,
            answered: Some(answered),
        });
        let on_enter = view.clone();
        spec.on_enter = Some(Rc::new(move |_, cx| {
            let message = &on_enter.read(cx).message;
            match message.default {
                DefaultButton::Accept => answer(&on_enter, true, cx),
                DefaultButton::Reject => close(message.id, cx),
            }
        }));
        let on_reject = view.clone();
        spec.on_reject = Some(Rc::new(move |_, cx| answer(&on_reject, false, cx)));
        (view, spec)
    });
}

impl MessageView {
    fn button(
        &self,
        which: DefaultButton,
        id: &'static str,
        label: SharedString,
        press: impl Fn(&mut App) + 'static,
        cx: &App,
    ) -> AnyElement {
        if self.message.default == which {
            default_button(id, label, &self.default, move |_, _, cx| press(cx)).into_any_element()
        } else if self.message.destructive && which == DefaultButton::Accept {
            danger_button(id, label, cx, move |_, _, cx| press(cx)).into_any_element()
        } else {
            plain_button(id, label, true, cx, move |_, _, cx| press(cx)).into_any_element()
        }
    }
}

pub(super) fn spoken_message(text: &SharedString, detail: &[SharedString]) -> SharedString {
    let lines = iter::once(text).chain(detail).map(SharedString::as_ref);
    lines.collect::<Vec<_>>().join("\n").into()
}

pub(super) fn message_body(
    severity: Severity,
    text: SharedString,
    detail: Vec<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let p = palette(cx);
    let spoken = spoken_message(&text, &detail);
    let (role, colour, accent) = match severity {
        Severity::Info => ("notice-info", p.raw_text, p.raw_accent),
        Severity::Warning => ("notice-warning", p.raw_warning, p.raw_warning),
        Severity::Error => ("notice-error", p.raw_danger, p.raw_danger),
    };
    let mut layout = row(cx).gap(px(16.0)).w(px(420.0)).mt(px(8.0));
    if let Some(glyph) = icon(role, 32.0, colour, accent, window, cx) {
        layout = layout.child(div().flex_none().child(glyph));
    }
    body_text(
        layout.child(
            div()
                .id("message-text")
                .a11y_static_text(spoken)
                .flex()
                .flex_col()
                .gap(px(6.0))
                .mt(px(4.0))
                .flex_1()
                .min_w_0()
                .child(
                    div()
                        .text_size(dialog_text_size(14.0, cx))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(text),
                )
                .when(!detail.is_empty(), |col| {
                    col.child(
                        div()
                            .flex()
                            .flex_col()
                            .text_color(p.muted)
                            .children(detail.into_iter().map(|line| div().child(line))),
                    )
                }),
        ),
    )
}

impl Render for MessageView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let message = &self.message;
        message_body(
            message.severity,
            message.text.clone(),
            message.detail.clone(),
            window,
            cx,
        )
    }
}

impl DialogContent for MessageView {
    fn buttons(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let id = self.message.id;
        let view = cx.entity();
        let accept = self.button(
            DefaultButton::Accept,
            "message-box-accept",
            self.message.accept.clone(),
            move |cx| answer(&view, true, cx),
            cx,
        );
        let role = match self.message.destructive {
            true => FooterRole::Destructive,
            false => FooterRole::Accept,
        };
        let mut buttons = vec![(role, accept)];
        if let Some((label, _)) = &self.other {
            let view = cx.entity();
            let other = plain_button(
                "message-box-other",
                label.clone(),
                true,
                cx,
                move |_, _, cx| choose_other(&view, cx),
            );
            buttons.push((FooterRole::Action, other.into_any_element()));
        }
        if let Some(label) = self.message.reject.clone() {
            let reject = self.button(
                DefaultButton::Reject,
                "message-box-reject",
                label,
                move |cx| close(id, cx),
                cx,
            );
            buttons.push((FooterRole::Reject, reject));
        }
        footer(buttons)
    }
}
