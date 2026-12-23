use std::path::Path;

use gpui::{App, AsyncWindowContext, Entity, SharedString, Window};
use hikari_settings::WindowId;
use hikari_shell::{DialogSpec, LogNoticeRequest, LogSeverity, post_notice, show_dialog};
use hikari_vcs::{
    CommitAction, GitEngine, LARGE_FILE_BYTES, LargeFile, RefName, StagedAgain, StashEntry,
    StashedWork, VcsFailure, VcsProblem, starter_gitignore,
};

use super::flow::{Action, Flow, Stop};
use super::questions::{self, LargeFileWays};
use super::service::{Repository, SourceControl};
use super::text::tr;

const GITIGNORE: &str = ".gitignore";

const STAGE: Action = Action {
    doing: "source-control-staging",
    failed: "source-control-stage-failed",
};
const UNSTAGE: Action = Action {
    doing: "source-control-unstaging",
    failed: "source-control-unstage-failed",
};
const IGNORE: Action = Action {
    doing: "source-control-staging",
    failed: "source-control-ignore-failed",
};
const DISCARD: Action = Action {
    doing: "source-control-discarding",
    failed: "source-control-discard-failed",
};
const COMMIT: Action = Action {
    doing: "source-control-committing",
    failed: "source-control-commit-failed",
};
const UNDO_COMMIT: Action = Action {
    doing: "source-control-undoing-commit",
    failed: "source-control-undo-commit-failed",
};
const REBASE: Action = Action {
    doing: "source-control-rebasing",
    failed: "source-control-rebase-failed",
};
const SWITCH: Action = Action {
    doing: "source-control-switching",
    failed: "source-control-switch-failed",
};
const CREATE_BRANCH: Action = Action {
    doing: "source-control-switching",
    failed: "source-control-create-branch-failed",
};
const RENAME_BRANCH: Action = Action {
    doing: "source-control-renaming",
    failed: "source-control-rename-branch-failed",
};
const DELETE_BRANCH: Action = Action {
    doing: "source-control-deleting",
    failed: "source-control-delete-branch-failed",
};
const MERGE: Action = Action {
    doing: "source-control-merging",
    failed: "source-control-merge-failed",
};
const ABORT: Action = Action {
    doing: "source-control-aborting",
    failed: "source-control-abort-failed",
};
const STASH: Action = Action {
    doing: "source-control-stashing",
    failed: "source-control-stash-failed",
};
const APPLY_STASH: Action = Action {
    doing: "source-control-applying-stash",
    failed: "source-control-apply-stash-failed",
};
const DROP_STASH: Action = Action {
    doing: "source-control-deleting",
    failed: "source-control-drop-stash-failed",
};

/// A branch or tag picked in the side bar.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum PickedRef {
    Branch(String),
    RemoteBranch(String),
    Tag(String),
}

impl PickedRef {
    pub fn name(&self) -> &str {
        match self {
            Self::Branch(name) | Self::RemoteBranch(name) | Self::Tag(name) => name,
        }
    }

    fn for_git(&self) -> RefName<'_> {
        match self {
            Self::Branch(name) => RefName::Branch(name),
            Self::RemoteBranch(name) => RefName::RemoteBranch(name),
            Self::Tag(name) => RefName::Tag(name),
        }
    }
}

fn borrowed(paths: &[String]) -> Vec<&str> {
    paths.iter().map(String::as_str).collect()
}

/// Actions on the current repository of the shell window `shell`.
pub(super) struct Actions<'a> {
    source_control: &'a Entity<SourceControl>,
    shell: WindowId,
}

impl<'a> Actions<'a> {
    pub fn new(source_control: &'a Entity<SourceControl>, shell: WindowId) -> Self {
        Self {
            source_control,
            shell,
        }
    }

    fn within(&self) -> (&'a Entity<SourceControl>, WindowId) {
        (self.source_control, self.shell)
    }

