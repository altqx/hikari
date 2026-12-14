use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use gpui::{App, BorrowAppContext as _, Entity, Global};
use hikari_document::DocumentId;
use hikari_settings::{SettingValue, WindowId, ids};
use hikari_shell::{
    CommandError, CommandRegistry, SettingsHandle, WorkspaceEntity, WorkspaceHandle,
};
use hikari_workspace::{RecentFiles, RecentKind, is_missing_local_file};
use serde_json::{Value, json};

const SUBMENU: &str = "file-recently-opened-subtitles";
const ROWS: usize = 10;
const RECENT_ROWS: &str = "file.recent_rows";
const OPEN_RECENT: &str = "file.open_recent";

struct Recent {
    files: RecentFiles,
    seen: HashMap<DocumentId, PathBuf>,
}

impl Global for Recent {}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| i64::try_from(d.as_millis()).unwrap_or(i64::MAX))
}

fn missing(path: &str) -> bool {
    is_missing_local_file(path, |p| Path::new(p).exists(), |_| false)
}

/// Qt's `recentSubtitles()`: present files only, labelled "1 name.ass".
fn rows(files: &RecentFiles) -> Vec<String> {
    files
        .entries()
        .iter()
        .filter(|p| !missing(p))
        .take(ROWS)
        .cloned()
        .collect()
}

fn store(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let (paths, opened) = {
        let recent = cx.global::<Recent>();
        (
            recent.files.entries().to_vec(),
            recent.files.opened_records(),
        )
    };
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

/// Rows for the "Recently opened subtitles" submenu provider; empty leaves the static "None" row.
fn submenu_rows(cx: &App) -> Value {
    let rows: Vec<Value> = cx
        .try_global::<Recent>()
        .map(|recent| rows(&recent.files))
        .unwrap_or_default()
        .iter()
        .enumerate()
        .map(|(i, path)| {
            let name = Path::new(path)
                .file_name()
                .map_or_else(|| path.clone(), |n| n.to_string_lossy().into_owned());
            json!({
                "command": OPEN_RECENT,
                "label": format!("{} {name}", i + 1),
                "args": { "path": path },
            })
        })
        .collect();
    json!({ "submenu": SUBMENU, "rows": rows })
}

/// Notes files that gained a destination (opened or saved as) since the last workspace change.
fn note_destinations(workspace: &Entity<WorkspaceEntity>, cx: &mut App) {
    let current: Vec<(DocumentId, PathBuf)> = {
        let ws = workspace.read(cx);
        ws.open_documents()
            .iter()
            .filter_map(|&id| ws.destination(id).map(|p| (id, p.to_path_buf())))
            .collect()
    };
    let mut changed = false;
    cx.update_global::<Recent, _>(|recent, _| {
        recent
            .seen
            .retain(|id, _| current.iter().any(|(c, _)| c == id));
        for (id, path) in current {
            if recent.seen.get(&id) == Some(&path) {
                continue;
            }
            let text = path.to_string_lossy().into_owned();
            let kept = recent.files.opened(&text);
            recent.files.add(text, Some(kept.unwrap_or_else(now_ms)));
            recent.seen.insert(id, path);
            changed = true;
        }
    });
    if changed {
        store(cx);
    }
}

fn open_recent(args: &Value, cx: &mut App) -> Result<Value, CommandError> {
    let path = args
        .get("path")
        .and_then(Value::as_str)
        .filter(|p| !p.is_empty())
        .ok_or_else(|| CommandError::InvalidArgs("file.open_recent needs `path`".into()))?
        .to_owned();
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        let open = ws
            .read(cx)
            .open_documents()
            .iter()
            .copied()
            .find(|&id| ws.read(cx).destination(id) == Some(Path::new(&path)));
        if let Some(id) = open {
            ws.update(cx, |ws, cx| ws.set_active(id, cx));
            return Ok(json!({ "revealed": path }));
        }
    }
    CommandRegistry::dispatch_global("GLOBAL_OPEN_SUBS", &json!({ "file": path }), None, cx)
}

pub(crate) fn install(cx: &mut App) {
    let mut files = RecentFiles::new();
    if let Some(settings) = cx.try_global::<SettingsHandle>() {
        files.load_from_hub(
            settings.0.read(cx).hub(),
            WindowId(0),
            RecentKind::Subtitles,
        );
    }
    cx.set_global(Recent {
        files,
        seen: HashMap::new(),
    });
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.observe(&ws, |ws, cx| note_destinations(&ws, cx))
            .detach();
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(RECENT_ROWS, |_, _, cx| Ok(submenu_rows(cx)));
        reg.register_handler(OPEN_RECENT, |args, _, cx| open_recent(args, cx));
    });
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
