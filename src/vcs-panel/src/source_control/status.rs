use gpui::{App, Entity};
use hikari_settings::WindowId;
use hikari_shell::StatusAction;
use hikari_vcs::hosts::CheckStatus;
use hikari_vcs::{TrustMode, UpstreamDistance};

use super::commands::{FETCH, OPEN_PULL_REQUEST, PULL, PUSH, SHOW, SWITCH_BRANCH, command_rows};
use super::service::{Repository, SourceControl};
use super::text::{tr, tr_args, tr_name};
use crate::pull_requests::{checks_glyph, pull_requests, state_glyph};

/// What the status bar shows of the current repository of `shell`.
pub fn status_actions(
    source_control: &Entity<SourceControl>,
    shell: WindowId,
    cx: &App,
) -> Vec<StatusAction> {
    let Some(repo) = source_control.read(cx).current(shell) else {
        return Vec::new();
    };
    let Some(head) = repo.head() else {
        return Vec::new();
    };
    let mut actions = Vec::new();
    if repo.trust == TrustMode::Untrusted {
        actions.push(StatusAction {
            icon: Some("untrusted"),
            name: tr_name(cx, "source-control-untrusted-banner", &repo.name()),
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
    actions.extend(pull_request(repo, cx));
    actions
}

fn pull_request(repo: &Repository, cx: &App) -> Option<StatusAction> {
    let pull_requests = pull_requests(cx)?;
    let request = pull_requests.read(cx).lists(&repo.root)?.of_branch()?;
    let checks = request.checks.and_then(|checks| checks_glyph(checks, cx));
    let state = checks.map_or(state_glyph(request.state, cx).1, |(_, state, _)| state);
    let values = [
        ("number", request.number.to_string().into()),
        ("title", request.title.as_str().into()),
        ("state", tr(cx, state).to_string().into()),
    ];
    Some(StatusAction {
        icon: Some(checks.map_or("pull-request", |(icon, ..)| icon)),
        text: format!("#{}", request.number).into(),
        name: tr_args(cx, "source-control-pr-status", values),
        is_warning: request.checks == Some(CheckStatus::Failed),
        command: OPEN_PULL_REQUEST,
        ..StatusAction::default()
    })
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
