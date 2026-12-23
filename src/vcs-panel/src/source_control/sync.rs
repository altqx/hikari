use std::path::Path;

use futures::channel::oneshot;
use gpui::{App, AsyncWindowContext, Window};
use hikari_shell::{LogNoticeRequest, LogSeverity, post_notice};
use hikari_vcs::{GitEngine, PushTarget, SideBar, VcsProblem};

use super::actions::{Actions, change_files};
use super::flow::{Action, Flow, Stop, ask, say};
use super::questions;
use super::service::Repository;
use super::text::{tr, tr_name};
use crate::accounts::sign_in_to;

pub(super) const FETCH: Action = Action {
    doing: "source-control-fetching",
    failed: "source-control-fetch-failed",
    reaches_server: true,
};
pub(super) const PULL: Action = Action {
    doing: "source-control-pulling",
    failed: "source-control-pull-failed",
    reaches_server: true,
};
pub(super) const PUSH: Action = Action {
    doing: "source-control-pushing",
    failed: "source-control-push-failed",
    reaches_server: true,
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

/// Pushes `branch`, once the user is signed in where it goes.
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
    let address = flow.source_control.read_with(cx, |it, _| {
        let mut remotes = it.repository(&flow.root)?.snapshot.as_ref()?.remotes.iter();
        let remote = remotes.find(|remote| remote.name == target.remote)?;
        Some(remote.push_url.clone())
    });
    if let Some(address) = &address {
        sign_in_first(flow, cx, address).await?;
    }
    push_to(flow, cx, branch, &target).await?;
    if let Some(address) = address.filter(|_| target.sets_upstream) {
        name_unknown_site(flow, cx, &address);
    }
    Ok(())
}

/// Offers the site's own sign-in before Git asks for a password, once per site.
async fn sign_in_first(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    address: &str,
) -> Result<(), Stop> {
    let hosts = flow.source_control.read_with(cx, |it, _| it.hosts());
    let Some(hosts) = hosts else {
        return Ok(());
    };
    let address = address.to_owned();
    let lacking = flow
        .job(cx, move |git, root| {
            Ok(hosts.lacks_sign_in(git, root, &address))
        })
        .await?;
    let uses_password = |host: &str| {
        let source_control = &flow.source_control;
        source_control.read_with(cx, |it, _| it.uses_password_at(host))
    };
    let Some(site) = lacking.filter(|site| !uses_password(&site.host)) else {
        return Ok(());
    };
    let answer = ask(cx, |_, cx| questions::sign_in_first(&site.host, cx)).await?;
    if answer == questions::USE_PASSWORD {
        flow.source_control
            .update(cx, |it, _| it.use_password_at(site.host));
        return Ok(());
    }
    let (done, signed_in) = oneshot::channel();
    let _ = cx.update(|window, cx| {
        sign_in_to(site, window, cx, move |_, _| {
            let _ = done.send(());
        });
    });
    signed_in.await.map_err(|_| Stop::ByUser)
}

fn name_unknown_site(flow: &Flow, cx: &mut AsyncWindowContext, address: &str) {
    let hosts = flow.source_control.read_with(cx, |it, _| it.hosts());
    let Some((at, None)) = hosts.and_then(|hosts| hosts.find(address)) else {
        return;
    };
    let _ = cx.update(|_, cx| {
        let title = tr(cx, "source-control-panel-title");
        let text = tr_name(cx, "source-control-pushed-to-unknown-site", &at.host);
        post_notice(cx, LogNoticeRequest::new(LogSeverity::Info, title, text));
    });
}

/// Pushes `branch` to `target`. When the remote has other commits, it offers to pull them first,
/// or to replace them unless it is the remote's default branch.
async fn push_to(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    branch: &str,
    target: &PushTarget,
) -> Result<(), Stop> {
    let target = target.clone();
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
