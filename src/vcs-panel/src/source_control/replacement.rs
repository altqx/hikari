use std::path::{Path, PathBuf};

use gpui::{App, AsyncWindowContext};
use hikari_document::DocumentId;
use hikari_shell::{
    LogNoticeRequest, LogSeverity, active_shell_window, post_notice, shell_window_handle,
};
use hikari_vcs::{VcsFailure, VcsProblem};

use super::actions::COMMIT;
use super::committer::name_committer;
use super::flow::{Flow, Where};
use super::places::real_path;
use super::service::{Repository, SourceControlHandle};
use super::text::tr;

fn can_commit(repo: &Repository) -> bool {
    !repo.is_busy() && repo.side_bar().is_some_and(|bar| bar.can_commit_files())
}

/// The root of the repository that can commit `document`'s file now.
pub fn repository_to_commit(document: DocumentId, cx: &App) -> Option<PathBuf> {
    let source_control = cx.try_global::<SourceControlHandle>()?.0.read(cx);
    let (repo, _) = source_control.file_of(document)?;
    can_commit(repo).then(|| repo.root.clone())
}

/// Commits that the file `to` replaced the deleted `from`, and says so only when it fails.
/// The active main window asks who is committing when Git doesn't know.
pub fn commit_replacement(
    root: PathBuf,
    from: PathBuf,
    to: PathBuf,
    message: String,
    cx: &mut App,
) {
    let handle = cx.try_global::<SourceControlHandle>();
    let source_control = handle.map(|handle| handle.0.clone()).filter(|it| {
        let repo = it.read(cx).repository(&root);
        repo.is_some_and(can_commit)
    });
    let shell = shell_window_handle(active_shell_window(cx), cx);
    let (Some(source_control), Some(shell)) = (source_control, shell) else {
        let text = tr(cx, "source-control-git-was-busy");
        let title = tr(cx, COMMIT.failed);
        post_notice(cx, LogNoticeRequest::new(LogSeverity::Error, title, text));
        return;
    };
    let work = async move |flow: &Flow, cx: &mut AsyncWindowContext| {
        name_committer(flow, cx).await?;
        flow.job(cx, move |git, root| {
            let (from, to) = (path_in(root, &from)?, path_in(root, &to)?);
            git.commit_replacement(root, &from, &to, &message)
        })
        .await
    };
    let _ = shell.update(cx, |_, window, cx| {
        let within = (&source_control, Where::Root(&root));
        Flow::start(within, COMMIT, window, cx, work);
    });
}

/// The way Git names `file`, which may be deleted, in the repository at `root`.
fn path_in(root: &Path, file: &Path) -> Result<String, VcsFailure> {
    let in_root = || {
        let file = real_path(file.parent()?).join(file.file_name()?);
        let parts = file.strip_prefix(root).ok()?.components();
        let parts = parts.map(|part| part.as_os_str().to_string_lossy());
        Some(parts.collect::<Vec<_>>().join("/"))
    };
    in_root().ok_or_else(|| {
        let message = format!("{} is outside the repository.", file.display());
        VcsFailure::new(VcsProblem::NoFile, message)
    })
}
