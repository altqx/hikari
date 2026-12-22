use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui::{App, BorrowAppContext as _, Global, Window};
use hikari_ass::load_ass;
use hikari_document::{DocumentId, LoadError, ReloadTarget, StagedOpen, load_ass_file_sync};
use hikari_i18n::FluentArgs;
use hikari_panel_tabs::DocumentTabBar;
use hikari_shell::{
    BarCommand, CommandError, CommandRegistry, I18nHandle, InlineBarAction, InlineBarSeverity,
    InlineBarSpec, PushButtonKind, ToastHandle, ToastLevel, WorkspaceChanged, WorkspaceHandle,
    inline_bar_order, register_inline_bar_source,
};
use hikari_text_encoding::{encoding_label, reopen_encodings, suggested_encoding, utf8_from};
use serde_json::{Value, json};

mod chooser;

use chooser::{Choice, ChoiceRow};

const RELOAD: &str = "app.file_bars.reload";
const KEEP_MINE: &str = "app.file_bars.keep_mine";
const REOPEN_ENCODING: &str = "app.file_bars.reopen_encoding";
const CHOOSE_ENCODING: &str = "app.file_bars.choose_encoding";
const DISMISS_ENCODING: &str = "app.file_bars.dismiss_encoding";
const CHANGED_ON_DISK: &str = "documents.changed_on_disk";
const ACCEPT_FILE_ON_DISK: &str = "documents.accept_file_on_disk";

struct Baseline {
    bytes: Vec<u8>,
    mtime: Option<SystemTime>,
}

/// qt-final's disk-change and encoding bars over the real workspace: the file each tab was
/// read from, whether another program changed it since, and a non-UTF-8 encoding it looks like.
#[derive(Default)]
struct FileBars {
    baselines: HashMap<DocumentId, Baseline>,
    changed: BTreeSet<DocumentId>,
    encodings: HashMap<DocumentId, String>,
}

impl Global for FileBars {}

fn mtime(path: &Path) -> Option<SystemTime> {
    fs::metadata(path).ok()?.modified().ok()
}

fn tr(id: &str, cx: &App) -> String {
    cx.global::<I18nHandle>().0.read(cx).get(id).into_owned()
}

fn tr_args(id: &str, args: &[(&str, &str)], cx: &App) -> String {
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, *value);
    }
    cx.global::<I18nHandle>().0.read(cx).format(id, &fluent)
}

fn warn(title: &str, body: &str, cx: &mut App) {
    let message = format!("{}\n{}", tr(title, cx), tr(body, cx));
    if let Some(toasts) = cx.try_global::<ToastHandle>().map(|t| t.0.clone()) {
        toasts.update(cx, |t, cx| t.push(ToastLevel::Warning, message, None, cx));
    }
}

fn active(cx: &App) -> Option<(DocumentId, PathBuf)> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let id = ws.active_document()?;
    Some((id, ws.destination(id)?.to_path_buf()))
}

fn is_dirty(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session(id, cx).map(|s| s.is_dirty()))
        .unwrap_or(false)
}