    fn current<'b>(&self, cx: &'b App) -> Option<&'b Repository> {
        self.source_control.read(cx).current(self.shell)
    }

    pub fn stage(&self, paths: Vec<String>, window: &Window, cx: &mut App) {
        Flow::queue(self.within(), STAGE, window, cx, move |git, root| {
            git.stage_files(root, &borrowed(&paths))
        });
    }

    pub fn stage_all(&self, window: &Window, cx: &mut App) {
        Flow::start(self.within(), STAGE, window, cx, async |flow, cx| {
            stage_all(flow, cx).await
        });
    }

    pub fn unstage(&self, paths: Vec<String>, window: &Window, cx: &mut App) {
        Flow::queue(self.within(), UNSTAGE, window, cx, move |git, root| {
            git.unstage_files(root, &borrowed(&paths))
        });
    }

    pub fn unstage_all(&self, window: &Window, cx: &mut App) {
        let Some(repo) = self.current(cx) else {
            return;
        };
        let staged = repo.groups.staged.iter();
        self.unstage(staged.map(|file| file.path.clone()).collect(), window, cx);
    }

    pub fn add_to_gitignore(&self, path: String, window: &Window, cx: &mut App) {
        Flow::queue(self.within(), IGNORE, window, cx, move |git, root| {
            git.add_to_gitignore(root, &[&path])
        });
    }

    pub fn mark_resolved(&self, path: String, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            save_unsaved(flow, cx, Unsaved::In(&path)).await?;
            let checked = path.clone();
            let has_marks = flow
                .job(cx, move |git, root| {
                    Ok(git.has_conflict_marks(root, &checked))
                })
                .await?;
            if has_marks {
                flow.ask(cx, |_, cx| questions::resolved_with_marks(&path, cx))
                    .await?;
            }
            flow.job(cx, move |git, root| git.stage_files(root, &[&path]))
                .await
        };
        Flow::start(self.within(), STAGE, window, cx, work);
    }

    pub fn discard(&self, paths: Vec<String>, window: &Window, cx: &mut App) {
        if paths.is_empty() {
            return;
        }
        let trash = self.source_control.read(cx).app().trash();
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            flow.ask(cx, |_, cx| questions::discard(&paths, cx)).await?;
            flow.job(cx, move |git, root| {
                git.discard(root, &borrowed(&paths), &*trash)
            })
            .await
        };
        Flow::start(self.within(), DISCARD, window, cx, work);
    }

    pub fn discard_all(&self, window: &Window, cx: &mut App) {
        let Some(repo) = self.current(cx) else {
            return;
        };
        let changes = repo.groups.changes.iter();
        let changes = changes.filter(|file| !file.is_submodule);
        self.discard(changes.map(|file| file.path.clone()).collect(), window, cx);
    }

    pub fn commit(&self, window: &Window, cx: &mut App) {
        let Some(repo) = self.current(cx) else {
            return;
        };
        let Some(button) = repo.side_bar().map(|bar| bar.commit_button(&repo.message)) else {
            return;
        };
        if button.blocked.is_some() {
            return;
        }
        let message = repo.message.clone();
        if button.action == CommitAction::ContinueRebase {
            Flow::start(self.within(), REBASE, window, cx, async |flow, cx| {
                flow.job(cx, GitEngine::continue_rebase).await
            });
            return;
        }
        let stage_first = button.action == CommitAction::CommitAll;
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            if stage_first {
                save_unsaved(flow, cx, Unsaved::All).await?;
                stage_all(flow, cx).await?;
            }
            commit_staged(flow, cx, message, false).await
        };
        Flow::start(self.within(), COMMIT, window, cx, work);
    }

    pub fn amend(&self, window: &Window, cx: &mut App) {
        let Some(repo) = self.current(cx) else {
            return;
        };
        let Some(bar) = repo.side_bar().filter(|bar| bar.can_amend(&repo.message)) else {
            return;
        };
        let message = repo.message.clone();
        let published_on = bar.last_commit_is_on().map(str::to_owned);
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            if let Some(upstream) = published_on {
                let question =
                    |_: &mut Window, cx: &mut App| questions::amend_published(&upstream, cx);
                flow.ask(cx, question).await?;
            }
            commit_staged(flow, cx, message, true).await
        };
        Flow::start(self.within(), COMMIT, window, cx, work);
    }

    pub fn undo_last_commit(&self, window: &Window, cx: &mut App) {
        let bar = self.current(cx).and_then(Repository::side_bar);
        let Some(bar) = bar.filter(|bar| bar.can_change_last_commit()) else {
            return;
        };
        let published_on = bar.last_commit_is_on().map(str::to_owned);
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            flow.ask(cx, |_, cx| {
                questions::undo_commit(published_on.as_deref(), cx)
            })
            .await?;
            flow.job(cx, GitEngine::undo_last_commit).await
        };
        Flow::start(self.within(), UNDO_COMMIT, window, cx, work);
    }

    pub fn abort(&self, is_merge: bool, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            flow.ask(cx, |_, cx| questions::abort(is_merge, cx)).await?;
            save_unsaved(flow, cx, Unsaved::All).await?;
            flow.job(cx, GitEngine::abort_operation).await
        };
        Flow::start(self.within(), ABORT, window, cx, work);
    }

    pub fn switch_to(&self, target: PickedRef, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            keep_loose_commits(flow, cx).await?;
            change_files(flow, cx, move |git, root| {
                git.switch_to(root, target.for_git())
            })
            .await
        };
        Flow::start(self.within(), SWITCH, window, cx, work);
    }

    /// Asks for a name, creates the branch at `from` or the current commit, and switches to it.
    pub fn new_branch(&self, from: Option<PickedRef>, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let title = "source-control-new-branch-title";
            let accept = "source-control-new-branch-now";
            if from.is_some() {
                keep_loose_commits(flow, cx).await?;
            }
            let name = ask_branch_name(flow, cx, title, accept, "").await?;
            change_files(flow, cx, move |git, root| {
                git.create_branch(root, &name, from.as_ref().map(PickedRef::for_git))?;
                git.switch_branch(root, &name)
            })
            .await
        };
        Flow::start(self.within(), CREATE_BRANCH, window, cx, work);
    }

    pub fn rename_branch(&self, name: String, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let title = "source-control-rename-branch-title";
            let accept = "source-control-rename-branch-now";
            let new_name = ask_branch_name(flow, cx, title, accept, &name).await?;
            flow.job(cx, move |git, root| {
                git.rename_branch(root, &name, &new_name)
            })
            .await
        };
        Flow::start(self.within(), RENAME_BRANCH, window, cx, work);
    }

    pub fn delete_branch(&self, name: String, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            flow.ask(cx, |_, cx| questions::delete_branch(&name, cx))
                .await?;
            let merged_only = name.clone();
            let deleted = flow
                .job(cx, move |git, root| {
                    git.delete_branch(root, &merged_only, false)
                })
                .await;
            match deleted {
                Err(Stop::Failed(failure)) if failure.message.contains("not fully merged") => {
                    flow.ask(cx, |_, cx| questions::delete_unmerged_branch(&name, cx))
                        .await?;
                    flow.job(cx, move |git, root| git.delete_branch(root, &name, true))
                        .await
                }
                result => result,
            }
        };
        Flow::start(self.within(), DELETE_BRANCH, window, cx, work);
    }

    pub fn merge(&self, from: PickedRef, window: &Window, cx: &mut App) {
        let Some(into) = self.current(cx).and_then(Repository::head) else {
            return;
        };
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            flow.ask(cx, |_, cx| questions::merge(from.name(), &into, cx))
                .await?;
            change_files(flow, cx, move |git, root| git.merge(root, from.for_git())).await
        };
        Flow::start(self.within(), MERGE, window, cx, work);
    }

    pub fn stash(&self, staged_only: bool, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            save_unsaved(flow, cx, Unsaved::All).await?;
            flow.job(cx, move |git, root| git.stash_push(root, None, staged_only))
                .await
        };
        Flow::start(self.within(), STASH, window, cx, work);
    }

    pub fn apply_stash(&self, stash: &StashEntry, pop: bool, window: &Window, cx: &mut App) {
        let commit = stash.commit.clone();
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            save_unsaved(flow, cx, Unsaved::All).await?;
            let staged = flow
                .job(cx, move |git, root| {
                    git.stash_apply(root, stash_index(git, root, &commit)?, pop)
                })
                .await?;
            say_whether_staged(flow, cx, staged)
        };
        Flow::start(self.within(), APPLY_STASH, window, cx, work);
    }

    pub fn apply_latest_stash(&self, pop: bool, window: &Window, cx: &mut App) {
        let bar = self.current(cx).and_then(Repository::side_bar);
        let latest = bar.and_then(|bar| bar.latest_stash().cloned());
        if let Some(stash) = latest {
            self.apply_stash(&stash, pop, window, cx);
        }
    }

    pub fn refresh(&self, cx: &App) {
        self.source_control.read(cx).refresh(self.shell);
    }

    pub fn show_in_folder(&self, cx: &App) {
        if let Some(repo) = self.current(cx) {
            cx.reveal_path(&repo.root);
        }
    }

    pub fn drop_stash(&self, stash: &StashEntry, window: &Window, cx: &mut App) {
        let (commit, message) = (stash.commit.clone(), stash.message.clone());
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            flow.ask(cx, |_, cx| questions::drop_stash(&message, cx))
                .await?;
            flow.job(cx, move |git, root| {
                git.stash_drop(root, stash_index(git, root, &commit)?)
            })
            .await
        };
        Flow::start(self.within(), DROP_STASH, window, cx, work);
    }

    /// Asks about the `.gitignore`, then makes the project folder a repository.
    pub fn start_repository(&self, window: &mut Window, cx: &mut App) {
        let Some(folder) = self
            .source_control
            .read(cx)
            .folder(self.shell)
            .map(Path::to_path_buf)
        else {
            return;
        };
        let gitignore = starter_gitignore();
        let source_control = self.source_control.clone();
        let question = questions::start_repository(&gitignore, cx);
        let spec: DialogSpec = question.on_close(move |button, cx| {
            let gitignore = match button {
                Some(questions::GO) => Some(gitignore),
                Some(questions::WITHOUT_IGNORE_FILE) => None,
                _ => return,
            };
            let started =
                source_control.update(cx, |it, cx| it.start_repository(folder, gitignore, cx));
            cx.spawn(async move |cx| {
                if let Err(failure) = started.await {
                    cx.update(|cx| {
                        let title = tr(cx, "source-control-start-failed");
                        let reason = failure.message.lines().next().unwrap_or("");
                        let notice = LogNoticeRequest::new(LogSeverity::Error, title, reason);
                        post_notice(cx, notice.details(&*failure.message));
                    });
                }
            })
            .detach();
        });
        show_dialog(window, cx, spec);
    }
}

