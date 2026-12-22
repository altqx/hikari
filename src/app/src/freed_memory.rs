use std::time::Duration;

use gpui::{App, Global, Task};
use hikari_os_hooks::{cap_arenas, trim_freed_memory};
use hikari_shell::{WorkspaceChanged, WorkspaceHandle};

const QUIET_TIME: Duration = Duration::from_secs(2);
const MAX_ARENAS: i32 = 2;

struct PendingReturn {
    _task: Task<()>,
}

impl Global for PendingReturn {}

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
