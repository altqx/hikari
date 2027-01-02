use std::path::Path;
use std::sync::Arc;

use gpui::{App, AsyncWindowContext, SharedString};
use hikari_shell::{
    LogNoticeRequest, LogSeverity, ToastAction, ToastButton, ToastHandle, ToastLevel, post_notice,
};
use hikari_vcs::{FilesGoBack, GitEngine, HeadPlace, VcsFailure, VcsProblem};

use super::actions::change_files;
use super::flow::{Action, Flow, Stop, Where, local, say};
use super::text::{tr, tr_args};

const GO_BACK: Action = local("source-control-going-back", "source-control-go-back-failed");

pub(super) struct HeadMove {
    before: HeadPlace,
    after: HeadPlace,
}

pub(super) fn head_moved_by(
    git: &GitEngine,
    root: &Path,
    work: impl FnOnce(&GitEngine, &Path) -> Result<(), VcsFailure>,
) -> Result<HeadMove, VcsFailure> {
    let before = git.head_place(root)?;
    work(git, root)?;
    let after = git.head_place(root)?;
    Ok(HeadMove { before, after })
}

pub(super) fn tell_undone_commit(flow: &Flow, moved: HeadMove, cx: &mut AsyncWindowContext) {
    let title = "source-control-commit-undone-title";
    tell(flow, moved, FilesGoBack::No, title, cx, |commit, cx| {
        tr_args(
            cx,
            "source-control-commit-undone",
            [("commit", commit.into())],
        )
    });
}

pub(super) fn tell_merged(
    flow: &Flow,
    moved: HeadMove,
    name: &str,
    into: &str,
    cx: &mut AsyncWindowContext,
) {
    let title = "source-control-merge-title";
    let names = [("name", name.into()), ("into", into.into())];
    if moved.before == moved.after {
        let _ = cx.update(|_, cx| {
            let text = tr_args(cx, "source-control-merge-nothing-new", names);
            post_notice(
                cx,
                LogNoticeRequest::new(LogSeverity::Info, tr(cx, title), text),
            );
        });
        return;
    }
    tell(flow, moved, FilesGoBack::Yes, title, cx, |commit, cx| {
        let [name, into] = names;
        let values = [name, into, ("commit", commit.into())];
        tr_args(cx, "source-control-merged", values)
    });
}

fn tell(
    flow: &Flow,
    moved: HeadMove,
    files: FilesGoBack,
    title: &'static str,
    cx: &mut AsyncWindowContext,
    text: impl FnOnce(&str, &App) -> SharedString,
) {
    let HeadMove { before, after } = moved;
    let Some(commit) = before.commit else {
        return;
    };
    let (source_control, root) = (flow.source_control.clone(), flow.root.clone());
    let _ = cx.update(|window, cx| {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|it| it.0.clone()) else {
            return;
        };
        let short: String = commit.chars().take(7).collect();
        let (title, text) = (tr(cx, title), text(&short, cx));
        let window = window.window_handle();
        let undo: ToastAction = Arc::new(move |cx: &mut App| {
            let (source_control, root) = (source_control.clone(), root.clone());
            let (after, commit) = (after.clone(), commit.clone());
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, cx| {
                    let within = (&source_control, Where::Root(&root));
                    Flow::start(within, GO_BACK, window, cx, async move |flow, cx| {
                        let gone_back = change_files(flow, cx, move |git, root| {
                            git.go_back(root, &after, &commit, files)
                        })
                        .await;
                        match gone_back {
                            Err(Stop::Failed(failure))
                                if failure.problem == VcsProblem::ChangedMeanwhile =>
                            {
                                say(cx, LogSeverity::Warning, "source-control-moved-since");
                                Ok(())
                            }
                            other => other,
                        }
                    });
                });
            });
        });
        let undo = ToastButton::new("main-window-undo-from-notice", Some(undo));
        toasts.update(cx, |host, cx| {
            host.push_notice_with_actions(ToastLevel::Success, title, text, vec![undo], cx);
        });
    });
}