fn file_title(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

fn set_baseline(id: DocumentId, path: &Path, bytes: Vec<u8>, cx: &mut App) {
    let mtime = mtime(path);
    let bars = cx.global_mut::<FileBars>();
    bars.baselines.insert(id, Baseline { bytes, mtime });
    bars.changed.remove(&id);
}

fn remember(id: DocumentId, keep_encoding: bool, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let (bytes, path) = {
        let ws = ws.read(cx);
        (
            ws.known_bytes(id).map(<[u8]>::to_vec),
            ws.destination(id).map(Path::to_path_buf),
        )
    };
    let (Some(bytes), Some(path)) = (bytes, path) else {
        return;
    };
    if !keep_encoding {
        let suggestion = suggested_encoding(&bytes);
        let encodings = &mut cx.global_mut::<FileBars>().encodings;
        match suggestion {
            Some(name) => encodings.insert(id, name),
            None => encodings.remove(&id),
        };
    }
    set_baseline(id, &path, bytes, cx);
}

fn on_workspace(change: &WorkspaceChanged, cx: &mut App) {
    match change {
        WorkspaceChanged::Opened(id) => remember(*id, false, cx),
        WorkspaceChanged::Saved(id) => remember(*id, true, cx),
        WorkspaceChanged::Closed(id) => {
            let bars = cx.global_mut::<FileBars>();
            bars.baselines.remove(id);
            bars.changed.remove(id);
            bars.encodings.remove(id);
        }
        WorkspaceChanged::Reference(Some(id)) => {
            if !cx.global::<FileBars>().baselines.contains_key(id) {
                remember(*id, false, cx);
            }
        }
        WorkspaceChanged::Activated(_) => check_external_change(cx),
        WorkspaceChanged::Reference(None) | WorkspaceChanged::TabLabelsChanged => {}
    }
}

/// Qt's `checkExternalChange`: run when the window becomes active and when a tab is shown.
pub fn check_external_change(cx: &mut App) {
    let Some((id, path)) = active(cx) else {
        return;
    };
    let Some(baseline) = cx.global::<FileBars>().baselines.get(&id) else {
        return;
    };
    let Ok(bytes) = fs::read(&path) else {
        return;
    };
    if bytes != baseline.bytes || mtime(&path) != baseline.mtime {
        cx.global_mut::<FileBars>().changed.insert(id);
    }
}

fn severity(dirty: bool) -> InlineBarSeverity {
    if dirty {
        InlineBarSeverity::Warning
    } else {
        InlineBarSeverity::Info
    }
}

fn disk_change_bar(cx: &App) -> Vec<InlineBarSpec> {
    let Some((id, path)) = active(cx) else {
        return Vec::new();
    };
    if !changed_on_disk(id, cx) {
        return Vec::new();
    }
    let dirty = is_dirty(id, cx);
    let text = tr_args(
        if dirty {
            "documents-was-changed-by-another-program-e08f708e"
        } else {
            "documents-was-changed-by-another-program-99e9c497"
        },
        &[("arg1", &file_title(&path))],
        cx,
    );
    vec![InlineBarSpec {
        key: "disk-change-bar".into(),
        severity: severity(dirty),
        icon_role: None,
        text,
        actions: vec![
            InlineBarAction {
                icon_role: Some("refresh".into()),
                label: tr("documents-reload", cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::new(RELOAD),
            },
            InlineBarAction {
                icon_role: None,
                label: tr("documents-keep-mine", cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::new(KEEP_MINE),
            },
        ],
        close: None,
    }]
}

fn encoding_bar(cx: &App) -> Vec<InlineBarSpec> {
    if !DocumentTabBar::shown(cx) {
        return Vec::new();
    }
    let Some((id, path)) = active(cx) else {
        return Vec::new();
    };
    let Some(name) = cx.global::<FileBars>().encodings.get(&id) else {
        return Vec::new();
    };
    let label = encoding_label(name);
    let dirty = is_dirty(id, cx);
    let text = tr_args(
        if dirty {
            "documents-looks-like-not-utf-8-75dc42f0"
        } else {
            "documents-looks-like-not-utf-8-92d3c14c"
        },
        &[("arg1", &file_title(&path)), ("arg2", &label)],
        cx,
    );
    vec![InlineBarSpec {
        key: "encoding-bar".into(),
        severity: severity(dirty),
        icon_role: None,
        text,
        actions: vec![
            InlineBarAction {
                icon_role: Some("refresh".into()),
                label: tr_args("documents-reopen-as", &[("arg1", &label)], cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::with_args(REOPEN_ENCODING, json!({ "encoding": name })),
            },
            InlineBarAction {
                icon_role: None,
                label: tr("documents-other-encoding", cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::new(CHOOSE_ENCODING),
            },
        ],
        close: Some(BarCommand::new(DISMISS_ENCODING)),
    }]
}

fn reload_target(id: DocumentId, cx: &App) -> Option<ReloadTarget> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    Some(ReloadTarget {
        document: id,
        expected_generation: ws.generation(id),
        expected_revision: ws.session(id, cx)?.revision(),
    })
}

fn activate(staged: StagedOpen, cx: &mut App) -> Result<DocumentId, LoadError> {
    let ws = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or(LoadError::UnknownDocument)?;
    ws.update(cx, |ws, cx| ws.activate_staged(staged, cx))
}

fn reload(cx: &mut App) -> Result<Value, CommandError> {
    let Some((id, path)) = active(cx) else {
        return Ok(Value::Null);
    };
    let staged =
        reload_target(id, cx).and_then(|target| load_ass_file_sync(&path, Some(target)).ok());
    let Some(staged) = staged else {
        warn(
            "documents-reload-subtitles",
            "documents-could-not-reload-the-subtitles",
            cx,
        );
        return Ok(Value::Null);
    };
    if let Err(err) = activate(staged, cx) {
        let body = if err == LoadError::StaleTarget {
            "documents-the-subtitles-changed-while-reloading"
        } else {
            "documents-could-not-reload-the-subtitles"
        };
        warn("documents-reload-subtitles", body, cx);
        return Ok(Value::Null);
    }
    remember(id, false, cx);
    Ok(Value::Null)
}

/// Compares the tab's file with what the tab read or saved last, and shows the disk-change bar when it differs. A missing
/// file differs too, without the bar.
pub fn differs_on_disk(id: DocumentId, cx: &mut App) -> bool {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx)) else {
        return false;
    };
    let Some(path) = ws.destination(id) else {
        return false;
    };
    let baseline = cx
        .try_global::<FileBars>()
        .and_then(|b| b.baselines.get(&id));
    let Some(known) = baseline
        .map(|b| b.bytes.as_slice())
        .or_else(|| ws.known_bytes(id))
    else {
        return false;
    };
    let on_disk = fs::read(path).ok();
    let differs = on_disk.as_deref() != Some(known);
    if differs && on_disk.is_some() && cx.has_global::<FileBars>() {
        cx.global_mut::<FileBars>().changed.insert(id);
    }
    differs
}

/// Takes what a save wrote as the tab's baseline at once, for a save that follows before the event arrives.
pub fn saved(id: DocumentId, cx: &mut App) {
    if cx.has_global::<FileBars>() {
        remember(id, true, cx);
    }
}

/// Qt's `changedOnDisk[id]`: another program changed the file since the tab read or saved it.
pub fn changed_on_disk(id: DocumentId, cx: &App) -> bool {
    cx.try_global::<FileBars>()
        .is_some_and(|bars| bars.changed.contains(&id))
}

/// Qt's `acceptFileOnDisk` + `endDiskChange`: takes the file as it is now as the tab's baseline,
/// so the next save writes over it. Returns `false` when the file can't be read.
pub fn accept_file_on_disk(id: DocumentId, cx: &mut App) -> bool {
    let Some(path) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| Some(ws.0.read(cx).destination(id)?.to_path_buf()))
    else {
        return false;
    };
    match fs::read(&path) {
        Ok(bytes) => {
            set_baseline(id, &path, bytes, cx);
            true
        }
        Err(_) => false,
    }
}

fn document_arg(args: &Value) -> Result<DocumentId, CommandError> {
    args["document"]
        .as_u64()
        .map(DocumentId)
        .ok_or_else(|| CommandError::Execution("missing \"document\"".into()))
}

fn keep_mine(cx: &mut App) -> Result<Value, CommandError> {
    let Some((id, _)) = active(cx) else {
        return Ok(Value::Null);
    };
    if !accept_file_on_disk(id, cx) {
        warn("documents-keep-mine", "editor-the-file-changed-on-disk", cx);
    }
    Ok(Value::Null)
}

/// Qt's `reopenWithEncoding`: read the file again as `encoding`; the tab then saves as UTF-8.
fn reopen_with_encoding(encoding: &str, cx: &mut App) -> Result<Value, CommandError> {
    const TITLE: &str = "documents-reopen-with-encoding";
    let Some((id, path)) = active(cx) else {
        return Ok(Value::Null);
    };
    let Ok(raw) = fs::read(&path) else {
        warn(TITLE, "documents-could-not-reload-the-subtitles", cx);
        return Ok(Value::Null);
    };
    let Some(utf8) = utf8_from(&raw, encoding) else {
        warn(TITLE, "documents-the-file-is-not-text-9da21eb4", cx);
        return Ok(Value::Null);
    };
    let Some(target) = reload_target(id, cx) else {
        return Ok(Value::Null);
    };
    let staged = StagedOpen {
        path: path.clone(),
        loaded: load_ass(&utf8),
        file_bytes: raw.clone(),
        replaces: Some(target),
    };
    if activate(staged, cx).is_err() {
        warn(TITLE, "documents-could-not-reload-the-subtitles", cx);
        return Ok(Value::Null);
    }
    if let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id))
    {
        session.update(cx, |doc, cx| doc.update_session(cx, |s| s.mark_unsaved()));
    }
    set_baseline(id, &path, raw, cx);
    cx.global_mut::<FileBars>().encodings.remove(&id);
    Ok(Value::Null)
}

