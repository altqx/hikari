use std::path::{Path, PathBuf};

use futures::channel::mpsc;
use gpui::{App, AppContext as _, AsyncApp, Entity};
use hikari_vcs::hosts::discussion::{Discussion, EventKind};
use hikari_vcs::hosts::overview::{Overview, PullRequestRow, ReviewState};
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::hosts::{CheckItem, CreatePullRequest, GitHostClient as _, parse_remote_url};
use hikari_vcs::{
    AskedGit, AskedLine, GitEngine, GitWork, UpstreamDistance, VcsFailure, VcsProblem, WorkAround,
};
use serde_json::{Value, json};

use super::app::KeptFromAi;
use super::service::{SourceControl, SourceControlHandle};
use super::sync::{FETCH, PULL, PUSH};
use crate::pull_requests::{Hosted, Whereabouts, pull_requests};

const CHANGING: &str = "source-control-thread-changes";

struct Found {
    source_control: Entity<SourceControl>,
    root: PathBuf,
    line: Option<AskedLine>,
    is_kept_back: KeptFromAi,
}

fn failed(problem: VcsProblem, message: &str) -> VcsFailure {
    VcsFailure::new(problem, message)
}

/// Does `asked` in the repository it is about, one after the user's own jobs there.
pub async fn do_thread_work(asked: AskedGit, cx: &mut AsyncApp) -> Result<Value, VcsFailure> {
    let work = asked.work.clone();
    let found = cx.update(|cx| find(asked, cx))?;
    match &work {
        GitWork::PullRequests {} => {
            let (at, hosts) = cx.update(|cx| site(&found, cx))?;
            let client = hosts.client(at.instance);
            let head = at.head;
            let read = cx.background_spawn(async move {
                let mut overview = client.overview(&at.repo, head.as_ref(), 1)?;
                client.complete(&at.repo, &mut overview, None)?;
                Ok(overview)
            });
            read.await.map(|overview| list_told(&overview))
        }
        &GitWork::PullRequest { number } => {
            let (at, hosts) = cx.update(|cx| site(&found, cx))?;
            let client = hosts.client(at.instance);
            let read = cx.background_spawn(async move {
                let discussion = client.discussion(&at.repo, number)?;
                let checks = client.checks_of(&at.repo, &discussion.request.head_commit)?;
                Ok((discussion, checks))
            });
            read.await
                .map(|(discussion, checks)| request_told(&discussion, &checks))
        }
        GitWork::CreatePullRequest { .. } => create_pull_request(&found, work, cx).await,
        _ => run(found, work, cx).await,
    }
}

fn find(asked: AskedGit, cx: &App) -> Result<Found, VcsFailure> {
    let none = || {
        let message = "No open folder or file is in a Git repository.";
        failed(VcsProblem::NoRepository, message)
    };
    let source_control = cx.try_global::<SourceControlHandle>().ok_or_else(none)?;
    let source_control = source_control.0.clone();
    let it = source_control.read(cx);
    let of_file = asked.file.as_deref().and_then(|file| it.file_at(file));
    let line = asked
        .line
        .zip(of_file.as_ref())
        .map(|((document, line), (_, path))| AskedLine {
            path: path.clone(),
            document,
            line,
        });
    let is_line_history = matches!(asked.work, GitWork::LineHistory { .. });
    let known = it.repositories();
    let root = if let Some(named) = &asked.repository {
        let named = known.iter().find(|repo| repo.root == *named);
        let message = "No open repository is there. vcs.status lists them.";
        named.ok_or_else(|| failed(VcsProblem::NoRepository, message))?
    } else {
        let of_project = asked.project.as_deref().filter(|_| !is_line_history);
        let of_project = of_project.and_then(|project| {
            let around = known.iter().filter(|repo| project.starts_with(&repo.root));
            let inside = known.iter().filter(|repo| repo.root.starts_with(project));
            around
                .max_by_key(|repo| repo.root.components().count())
                .or_else(|| inside.min_by_key(|repo| repo.root.components().count()))
        });
        of_project
            .or(of_file.map(|(repo, _)| repo))
            .ok_or_else(none)?
    };
    let root = root.root.clone();
    if asked.work.changes_open_files() {
        let unsaved = it.unsaved_documents(&root, cx);
        if !unsaved.is_empty() {
            let names: Vec<&str> = unsaved.iter().map(|it| it.title.as_str()).collect();
            let message = format!("Save these open files first: {}.", names.join(", "));
            return Err(VcsFailure::new(VcsProblem::UnsavedEdits, message));
        }
    }
    let is_kept_back = it.app().kept_from_ai(&root, cx);
    Ok(Found {
        source_control,
        root,
        line,
        is_kept_back,
    })
}

