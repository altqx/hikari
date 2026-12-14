use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{
    App, BorrowAppContext as _, Div, Entity, ExternalPaths, Global, InteractiveElement as _,
    ParentElement as _, SharedString, Styled as _, WeakEntity, Window, div,
    prelude::FluentBuilder as _,
};
use hikari_dock::DockWorkspace;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    AppLinkRouter, CommandError, CommandRegistry, FileDialogOutcome, FileDialogRole,
    FileDialogService, FileFilter, ForwardedLaunchQueue, I18nHandle, MediaSessionHandle,
    OpenFileRequest, OpenFolderRequest, SettingsHandle, ToastHandle, ToastLevel, WindowRequest,
    WorkspaceHandle, audio_filters, keyframes_filters, parse_app_link, remember_picker_folder,
    video_filters,
};
use hikari_workspace::{OpenEntryPoint, OpenKind, open_kind_of};
use serde_json::json;

use crate::background_open::BackgroundOpenHandle;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OpenPlan {
    Nothing,
    Subtitles(PathBuf),
    Video(PathBuf),
    Session(PathBuf),
    Script(PathBuf),
    Keyframes(PathBuf),
    Folder(PathBuf),
    Batch(OpenBatch),
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct OpenBatch {
    pub subtitles: Vec<PathBuf>,
    pub media: Vec<PathBuf>,
    pub scripts: Vec<PathBuf>,
}

impl OpenBatch {
    pub fn tab_count(&self) -> usize {
        self.subtitles.len().max(self.media.len())
    }

    pub fn active_media(&self) -> Option<&Path> {
        let count = self.tab_count();
        (count > 0 && self.media.len() == count).then(|| self.media[count - 1].as_path())
    }
}

fn sorted_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_by(|a, b| {
        let (a, b) = (a.to_string_lossy(), b.to_string_lossy());
        a.to_lowercase()
            .cmp(&b.to_lowercase())
            .then_with(|| a.cmp(&b))
    });
    paths
}

pub fn plan_open(paths: Vec<PathBuf>, more_subtitles: &[String]) -> OpenPlan {
    let files = sorted_paths(paths);
    if let [file] = files.as_slice() {
        let raw = file.to_string_lossy();
        return match open_kind_of(&raw, true, more_subtitles) {
            OpenKind::Subtitles => OpenPlan::Subtitles(file.clone()),
            OpenKind::Video => OpenPlan::Video(file.clone()),
            OpenKind::Session => OpenPlan::Session(file.clone()),
            OpenKind::Script => OpenPlan::Script(file.clone()),
            OpenKind::Keyframes => OpenPlan::Keyframes(file.clone()),
            OpenKind::Folder => OpenPlan::Folder(file.clone()),
            OpenKind::Refused => OpenPlan::Nothing,
        };
    }
    let mut batch = OpenBatch::default();
    for file in files {
        match open_kind_of(&file.to_string_lossy(), false, more_subtitles) {
            OpenKind::Subtitles => batch.subtitles.push(file),
            OpenKind::Script => batch.scripts.push(file),
            OpenKind::Video | OpenKind::Keyframes => batch.media.push(file),
            OpenKind::Session | OpenKind::Folder | OpenKind::Refused => {}
        }
    }
    if batch == OpenBatch::default() {
        OpenPlan::Nothing
    } else {
        OpenPlan::Batch(batch)
    }
}

pub fn plan_forwarded(paths: Vec<PathBuf>, more_subtitles: &[String]) -> Vec<OpenPlan> {
    let (folders, files): (Vec<_>, Vec<_>) = sorted_paths(paths)
        .into_iter()
        .partition(|p| open_kind_of(&p.to_string_lossy(), false, &[]) == OpenKind::Folder);
    let mut plans: Vec<OpenPlan> = folders.into_iter().map(OpenPlan::Folder).collect();
    if !files.is_empty() {
        plans.push(plan_open(files, more_subtitles));
    }
    plans
}

struct MainDock(WeakEntity<DockWorkspace>);

impl Global for MainDock {}

