use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;

use futures::channel::oneshot;
use gpui::{App, AppContext as _, AsyncWindowContext, Entity, Window};
use hikari_settings::WindowId;
use hikari_shell::{
    DialogSpec, InputRequest, LogSeverity, PickRequest, QuickPickItem, ask_for, command_window,
    pick_from, show_dialog,
};
use hikari_vcs::{
    BranchNameProblem, ChangeGroups, ChangedPart, CommitAction, Compared, FileChange, FileMerge,
    FileStatus, FileStatusKind, GitEngine, HssDiffRow, LARGE_FILE_BYTES, LargeFile, RefName,
    RequestedBranch, RequestedFile, StagedAgain, StashEntry, StashedWork, TextHunk, VcsFailure,
    VcsProblem, branch_name_problem, starter_gitignore,
};

use super::app::UnsavedDocument;
use super::changes::{ShownFile, show_changes};
use super::clone::clone_repository;
use super::committer::name_committer;
use super::flow::{Action, Flow, Stop, Where, ask, local, say, show_failure};
use super::merge::{open_first_conflict, open_merge};
use super::questions::{self, LargeFileWays};
use super::rows::Section;
use super::service::{Repository, SourceControl};
use super::sync::{PUSH, push};
use super::text::{tr, tr_name};
use super::way_back::{head_moved_by, tell_merged, tell_undone_commit};
use crate::pull_requests::{main_remote, open_pull_request, pull_requests};

const GITIGNORE: &str = ".gitignore";

const STAGE: Action = local("source-control-staging", "source-control-stage-failed");
const UNSTAGE: Action = local("source-control-unstaging", "source-control-unstage-failed");
const IGNORE: Action = local("source-control-staging", "source-control-ignore-failed");
const DISCARD: Action = local("source-control-discarding", "source-control-discard-failed");
pub(super) const COMMIT: Action =
    local("source-control-committing", "source-control-commit-failed");
const UNDO_COMMIT: Action = local(
    "source-control-undoing-commit",
    "source-control-undo-commit-failed",
);
const REBASE: Action = local("source-control-rebasing", "source-control-rebase-failed");
const SWITCH: Action = local("source-control-switching", "source-control-switch-failed");
const CHECK_OUT: Action = Action {
    reaches_server: true,
    ..SWITCH
};
const CREATE_BRANCH: Action = local(
    "source-control-switching",
    "source-control-create-branch-failed",
);
const RENAME_BRANCH: Action = local(
    "source-control-renaming",
    "source-control-rename-branch-failed",
);
const DELETE_BRANCH: Action = local(
    "source-control-deleting",
    "source-control-delete-branch-failed",
);
const MERGE: Action = local("source-control-merging", "source-control-merge-failed");
const FINISH_MERGE: Action = local(
    "source-control-merging",
    "source-control-merge-finish-failed",
);
const ABORT: Action = local("source-control-aborting", "source-control-abort-failed");
const STASH: Action = local("source-control-stashing", "source-control-stash-failed");
const APPLY_STASH: Action = local(
    "source-control-applying-stash",
    "source-control-apply-stash-failed",
);
const DROP_STASH: Action = local(
    "source-control-deleting",
    "source-control-drop-stash-failed",
);

fn pick_stashed(
    files: Vec<(String, RequestedFile)>,
    title: String,
    (source_control, shell): (Entity<SourceControl>, WindowId),
    root: PathBuf,
    cx: &mut App,
) {
    let items = files.iter().enumerate().map(|(index, (_, file))| {
        let (folder, name) = file.path.rsplit_once('/').unwrap_or(("", &file.path));
        QuickPickItem {
            icon: "changes".to_owned(),
            description: folder.to_owned(),
            ..QuickPickItem::new(index.to_string(), name)
        }
    });
    let request = PickRequest {
        asker: "stashed-file",
        title,
        items: items.collect(),
        ..PickRequest::default()
    };
    let is_one = files.len() == 1;
    let chosen = move |picked: Option<String>, cx: &mut App| {
        let index = picked.and_then(|index| index.parse::<usize>().ok());
        let Some((commit, file)) = index.and_then(|index| files.into_iter().nth(index)) else {
            return;
        };
        let file = ShownFile {
            root,
            path: file.path,
            old_path: file.old_path,
            compared: Compared::Commit(commit),
            is_stashed: true,
        };
        show_changes(&source_control, file, shell, cx);
    };
    if is_one {
        chosen(Some("0".to_owned()), cx);
    } else {
        pick_from(request, chosen, cx);
    }
}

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