fn stash_index(git: &GitEngine, root: &Path, commit: &str) -> Result<usize, VcsFailure> {
    let stashes = git.stashes(root)?;
    let stash = stashes.iter().find(|stash| stash.commit == commit);
    stash
        .map(|stash| stash.index)
        .ok_or_else(|| VcsFailure::new(VcsProblem::NoRef, "The stash isn't there any more."))
}

fn say(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    severity: LogSeverity,
    id: &'static str,
) -> Result<(), Stop> {
    let text: SharedString = cx.update(|_, cx| tr(cx, id)).map_err(|_| Stop::ByUser)?;
    flow.say(cx, severity, text);
    Ok(())
}

async fn stage_all(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let all = flow.job(cx, GitEngine::stage_all).await?;
    if all.staged.is_empty() && !all.media_left_out.is_empty() {
        say(flow, cx, LogSeverity::Info, "source-control-only-media")?;
        return Err(Stop::ByUser);
    }
    Ok(())
}

async fn commit_staged(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    message: String,
    amend: bool,
) -> Result<(), Stop> {
    settle_large_files(flow, cx).await?;
    let text = message.clone();
    flow.job(cx, move |git, root| git.commit(root, &text, amend))
        .await?;
    flow.source_control.update(cx, |it, cx| {
        let is_same = it
            .repository(&flow.root)
            .is_some_and(|repo| repo.message == message);
        if is_same {
            it.set_message(&flow.root, String::new(), cx);
        }
    });
    Ok(())
}

