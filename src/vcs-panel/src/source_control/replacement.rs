use std::path::{Path, PathBuf};

use futures::channel::mpsc;
use gpui::App;
use hikari_document::DocumentId;
use hikari_shell::{LogNoticeRequest, LogSeverity, post_notice};
use hikari_vcs::{VcsFailure, VcsProblem};

use super::flow::show_failure;
use super::places::real_path;
use super::service::{Repository, SourceControlHandle};
use super::text::tr;

const FAILED: &str = "source-control-commit-failed";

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
    let Some(source_control) = source_control else {
        let text = tr(cx, "source-control-git-was-busy");
        let notice = LogNoticeRequest::new(LogSeverity::Error, tr(cx, FAILED), text);
        post_notice(cx, notice);
        return;
    };
    let (prompts, _) = mpsc::unbounded();
    let committed = source_control.update(cx, |it, cx| {
        it.set_busy(&root, true, cx);
        let doing = "source-control-committing";
        it.run(
            &root,
            doing,
            false,
            prompts,
            move |git, root| {
                let (from, to) = (path_in(root, &from)?, path_in(root, &to)?);
                git.commit_replacement(root, &from, &to, &message)
            },
            cx,
        )
    });
    cx.spawn(async move |cx| {
        let committed = committed.await;
        source_control.update(cx, |it, cx| it.set_busy(&root, false, cx));
        if let Err(failure) = committed {
            cx.update(|cx| show_failure(FAILED, &failure, cx));
        }
    })
    .detach();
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
