use std::path::{Path, PathBuf};

use gpui::{App, BorrowAppContext as _, Window};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    AUDIO_EXTENSIONS, AppLinkRouter, CommandError, CommandRegistry, ForwardedLaunchQueue,
    I18nHandle, LogSeverity, SettingsHandle, WindowRequest, WorkspaceHandle, command_window,
    is_video_extension, log_notice,
};
use hikari_text_services::collate;
use hikari_workspace::{OpenEntryPoint, OpenKind, find_same_named_file, open_kind_of};
use serde_json::{Value, json};

use crate::audio_wiring::decode_in_background;
use crate::automation_plugins::formats::plugin_extensions;
use crate::background_open::{
    OpenPlace, OpenTarget, VideoToOpen, open_subtitles, shows_untouched_tab,
};
use crate::media_commands::open_dropped_keyframes;
use crate::media_tabs::{
    audio_asked, follow_current_tab, give_tab_video, media_path, reopen_tab_media,
};
use crate::tab_media::{MediaFile, tab_media_paths, update_tab_media};
use crate::video_open::{VideoAudio, open_video_then};
use crate::window_media::{default_window_state, for_window, set_window_state};

const OPEN_VIDEO_FILE: &str = "app.open_video_file";
const LOAD_SCRIPT: &str = "GLOBAL_AUTOMATION_LOAD_SCRIPT";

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

fn sorted_paths(mut paths: Vec<PathBuf>) -> Vec<PathBuf> {
    paths.sort_by(|a, b| collate(&a.to_string_lossy(), &b.to_string_lossy()));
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

fn report_cannot_open(title: &str, path: &Path, cx: &mut App) {
    let name = path
        .file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned();
    let mut args = FluentArgs::new();
    args.set("arg1", name);
    let texts = |i18n: &I18n| {
        let text = i18n.format("documents-could-not-open-nothing-was", &args);
        (i18n.get(title).into_owned(), text)
    };
    let (title, text) = match cx.try_global::<I18nHandle>() {
        Some(h) => texts(h.0.read(cx).runtime()),
        None => texts(&I18n::bundled()),
    };
    log_notice(cx, LogSeverity::Error, title, text);
}

fn make_current(shell: WindowId, cx: &mut App) {
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        ws.update(cx, |w, cx| w.activate_window(shell, cx));
    }
}

/// Runs a command in the window `shell`, which it makes the active one for commands that ask.
fn dispatch_in(
    shell: WindowId,
    command: &str,
    args: &Value,
    cx: &mut App,
) -> Result<Value, CommandError> {
    make_current(shell, cx);
    match crate::windows::handle_of(shell, cx) {
        Some(handle) => handle
            .update(cx, |_, window, cx| {
                CommandRegistry::dispatch_global(command, args, Some(window), cx)
            })
            .unwrap_or_else(|err| Err(CommandError::Execution(err.to_string()))),
        None => CommandRegistry::dispatch_global(command, args, None, cx),
    }
}

fn open_with(command: &str, title: &str, path: &Path, shell: WindowId, cx: &mut App) {
    if let Err(err) = dispatch_in(shell, command, &json!({ "file": path }), cx) {
        eprintln!("{command} {}: {err:?}", path.display());
        report_cannot_open(title, path, cx);
    }
}

fn starts_full_screen(shell: WindowId, cx: &App) -> bool {
    cx.try_global::<SettingsHandle>()
        .is_some_and(|h| h.0.read(cx).boolean(ids::VIDEO_FULL_SCREEN_ON_START, shell))
}

#[derive(Default)]
struct KeyframesAtHome(Option<PathBuf>);

/// Opens `path` as video, or as audio when it can only be that. From Home, in a new document.
pub(crate) fn open_video(path: PathBuf, full_screen: bool, shell: WindowId, cx: &mut App) {
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        let at_home = ws.read(cx).active_in(shell).is_none();
        ws.update(cx, |w, cx| {
            w.activate_window(shell, cx);
            if at_home {
                w.create_new_in(shell, cx);
            }
        });
        follow_current_tab(cx);
        if let Some(keyframes) = default_window_state::<KeyframesAtHome>(cx).0.take()
            && at_home
        {
            open_dropped_keyframes(keyframes, cx);
        }
    }
    if is_audio_only(&path) {
        let path = media_path(path);
        audio_asked(&path, cx);
        decode_in_background(path, notice_unreadable_video, cx);
        return;
    }
    let then = move |_, cx: &mut App| {
        if full_screen {
            let _ = dispatch_in(shell, "VIDEO_FULL_SCREEN", &json!({}), cx);
        }
    };
    open_video_then(path, VideoAudio::Own, then, cx);
}