#[derive(Clone)]
pub(super) struct PickedPart {
    pub of: Arc<FileChange>,
    pub chosen: ChosenPart,
}

#[derive(Clone)]
pub(super) enum ChosenPart {
    Line([usize; 1]),
    Block(HssDiffRow),
    Hunk([TextHunk; 1]),
}

impl ChosenPart {
    pub fn is_line(&self) -> bool {
        match self {
            Self::Line(_) => true,
            Self::Block(row) => row.old_row.is_some() || row.new_row.is_some(),
            Self::Hunk(_) => false,
        }
    }

    fn for_git(&self) -> ChangedPart<'_> {
        match self {
            Self::Line(rows) => ChangedPart::Lines(rows),
            Self::Block(row) => ChangedPart::Block(row),
            Self::Hunk(hunks) => ChangedPart::Hunks(hunks),
        }
    }
}

fn borrowed(paths: &[String]) -> Vec<&str> {
    paths.iter().map(String::as_str).collect()
}

pub(crate) struct Actions<'a> {
    pub(super) source_control: &'a Entity<SourceControl>,
    pub(super) shell: WindowId,
    root: Option<&'a Path>,
}

impl<'a> Actions<'a> {
    pub fn new(source_control: &'a Entity<SourceControl>, shell: WindowId) -> Self {
        Self {
            source_control,
            shell,
            root: None,
        }
    }

    pub fn in_repository(self, root: &'a Path) -> Self {
        Self {
            root: Some(root),
            ..self
        }
    }

    pub(super) fn within(&self) -> (&'a Entity<SourceControl>, Where<'a>) {
        let place = self.root.map_or(Where::Window(self.shell), Where::Root);
        (self.source_control, place)
    }

