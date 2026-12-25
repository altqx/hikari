use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::channel::mpsc;
use futures::future::select;
use gpui::{App, AppContext as _, AsyncApp, Entity};
use hikari_vcs::hosts::discussion::{Discussion, EventKind};
use hikari_vcs::hosts::overview::{Overview, PullRequestRow, ReviewState};
use hikari_vcs::hosts::shared::Hosts;
use hikari_vcs::hosts::{CheckItem, CreatePullRequest, GitHostClient as _, parse_remote_url};
use hikari_vcs::{
    AskedGit, AskedLine, GitEngine, GitWork, SettledWork, TrustMode, UpstreamDistance, VcsFailure,
    VcsProblem, WorkAround, names_for_ai, target_of_request,
};
use serde_json::{Value, json};

use super::app::KeptFromAi;
use super::new_repository::{make_new_repository, settle_new_repository};
use super::service::{SourceControl, SourceControlHandle};
use super::site_work::{checks_told, do_site_work, instances, place_of, settle_site_work};
use super::sync::{FETCH, PULL, PUSH};
use super::text::tr;
use crate::pull_requests::{Hosted, Whereabouts, pull_requests};

const CHANGING: &str = "source-control-thread-changes";
const PLUGIN_CHANGING: &str = "source-control-plugin-changes";
const LONGEST_SEARCH: Duration = Duration::from_secs(10);

/// Whether the one who asked still waits for the work. It isn't begun otherwise.
pub type StillWanted = Arc<dyn Fn() -> bool + Send + Sync>;

struct Found {
    source_control: Entity<SourceControl>,
    root: PathBuf,
    confined_project: Option<PathBuf>,
    line: Option<AskedLine>,
    is_kept_back: KeptFromAi,
    busy: Arc<AtomicBool>,
    by_plugin: bool,
}

fn failed(problem: VcsProblem, message: &str) -> VcsFailure {
    VcsFailure::new(problem, message)
}

pub(super) fn require_wanted(still_wanted: &StillWanted) -> Result<(), VcsFailure> {
    if still_wanted() {
        return Ok(());
    }
    let message = "The one who asked stopped waiting for it.";
    Err(failed(VcsProblem::Cancelled, message))
}

fn require_idle(busy: &AtomicBool) -> Result<(), VcsFailure> {
    if !busy.load(Ordering::SeqCst) {
        return Ok(());
    }
    let message = "The user is changing the repository now. Try again when that is done.";
    Err(failed(VcsProblem::Locked, message))
}

async fn find_repositories(cx: &mut AsyncApp) {
    let found = cx.update(|cx| {
        let source_control = cx.try_global::<SourceControlHandle>()?.0.clone();
        Some(source_control.update(cx, |it, cx| it.find_repositories(cx)))
    });
    if let Some(found) = found {
        select(found, cx.background_executor().timer(LONGEST_SEARCH)).await;
    }
}

/// Reads what `asked` would do now, before the user is asked.
pub async fn settle_thread_work(
    asked: AskedGit,
    cx: &mut AsyncApp,
) -> Result<SettledWork, VcsFailure> {
    if let Some(settled) = cx.update(|cx| settle_new_repository(&asked, cx)) {
        return settled;
    }
    find_repositories(cx).await;
    let work = asked.work.clone();
    let found = cx.update(|cx| find(asked, cx))?;
    let at = if work.is_at_site() {
        Some(cx.update(|cx| site(&found, cx))?)
    } else {
        None
    };
    let default_target = cx.update(|cx| match &work {
        GitWork::CreatePullRequest { target: None, .. } => Some(target_by_default(&found.root, cx)),
        _ => None,
    });
    let root = found.root.clone();
    let git = found
        .source_control
        .read_with(cx, |it, cx| it.engine_for(&root, cx));
    let about = work.clone();
    let settled = cx.background_spawn(async move { about.settle(&git, &root) });
    let mut settled = settled.await?;
    let Some((at, hosts)) = at else {
        return Ok(settled);
    };
    if let GitWork::CreatePullRequest { draft, .. } = &work {
        let into = target_of_request(*draft);
        settled.pin("to", place_of(&at));
        settled.tell("to", place_of(&at));
        match default_target {
            Some(DefaultTarget::Known(target)) => {
                settled.pin("target", &*target);
                settled.tell(into, target);
            }
            Some(DefaultTarget::Unread(text)) => settled.tell(into, text),
            None => {}
        }
    } else {
        settle_site_work(&work, (at, hosts), &mut settled, cx).await?;
    }
    Ok(settled)
}

