use std::cell::{Cell, RefCell};
use std::ffi::OsString;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, Entity, Global, Subscription, Task};
use notify::{RecommendedWatcher, RecursiveMode, Watcher as _};

use crate::adapters::{SettingsChanged, SettingsEntity};

const RELOAD_DELAY: Duration = Duration::from_millis(150);
const RETRY_DELAYS: [Duration; 6] = [
    Duration::from_secs(1),
    Duration::from_secs(2),
    Duration::from_secs(4),
    Duration::from_secs(8),
    Duration::from_secs(16),
    Duration::from_secs(32),
];

/// Reports each time something changes `settings.toml` on disk.
struct SettingsFileChanges {
    events: mpsc::UnboundedReceiver<()>,
    watcher: Option<RecommendedWatcher>,
}

struct SettingsFileSync {
    // Drop `_reload` before `_watcher`: `notify` drops `tx` on its own thread and wakes a live task.
    _reload: Option<Task<()>>,
    _watcher: Option<RecommendedWatcher>,
    _subscriptions: Vec<Subscription>,
}

impl Global for SettingsFileSync {}

/// Writes every settings change to disk on the next tick and on quit, trying again for a minute
/// when a write fails, and re-reads `settings.toml` 150 ms after something else changes it.
/// Installing twice is a no-op.
pub fn install_settings_file_sync(settings: Entity<SettingsEntity>, cx: &mut App) {
    if cx.has_global::<SettingsFileSync>() {
        return;
    }
    let changes = settings
        .read(cx)
        .settings_file_path()
        .and_then(|path| watch_settings_file(&path));
    sync_settings_file(settings, changes, cx);
}

fn sync_settings_file(
    settings: Entity<SettingsEntity>,
    changes: Option<SettingsFileChanges>,
    cx: &mut App,
) {
    let queued = Rc::new(Cell::new(false));
    let retry = Rc::new(RefCell::new(None));
    let flush_on_change = cx.subscribe(&settings, move |settings, _: &SettingsChanged, cx| {
        if queued.get() || !settings.read(cx).is_dirty() {
            return;
        }
        queued.set(true);
        let (queued, retry) = (queued.clone(), retry.clone());
        cx.defer(move |cx| {
            queued.set(false);
            retry.replace(save_with_retries(settings, cx));
        });
    });
    let quitting = settings.clone();
    let flush_on_quit = cx.on_app_quit(move |cx| {
        quitting.update(cx, |settings, _| settings.flush());
        async {}
    });
    let (watcher, reload) = match changes {
        Some(changes) => (
            changes.watcher,
            Some(reload_on_change(changes.events, settings, cx)),
        ),
        None => (None, None),
    };
    cx.set_global(SettingsFileSync {
        _reload: reload,
        _watcher: watcher,
        _subscriptions: vec![flush_on_change, flush_on_quit],
    });
}

/// Saves now; the returned task keeps trying while something else holds the files.
fn save_with_retries(settings: Entity<SettingsEntity>, cx: &mut App) -> Option<Task<()>> {
    let save = move |cx: &mut App| {
        settings.update(cx, |settings, _| {
            settings.flush();
            !settings.is_dirty()
        })
    };
    if save(cx) {
        return None;
    }
    let executor = cx.background_executor().clone();
    Some(cx.spawn(async move |cx| {
        for delay in RETRY_DELAYS {
            executor.timer(delay).await;
            if cx.update(|cx| save(cx)) {
                break;
            }
        }
    }))
}

fn watch_settings_file(path: &Path) -> Option<SettingsFileChanges> {
    let folder = path.parent()?;
    let name: OsString = path.file_name()?.to_owned();
    let (tx, events) = mpsc::unbounded::<()>();
    // The folder is watched, not the file: an atomic save replaces the file and ends a watch on it.
    let mut watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
        let touches_settings = event.is_ok_and(|event| {
            !event.kind.is_access()
                && event
                    .paths
                    .iter()
                    .any(|p| p.file_name() == Some(name.as_os_str()))
        });
        if touches_settings {
            let _ = tx.unbounded_send(());
        }
    })
    .ok()?;
    watcher.watch(folder, RecursiveMode::NonRecursive).ok()?;
    Some(SettingsFileChanges {
        events,
        watcher: Some(watcher),
    })
}