async fn settle_large_files(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let (files, ways) = flow
        .job(cx, |git, root| {
            let files = git.large_staged_files(root, LARGE_FILE_BYTES)?;
            if files.is_empty() {
                return Ok((files, LargeFileWays::default()));
            }
            let entries = git.status(root)?.entries;
            let is_new = |file: &LargeFile| {
                let mut entries = entries.iter();
                entries.any(|entry| entry.path == file.path && entry.index_status == 'A')
            };
            let ways = LargeFileWays {
                can_ignore: files.iter().all(is_new),
                has_lfs: git.has_lfs(root),
            };
            Ok((files, ways))
        })
        .await?;
    if files.is_empty() {
        return Ok(());
    }
    let answer = flow
        .ask(cx, |_, cx| questions::large_files(&files, ways, cx))
        .await?;
    match &*answer {
        questions::IGNORE => {
            let is_left = flow
                .job(cx, move |git, root| ignore_large_files(git, root, &files))
                .await?;
            if !is_left {
                say(
                    flow,
                    cx,
                    LogSeverity::Info,
                    "source-control-nothing-staged-now",
                )?;
                return Err(Stop::ByUser);
            }
            Ok(())
        }
        questions::USE_LFS => {
            flow.job(cx, move |git, root| {
                files
                    .iter()
                    .try_for_each(|file| git.track_with_lfs(root, &file.path))
            })
            .await
        }
        _ => Ok(()),
    }
}

