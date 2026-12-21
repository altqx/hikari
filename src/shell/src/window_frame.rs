use gpui::{
    App, Bounds, Context, CursorStyle, Decorations, EventEmitter, Global, MouseButton, Pixels,
    Point, ResizeEdge, Size, Window, WindowDecorations, div, prelude::*, px,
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

/// Environment snapshot inspected by [`classify_desktop`].
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DesktopEnvironment {
    pub platform: String,
    pub current_desktop: String,
    pub session_desktop: String,
    pub markers: Vec<String>,
    pub wayland_globals: Vec<String>,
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

/// Classifies the host desktop environment from platform, XDG desktop names, WM markers, and Wayland globals.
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
    let tiling_global = env.wayland_globals.iter().any(|global| {
        global.starts_with("hyprland_")
            || global.starts_with("zriver_")
            || global.starts_with("river_")
    });
    if tiling_name || tiling_marker || tiling_global {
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
            wayland_globals: Vec::new(),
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

/// Returns whether the system title bar is used by default on `desktop`.
pub const fn system_title_bar_by_default(desktop: Desktop) -> bool {
    !matches!(desktop, Desktop::Windows | Desktop::Kde | Desktop::Gnome)
}

/// Resolves whether a window should use the system title bar given `appearance.titleBar` and `desktop`.
pub fn uses_system_title_bar(setting: &str, desktop: Desktop) -> bool {
    if desktop == Desktop::Unsupported || setting == "system" {
        return true;
    }
    if setting == "custom" {
        return false;
    }
    system_title_bar_by_default(desktop)
}

/// Native window decoration and system-menu hints kept on a custom-framed window.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct WindowFrameHints {
    pub frameless: bool,
    pub title: bool,
    pub system_menu: bool,
    pub minimize_button: bool,
    pub maximize_button: bool,
    pub close_button: bool,
    pub customize: bool,
}

impl WindowFrameHints {
    /// Computes the window hints for a main window or dialog frame.
    pub const fn for_frame(dialog: bool, custom: bool, resizable: bool, closable: bool) -> Self {
        let minimize_button = !dialog;
        let maximize_button = !dialog || resizable;
        let close_button = closable;
        let customize = !closable;
        if custom || dialog {
            Self {
                frameless: custom,
                title: true,
                system_menu: true,
                minimize_button,
                maximize_button,
                close_button,
                customize,
            }
        } else {
            Self {
                frameless: false,
                title: true,
                system_menu: true,
                minimize_button: true,
                maximize_button: true,
                close_button: true,
                customize: false,
            }
        }
    }
}

/// Visibility state tracked by [`WindowFrameController`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum FrameVisibility {
    #[default]
    Hidden,
    Windowed,
    Minimized,
    Maximized,
    FullScreen,
}

/// Native non-client hit region reported by [`TitleBarLayout::hit_at`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TitleBarHit {
    Client,
    Caption,
    MaximizeButton,
    WindowMenuButton,
}

/// One interactive or passive region inside a custom title bar.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TitleBarRegion {
    pub bounds: Bounds<Pixels>,
    pub visible: bool,
    pub enabled: bool,
    pub accepts_pointer: bool,
    pub z_order: i32,
}

impl TitleBarRegion {
    pub const fn interactive(bounds: Bounds<Pixels>) -> Self {
        Self {
            bounds,
            visible: true,
            enabled: true,
            accepts_pointer: true,
            z_order: 0,
        }
    }

    pub const fn hidden(bounds: Bounds<Pixels>) -> Self {
        Self {
            bounds,
            visible: false,
            enabled: true,
            accepts_pointer: true,
            z_order: 0,
        }
    }

    fn contains(&self, point: Point<Pixels>) -> bool {
        if !self.visible {
            return false;
        }
        let left = f32::from(self.bounds.origin.x);
        let top = f32::from(self.bounds.origin.y);
        let right = left + f32::from(self.bounds.size.width);
        let bottom = top + f32::from(self.bounds.size.height);
        let x = f32::from(point.x);
        let y = f32::from(point.y);
        x >= left && x < right && y >= top && y < bottom
    }
}

