use std::path::PathBuf;

use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{HotkeyWindow, Keymap};
use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition};
use serde_json::json;

struct RecentMenuFile {
    label: String,
    path: PathBuf,
}

pub struct VideoContextMenuInputs<'a> {
    pub has_video: bool,
    pub has_audio_tracks: bool,
    pub has_chapters: bool,
    pub is_playing: bool,
    pub is_zoomed: bool,
    pub is_fullscreen: bool,
    pub monitor_count: usize,
    pub fullscreen_monitor: Option<usize>,
    pub fullscreen_bar: (FullscreenBarPosition, FullscreenBarMode),
    pub recent_subtitles: &'a [String],
    pub recent_videos: &'a [String],
    pub keymap: &'a Keymap,
    pub i18n: &'a I18n,
}

fn filter_existing_recent(paths: &[String]) -> Vec<RecentMenuFile> {
    paths
        .iter()
        .filter_map(|raw| {
            let path = PathBuf::from(raw);
            if !path.is_file() {
                return None;
            }
            let label = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| raw.clone());
            Some(RecentMenuFile { label, path })
        })
        .collect()
}

pub(crate) fn escape_key_text(i18n: &I18n) -> String {
    if cfg!(target_os = "macos") {
        "\u{238B}".to_owned()
    } else {
        i18n.get("video-esc").into_owned()
    }
}

pub(crate) const FULLSCREEN_ON_MONITOR: &str = "video.menu.fullscreenOnMonitor";
pub(crate) const FULLSCREEN_BAR_POSITION: &str = "video.menu.fullscreenBarPosition";
pub(crate) const FULLSCREEN_BAR_MODE: &str = "video.menu.fullscreenBarMode";
pub(crate) const FULLSCREEN_SETTINGS: &str = "GLOBAL_SETTINGS";

pub(crate) fn radio_row(
    command: &'static str,
    label: String,
    value: usize,
    checked: bool,
) -> hikari_shell::LiteralMenuItem {
    hikari_shell::LiteralMenuItem::new(command, label)
        .args(json!({ "value": value }))
        .enabled(true)
        .radio(checked)
}

fn monitors_menu(inputs: &VideoContextMenuInputs<'_>) -> hikari_shell::MenuItem {
    let rows = (0..inputs.monitor_count)
        .map(|monitor| {
            let mut args = FluentArgs::new();
            args.set("arg1", monitor + 1);
            let label = inputs.i18n.format("video-monitor", &args);
            let checked = inputs.fullscreen_monitor == Some(monitor);
            radio_row(FULLSCREEN_ON_MONITOR, label, monitor, checked).into()
        })
        .collect();
    hikari_shell::MenuItem::submenu("video-full-screen-on", "video-full-screen-on", rows)
        .submenu_icon("monitor")
        .submenu_enabled(inputs.has_video)
}

fn recent_menu(subtitles: &[RecentMenuFile], videos: &[RecentMenuFile]) -> hikari_shell::MenuItem {
    use hikari_shell::MenuItem as M;
    let files = |files: &[RecentMenuFile], command: &'static str, icon: &'static str| {
        files
            .iter()
            .map(|file| {
                hikari_shell::LiteralMenuItem::new(command, file.label.clone())
                    .args(json!({ "file": file.path }))
                    .icon(icon)
                    .enabled(true)
                    .into()
            })
            .collect::<Vec<M>>()
    };
    let mut rows = Vec::new();
    if !subtitles.is_empty() {
        rows.push(M::heading("video-subtitles"));
        rows.extend(files(subtitles, "GLOBAL_OPEN_SUBS", "recent-subtitles"));
    }
    if !videos.is_empty() {
        if !rows.is_empty() {
            rows.push(M::Separator);
        }
        rows.push(M::heading("video-videos"));
        rows.extend(files(videos, "GLOBAL_OPEN_VIDEO", "recent-video"));
    }
    M::submenu("video-recently-opened", "video-recently-opened", rows)
        .submenu_icon("recent-subtitles")
}