/// Qt's `chooseReopenEncoding`: every reopen encoding, the detected one first.
/// Qt's `chooseReopenEncoding`: the detected encoding first, then the rest, in a list dialog.
fn choose_encoding(window: &mut Window, cx: &mut App) {
    let Some((id, _)) = active(cx) else {
        return;
    };
    let Some(dialogs) = crate::chrome::dialog_host(cx) else {
        return;
    };
    let suggested = cx.global::<FileBars>().encodings.get(&id).and_then(|name| {
        reopen_encodings()
            .iter()
            .find(|e| e.name.eq_ignore_ascii_case(name))
    });
    let encodings: Vec<_> = suggested
        .into_iter()
        .chain(
            reopen_encodings()
                .iter()
                .filter(|e| suggested.is_none_or(|s| s.name != e.name)),
        )
        .collect();
    let detected = tr("documents-detected-8ec519ed", cx);
    let rows = encodings
        .iter()
        .enumerate()
        .map(|(i, e)| ChoiceRow {
            text: e.label.to_owned(),
            detail: if i == 0 && suggested.is_some() {
                detected.clone()
            } else {
                String::new()
            },
        })
        .collect();
    let names: Vec<String> = encodings.iter().map(|e| e.name.to_owned()).collect();
    let text = tr(
        if is_dirty(id, cx) {
            "documents-reopening-drops-the-changes-you"
        } else {
            "documents-the-file-then-saves-as"
        },
        cx,
    );
    let handle = window.window_handle();
    chooser::choose(
        dialogs,
        Choice {
            title_ftl: "documents-reopen-with-encoding",
            text,
            rows,
            accept_ftl: "documents-reopen",
        },
        move |row, cx| {
            let Some(name) = row.and_then(|row| names.get(row)) else {
                return;
            };
            let args = json!({ "encoding": name });
            let _ = handle.update(cx, |_, window, cx| {
                let _ = CommandRegistry::dispatch_global(REOPEN_ENCODING, &args, Some(window), cx);
            });
        },
        cx,
    );
}

