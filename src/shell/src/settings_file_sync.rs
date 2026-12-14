use std::cell::Cell;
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

struct SettingsFileSync {
    _watcher: Option<RecommendedWatcher>,
    _reload: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl Global for SettingsFileSync {}

/// Writes every settings change to disk on the next tick and on quit, and re-reads
/// `settings.toml` 150 ms after something else changes it. Installing twice is a no-op.
pub fn install_settings_file_sync(settings: Entity<SettingsEntity>, cx: &mut App) {
    if cx.has_global::<SettingsFileSync>() {
        return;
    }
    let queued = Rc::new(Cell::new(false));
    let flush_on_change = cx.subscribe(&settings, move |settings, _: &SettingsChanged, cx| {
        if queued.get() || !settings.read(cx).is_dirty() {
            return;
        }
        queued.set(true);
        let queued = queued.clone();
        cx.defer(move |cx| {
            queued.set(false);
            settings.update(cx, |settings, _| settings.flush());
        });
    });
    let quitting = settings.clone();
    let flush_on_quit = cx.on_app_quit(move |cx| {
        quitting.update(cx, |settings, _| settings.flush());
        async {}
    });
    let (watcher, reload) = match settings.read(cx).settings_file_path() {
        Some(path) => watch_settings_file(&path, settings, cx),
        None => (None, None),
    };
    cx.set_global(SettingsFileSync {
        _watcher: watcher,
        _reload: reload,
        _subscriptions: vec![flush_on_change, flush_on_quit],
    });
}

fn watch_settings_file(
    path: &Path,
    settings: Entity<SettingsEntity>,
    cx: &mut App,
) -> (Option<RecommendedWatcher>, Option<Task<()>>) {
    let (Some(folder), Some(name)) = (path.parent(), path.file_name()) else {
        return (None, None);
    };
    let name: OsString = name.to_owned();
    let (tx, mut rx) = mpsc::unbounded::<()>();
    // The folder is watched, not the file: an atomic save replaces the file and ends a watch on it.
    let watcher = notify::recommended_watcher(move |event: notify::Result<notify::Event>| {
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
    });
    let Ok(mut watcher) = watcher else {
        return (None, None);
    };
    if watcher.watch(folder, RecursiveMode::NonRecursive).is_err() {
        return (None, None);
    }
    let executor = cx.background_executor().clone();
    let reload = cx.spawn(async move |cx| {
        while rx.next().await.is_some() {
            executor.timer(RELOAD_DELAY).await;
            while rx.try_recv().is_ok() {}
            cx.update(|cx| {
                settings.update(cx, |s, cx| {
                    if s.reload_settings(cx).failure.is_none() && s.is_dirty() {
                        s.flush();
                    }
                })
            });
        }
    });
    (Some(watcher), Some(reload))
}
