use std::cell::{Cell, RefCell};
use std::path::{Path, PathBuf};

use futures::channel::{mpsc, oneshot};
use gpui::{App, AsyncWindowContext, Entity, SharedString, Window};
use hikari_settings::WindowId;
use hikari_shell::{DialogSpec, LogNoticeRequest, LogSeverity, post_notice, show_dialog};
use hikari_vcs::{GitEngine, VcsFailure, VcsProblem};

use super::merge::open_first_conflict;
use super::questions;
use super::service::{Repository, SourceControl};
use super::sign_in::{GivenPassword, answer_prompts};
use super::text::tr;

pub(crate) enum Stop {
    ByUser,
    Failed(VcsFailure),
}

impl From<VcsFailure> for Stop {
    fn from(failure: VcsFailure) -> Self {
        Self::Failed(failure)
    }
}

/// An action's texts: what it is doing while it runs, and what couldn't be done when it fails.
#[derive(Clone, Copy)]
pub(crate) struct Action {
    pub doing: &'static str,
    pub failed: &'static str,
    /// Its Git may sign in with the user's accounts.
    pub reaches_server: bool,
}

/// Which repository an action works in.
#[derive(Clone, Copy)]
pub(crate) enum Where<'a> {
    /// The current one of this shell window.
    Window(WindowId),
    Root(&'a Path),
}

impl Where<'_> {
    pub fn repository(self, source_control: &SourceControl) -> Option<&Repository> {
        match self {
            Self::Window(shell) => source_control.current(shell),
            Self::Root(root) => source_control.repository(root),
        }
    }
}

/// One action in one repository: its questions, its Git jobs, and its failure.
pub(crate) struct Flow {
    pub source_control: Entity<SourceControl>,
    pub root: PathBuf,
    action: Cell<Action>,
    given: RefCell<Option<GivenPassword>>,
}

pub(crate) async fn ask(
    cx: &mut AsyncWindowContext,
    question: impl FnOnce(&mut Window, &mut App) -> DialogSpec,
) -> Result<String, Stop> {
    let (answer, answered) = oneshot::channel();
    let shown = cx.update(|window, cx| {
        let spec = question(window, cx).on_close(move |button, _| {
            let _ = answer.send(button.map(str::to_owned));
        });
        show_dialog(window, cx, spec)
    });
    if !matches!(shown, Ok(true)) {
        return Err(Stop::ByUser);
    }
    let button = answered.await.ok().flatten();
    button
        .filter(|button| button != questions::CANCEL)
        .ok_or(Stop::ByUser)
}

pub(super) fn say(cx: &mut AsyncWindowContext, severity: LogSeverity, id: &'static str) {
    let _ = cx.update(|_, cx| {
        let title = tr(cx, "source-control-panel-title");
        let text = tr(cx, id);
        post_notice(cx, LogNoticeRequest::new(severity, title, text));
    });
}

pub(crate) fn reason_of(failure: &VcsFailure, cx: &App) -> SharedString {
    match failure.problem {
        VcsProblem::Conflict => tr(cx, "source-control-has-conflicts"),
        VcsProblem::TimedOut => tr(cx, "source-control-took-too-long"),
        VcsProblem::Untrusted => tr(cx, "source-control-trust-first"),
        VcsProblem::PushRejected => tr(cx, "source-control-pull-first"),
        VcsProblem::SignInNeeded => tr(cx, "source-control-not-signed-in"),
        VcsProblem::NoCredentialStore => tr(cx, "source-control-no-password-store"),
        VcsProblem::NoCommitter => tr(cx, "source-control-no-committer"),
        VcsProblem::HostNotTrusted => tr(cx, "source-control-server-not-trusted"),
        VcsProblem::ChangedMeanwhile => tr(cx, "source-control-changed-meanwhile"),
        _ => failure
            .message
            .lines()
            .next()
            .unwrap_or("")
            .to_owned()
            .into(),
    }
}

pub(crate) fn show_failure(title: &'static str, failure: &VcsFailure, cx: &mut App) {
    let reason = reason_of(failure, cx);
    let severity = match failure.problem {
        VcsProblem::Conflict => LogSeverity::Warning,
        _ => LogSeverity::Error,
    };
    let notice = LogNoticeRequest::new(severity, tr(cx, title), reason);
    post_notice(cx, notice.details(&*failure.message));
}

