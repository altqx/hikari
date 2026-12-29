use gpui::{
    App, CursorStyle, Decorations, MouseButton, ResizeEdge, Window, WindowDecorations, div,
    prelude::*, px,
};

use crate::preferences::ShellPreferences;

/// Desktop environment category used to choose between custom and system title bars.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Desktop {
    Windows,
    Kde,
    Gnome,
    Tiling,
    Other,
    Unsupported,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopEnvironment {
    pub platform: String,
    pub current_desktop: String,
    pub session_desktop: String,
    pub markers: Vec<String>,
}

const TILING_NAMES: &[&str] = &[
    "sway",
    "hyprland",
    "niri",
    "river",
    "i3",
    "bspwm",
    "dwm",
    "dwl",
    "awesome",
    "qtile",
    "xmonad",
    "herbstluftwm",
    "leftwm",
    "spectrwm",
    "wmii",
    "ratpoison",
    "stumpwm",
    "notion",
];

const TILING_MARKERS: &[&str] = &[
    "SWAYSOCK",
    "I3SOCK",
    "HYPRLAND_INSTANCE_SIGNATURE",
    "NIRI_SOCKET",
];

fn split_desktop_tokens(raw: &str) -> impl Iterator<Item = String> + '_ {
    raw.split(':')
        .map(|token| token.trim().to_ascii_lowercase())
        .filter(|token| !token.is_empty())
}

pub fn classify_desktop(env: &DesktopEnvironment) -> Desktop {
    if env.platform == "windows" {
        return Desktop::Windows;
    }
    if !env.platform.starts_with("wayland") && env.platform != "xcb" {
        return Desktop::Unsupported;
    }
    let names: Vec<String> = split_desktop_tokens(&env.current_desktop)
        .chain(split_desktop_tokens(&env.session_desktop))
        .collect();
    let tiling_name = names
        .iter()
        .any(|name| TILING_NAMES.contains(&name.as_str()));
    let tiling_marker = env
        .markers
        .iter()
        .any(|marker| TILING_MARKERS.contains(&marker.as_str()));
    if tiling_name || tiling_marker {
        return Desktop::Tiling;
    }
    if names.iter().any(|name| name == "kde") {
        return Desktop::Kde;
    }
    if names
        .iter()
        .any(|name| name == "gnome" || name == "gnome-classic")
    {
        return Desktop::Gnome;
    }
    Desktop::Other
}

impl DesktopEnvironment {
    /// The running session, read as qt-final's `currentEnvironment` does.
    pub fn current() -> Self {
        let var = |name: &str| std::env::var(name).unwrap_or_default();
        let platform = if cfg!(windows) {
            "windows"
        } else if cfg!(target_os = "macos") {
            "cocoa"
        } else if !var("WAYLAND_DISPLAY").is_empty() {
            "wayland"
        } else if !var("DISPLAY").is_empty() {
            "xcb"
        } else {
            ""
        };
        let mut session_desktop = var("XDG_SESSION_DESKTOP");
        if session_desktop.is_empty() {
            session_desktop = var("DESKTOP_SESSION");
        }
        Self {
            platform: platform.to_owned(),
            current_desktop: var("XDG_CURRENT_DESKTOP"),
            session_desktop,
            markers: TILING_MARKERS
                .iter()
                .filter(|marker| !var(marker).is_empty())
                .map(|marker| (*marker).to_owned())
                .collect(),
        }
    }
}

/// Whether this process draws through Wayland, where the compositor places windows.
pub(crate) fn is_wayland() -> bool {
    DesktopEnvironment::current().platform == "wayland"
}

/// The desktop this process runs on, classified once.
pub fn current_desktop() -> Desktop {
    static DESKTOP: std::sync::OnceLock<Desktop> = std::sync::OnceLock::new();
    *DESKTOP.get_or_init(|| classify_desktop(&DesktopEnvironment::current()))
}

/// Who draws a window's title bar: us (frameless) or the window manager.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FrameMode {
    Custom,
    System,
}

impl FrameMode {
    pub fn decorations(self) -> WindowDecorations {
        match self {
            Self::Custom => WindowDecorations::Client,
            Self::System => WindowDecorations::Server,
        }
    }
}

