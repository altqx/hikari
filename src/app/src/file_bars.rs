use std::collections::{BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use gpui::{App, AppContext as _, BorrowAppContext as _, Global, Window};
use hikari_document::{
    DocumentId, LoadError, ReloadTarget, StagedOpen, load_subtitle_file_sync, parse_subtitle_file,
};
use hikari_i18n::FluentArgs;
use hikari_panel_tabs::DocumentTabBar;
use hikari_shell::{
    BarCommand, CommandError, CommandRegistry, I18nHandle, InlineBarAction, InlineBarSeverity,
    InlineBarSpec, PushButtonKind, ToastHandle, ToastLevel, WorkspaceChanged, WorkspaceHandle,
    has_unapplied_work, inline_bar_order, register_inline_bar_source,
};
use hikari_text_encoding::{encoding_label, reopen_encodings, suggested_encoding, utf8_from};
use serde_json::{Value, json};

mod chooser;

use crate::background_open::load_options;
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
    removed: BTreeSet<DocumentId>,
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
    bars.removed.remove(&id);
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
            bars.removed.remove(id);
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

fn mark_unsaved(id: DocumentId, cx: &mut App) {
    if let Some(session) = cx
        .try_global::<WorkspaceHandle>()
        .and_then(|ws| ws.0.read(cx).session_entity(id))
    {
        session.update(cx, |doc, cx| doc.update_session(cx, |s| s.mark_unsaved()));
    }
}

/// Qt's `checkExternalChange`: run when the window becomes active and when a tab is shown.
pub fn check_external_change(cx: &mut App) {
    let Some((id, path)) = active(cx) else {
        return;
    };
    if !cx.global::<FileBars>().baselines.contains_key(&id) {
        return;
    }
    if !path.exists() {
        if cx.global_mut::<FileBars>().removed.insert(id) {
            mark_unsaved(id, cx);
        }
        return;
    }
    let Ok(bytes) = fs::read(&path) else {
        return;
    };
    let bars = cx.global_mut::<FileBars>();
    bars.removed.remove(&id);
    let unchanged = bars
        .baselines
        .get(&id)
        .is_some_and(|known| known.bytes == bytes && known.mtime == mtime(&path));
    if !unchanged {
        bars.changed.insert(id);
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
                icon_role: Some("compare".into()),
                label: tr("documents-compare", cx),
                kind: PushButtonKind::Normal,
                enabled: true,
                command: BarCommand::new(crate::comparison::COMPARE_WITH_FILE_ON_DISK),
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
    let staged = reload_target(id, cx)
        .and_then(|target| load_subtitle_file_sync(&path, Some(target), &load_options()).ok());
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

fn has_unsaved_work(id: DocumentId, cx: &App) -> bool {
    is_dirty(id, cx) || has_unapplied_work(id, cx)
}

/// Reads `documents` again in the background if their files changed, without asking. One with
/// unsaved changes keeps them and gets the disk-change bar when it is shown.
pub fn reload_changed(documents: Vec<DocumentId>, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let reads: Vec<(PathBuf, Vec<u8>, ReloadTarget)> = documents
        .into_iter()
        .filter(|&id| !has_unsaved_work(id, cx))
        .filter_map(|id| {
            let read = ws.read(cx);
            let path = read.destination(id)?.to_path_buf();
            Some((path, read.known_bytes(id)?.to_vec(), reload_target(id, cx)?))
        })
        .collect();
    let load = cx.background_spawn(async move {
        let changed = reads
            .into_iter()
            .filter(|(path, known, _)| fs::read(path).is_ok_and(|now| now != *known));
        let load = |(path, _, target): (PathBuf, _, _)| {
            load_subtitle_file_sync(&path, Some(target), &load_options()).ok()
        };
        changed.filter_map(load).collect::<Vec<StagedOpen>>()
    });
    cx.spawn(async move |cx| {
        let loaded = load.await;
        cx.update(|cx| {
            for staged in loaded {
                let document = staged.replaces.map(|target| target.document);
                if document.is_none_or(|id| has_unsaved_work(id, cx)) {
                    continue;
                }
                if let Ok(id) = ws.update(cx, |ws, cx| ws.reload_in_place(staged, cx)) {
                    remember(id, false, cx);
                }
            }
            check_external_change(cx);
        });
    })
    .detach();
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
    let Some(known) = ws.known_bytes(id) else {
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
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return false;
    };
    let Some(path) = ws.read(cx).destination(id).map(Path::to_path_buf) else {
        return false;
    };
    let Ok(bytes) = fs::read(&path) else {
        return false;
    };
    ws.update(cx, |ws, _| ws.set_known_bytes(id, bytes.clone()));
    set_baseline(id, &path, bytes, cx);
    true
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
    let Ok(loaded) = parse_subtitle_file(&utf8, &path, &load_options()) else {
        warn(TITLE, "documents-could-not-reload-the-subtitles", cx);
        return Ok(Value::Null);
    };
    let staged = StagedOpen {
        path: path.clone(),
        loaded,
        file_bytes: raw.clone(),
        replaces: Some(target),
    };
    if activate(staged, cx).is_err() {
        warn(TITLE, "documents-could-not-reload-the-subtitles", cx);
        return Ok(Value::Null);
    }
    mark_unsaved(id, cx);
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
            differs_on_disk(id, cx);
            Ok(json!({ "changed": changed_on_disk(id, cx) }))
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

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::TestAppContext;
    use hikari_document::SubtitleFormat;
    use hikari_shell::{I18nEntity, WorkspaceEntity, install_shell_globals};

    #[gpui::test]
    fn a_reload_reads_the_file_like_an_open_and_a_deleted_file_is_unsaved(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-reload-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let path = folder.join("song.srt");
        let write = |text: &str| {
            let cue = format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
            fs::write(&path, cue).expect("subtitles");
        };
        write("first");
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
        });
        let opened = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
        let id = cx.update(|cx| activate(opened, cx).expect("tab"));
        let run = |command: &str, args: Value, cx: &mut TestAppContext| {
            cx.update(|cx| CommandRegistry::dispatch_global(command, &args, None, cx))
                .expect("runs");
        };
        let shown = |cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let session = ws.session(id, cx).expect("session");
                let document = session.document();
                let lines: Vec<_> = document
                    .lines()
                    .map(|l| (l.start.value, l.end.value, l.text.to_vec()))
                    .collect();
                (document.parts().format, lines, session.is_dirty())
            })
        };
        let (format, before, _) = shown(cx);
        assert_eq!((format, before.len()), (SubtitleFormat::Srt, 1));

        write("second");
        run(RELOAD, Value::Null, cx);
        let (format, lines, dirty) = shown(cx);
        assert_eq!((format, dirty), (SubtitleFormat::Srt, false));
        let expected = vec![(before[0].0, before[0].1, b"second".to_vec())];
        assert_eq!(lines, expected);

        fs::remove_file(&path).expect("deletes");
        cx.update(check_external_change);
        assert_eq!(shown(cx), (SubtitleFormat::Srt, expected, true));

        write("third");
        run(REOPEN_ENCODING, json!({ "encoding": "windows-1252" }), cx);
        let (format, lines, _) = shown(cx);
        assert_eq!(format, SubtitleFormat::Srt);
        assert_eq!(lines, [(before[0].0, before[0].1, b"third".to_vec())]);

        let imports: [(&str, &[u8], &str); 2] = [
            (
                "song.lrc",
                b"[00:01.00]\x82\xb1\x82\xf1\x82\xc9\x82\xbf\x82\xcd\x90\xa2\x8a\x45\n",
                "こんにちは世界",
            ),
            (
                "clip.ytt",
                br#"<timedtext format="3"><body><p t="1000" d="2000">Hello</p></body></timedtext>"#,
                "Hello",
            ),
        ];
        for (name, bytes, text) in imports {
            let path = folder.join(name);
            fs::write(&path, bytes).expect("import");
            let opened = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
            let id = cx.update(|cx| activate(opened, cx).expect("tab"));
            let first_line = |cx: &mut TestAppContext| {
                ws.read_with(cx, |ws, cx| {
                    let session = ws.session(id, cx).expect("session");
                    let line = session.document().lines().next().expect("line");
                    (session.is_dirty(), line.text.to_vec())
                })
            };
            let (dirty, before) = first_line(cx);
            assert!(dirty && String::from_utf8_lossy(&before).contains(text));
            ws.update(cx, |ws, cx| ws.set_destination(id, Some(path), cx));
            run(RELOAD, Value::Null, cx);
            assert_eq!(first_line(cx), (false, before));
            run(REOPEN_ENCODING, json!({ "encoding": "Shift_JIS" }), cx);
            assert!(String::from_utf8_lossy(&first_line(cx).1).contains(text));
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[gpui::test]
    fn only_tabs_without_unsaved_changes_take_what_git_wrote(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-git-reload-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("folder");
        let ws = cx.new(|_| WorkspaceEntity::new());
        cx.update(|cx| {
            install_shell_globals(cx);
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            cx.set_global(WorkspaceHandle(ws.clone()));
            install(cx);
        });
        let write = |name: &str, text: &str| {
            let path = folder.join(name);
            let cue = format!("1\n00:00:01,000 --> 00:00:02,500\n{text}\n\n");
            fs::write(&path, cue).expect("subtitles");
            path
        };
        let [clean, edited, edited_late, shown] =
            ["clean.srt", "edited.srt", "late.srt", "shown.srt"].map(|name| {
                let path = write(name, "main");
                let opened = load_subtitle_file_sync(&path, None, &load_options()).expect("opens");
                let id = cx.update(|cx| activate(opened, cx).expect("tab"));
                write(name, "signs");
                id
            });
        cx.update(|cx| {
            mark_unsaved(edited, cx);
            reload_changed(vec![clean, edited, edited_late], cx);
            mark_unsaved(edited_late, cx);
        });
        cx.run_until_parked();
        let text = |id: DocumentId, cx: &mut TestAppContext| {
            ws.read_with(cx, |ws, cx| {
                let document = ws.session(id, cx).expect("session").document();
                let line = document.lines().next().expect("line");
                String::from_utf8_lossy(&line.text).into_owned()
            })
        };
        assert_eq!(text(clean, cx), "signs");
        assert_eq!([text(edited, cx), text(edited_late, cx)], ["main", "main"]);
        assert_eq!(ws.read_with(cx, |ws, _| ws.active_document()), Some(shown));
        let _ = fs::remove_dir_all(&folder);
    }
}