/// Gives `document`'s tab a file the user opened as its video, without bringing the tab to the front.
pub(crate) fn give_tab_video_or_audio(document: DocumentId, path: PathBuf, cx: &mut App) {
    if !is_audio_only(&path) {
        give_tab_video(document, path, cx);
        return;
    }
    let audio = media_path(path).to_string_lossy().into_owned();
    update_tab_media(document, cx, |media| {
        if media.audio != audio {
            media.audio_track = None;
        }
        media.audio = audio;
    });
    reopen_tab_media(document, MediaFile::Audio, cx);
}

fn open_keyframes(path: PathBuf, shell: WindowId, cx: &mut App) {
    let at_home = cx
        .try_global::<WorkspaceHandle>()
        .is_some_and(|h| h.0.read(cx).active_in(shell).is_none());
    for_window(shell, cx, |cx| {
        if at_home {
            set_window_state(KeyframesAtHome(Some(path)), cx);
        } else {
            follow_current_tab(cx);
            open_dropped_keyframes(path, cx);
        }
    });
}

fn notice_unreadable_video(cx: &mut App) {
    let texts = |i18n: &I18n| {
        let mut args = FluentArgs::new();
        args.set("arg1", i18n.get("video-the-file-could-not-be"));
        (
            i18n.get("video-open-video-2904ad10").into_owned(),
            i18n.format("video-video-unavailable", &args),
        )
    };
    let (title, message) = match cx.try_global::<I18nHandle>() {
        Some(h) => texts(h.0.read(cx).runtime()),
        None => texts(&I18n::bundled()),
    };
    crate::media_commands::post_error_notice(title.into(), message.into(), cx);
}

fn is_audio_only(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(str::to_ascii_lowercase)
        .is_some_and(|ext| AUDIO_EXTENSIONS.contains(&ext.as_str()) && !is_video_extension(&ext))
}

fn open_with_subtitles(
    subtitles: PathBuf,
    path: PathBuf,
    full_screen: bool,
    shell: WindowId,
    cx: &mut App,
) {
    let target = OpenTarget {
        window: Some(shell),
        place: OpenPlace::ThisTab,
        video: Some(VideoToOpen { path, full_screen }),
        ..OpenTarget::default()
    };
    open_subtitles(vec![subtitles], OpenEntryPoint::FileOpen, target, cx);
}

fn subtitles_beside(video: &Path, shell: WindowId, cx: &App) -> Option<PathBuf> {
    let shown = cx.try_global::<WorkspaceHandle>().and_then(|h| {
        let ws = h.0.read(cx);
        ws.destination(ws.active_in(shell)?).map(Path::to_path_buf)
    });
    find_same_named_file(video, false).filter(|s| Some(s) != shown.as_ref())
}

/// A dropped or launched video opens with its subtitles unasked when videos start in full screen.
fn open_single_video(path: PathBuf, shell: WindowId, cx: &mut App) {
    if !starts_full_screen(shell, cx) {
        ask_and_open_video(path, shell, cx);
        return;
    }
    match subtitles_beside(&path, shell, cx) {
        Some(subtitles) => open_with_subtitles(subtitles, path, true, shell, cx),
        None => open_video(path, true, shell, cx),
    }
}

fn ask_and_open_video(path: PathBuf, shell: WindowId, cx: &mut App) {
    let Some(subtitles) = subtitles_beside(&path, shell, cx) else {
        open_video(path, false, shell, cx);
        return;
    };
    let files = (subtitles.clone(), path.clone());
    crate::lifecycle::ask_open_both(
        &subtitles,
        &path,
        move |both, cx| {
            let (subtitles, video) = files;
            if both {
                open_with_subtitles(subtitles, video, false, shell, cx);
            } else {
                open_video(video, false, shell, cx);
            }
        },
        cx,
    );
}