pub(crate) fn fullscreen_bar_rows(
    (position, mode): (FullscreenBarPosition, FullscreenBarMode),
    i18n: &I18n,
) -> Vec<hikari_shell::MenuItem> {
    use hikari_shell::MenuItem as M;
    let text = |id: &str| i18n.get(id).into_owned();
    let positions = [
        (
            FullscreenBarPosition::Below,
            "video-below-the-picture-letterbox",
        ),
        (FullscreenBarPosition::Over, "video-over-the-picture"),
    ]
    .map(|(value, label)| {
        radio_row(
            FULLSCREEN_BAR_POSITION,
            text(label),
            value as usize,
            value == position,
        )
        .into()
    });
    let modes = [
        (
            FullscreenBarMode::Auto,
            "video-auto-hide",
            "video-show-it-when-the-pointer",
        ),
        (
            FullscreenBarMode::Always,
            "video-always",
            "video-keep-the-bar-shown",
        ),
        (
            FullscreenBarMode::Never,
            "video-never",
            "video-picture-only",
        ),
    ]
    .map(|(value, label, help)| {
        radio_row(
            FULLSCREEN_BAR_MODE,
            text(label),
            value as usize,
            value == mode,
        )
        .help(text(help))
        .into()
    });
    vec![
        M::submenu("video-bar-position", "video-bar-position", positions.into())
            .submenu_icon("align-bottom"),
        M::submenu("video-show-bar", "video-show-bar", modes.into()).submenu_icon("show"),
        hikari_shell::LiteralMenuItem::new(FULLSCREEN_SETTINGS, text("video-full-screen-settings"))
            .args(json!({ "page": "video" }))
            .icon("settings-video")
            .enabled(true)
            .into(),
    ]
}

fn fullscreen_bar_menu(
    bar: (FullscreenBarPosition, FullscreenBarMode),
    keys: String,
    i18n: &I18n,
) -> hikari_shell::MenuItem {
    hikari_shell::MenuItem::submenu(
        "video-full-screen-bar",
        "video-full-screen-bar",
        fullscreen_bar_rows(bar, i18n),
    )
    .submenu_icon("show-toolbar")
    .submenu_detail(keys)
}

