mod card;
mod view;

use std::path::Path;

use gpui::{App, AppContext as _, AsyncWindowContext, Entity, SharedString, Window};
use hikari_shell::{LogSeverity, WorkspaceHandle, command_window, open_view_tab};
use hikari_vcs::{ChangeGroups, FileMerge, VcsFailure};

use self::view::MergeView;
use super::flow::{Flow, say, show_failure};
use super::service::SourceControl;

fn tab_key(root: &Path, path: &str) -> SharedString {
    format!("merge:{}", root.join(path).display()).into()
}

fn select_tab(key: &str, cx: &mut App) -> bool {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|it| it.0.clone()) else {
        return false;
    };
    let open = workspace.read(cx).find_view(key);
    open.is_some_and(|tab| workspace.update(cx, |it, cx| it.select_tab(tab.into(), cx)))
}

/// Shows a file in conflict in its Merge tab, or as text when it can only be merged that way.
pub(super) fn open_merge(
    source_control: &Entity<SourceControl>,
    root: &Path,
    path: &str,
    window: &mut Window,
    cx: &mut App,
) {
    if select_tab(&tab_key(root, path), cx) {
        return;
    }
    let git = source_control.read(cx).engine_for(root, cx);
    let source_control = source_control.clone();
    let (root, path) = (root.to_path_buf(), path.to_owned());
    window
        .spawn(cx, async move |cx| {
            let (of, name) = (root.clone(), path.clone());
            let opening = cx.background_spawn(async move {
                let is_there = of.join(&name).exists();
                git.open_merge(&of, &name).map(|merge| (merge, is_there))
            });
            match opening.await {
                Ok((Some(merge), _)) => show(&source_control, &root, merge, cx),
                Ok((None, true)) => {
                    let _ = cx.update(|window, cx| {
                        let app = source_control.read(cx).app();
                        app.open_file(&root.join(&path), window, cx);
                    });
                }
                Ok((None, false)) => {
                    say(cx, LogSeverity::Info, "source-control-merge-file-deleted");
                }
                Err(failure) => {
                    let title = "source-control-merge-cannot-open";
                    let _ = cx.update(|_, cx| show_failure(title, &failure, cx));
                }
            }
        })
        .detach();
}

fn show(
    source_control: &Entity<SourceControl>,
    root: &Path,
    merge: FileMerge,
    cx: &mut AsyncWindowContext,
) {
    let _ = cx.update(|window, cx| {
        let Some(shell) = command_window(Some(&*window), cx) else {
            return;
        };
        let root = root.to_path_buf();
        let view = cx.new(|cx| MergeView::new(source_control.clone(), root, merge, shell, cx));
        open_view_tab(view, shell, cx);
    });
}

/// Opens the Merge tab of the first file in conflict that has one.
pub(super) async fn open_first_conflict(flow: &Flow, cx: &mut AsyncWindowContext) {
    let first = flow
        .job(cx, |git, root| -> Result<Option<FileMerge>, VcsFailure> {
            let conflicts = ChangeGroups::new(&git.status(root)?).conflicts;
            for file in conflicts {
                if let Some(merge) = git.open_merge(root, &file.path)? {
                    return Ok(Some(merge));
                }
            }
            Ok(None)
        })
        .await;
    if let Ok(Some(merge)) = first {
        show(&flow.source_control, &flow.root, merge, cx);
    }
}
