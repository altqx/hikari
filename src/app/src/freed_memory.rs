use std::time::Duration;

use gpui::{App, Global, Task};
use hikari_os_hooks::{MemoryPressureWatcher, cap_arenas, trim_freed_memory};
use hikari_shell::{WorkspaceChanged, WorkspaceHandle};
use hikari_theme::IconBridge;

const QUIET_TIME: Duration = Duration::from_secs(2);
const MAX_ARENAS: i32 = 2;

struct PendingReturn {
    _task: Task<()>,
}

impl Global for PendingReturn {}

struct PressureWatcherGlobal {
    _watcher: MemoryPressureWatcher,
    _task: Task<()>,
}

impl Global for PressureWatcherGlobal {}

/// Must run before the first thread starts: glibc gives every new thread an arena until the cap is set.
pub(crate) fn limit_arenas() {
    if std::env::var_os("MALLOC_ARENA_MAX").is_none() {
        cap_arenas(MAX_ARENAS);
    }
}

pub(crate) fn return_on_close(cx: &mut App) {
    let workspace = cx.global::<WorkspaceHandle>().0.clone();
    cx.subscribe(&workspace, |_, event: &WorkspaceChanged, cx| {
        if matches!(event, WorkspaceChanged::Closed(_)) {
            return_soon(cx);
        }
    })
    .detach();
    watch_memory_pressure(cx);
}

fn handle_memory_pressure(cx: &mut App) {
    if let Some(icons) = IconBridge::try_global(cx) {
        icons.clear_cache();
    }
    cx.background_executor()
        .spawn(async {
            trim_freed_memory();
        })
        .detach();
}

fn watch_memory_pressure(cx: &mut App) {
    let (mut tx, mut rx) = futures::channel::mpsc::channel(4);
    let watcher = MemoryPressureWatcher::start(move |level| {
        let _ = tx.try_send(level);
    });
    if !watcher.is_active() {
        return;
    }
    let task = cx.spawn(async move |cx| {
        use futures::StreamExt;
        while rx.next().await.is_some() {
            cx.update(handle_memory_pressure);
        }
    });
    cx.set_global(PressureWatcherGlobal {
        _watcher: watcher,
        _task: task,
    });
}

/// Runs once, `QUIET_TIME` after the last call.
pub(crate) fn return_soon(cx: &mut App) {
    let executor = cx.background_executor().clone();
    let task = cx.background_executor().spawn(async move {
        executor.timer(QUIET_TIME).await;
        trim_freed_memory();
    });
    cx.set_global(PendingReturn { _task: task });
}