fn with_i18n<R>(cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match cx.try_global::<I18nHandle>() {
        Some(h) => f(h.0.read(cx).runtime()),
        None => f(&I18n::bundled()),
    }
}

fn toast_cannot_open(path: &Path, cx: &mut App) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_string_lossy().into_owned());
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    let message = with_i18n(cx, |i18n| {
        i18n.format("documents-could-not-open-nothing-was", &args)
    });
    toasts.update(cx, |host, cx| {
        host.push(ToastLevel::Error, message, None, cx);
    });
}

fn open_subtitles(paths: Vec<PathBuf>, entry: OpenEntryPoint, cx: &mut App) {
    if entry == OpenEntryPoint::OsAssociation
        && !crate::background_open::try_open_launch_subtitles(&paths, cx)
    {
        for path in &paths {
            if crate::video_wiring::open_subtitle_file(path, cx).is_err() {
                toast_cannot_open(path, cx);
            }
        }
        return;
    }
    let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) else {
        return;
    };
    handle.update(cx, |svc, cx| match paths.as_slice() {
        [] => {}
        [one] => {
            svc.open_file(one.clone(), entry, cx);
        }
        _ => {
            let _ = svc.open_session_batch(paths, cx);
        }
    });
}

fn in_main_window(
    window: Option<&mut Window>,
    cx: &mut App,
    f: impl FnOnce(Option<&Entity<DockWorkspace>>, &mut Window, &mut App),
) {
    let dock = cx.try_global::<MainDock>().and_then(|d| d.0.upgrade());
    if let Some(window) = window {
        f(dock.as_ref(), window, cx);
        return;
    }
    let Some(handle) = cx.active_window().or_else(|| cx.windows().first().copied()) else {
        return;
    };
    let _ = handle.update(cx, |_, window, cx| f(dock.as_ref(), window, cx));
}

fn open_video(path: &Path, window: Option<&mut Window>, cx: &mut App) {
    in_main_window(window, cx, |dock, window, cx| {
        if crate::video_wiring::open_video_file(path, dock, Some(window), cx).is_err()
            && crate::audio_wiring::open_audio_file(path, Some(window), cx).is_err()
        {
            toast_cannot_open(path, cx);
        }
    });
}

fn open_audio(path: &Path, window: Option<&mut Window>, cx: &mut App) {
    in_main_window(window, cx, |_, window, cx| {
        if crate::audio_wiring::open_audio_file(path, Some(window), cx).is_err() {
            toast_cannot_open(path, cx);
        }
    });
}

fn open_keyframes(path: &Path, cx: &mut App) {
    let parsed = hikari_keyframes::parse_file(path);
    let (Ok(keyframes), Some(media)) = (
        parsed,
        cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()),
    ) else {
        toast_cannot_open(path, cx);
        return;
    };
    media.update(cx, |media, cx| {
        media.set_keyframes(keyframes, cx);
    });
}

fn open_session(path: &Path, window: Option<&mut Window>, cx: &mut App) {
    if CommandRegistry::dispatch_global(
        "GLOBAL_LOAD_EXTERNAL_SESSION",
        &json!({ "file": path }),
        None,
        cx,
    )
    .is_ok()
    {
        return;
    }
    let Some(session) = hikari_launch::parse_session_json(path) else {
        toast_cannot_open(path, cx);
        return;
    };
    let subtitles: Vec<PathBuf> = session
        .tabs
        .iter()
        .filter_map(|tab| tab.subtitles.as_deref().map(PathBuf::from))
        .collect();
    open_subtitles(subtitles, OpenEntryPoint::SessionFile, cx);
    if let Some(video) = session
        .tabs
        .get(session.current)
        .and_then(|tab| tab.video.as_deref())
    {
        open_video(Path::new(video), window, cx);
    }
}

fn open_script(path: &Path, cx: &mut App) {
    let _ = CommandRegistry::dispatch_global(
        "AUTOMATION_LOAD_SCRIPT",
        &json!({ "file": path }),
        None,
        cx,
    );
}