impl Flow {
    pub(super) fn new(
        (source_control, place): (&Entity<SourceControl>, Where<'_>),
        action: Action,
        cx: &App,
    ) -> Option<Self> {
        let current = place.repository(source_control.read(cx))?;
        (!current.is_busy()).then(|| Self {
            source_control: source_control.clone(),
            root: current.root.clone(),
            action: Cell::new(action),
            given: RefCell::default(),
        })
    }

    /// What the flow does from now on, for its texts.
    pub fn turn_to(&self, action: Action) {
        self.action.set(action);
    }

    /// Starts `work`, and nothing else in the repository until it ends.
    pub fn start(
        within: (&Entity<SourceControl>, Where<'_>),
        action: Action,
        window: &Window,
        cx: &mut App,
        work: impl AsyncFnOnce(&Flow, &mut AsyncWindowContext) -> Result<(), Stop> + 'static,
    ) {
        let Some(flow) = Self::new(within, action, cx) else {
            return;
        };
        flow.source_control
            .update(cx, |it, cx| it.set_busy(&flow.root, true, cx));
        window
            .spawn(cx, async move |cx| {
                let result = work(&flow, cx).await;
                flow.source_control
                    .update(cx, |it, cx| it.set_busy(&flow.root, false, cx));
                if let Err(Stop::Failed(failure)) = result {
                    flow.report(failure, cx).await;
                }
            })
            .detach();
    }

    /// Queues one quick `job`. More of them can follow before it ends.
    pub fn queue(
        within: (&Entity<SourceControl>, Where<'_>),
        action: Action,
        window: &Window,
        cx: &mut App,
        job: impl FnOnce(&GitEngine, &Path) -> Result<(), VcsFailure> + Send + 'static,
    ) {
        let Some(flow) = Self::new(within, action, cx) else {
            return;
        };
        window
            .spawn(cx, async move |cx| {
                if let Err(Stop::Failed(failure)) = flow.job(cx, job).await {
                    flow.report(failure, cx).await;
                }
            })
            .detach();
    }

    pub async fn job<T: Send + 'static>(
        &self,
        cx: &mut AsyncWindowContext,
        job: impl FnOnce(&GitEngine, &Path) -> Result<T, VcsFailure> + Send + 'static,
    ) -> Result<T, Stop> {
        let Action {
            doing,
            reaches_server,
            ..
        } = self.action.get();
        let (asked, prompts) = mpsc::unbounded();
        let running = self.source_control.update(cx, |it, cx| {
            it.run(&self.root, doing, reaches_server, asked, job, cx)
        });
        answer_prompts(running, prompts, &self.given, cx).await
    }

    async fn report(&self, failure: VcsFailure, cx: &mut AsyncWindowContext) {
        if matches!(failure.problem, VcsProblem::Locked | VcsProblem::Cancelled) {
            self.offer_to_remove_lock(failure.problem, cx).await;
            return;
        }
        let _ = cx.update(|_, cx| show_failure(self.action.get().failed, &failure, cx));
        if failure.problem == VcsProblem::Conflict {
            open_first_conflict(self, cx).await;
        }
    }

    async fn offer_to_remove_lock(&self, problem: VcsProblem, cx: &mut AsyncWindowContext) {
        let Ok(lock) = self
            .job(cx, |git, root| git.leftover_index_lock(root))
            .await
        else {
            return;
        };
        let Some(lock) = lock else {
            if problem == VcsProblem::Locked {
                say(cx, LogSeverity::Warning, "source-control-git-was-busy");
            }
            return;
        };
        let asked = ask(cx, |_, cx| questions::remove_lock(&self.root, cx)).await;
        if asked.is_err() {
            return;
        }
        let removed = self
            .job(cx, move |git, root| git.remove_index_lock(root, &lock))
            .await;
        let (severity, id) = match removed {
            Ok(()) => (LogSeverity::Info, "source-control-lock-removed"),
            Err(_) => (LogSeverity::Error, "source-control-lock-not-removed"),
        };
        say(cx, severity, id);
    }
}
