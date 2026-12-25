use std::path::{Component, Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use futures::channel::mpsc;
use gpui::{App, AppContext as _, AsyncApp};
use hikari_vcs::{
    AskedGit, GitWork, SettledWork, VcsFailure, VcsProblem, is_folder_name, starter_gitignore,
    without_credentials,
};
use serde_json::{Value, json};

use super::places::{Found, is_too_wide, real_path, repository_around};
use super::service::{CloneRequest, SourceControlHandle};
use super::thread_work::{StillWanted, require_wanted};

const LOOKS_WHETHER_WANTED: Duration = Duration::from_millis(250);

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
    if is_too_wide(&folder) {
        return Err(refused(
            "The Project's folder holds a home folder or a whole drive.",
        ));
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
            let around = folder.parent().map(real_path);
            let opens_as = around
                .zip(folder.file_name())
                .map(|(it, name)| it.join(name));
            let trusted = opens_as.filter(|folder| {
                let source_control = cx.try_global::<SourceControlHandle>();
                source_control.is_some_and(|it| it.0.read(cx).app().is_trusted(folder, cx))
            });
            settled.tell("trusted", trusted.unwrap_or_default().to_string_lossy());
            Some(require_new_folder(folder).map(|()| settled))
        }
        _ => None,
    }
}

async fn start(
    asked: &AskedGit,
    gitignore: bool,
    still_wanted: &StillWanted,
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    require_wanted(still_wanted)?;
    let folder = cx.update(|cx| project_to_start_in(asked, cx))?;
    let searched = cx.update(|cx| -> Result<_, VcsFailure> {
        let source_control = cx.try_global::<SourceControlHandle>().ok_or_else(no_git)?;
        let engine = source_control.0.read(cx).engine_for(&folder, cx);
        let folder = folder.clone();
        Ok(cx.background_spawn(async move { Found::read(&engine, &folder) }))
    });
    if !searched?.await.inside.is_empty() {
        return Err(refused(
            "The Project's folder holds Git repositories already.",
        ));
    }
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

async fn clone(
    address: String,
    folder: PathBuf,
    still_wanted: StillWanted,
    cx: &mut AsyncApp,
) -> Result<Value, VcsFailure> {
    require_wanted(&still_wanted)?;
    require_new_folder(&folder)?;
    let (nobody, _) = mpsc::unbounded();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancels = Arc::clone(&cancel);
    let _watching = cx.spawn(async move |cx| {
        while still_wanted() {
            cx.background_executor().timer(LOOKS_WHETHER_WANTED).await;
        }
        cancels.store(true, Ordering::Relaxed);
    });
    let cloned = cx.update(|cx| -> Result<_, VcsFailure> {
        let source_control = cx.try_global::<SourceControlHandle>().ok_or_else(no_git)?;
        let it = source_control.0.read(cx);
        Ok(it.clone_repository(
            CloneRequest {
                address,
                dest: folder,
                allow_github_clone_app: false,
            },
            nobody,
            cancel,
            |_| {},
            cx,
        ))
    });
    let folder = cloned?.await?;
    Ok(json!({ "repository": folder.to_string_lossy() }))
}

/// `None` when `asked` is about a repository that is there.
pub(super) async fn make_new_repository(
    asked: &AskedGit,
    still_wanted: &StillWanted,
    cx: &mut AsyncApp,
) -> Option<Result<Value, VcsFailure>> {
    match &asked.work {
        GitWork::Init { gitignore } => Some(start(asked, *gitignore, still_wanted, cx).await),
        GitWork::Clone { address, folder } => {
            let still_wanted = Arc::clone(still_wanted);
            Some(clone(address.clone(), folder.clone(), still_wanted, cx).await)
        }
        _ => None,
    }
}