async fn run(found: Found, work: GitWork, cx: &mut AsyncApp) -> Result<Value, VcsFailure> {
    let Found {
        source_control,
        root,
        line,
        is_kept_back,
    } = found;
    let trash = source_control.read_with(cx, |it, _| it.app().trash());
    let wants_list = matches!(work, GitWork::Status {});
    let only_reads = work.only_reads();
    let (doing, reaches_server) = match work {
        GitWork::Fetch {} => (FETCH.doing, true),
        GitWork::Pull { .. } => (PULL.doing, true),
        GitWork::Push {} => (PUSH.doing, true),
        _ => (CHANGING, false),
    };
    let job = move |git: &GitEngine, root: &Path| {
        let around = WorkAround {
            line,
            is_kept_back: &*is_kept_back,
            trash: &*trash,
        };
        work.run(git, root, around)
    };
    let mut told = if only_reads {
        let git = source_control.read_with(cx, |it, cx| it.engine_for(&root, cx));
        let root = root.clone();
        cx.background_spawn(async move { job(&git, &root) }).await?
    } else {
        let (nobody, _) = mpsc::unbounded();
        let running = source_control.update(cx, |it, cx| {
            it.run(&root, doing, reaches_server, nobody, job, cx)
        });
        running.await?
    };
    if wants_list {
        let roots = source_control.read_with(cx, |it, _| {
            let roots = it.repositories().iter();
            roots.map(|repo| json!(repo.root)).collect::<Vec<_>>()
        });
        told["repositories"] = json!(roots);
        told["repository"] = json!(root);
    }
    Ok(told)
}

fn site(found: &Found, cx: &App) -> Result<(Hosted, Hosts), VcsFailure> {
    let sign_in = || {
        let message = "The user isn't signed in to the repository's site. They can sign in under \
Settings › Accounts.";
        failed(VcsProblem::SignInNeeded, message)
    };
    let pull_requests = pull_requests(cx).ok_or_else(sign_in)?;
    match pull_requests.read(cx).whereabouts(&found.root, cx) {
        Some(Whereabouts::At(at)) => {
            let accounts = crate::accounts::accounts(cx).ok_or_else(sign_in)?;
            Ok((*at, accounts.read(cx).hosts().clone()))
        }
        Some(Whereabouts::NoRemote | Whereabouts::NotAtSite) => {
            let message = "The repository isn't at a site with pull requests.";
            Err(failed(VcsProblem::NoRepository, message))
        }
        _ => Err(sign_in()),
    }
}