/// Takes `files` out of the commit and says whether something is still in it.
fn ignore_large_files(
    git: &GitEngine,
    root: &Path,
    files: &[LargeFile],
) -> Result<bool, VcsFailure> {
    let paths: Vec<&str> = files.iter().map(|file| &*file.path).collect();
    let had_changes = git
        .status(root)?
        .entries
        .iter()
        .any(|entry| entry.path == GITIGNORE);
    git.unstage_files(root, &paths)?;
    git.add_to_gitignore(root, &paths)?;
    if !had_changes {
        git.stage_files(root, &[GITIGNORE])?;
    }
    let groups = hikari_vcs::ChangeGroups::new(&git.status(root)?);
    Ok(!groups.staged.is_empty())
}

fn say_whether_staged(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    staged: StagedAgain,
) -> Result<(), Stop> {
    match staged {
        StagedAgain::Yes => Ok(()),
        StagedAgain::No => say(
            flow,
            cx,
            LogSeverity::Info,
            "source-control-not-staged-again",
        ),
    }
}

/// Offers a branch for commits that only a detached HEAD holds, before something leaves it.
async fn keep_loose_commits(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let count = flow.job(cx, GitEngine::commits_on_no_branch).await?;
    if count == 0 {
        return Ok(());
    }
    let answer = flow
        .ask(cx, |_, cx| questions::loose_commits(count, cx))
        .await?;
    if answer != questions::NEW_BRANCH {
        return Ok(());
    }
    let title = "source-control-new-branch-title";
    let accept = "source-control-new-branch-now";
    let name = ask_branch_name(flow, cx, title, accept, "").await?;
    flow.job(cx, move |git, root| git.create_branch(root, &name, None))
        .await
}

/// Which unsaved documents of the repository to ask about.
enum Unsaved<'a> {
    All,
    /// All, with a stash as another way.
    AllOrStash,
    In(&'a str),
}

/// Saves the repository's unsaved documents if the user agrees. True when the changes should go
/// into a stash meanwhile.
async fn save_unsaved(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    which: Unsaved<'_>,
) -> Result<bool, Stop> {
    let can_stash = matches!(which, Unsaved::AllOrStash);
    let app = flow
        .source_control
        .read_with(cx, |source_control, _| source_control.app());
    let mut unsaved = cx
        .update(|_, cx| {
            app.finish_edits(cx);
            flow.source_control
                .read(cx)
                .unsaved_documents(&flow.root, cx)
        })
        .map_err(|_| Stop::ByUser)?;
    if let Unsaved::In(path) = which {
        unsaved.retain(|document| Path::new(&document.title) == Path::new(path));
    }
    if unsaved.is_empty() {
        return Ok(false);
    }
    let answer = flow
        .ask(cx, |_, cx| questions::unsaved_work(&unsaved, can_stash, cx))
        .await?;
    for document in &unsaved {
        let saved = cx.update(|_, cx| app.save_document(document.id, cx));
        if !saved.map_err(|_| Stop::ByUser)?.await {
            return Err(Stop::ByUser);
        }
    }
    Ok(answer == questions::STASH)
}

async fn change_files(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    work: impl FnOnce(&GitEngine, &Path) -> Result<(), VcsFailure> + Send + 'static,
) -> Result<(), Stop> {
    if !save_unsaved(flow, cx, Unsaved::AllOrStash).await? {
        return flow.job(cx, work).await;
    }
    let message = cx
        .update(|_, cx| tr(cx, "source-control-stash-message").to_string())
        .map_err(|_| Stop::ByUser)?;
    let (result, stashed) = flow
        .job(cx, move |git, root| {
            Ok(git.with_changes_stashed(root, &message, |git| work(git, root)))
        })
        .await?;
    match stashed {
        StashedWork::StillStashed(_) => say(
            flow,
            cx,
            LogSeverity::Warning,
            "source-control-still-stashed",
        )?,
        StashedWork::PutBack(staged) => say_whether_staged(flow, cx, staged)?,
        StashedWork::Nothing => {}
    }
    Ok(result?)
}

async fn ask_branch_name(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    title: &'static str,
    accept: &'static str,
    name: &str,
) -> Result<String, Stop> {
    let mut asked = None;
    let branches = flow.source_control.read_with(cx, |it, _| {
        let snapshot = it.repository(&flow.root)?.snapshot.as_ref()?;
        Some(snapshot.branches.clone())
    });
    flow.ask(cx, |window, cx| {
        let (spec, body) = questions::branch_name(
            title,
            accept,
            name,
            branches.unwrap_or_default(),
            window,
            cx,
        );
        asked = Some(body);
        spec
    })
    .await?;
    let name = asked.map(|body| body.read_with(cx, |body, cx| body.text(cx)));
    name.ok_or(Stop::ByUser)
}