pub fn install(cx: &mut App) {
    cx.set_global(FileBars::default());
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        cx.subscribe(&ws, |_, change: &WorkspaceChanged, cx| {
            on_workspace(change, cx)
        })
        .detach();
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(RELOAD, |_, _, cx| reload(cx));
        reg.register_handler(KEEP_MINE, |_, _, cx| keep_mine(cx));
        reg.register_handler(CHANGED_ON_DISK, |args, _, cx| {
            let id = document_arg(args)?;
            let changed = differs_on_disk(id, cx) || changed_on_disk(id, cx);
            Ok(json!({ "changed": changed }))
        });
        reg.register_handler(ACCEPT_FILE_ON_DISK, |args, _, cx| {
            Ok(json!({ "ok": accept_file_on_disk(document_arg(args)?, cx) }))
        });
        reg.register_handler(REOPEN_ENCODING, |args, _, cx| {
            let encoding = args["encoding"].as_str().unwrap_or_default().to_owned();
            reopen_with_encoding(&encoding, cx)
        });
        reg.register_handler(CHOOSE_ENCODING, |_, window, cx| {
            if let Some(window) = window {
                choose_encoding(window, cx);
            }
            Ok(Value::Null)
        });
        reg.register_handler(DISMISS_ENCODING, |_, _, cx| {
            if let Some((id, _)) = active(cx) {
                cx.global_mut::<FileBars>().encodings.remove(&id);
            }
            Ok(Value::Null)
        });
    });
    register_inline_bar_source(inline_bar_order::DISK_CHANGE, disk_change_bar, cx);
    register_inline_bar_source(inline_bar_order::ENCODING, encoding_bar, cx);
}