/// Opens the file chosen in File › Open subtitles, as qt-final's `openChosenSubtitles`.
pub(crate) fn open_chosen_subtitles(path: PathBuf, shell: WindowId, cx: &mut App) {
    let has_extension = |wanted| {
        path.extension()
            .is_some_and(|e| e.eq_ignore_ascii_case(wanted))
    };
    if has_extension("mkv") {
        hikari_tools_ui::begin_mkv_import(path, shell, cx);
        return;
    }
    if has_extension("ogm") {
        ask_and_open_video(path, shell, cx);
        return;
    }
    let target = OpenTarget {
        window: Some(shell),
        place: OpenPlace::BySetting,
        ..OpenTarget::default()
    };
    open_subtitles(vec![path], OpenEntryPoint::FileOpen, target, cx);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FolderOpened {
    In(WindowId),
    /// In a window that isn't there yet, which takes the files sent along too.
    WithItsFiles,
    Refused,
}

fn open_folder(
    path: &Path,
    request: WindowRequest,
    files: &[String],
    shell: WindowId,
    cx: &mut App,
) -> FolderOpened {
    let window = match request {
        WindowRequest::New => "new",
        WindowRequest::Current => "current",
        WindowRequest::Default => "",
    };
    let args = json!({ "folder": path, "window": window, "files": files });
    let opened = match dispatch_in(shell, "GLOBAL_OPEN_FOLDER", &args, cx) {
        Ok(opened) => opened,
        Err(err) => {
            eprintln!("open folder {}: {err:?}", path.display());
            return FolderOpened::Refused;
        }
    };
    if opened["opening"] == true {
        return FolderOpened::WithItsFiles;
    }
    opened["window"]
        .as_u64()
        .and_then(|window| u32::try_from(window).ok())
        .map_or(FolderOpened::Refused, |window| {
            FolderOpened::In(WindowId(window))
        })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Drop,
    Launch(WindowRequest),
}

/// A script named by another program runs only from a local disk, never from a network share.
fn is_plain_local_file(path: &Path) -> bool {
    let raw = path.to_string_lossy();
    path.is_absolute() && !raw.starts_with("//") && !raw.starts_with(r"\\") && path.is_file()
}

fn open_script(path: &Path, origin: Origin, shell: WindowId, cx: &mut App) {
    if origin == Origin::Drop || is_plain_local_file(path) {
        open_with(LOAD_SCRIPT, "automation-automation", path, shell, cx);
    }
}

fn has_video(shell: WindowId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|h| h.0.read(cx).active_in(shell))
        .is_some_and(|document| !tab_media_paths(document, cx).video.is_empty())
}

/// Files from another launch leave a tab somebody has used alone, as qt-final's `openForwarded`.
fn add_page_unless_untouched(origin: Origin, shell: WindowId, cx: &mut App) {
    if !matches!(origin, Origin::Launch(_)) || shows_untouched_tab(shell, cx) {
        return;
    }
    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        ws.update(cx, |w, cx| w.create_new_in(shell, cx));
    }
}

fn run_plan(plan: OpenPlan, origin: Origin, shell: WindowId, cx: &mut App) {
    let entry = match origin {
        Origin::Drop => OpenEntryPoint::DragDrop,
        Origin::Launch(_) => OpenEntryPoint::CommandLine,
    };
    let target = |place, tab_videos| OpenTarget {
        window: Some(shell),
        place,
        tab_videos,
        ..OpenTarget::default()
    };
    match plan {
        OpenPlan::Nothing => {}
        OpenPlan::Subtitles(path) => {
            let place = match origin {
                Origin::Drop => OpenPlace::BySetting,
                Origin::Launch(_) => OpenPlace::UntouchedTab,
            };
            open_subtitles(vec![path], entry, target(place, Vec::new()), cx);
        }
        OpenPlan::Video(path) => {
            add_page_unless_untouched(origin, shell, cx);
            open_single_video(path, shell, cx);
        }
        OpenPlan::Session(path) => open_with(
            "GLOBAL_LOAD_EXTERNAL_SESSION",
            "documents-load-session",
            &path,
            shell,
            cx,
        ),
        OpenPlan::Script(path) => open_script(&path, origin, shell, cx),
        OpenPlan::Keyframes(path) => {
            add_page_unless_untouched(origin, shell, cx);
            open_keyframes(path, shell, cx);
        }
        OpenPlan::Folder(path) => {
            let request = match origin {
                Origin::Drop => WindowRequest::Default,
                Origin::Launch(request) => request,
            };
            open_folder(&path, request, &[], shell, cx);
        }
        OpenPlan::Batch(batch) => {
            for script in &batch.scripts {
                open_script(script, origin, shell, cx);
            }
            let place = match origin {
                Origin::Drop if has_video(shell, cx) => OpenPlace::NewTab,
                Origin::Drop => OpenPlace::UntitledTab,
                Origin::Launch(_) => OpenPlace::UntouchedTab,
            };
            open_subtitles(batch.subtitles, entry, target(place, batch.media), cx);
        }
    }
}

/// Opens files dropped on `window`, routed like qt-final's `openDropped`.
pub fn open_dropped(paths: &[PathBuf], window: &mut Window, cx: &mut App) {
    let Some(shell) = command_window(Some(window), cx) else {
        return;
    };
    let plan = plan_open(paths.to_vec(), &plugin_extensions(cx));
    cx.defer(move |cx| run_plan(plan, Origin::Drop, shell, cx));
}