/// Geometry of a custom title bar used for non-client hit-testing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct TitleBarLayout {
    pub bar: Option<TitleBarRegion>,
    pub maximize_button: Option<TitleBarRegion>,
    pub window_menu_button: Option<TitleBarRegion>,
    pub controls: Vec<TitleBarRegion>,
}

impl TitleBarLayout {
    /// Classifies a window-local point for caption dragging, maximize snap, or system menu.
    pub fn hit_at(&self, custom: bool, point: Point<Pixels>) -> TitleBarHit {
        if !custom {
            return TitleBarHit::Client;
        }
        let Some(bar) = self.bar else {
            return TitleBarHit::Client;
        };
        if !bar.contains(point) {
            return TitleBarHit::Client;
        }
        if self
            .maximize_button
            .is_some_and(|button| button.contains(point))
        {
            return TitleBarHit::MaximizeButton;
        }
        if self
            .window_menu_button
            .is_some_and(|button| button.contains(point))
        {
            return TitleBarHit::WindowMenuButton;
        }
        let mut sorted: Vec<&TitleBarRegion> = self.controls.iter().collect();
        sorted.sort_by_key(|a| std::cmp::Reverse(a.z_order));
        for control in sorted {
            if control.visible
                && control.enabled
                && control.accepts_pointer
                && control.contains(point)
            {
                return TitleBarHit::Client;
            }
        }
        TitleBarHit::Caption
    }
}

/// Tracks bare `Alt` press-and-release taps without firing on chords, clicks, or shortcut overrides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AltTapTracker {
    alt_held: bool,
    alt_alone: bool,
}

impl AltTapTracker {
    pub const fn alt_held(&self) -> bool {
        self.alt_held
    }

    pub fn on_key_press(&mut self, is_alt: bool, other_modifiers: bool, is_repeat: bool) {
        if is_alt {
            if !is_repeat {
                self.alt_alone = !other_modifiers;
                self.alt_held = true;
            }
        } else {
            self.alt_alone = false;
        }
    }

    /// Handles a key release and returns `true` if a standalone `Alt` tap completed.
    pub fn on_key_release(&mut self, is_alt: bool, other_modifiers: bool, is_repeat: bool) -> bool {
        if !is_alt || is_repeat {
            return false;
        }
        self.alt_held = false;
        let tapped = self.alt_alone && !other_modifiers;
        self.alt_alone = false;
        tapped
    }

    pub fn on_shortcut_override(&mut self, is_alt: bool) {
        if !is_alt {
            self.alt_alone = false;
        }
    }

    pub fn on_pointer_event(&mut self) {
        self.alt_alone = false;
    }

    pub fn on_focus_lost(&mut self) {
        self.alt_alone = false;
        self.alt_held = false;
    }
}

/// Events emitted by [`WindowFrameController`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum WindowFrameEvent {
    DesktopChanged(Desktop),
    CustomChanged(bool),
    VisibilityChanged(FrameVisibility),
    WindowMenuRequested(Point<Pixels>),
    AltHeldChanged(bool),
    AltTapped,
}

/// Reactive GPUI controller for a main window or dialog frame's chrome, hints, and restore rules.
pub struct WindowFrameController {
    desktop: Desktop,
    dialog: bool,
    custom: bool,
    resizable: bool,
    closable: bool,
    visibility: FrameVisibility,
    geometry: Bounds<Pixels>,
    screen_geometry: Bounds<Pixels>,
    layout: TitleBarLayout,
    alt_tap: AltTapTracker,
    remaking: bool,
    maximize_hovered: bool,
    maximize_pressed: bool,
}

impl EventEmitter<WindowFrameEvent> for WindowFrameController {}

