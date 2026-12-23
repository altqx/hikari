use std::path::Path;

use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_os_hooks::is_remote_drive;
use hikari_settings::{WindowId, ids};
use hikari_shell::{LiteralMenuItem, MenuItem, SettingsHandle, register_submenu_provider};
use hikari_workspace::{RecentFiles, is_missing_local_file};
use serde_json::json;

use super::translate_args;

const RECENT_MENUS: [(&str, &str, &str); 4] = [
    (
        "video-recently-opened-videos",
        ids::RECENT_VIDEO,
        "GLOBAL_OPEN_VIDEO",
    ),
    (
        "video-recently-opened-keyframes",
        ids::RECENT_KEYFRAMES,
        "GLOBAL_OPEN_KEYFRAMES",
    ),
    (
        "video-recently-opened-timecodes",
        ids::RECENT_TIMECODES,
        "GLOBAL_OPEN_TIMECODES",
    ),
    (
        "audio-recently-opened-audio",
        ids::RECENT_AUDIO,
        "GLOBAL_OPEN_AUDIO",
    ),
];

pub(super) fn fill_recent_menus(cx: &mut App) {
    for (submenu, setting, command) in RECENT_MENUS {
        register_submenu_provider(cx, submenu, move |cx| {
            recent_rows(&present_files(setting, cx), command, cx)
        });
    }
}

/// The remembered files of `setting` that still exist; the others are forgotten.
fn present_files(setting: &str, cx: &mut App) -> Vec<String> {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return Vec::new();
    };
    settings.update(cx, |settings, cx| {
        let mut recent = RecentFiles::new();
        recent.set(settings.list(setting, WindowId(0)));
        let missing =
            |path: &str| is_missing_local_file(path, |p| Path::new(p).is_file(), is_remote_drive);
        if recent.prune(missing) {
            let _ = settings.set(setting, recent.entries().to_vec(), cx);
        }
        recent.entries().to_vec()
    })
}

fn recent_rows(paths: &[String], command: &'static str, cx: &App) -> Vec<MenuItem> {
    paths
        .iter()
        .enumerate()
        .map(|(index, path)| {
            let name = Path::new(path)
                .file_name()
                .map_or_else(|| path.clone(), |name| name.to_string_lossy().into_owned());
            let mut args = FluentArgs::new();
            args.set("arg1", path.clone());
            LiteralMenuItem::new(command, format!("{} {name}", index + 1))
                .without_icon_and_shortcut()
                .help("")
                .tooltip(translate_args("main-window-open", &args, cx))
                .args(json!({ "file": path }))
                .enabled(true)
                .into()
        })
        .collect()
}

pub(crate) fn native_separators(path: &str) -> String {
    if cfg!(windows) {
        path.replace('/', std::path::MAIN_SEPARATOR_STR)
    } else {
        path.to_owned()
    }
}

pub(crate) fn remember_recent(id: &str, path: &str, cx: &mut App) {
    let path = native_separators(path);
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let mut recent = RecentFiles::new();
        recent.set(settings.list(id, WindowId(0)));
        recent.add(path, None);
        let _ = settings.set(id, recent.entries().to_vec(), cx);
    });
}

pub(crate) fn forget_recent(id: &str, path: &str, cx: &mut App) {
    let path = native_separators(path);
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let mut recent = RecentFiles::new();
        recent.set(settings.list(id, WindowId(0)));
        if recent.remove(&path) {
            let _ = settings.set(id, recent.entries().to_vec(), cx);
        }
    });
}
