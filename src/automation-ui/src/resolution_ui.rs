use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FocusHandle, Focusable as _, Render, SharedString, Window,
    WindowId, div, prelude::*, px,
};
use hikari_automation::Resolution;
use hikari_shell::controls::{
    BODY_TEXT, Button, CONTROL_HEIGHT, CheckBox, FooterRole, SpinBox, footer_order,
};
use hikari_shell::{
    DialogContent, DialogWindowHandle, DialogWindowSpec, LocaleDirectionExt as _, Modality,
    open_dialog_window,
};

use crate::script_dialog::{tr, tr_1};

const TEXT_WIDTH: f32 = 460.0;
const BOX_WIDTH: f32 = 90.0;
const LARGEST: i64 = 16_384;

/// A script needs the resolution of a subtitle file that doesn't say it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolutionQuestion {
    pub script: String,
    pub suggested: Resolution,
    pub video: Option<Resolution>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ResolutionAnswer {
    pub resolution: Resolution,
    pub always_from_video: bool,
}

type Answered = Box<dyn FnOnce(Option<ResolutionAnswer>, &mut App)>;

struct Boxes {
    width: Entity<SpinBox>,
    height: Entity<SpinBox>,
}

/// qt-final's `ScriptResolutionDialog`.
pub struct ResolutionDialog {
    question: ResolutionQuestion,
    opener: Option<WindowId>,
    boxes: Option<Boxes>,
    always: bool,
    typed: Resolution,
    buttons: [FocusHandle; 2],
    window: Option<DialogWindowHandle>,
    answered: Option<Answered>,
}

/// An open [`ResolutionDialog`].
pub struct ResolutionDialogHandle {
    view: Entity<ResolutionDialog>,
    window: DialogWindowHandle,
}

impl ResolutionDialogHandle {
    /// Closes the dialog without answering its script.
    pub fn withdraw(&self, cx: &mut App) {
        self.view.update(cx, |view, _| view.answered = None);
        self.window.reject(cx);
    }
}

/// Asks over the active window; without a window that can show dialogs the answer is the
/// suggested resolution, as qt-final's when nothing can ask.
pub fn open_resolution_question(
    question: ResolutionQuestion,
    answered: Answered,
    cx: &mut App,
) -> Option<ResolutionDialogHandle> {
    let title = text("automation-script-resolution");
    let view = cx.new(|cx| ResolutionDialog {
        typed: question.suggested,
        question,
        opener: None,
        boxes: None,
        always: false,
        buttons: std::array::from_fn(|_| cx.focus_handle().tab_stop(true)),
        window: None,
        answered: Some(answered),
    });
    let mut spec = DialogWindowSpec::new("", title);
    spec.modality = Modality::Application;
    spec.default_button = Some(view.read(cx).buttons[0].clone());
    let on_enter = view.clone();
    spec.on_enter = Some(Rc::new(move |window, cx| {
        on_enter.update(cx, |view, cx| view.set(window, cx));
    }));
    let on_reject = view.clone();
    spec.on_reject = Some(Rc::new(move |_, cx| answer(&on_reject, None, cx)));

    let windows: Vec<_> = cx.active_window().into_iter().chain(cx.windows()).collect();
    let opened = windows.into_iter().find_map(|candidate| {
        candidate
            .update(cx, |_, window, cx| {
                view.update(cx, |view, _| {
                    view.opener = Some(window.window_handle().window_id());
                });
                open_dialog_window(window, cx, view.clone(), spec.clone())
            })
            .ok()
            .flatten()
    });
    let Some(window) = opened else {
        let suggested = ResolutionAnswer {
            resolution: view.read(cx).question.suggested,
            always_from_video: false,
        };
        answer(&view, Some(suggested), cx);
        return None;
    };
    view.update(cx, |view, _| view.window = Some(window.clone()));
    Some(ResolutionDialogHandle { view, window })
}

fn answer(view: &Entity<ResolutionDialog>, given: Option<ResolutionAnswer>, cx: &mut App) {
    if let Some(answered) = view.update(cx, |view, _| view.answered.take()) {
        answered(given, cx);
    }
}

fn text(id: &str) -> SharedString {
    tr(id).into()
}