impl WindowFrameController {
    pub fn new_main(desktop: Desktop) -> Self {
        Self {
            desktop,
            dialog: false,
            custom: false,
            resizable: true,
            closable: true,
            visibility: FrameVisibility::Hidden,
            geometry: Bounds {
                origin: Point::default(),
                size: Size {
                    width: px(400.0),
                    height: px(300.0),
                },
            },
            screen_geometry: Bounds {
                origin: Point::default(),
                size: Size {
                    width: px(1920.0),
                    height: px(1080.0),
                },
            },
            layout: TitleBarLayout::default(),
            alt_tap: AltTapTracker::default(),
            remaking: false,
            maximize_hovered: false,
            maximize_pressed: false,
        }
    }

    pub fn new_dialog(desktop: Desktop) -> Self {
        let mut frame = Self::new_main(desktop);
        frame.dialog = true;
        frame
    }

    pub const fn desktop(&self) -> Desktop {
        self.desktop
    }

    pub const fn is_dialog(&self) -> bool {
        self.dialog
    }

    pub const fn custom_available(&self) -> bool {
        !matches!(self.desktop, Desktop::Unsupported)
    }

    pub const fn system_title_bar_by_default(&self) -> bool {
        system_title_bar_by_default(self.desktop)
    }

    pub fn uses_system_title_bar(&self, setting: &str) -> bool {
        uses_system_title_bar(setting, self.desktop)
    }

    pub fn set_desktop(&mut self, desktop: Desktop, cx: &mut Context<Self>) {
        if self.desktop == desktop {
            return;
        }
        self.desktop = desktop;
        cx.emit(WindowFrameEvent::DesktopChanged(desktop));
        cx.notify();
    }

    pub const fn custom(&self) -> bool {
        self.custom
    }

    pub fn set_custom(&mut self, custom: bool, cx: &mut Context<Self>) {
        if self.custom == custom {
            return;
        }
        self.custom = custom;
        cx.emit(WindowFrameEvent::CustomChanged(custom));
        cx.notify();
    }

    pub const fn resizable(&self) -> bool {
        self.resizable
    }

    pub fn set_resizable(&mut self, resizable: bool, cx: &mut Context<Self>) {
        if self.resizable != resizable {
            self.resizable = resizable;
            cx.notify();
        }
    }

    pub const fn closable(&self) -> bool {
        self.closable
    }

    pub fn set_closable(&mut self, closable: bool, cx: &mut Context<Self>) {
        if self.closable != closable {
            self.closable = closable;
            cx.notify();
        }
    }

    pub const fn hints(&self) -> WindowFrameHints {
        WindowFrameHints::for_frame(self.dialog, self.custom, self.resizable, self.closable)
    }

    pub const fn is_remaking(&self) -> bool {
        self.remaking
    }

    pub const fn visibility(&self) -> FrameVisibility {
        self.visibility
    }

    pub const fn is_visible(&self) -> bool {
        !matches!(self.visibility, FrameVisibility::Hidden)
    }

    pub fn show(&mut self, cx: &mut Context<Self>) {
        if self.visibility == FrameVisibility::Hidden {
            self.visibility = FrameVisibility::Windowed;
            cx.emit(WindowFrameEvent::VisibilityChanged(self.visibility));
            cx.notify();
        }
    }

    pub fn set_geometry(&mut self, geometry: Bounds<Pixels>, screen_geometry: Bounds<Pixels>) {
        self.geometry = geometry;
        self.screen_geometry = screen_geometry;
    }

    pub const fn geometry(&self) -> Bounds<Pixels> {
        self.geometry
    }

    pub const fn screen_geometry(&self) -> Bounds<Pixels> {
        self.screen_geometry
    }

    pub fn toggle_maximized(&mut self, cx: &mut Context<Self>) {
        let next = if self.visibility == FrameVisibility::Maximized {
            FrameVisibility::Windowed
        } else {
            FrameVisibility::Maximized
        };
        self.visibility = next;
        cx.emit(WindowFrameEvent::VisibilityChanged(next));
        cx.notify();
    }

