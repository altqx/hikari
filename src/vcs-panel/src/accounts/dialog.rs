use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{
    AnyElement, App, AppContext as _, ClipboardItem, Context, Div, Entity, Focusable as _,
    FontWeight, IntoElement, ParentElement as _, Render, SharedString, Styled as _, Task, Window,
    div, px,
};
use gpui_component::input::{InputEvent, InputState};
use hikari_shell::controls::{Button, CheckBox, ControlColours, FieldError, TextField, rgba};
use hikari_shell::{DialogButton, DialogSpec, LocaleDirectionExt as _, UiFont, show_dialog};
use hikari_vcs::hosts::accounts::{TokenGrant, sign_in};
use hikari_vcs::hosts::flows::{NoGrant, SignInCode, grant_by_code, grant_in_browser};
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::hosts::sign_in::Keep;
use hikari_vcs::hosts::{HostInstance, HostKind, SignInMethod};
use hikari_vcs::{VcsFailure, VcsProblem};

use super::{Accounts, accounts};
use crate::source_control::{close_dialog, direction, reason_of, tnum, tr, tr_args, tr_name};

const DIALOG: &str = "hostSignIn";
const WIDTH: f32 = 360.0;
const GAP: f32 = 8.0;

enum Step {
    /// The token field, for a token.
    Ready,
    Starting,
    Code {
        shown: SignInCode,
        until: Instant,
    },
    Browser {
        address: String,
    },
    /// The site is asked whose token it is.
    Checking,
}

enum Progress {
    Code(SignInCode),
    Browser(String),
    Checking,
    Done(Result<(), NoGrant>),
}

type Report = mpsc::UnboundedSender<Progress>;

struct SignInBody {
    accounts: Entity<Accounts>,
    instance: HostInstance,
    method: SignInMethod,
    step: Step,
    problem: Option<SharedString>,
    is_done: bool,
    token: Entity<InputState>,
    only_until_closed: Arc<AtomicBool>,
    cancel: Arc<AtomicBool>,
    running: Task<()>,
    ticking: Task<()>,
}

/// Shows the sign-in for one site. `then` runs once the user is signed in.
pub fn sign_in_to(
    instance: HostInstance,
    window: &mut Window,
    cx: &mut App,
    then: impl FnOnce(&mut Window, &mut App) + 'static,
) {
    let Some(accounts) = accounts(cx) else {
        return;
    };
    let body = cx.new(|cx| SignInBody::new(accounts, instance, window, cx));
    body.update(cx, |body, cx| body.start(window, cx));
    let within = window.window_handle();
    let shown = body.clone();
    let spec = DialogSpec::new(DIALOG, "source-control-account-sign-in-title")
        .body(body)
        .buttons(vec![DialogButton::cancel()])
        .on_close(move |_, cx| {
            let body = shown.read(cx);
            body.cancel.store(true, Ordering::Relaxed);
            if !body.is_done {
                return;
            }
            let accounts = body.accounts.clone();
            accounts.update(cx, |it, cx| it.refresh(cx));
            cx.defer(move |cx| {
                let _ = within.update(cx, |_, window, cx| then(window, cx));
            });
        });
    show_dialog(window, cx, spec);
}

fn grant(
    hosts: &Hosts,
    instance: &HostInstance,
    method: SignInMethod,
    token: &str,
    cancel: &AtomicBool,
    report: &Report,
) -> Result<TokenGrant, NoGrant> {
    let tell = |progress| {
        let _ = report.unbounded_send(progress);
    };
    match method {
        SignInMethod::DeviceCode => grant_by_code(hosts.transport(), instance, cancel, |code| {
            tell(Progress::Code(code));
        }),
        SignInMethod::BrowserPkce => {
            grant_in_browser(hosts.transport(), instance, cancel, |address| {
                tell(Progress::Browser(address));
            })
        }
        SignInMethod::Token => Ok(TokenGrant::pasted(token)),
    }
}