pub fn video_panel_menu(
    inputs: &VideoContextMenuInputs<'_>,
    at: gpui::Point<gpui::Pixels>,
) -> Vec<hikari_shell::MenuItem> {
    use hikari_shell::{LiteralMenuItem, MenuItem as M};
    let i18n = inputs.i18n;
    let keys = |action: &str| {
        let window = if action.starts_with("GLOBAL_") {
            HotkeyWindow::Global
        } else {
            HotkeyWindow::Video
        };
        inputs
            .keymap
            .display_shortcut_for(action, Some(window))
            .unwrap_or_default()
    };
    let row = |command: &'static str, label: &str, enabled: bool| {
        LiteralMenuItem::new(command, i18n.get(label).into_owned())
            .shortcut(keys(command))
            .enabled(enabled)
    };
    let mut items: Vec<M> = Vec::new();
    if !inputs.is_fullscreen {
        items.push(
            row("VIDEO_COPY_COORDS", "video-copy-video-position", true)
                .args(json!({ "x": f32::from(at.x), "y": f32::from(at.y) }))
                .into(),
        );
    }
    let (play_label, play_icon) = if inputs.is_playing {
        ("video-pause", "media-pause")
    } else {
        ("video-play", "media-play")
    };
    items.push(
        row("VIDEO_PLAY_PAUSE", play_label, inputs.has_video)
            .icon(play_icon)
            .into(),
    );
    let can_stop = inputs.has_video && inputs.is_playing;
    items.push(row("VIDEO_STOP", "video-stop", can_stop).into());
    items.push(M::command("VIDEO_PREVIOUS_FILE", "video-previous-file"));
    items.push(M::command("VIDEO_NEXT_FILE", "video-next-file"));
    items.push(M::command("GLOBAL_JUMP_TO", "video-jump-to"));
    let full_screen_keys = match keys("VIDEO_FULL_SCREEN") {
        bound if !bound.is_empty() => bound,
        _ if inputs.is_fullscreen => escape_key_text(i18n),
        _ => "F".to_owned(),
    };
    items.push(
        row("VIDEO_FULL_SCREEN", "video-full-screen", inputs.has_video)
            .shortcut(full_screen_keys)
            .checked(inputs.is_fullscreen)
            .closes_menu()
            .into(),
    );
    if inputs.monitor_count > 1 {
        items.push(monitors_menu(inputs));
    }
    if inputs.is_fullscreen {
        items.push(
            row("video.menu.openEditor", "video-open-editor", true)
                .icon("editor")
                .into(),
        );
    }
    items.push(M::Separator);
    if inputs.is_fullscreen {
        items.push(row("GLOBAL_OPEN_VIDEO", "video-open-video-2c15a1ed", true).into());
        items.push(row("GLOBAL_OPEN_SUBS", "video-open-subtitles-6416a30c", true).into());
        let subtitles = filter_existing_recent(inputs.recent_subtitles);
        let videos = filter_existing_recent(inputs.recent_videos);
        if !subtitles.is_empty() || !videos.is_empty() {
            items.push(recent_menu(&subtitles, &videos));
        }
    }
    items.push(M::Separator);
    let export_row = |command: &'static str, label: &str| -> M {
        row(command, label, inputs.has_video && !inputs.is_playing).into()
    };
    let export = vec![
        export_row("VIDEO_SAVE_FRAME_TO_PNG", "video-save-as-png"),
        export_row("VIDEO_COPY_FRAME_TO_CLIPBOARD", "video-copy"),
        M::Separator,
        export_row(
            "VIDEO_SAVE_SUBBED_FRAME_TO_PNG",
            "video-save-with-subtitles-as-png",
        ),
        export_row(
            "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD",
            "video-copy-with-subtitles",
        ),
        M::Separator,
        export_row(
            "VIDEO_SAVE_SUBTITLES_TO_PNG",
            "video-save-subtitles-only-as-png",
        ),
        export_row(
            "VIDEO_COPY_SUBTITLES_TO_CLIPBOARD",
            "video-copy-subtitles-only",
        ),
    ];
    items.push(M::submenu(
        "video-export-frame",
        "video-export-frame",
        export,
    ));
    if inputs.has_video && inputs.has_audio_tracks {
        items.push(M::submenu(
            "video-audio-track",
            "video-audio-track",
            Vec::new(),
        ));
    }
    if inputs.has_chapters {
        items.push(M::submenu("video-chapters", "video-chapters", Vec::new()));
    }
    items.push(M::Separator);
    if inputs.is_fullscreen {
        items.push(row("VIDEO_HIDE_PROGRESS_BAR", "video-progress-bar", true).into());
    }
    items.push(
        row(
            "GLOBAL_VIDEO_RENDER_COST",
            "video-render-cost",
            inputs.has_video,
        )
        .into(),
    );
    if inputs.is_fullscreen {
        items.push(fullscreen_bar_menu(
            inputs.fullscreen_bar,
            keys("VIDEO_FULLSCREEN_BAR"),
            i18n,
        ));
    }
    items.push(
        row(
            "video.aspect_ratio_popover",
            "video-change-aspect-ratio-95545b04",
            true,
        )
        .shortcut(keys("VIDEO_ASPECT_RATIO"))
        .icon("aspect-ratio")
        .into(),
    );
    items.push(
        row(
            "GLOBAL_RESET_VIDEO_ZOOM",
            "video-reset-zoom-and-pan",
            inputs.has_video && inputs.is_zoomed,
        )
        .into(),
    );
    items.push(M::submenu(
        "video-zoom-level",
        "video-zoom-level",
        vec![
            M::command("GLOBAL_VIDEO_ZOOM_FIT", "main-window-fit-to-panel"),
            M::command("GLOBAL_VIDEO_ZOOM_50", "main-window-zoom-50"),
            M::command("GLOBAL_VIDEO_ZOOM_100", "main-window-zoom-100"),
            M::command("GLOBAL_VIDEO_ZOOM_200", "main-window-zoom-200"),
            M::command(
                "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
                "main-window-1-1-device-pixels",
            ),
            M::Separator,
            M::command("GLOBAL_VIDEO_ZOOM_IN", "main-window-zoom-in"),
            M::command("GLOBAL_VIDEO_ZOOM_OUT", "main-window-zoom-out"),
        ],
    ));
    items.push(M::Separator);
    items.push(M::command("VIDEO_DELETE_FILE", "video-unload-video"));
    items
}
