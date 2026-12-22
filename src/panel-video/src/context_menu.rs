use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

static SNAPSHOT_TMP_COUNTER: AtomicU64 = AtomicU64::new(0);

use gpui::{App, Global, VideoFrameData, VideoPixelFormat};
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{HotkeyWindow, Keymap};
use hikari_video::fullscreen::{FullscreenBarMode, FullscreenBarPosition};
use image::{ColorType, ImageEncoder, codecs::png::PngEncoder};
use serde_json::json;

/// DirectShow/decoder filter entry shown in the Video context menu's Filters submenu.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VideoFilterEntry {
    pub name: String,
    pub has_property_page: bool,
}

/// Snapshot export mode selected from the Video context menu or hotkeys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VideoSnapshotMode {
    RawVideo,
    SubbedVideo,
    SubtitlesOnly,
}

/// Straight-alpha RGBA8 frame snapshot produced for clipboard copy or PNG export.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CapturedRgbaSnapshot {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

impl CapturedRgbaSnapshot {
    /// Encodes the RGBA8 snapshot into a PNG byte buffer.
    pub fn encode_png(&self) -> Result<Vec<u8>, String> {
        let mut out = Vec::new();
        let encoder = PngEncoder::new(&mut out);
        encoder
            .write_image(&self.rgba, self.width, self.height, ColorType::Rgba8.into())
            .map_err(|e| format!("PNG encode failed: {e}"))?;
        Ok(out)
    }

    /// Writes the encoded PNG atomically to `path`, refusing symlinks and directories.
    pub fn save_png_atomic(&self, path: &Path) -> Result<(), String> {
        if let Ok(meta) = fs::symlink_metadata(path)
            && (meta.file_type().is_symlink() || meta.is_dir())
        {
            return Err("refusing to write snapshot to a symlink or directory".to_owned());
        }
        let png = self.encode_png()?;
        let parent = path.parent().unwrap_or_else(|| Path::new("."));
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("snapshot.png");
        let seq = SNAPSHOT_TMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp_path = parent.join(format!(".{file_name}.{}.{seq}.tmp", std::process::id()));
        {
            let mut f = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&tmp_path)
                .map_err(|e| format!("failed creating snapshot temp file: {e}"))?;
            if let Err(e) = f.write_all(&png).and_then(|()| f.sync_all()) {
                let _ = fs::remove_file(&tmp_path);
                return Err(format!("failed writing snapshot PNG: {e}"));
            }
        }
        #[cfg(windows)]
        {
            if let Ok(meta) = fs::symlink_metadata(path) {
                if meta.file_type().is_symlink() || meta.is_dir() {
                    let _ = fs::remove_file(&tmp_path);
                    return Err("refusing to overwrite snapshot symlink or directory".to_owned());
                }
                if let Err(e) = fs::remove_file(path) {
                    let _ = fs::remove_file(&tmp_path);
                    return Err(format!("failed replacing existing snapshot PNG: {e}"));
                }
            }
        }
        fs::rename(&tmp_path, path).map_err(|e| {
            let _ = fs::remove_file(&tmp_path);
            format!("failed committing snapshot PNG: {e}")
        })?;
        Ok(())
    }
}

/// Sink receiving copied video frame snapshots (backed by system clipboard or headless test spy).
pub trait VideoSnapshotClipboard: Send + Sync + 'static {
    fn write_snapshot(&self, snapshot: &CapturedRgbaSnapshot) -> Result<(), String>;
    fn read_snapshot(&self) -> Option<CapturedRgbaSnapshot>;
}

/// In-memory [`VideoSnapshotClipboard`] retaining the latest copied PNG + RGBA pixels.
#[derive(Default)]
pub struct MemorySnapshotClipboard {
    latest: Mutex<Option<(CapturedRgbaSnapshot, Vec<u8>)>>,
}

impl MemorySnapshotClipboard {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn last_png(&self) -> Option<Vec<u8>> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(_, p)| p.clone())
    }
}

impl VideoSnapshotClipboard for MemorySnapshotClipboard {
    fn write_snapshot(&self, snapshot: &CapturedRgbaSnapshot) -> Result<(), String> {
        let png = snapshot.encode_png()?;
        *self.latest.lock().unwrap_or_else(|e| e.into_inner()) = Some((snapshot.clone(), png));
        Ok(())
    }

    fn read_snapshot(&self) -> Option<CapturedRgbaSnapshot> {
        self.latest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|(s, _)| s.clone())
    }
}

/// Global handle supplying the active [`VideoSnapshotClipboard`].
pub struct VideoSnapshotClipboardHandle(pub Arc<dyn VideoSnapshotClipboard>);

impl Global for VideoSnapshotClipboardHandle {}

/// Installs `clipboard` as the global [`VideoSnapshotClipboardHandle`].
pub fn install_video_snapshot_clipboard(clipboard: Arc<dyn VideoSnapshotClipboard>, cx: &mut App) {
    cx.set_global(VideoSnapshotClipboardHandle(clipboard));
}