async fn create_pull_request(
    found: &Found,
    work: GitWork,
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    let GitWork::CreatePullRequest {
        title,
        body,
        target,
        draft,
    } = work
    else {
        unreachable!("the caller matched it");
    };
    let (at, hosts) = cx.update(|cx| site(found, cx))?;
    let branch = found.source_control.read_with(cx, |it, _| {
        let snapshot = it.repository(&found.root)?.snapshot.as_ref()?;
        let branch = snapshot.branches.iter().find(|branch| branch.current)?;
        let upstream = branch.upstream.as_ref()?;
        let is_pushed = matches!(
            upstream.distance,
            UpstreamDistance::Commits { ahead: 0, .. }
        );
        let mut remotes = snapshot.remotes.iter();
        let (name, remote) = remotes.find_map(|remote| {
            let name = upstream
                .name
                .strip_prefix(&remote.name)?
                .strip_prefix('/')?;
            Some((
                name.to_owned(),
                parse_remote_url(&remote.push_url)?.full_path,
            ))
        })?;
        is_pushed.then_some((name, remote))
    });
    let (head_branch, head_repository) = branch.ok_or_else(|| {
        let message = "The current branch isn't pushed with all its commits. Push it first.";
        failed(VcsProblem::NoRef, message)
    })?;
    let client = hosts.client(at.instance);
    let sent = cx.background_spawn(async move {
        let base_branch = match target {
            Some(target) => target,
            None => client.overview(&at.repo, None, 1)?.default_branch,
        };
        let request = CreatePullRequest {
            title,
            body,
            head_branch,
            head_repository: Some(head_repository),
            base_branch,
            draft,
        };
        client.create_pull_request(&at.repo, &request)
    });
    let made = sent.await?;
    cx.update(|cx| {
        if let Some(pull_requests) = pull_requests(cx) {
            pull_requests.update(cx, |it, cx| it.read(&found.root, cx));
        }
    });
    Ok(json!({ "number": made.number, "url": made.url }))
}

fn row_told(row: &PullRequestRow) -> Value {
    let mut told = json!({
        "number": row.number,
        "title": row.title,
        "state": row.state,
        "author": row.author,
        "url": row.url,
        "branch": row.head_branch,
        "target": row.base_branch,
    });
    if let Some(checks) = row.checks {
        told["checks"] = json!(checks);
    }
    if let Some(review) = row.review {
        told["review"] = json!(match review {
            ReviewState::Approved => "approved",
            ReviewState::Approvals { given, needed } if given >= needed => "approved",
            ReviewState::Approvals { .. } => "waiting",
            ReviewState::ChangesRequested => "changes_requested",
        });
    }
    told
}

fn list_told(overview: &Overview) -> Value {
    json!({
        "pullRequests": overview.rows.values().map(row_told).collect::<Vec<_>>(),
        "waiting": overview.waiting,
        "more": overview.has_more,
    })
}

fn request_told(discussion: &Discussion, checks: &[CheckItem]) -> Value {
    let events = discussion.events.iter().map(|event| {
        let (kind, verdict, text) = match &event.kind {
            EventKind::Comment(text) => ("comment", None, text.clone()),
            EventKind::Review { verdict, body } => ("review", Some(verdict), body.clone()),
            EventKind::Commit { commit, summary } => {
                ("commit", None, format!("{commit} {summary}"))
            }
            EventKind::Note(text) => ("note", None, text.clone()),
        };
        let mut told =
            json!({ "author": event.author, "time": event.at, "kind": kind, "text": text });
        if let Some(verdict) = verdict {
            told["verdict"] = json!(verdict);
        }
        told
    });
    let threads = discussion.threads.iter().map(|thread| {
        let comments = thread.comments.iter();
        let comments = comments.map(|it| json!({ "author": it.author, "text": it.body }));
        let mut told = json!({
            "path": thread.path,
            "resolved": thread.is_resolved,
            "outdated": thread.is_outdated,
            "comments": comments.collect::<Vec<_>>(),
        });
        if let Some(line) = thread.line.and_then(|line| line.new.or(line.old)) {
            told["line"] = json!(line);
        }
        told
    });
    let runs = checks.iter().map(|check| {
        let mut told = json!({ "name": check.name, "status": check.status });
        if let Some(url) = &check.url {
            told["url"] = json!(url);
        }
        told
    });
    let mut told = row_told(&discussion.request);
    told["body"] = json!(discussion.body);
    told["events"] = events.collect();
    told["threads"] = threads.collect();
    told["runs"] = runs.collect();
    told
}
