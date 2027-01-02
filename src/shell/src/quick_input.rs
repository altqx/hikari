use std::collections::HashMap;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, Context, Entity, Global, IntoElement,
    ParentElement as _, Render, WeakEntity, Window, div,
};
use hikari_settings::WindowId;
pub use hikari_workspace::quick_pick::QuickPickItem;
use hikari_workspace::quick_pick::QuickPickModel;

use crate::controls::{
    InputBox, InputBoxEvent, InputBoxOptions, QuickPick, QuickPickEvent, QuickPickOptions,
    QuickPlace,
};
use crate::popup_kit::NoticeSeverity;
use crate::shell_windows::command_window;

type Reply = Box<dyn FnOnce(Option<String>, &mut App)>;

/// Says why a text can't be accepted; `None` accepts it.
pub type InputCheck = Rc<dyn Fn(&str, &App) -> Option<String>>;

/// A list for the user to choose from, shown by [`pick_from`].
#[derive(Debug, Clone, Default)]
pub struct PickRequest {
    /// Names the feature that asks, for [`dismiss_from`].
    pub asker: &'static str,
    pub title: String,
    pub placeholder: String,
    pub items: Vec<QuickPickItem>,
    /// The id of the row selected at first; `None` is the first row.
    pub selected: Option<String>,
    /// The main window that asks; `None` is the active one.
    pub window: Option<WindowId>,
}

/// A line of text for the user to type, asked for by [`ask_for`].
#[derive(Clone, Default)]
pub struct InputRequest {
    /// Names the feature that asks, for [`dismiss_from`].
    pub asker: &'static str,
    pub title: String,
    pub prompt: String,
    pub value: String,
    pub check: Option<InputCheck>,
    /// The main window that asks; `None` is the active one.
    pub window: Option<WindowId>,
}

/// Opens a searchable list in a main window, like qt-final's `pickFrom`.
///
/// `done` gets the id of the chosen item, or `None` when the user cancels, another question
/// takes its place, or the main window closes. It runs once, outside any window or view update.
/// A question asked before the first main window opens waits for it.
pub fn pick_from(
    request: PickRequest,
    done: impl FnOnce(Option<String>, &mut App) + 'static,
    cx: &mut App,
) {
    ask(Request::Pick(request), Box::new(done), cx);
}

/// Asks for a line of text in a main window, like qt-final's `askFor`; `done` as in
/// [`pick_from`].
pub fn ask_for(
    request: InputRequest,
    done: impl FnOnce(Option<String>, &mut App) + 'static,
    cx: &mut App,
) {
    ask(Request::Input(request), Box::new(done), cx);
}

/// Closes the question that `asker` asked in `window`, without an answer to it.
pub fn dismiss_from(asker: &'static str, window: WindowId, cx: &mut App) {
    cx.defer(move |cx| {
        let waiting = &mut cx.default_global::<QuickInputHosts>().waiting;
        waiting.take_if(|(request, _)| {
            request.asker() == asker && request.window().is_none_or(|asked| asked == window)
        });
        let Some((window, host)) = host_in(window, cx) else {
            return;
        };
        let asked = host.update(cx, |host, _| {
            host.question
                .take_if(|question| question.asker == asker)
                .is_some()
        });
        if asked {
            let _ = window.update(cx, |_, window, cx| {
                host.update(cx, |host, cx| host.close(window, cx));
            });
        }
    });
}

enum Request {
    Pick(PickRequest),
    Input(InputRequest),
}

impl Request {
    fn asker(&self) -> &'static str {
        match self {
            Self::Pick(request) => request.asker,
            Self::Input(request) => request.asker,
        }
    }

    fn window(&self) -> Option<WindowId> {
        match self {
            Self::Pick(request) => request.window,
            Self::Input(request) => request.window,
        }
    }
}

struct Question {
    asker: &'static str,
    check: Option<InputCheck>,
    reply: Reply,
}

#[derive(Default)]
struct QuickInputHosts {
    by_window: HashMap<WindowId, (AnyWindowHandle, WeakEntity<QuickInputHost>)>,
    waiting: Option<(Request, Reply)>,
}

impl Global for QuickInputHosts {}

fn host_in(window: WindowId, cx: &App) -> Option<(AnyWindowHandle, Entity<QuickInputHost>)> {
    let hosts = cx.try_global::<QuickInputHosts>()?;
    let (window, host) = hosts.by_window.get(&window)?;
    Some((*window, host.upgrade()?))
}