impl SignInBody {
    fn new(
        accounts: Entity<Accounts>,
        instance: HostInstance,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let token = cx.new(|cx| InputState::new(window, cx).masked(true));
        cx.subscribe_in(
            &token,
            window,
            |this, _, event: &InputEvent, window, cx| match event {
                InputEvent::Change => {
                    this.problem = None;
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => this.use_token(window, cx),
                _ => {}
            },
        )
        .detach();
        let method = instance.sign_in_methods()[0];
        Self {
            accounts,
            instance,
            method,
            step: Step::Ready,
            problem: None,
            is_done: false,
            token,
            only_until_closed: Arc::default(),
            cancel: Arc::default(),
            running: Task::ready(()),
            ticking: Task::ready(()),
        }
    }

    fn turn_to(&mut self, method: SignInMethod, window: &mut Window, cx: &mut Context<Self>) {
        self.method = method;
        self.problem = None;
        self.start(window, cx);
    }

    fn start(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel.store(true, Ordering::Relaxed);
        self.ticking = Task::ready(());
        if self.method == SignInMethod::Token {
            self.running = Task::ready(());
            self.step = Step::Ready;
            window.focus(&self.token.read(cx).focus_handle(cx), cx);
        } else {
            self.step = Step::Starting;
            self.run(String::new(), window, cx);
        }
        cx.notify();
    }

    fn use_token(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let token = self.token.read(cx).value().trim().to_owned();
        if !token.is_empty() && matches!(self.step, Step::Ready) {
            self.step = Step::Checking;
            self.run(token, window, cx);
            cx.notify();
        }
    }

    fn run(&mut self, token: String, window: &mut Window, cx: &mut Context<Self>) {
        self.cancel = Arc::default();
        let (report, mut reports) = mpsc::unbounded();
        let hosts = self.accounts.read(cx).hosts().clone();
        let (instance, method) = (self.instance.clone(), self.method);
        let (cancel, until_closed) = (
            Arc::clone(&self.cancel),
            Arc::clone(&self.only_until_closed),
        );
        std::thread::spawn(move || {
            let signed_in = grant(&hosts, &instance, method, &token, &cancel, &report);
            let signed_in = signed_in.and_then(|grant| {
                let _ = report.unbounded_send(Progress::Checking);
                if cancel.load(Ordering::Relaxed) {
                    return Err(NoGrant::Cancelled);
                }
                let keep = if until_closed.load(Ordering::Relaxed) {
                    Keep::UntilClosed
                } else {
                    Keep::Stored
                };
                let (transport, sign_ins) = (hosts.transport(), hosts.sign_ins());
                sign_in(transport, sign_ins, &instance, grant, method, keep, &cancel)?;
                Ok(())
            });
            let _ = report.unbounded_send(Progress::Done(signed_in));
        });
        self.running = cx.spawn_in(window, async move |this, cx| {
            while let Some(progress) = reports.next().await {
                let taken = this.update_in(cx, |this, window, cx| this.take(progress, window, cx));
                if taken.is_err() {
                    break;
                }
            }
        });
    }

    fn take(&mut self, progress: Progress, window: &mut Window, cx: &mut Context<Self>) {
        match progress {
            Progress::Code(shown) => {
                let until = Instant::now() + shown.ends_in;
                self.step = Step::Code { shown, until };
                self.ticking = cx.spawn(async move |this, cx| {
                    while this.update(cx, |_, cx| cx.notify()).is_ok() {
                        cx.background_executor().timer(Duration::from_secs(1)).await;
                    }
                });
            }
            Progress::Browser(address) => {
                cx.open_url(&address);
                self.step = Step::Browser { address };
            }
            Progress::Checking => self.step = Step::Checking,
            Progress::Done(Ok(())) => {
                self.is_done = true;
                cx.defer_in(window, |_, window, cx| close_dialog(DIALOG, window, cx));
            }
            Progress::Done(Err(NoGrant::NotOffered)) if self.method == SignInMethod::DeviceCode => {
                let methods = self.instance.sign_in_methods();
                let next = methods.into_iter().find(|it| *it != self.method);
                self.turn_to(next.unwrap_or(SignInMethod::Token), window, cx);
            }
            Progress::Done(Err(problem)) => {
                self.problem = self.explain(&problem, cx);
                self.step = Step::Ready;
                self.ticking = Task::ready(());
            }
        }
        cx.notify();
    }

    fn explain(&self, problem: &NoGrant, cx: &App) -> Option<SharedString> {
        let host = &self.instance.host;
        let id = match problem {
            NoGrant::Cancelled => return None,
            NoGrant::Denied => "source-control-sign-in-denied",
            NoGrant::TooLate => "source-control-sign-in-too-late",
            NoGrant::NotOffered => "source-control-sign-in-not-offered",
            NoGrant::Failed(failure) => return Some(self.explain_failure(failure, cx)),
        };
        Some(tr_name(cx, id, host))
    }

    fn explain_failure(&self, failure: &VcsFailure, cx: &App) -> SharedString {
        let host = &self.instance.host;
        match failure.problem {
            VcsProblem::Unreachable | VcsProblem::TimedOut => {
                tr_name(cx, "source-control-site-unreachable", host)
            }
            VcsProblem::SignInNeeded => tr_name(cx, "source-control-token-refused", host),
            _ => reason_of(failure, cx),
        }
    }
}

fn column() -> Div {
    div().flex().flex_col().gap(px(GAP))
}

fn row(cx: &App) -> Div {
    div()
        .flex()
        .flex_wrap()
        .flex_row_for(direction(cx))
        .items_center()
        .gap(px(GAP))
}

fn token_help(kind: HostKind) -> &'static str {
    match kind {
        HostKind::GitHub => "source-control-token-help-github",
        HostKind::GitLab => "source-control-token-help-gitlab",
        HostKind::Forgejo => "source-control-token-help-forgejo",
    }
}

