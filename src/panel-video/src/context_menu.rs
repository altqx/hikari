use std::path::PathBuf;

use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{HotkeyWindow, Keymap};
use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition};
use serde_json::json;

/// DirectShow/decoder filter entry shown in the Video context menu's Filters submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFilterEntry {
    pub name: String,
    pub has_property_page: bool,
}

/// Single entry inside [`VideoContextMenuModel`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoContextMenuItem {
    pub id: &'static str,
    pub text: String,
    pub keys_text: String,
    pub visible: bool,
    pub enabled: bool,
    pub checkable: bool,
    pub checked: bool,
}

/// Recent file entry filtered to existing files on disk for the context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RecentMenuFile {
    pub label: String,
    pub path: PathBuf,
}

/// Structured model representing the Video panel right-click context menu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoContextMenuModel {
    pub opened: bool,
    pub playing: bool,
    pub has_video: bool,
    pub show_audio_tracks: bool,
    pub show_chapters: bool,
    pub show_recent: bool,
    /// The full screen bar's settings, only in full screen.
    pub fullscreen_bar: Option<(FullscreenBarPosition, FullscreenBarMode)>,
    pub fullscreen_bar_keys: String,
    /// How many monitors "Full screen on" lists; 0 hides it.
    pub monitors: usize,
    pub fullscreen_monitor: Option<usize>,
    pub show_filters: bool,
    pub recent_subtitles: Vec<RecentMenuFile>,
    pub recent_videos: Vec<RecentMenuFile>,
    pub filters: Vec<VideoFilterEntry>,
    pub items: Vec<VideoContextMenuItem>,
}

impl VideoContextMenuModel {
    pub fn item(&self, id: &str) -> Option<&VideoContextMenuItem> {
        self.items.iter().find(|item| item.id == id)
    }
}

/// Inputs required to construct [`VideoContextMenuModel`].
pub struct VideoContextMenuInputs<'a> {
    pub opened: bool,
    pub has_video: bool,
    pub has_audio_tracks: bool,
    pub has_chapters: bool,
    pub is_playing: bool,
    pub is_zoomed: bool,
    pub is_fullscreen: bool,
    pub render_cost_visible: bool,
    pub monitor_count: usize,
    pub fullscreen_monitor: Option<usize>,
    pub fullscreen_bar: (FullscreenBarPosition, FullscreenBarMode),
    pub recent_subtitles: &'a [String],
    pub recent_videos: &'a [String],
    pub filters: &'a [VideoFilterEntry],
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