    pub(super) fn current<'b>(&self, cx: &'b App) -> Option<&'b Repository> {
        let (source_control, place) = self.within();
        place.repository(source_control.read(cx))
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
            let looks_unmerged = flow
                .job(cx, move |git, root| Ok(git.looks_unmerged(root, &checked)))
                .await?;
            if looks_unmerged {
                ask(cx, |_, cx| questions::resolved_unmerged(&path, cx)).await?;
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
            ask(cx, |_, cx| questions::discard(&paths, cx)).await?;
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
        self.commit_then(None, window, cx);
    }

    pub(super) fn commit_then(&self, branch: Option<String>, window: &Window, cx: &mut App) {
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
                name_committer(flow, cx).await?;
                flow.job(cx, GitEngine::continue_rebase).await
            });
            return;
        }
        let stage_first = button.action == CommitAction::CommitAll;
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            name_committer(flow, cx).await?;
            if stage_first {
                save_unsaved(flow, cx, Unsaved::All).await?;
                stage_all(flow, cx).await?;
            }
            commit_staged(flow, cx, message, false).await?;
            match branch {
                Some(branch) => {
                    flow.turn_to(PUSH);
                    push(flow, cx, &branch).await
                }
                None => Ok(()),
            }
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
                ask(cx, question).await?;
            }
            name_committer(flow, cx).await?;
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
            let has_staged = flow
                .job(cx, |git, root| {
                    Ok(!ChangeGroups::new(&git.status(root)?).staged.is_empty())
                })
                .await?;
            if published_on.is_some() || has_staged {
                ask(cx, |_, cx| {
                    questions::undo_commit(published_on.as_deref(), has_staged, cx)
                })
                .await?;
            }
            let moved = flow
                .job(cx, |git, root| {
                    head_moved_by(git, root, GitEngine::undo_last_commit)
                })
                .await?;
            tell_undone_commit(flow, moved, cx);
            Ok(())
        };
        Flow::start(self.within(), UNDO_COMMIT, window, cx, work);
    }

    pub fn abort(&self, is_merge: bool, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            ask(cx, |_, cx| questions::abort(is_merge, cx)).await?;
            save_unsaved(flow, cx, Unsaved::All).await?;
            flow.job(cx, GitEngine::abort_operation).await
        };
        Flow::start(self.within(), ABORT, window, cx, work);
    }

    pub(super) fn switch_to(&self, target: PickedRef, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            keep_loose_commits(flow, cx).await?;
            change_files(flow, cx, move |git, root| {
                git.switch_to(root, target.for_git())
            })
            .await
        };
        Flow::start(self.within(), SWITCH, window, cx, work);
    }

    pub fn check_out_pull_request(&self, request: RequestedBranch, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            keep_loose_commits(flow, cx).await?;
            change_files(flow, cx, move |git, root| {
                git.check_out_pull_request(root, &request)
            })
            .await
        };
        Flow::start(self.within(), CHECK_OUT, window, cx, work);
    }

    pub fn open_pull_request(&self, window: &mut Window, cx: &mut App) {
        let found = self.current(cx).and_then(|repo| {
            let lists = pull_requests(cx)?.read(cx).lists(&repo.root)?;
            Some((repo.root.clone(), lists.of_branch()?.number))
        });
        if let Some((root, number)) = found {
            open_pull_request(&root, number, self.shell, window, cx);
        }
    }

    pub fn has_pull_request(&self, cx: &App) -> bool {
        let pull_requests = pull_requests(cx);
        let lists = self.current(cx).zip(pull_requests.as_ref());
        lists.is_some_and(|(repo, it)| {
            let lists = it.read(cx).lists(&repo.root);
            lists.is_some_and(|lists| lists.of_branch().is_some())
        })
    }

    pub(super) fn show_changes(&self, section: Section, path: &str, cx: &mut App) {
        let compared = match section {
            Section::Staged => Compared::Staged,
            Section::Changes => Compared::WorkingTree,
            _ => return,
        };
        let file = self
            .current(cx)
            .map(|repo| ShownFile::of_change(repo, path, compared));
        if let Some(file) = file {
            show_changes(self.source_control, file, self.shell, cx);
        }
    }

    pub fn show_changes_of_document(&self, cx: &mut App) {
        let file = self.source_control.read(cx).changes_of_document(self.shell);
        if let Some(file) = file {
            show_changes(self.source_control, file, self.shell, cx);
        }
    }

    pub(super) fn show_stash(&self, stash: &StashEntry, cx: &mut App) {
        let Some(root) = self.current(cx).map(|repo| repo.root.clone()) else {
            return;
        };
        let git = self.source_control.read(cx).engine_for(&root, cx);
        let (at, commit) = (root.clone(), stash.commit.clone());
        let listed = cx.background_spawn(async move { git.files_in_stash(&at, &commit) });
        let (source_control, shell) = (self.source_control.clone(), self.shell);
        let title = stash.message.clone();
        cx.spawn(async move |cx| {
            let files = listed.await;
            cx.update(|cx| match files {
                Ok(files) => pick_stashed(files, title, (source_control, shell), root, cx),
                Err(failure) => show_failure("source-control-stash-show-failed", &failure, cx),
            });
        })
        .detach();
    }

    pub(super) fn site_page(&self, cx: &App) -> Option<String> {
        let remote = main_remote(self.current(cx)?.snapshot.as_ref()?)?;
        let hosts = self.source_control.read(cx).hosts()?;
        let (repository, site) = hosts.find(&remote.fetch_url)?;
        Some(site?.repository_page(&repository))
    }

    pub(super) fn stage_part(&self, part: PickedPart, window: &Window, cx: &mut App) {
        Flow::queue(self.within(), STAGE, window, cx, move |git, root| {
            git.stage_part(root, &part.of, part.chosen.for_git())
        });
    }

    pub(super) fn unstage_part(&self, part: PickedPart, window: &Window, cx: &mut App) {
        Flow::queue(self.within(), UNSTAGE, window, cx, move |git, root| {
            git.unstage_part(root, &part.of, part.chosen.for_git())
        });
    }

    pub(super) fn discard_part(&self, part: PickedPart, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let is_line = part.chosen.is_line();
            ask(cx, |_, cx| questions::discard_part(is_line, cx)).await?;
            save_unsaved(flow, cx, Unsaved::In(&part.of.path)).await?;
            flow.job(cx, move |git, root| {
                git.discard_part(root, &part.of, part.chosen.for_git())
            })
            .await
        };
        Flow::start(self.within(), DISCARD, window, cx, work);
    }

    pub fn pick_branch(&self, window: &Window, cx: &mut App) {
        let Some(snapshot) = self.current(cx).and_then(|repo| repo.snapshot.as_ref()) else {
            return;
        };
        let new_branch = QuickPickItem {
            icon: "branch".to_owned(),
            always_show: true,
            ..QuickPickItem::new("", tr(cx, "source-control-new-branch"))
        };
        let others = snapshot.branches.iter().filter(|branch| !branch.current);
        let others = others.map(|branch| PickedRef::Branch(branch.name.clone()));
        let mut picks: Vec<PickedRef> = others.collect();
        let first_remote = picks.len();
        let remote = snapshot.remote_branches.iter();
        picks.extend(remote.map(|branch| PickedRef::RemoteBranch(branch.name.clone())));

        let rows = picks.iter().enumerate();
        let mut items: Vec<QuickPickItem> = rows
            .map(|(index, pick)| QuickPickItem::new(index.to_string(), pick.name()))
            .collect();
        if first_remote < items.len() {
            let title = tr(cx, "source-control-remote-branches");
            items.insert(first_remote, QuickPickItem::separator(title));
        }
        items.insert(0, new_branch);
        let request = PickRequest {
            asker: "switch-branch",
            title: tr(cx, "source-control-switch-branch").to_string(),
            items,
            ..PickRequest::default()
        };
        let (source_control, shell) = (self.source_control.clone(), self.shell);
        let window = window.window_handle();
        let switch = move |picked: Option<String>, cx: &mut App| {
            let Some(picked) = picked else {
                return;
            };
            let _ = window.update(cx, |_, window, cx| {
                let actions = Actions::new(&source_control, shell);
                match picked.parse::<usize>() {
                    Ok(index) => actions.switch_to(picks[index].clone(), window, cx),
                    Err(_) => actions.new_branch(None, window, cx),
                }
            });
        };
        pick_from(request, switch, cx);
    }

    pub(super) fn new_branch(&self, from: Option<PickedRef>, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let title = "source-control-new-branch-title";
            if from.is_some() {
                keep_loose_commits(flow, cx).await?;
            }
            let name = ask_branch_name(flow, cx, title, "").await?;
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
            let new_name = ask_branch_name(flow, cx, title, &name).await?;
            flow.job(cx, move |git, root| {
                git.rename_branch(root, &name, &new_name)
            })
            .await
        };
        Flow::start(self.within(), RENAME_BRANCH, window, cx, work);
    }

    pub fn delete_branch(&self, name: String, window: &Window, cx: &mut App) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            ask(cx, |_, cx| questions::delete_branch(&name, cx)).await?;
            let merged_only = name.clone();
            let deleted = flow
                .job(cx, move |git, root| {
                    git.delete_branch(root, &merged_only, false)
                })
                .await;
            match deleted {
                Err(Stop::Failed(failure)) if failure.message.contains("not fully merged") => {
                    ask(cx, |_, cx| questions::delete_unmerged_branch(&name, cx)).await?;
                    flow.job(cx, move |git, root| git.delete_branch(root, &name, true))
                        .await
                }
                result => result,
            }
        };
        Flow::start(self.within(), DELETE_BRANCH, window, cx, work);
    }

    pub(super) fn merge(&self, from: PickedRef, window: &Window, cx: &mut App) {
        let Some(into) = self.current(cx).and_then(Repository::head) else {
            return;
        };
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let has_changes = flow
                .job(cx, |git, root| {
                    let entries = git.status(root)?.entries;
                    let is_tracked = |entry: &FileStatus| {
                        !matches!(
                            entry.kind,
                            FileStatusKind::Untracked | FileStatusKind::Ignored
                        )
                    };
                    Ok(entries.iter().any(is_tracked))
                })
                .await?;
            if has_changes {
                ask(cx, |_, cx| {
                    questions::merge_over_changes(from.name(), &into, cx)
                })
                .await?;
            }
            name_committer(flow, cx).await?;
            let name = from.name().to_owned();
            let moved = change_files(flow, cx, move |git, root| {
                head_moved_by(git, root, |git, root| git.merge(root, from.for_git()))
            })
            .await?;
            tell_merged(flow, moved, &name, &into, cx);
            Ok(())
        };
        Flow::start(self.within(), MERGE, window, cx, work);
    }

    pub fn open_merge(&self, path: &str, window: &mut Window, cx: &mut App) {
        if let Some(root) = self.current(cx).map(|repo| repo.root.clone()) {
            open_merge(self.source_control, &root, path, window, cx);
        }
    }

    pub fn finish_merge(
        &self,
        merge: Arc<FileMerge>,
        result: Vec<u8>,
        window: &Window,
        cx: &mut App,
    ) {
        let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
            let unsaved = unsaved_documents(flow, cx)?;
            if unsaved
                .iter()
                .any(|it| Path::new(&it.title) == Path::new(&merge.path))
            {
                say(cx, LogSeverity::Warning, "source-control-merge-unsaved");
                return Err(Stop::ByUser);
            }
            flow.job(cx, move |git, root| git.finish_merge(root, &merge, &result))
                .await
        };
        Flow::start(self.within(), FINISH_MERGE, window, cx, work);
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
            say_whether_staged(cx, staged);
            Ok(())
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

    pub fn clone_repository(&self, window: &Window, cx: &mut App) {
        clone_repository(self.source_control, window, cx);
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
            ask(cx, |_, cx| questions::drop_stash(&message, cx)).await?;
            flow.job(cx, move |git, root| {
                git.stash_drop(root, stash_index(git, root, &commit)?)
            })
            .await
        };
        Flow::start(self.within(), DROP_STASH, window, cx, work);
    }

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
                    cx.update(|cx| show_failure("source-control-start-failed", &failure, cx));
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