enum DefaultTarget {
    Known(String),
    /// What to call it while the lists haven't been read.
    Unread(String),
}

fn target_by_default(root: &Path, cx: &App) -> DefaultTarget {
    let pull_requests = pull_requests(cx);
    let lists = pull_requests
        .as_ref()
        .and_then(|it| it.read(cx).lists(root));
    let known = lists.and_then(|lists| Some(lists.overview.as_ref()?.default_branch.clone()));
    match known.filter(|branch| !branch.is_empty()) {
        Some(branch) => DefaultTarget::Known(branch),
        None => DefaultTarget::Unread(tr(cx, "source-control-pr-default-branch").into()),
    }
}

fn open_repositories(cx: &App) -> Value {
    let source_control = cx.try_global::<SourceControlHandle>();
    let open = source_control
        .iter()
        .flat_map(|it| it.0.read(cx).repositories());
    let open = open.map(|repo| {
        let trusted = repo.trust == TrustMode::Trusted;
        let mut told = json!({ "repository": repo.root.to_string_lossy(), "trusted": trusted });
        if let Some(branch) = repo.branch() {
            told["branch"] = json!(branch);
        }
        told
    });
    json!({ "repositories": open.collect::<Vec<_>>() })
}

/// Does `asked` in the repository it is about, one after the user's own jobs there.
pub async fn do_thread_work(
    asked: AskedGit,
    still_wanted: StillWanted,
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    if let Some(made) = make_new_repository(&asked, &still_wanted, cx).await {
        return made;
    }
    find_repositories(cx).await;
    let work = asked.work.clone();
    match work {
        GitWork::Repositories {} => return Ok(cx.update(|cx| open_repositories(cx))),
        GitWork::Instances {} => return Ok(cx.update(|cx| instances(cx))),
        _ => {}
    }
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
            let (discussion, checks) = read.await?;
            let mut told =
                request_told(&discussion, &checks, &|path| found.is_kept_back.keeps(path));
            tell_why(&mut told, &found.is_kept_back, cx);
            Ok(told)
        }
        GitWork::CreatePullRequest { .. } => {
            create_pull_request(&found, work, still_wanted, cx).await
        }
        _ if work.is_at_site() => {
            let at = cx.update(|cx| site(&found, cx))?;
            do_site_work((work, still_wanted), at, found.root, cx).await
        }
        _ => run(found, (work, still_wanted), cx).await,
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
    let project = asked.project.clone();
    let is_line_history = matches!(asked.work, GitWork::LineHistory { .. });
    let known = it.repositories();
    let confined_project = if !asked.by_plugin {
        let proj = asked.project.as_deref().ok_or_else(|| {
            failed(
                VcsProblem::NoRepository,
                "A granted project folder is required for VCS operations.",
            )
        })?;
        let canon = std::fs::canonicalize(proj).map_err(|_| {
            failed(
                VcsProblem::NoRepository,
                "The granted project folder could not be resolved.",
            )
        })?;
        Some(canon)
    } else {
        None
    };
    let allowed_repo = |repo_root: &Path| -> bool {
        match &confined_project {
            Some(canon_proj) => {
                std::fs::canonicalize(repo_root).is_ok_and(|c| c.starts_with(canon_proj))
            }
            None => true,
        }
    };
    let root = if let Some(named) = &asked.repository {
        let named = known
            .iter()
            .find(|repo| repo.root == *named && allowed_repo(&repo.root));
        let message = "No open repository is there. vcs.status lists them.";
        named.ok_or_else(|| failed(VcsProblem::NoRepository, message))?
    } else if confined_project.is_some() {
        let of_file = of_file
            .map(|(repo, _)| repo)
            .filter(|repo| allowed_repo(&repo.root));
        if is_line_history {
            of_file.ok_or_else(none)?
        } else {
            known
                .iter()
                .filter(|repo| allowed_repo(&repo.root))
                .min_by_key(|repo| repo.root.components().count())
                .or(of_file)
                .ok_or_else(none)?
        }
    } else {
        let of_project = asked.project.as_deref().filter(|_| !is_line_history);
        let of_project = of_project.and_then(|project| {
            let around = known.iter().filter(|repo| project.starts_with(&repo.root));
            let inside = known.iter().filter(|repo| repo.root.starts_with(project));
            around
                .max_by_key(|repo| repo.root.components().count())
                .or_else(|| inside.min_by_key(|repo| repo.root.components().count()))
        });
        let names_nothing = asked.project.is_none() && asked.file.is_none();
        let may_guess = asked.by_plugin && names_nothing && !is_line_history;
        match (of_project.or(of_file.map(|(repo, _)| repo)), known) {
            (Some(repo), _) => repo,
            (None, [only]) if may_guess => only,
            (None, [_, _, ..]) if may_guess => {
                let message = "Name one of the open repositories. vcs.repositories lists them.";
                return Err(failed(VcsProblem::NoRepository, message));
            }
            _ => return Err(none()),
        }
    };
    let is_change = !asked.work.only_reads();
    if is_change && root.trust != TrustMode::Trusted {
        let message = "This folder isn't trusted. Only the user can trust it.";
        return Err(failed(VcsProblem::Untrusted, message));
    }
    if is_change && !asked.work.is_at_site() {
        require_idle(&root.busy)?;
    }
    let busy = Arc::clone(&root.busy);
    let root = root.root.clone();
    let is_kept_back = it.app().kept_from_ai(&root, project.as_deref(), cx);
    if asked.work.changes_open_files() {
        let unsaved = it.unsaved_documents(&root, cx);
        if !unsaved.is_empty() {
            let names = names_for_ai(unsaved.iter().map(|it| &*it.title), &|path| {
                is_kept_back.keeps(path)
            });
            let message = format!("Save these open files first: {names}.");
            return Err(VcsFailure::new(VcsProblem::UnsavedEdits, message));
        }
    }
    Ok(Found {
        source_control,
        root,
        confined_project,
        line,
        is_kept_back,
        busy,
        by_plugin: asked.by_plugin,
    })
}

