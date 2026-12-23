use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext, BorrowAppContext, Bounds, DisplayEvent, DisplayId, Entity,
    Global, Pixels, PlatformDisplay, QuitMode, Size, Task, TitlebarOptions, Window, WindowBounds,
    WindowHandle, WindowId, WindowOptions, point, px, size,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_dock::{ScreenRect, mostly_on_screens, whole_on_screens};
use hikari_panel_video::{DockVideoResizeSink, install_video_resize_sink};
use hikari_shell::window_frame::{FrameMode, frame_mode, granted_frame};
use hikari_shell::{
    ActiveDocumentChanged, CommandRegistry, ForwardedLaunchQueue, ForwardedRequest, I18nHandle,
    LocaleChanged, WindowRequest, WorkspaceChanged, WorkspaceHandle, is_app_link, shell_window_of,
};
use hikari_theme::ThemeMetrics;
use serde_json::Value;

use crate::{ShellWindow, source_control};

pub(crate) mod video_fullscreen;

const DEFAULT_SIZE: Size<Pixels> = size(px(1280.0), px(800.0));
const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);
/// Lets the window system move its windows first when a screen is removed.
const SCREENS_SETTLE: std::time::Duration = std::time::Duration::from_millis(250);
// MUST KILL: Qt derived this from the default layout's minimum; the dock has no layout minimum yet.
const MIN_SIZE: Size<Pixels> = size(px(1036.0), px(502.0));
/// The desktop file id: the Wayland app id and X11's `_GTK_APPLICATION_ID`.
const APP_ID: &str = "io.github.altqx.HikariSub";
/// The X11 WM_CLASS class, matching `StartupWMClass` in the desktop file.
pub(crate) const APP_NAME: &str = "HikariSub";

/// Qt's `SessionWindow` place: the last normal-state geometry and whether the window is maximised.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(crate) struct WindowPlace {
    pub(crate) geometry: Option<ScreenRect>,
    pub(crate) maximized: bool,
}

/// Qt's notePlace: the geometry is the last one seen in the normal state.
fn noted(
    previous: WindowPlace,
    bounds: Bounds<Pixels>,
    maximized: bool,
    full_screen: bool,
) -> WindowPlace {
    let normal = !maximized && !full_screen;
    let geometry = if normal && bounds.size.width > px(0.0) && bounds.size.height > px(0.0) {
        Some(screen_rect(bounds))
    } else {
        previous.geometry
    };
    WindowPlace {
        geometry,
        maximized,
    }
}

fn screen_rect(bounds: Bounds<Pixels>) -> ScreenRect {
    ScreenRect::new(
        f32::from(bounds.origin.x).round() as i32,
        f32::from(bounds.origin.y).round() as i32,
        f32::from(bounds.size.width).round() as i32,
        f32::from(bounds.size.height).round() as i32,
    )
}

fn pixel_bounds(rect: ScreenRect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.x as f32), px(rect.y as f32)),
        size(px(rect.width as f32), px(rect.height as f32)),
    )
}

