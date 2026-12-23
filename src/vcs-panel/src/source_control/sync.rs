use std::path::Path;

use gpui::{App, AsyncWindowContext, Window};
use hikari_shell::LogSeverity;
use hikari_vcs::{GitEngine, SideBar, VcsProblem};

use super::actions::{Actions, change_files};
use super::flow::{Action, Flow, Stop, ask, say};
use super::questions;
use super::service::Repository;

pub(super) const FETCH: Action = Action {
    doing: "source-control-fetching",
    failed: "source-control-fetch-failed",
};
pub(super) const PULL: Action = Action {
    doing: "source-control-pulling",
    failed: "source-control-pull-failed",
};
pub(super) const PUSH: Action = Action {
    doing: "source-control-pushing",
    failed: "source-control-push-failed",
};

/// Whether `doing` is what a fetch, pull or push says it does.
pub(super) fn is_sync(doing: &str) -> bool {
    [FETCH, PULL, PUSH]
        .iter()
        .any(|action| action.doing == doing)
}

impl Actions<'_> {
    fn allows(&self, is_allowed: fn(&SideBar<'_>) -> bool, cx: &App) -> bool {
        let bar = self.current(cx).and_then(Repository::side_bar);
        bar.is_some_and(|bar| is_allowed(&bar))
    }

    fn pushed_branch(&self, cx: &App) -> Option<String> {
        let bar = self.current(cx)?.side_bar()?;
        bar.pushed_branch().map(str::to_owned)
    }

    pub fn fetch(&self, window: &Window, cx: &mut App) {
        if self.allows(|bar| bar.can_fetch(), cx) {
            Flow::queue(self.within(), FETCH, window, cx, GitEngine::fetch);
        }
    }

    pub fn pull(&self, rebase: bool, window: &Window, cx: &mut App) {
        if self.allows(|bar| bar.can_pull(), cx) {
            Flow::start(self.within(), PULL, window, cx, async move |flow, cx| {
                change_files(flow, cx, move |git, root| git.pull(root, rebase)).await
            });
        }
    }

    pub fn push(&self, window: &Window, cx: &mut App) {
        let Some(branch) = self.pushed_branch(cx) else {
            return;
        };
        let work =
            async move |flow: &Flow, cx: &mut AsyncWindowContext| push(flow, cx, &branch).await;
        Flow::start(self.within(), PUSH, window, cx, work);
    }

    pub fn commit_and_push(&self, window: &Window, cx: &mut App) {
        if let Some(branch) = self.pushed_branch(cx) {
            self.commit_then(Some(branch), window, cx);
        }
    }
}

/// Pushes `branch`. When the remote has other commits, it offers to pull them first, or to
/// replace them unless it is the remote's default branch.
pub(super) async fn push(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    branch: &str,
) -> Result<(), Stop> {
    let name = branch.to_owned();
    let target = flow
        .job(cx, move |git, root| git.push_target(root, &name))
        .await?;
    let Some(target) = target else {
        say(cx, LogSeverity::Warning, "source-control-no-push-remote");
        return Ok(());
    };
    let send = {
        let (name, target) = (branch.to_owned(), target.clone());
        move |git: &GitEngine, root: &Path| git.push(root, &name, &target)
    };
    match flow.job(cx, send.clone()).await {
        Err(Stop::Failed(failure)) if failure.problem == VcsProblem::PushRejected => {}
        result => return result,
    }

    let remote = target.remote.clone();
    let default = flow
        .job(cx, move |git, root| git.default_branch(root, &remote))
        .await?;
    let can_force = default.is_some_and(|default| default != target.branch);
    let on = format!("{}/{}", target.remote, target.branch);
    let answer = ask(cx, |_, cx| questions::rejected_push(&on, can_force, cx)).await?;
    if answer != questions::FORCE {
        flow.turn_to(PULL);
        let from = target.clone();
        change_files(flow, cx, move |git, root| git.pull_from(root, &from)).await?;
        flow.turn_to(PUSH);
        return flow.job(cx, send).await;
    }
    ask(cx, |_, cx| questions::force_push(&on, cx)).await?;
    let name = branch.to_owned();
    flow.job(cx, move |git, root| git.force_push(root, &name, &target))
        .await
}