fn open_folder(path: &Path, cx: &mut App) {
    remember_picker_folder(FileDialogRole::Project, path, true, cx);
    let _ = CommandRegistry::dispatch_global(
        "GLOBAL_OPEN_FOLDER",
        &json!({ "folder": path }),
        None,
        cx,
    );
}

fn open_media(path: &Path, window: Option<&mut Window>, cx: &mut App) {
    if open_kind_of(&path.to_string_lossy(), true, &[]) == OpenKind::Keyframes {
        open_keyframes(path, cx);
    } else {
        open_video(path, window, cx);
    }
}

pub fn run_plan(plan: OpenPlan, entry: OpenEntryPoint, window: Option<&mut Window>, cx: &mut App) {
    match plan {
        OpenPlan::Nothing => {}
        OpenPlan::Subtitles(path) => open_subtitles(vec![path], entry, cx),
        OpenPlan::Video(path) => open_video(&path, window, cx),
        OpenPlan::Session(path) => open_session(&path, window, cx),
        OpenPlan::Script(path) => open_script(&path, cx),
        OpenPlan::Keyframes(path) => open_keyframes(&path, cx),
        OpenPlan::Folder(path) => open_folder(&path, cx),
        OpenPlan::Batch(batch) => {
            for script in &batch.scripts {
                open_script(script, cx);
            }
            if let Some(media) = batch.active_media() {
                open_media(media, window, cx);
            }
            open_subtitles(batch.subtitles, entry, cx);
        }
    }
}

#[derive(Default)]
struct ExternalDragOver(bool);

impl Global for ExternalDragOver {}

fn drop_files(paths: &ExternalPaths, window: &mut Window, cx: &mut App) {
    cx.set_global(ExternalDragOver(false));
    run_plan(
        plan_open(paths.paths().to_vec(), &[]),
        OpenEntryPoint::DragDrop,
        Some(window),
        cx,
    );
}

/// GPUI drops only reach hovered hitboxes and panels occlude the root's, so a layer covers them during a file drag.
pub fn accept_file_drops(root: Div, cx: &App) -> Div {
    let over = cx.has_active_drag() && cx.try_global::<ExternalDragOver>().is_some_and(|o| o.0);
    root.on_drag_move::<ExternalPaths>(|_, window, cx| {
        if !cx.try_global::<ExternalDragOver>().is_some_and(|o| o.0) {
            cx.set_global(ExternalDragOver(true));
            window.refresh();
        }
    })
    .on_drop(drop_files)
    .when(over, |root| {
        root.child(
            div()
                .id("file-drop-layer")
                .absolute()
                .inset_0()
                .on_drop(drop_files),
        )
    })
}

fn route_link(link: &str, window: &mut Window, cx: &mut App) {
    let routed = cx
        .try_global::<AppLinkRouter>()
        .is_some_and(|router| router.can_handle(link));
    if !routed {
        return;
    }
    let router = cx.remove_global::<AppLinkRouter>();
    let handled = router.route(link, cx);
    cx.set_global(router);
    if handled && parse_app_link(link).is_some_and(|parsed| parsed.host == "settings") {
        let _ = CommandRegistry::dispatch_global("GLOBAL_SETTINGS", &json!({}), Some(window), cx);
    }
}

fn drain_queue(window: &mut Window, cx: &mut App) {
    if cx
        .try_global::<ForwardedLaunchQueue>()
        .is_none_or(ForwardedLaunchQueue::is_empty)
    {
        return;
    }
    let drained = cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.drain());
    if drained.window_request == WindowRequest::New {
        cx.activate(true);
    }
    let paths: Vec<PathBuf> = drained.files.iter().map(PathBuf::from).collect();
    for plan in plan_forwarded(paths, &[]) {
        run_plan(plan, OpenEntryPoint::OsAssociation, Some(window), cx);
    }
    if let Some(link) = drained.link {
        route_link(&link, window, cx);
    }
    if drained.pick_folder {
        show_folder_picker(cx);
    }
}