/// The frame every main window and dialog uses for the current `appearance.titleBar`.
pub fn frame_mode(cx: &App) -> FrameMode {
    let setting = cx
        .try_global::<ShellPreferences>()
        .map_or("auto", |prefs| prefs.title_bar.as_str());
    if uses_system_title_bar(setting, current_desktop()) {
        FrameMode::System
    } else {
        FrameMode::Custom
    }
}

/// The frame `window` really has: a compositor without server-side decorations leaves it to us.
pub fn granted_frame(window: &Window, cx: &App) -> FrameMode {
    // gpui reports the granted decorations only on Linux; Windows and macOS always say Server.
    if !cfg!(any(target_os = "linux", target_os = "freebsd")) {
        return frame_mode(cx);
    }
    match window.window_decorations() {
        Decorations::Client { .. } => FrameMode::Custom,
        Decorations::Server => FrameMode::System,
    }
}

const RESIZE_BAND: f32 = 4.0;
const RESIZE_CORNER: f32 = RESIZE_BAND + 6.0;

/// qt-final's `MainWindowEdges`: the bands that resize a window whose frame we draw. The caller's
/// root must be `relative` and fill the window; `None` when the system resizes it.
pub fn resize_edges(window: &Window, cx: &App) -> Option<impl IntoElement + use<>> {
    let system_resizes = cfg!(windows)
        || window.is_maximized()
        || window.is_fullscreen()
        || granted_frame(window, cx) == FrameMode::System;
    if system_resizes {
        return None;
    }
    let size = window.viewport_size();
    let (width, height) = (f32::from(size.width), f32::from(size.height));
    let (band, corner) = (RESIZE_BAND, RESIZE_CORNER);
    let (right, bottom) = (width - band, height - band);
    let (far_x, far_y) = (width - corner, height - corner);
    let (across, down) = (width - 2.0 * corner, height - 2.0 * corner);
    let strips = [
        (ResizeEdge::Left, 0.0, corner, band, down),
        (ResizeEdge::Right, right, corner, band, down),
        (ResizeEdge::Top, corner, 0.0, across, band),
        (ResizeEdge::Bottom, corner, bottom, across, band),
        (ResizeEdge::TopLeft, 0.0, 0.0, corner, band),
        (ResizeEdge::TopLeft, 0.0, 0.0, band, corner),
        (ResizeEdge::TopRight, far_x, 0.0, corner, band),
        (ResizeEdge::TopRight, right, 0.0, band, corner),
        (ResizeEdge::BottomLeft, 0.0, bottom, corner, band),
        (ResizeEdge::BottomLeft, 0.0, far_y, band, corner),
        (ResizeEdge::BottomRight, far_x, bottom, corner, band),
        (ResizeEdge::BottomRight, right, far_y, band, corner),
    ];
    Some(
        div()
            .absolute()
            .inset_0()
            .children(
                strips
                    .into_iter()
                    .enumerate()
                    .map(|(index, (edge, x, y, w, h))| {
                        div()
                            .id(("window-resize-edge", index))
                            .absolute()
                            .left(px(x))
                            .top(px(y))
                            .w(px(w))
                            .h(px(h))
                            .occlude()
                            .cursor(resize_cursor(edge))
                            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                                cx.stop_propagation();
                                window.start_window_resize(edge);
                            })
                    }),
            ),
    )
}

fn resize_cursor(edge: ResizeEdge) -> CursorStyle {
    match edge {
        ResizeEdge::Left | ResizeEdge::Right => CursorStyle::ResizeLeftRight,
        ResizeEdge::Top | ResizeEdge::Bottom => CursorStyle::ResizeUpDown,
        ResizeEdge::TopLeft | ResizeEdge::BottomRight => CursorStyle::ResizeUpLeftDownRight,
        ResizeEdge::TopRight | ResizeEdge::BottomLeft => CursorStyle::ResizeUpRightDownLeft,
    }
}

pub const fn system_title_bar_by_default(desktop: Desktop) -> bool {
    !matches!(desktop, Desktop::Windows | Desktop::Kde | Desktop::Gnome)
}

pub fn uses_system_title_bar(setting: &str, desktop: Desktop) -> bool {
    if desktop == Desktop::Unsupported || setting == "system" {
        return true;
    }
    if setting == "custom" {
        return false;
    }
    system_title_bar_by_default(desktop)
}