fn checked_rgba_len(width: u32, height: u32) -> Option<usize> {
    usize::try_from(width)
        .ok()?
        .checked_mul(usize::try_from(height).ok()?)?
        .checked_mul(4)
}

fn decode_yuv_frame_to_rgba(frame: &VideoFrameData) -> Option<Vec<u8>> {
    let len = checked_rgba_len(frame.width, frame.height)?;
    let w = frame.width as usize;
    let h = frame.height as usize;
    match frame.format {
        VideoPixelFormat::Rgba8Premul => {
            let plane = frame.planes[0].as_ref()?;
            let mut rgba = vec![0u8; len];
            let stride = plane.stride as usize;
            for y in 0..h {
                let row_start = y.checked_mul(stride)?;
                let row_end = row_start.checked_add(w.checked_mul(4)?)?;
                let src = plane.bytes.get(row_start..row_end)?;
                let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let a = i32::from(src[x * 4 + 3]);
                    if a == 0 {
                        continue;
                    }
                    let unpremul = |c: u8| ((i32::from(c) * 255 + a / 2) / a).min(255) as u8;
                    dst[x * 4] = unpremul(src[x * 4]);
                    dst[x * 4 + 1] = unpremul(src[x * 4 + 1]);
                    dst[x * 4 + 2] = unpremul(src[x * 4 + 2]);
                    dst[x * 4 + 3] = src[x * 4 + 3];
                }
            }
            Some(rgba)
        }
        VideoPixelFormat::Yuv420p8 => {
            let yp = frame.planes[0].as_ref()?;
            let up = frame.planes[1].as_ref()?;
            let vp = frame.planes[2].as_ref()?;
            let mut rgba = vec![255u8; len];
            let (ys, us, vs) = (yp.stride as usize, up.stride as usize, vp.stride as usize);
            for y in 0..h {
                let uy = y / 2;
                let y_row = y.checked_mul(ys)?;
                let u_row = uy.checked_mul(us)?;
                let v_row = uy.checked_mul(vs)?;
                let dst_row = y.checked_mul(w)?;
                for x in 0..w {
                    let ux = x / 2;
                    let yv = f64::from(*yp.bytes.get(y_row.checked_add(x)?)?);
                    let uv = f64::from(*up.bytes.get(u_row.checked_add(ux)?)?) - 128.0;
                    let vv = f64::from(*vp.bytes.get(v_row.checked_add(ux)?)?) - 128.0;
                    let c = (yv - 16.0).max(0.0) * 1.164383;
                    let r = (c + 1.596027 * vv).round().clamp(0.0, 255.0) as u8;
                    let g = (c - 0.391762 * uv - 0.812968 * vv)
                        .round()
                        .clamp(0.0, 255.0) as u8;
                    let b = (c + 2.017232 * uv).round().clamp(0.0, 255.0) as u8;
                    let idx = dst_row.checked_add(x)?.checked_mul(4)?;
                    rgba[idx] = r;
                    rgba[idx + 1] = g;
                    rgba[idx + 2] = b;
                    rgba[idx + 3] = 255;
                }
            }
            Some(rgba)
        }
        _ => None,
    }
}

fn composite_premul_overlay_over_rgba(
    base: &mut [u8],
    width: u32,
    height: u32,
    overlay: &VideoFrameData,
) -> Option<()> {
    if overlay.format != VideoPixelFormat::Rgba8Premul
        || overlay.width != width
        || overlay.height != height
    {
        return None;
    }
    let plane = overlay.planes[0].as_ref()?;
    let (w, h, stride) = (width as usize, height as usize, plane.stride as usize);
    for y in 0..h {
        let row_start = y.checked_mul(stride)?;
        let row_end = row_start.checked_add(w.checked_mul(4)?)?;
        let src = plane.bytes.get(row_start..row_end)?;
        let dst = &mut base[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let a = i32::from(src[x * 4 + 3]);
            if a == 0 {
                continue;
            }
            let inv = 255 - a;
            for ch in 0..3 {
                let ov = i32::from(src[x * 4 + ch]);
                let bg = i32::from(dst[x * 4 + ch]);
                dst[x * 4 + ch] = (ov + (bg * inv + 127) / 255).min(255) as u8;
            }
            dst[x * 4 + 3] = 255;
        }
    }
    Some(())
}

