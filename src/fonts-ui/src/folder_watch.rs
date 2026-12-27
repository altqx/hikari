use std::path::{Path, PathBuf};
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{Context, Task};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

const QUIET_FOR: Duration = Duration::from_secs(1);

/// Watches folders for font files that come, go or change, for as long as it is kept.
pub(crate) struct FolderWatch {
    folders: Vec<PathBuf>,
    // Drop `_task` before `_watcher`: `notify` drops `tx` on its own thread and wakes a live task.
    _task: Task<()>,
    _watcher: RecommendedWatcher,
}

impl FolderWatch {
    pub(crate) fn covers(watch: &Option<Self>, folders: &[PathBuf]) -> bool {
        watch.as_ref().map_or(&[][..], |w| &w.folders) == folders
    }

    /// Calls `changed` once `folders` have been quiet for a second after a change.
    pub(crate) fn new<T: 'static>(
        folders: Vec<PathBuf>,
        cx: &mut Context<T>,
        changed: impl Fn(&mut T, &mut Context<T>) + 'static,
    ) -> Option<Self> {
        let (tx, mut events) = mpsc::unbounded::<()>();
        let mut watcher =
            notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
                if event.is_ok_and(|e| {
                    !e.kind.is_access() && e.paths.iter().any(|p| is_font(p) || is_folder(p))
                }) {
                    let _ = tx.unbounded_send(());
                }
            })
            .ok()?;
        let folders: Vec<PathBuf> = folders
            .into_iter()
            .filter(|folder| watcher.watch(folder, RecursiveMode::NonRecursive).is_ok())
            .collect();
        if folders.is_empty() {
            return None;
        }
        let task = cx.spawn(async move |this, cx| {
            while events.next().await.is_some() {
                loop {
                    cx.background_executor().timer(QUIET_FOR).await;
                    let mut quiet = true;
                    while events.try_recv().is_ok() {
                        quiet = false;
                    }
                    if quiet {
                        break;
                    }
                }
                if this.update(cx, |this, cx| changed(this, cx)).is_err() {
                    return;
                }
            }
        });
        Some(Self {
            folders,
            _task: task,
            _watcher: watcher,
        })
    }
}

/// A path that is gone can't be asked, so any visible name without an extension counts.
fn is_folder(path: &Path) -> bool {
    let hidden = path
        .file_name()
        .is_some_and(|name| name.to_string_lossy().starts_with('.'));
    path.extension().is_none() && !hidden
}

fn is_font(path: &Path) -> bool {
    path.extension().is_some_and(|ext| {
        ["ttf", "otf", "ttc", "otc", "pfb"]
            .iter()
            .any(|font| ext.eq_ignore_ascii_case(font))
    })
}