pub fn watch_launch_queue(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    if !cx.has_global::<ForwardedLaunchQueue>() {
        return;
    }
    cx.set_global(MainDock(dock.downgrade()));
    drain_queue(window, cx);
    let handle = window.window_handle();
    cx.observe_global::<ForwardedLaunchQueue>(move |cx| {
        let _ = handle.update(cx, |_, window, cx| drain_queue(window, cx));
    })
    .detach();
}

fn first_recent_dir(id: &str, cx: &App) -> Option<PathBuf> {
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    let first = settings.list(id, WindowId(0)).into_iter().next()?;
    Path::new(&first)
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .map(Path::to_path_buf)
}

fn video_dialog_folder(cx: &App) -> Option<PathBuf> {
    let ws = cx.try_global::<WorkspaceHandle>().map(|h| h.0.read(cx));
    let from_document = ws.and_then(|ws| {
        let doc = ws.active_document()?;
        ws.destination(doc)?.parent().map(Path::to_path_buf)
    });
    from_document.or_else(|| first_recent_dir(ids::RECENT_VIDEO, cx))
}

fn keyframes_dialog_folder(cx: &App) -> Option<PathBuf> {
    let media = cx.try_global::<MediaSessionHandle>().map(|h| h.0.read(cx));
    media
        .and_then(|m| m.timeline().video_path()?.parent().map(Path::to_path_buf))
        .or_else(|| first_recent_dir(ids::RECENT_KEYFRAMES, cx))
}

fn prompt_text(ftl: &str, cx: &App) -> SharedString {
    SharedString::from(with_i18n(cx, |i18n| i18n.get(ftl).into_owned()))
}

fn pick_file(
    role: FileDialogRole,
    title_ftl: &'static str,
    filters: Vec<FileFilter>,
    start: Option<PathBuf>,
    cx: &mut App,
    then: impl FnOnce(PathBuf, &mut App) + 'static,
) -> Result<serde_json::Value, CommandError> {
    let backend = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
        .ok_or_else(|| CommandError::Execution("FileDialogService is not installed".into()))?;
    let prompt = prompt_text(title_ftl, cx);
    let request = OpenFileRequest {
        role,
        prompt_ftl: Cow::Borrowed(title_ftl),
        filters,
        multiple: false,
        initial_dir: start.clone(),
    };
    backend.open_files(
        request,
        start.unwrap_or_default(),
        prompt,
        cx,
        Box::new(move |outcome, cx| {
            if let FileDialogOutcome::Selected(paths) = outcome
                && let Some(path) = paths.into_iter().next()
            {
                then(path, cx);
            }
        }),
    );
    Ok(json!({ "picker": true }))
}

fn show_folder_picker(cx: &mut App) {
    let Some(backend) = cx
        .try_global::<FileDialogService>()
        .map(|s| Arc::clone(s.backend()))
    else {
        return;
    };
    let prompt = prompt_text("project-open-folder", cx);
    let request = OpenFolderRequest {
        role: FileDialogRole::Project,
        prompt_ftl: Cow::Borrowed("project-open-folder"),
        multiple: false,
        initial_dir: None,
    };
    backend.open_folders(
        request,
        PathBuf::new(),
        prompt,
        cx,
        Box::new(|outcome, cx| {
            if let FileDialogOutcome::Selected(paths) = outcome
                && let Some(folder) = paths.into_iter().next()
            {
                open_folder(&folder, cx);
            }
        }),
    );
}