    /// Keeps a Windows custom-framed window restored from maximized in `Windowed` state
    /// even when its restored bounds match the full monitor rect.
    pub fn apply_windows_restore(
        &mut self,
        platform_reported: FrameVisibility,
        is_zoomed: bool,
        is_iconic: bool,
        has_caption_style: bool,
        cx: &mut Context<Self>,
    ) {
        let misclassified_fullscreen = self.custom
            && self.desktop == Desktop::Windows
            && platform_reported == FrameVisibility::FullScreen
            && !is_zoomed
            && !is_iconic
            && has_caption_style;
        let resolved = if misclassified_fullscreen {
            FrameVisibility::Windowed
        } else {
            platform_reported
        };
        self.visibility = resolved;
        cx.emit(WindowFrameEvent::VisibilityChanged(resolved));
        cx.notify();
    }

    pub fn set_layout(&mut self, layout: TitleBarLayout) {
        self.layout = layout;
    }

    pub fn hit_at(&self, point: Point<Pixels>) -> TitleBarHit {
        self.layout.hit_at(self.custom, point)
    }

    pub fn show_window_menu(&mut self, point: Point<Pixels>, cx: &mut Context<Self>) {
        cx.emit(WindowFrameEvent::WindowMenuRequested(point));
    }

    pub fn set_maximize_state(&mut self, hovered: bool, pressed: bool, cx: &mut Context<Self>) {
        if self.maximize_hovered != hovered || self.maximize_pressed != pressed {
            self.maximize_hovered = hovered;
            self.maximize_pressed = pressed;
            cx.notify();
        }
    }

    pub const fn maximize_hovered(&self) -> bool {
        self.maximize_hovered
    }

    pub const fn maximize_pressed(&self) -> bool {
        self.maximize_pressed
    }

    pub const fn alt_held(&self) -> bool {
        self.alt_tap.alt_held()
    }

    pub fn handle_key_press(
        &mut self,
        is_alt: bool,
        other_modifiers: bool,
        is_repeat: bool,
        cx: &mut Context<Self>,
    ) {
        let before = self.alt_tap.alt_held();
        self.alt_tap
            .on_key_press(is_alt, other_modifiers, is_repeat);
        if self.alt_tap.alt_held() != before {
            cx.emit(WindowFrameEvent::AltHeldChanged(self.alt_tap.alt_held()));
            cx.notify();
        }
    }

    pub fn handle_key_release(
        &mut self,
        is_alt: bool,
        other_modifiers: bool,
        is_repeat: bool,
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.alt_tap.alt_held();
        let tapped = self
            .alt_tap
            .on_key_release(is_alt, other_modifiers, is_repeat);
        if self.alt_tap.alt_held() != before {
            cx.emit(WindowFrameEvent::AltHeldChanged(self.alt_tap.alt_held()));
        }
        if tapped {
            cx.emit(WindowFrameEvent::AltTapped);
        }
        if self.alt_tap.alt_held() != before || tapped {
            cx.notify();
        }
        tapped
    }

    pub fn handle_shortcut_override(&mut self, is_alt: bool) {
        self.alt_tap.on_shortcut_override(is_alt);
    }

    pub fn handle_pointer_event(&mut self) {
        self.alt_tap.on_pointer_event();
    }

    pub fn handle_focus_lost(&mut self, cx: &mut Context<Self>) {
        let before = self.alt_tap.alt_held();
        self.alt_tap.on_focus_lost();
        if self.alt_tap.alt_held() != before {
            cx.emit(WindowFrameEvent::AltHeldChanged(false));
            cx.notify();
        }
    }
}

/// Where a window really is on screen; the app installs the platform's answer.
// MUST KILL: gpui's X11 bounds() keeps a stale origin after external moves (through hikari.6)
pub struct ScreenBoundsHook(pub fn(&Window, &App) -> Bounds<Pixels>);

impl Global for ScreenBoundsHook {}

/// `window`'s rect on screen, through [`ScreenBoundsHook`] when the app installed one.
pub fn bounds_on_screen(window: &Window, cx: &App) -> Bounds<Pixels> {
    cx.try_global::<ScreenBoundsHook>()
        .map_or_else(|| window.bounds(), |hook| (hook.0)(window, cx))
}