fn reload_on_change(
    mut events: mpsc::UnboundedReceiver<()>,
    settings: Entity<SettingsEntity>,
    cx: &mut App,
) -> Task<()> {
    let executor = cx.background_executor().clone();
    cx.spawn(async move |cx| {
        while events.next().await.is_some() {
            executor.timer(RELOAD_DELAY).await;
            while events.try_recv().is_ok() {}
            cx.update(|cx| {
                settings.update(cx, |s, cx| {
                    if s.reload_settings(cx).failure.is_none() && s.is_dirty() {
                        s.flush();
                    }
                })
            });
        }
    })
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{SystemTime, UNIX_EPOCH};

    use gpui::{AppContext as _, TestAppContext};
    use hikari_settings::{Defaults, FileStore, FolderLock, WindowId, ids};

    use super::*;

    struct TempFolder(PathBuf);

    impl TempFolder {
        fn new(tag: &str) -> Self {
            let nanos = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let path =
                std::env::temp_dir().join(format!("hk-{tag}-{}-{nanos}", std::process::id()));
            std::fs::create_dir_all(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TempFolder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[gpui::test]
    fn settings_reach_the_disk_on_the_next_tick_and_outside_edits_come_back(
        cx: &mut TestAppContext,
    ) {
        let folder = TempFolder::new("settings-sync");
        let settings = cx.new(|_| SettingsEntity::open_folder(&folder.0, Defaults::default()));
        let (file_changed, events) = mpsc::unbounded();
        let changes = SettingsFileChanges {
            events,
            watcher: None,
        };
        cx.update(|cx| sync_settings_file(settings.clone(), Some(changes), cx));

        settings
            .update(cx, |s, cx| s.set(ids::EDITOR_HIDE_TAGS, true, cx))
            .unwrap();
        settings
            .update(cx, |s, cx| s.set(ids::PROGRAM_LANGUAGE, "pl", cx))
            .unwrap();
        cx.run_until_parked();

        assert!(!settings.read_with(cx, |s, _| s.is_dirty()));
        let mut on_disk = FileStore::open(&folder.0, Defaults::default());
        assert!(on_disk.hub().boolean(ids::EDITOR_HIDE_TAGS, WindowId(0)));
        assert_eq!(on_disk.hub().text(ids::PROGRAM_LANGUAGE, WindowId(0)), "pl");

        on_disk.set(ids::PROGRAM_LANGUAGE, "ko").unwrap();
        assert!(on_disk.flush());
        file_changed.unbounded_send(()).unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(RELOAD_DELAY);
        cx.run_until_parked();

        let language = settings.read_with(cx, |s, _| s.text(ids::PROGRAM_LANGUAGE, WindowId(0)));
        assert_eq!(language, "ko");
    }

    #[gpui::test]
    fn a_change_is_saved_once_another_program_lets_go_of_the_files(cx: &mut TestAppContext) {
        let folder = TempFolder::new("settings-held");
        let settings = cx.new(|_| SettingsEntity::open_folder(&folder.0, Defaults::default()));
        cx.update(|cx| sync_settings_file(settings.clone(), None, cx));
        let saved = || {
            FileStore::open(&folder.0, Defaults::default())
                .hub()
                .text(ids::PROGRAM_LANGUAGE, WindowId(0))
        };

        let held = FolderLock::try_lock(&folder.0).unwrap().unwrap();
        settings
            .update(cx, |s, cx| s.set(ids::PROGRAM_LANGUAGE, "pl", cx))
            .unwrap();
        cx.run_until_parked();
        cx.executor().advance_clock(RETRY_DELAYS[0]);
        cx.run_until_parked();
        assert_ne!(saved(), "pl");

        drop(held);
        cx.executor().advance_clock(RETRY_DELAYS[1]);
        cx.run_until_parked();
        assert_eq!(saved(), "pl");
    }
}