/// Captures a [`CapturedRgbaSnapshot`] from the active GPU video and subtitle overlay frames.
pub fn capture_video_snapshot(
    video: Option<&VideoFrameData>,
    subtitle: Option<&VideoFrameData>,
    mode: VideoSnapshotMode,
) -> Option<CapturedRgbaSnapshot> {
    match mode {
        VideoSnapshotMode::RawVideo => {
            let vf = video?;
            let rgba = decode_yuv_frame_to_rgba(vf)?;
            Some(CapturedRgbaSnapshot {
                width: vf.width,
                height: vf.height,
                rgba,
            })
        }
        VideoSnapshotMode::SubbedVideo => {
            let vf = video?;
            let mut rgba = decode_yuv_frame_to_rgba(vf)?;
            if let Some(sub) = subtitle {
                let _ = composite_premul_overlay_over_rgba(&mut rgba, vf.width, vf.height, sub);
            }
            Some(CapturedRgbaSnapshot {
                width: vf.width,
                height: vf.height,
                rgba,
            })
        }
        VideoSnapshotMode::SubtitlesOnly => {
            if let Some(sub) = subtitle {
                let rgba = decode_yuv_frame_to_rgba(sub)?;
                Some(CapturedRgbaSnapshot {
                    width: sub.width,
                    height: sub.height,
                    rgba,
                })
            } else {
                let vf = video?;
                let len = checked_rgba_len(vf.width, vf.height)?;
                Some(CapturedRgbaSnapshot {
                    width: vf.width,
                    height: vf.height,
                    rgba: vec![0u8; len],
                })
            }
        }
    }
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
    pub show_export_frame: bool,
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
            visible: inputs.has_video && !inputs.is_fullscreen,
            enabled: inputs.has_video,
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
            enabled: inputs.has_video,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuSaveSubbedFrame",
            text: i18n.get("video-save-with-subtitles-as-png").into_owned(),
            keys_text: keys("VIDEO_SAVE_SUBBED_FRAME_TO_PNG", Some(HotkeyWindow::Video)),
            visible: inputs.has_video,
            enabled: inputs.has_video,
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
            visible: inputs.has_video,
            enabled: inputs.has_video,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuSaveSubtitles",
            text: i18n.get("video-save-subtitles-only-as-png").into_owned(),
            keys_text: keys("VIDEO_SAVE_SUBTITLES_TO_PNG", Some(HotkeyWindow::Video)),
            visible: inputs.has_video,
            enabled: inputs.has_video,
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
            visible: inputs.has_video,
            enabled: inputs.has_video,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuSaveFrame",
            text: i18n.get("video-save-as-png").into_owned(),
            keys_text: keys("VIDEO_SAVE_FRAME_TO_PNG", Some(HotkeyWindow::Video)),
            visible: inputs.has_video,
            enabled: inputs.has_video,
            checkable: false,
            checked: false,
        },
        VideoContextMenuItem {
            id: "videoMenuCopyFrame",
            text: i18n.get("video-copy").into_owned(),
            keys_text: keys("VIDEO_COPY_FRAME_TO_CLIPBOARD", Some(HotkeyWindow::Video)),
            visible: inputs.has_video,
            enabled: inputs.has_video,
            checkable: false,
            checked: false,
        },
    ];

    VideoContextMenuModel {
        opened: inputs.opened,
        playing: inputs.is_playing,
        show_export_frame: inputs.has_video,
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

fn radio_row(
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

fn fullscreen_bar_menu(
    (position, mode): (FullscreenBarPosition, FullscreenBarMode),
    keys: &str,
    i18n: &I18n,
) -> hikari_shell::MenuItem {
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
    M::submenu(
        "video-full-screen-bar",
        "video-full-screen-bar",
        vec![
            M::submenu("video-bar-position", "video-bar-position", positions.into())
                .submenu_icon("align-bottom"),
            M::submenu("video-show-bar", "video-show-bar", modes.into()).submenu_icon("show"),
            hikari_shell::LiteralMenuItem::new(
                FULLSCREEN_SETTINGS,
                text("video-full-screen-settings"),
            )
            .args(json!({ "page": "video" }))
            .icon("settings-video")
            .enabled(true)
            .into(),
        ],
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
    Some(row.into())
}

/// The `qt-final` Video panel menu (`tests/ui/context_menus.txt`, section "Video"), rows hidden
/// in the docked panel left out.
pub fn video_panel_menu(model: &VideoContextMenuModel, i18n: &I18n) -> Vec<hikari_shell::MenuItem> {
    use hikari_shell::{LiteralMenuItem, MenuItem as M};
    let row = |id: &str| model_row(model, id);
    let command = |command: &'static str, ftl: &str| -> M {
        LiteralMenuItem::new(command, i18n.get(ftl).into_owned())
            .enabled(true)
            .into()
    };
    let mut items: Vec<M> = Vec::new();
    items.extend(row("videoMenuCopyCoords"));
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
    if model.show_export_frame {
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
            command("GLOBAL_VIDEO_ZOOM_FIT", "main-window-fit-to-panel"),
            command("GLOBAL_VIDEO_ZOOM_50", "main-window-zoom-50"),
            command("GLOBAL_VIDEO_ZOOM_100", "main-window-zoom-100"),
            command("GLOBAL_VIDEO_ZOOM_200", "main-window-zoom-200"),
            command(
                "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
                "main-window-1-1-device-pixels",
            ),
            M::Separator,
            command("GLOBAL_VIDEO_ZOOM_IN", "main-window-zoom-in"),
            command("GLOBAL_VIDEO_ZOOM_OUT", "main-window-zoom-out"),
        ],
    ));
    items.push(M::Separator);
    items.push(M::command("VIDEO_DELETE_FILE", "video-unload-video"));
    items
}
