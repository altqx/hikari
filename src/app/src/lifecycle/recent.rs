use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, BorrowAppContext as _, Entity, Global, Modifiers, Window};
use hikari_document::DocumentId;
use hikari_os_hooks::is_remote_drive;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, LiteralMenuItem, MenuItem, SettingsHandle, WorkspaceEntity,
    WorkspaceHandle, register_submenu_provider,
};
use hikari_workspace::{RecentFiles, RecentKind, is_missing_local_file};
use serde_json::{Value, json};

use super::dialog_window::tr_args;

const SUBMENU: &str = "file-recently-opened-subtitles";
const ROWS: usize = 10;
const OPEN_RECENT: &str = "file.open_recent";

#[derive(Default)]
struct SeenDestinations(HashMap<DocumentId, PathBuf>);

impl Global for SeenDestinations {}

fn load(cx: &App) -> RecentFiles {
    let mut files = RecentFiles::new();
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        files.load_from_hub(
            settings.0.read(cx).hub(),
            WindowId(0),
            RecentKind::Subtitles,
        );
    }
    files
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn missing(path: &str) -> bool {
    is_missing_local_file(path, |p| Path::new(p).exists(), is_remote_drive)
}

fn present(files: &RecentFiles, limit: usize) -> Vec<String> {
    let present = files.entries().iter().filter(|p| !missing(p));
    present.take(limit).cloned().collect()
}

pub(crate) fn present_recent_subtitles(limit: usize, cx: &App) -> Vec<String> {
    present(&load(cx), limit)
}

fn store(files: &RecentFiles, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let (paths, opened) = (files.entries().to_vec(), files.opened_records());
    settings.update(cx, |s, cx| {
        let _ = s.set(
            RecentKind::Subtitles.paths_setting_id(),
            SettingValue::List(paths),
            cx,
        );
        let _ = s.set(
            RecentKind::Subtitles.opened_setting_id(),
            SettingValue::List(opened),
            cx,
        );
    });
}

fn submenu_rows(cx: &App) -> Vec<MenuItem> {
    present(&load(cx), ROWS)
        .into_iter()
        .enumerate()
        .map(|(i, path)| {
            let name = Path::new(&path)
                .file_name()
                .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            LiteralMenuItem::new(OPEN_RECENT, format!("{} {name}", i + 1))
                .help(tr_args(cx, "main-window-opens", &[("arg1", path.clone())]))
                .args(json!({ "path": path }))
                .enabled(true)
                .into()
        })
        .collect()
}

/// Notes files that gained a destination (opened or saved as) since the last workspace change.
/// A newly opened file waits for the tabs before it that still load, so the list keeps the order of the tabs.
fn note_destinations(workspace: &Entity<WorkspaceEntity>, cx: &mut App) {
    let current: Vec<(DocumentId, PathBuf, bool)> = {
        let ws = workspace.read(cx);
        let mut after_loading_tab = false;
        ws.open_documents()
            .iter()
            .filter_map(|&id| {
                after_loading_tab |= ws.is_loading(id);
                let path = ws.source_file(id)?.to_path_buf();
                Some((id, path, after_loading_tab))
            })
            .collect()
    };
    let gained: Vec<(PathBuf, bool)> =
        cx.update_global::<SeenDestinations, _>(|SeenDestinations(seen), _| {
            seen.retain(|id, _| current.iter().any(|(c, ..)| c == id));
            current
                .into_iter()
                .filter_map(|(id, path, after_loading_tab)| {
                    if after_loading_tab && !seen.contains_key(&id) {
                        return None;
                    }
                    let before = seen.insert(id, path.clone());
                    (before.as_ref() != Some(&path)).then_some((path, before.is_none()))
                })
                .collect()
        });
    if gained.is_empty() {
        return;
    }
    let mut files = load(cx);
    for (path, just_opened) in gained {
        let text = path.to_string_lossy().into_owned();
        let kept = files.opened(&text).filter(|_| !just_opened);
        files.add(text, Some(kept.unwrap_or_else(now_ms)));
    }
    store(&files, cx);
}

/// Ctrl+click shows the file in its folder, as qt-final's `revealRecent`.
fn open_recent(
    args: &Value,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| CommandError::InvalidArgs("file.open_recent needs `path`".into()))?;
    let modifiers = window.as_deref().map(Window::modifiers);
    if modifiers == Some(Modifiers::control()) {
        cx.reveal_path(Path::new(path));
        return Ok(json!({ "revealed": path }));
    }
    CommandRegistry::dispatch_global("GLOBAL_OPEN_SUBS", &json!({ "file": path }), window, cx)
}

pub(crate) fn install(cx: &mut App) {
    cx.set_global(SeenDestinations::default());
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.observe(&ws, |ws, cx| note_destinations(&ws, cx))
            .detach();
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(OPEN_RECENT, open_recent);
    });
    register_submenu_provider(cx, SUBMENU, |cx| submenu_rows(cx));
    register_session_restore(cx);
}

fn session_restore(cx: &App) -> i64 {
    cx.try_global::<SettingsHandle>().map_or(0, |s| {
        s.0.read(cx).integer(ids::SESSION_RESTORE, WindowId(0))
    })
}

fn register_session_restore(cx: &mut App) {
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for mode in 0..3_i64 {
            let id = format!("session.restore.{mode}");
            reg.register_handler(&id, move |_, _, cx| {
                let settings = cx
                    .try_global::<SettingsHandle>()
                    .map(|h| h.0.clone())
                    .ok_or_else(|| CommandError::Execution("settings are not installed".into()))?;
                settings
                    .update(cx, |s, cx| s.set(ids::SESSION_RESTORE, mode, cx))
                    .map_err(|e| CommandError::Execution(format!("{e:?}")))?;
                Ok(json!({ "session_restore": mode }))
            });
            reg.set_checked(&id, move |cx| session_restore(cx) == mode);
        }
    });
}