fn route_link(link: &str, shell: WindowId, cx: &mut App) {
    let routed = cx
        .try_global::<AppLinkRouter>()
        .is_some_and(|router| router.can_handle(link));
    if !routed {
        return;
    }
    make_current(shell, cx);
    let router = cx.remove_global::<AppLinkRouter>();
    router.route(link, cx);
    cx.set_global(router);
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Queued {
    NewWindow,
    OpenWindow,
}

/// Opens the files, folders and link waiting from the command line or another launch in `window`.
pub fn open_queued(into: Queued, window: &mut Window, cx: &mut App) {
    if cx
        .try_global::<ForwardedLaunchQueue>()
        .is_none_or(ForwardedLaunchQueue::is_empty)
    {
        cx.defer(crate::launch_handover::kept_files_opened);
        return;
    }
    let Some(shell) = command_window(Some(window), cx) else {
        return;
    };
    let drained = cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.drain());
    let request = match into {
        Queued::NewWindow => WindowRequest::Current,
        Queued::OpenWindow => drained.window_request,
    };
    let paths: Vec<PathBuf> = drained.files.iter().map(PathBuf::from).collect();
    let files: Vec<String> = drained
        .files
        .into_iter()
        .filter(|file| !Path::new(file).is_dir())
        .collect();
    let origin = Origin::Launch(request);
    let mut plans = plan_forwarded(paths, &plugin_extensions(cx));
    if let [OpenPlan::Subtitles(_)] = plans[..] {
        run_plan(plans.remove(0), origin, shell, cx);
    }
    cx.defer(move |cx| {
        let mut shell = shell;
        let mut plans = plans.into_iter().peekable();
        while let Some(plan) = plans.next() {
            let OpenPlan::Folder(folder) = &plan else {
                run_plan(plan, origin, shell, cx);
                continue;
            };
            let is_last = !matches!(plans.peek(), Some(OpenPlan::Folder(_)));
            let along = if is_last { files.as_slice() } else { &[] };
            match open_folder(folder, request, along, shell, cx) {
                FolderOpened::In(window) => shell = window,
                FolderOpened::WithItsFiles if is_last => break,
                FolderOpened::WithItsFiles | FolderOpened::Refused => {}
            }
        }
        if let Some(link) = drained.link {
            route_link(&link, shell, cx);
        }
        if drained.pick_folder {
            let _ = dispatch_in(shell, "GLOBAL_OPEN_FOLDER", &json!({}), cx);
        }
        cx.defer(crate::launch_handover::kept_files_opened);
    });
}

/// Registers `app.open_video_file`, which opens a video after qt-final's question about its subtitles.
pub fn install_file_io(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        reg.register_handler(OPEN_VIDEO_FILE, |args, window, cx| {
            let file = args
                .get("file")
                .and_then(Value::as_str)
                .filter(|f| !f.is_empty())
                .map(PathBuf::from)
                .ok_or_else(|| {
                    CommandError::InvalidArgs(format!("{OPEN_VIDEO_FILE} needs `file`"))
                })?;
            let Some(shell) = command_window(window.as_deref(), cx) else {
                return Ok(Value::Null);
            };
            let opening = json!({ "path": file });
            cx.defer(move |cx| ask_and_open_video(file, shell, cx));
            Ok(opening)
        });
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
            plan_open(vec![p("a.hss")], &[]),
            OpenPlan::Subtitles(p("a.hss"))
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

        let OpenPlan::Batch(uneven) = plan_open(vec![p("f.ass"), p("é.ass"), p("a.mkv")], &[])
        else {
            panic!("several files make a batch");
        };
        assert_eq!(uneven.subtitles, vec![p("é.ass"), p("f.ass")]);

        assert_eq!(
            plan_forwarded(vec![p("z.ass"), p("project")], &[]),
            vec![
                OpenPlan::Folder(p("project")),
                OpenPlan::Subtitles(p("z.ass"))
            ]
        );

        fs::write(p("m.lua"), "").expect("write");
        assert!(is_plain_local_file(&p("m.lua")));
        for refused in [
            p("missing.lua"),
            PathBuf::from("m.lua"),
            PathBuf::from("//host/share/m.lua"),
            PathBuf::from(r"\\host\share\m.lua"),
            PathBuf::from("hikarisub://open/m.lua"),
        ] {
            assert!(!is_plain_local_file(&refused), "{}", refused.display());
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