/// Builds the localized Video context menu model for either docked or fullscreen presentation.
pub fn build_video_context_menu(inputs: VideoContextMenuInputs<'_>) -> VideoContextMenuModel {
    let i18n = inputs.i18n;
    let km = inputs.keymap;
    let keys = |action: &str, preferred: Option<HotkeyWindow>| {
        km.display_shortcut_for(action, preferred)
            .unwrap_or_default()
    };

    let full_screen_keys = match keys("VIDEO_FULL_SCREEN", Some(HotkeyWindow::Video)) {
        bound if !bound.is_empty() => bound,
        _ if inputs.is_fullscreen => escape_key_text(i18n),
        _ => "F".to_owned(),
    };
    let recent_subtitles = filter_existing_recent(inputs.recent_subtitles);
    let recent_videos = filter_existing_recent(inputs.recent_videos);
    let has_recent = !recent_subtitles.is_empty() || !recent_videos.is_empty();

    let items = vec![
        VideoContextMenuItem {
            id: "videoMenuOpenEditor",
            text: i18n.get("video-open-editor").into_owned(),
            keys_text: String::new(),
            visible: inputs.is_fullscreen,
            enabled: inputs.is_fullscreen,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuOpenVideo",
            text: i18n.get("video-open-video-2c15a1ed").into_owned(),
            keys_text: keys("GLOBAL_OPEN_VIDEO", Some(HotkeyWindow::Global)),
            visible: inputs.is_fullscreen,
            enabled: true,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuOpenSubtitles",
            text: i18n.get("video-open-subtitles-6416a30c").into_owned(),
            keys_text: keys("GLOBAL_OPEN_SUBS", Some(HotkeyWindow::Global)),
            visible: inputs.is_fullscreen,
            enabled: true,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuProgressBar",
            text: i18n.get("video-progress-bar").into_owned(),
            keys_text: keys("VIDEO_HIDE_PROGRESS_BAR", Some(HotkeyWindow::Video)),
            visible: inputs.is_fullscreen,
            enabled: inputs.is_fullscreen,
            checkable: true,
            checked: true,
        },
        VideoContextMenuItem {
            id: "videoMenuCopyCoords",
            text: i18n.get("video-copy-video-position").into_owned(),
            keys_text: keys("VIDEO_COPY_COORDS", Some(HotkeyWindow::Video)),
            visible: !inputs.is_fullscreen,
            enabled: true,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuFullScreen",
            text: i18n.get("video-full-screen").into_owned(),
            keys_text: full_screen_keys,
            visible: true,
            enabled: inputs.has_video,
            checkable: true,
            checked: inputs.is_fullscreen,
        },
        VideoContextMenuItem {
            id: "videoMenuResetZoom",
            text: i18n.get("video-reset-zoom-and-pan").into_owned(),
            keys_text: keys("GLOBAL_RESET_VIDEO_ZOOM", Some(HotkeyWindow::Global)),
            visible: true,
            enabled: inputs.has_video && inputs.is_zoomed,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuRenderCost",
            text: i18n.get("video-render-cost").into_owned(),
            keys_text: keys("GLOBAL_VIDEO_RENDER_COST", Some(HotkeyWindow::Global)),
            visible: true,
            enabled: inputs.has_video,
            checkable: true,
            checked: inputs.render_cost_visible,
        },
        VideoContextMenuItem {
            id: "videoMenuPlayPause",
            text: i18n
                .get(if inputs.is_playing {
                    "video-pause"
                } else {
                    "video-play"
                })
                .into_owned(),
            keys_text: keys("VIDEO_PLAY_PAUSE", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: inputs.has_video,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuStop",
            text: i18n.get("video-stop").into_owned(),
            keys_text: keys("VIDEO_STOP", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: inputs.has_video && inputs.is_playing,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuAspectRatio",
            text: i18n.get("video-change-aspect-ratio-95545b04").into_owned(),
            keys_text: keys("VIDEO_ASPECT_RATIO", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: true,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuSaveSubbedFrame",
            text: i18n.get("video-save-with-subtitles-as-png").into_owned(),
            keys_text: keys("VIDEO_SAVE_SUBBED_FRAME_TO_PNG", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: inputs.has_video && !inputs.is_playing,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuCopySubbedFrame",
            text: i18n.get("video-copy-with-subtitles").into_owned(),
            keys_text: keys(
                "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD",
                Some(HotkeyWindow::Video),
            ),
            visible: true,
            enabled: inputs.has_video && !inputs.is_playing,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuSaveSubtitles",
            text: i18n.get("video-save-subtitles-only-as-png").into_owned(),
            keys_text: keys("VIDEO_SAVE_SUBTITLES_TO_PNG", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: inputs.has_video && !inputs.is_playing,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuCopySubtitles",
            text: i18n.get("video-copy-subtitles-only").into_owned(),
            keys_text: keys(
                "VIDEO_COPY_SUBTITLES_TO_CLIPBOARD",
                Some(HotkeyWindow::Video),
            ),
            visible: true,
            enabled: inputs.has_video && !inputs.is_playing,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuSaveFrame",
            text: i18n.get("video-save-as-png").into_owned(),
            keys_text: keys("VIDEO_SAVE_FRAME_TO_PNG", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: inputs.has_video && !inputs.is_playing,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuCopyFrame",
            text: i18n.get("video-copy").into_owned(),
            keys_text: keys("VIDEO_COPY_FRAME_TO_CLIPBOARD", Some(HotkeyWindow::Video)),
            visible: true,
            enabled: inputs.has_video && !inputs.is_playing,
            checkable: false,
            checked: false,
        },
    ];

    VideoContextMenuModel {
        opened: inputs.opened,
        playing: inputs.is_playing,
        has_video: inputs.has_video,
        show_audio_tracks: inputs.has_video && inputs.has_audio_tracks,
        show_chapters: inputs.has_chapters,
        show_recent: inputs.is_fullscreen && has_recent,
        fullscreen_bar: inputs.is_fullscreen.then_some(inputs.fullscreen_bar),
        fullscreen_bar_keys: keys("VIDEO_FULLSCREEN_BAR", Some(HotkeyWindow::Video)),
        monitors: if inputs.monitor_count > 1 {
            inputs.monitor_count
        } else {
            0
        },
        fullscreen_monitor: inputs.fullscreen_monitor,
        show_filters: !inputs.filters.is_empty(),
        recent_subtitles,
        recent_videos,
        filters: inputs.filters.to_vec(),
        items,
    }
}

const MENU_ROW_IDS: [(&str, &str); 17] = [
    ("videoMenuCopyCoords", "VIDEO_COPY_COORDS"),
    ("videoMenuPlayPause", "VIDEO_PLAY_PAUSE"),
    ("videoMenuStop", "VIDEO_STOP"),
    ("videoMenuFullScreen", "VIDEO_FULL_SCREEN"),
    ("videoMenuOpenEditor", "video.menu.openEditor"),
    ("videoMenuOpenVideo", "GLOBAL_OPEN_VIDEO"),
    ("videoMenuOpenSubtitles", "GLOBAL_OPEN_SUBS"),
    ("videoMenuProgressBar", "VIDEO_HIDE_PROGRESS_BAR"),
    ("videoMenuRenderCost", "GLOBAL_VIDEO_RENDER_COST"),
    ("videoMenuAspectRatio", "video.aspect_ratio_popover"),
    ("videoMenuResetZoom", "GLOBAL_RESET_VIDEO_ZOOM"),
    ("videoMenuSaveFrame", "VIDEO_SAVE_FRAME_TO_PNG"),
    ("videoMenuCopyFrame", "VIDEO_COPY_FRAME_TO_CLIPBOARD"),
    ("videoMenuSaveSubbedFrame", "VIDEO_SAVE_SUBBED_FRAME_TO_PNG"),
    (
        "videoMenuCopySubbedFrame",
        "VIDEO_COPY_SUBBED_FRAME_TO_CLIPBOARD",
    ),
    ("videoMenuSaveSubtitles", "VIDEO_SAVE_SUBTITLES_TO_PNG"),
    (
        "videoMenuCopySubtitles",
        "VIDEO_COPY_SUBTITLES_TO_CLIPBOARD",
    ),
];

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

fn monitors_menu(model: &VideoContextMenuModel, i18n: &I18n) -> hikari_shell::MenuItem {
    let rows = (0..model.monitors)
        .map(|monitor| {
            let mut args = FluentArgs::new();
            args.set("arg1", monitor + 1);
            let label = i18n.format("video-monitor", &args);
            let checked = model.fullscreen_monitor == Some(monitor);
            radio_row(FULLSCREEN_ON_MONITOR, label, monitor, checked).into()
        })
        .collect();
    hikari_shell::MenuItem::submenu("video-full-screen-on", "video-full-screen-on", rows)
        .submenu_icon("monitor")
        .submenu_enabled(model.has_video)
}

fn recent_menu(model: &VideoContextMenuModel) -> hikari_shell::MenuItem {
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
    if !model.recent_subtitles.is_empty() {
        rows.push(M::heading("video-subtitles"));
        rows.extend(files(
            &model.recent_subtitles,
            "GLOBAL_OPEN_SUBS",
            "recent-subtitles",
        ));
    }
    if !model.recent_videos.is_empty() {
        if !rows.is_empty() {
            rows.push(M::Separator);
        }
        rows.push(M::heading("video-videos"));
        rows.extend(files(
            &model.recent_videos,
            "GLOBAL_OPEN_VIDEO",
            "recent-video",
        ));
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
    keys: &str,
    i18n: &I18n,
) -> hikari_shell::MenuItem {
    hikari_shell::MenuItem::submenu(
        "video-full-screen-bar",
        "video-full-screen-bar",
        fullscreen_bar_rows(bar, i18n),
    )
    .submenu_icon("show-toolbar")
    .submenu_detail(keys.to_owned())
}

fn model_row(model: &VideoContextMenuModel, id: &str) -> Option<hikari_shell::MenuItem> {
    let item = model.item(id)?;
    if !item.visible {
        return None;
    }
    let command = MENU_ROW_IDS.iter().find(|(row, _)| *row == id)?.1;
    let mut row = hikari_shell::LiteralMenuItem::new(command, item.text.clone())
        .shortcut(item.keys_text.clone())
        .enabled(item.enabled);
    if id == "videoMenuFullScreen" {
        row = row.checked(item.checked).closes_menu();
    }
    if id == "videoMenuAspectRatio" {
        row = row.icon("aspect-ratio");
    }
    if id == "videoMenuPlayPause" {
        row = row.icon(if model.playing {
            "media-pause"
        } else {
            "media-play"
        });
    }
    if id == "videoMenuOpenEditor" {
        row = row.icon("editor");
    }
    Some(row.into())
}

/// The `qt-final` Video panel menu (`tests/ui/context_menus.txt`, section "Video"), rows hidden
/// in the docked panel left out. `at` is the window point the menu belongs to.
pub fn video_panel_menu(
    model: &VideoContextMenuModel,
    at: gpui::Point<gpui::Pixels>,
    i18n: &I18n,
) -> Vec<hikari_shell::MenuItem> {
    use hikari_shell::{LiteralMenuItem, MenuItem as M};
    let row = |id: &str| model_row(model, id);
    let mut items: Vec<M> = Vec::new();
    items.extend(row("videoMenuCopyCoords").map(|copy| {
        match copy {
            M::Literal(copy) => copy
                .args(json!({ "x": f32::from(at.x), "y": f32::from(at.y) }))
                .into(),
            other => other,
        }
    }));
    items.extend(row("videoMenuPlayPause"));
    items.extend(row("videoMenuStop"));
    items.push(M::command("VIDEO_PREVIOUS_FILE", "video-previous-file"));
    items.push(M::command("VIDEO_NEXT_FILE", "video-next-file"));
    items.push(M::command("GLOBAL_JUMP_TO", "video-jump-to"));
    items.extend(row("videoMenuFullScreen"));
    if model.monitors > 0 {
        items.push(monitors_menu(model, i18n));
    }
    items.extend(row("videoMenuOpenEditor"));
    items.push(M::Separator);
    items.extend(row("videoMenuOpenVideo"));
    items.extend(row("videoMenuOpenSubtitles"));
    if model.show_recent {
        items.push(recent_menu(model));
    }
    items.push(M::Separator);
    let export: Vec<M> = [
        "videoMenuSaveFrame",
        "videoMenuCopyFrame",
        "",
        "videoMenuSaveSubbedFrame",
        "videoMenuCopySubbedFrame",
        "",
        "videoMenuSaveSubtitles",
        "videoMenuCopySubtitles",
    ]
    .iter()
    .filter_map(|id| {
        if id.is_empty() {
            Some(M::Separator)
        } else {
            row(id)
        }
    })
    .collect();
    items.push(M::submenu(
        "video-export-frame",
        "video-export-frame",
        export,
    ));
    if model.show_audio_tracks {
        items.push(M::submenu(
            "video-audio-track",
            "video-audio-track",
            Vec::new(),
        ));
    }
    if model.show_chapters {
        items.push(M::submenu("video-chapters", "video-chapters", Vec::new()));
    }
    items.push(M::Separator);
    items.extend(row("videoMenuProgressBar"));
    items.extend(row("videoMenuRenderCost"));
    if let Some(bar) = model.fullscreen_bar {
        items.push(fullscreen_bar_menu(bar, &model.fullscreen_bar_keys, i18n));
    }
    items.extend(row("videoMenuAspectRatio"));
    items.extend(row("videoMenuResetZoom"));
    if model.show_filters {
        let filters = model
            .filters
            .iter()
            .map(|f| {
                LiteralMenuItem::new("", f.name.clone())
                    .enabled(false)
                    .into()
            })
            .collect();
        items.push(M::submenu("video-filters", "video-filters", filters));
    }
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