fn file_arg(args: &serde_json::Value, key: &str) -> Option<PathBuf> {
    args.get(key)
        .and_then(|v| v.as_str())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub fn install_file_io(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler("GLOBAL_OPEN_VIDEO", |args, window, cx| {
            if let Some(file) = file_arg(args, "file") {
                open_video(&file, window, cx);
                return Ok(json!({ "path": file }));
            }
            let start = video_dialog_folder(cx);
            pick_file(
                FileDialogRole::Video,
                "video-open-video-2904ad10",
                video_filters(),
                start,
                cx,
                |path, cx| open_video(&path, None, cx),
            )
        });
        reg.register_handler("GLOBAL_OPEN_AUDIO", |args, window, cx| {
            if let Some(file) = file_arg(args, "file") {
                open_audio(&file, window, cx);
                return Ok(json!({ "path": file }));
            }
            pick_file(
                FileDialogRole::Audio,
                "audio-choose-audio-file",
                audio_filters(),
                None,
                cx,
                |path, cx| open_audio(&path, None, cx),
            )
        });
        reg.register_handler("GLOBAL_OPEN_KEYFRAMES", |args, _window, cx| {
            if let Some(file) = file_arg(args, "file") {
                open_keyframes(&file, cx);
                return Ok(json!({ "path": file }));
            }
            let start = keyframes_dialog_folder(cx);
            pick_file(
                FileDialogRole::Keyframes,
                "video-choose-keyframes-file",
                keyframes_filters(),
                start,
                cx,
                |path, cx| open_keyframes(&path, cx),
            )
        });
        if !reg.has_handler("GLOBAL_OPEN_FOLDER") {
            reg.register_handler("GLOBAL_OPEN_FOLDER", |args, _window, cx| {
                if let Some(folder) = file_arg(args, "folder") {
                    return Ok(json!({ "folder": folder, "opened": false }));
                }
                show_folder_picker(cx);
                Ok(json!({ "picker": true }))
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn drops_route_each_kind_like_qt_open_dropped() {
        let dir = std::env::temp_dir().join(format!("hikari-file-io-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("project")).expect("mkdir");
        let p = |name: &str| dir.join(name);

        assert_eq!(
            plan_open(vec![p("a.ass")], &[]),
            OpenPlan::Subtitles(p("a.ass"))
        );
        assert_eq!(
            plan_open(vec![p("A.SRT")], &[]),
            OpenPlan::Subtitles(p("A.SRT"))
        );
        assert_eq!(
            plan_open(vec![p("clip.mkv")], &[]),
            OpenPlan::Video(p("clip.mkv"))
        );
        assert_eq!(
            plan_open(vec![p("song.wav")], &[]),
            OpenPlan::Video(p("song.wav"))
        );
        assert_eq!(
            plan_open(vec![p("s.hksession")], &[]),
            OpenPlan::Session(p("s.hksession"))
        );
        assert_eq!(
            plan_open(vec![p("m.moon")], &[]),
            OpenPlan::Script(p("m.moon"))
        );
        assert_eq!(
            plan_open(vec![p("x.pass")], &[]),
            OpenPlan::Keyframes(p("x.pass"))
        );
        assert_eq!(
            plan_open(vec![p("k_keyframes.txt")], &[]),
            OpenPlan::Keyframes(p("k_keyframes.txt"))
        );
        assert_eq!(
            plan_open(vec![p("project")], &[]),
            OpenPlan::Folder(p("project"))
        );
        assert_eq!(plan_open(vec![p("x.7z")], &[]), OpenPlan::Nothing);
        assert_eq!(
            plan_open(vec![p("x.vtt")], &["vtt".into()]),
            OpenPlan::Subtitles(p("x.vtt"))
        );

        let OpenPlan::Batch(batch) = plan_open(
            vec![
                p("b.mkv"),
                p("B.ass"),
                p("a.ass"),
                p("s.hksession"),
                p("m.lua"),
                p("a.mkv"),
            ],
            &[],
        ) else {
            panic!("several files make a batch");
        };
        assert_eq!(batch.subtitles, vec![p("a.ass"), p("B.ass")]);
        assert_eq!(batch.media, vec![p("a.mkv"), p("b.mkv")]);
        assert_eq!(batch.scripts, vec![p("m.lua")]);
        assert_eq!(batch.active_media(), Some(p("b.mkv").as_path()));

        let OpenPlan::Batch(uneven) = plan_open(vec![p("a.ass"), p("b.ass"), p("a.mkv")], &[])
        else {
            panic!("several files make a batch");
        };
        assert_eq!(uneven.active_media(), None);

        assert_eq!(
            plan_forwarded(vec![p("z.ass"), p("project")], &[]),
            vec![
                OpenPlan::Folder(p("project")),
                OpenPlan::Subtitles(p("z.ass"))
            ]
        );
        let _ = fs::remove_dir_all(&dir);
    }
}
