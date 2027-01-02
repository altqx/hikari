use std::collections::HashSet;
use std::path::{Path, PathBuf};

use gpui::{App, AsyncWindowContext, SharedString, Window};
use hikari_shell::{LogNoticeRequest, LogSeverity, post_notice};
use hikari_vcs::{
    AttributesCommit, DriversInstalled, GitEngine, LeftBecause, LeftFile,
    install_gitattributes_and_drivers, install_local_drivers,
};

use super::actions::{Actions, unsaved_documents};
use super::committer::name_committer;
use super::flow::{Action, Flow, Stop, ask, say};
use super::questions;
use super::text::{name_list, tr, tr_args, tr_name};

const SET_UP: Action = Action {
    doing: "source-control-setting-up-drivers",
    failed: "source-control-drivers-failed",
    reaches_server: false,
};

impl Actions<'_> {
    pub fn set_up_drivers(&self, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let program = driver_program(flow, cx)?;
            let lines = flow.job(cx, GitEngine::attribute_lines_to_add).await?;
            ask(cx, |_, cx| questions::set_up_drivers(&lines, cx)).await?;
            if !lines.is_empty() {
                name_committer(flow, cx).await?;
            }
            let unsaved = unsaved_documents(flow, cx)?.into_iter();
            let unsaved: HashSet<PathBuf> = unsaved.map(|it| flow.root.join(it.title)).collect();
            let done = flow
                .job(cx, move |git, root| {
                    let has_unsaved_edits = |path: &Path| unsaved.contains(path);
                    install_gitattributes_and_drivers(git, root, &program, &has_unsaved_edits)
                })
                .await?;
            let _ = cx.update(|_, cx| {
                let title = tr(cx, "source-control-drivers-title");
                let parts = outcome(&done, cx);
                let severity = match parts.len() {
                    1 => LogSeverity::Info,
                    _ => LogSeverity::Warning,
                };
                let text = parts.join("\n\n");
                post_notice(cx, LogNoticeRequest::new(severity, title, text));
            });
            Ok(())
        };
        Flow::start(self.within(), SET_UP, window, cx, work);
    }

    pub fn define_drivers(&self, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let program = driver_program(flow, cx)?;
            flow.job(cx, move |git, root| {
                install_local_drivers(git, root, &program)
            })
            .await
        };
        Flow::start(self.within(), SET_UP, window, cx, work);
    }
}

fn driver_program(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<PathBuf, Stop> {
    let app = flow.source_control.read_with(cx, |it, _| it.app());
    app.driver_program().ok_or_else(|| {
        say(
            cx,
            LogSeverity::Warning,
            "source-control-drivers-unavailable",
        );
        Stop::ByUser
    })
}

fn outcome(done: &DriversInstalled, cx: &App) -> Vec<SharedString> {
    let mut parts = vec![tr(cx, "source-control-drivers-done")];
    match &done.commit {
        AttributesCommit::NotNeeded | AttributesCommit::Done => {}
        AttributesCommit::LeftWithOtherChanges => {
            parts.push(tr(cx, "source-control-attributes-not-committed"));
        }
        AttributesCommit::Failed(failure) => {
            let reason = failure.message.lines().next().unwrap_or_default();
            parts.push(tr_args(
                cx,
                "source-control-attributes-commit-failed",
                [("reason", reason.into())],
            ));
        }
    }
    let ends = &done.line_ends;
    if !ends.kept_rules.is_empty() {
        let rules = name_list(cx, ends.kept_rules.iter().map(String::as_str));
        parts.push(tr_name(cx, "source-control-attributes-kept", &rules));
    }
    if !ends.left.is_empty() {
        let left: Vec<String> = ends.left.iter().map(|file| left_file(file, cx)).collect();
        let left = name_list(cx, left.iter().map(String::as_str));
        parts.push(tr_name(cx, "source-control-line-ends-left", &left));
    }
    if let Some(problem) = &ends.problem {
        let reason = problem.message.lines().next().unwrap_or_default();
        parts.push(tr_args(
            cx,
            "source-control-line-ends-failed",
            [("reason", reason.into())],
        ));
    }
    parts
}

fn left_file(file: &LeftFile, cx: &App) -> String {
    let why = match file.because {
        LeftBecause::HasChanges => "source-control-left-has-changes",
        LeftBecause::HasUnsavedEdits => "source-control-left-has-unsaved-edits",
        LeftBecause::CheckOutFailed => "source-control-left-failed",
    };
    format!("{} · {}", file.path, tr(cx, why))
}
