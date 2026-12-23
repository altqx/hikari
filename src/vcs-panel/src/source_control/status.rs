use gpui::App;
use hikari_settings::WindowId;
use hikari_shell::StatusAction;
use hikari_vcs::{TrustMode, UpstreamDistance};

use super::commands::{FETCH, PULL, PUSH, SHOW, SWITCH_BRANCH, command_rows};
use super::service::{Repository, SourceControl};
use super::text::{tr, tr_args, tr_name};

/// What the status bar shows of the current repository of `shell`.
pub fn status_actions(
    source_control: &SourceControl,
    shell: WindowId,
    cx: &App,
) -> Vec<StatusAction> {
    let Some(repo) = source_control.current(shell) else {
        return Vec::new();
    };
    let Some(head) = repo.head() else {
        return Vec::new();
    };
    let mut actions = Vec::new();
    if repo.trust == TrustMode::Untrusted {
        actions.push(StatusAction {
            icon: Some("untrusted"),
            name: tr(cx, "source-control-untrusted-banner"),
            is_warning: true,
            command: SHOW,
            ..StatusAction::default()
        });
    }
    actions.push(StatusAction {
        icon: Some("branch"),
        name: tr_name(cx, "source-control-switch-branch-tooltip", &head),
        text: head.into(),
        command: SWITCH_BRANCH,
        ..StatusAction::default()
    });
    let (ahead, behind) = distance(repo);
    let is_syncing = repo.is_syncing();
    if ahead > 0 || behind > 0 || is_syncing {
        let counts = [(behind, '↓'), (ahead, '↑')];
        let counts = counts.into_iter().filter(|(count, _)| *count > 0);
        let text: Vec<String> = counts
            .map(|(count, arrow)| format!("{arrow}{count}"))
            .collect();
        let values = [("ahead", ahead.into()), ("behind", behind.into())];
        actions.push(StatusAction {
            icon: is_syncing.then_some("sync"),
            text: text.join(" ").into(),
            name: tr_args(cx, "source-control-ahead-and-behind", values),
            is_busy: is_syncing,
            menu: command_rows(&[PULL, PUSH, FETCH], source_control, shell, cx),
            command: SHOW,
            ..StatusAction::default()
        });
    }
    actions
}

fn distance(repo: &Repository) -> (u32, u32) {
    let branches = repo.snapshot.iter().flat_map(|it| &it.branches);
    let current = branches.into_iter().find(|branch| branch.current);
    match current.and_then(|branch| branch.upstream.as_ref()) {
        Some(upstream) => match upstream.distance {
            UpstreamDistance::Commits { ahead, behind } => (ahead, behind),
            UpstreamDistance::Gone => (0, 0),
        },
        None => (0, 0),
    }
}
