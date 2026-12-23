use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use futures::channel::mpsc;
use gpui::{App, AsyncApp};
use hikari_vcs::{
    AskedGit, GitWork, SettledWork, VcsFailure, VcsProblem, is_folder_name, starter_gitignore,
    without_credentials,
};
use serde_json::{Value, json};

use super::places::{real_path, repository_around};
use super::service::SourceControlHandle;

fn refused(message: impl Into<String>) -> VcsFailure {
    VcsFailure::new(VcsProblem::Conflict, message)
}

fn no_git() -> VcsFailure {
    VcsFailure::new(VcsProblem::NoGit, "Git isn't available here.")
}

fn project_to_start_in(asked: &AskedGit, cx: &App) -> Result<PathBuf, VcsFailure> {
    let no_project = || VcsFailure::new(VcsProblem::NoRepository, "No Project is open.");
    let folder = real_path(asked.project.as_deref().ok_or_else(no_project)?);
    if repository_around(&folder).is_some() {
        return Err(refused("The Project is in a Git repository already."));
    }
    let source_control = cx.try_global::<SourceControlHandle>().ok_or_else(no_git)?;
    if !source_control.0.read(cx).app().is_trusted(&folder, cx) {
        let message = "This folder isn't trusted. Only the user can trust it.";
        return Err(VcsFailure::new(VcsProblem::Untrusted, message));
    }
    Ok(folder)
}

fn require_new_folder(folder: &Path) -> Result<(), VcsFailure> {
    let is_plain = |part| !matches!(part, Component::ParentDir | Component::CurDir);
    if !folder.is_absolute() || !folder.components().all(is_plain) {
        return Err(refused("Give the full path of the folder, without “..”."));
    }
    let name = folder.file_name().and_then(|name| name.to_str());
    if !name.is_some_and(is_folder_name) {
        return Err(refused("The folder can't have this name."));
    }
    if !folder.parent().is_some_and(Path::is_dir) {
        return Err(refused("The folder around the new one isn't there."));
    }
    if folder.symlink_metadata().is_ok() {
        return Err(refused("Something with this name is there already."));
    }
    Ok(())
}

/// `None` when `asked` is about a repository that is there.
pub(super) fn settle_new_repository(
    asked: &AskedGit,
    cx: &App,
) -> Option<Result<SettledWork, VcsFailure>> {
    match &asked.work {
        GitWork::Init { .. } => {
            Some(project_to_start_in(asked, cx).map(|_| SettledWork::default()))
        }
        GitWork::Clone { address, folder } => {
            let mut settled = SettledWork::default();
            settled.tell("from", without_credentials(address));
            settled.tell("to", folder.to_string_lossy());
            Some(require_new_folder(folder).map(|()| settled))
        }
        _ => None,
    }
}

async fn start(asked: &AskedGit, gitignore: bool, cx: &mut AsyncApp) -> Result<Value, VcsFailure> {
    let folder = cx.update(|cx| project_to_start_in(asked, cx))?;
    let started = cx.update(|cx| -> Result<_, VcsFailure> {
        let source_control = cx.try_global::<SourceControlHandle>().ok_or_else(no_git)?;
        let source_control = source_control.0.clone();
        let gitignore = gitignore.then(starter_gitignore);
        let folder = folder.clone();
        Ok(source_control.update(cx, |it, cx| it.start_repository(folder, gitignore, cx)))
    });
    started?.await?;
    Ok(json!({ "repository": folder.to_string_lossy() }))
}

async fn clone(address: String, folder: PathBuf, cx: &mut AsyncApp) -> Result<Value, VcsFailure> {
    require_new_folder(&folder)?;
    let (nobody, _) = mpsc::unbounded();
    let cloned = cx.update(|cx| -> Result<_, VcsFailure> {
        let source_control = cx.try_global::<SourceControlHandle>().ok_or_else(no_git)?;
        let never = Arc::new(AtomicBool::new(false));
        let it = source_control.0.read(cx);
        Ok(it.clone_repository(address, folder, nobody, never, |_| {}, cx))
    });
    let folder = cloned?.await?;
    Ok(json!({ "repository": folder.to_string_lossy() }))
}

/// `None` when `asked` is about a repository that is there.
pub(super) async fn make_new_repository(
    asked: &AskedGit,
    cx: &mut AsyncApp,
) -> Option<Result<Value, VcsFailure>> {
    match &asked.work {
        GitWork::Init { gitignore } => Some(start(asked, *gitignore, cx).await),
        GitWork::Clone { address, folder } => {
            Some(clone(address.clone(), folder.clone(), cx).await)
        }
        _ => None,
    }
}