/// The normal-state bounds a saved place opens at. `None` lets the caller centre a default window.
/// On Wayland only the size comes back, because the compositor places windows.
fn placed_rect(
    place: &WindowPlace,
    screens: &[ScreenRect],
    margins: Margins,
    wayland: bool,
) -> Option<ScreenRect> {
    let rect = place.geometry?;
    if wayland {
        return Some(rect);
    }
    let frame = grown(rect, margins);
    let fallback = screens.first().copied().unwrap_or(frame);
    let placed = mostly_on_screens(frame, screens, fallback);
    let placed = if title_row_in_reach(placed, screens) {
        placed
    } else {
        whole_on_screens(placed, screens, fallback)
    };
    Some(shrunk(placed, margins))
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
struct Margins {
    top: i32,
    right: i32,
    bottom: i32,
    left: i32,
}

fn grown(rect: ScreenRect, by: Margins) -> ScreenRect {
    ScreenRect::new(
        rect.x - by.left,
        rect.y - by.top,
        rect.width + by.left + by.right,
        rect.height + by.top + by.bottom,
    )
}

fn shrunk(rect: ScreenRect, by: Margins) -> ScreenRect {
    ScreenRect::new(
        rect.x + by.left,
        rect.y + by.top,
        rect.width - by.left - by.right,
        rect.height - by.top - by.bottom,
    )
}

/// How far the system's frame reaches beyond the contents of `window`. Our own frame has no
/// margins; Windows also counts its invisible resize borders, which may hang off the screen.
fn frame_margins(window: &Window, cx: &App) -> Margins {
    if granted_frame(window, cx) == FrameMode::Custom {
        return Margins::default();
    }
    let edges = window.frame_margins();
    let whole = |margin: Pixels| f32::from(margin).round() as i32;
    Margins {
        top: whole(edges.top),
        right: whole(edges.right),
        bottom: whole(edges.bottom),
        left: whole(edges.left),
    }
}

// MUST KILL: a guess, because nothing reports the system's frame before the window is shown.
fn expected_margins(frame: FrameMode) -> Margins {
    match frame {
        FrameMode::Custom => Margins::default(),
        FrameMode::System => Margins {
            top: 32,
            right: 8,
            bottom: 8,
            left: 8,
        },
    }
}

/// Where a window with no saved place opens: Qt's `QPlatformWindow::initialGeometry` centres it if
/// it is under 8/9 of the screen and puts it in the top left corner otherwise. Here it also shrinks
/// to a screen it is too big for.
fn first_rect(screen: ScreenRect, margins: Margins) -> ScreenRect {
    let room = shrunk(screen, margins);
    let wanted = screen_rect(Bounds::new(point(px(0.0), px(0.0)), DEFAULT_SIZE));
    let (width, height) = (wanted.width.min(room.width), wanted.height.min(room.height));
    let centred = width < screen.width * 8 / 9 && height < screen.height * 8 / 9;
    if centred {
        ScreenRect::new(
            screen.x + (screen.width - width) / 2,
            screen.y + (screen.height - height) / 2,
            width,
            height,
        )
    } else {
        ScreenRect::new(room.x, room.y, width, height)
    }
}

/// The smallest a window at `rect` gets: like Qt's, never larger than its screen has room for.
fn least_size(rect: ScreenRect, screens: &[ScreenRect], margins: Margins) -> Size<Pixels> {
    let screens = screens.iter().rev();
    match screens.max_by_key(|screen| screen.intersected(rect).area()) {
        Some(&screen) => MIN_SIZE.min(&pixel_bounds(shrunk(screen, margins)).size),
        None => MIN_SIZE,
    }
}

/// Whether enough of the window's title row is on one screen to drag the window by.
fn title_row_in_reach(window: ScreenRect, screens: &[ScreenRect]) -> bool {
    const LEAST_WIDTH: i32 = 80;
    let height = ThemeMetrics::TITLE_BAR_HEIGHT as i32;
    let row = ScreenRect::new(window.x, window.y, window.width, height);
    screens.iter().any(|screen| {
        let on = screen.intersected(row);
        on.width >= LEAST_WIDTH.min(row.width) && 2 * on.height >= height
    })
}

/// gpui may not name its backend before it connects, so this then picks it as gpui does.
fn is_wayland(cx: &App) -> bool {
    match cx.compositor_name() {
        "Wayland" => true,
        "X11" => false,
        _ => {
            cfg!(target_os = "linux")
                && std::env::var_os("WAYLAND_DISPLAY").is_some_and(|name| !name.is_empty())
        }
    }
}

/// The displays primary first, as Qt's `QGuiApplication::screens()` lists them.
fn monitors(cx: &App) -> Vec<Rc<dyn PlatformDisplay>> {
    let primary = cx.primary_display().map(|display| display.id());
    let mut displays = cx.displays();
    displays.sort_by_key(|display| Some(display.id()) != primary);
    displays
}

fn screens(cx: &App) -> Vec<ScreenRect> {
    monitors(cx)
        .iter()
        .map(|display| screen_rect(display.visible_bounds()))
        .collect()
}

fn window_bounds_for(place: &WindowPlace, cx: &App) -> WindowBounds {
    let wayland = is_wayland(cx);
    let screens = screens(cx);
    let under_mouse = cx
        .display_under_mouse()
        .map(|display| screen_rect(display.visible_bounds()));
    let first = under_mouse.or_else(|| screens.first().copied());
    let placed = placed_rect(place, &screens, Margins::default(), wayland);
    let normal = match (placed, first) {
        (Some(rect), _) if wayland => {
            Bounds::centered(None, pixel_bounds(rect).size.max(&MIN_SIZE), cx)
        }
        (Some(rect), _) => pixel_bounds(rect),
        (None, Some(screen)) if !wayland => {
            pixel_bounds(first_rect(screen, expected_margins(frame_mode(cx))))
        }
        (None, _) => Bounds::centered(None, DEFAULT_SIZE, cx),
    };
    if place.maximized {
        WindowBounds::Maximized(normal)
    } else {
        WindowBounds::Windowed(normal)
    }
}

/// The display to open a window at `rect` on: gpui ignores bounds outside the one it is given.
fn display_holding(rect: ScreenRect, cx: &App) -> Option<DisplayId> {
    if is_wayland(cx) {
        return None;
    }
    let (x, y) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
    monitors(cx)
        .iter()
        .find(|display| screen_rect(display.bounds()).contains_point(x, y))
        .map(|display| display.id())
}

fn shell_window_options(bounds: WindowBounds, cx: &App) -> WindowOptions {
    let normal = screen_rect(bounds.get_bounds());
    WindowOptions {
        window_bounds: Some(bounds),
        display_id: display_holding(normal, cx),
        titlebar: Some(TitlebarOptions {
            title: Some(APP_NAME.into()),
            appears_transparent: frame_mode(cx) == FrameMode::Custom,
            ..Default::default()
        }),
        app_id: Some(APP_ID.to_owned()),
        window_min_size: Some(least_size(
            normal,
            &screens(cx),
            expected_margins(frame_mode(cx)),
        )),
        window_decorations: Some(frame_mode(cx).decorations()),
        ..Default::default()
    }
}

/// Moves an open shell window to `place`, as Qt's `placeShellWindow` does: out of full screen, the
/// saved size, the saved position except on Wayland, then maximised if it was.
pub(crate) fn place_open(window: &mut Window, place: WindowPlace, cx: &mut App) {
    hold_place(window, place, cx);
    let full_screen = window.is_fullscreen();
    if full_screen {
        leave_full_screen(window, cx);
    }
    if is_wayland(cx) && (full_screen || window.is_maximized()) {
        window.set_maximized(false);
        let id = window.window_handle().window_id();
        // Wayland leaves both states on the compositor's next configure, which restores the old size.
        let waits = with_windows(cx, |windows| {
            windows.entry(id).map(|w| w.placing = Some(place))
        });
        if waits.flatten().is_some() {
            return;
        }
    }
    place_normal(window, place, cx);
}

// MUST KILL: gpui can only toggle full screen, and X11 reports the change later, so a second toggle would bring it back.
fn leave_full_screen(window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let leaving = with_windows(cx, |windows| {
        windows
            .entry(id)
            .map(|w| std::mem::replace(&mut w.leaving_full_screen, true))
    });
    if leaving.flatten() != Some(true) {
        window.toggle_fullscreen();
    }
}

// MUST KILL: bounds events during a placement report the window manager's interim normal geometry; Qt keeps the placed one.
fn hold_place(window: &Window, place: WindowPlace, cx: &mut App) {
    let id = window.window_handle().window_id();
    let geometry = placed_rect(
        &place,
        &screens(cx),
        frame_margins(window, cx),
        is_wayland(cx),
    )
    .or(place.geometry);
    with_windows(cx, |windows| {
        if let Some(entry) = windows.entry(id) {
            entry.place = WindowPlace {
                geometry: geometry.or(entry.place.geometry),
                maximized: place.maximized,
            };
            entry.settling = place.maximized;
        }
    });
    if place.maximized {
        cx.spawn(async move |cx| {
            cx.background_executor().timer(SETTLE).await;
            cx.update(|cx| {
                with_windows(cx, |windows| {
                    if let Some(entry) = windows.entry(id) {
                        entry.settling = false;
                    }
                })
            })
        })
        .detach();
    }
}

fn place_normal(window: &mut Window, place: WindowPlace, cx: &App) {
    let wayland = is_wayland(cx);
    if !wayland {
        window.set_maximized(false);
    }
    let screens = screens(cx);
    let margins = frame_margins(window, cx);
    if let Some(rect) = placed_rect(&place, &screens, margins, wayland) {
        let target = pixel_bounds(rect);
        if !wayland {
            window.set_position(target.origin);
        }
        let least = least_size(rect, &screens, margins);
        window.resize(target.size.max(&least));
    }
    if place.maximized {
        window.set_maximized(true);
    }
}

/// Weston ignores a maximise until the window has drawn its first frame outside full screen.
fn maximize_after_commit(window: &Window) {
    let id = window.window_handle().window_id();
    window.on_next_frame(move |window, _| {
        window.on_next_frame(move |window, cx| {
            let wanted = with_windows(cx, |windows| {
                windows.entry(id).is_some_and(|w| w.place.maximized)
            });
            if wanted == Some(true) {
                window.set_maximized(true);
            }
        });
    });
}

struct OpenShellWindow {
    id: WindowId,
    shell: Option<hikari_settings::WindowId>,
    handle: AnyWindowHandle,
    place: WindowPlace,
    placing: Option<WindowPlace>,
    settling: bool,
    leaving_full_screen: bool,
    frame_counted: bool,
}

#[derive(Default)]
struct ShellWindows {
    open: Vec<OpenShellWindow>,
    last_active: Option<WindowId>,
    quitting: bool,
}

impl Global for ShellWindows {}

/// Set in debug builds to let more than one shell window open.
const MULTIPLE_WINDOWS_ENV: &str = "HIKARI_MULTIPLE_WINDOWS";

// MUST KILL: without it only window 0 opens, because every window shows and saves the one active document (#2340).
struct MultipleWindows;

impl Global for MultipleWindows {}

fn with_windows<R>(cx: &mut App, f: impl FnOnce(&mut ShellWindows) -> R) -> Option<R> {
    cx.has_global::<ShellWindows>()
        .then(|| f(cx.global_mut::<ShellWindows>()))
}

impl ShellWindows {
    fn active_handle(&self) -> Option<AnyWindowHandle> {
        self.last_active
            .and_then(|id| self.open.iter().find(|w| w.id == id))
            .or_else(|| self.open.last())
            .map(|w| w.handle)
    }

    fn entry(&mut self, id: WindowId) -> Option<&mut OpenShellWindow> {
        self.open.iter_mut().find(|w| w.id == id)
    }

    fn contains(&self, id: WindowId) -> bool {
        self.open.iter().any(|w| w.id == id)
    }
}

fn install(cx: &mut App) {
    if cx.has_global::<ShellWindows>() {
        return;
    }
    cx.set_app_identity(APP_ID, APP_NAME);
    cx.set_global(ShellWindows::default());
    if cfg!(debug_assertions) && std::env::var_os(MULTIPLE_WINDOWS_ENV).is_some() {
        cx.set_global(MultipleWindows);
    }
    video_fullscreen::install(cx);
    cx.on_window_closed(on_window_closed).detach();
    cx.observe_displays(|event, cx| {
        if matches!(event, DisplayEvent::Removed(_)) && !is_wayland(cx) {
            cx.spawn(async move |cx| {
                cx.background_executor().timer(SCREENS_SETTLE).await;
                cx.update(keep_windows_whole);
            })
            .detach();
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        with_windows(cx, |windows| windows.quitting = true);
        async {}
    })
    .detach();
    if cx.has_global::<CommandRegistry>() {
        cx.update_global::<CommandRegistry, _>(|registry, _| {
            registry.register_handler("GLOBAL_CLOSE_WINDOW", |_, window, cx| {
                close_window(window, cx);
                Ok(Value::Null)
            });
        });
    }
}

/// Qt's `keepShellWindowWhole`: brings each window in the normal state whole onto a screen.
fn keep_windows_whole(cx: &mut App) {
    let screens = screens(cx);
    let Some(&primary) = screens.first() else {
        return;
    };
    let open = with_windows(cx, |windows| {
        windows.open.iter().map(|w| w.handle).collect::<Vec<_>>()
    });
    for handle in open.unwrap_or_default() {
        let _ = handle.update(cx, |_, window, cx| {
            let margins = frame_margins(window, cx);
            let frame = grown(screen_rect(window.bounds()), margins);
            let whole = whole_on_screens(frame, &screens, primary);
            if whole != frame && !window.is_maximized() && !window.is_fullscreen() {
                let client = shrunk(whole, margins);
                let least = least_size(client, &screens, margins);
                let client = pixel_bounds(client);
                window.resize(client.size.max(&least));
                window.set_position(client.origin);
            }
        });
    }
}

/// Places an opened window again once the system's frame around it is known.
fn count_frame(window: &mut Window, cx: &mut App) {
    let margins = frame_margins(window, cx);
    if margins == Margins::default() || window.is_maximized() || window.is_fullscreen() {
        return;
    }
    let id = window.window_handle().window_id();
    let counted = with_windows(cx, |windows| {
        let entry = windows.entry(id)?;
        Some(std::mem::replace(&mut entry.frame_counted, true))
    });
    if counted.flatten() != Some(false) || is_wayland(cx) {
        return;
    }
    let geometry = Some(screen_rect(window.bounds()));
    let now = WindowPlace {
        geometry,
        maximized: false,
    };
    if placed_rect(&now, &screens(cx), margins, false) != geometry {
        place_normal(window, now, cx);
    }
}

fn on_window_closed(cx: &mut App, id: WindowId) {
    let last = with_windows(cx, |windows| {
        if windows.quitting || !windows.contains(id) {
            return None;
        }
        if windows.open.len() == 1 {
            return Some(true);
        }
        windows.open.retain(|w| w.id != id);
        if windows.last_active == Some(id) {
            windows.last_active = None;
        }
        Some(false)
    });
    if last.flatten() == Some(true) {
        crate::lifecycle::quit(cx);
    }
}

// MUST KILL: the app stays open without windows after this, until the caller calls `cx.quit()`.
pub(crate) fn begin_quit(cx: &mut App) {
    with_windows(cx, |windows| windows.quitting = true);
    cx.set_quit_mode(QuitMode::Explicit);
}

pub(crate) fn is_quitting(cx: &mut App) -> bool {
    with_windows(cx, |windows| windows.quitting) == Some(true)
}

fn close_window(window: Option<&mut Window>, cx: &mut App) {
    let shell = |id: WindowId, cx: &App| {
        cx.try_global::<ShellWindows>()
            .is_some_and(|windows| windows.contains(id))
    };
    if let Some(window) = window
        && shell(window.window_handle().window_id(), cx)
    {
        if admit_close(window.window_handle().window_id(), cx) {
            window.remove_window();
        }
        return;
    }
    if let Some(handle) = last_used(cx)
        && admit_close(handle.window_id(), cx)
    {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

/// Asks whether the window may close, and saves its panel layout while it is still there.
fn admit_close(id: WindowId, cx: &mut App) -> bool {
    let admitted = crate::lifecycle::admit_window_close(id, cx);
    if admitted && let Some(shell) = hikari_shell::shell_window_of(id, cx) {
        crate::panels::save_closing(shell, cx);
    }
    admitted
}

/// Closes the shell window `shell` once its last tab has moved to another window.
pub(crate) fn close_emptied(shell: hikari_settings::WindowId, cx: &mut App) {
    if crate::lifecycle::is_close_under_way(cx) {
        crate::lifecycle::after_review(move |cx| close_emptied(shell, cx), cx);
        return;
    }
    let emptied = cx
        .try_global::<WorkspaceHandle>()
        .is_some_and(|ws| ws.0.read(cx).tabs_in(shell).next().is_none());
    if emptied
        && let Some(handle) = handle_of(shell, cx)
        && admit_close(handle.window_id(), cx)
    {
        remove(shell, cx);
    }
}

/// Closes the shell window `shell` without asking.
pub(crate) fn remove(shell: hikari_settings::WindowId, cx: &mut App) {
    if let Some(handle) = handle_of(shell, cx) {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) fn handle_of(shell: hikari_settings::WindowId, cx: &App) -> Option<AnyWindowHandle> {
    hikari_shell::shell_window_handle(shell, cx)
}

/// The open shell windows, oldest first.
pub(crate) fn handles(cx: &App) -> Vec<(hikari_settings::WindowId, AnyWindowHandle)> {
    cx.try_global::<ShellWindows>()
        .map_or_else(Vec::new, |windows| {
            let open = windows.open.iter();
            open.filter_map(|w| Some((w.shell?, w.handle))).collect()
        })
}

/// The shell window used last, or the newest one.
pub(crate) fn last_used(cx: &App) -> Option<AnyWindowHandle> {
    cx.try_global::<ShellWindows>()
        .and_then(ShellWindows::active_handle)
}

/// Opens a full shell window at `place` and tracks it; `build` creates its root view.
fn open_at(
    place: WindowPlace,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<ShellWindow> + 'static,
) -> Task<gpui::Result<WindowHandle<ShellWindow>>> {
    let mut options = shell_window_options(window_bounds_for(&place, cx), cx);
    // X11 window managers place a window Qt gives no position; on Windows Qt picks the position.
    options.platform_placement = place.geometry.is_none() && !cfg!(windows);
    cx.open_window(options, move |window: &mut Window, cx: &mut App| {
        let shell = build(window, cx);
        track(&shell, place, window, cx);
        window.on_window_should_close(cx, |window, cx| {
            admit_close(window.window_handle().window_id(), cx)
        });
        hold_place(window, place, cx);
        count_frame(window, cx);
        shell
    })
}

fn show_title(window: &mut Window, cx: &App) {
    window.set_window_title(&title_of(window, cx));
}

/// The title of the main window `window`, with its own tab and project.
pub(crate) fn title_of(window: &Window, cx: &App) -> String {
    shell_window_of(window.window_handle().window_id(), cx).map_or_else(
        || APP_NAME.to_owned(),
        |shell| crate::projects::window_title(shell, cx),
    )
}

fn track(shell: &Entity<ShellWindow>, place: WindowPlace, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let handle = window.window_handle();
    let number = shell_window_of(id, cx);
    with_windows(cx, |windows| {
        windows.open.push(OpenShellWindow {
            id,
            shell: number,
            handle,
            place,
            placing: None,
            settling: false,
            leaving_full_screen: false,
            frame_counted: false,
        });
        windows.last_active = Some(id);
    });
    shell.update(cx, |_, cx| {
        cx.observe_window_bounds(window, move |_, window, cx| {
            let bounds = window.bounds();
            let maximized = window.is_maximized();
            let full_screen = window.is_fullscreen();
            let placing = with_windows(cx, |windows| {
                if windows.quitting {
                    return None;
                }
                let entry = windows.entry(id)?;
                let left_full_screen = entry.leaving_full_screen && !full_screen;
                entry.leaving_full_screen &= full_screen;
                if !entry.settling {
                    entry.place = noted(entry.place, bounds, maximized, full_screen);
                } else if maximized {
                    entry.settling = false;
                }
                let place = entry.placing.take_if(|_| !maximized && !full_screen)?;
                Some((place, left_full_screen))
            });
            if let Some((place, left_full_screen)) = placing.flatten() {
                let normal = WindowPlace {
                    maximized: place.maximized && !left_full_screen,
                    ..place
                };
                place_normal(window, normal, cx);
                if place.maximized && left_full_screen {
                    maximize_after_commit(window);
                }
            }
            count_frame(window, cx);
        })
        .detach();
        cx.observe_window_activation(window, |shell, window, cx| {
            if window.is_window_active() {
                adopt_active(shell, window, cx);
                source_control::window_got_focus(cx);
            }
        })
        .detach();
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            cx.subscribe_in(
                &ws,
                window,
                |_, _, _: &ActiveDocumentChanged, window, cx| {
                    show_title(window, cx);
                },
            )
            .detach();
            cx.subscribe_in(&ws, window, |_, _, _: &WorkspaceChanged, window, cx| {
                show_title(window, cx);
            })
            .detach();
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            cx.subscribe_in(&i18n, window, |_, _, _: &LocaleChanged, window, cx| {
                show_title(window, cx);
            })
            .detach();
        }
    });
    show_title(window, cx);
}

/// The active window's shell owns the app-wide hosts that act on one window at a time.
fn adopt_active(shell: &mut ShellWindow, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    with_windows(cx, |windows| windows.last_active = Some(id));
    shell
        .inline_overlay
        .update(cx, |host, _| host.bind_window(id));
    cx.set_global(AnnouncementHostHandle(shell.announcements.clone()));
    install_video_resize_sink(
        std::sync::Arc::new(DockVideoResizeSink::new(&shell.dock)),
        cx,
    );
    crate::audio_wiring::bind_audio_dock(&shell.dock, cx);
}

fn place_of(bounds: WindowBounds) -> WindowPlace {
    let (normal, maximized) = match bounds {
        WindowBounds::Windowed(normal) | WindowBounds::Fullscreen(normal) => (normal, false),
        WindowBounds::Maximized(normal) => (normal, true),
    };
    WindowPlace {
        geometry: Some(screen_rect(normal)),
        maximized,
    }
}

/// Opens window 0 at `bounds`, or centred at the default size. `build` creates its root view.
pub(crate) fn open(
    bounds: Option<WindowBounds>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<ShellWindow> + 'static,
) -> Task<gpui::Result<WindowHandle<ShellWindow>>> {
    install(cx);
    open_at(bounds.map(place_of).unwrap_or_default(), cx, build)
}

/// Opens another full shell window at a saved place, as a restored session does.
pub(crate) fn open_placed(
    place: WindowPlace,
    cx: &mut App,
) -> Task<gpui::Result<WindowHandle<ShellWindow>>> {
    install(cx);
    if !cx.has_global::<MultipleWindows>() {
        return Task::ready(Err(gpui::private::anyhow::anyhow!(
            "only one shell window opens"
        )));
    }
    open_at(place, cx, |window, cx| {
        cx.new(|cx| ShellWindow::new(window, cx))
    })
}

/// Opens another shell window that takes `request`; `false` while only one can open.
pub(crate) fn open_for(request: ForwardedRequest, cx: &mut App) -> bool {
    if !cx.has_global::<MultipleWindows>() {
        return false;
    }
    open_at(WindowPlace::default(), cx, |window, cx| {
        cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.take_request(request));
        cx.new(|cx| ShellWindow::new(window, cx))
    })
    .detach();
    true
}

/// Every shell window's place in Qt's `sessionWindows` order: window 0 first, then by opening.
pub(crate) fn places(cx: &App) -> Vec<WindowPlace> {
    cx.try_global::<ShellWindows>()
        .map(|windows| windows.open.iter().map(|w| w.place).collect())
        .unwrap_or_default()
}

/// The open shell windows, in the order of [`places`].
pub(crate) fn shells(cx: &App) -> Vec<hikari_settings::WindowId> {
    handles(cx).into_iter().map(|(shell, _)| shell).collect()
}

/// Qt's `placeShellWindow` for shell window `k` (0 = the first), if it is open.
pub(crate) fn place_window(k: usize, place: WindowPlace, cx: &mut App) {
    let handle = cx
        .try_global::<ShellWindows>()
        .and_then(|windows| windows.open.get(k))
        .map(|w| w.handle);
    if let Some(handle) = handle {
        handle
            .update(cx, |_, window, cx| place_open(window, place, cx))
            .ok();
    }
}

/// Whether `-n` opens a window up front. With a folder, opening that folder decides instead.
fn names_only_files(request: &ForwardedRequest) -> bool {
    let mut paths = request
        .files
        .iter()
        .filter(|file| !file.is_empty() && !is_app_link(file))
        .peekable();
    paths.peek().is_some() && paths.all(|path| !Path::new(path).is_dir())
}

/// Routes launches forwarded by a second process: `-n` with files opens them in a new window,
/// everything else goes to the window used last, which comes to the front.
pub(crate) fn take_forwarded(requests: Vec<ForwardedRequest>, cx: &mut App) {
    let quitting = is_quitting(cx);
    let mut into_new = false;
    let mut into_active = false;
    for request in requests {
        if request.files.is_empty() && (quitting || crate::lifecycle::is_quit_review_open(cx)) {
            crate::launch_handover::asked_while_quitting(cx);
        }
        if !quitting
            && cx.has_global::<MultipleWindows>()
            && request.window == WindowRequest::New
            && names_only_files(&request)
        {
            if into_active {
                open_into_active(cx);
                into_active = false;
            }
            into_new = open_for(request, cx);
        } else {
            cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.take_request(request));
            into_active = true;
        }
    }
    if into_active || !into_new {
        open_into_active(cx);
    }
    cx.activate(true);
}

fn open_into_active(cx: &mut App) {
    if let Some(handle) = last_used(cx) {
        let _ = handle.update(cx, |_, window, _| window.activate_window());
    }
    crate::launch_handover::when_free(open_queued_in_last_used, cx);
}

fn open_queued_in_last_used(cx: &mut App) {
    if let Some(handle) = last_used(cx) {
        let _ = handle.update(cx, |_, window, cx| {
            crate::file_io::open_queued(crate::file_io::Queued::OpenWindow, window, cx);
        });
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use gpui::{Empty, TestAppContext};
    use hikari_ass::load_ass;
    use hikari_document::Document;
    use hikari_settings::WindowId as SettingsWindowId;
    use hikari_shell::{I18nEntity, WorkspaceEntity, register_shell_window};

    #[gpui::test]
    async fn launches_and_restored_places_share_the_one_window(cx: &mut TestAppContext) {
        cx.update(|cx| {
            cx.set_global(ForwardedLaunchQueue::default());
            install(cx);
        });
        let first = cx.add_window(|_, _| Empty).into();

        let restored = cx.update(|cx| open_placed(WindowPlace::default(), cx));
        assert!(restored.await.is_err());
        cx.update(|cx| {
            take_forwarded(
                vec![ForwardedRequest {
                    files: vec!["/subs/beta.ass".into()],
                    window: WindowRequest::New,
                    ..ForwardedRequest::default()
                }],
                cx,
            );
        });
        cx.run_until_parked();

        assert_eq!(cx.windows(), [first]);
        let files = cx.update(|cx| cx.global_mut::<ForwardedLaunchQueue>().drain().files);
        assert_eq!(
            files,
            ["/subs/beta.ass"],
            "the file waits for the open window"
        );
    }

    pub(crate) fn shell_window(cx: &mut TestAppContext) -> AnyWindowHandle {
        let handle: AnyWindowHandle = cx.add_window(|_, _| Empty).into();
        cx.update(|cx| {
            install(cx);
            let shell = handle.update(cx, |_, window, cx| register_shell_window(window, cx));
            with_windows(cx, |windows| {
                windows.open.push(OpenShellWindow {
                    id: handle.window_id(),
                    shell: shell.ok(),
                    handle,
                    place: WindowPlace::default(),
                    placing: None,
                    settling: false,
                    leaving_full_screen: false,
                    frame_counted: false,
                });
            })
        });
        handle
    }

    fn run_close_window(cx: &mut TestAppContext) {
        cx.update(|cx| {
            CommandRegistry::dispatch_global("GLOBAL_CLOSE_WINDOW", &Value::Null, None, cx)
        })
        .expect("close window");
        cx.run_until_parked();
    }

    #[gpui::test]
    fn a_window_with_unsaved_edits_waits_and_a_clean_one_takes_its_tabs(cx: &mut TestAppContext) {
        let workspace = cx.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(I18nHandle(i18n));
            let workspace = cx.new(|_| WorkspaceEntity::new());
            cx.set_global(WorkspaceHandle(workspace.clone()));
            cx.set_global(CommandRegistry::with_builtin_actions());
            install(cx);
            workspace
        });
        let first = shell_window(cx);
        let second = shell_window(cx);
        let edited = [0, 1].map(|window| {
            let document = Document::new(load_ass(b"[Script Info]\nTitle: Edited\n").document);
            workspace.update(cx, |ws, cx| {
                ws.create_new_in(SettingsWindowId(window), cx);
                ws.create_unsaved_in(SettingsWindowId(window), document, cx)
            })
        });
        let tabs = |cx: &TestAppContext| workspace.read_with(cx, |ws, _| ws.documents().len());

        run_close_window(cx);
        assert!(cx.windows().contains(&second), "its edits wait");
        assert_eq!(tabs(cx), 4);

        workspace.update(cx, |ws, cx| ws.close(edited[1], cx));
        run_close_window(cx);
        assert!(!cx.windows().contains(&second), "nothing in it is unsaved");
        assert_eq!(tabs(cx), 2, "the first window keeps its own tabs");

        run_close_window(cx);
        assert!(
            cx.windows().contains(&first),
            "the last window's edits wait"
        );

        workspace.update(cx, |ws, cx| ws.close(edited[0], cx));
        run_close_window(cx);
        assert!(!cx.windows().contains(&first), "nothing is unsaved");
    }

    #[test]
    fn a_first_window_opens_whole_on_its_screen() {
        let rect = ScreenRect::new;
        for (screen, frame, opens) in [
            (
                rect(0, 0, 1920, 1040),
                FrameMode::Custom,
                rect(320, 120, 1280, 800),
            ),
            (
                rect(-1920, 40, 1920, 1040),
                FrameMode::Custom,
                rect(-1600, 160, 1280, 800),
            ),
            (
                rect(0, 0, 1440, 860),
                FrameMode::Custom,
                rect(0, 0, 1280, 800),
            ),
            (
                rect(0, 0, 1280, 752),
                FrameMode::Custom,
                rect(0, 0, 1280, 752),
            ),
            (
                rect(0, 48, 1280, 752),
                FrameMode::Custom,
                rect(0, 48, 1280, 752),
            ),
            (
                rect(0, 0, 1280, 752),
                FrameMode::System,
                rect(8, 32, 1264, 712),
            ),
            (
                rect(0, 0, 1024, 592),
                FrameMode::Custom,
                rect(0, 0, 1024, 592),
            ),
        ] {
            assert_eq!(
                first_rect(screen, expected_margins(frame)),
                opens,
                "{screen:?} {frame:?}"
            );
            assert!(screen.contains_rect(opens));
            let least = least_size(opens, &[screen], expected_margins(frame));
            assert_eq!(
                pixel_bounds(opens).size.max(&least),
                pixel_bounds(opens).size
            );
        }
        let screens = [rect(0, 0, 1024, 592), rect(1024, 0, 1920, 1040)];
        let on_second = rect(1200, 100, 1280, 800);
        assert_eq!(
            least_size(on_second, &screens, Margins::default()),
            MIN_SIZE
        );
    }

    #[test]
    fn saved_places_reopen_on_reachable_screens_and_keep_normal_geometry() {
        let screens = [ScreenRect::new(0, 0, 1920, 1080)];
        let on_screen = WindowPlace {
            geometry: Some(ScreenRect::new(300, 150, 1100, 700)),
            maximized: false,
        };
        let monitor_gone = WindowPlace {
            geometry: Some(ScreenRect::new(2100, 40, 1280, 800)),
            maximized: true,
        };
        assert_eq!(
            placed_rect(&on_screen, &screens, Margins::default(), false),
            on_screen.geometry
        );
        assert_eq!(
            placed_rect(&monitor_gone, &screens, Margins::default(), false),
            Some(ScreenRect::new(640, 40, 1280, 800)),
            "a window whose monitor is gone comes back whole on a screen there is"
        );
        assert_eq!(
            placed_rect(&monitor_gone, &screens, Margins::default(), true),
            monitor_gone.geometry,
            "Wayland keeps only the size, so the rect is not moved"
        );
        assert_eq!(
            placed_rect(&WindowPlace::default(), &screens, Margins::default(), false),
            None
        );
        for (y, restored) in [(-4, -4), (-28, 0), (-40, 0), (1070, 380)] {
            let place = WindowPlace {
                geometry: Some(ScreenRect::new(300, y, 1100, 700)),
                maximized: false,
            };
            assert_eq!(
                placed_rect(&place, &screens, Margins::default(), false),
                Some(ScreenRect::new(300, restored, 1100, 700)),
                "a title row at {y} can be reached again"
            );
        }

        let openbox = Margins {
            top: 22,
            right: 1,
            bottom: 5,
            left: 1,
        };
        for (y, restored) in [(1000, 375), (-30, 22), (30, 30)] {
            let place = WindowPlace {
                geometry: Some(ScreenRect::new(300, y, 1100, 700)),
                maximized: false,
            };
            assert_eq!(
                placed_rect(&place, &screens, openbox, false),
                Some(ScreenRect::new(300, restored, 1100, 700)),
                "the system's title bar at {y} is on the screen again"
            );
        }

        let full = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let maximized = noted(on_screen, full, true, false);
        assert_eq!(maximized.geometry, on_screen.geometry);
        assert!(maximized.maximized);
        let full_screen = noted(on_screen, full, false, true);
        assert_eq!(full_screen, on_screen, "full screen is never a saved state");
    }
}