fn ask(request: Request, reply: Reply, cx: &mut App) {
    cx.defer(move |cx| {
        let hosts = cx.default_global::<QuickInputHosts>();
        if hosts.by_window.is_empty() {
            if let Some((_, replaced)) = hosts.waiting.replace((request, reply)) {
                replaced(None, cx);
            }
            return;
        }
        let host = request
            .window()
            .or_else(|| command_window(None, cx))
            .and_then(|window| host_in(window, cx));
        let Some((window, host)) = host else {
            reply(None, cx);
            return;
        };
        if let Some(replaced) = host.update(cx, |host, _| host.question.take()) {
            (replaced.reply)(None, cx);
        }
        let question = Question {
            asker: request.asker(),
            check: match &request {
                Request::Pick(_) => None,
                Request::Input(request) => request.check.clone(),
            },
            reply,
        };
        host.update(cx, |host, _| host.question = Some(question));
        let opened = window.update(cx, |_, window, cx| {
            host.update(cx, |host, cx| {
                host.close(window, cx);
                host.show(request, window, cx);
            });
        });
        if opened.is_err()
            && let Some(question) = host.update(cx, |host, _| host.question.take())
        {
            (question.reply)(None, cx);
        }
    });
}

/// Shows the questions of [`pick_from`] and [`ask_for`] in one main window.
pub struct QuickInputHost {
    pick: Entity<QuickPick>,
    input: Entity<InputBox>,
    question: Option<Question>,
    top: fn(&Window, &App) -> f32,
}

impl QuickInputHost {
    /// `top` is where the window's title bar ends.
    pub fn new(
        shell: WindowId,
        top: fn(&Window, &App) -> f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let pick = cx.new(|cx| QuickPick::new(window, cx));
        let input = cx.new(|cx| InputBox::new(window, cx));
        cx.subscribe_in(&pick, window, |host, _, event, window, cx| match event {
            QuickPickEvent::Accepted(id) => host.answer(Some(id.clone()), window, cx),
            QuickPickEvent::Cancelled => host.answer(None, window, cx),
            _ => {}
        })
        .detach();
        cx.subscribe_in(&input, window, |host, _, event, window, cx| match event {
            InputBoxEvent::Edited(text) => {
                host.check(text, window, cx);
            }
            InputBoxEvent::Accepted(text) => {
                if host.check(text, window, cx) {
                    host.answer(Some(text.clone()), window, cx);
                }
            }
            InputBoxEvent::Cancelled => host.answer(None, window, cx),
            InputBoxEvent::Back => {}
        })
        .detach();
        cx.on_release(|host, cx| {
            if let Some(question) = host.question.take() {
                cx.defer(move |cx| (question.reply)(None, cx));
            }
        })
        .detach();
        let this = (window.window_handle(), cx.entity().downgrade());
        let hosts = cx.default_global::<QuickInputHosts>();
        hosts
            .by_window
            .retain(|_, (_, host)| host.upgrade().is_some());
        hosts.by_window.insert(shell, this);
        if let Some((request, reply)) = hosts.waiting.take() {
            ask(request, reply, cx);
        }
        Self {
            pick,
            input,
            question: None,
            top,
        }
    }

    fn show(&mut self, request: Request, window: &mut Window, cx: &mut Context<Self>) {
        let hang_from = (self.top)(window, cx) + 8.0;
        match request {
            Request::Pick(request) => self.pick.update(cx, |pick, cx| {
                pick.change(
                    |model| {
                        *model = QuickPickModel::new();
                        model.set_items(request.items);
                    },
                    cx,
                );
                let options = QuickPickOptions {
                    title: request.title,
                    placeholder: request.placeholder,
                    place: QuickPlace::Top { hang_from },
                    ..QuickPickOptions::default()
                };
                pick.show(options, "", window, cx);
                pick.change(
                    |model| {
                        let selected = request.selected.as_deref().unwrap_or_default();
                        if !model.set_current_by_id(selected) {
                            model.first();
                        }
                    },
                    cx,
                );
            }),
            Request::Input(request) => self.input.update(cx, |input, cx| {
                let options = InputBoxOptions {
                    title: request.title,
                    prompt: request.prompt,
                    hang_from: Some(hang_from),
                    ..InputBoxOptions::default()
                };
                input.show(options, &request.value, None, window, cx);
            }),
        }
    }