async fn run(
    found: Found,
    (work, still_wanted): (GitWork, StillWanted),
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    let Found {
        source_control,
        root,
        confined_project,
        line,
        is_kept_back,
        busy,
        by_plugin,
    } = found;
    let trash = source_control.read_with(cx, |it, _| it.app().trash());
    let wants_list = matches!(work, GitWork::Status {});
    let only_reads = work.only_reads();
    let (doing, reaches_server) = match work {
        GitWork::Fetch {} => (FETCH.doing, true),
        GitWork::Pull { .. } => (PULL.doing, true),
        GitWork::Push { .. } => (PUSH.doing, true),
        _ if by_plugin => (PLUGIN_CHANGING, false),
        _ => (CHANGING, false),
    };
    let (hidden, looked) = (is_kept_back.clone(), is_kept_back.clone());
    let hides = move |name: &str| hidden.keeps(name);
    let without_kept_names = move |mut failure: VcsFailure| {
        let names = failure
            .message
            .split(|c: char| c.is_whitespace() || "'\"“”:,".contains(c));
        let mut lines = failure.message.lines().map(str::trim);
        let mut quoted = failure.message.split(|c: char| "'\"“”\n".contains(c));
        if { names }.any(&hides) || lines.any(&hides) || quoted.any(&hides) {
            failure.message = "Git refused because of files that are kept from AI.".to_owned();
        }
        failure
    };
    let job = move |git: &GitEngine, root: &Path| {
        require_wanted(&still_wanted)?;
        if !only_reads {
            require_idle(&busy)?;
        }
        if !by_plugin
            && let GitWork::Stage { paths, .. } = &work
            && paths
                .iter()
                .any(|p| is_kept_back.keeps(p) || is_kept_back.keeps(&format!("{p}/")))
        {
            return Err(VcsFailure::new(
                VcsProblem::NoFile,
                "Files kept from AI cannot be staged.",
            ));
        }
        let around = WorkAround {
            line,
            is_kept_back: &|path| is_kept_back.keeps(path),
            trash: &*trash,
        };
        work.run(git, root, around)
    };
    let done = if only_reads {
        let git = source_control.read_with(cx, |it, cx| it.engine_for(&root, cx));
        let root = root.clone();
        let read = cx.background_spawn(async move { job(&git, &root) });
        read.await
    } else {
        let (nobody, _) = mpsc::unbounded();
        let running = source_control.update(cx, |it, cx| {
            it.run(&root, doing, reaches_server, nobody, job, cx)
        });
        running.await
    };
    let mut told = done.map_err(without_kept_names).map_err(|mut failure| {
        if let Some(why) = cx.update(|cx| looked.why(cx)) {
            failure.message = format!("{} {why}", failure.message);
        }
        failure
    })?;
    if only_reads {
        tell_why(&mut told, &looked, cx);
    }
    if wants_list {
        let roots = source_control.read_with(cx, |it, _| {
            it.repositories()
                .iter()
                .filter(|repo| {
                    confined_project.as_ref().is_none_or(|canon_proj| {
                        std::fs::canonicalize(&repo.root).is_ok_and(|c| c.starts_with(canon_proj))
                    })
                })
                .map(|repo| json!(repo.root.to_string_lossy()))
                .collect::<Vec<_>>()
        });
        told["repositories"] = json!(roots);
        told["repository"] = json!(root.to_string_lossy());
    }
    Ok(told)
}