async fn stage_all(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let all = flow.job(cx, GitEngine::stage_all).await?;
    if all.staged.is_empty() && !all.media_left_out.is_empty() {
        say(cx, LogSeverity::Info, "source-control-only-media");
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
    let answer = ask(cx, |_, cx| questions::large_files(&files, ways, cx)).await?;
    match &*answer {
        questions::IGNORE => {
            let is_left = flow
                .job(cx, move |git, root| ignore_large_files(git, root, &files))
                .await?;
            if !is_left {
                say(cx, LogSeverity::Info, "source-control-nothing-staged-now");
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

pub(super) fn unsaved_documents(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
) -> Result<Vec<UnsavedDocument>, Stop> {
    let unsaved = cx.update(|_, cx| {
        let app = flow.source_control.read(cx).app();
        app.finish_edits(cx);
        let source_control = flow.source_control.read(cx);
        source_control.unsaved_documents(&flow.root, cx)
    });
    unsaved.map_err(|_| Stop::ByUser)
}

fn say_whether_staged(cx: &mut AsyncWindowContext, staged: StagedAgain) {
    match staged {
        StagedAgain::Yes => {}
        StagedAgain::No => say(cx, LogSeverity::Info, "source-control-not-staged-again"),
    }
}

async fn keep_loose_commits(flow: &Flow, cx: &mut AsyncWindowContext) -> Result<(), Stop> {
    let count = flow.job(cx, GitEngine::commits_on_no_branch).await?;
    if count == 0 {
        return Ok(());
    }
    let answer = ask(cx, |_, cx| questions::loose_commits(count, cx)).await?;
    if answer != questions::NEW_BRANCH {
        return Ok(());
    }
    let title = "source-control-new-branch-title";
    let name = ask_branch_name(flow, cx, title, "").await?;
    flow.job(cx, move |git, root| git.create_branch(root, &name, None))
        .await
}

enum Unsaved<'a> {
    All,
    AllOrStash,
    In(&'a str),
}

async fn save_unsaved(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    which: Unsaved<'_>,
) -> Result<bool, Stop> {
    let can_stash = matches!(which, Unsaved::AllOrStash);
    let app = flow
        .source_control
        .read_with(cx, |source_control, _| source_control.app());
    let mut unsaved = unsaved_documents(flow, cx)?;
    if let Unsaved::In(path) = which {
        unsaved.retain(|document| Path::new(&document.title) == Path::new(path));
    }
    if unsaved.is_empty() {
        return Ok(false);
    }
    let answer = ask(cx, |_, cx| questions::unsaved_work(&unsaved, can_stash, cx)).await?;
    for document in &unsaved {
        let saved = cx.update(|_, cx| app.save_document(document.id, cx));
        if !saved.map_err(|_| Stop::ByUser)?.await {
            return Err(Stop::ByUser);
        }
    }
    Ok(answer == questions::STASH)
}

pub(super) async fn change_files<T: Send + 'static>(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    work: impl FnOnce(&GitEngine, &Path) -> Result<T, VcsFailure> + Send + 'static,
) -> Result<T, Stop> {
    if !save_unsaved(flow, cx, Unsaved::AllOrStash).await? {
        return flow.job(cx, work).await;
    }
    let message = cx
        .update(|_, cx| tr(cx, "source-control-stash-message").to_string())
        .map_err(|_| Stop::ByUser)?;
    let (result, stashed) = flow
        .job(cx, move |git, root| {
            let mut made = None;
            let (result, stashed) = git.with_changes_stashed(root, &message, |git| {
                made = Some(work(git, root)?);
                Ok(())
            });
            Ok((result.map(|()| made), stashed))
        })
        .await?;
    match stashed {
        StashedWork::StillStashed(failure) => {
            say(cx, LogSeverity::Warning, "source-control-still-stashed");
            if failure.problem == VcsProblem::Conflict && result.is_ok() {
                open_first_conflict(flow, cx).await;
            }
        }
        StashedWork::PutBack(staged) => say_whether_staged(cx, staged),
        StashedWork::Nothing => {}
    }
    result?.ok_or(Stop::ByUser)
}

async fn ask_branch_name(
    flow: &Flow,
    cx: &mut AsyncWindowContext,
    title: &'static str,
    old_name: &str,
) -> Result<String, Stop> {
    let branches = flow.source_control.read_with(cx, |it, _| {
        let snapshot = it.repository(&flow.root)?.snapshot.as_ref()?;
        Some(snapshot.branches.clone())
    });
    let branches = branches.unwrap_or_default();
    let keeps = old_name.to_owned();
    let check = move |name: &str, cx: &App| {
        let name = name.trim();
        if name == keeps && !name.is_empty() {
            return None;
        }
        let problem = match branch_name_problem(name, &branches)? {
            BranchNameProblem::NotAllowed => tr(cx, "source-control-branch-name-not-allowed"),
            BranchNameProblem::Taken => tr_name(cx, "source-control-branch-name-taken", name),
            BranchNameProblem::Empty => tr(cx, "explorer-type-a-name"),
        };
        Some(problem.to_string())
    };
    let (answer, answered) = oneshot::channel();
    let asked = cx.update(|window, cx| {
        let request = InputRequest {
            asker: "branch-name",
            title: tr(cx, title).to_string(),
            prompt: tr(cx, "source-control-branch-name").to_string(),
            value: old_name.to_owned(),
            check: Some(Rc::new(check)),
            window: command_window(Some(window), cx),
        };
        let done = move |name: Option<String>, _: &mut App| {
            let _ = answer.send(name);
        };
        ask_for(request, done, cx);
    });
    asked.map_err(|_| Stop::ByUser)?;
    let name = answered.await.ok().flatten().unwrap_or_default();
    let name = name.trim();
    if name.is_empty() || name == old_name {
        return Err(Stop::ByUser);
    }
    Ok(name.to_owned())
}