impl ResolutionDialog {
    fn boxes(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<&Boxes> {
        if self.opener == Some(window.window_handle().window_id()) {
            return None;
        }
        if self.boxes.is_none() {
            let size = self.question.suggested;
            let mut spin = |value: i32, label: &str| {
                let label = text(label);
                cx.new(|cx| {
                    let mut spin = SpinBox::new(i64::from(value), 1, LARGEST, window, cx);
                    spin.set_aria_label(label, cx);
                    spin
                })
            };
            let boxes = Boxes {
                width: spin(size.width, "automation-width"),
                height: spin(size.height, "automation-height"),
            };
            let first = boxes.width.focus_handle(cx);
            window.defer(cx, move |window, cx| window.focus(&first, cx));
            self.boxes = Some(boxes);
        }
        self.boxes.as_ref()
    }

    fn shown(&self, cx: &App) -> Resolution {
        self.boxes.as_ref().map_or(self.question.suggested, |b| {
            let value = |spin: &Entity<SpinBox>| {
                i32::try_from(spin.read(cx).value()).unwrap_or(self.question.suggested.width)
            };
            Resolution {
                width: value(&b.width),
                height: value(&b.height),
            }
        })
    }

    fn show(&mut self, size: Resolution, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(boxes) = &self.boxes {
            for (spin, value) in [(&boxes.width, size.width), (&boxes.height, size.height)] {
                spin.update(cx, |spin, cx| spin.set_value(i64::from(value), window, cx));
            }
        }
        cx.notify();
    }

    fn use_video(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(video) = self.question.video {
            self.show(video, window, cx);
        }
    }

    fn toggle_always(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.always = !self.always;
        if self.always {
            self.commit_typed(window, cx);
            self.typed = self.shown(cx);
            self.use_video(window, cx);
        } else {
            self.show(self.typed, window, cx);
        }
        if let Some(boxes) = &self.boxes {
            for spin in [&boxes.width, &boxes.height] {
                spin.update(cx, |spin, cx| spin.set_disabled(self.always, cx));
            }
        }
    }

    fn commit_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(boxes) = &self.boxes {
            for spin in [&boxes.width, &boxes.height] {
                spin.update(cx, |spin, cx| spin.commit_text(window, cx));
            }
        }
    }

    fn set(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.commit_typed(window, cx);
        let given = ResolutionAnswer {
            resolution: self.shown(cx),
            always_from_video: self.always && self.question.video.is_some(),
        };
        let (view, dialog) = (cx.entity(), self.window.clone());
        cx.defer(move |cx| {
            answer(&view, Some(given), cx);
            if let Some(dialog) = dialog {
                dialog.accept(cx);
            }
        });
    }
}

impl Render for ResolutionDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let question = tr_1("automation-this-file-has-no-script", &self.question.script);
        let spins = self
            .boxes(window, cx)
            .map(|boxes| [boxes.width.clone(), boxes.height.clone()]);
        let slot = |index: usize| {
            div()
                .w(px(BOX_WIDTH))
                .h(px(CONTROL_HEIGHT))
                .children(spins.as_ref().map(|spins| spins[index].clone()))
        };
        let video = self.question.video;
        let always = self.always;
        let view = cx.entity();
        let toggle = view.clone();
        let dir = hikari_shell::program_direction(cx);
        div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .text_align_for(dir)
            .text_size(px(BODY_TEXT))
            .child(div().w(px(TEXT_WIDTH)).child(question))
            .child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(8.0))
                    .child(slot(0))
                    .child("×")
                    .child(slot(1))
                    .children(video.map(|video| {
                        Button::new(
                            "script-resolution-use-video",
                            text("automation-use-video-resolution"),
                        )
                        .icon("resolution-from-video")
                        .disabled(always)
                        .tooltip(format!("{} × {}", video.width, video.height))
                        .on_click(move |_, window, cx| {
                            view.update(cx, |view, cx| view.use_video(window, cx));
                        })
                    })),
            )
            .children(video.map(|_| {
                CheckBox::new(
                    "script-resolution-always",
                    text("automation-always-set-it-from-the"),
                )
                .checked(always)
                .on_toggle(move |_, window, cx| {
                    toggle.update(cx, |view, cx| view.toggle_always(window, cx));
                })
            }))
    }
}

impl DialogContent for ResolutionDialog {
    fn buttons(&mut self, _: &mut Window, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let [set, cancel] = &self.buttons;
        let mut buttons = [
            Some(
                Button::new("script-resolution-set", text("automation-set"))
                    .primary()
                    .track_focus(set)
                    .on_click(cx.listener(|this, _, window, cx| this.set(window, cx)))
                    .into_any_element(),
            ),
            Some(
                Button::new("script-resolution-cancel", text("automation-cancel"))
                    .track_focus(cancel)
                    .on_click(cx.listener(|this, _, _, cx| {
                        if let Some(dialog) = this.window.clone() {
                            cx.defer(move |cx| dialog.reject(cx));
                        }
                    }))
                    .into_any_element(),
            ),
        ];
        footer_order(&[FooterRole::Accept, FooterRole::Reject])
            .into_iter()
            .filter_map(|index| buttons[index].take())
            .collect()
    }
}