fn tell_why(told: &mut Value, kept: &KeptFromAi, cx: &mut AsyncApp) {
    if let Some(why) = cx.update(|cx| kept.why(cx)) {
        told["leftOutBecause"] = json!(why);
    }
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
    still_wanted: StillWanted,
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    let GitWork::CreatePullRequest {
        title,
        body,
        target,
        draft,
        current,
        to,
    } = work
    else {
        unreachable!("the caller matched it");
    };
    let (at, hosts) = cx.update(|cx| site(found, cx))?;
    let now_on = found.source_control.read_with(cx, |it, _| {
        let status = &it.repository(&found.root)?.snapshot.as_ref()?.status;
        Some(status.branch.head.clone().unwrap_or_default())
    });
    let is_other = |asked: Option<String>, now: &str| asked.is_some_and(|asked| asked != now);
    if is_other(to, &place_of(&at)) || is_other(current, &now_on.unwrap_or_default()) {
        let message = "The repository changed since the user was asked.";
        return Err(failed(VcsProblem::ChangedMeanwhile, message));
    }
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
        require_wanted(&still_wanted)?;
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

fn request_told(
    discussion: &Discussion,
    checks: &[CheckItem],
    is_kept_back: &dyn Fn(&str) -> bool,
) -> Value {
    let events = discussion.events.iter().map(|event| {
        let (kind, verdict, text) = match &event.kind {
            EventKind::Comment(text) => ("comment", None, text.clone()),
            EventKind::Review { verdict, body } => ("review", Some(verdict), body.clone()),
            EventKind::Commit {
                commit, summary, ..
            } => ("commit", None, format!("{commit} {summary}")),
            EventKind::Note(text) => ("note", None, text.clone()),
        };
        let mut told =
            json!({ "author": event.author, "time": event.at, "kind": kind, "text": text });
        if let Some(verdict) = verdict {
            told["verdict"] = json!(verdict);
        }
        told
    });
    let threads = discussion.threads.iter();
    let (kept, shown): (Vec<_>, Vec<_>) = threads.partition(|it| is_kept_back(&it.path));
    let threads = shown.into_iter().map(|thread| {
        let comments = thread.comments.iter();
        let comments = comments.map(|it| json!({ "author": it.author, "text": it.body }));
        let mut told = json!({
            "thread": thread.id,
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
    let mut told = row_told(&discussion.request);
    told["body"] = json!(discussion.body);
    told["events"] = events.collect();
    told["threads"] = threads.collect();
    told["runs"] = json!(checks_told(checks));
    told["leftOut"] = json!(kept.len());
    told
}