impl SignInBody {
    fn code(&self, shown: &SignInCode, until: Instant, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let left = until.saturating_duration_since(Instant::now()).as_secs();
        let left = format!("{}:{:02}", left / 60, left % 60);
        let page = shown.address.strip_prefix("https://");
        let page = page.unwrap_or(&shown.address);
        let (copied, opened) = (shown.code.clone(), shown.address.clone());
        let copy = Button::new("copy-code", tr(cx, "source-control-copy-code"))
            .icon("copy")
            .on_click(move |_, _, cx| {
                cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
            });
        let open = tr_name(cx, "source-control-open-page", page);
        let open = Button::new("open-page", open)
            .primary()
            .on_click(move |_, _, cx| cx.open_url(&opened));
        column()
            .child(tr(cx, "source-control-type-this-code"))
            .child(
                row(cx)
                    .child(
                        div()
                            .font_family(UiFont::mono_family(cx))
                            .font_weight(FontWeight::BOLD)
                            .text_size(px(20.0))
                            .child(shown.code.clone()),
                    )
                    .child(copy),
            )
            .child(row(cx).child(open))
            .child(
                div()
                    .font_features(tnum())
                    .text_color(rgba(c.muted))
                    .child(tr_args(
                        cx,
                        "source-control-code-ends-in",
                        [("time", left.into())],
                    )),
            )
    }

    fn token_field(&self, cx: &mut Context<Self>) -> Div {
        let c = ControlColours::active(cx);
        let is_checking = matches!(self.step, Step::Checking);
        let can_sign_in = !is_checking && !self.token.read(cx).value().trim().is_empty();
        let help = tr(cx, token_help(self.instance.kind));
        let button = Button::new("use-token", tr(cx, "source-control-sign-in"))
            .primary()
            .disabled(!can_sign_in)
            .on_click(cx.listener(|this, _, window, cx| this.use_token(window, cx)));
        column()
            .child(div().text_color(rgba(c.muted)).child(help))
            .child(
                TextField::new("host-token", &self.token)
                    .aria_label(tr(cx, "source-control-token"))
                    .disabled(is_checking),
            )
            .child(row(cx).child(button))
    }

    fn step(&self, cx: &mut Context<Self>) -> AnyElement {
        let host = self.instance.host.clone();
        let wait = |text| column().child(tr_name(cx, text, &host)).into_any_element();
        match &self.step {
            Step::Starting => wait("source-control-sign-in-starting"),
            Step::Checking if self.method != SignInMethod::Token => {
                wait("source-control-sign-in-checking")
            }
            Step::Browser { address } => {
                let address = address.clone();
                let again = tr(cx, "source-control-open-page-again");
                let again = Button::new("open-page-again", again)
                    .on_click(move |_, _, cx| cx.open_url(&address));
                column()
                    .child(tr_name(cx, "source-control-sign-in-in-browser", &host))
                    .child(row(cx).child(again))
                    .into_any_element()
            }
            Step::Code { shown, until } => self.code(shown, *until, cx).into_any_element(),
            Step::Ready if self.method != SignInMethod::Token => {
                let again = tr(cx, "source-control-try-again");
                let again = Button::new("try-again", again).on_click(
                    cx.listener(|this, _, window, cx| this.turn_to(this.method, window, cx)),
                );
                row(cx).child(again).into_any_element()
            }
            Step::Ready | Step::Checking => self.token_field(cx).into_any_element(),
        }
    }

    fn other_ways(&self, cx: &mut Context<Self>) -> Vec<Button> {
        let methods = self.instance.sign_in_methods().into_iter();
        let others = methods.filter(|method| *method != self.method);
        others
            .map(|method| {
                let (id, text) = match method {
                    SignInMethod::DeviceCode => ("by-code", "source-control-use-a-code"),
                    SignInMethod::BrowserPkce => ("in-browser", "source-control-use-the-browser"),
                    SignInMethod::Token => ("with-token", "source-control-use-a-token"),
                };
                Button::new(id, tr(cx, text)).flat().on_click(cx.listener(
                    move |this, _, window, cx| {
                        this.turn_to(method, window, cx);
                    },
                ))
            })
            .collect()
    }
}

impl Render for SignInBody {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let problem = self.problem.clone();
        let until_closed = Arc::clone(&self.only_until_closed);
        let view = cx.weak_entity();
        let label = tr(cx, "source-control-stay-until-closed");
        let keep = CheckBox::new("until-closed", label)
            .checked(self.only_until_closed.load(Ordering::Relaxed))
            .on_toggle(move |is_on, _, cx| {
                until_closed.store(is_on, Ordering::Relaxed);
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        column()
            .w(px(WIDTH))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(self.instance.host.clone()),
            )
            .child(self.step(cx))
            .children(problem.map(|text| FieldError::new("sign-in-problem", text)))
            .child(row(cx).children(self.other_ways(cx)))
            .child(keep)
    }
}