    fn close(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.pick.update(cx, |pick, cx| {
            if pick.is_open() {
                pick.finish(window, cx);
            }
        });
        self.input.update(cx, |input, cx| {
            if input.is_open() {
                input.finish(window, cx);
            }
        });
    }

    fn answer(&mut self, answer: Option<String>, window: &mut Window, cx: &mut Context<Self>) {
        self.close(window, cx);
        if let Some(question) = self.question.take() {
            cx.defer(move |cx| (question.reply)(answer, cx));
        }
    }

    fn check(&mut self, text: &str, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let check = self.question.as_ref().and_then(|q| q.check.clone());
        let problem = check.and_then(|check| check(text, cx));
        let accepted = problem.is_none();
        self.input.update(cx, |input, cx| {
            input.configure(
                |options| options.message = problem.map(|text| (NoticeSeverity::Error, text)),
                window,
                cx,
            );
        });
        accepted
    }
}

impl Render for QuickInputHost {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().child(self.pick.clone()).child(self.input.clone())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use gpui::{TestAppContext, VisualTestContext};

    use super::*;
    use crate::register_shell_window;

    fn tracks(asker: &'static str, selected: Option<&str>) -> PickRequest {
        PickRequest {
            asker,
            items: ["ja", "en"].map(|id| QuickPickItem::new(id, id)).into(),
            selected: selected.map(str::to_owned),
            ..PickRequest::default()
        }
    }

    #[gpui::test]
    fn each_question_gets_one_answer_and_a_dismissed_one_none(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_component::init(cx);
            crate::install_shell_globals(cx);
        });
        let answers = Rc::new(RefCell::new(Vec::new()));
        let reply = |name: &'static str| {
            let answers = Rc::clone(&answers);
            move |answer: Option<String>, _: &mut App| answers.borrow_mut().push((name, answer))
        };
        let some = |id: &str| Some(id.to_owned());

        cx.update(|cx| {
            pick_from(tracks("mkv", None), reply("replaced early"), cx);
            pick_from(tracks("audio", None), reply("early"), cx);
        });
        cx.run_until_parked();
        assert_eq!(answers.take(), [("replaced early", None)]);

        let shell = Rc::new(Cell::new(WindowId(0)));
        let shown_in = Rc::clone(&shell);
        let window = cx.add_window(|window, cx| {
            shown_in.set(register_shell_window(window, cx));
            QuickInputHost::new(shown_in.get(), |_, _| 0.0, window, cx)
        });
        let shell = shell.get();
        let cx = &mut VisualTestContext::from_window(window.into(), cx);
        cx.run_until_parked();
        cx.simulate_keystrokes("down enter");
        assert_eq!(answers.take(), [("early", some("en"))]);

        cx.update(|_, cx| pick_from(tracks("audio", None), reply("first row"), cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        cx.update(|_, cx| pick_from(tracks("audio", Some("en")), reply("chosen row"), cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter");
        assert_eq!(
            answers.take(),
            [("first row", some("ja")), ("chosen row", some("en"))]
        );

        cx.update(|_, cx| pick_from(tracks("audio", None), reply("replaced"), cx));
        cx.run_until_parked();
        let named = InputRequest {
            asker: "name",
            check: Some(Rc::new(|text, _| {
                text.is_empty().then(|| "Empty".to_owned())
            })),
            ..InputRequest::default()
        };
        cx.update(|_, cx| ask_for(named, reply("typed"), cx));
        cx.run_until_parked();
        cx.simulate_keystrokes("enter o k enter");
        assert_eq!(answers.take(), [("replaced", None), ("typed", some("ok"))]);

        cx.update(|_, cx| {
            pick_from(tracks("audio", None), reply("dismissed"), cx);
            dismiss_from("audio", shell, cx);
            pick_from(tracks("mkv", None), reply("cancelled"), cx);
            dismiss_from("audio", shell, cx);
            dismiss_from("mkv", WindowId(shell.0 + 1), cx);
        });
        cx.run_until_parked();
        cx.simulate_keystrokes("escape");
        assert_eq!(answers.take(), [("cancelled", None)]);

        cx.update(|_, cx| pick_from(tracks("audio", None), reply("window closed"), cx));
        cx.run_until_parked();
        cx.update(|window, _| window.remove_window());
        cx.run_until_parked();
        assert_eq!(answers.take(), [("window closed", None)]);
    }
}
