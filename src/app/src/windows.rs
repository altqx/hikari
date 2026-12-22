use std::path::Path;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext, BorrowAppContext, Bounds, Entity, Global, Pixels,
    PlatformDisplay, QuitMode, Size, Task, TitlebarOptions, Window, WindowBounds, WindowHandle,
    WindowId, WindowOptions, point, px, size,
};
use hikari_a11y::AnnouncementHostHandle;
use hikari_dock::{ScreenRect, mostly_on_screens};
use hikari_i18n::FluentArgs;
use hikari_os_hooks::{place_x11_window, x11_client_origin, x11_set_maximized};
use hikari_panel_video::{DockVideoResizeSink, install_video_resize_sink};
use hikari_shell::window_frame::{FrameMode, frame_mode};
use hikari_shell::{
    ActiveDocumentChanged, CommandRegistry, ForwardedLaunchQueue, ForwardedRequest, I18nHandle,
    LocaleChanged, WindowRequest, WorkspaceChanged, WorkspaceHandle, is_app_link, shell_window_of,
};
use raw_window_handle::RawWindowHandle;
use serde_json::Value;

use crate::ShellWindow;

#[expect(dead_code, reason = "W5's full-screen video window calls it")]
pub(crate) mod video_fullscreen;

const DEFAULT_SIZE: Size<Pixels> = size(px(1280.0), px(800.0));
const SETTLE: std::time::Duration = std::time::Duration::from_secs(1);
// MUST KILL: Qt derived this from the default layout's minimum; the dock has no layout minimum yet.
const MIN_SIZE: Size<Pixels> = size(px(1036.0), px(502.0));
/// The desktop file id: the Wayland app id and X11's `_GTK_APPLICATION_ID`.
const APP_ID: &str = "io.github.altqx.HikariSub";
/// The X11 WM_CLASS class, matching `StartupWMClass` in the desktop file.
const APP_NAME: &str = "HikariSub";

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
pub(crate) fn placed_rect(
    place: &WindowPlace,
    screens: &[ScreenRect],
    wayland: bool,
) -> Option<ScreenRect> {
    let rect = place.geometry?;
    if wayland {
        return Some(rect);
    }
    let fallback = screens.first().copied().unwrap_or(rect);
    Some(mostly_on_screens(rect, screens, fallback))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Backend {
    X11,
    Wayland,
    Other,
}

/// gpui may not name its backend before it connects, so this picks it as gpui does.
fn backend(cx: &App) -> Backend {
    match cx.compositor_name() {
        "X11" => Backend::X11,
        "Wayland" => Backend::Wayland,
        _ if cfg!(target_os = "linux") => {
            let set = |name: &str| std::env::var_os(name).is_some_and(|v| !v.is_empty());
            if set("WAYLAND_DISPLAY") {
                Backend::Wayland
            } else if set("DISPLAY") {
                Backend::X11
            } else {
                Backend::Other
            }
        }
        _ => Backend::Other,
    }
}

fn is_wayland(cx: &App) -> bool {
    backend(cx) == Backend::Wayland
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
    let normal = match placed_rect(place, &screens, wayland) {
        Some(rect) if wayland => Bounds::centered(None, pixel_bounds(rect).size.max(&MIN_SIZE), cx),
        Some(rect) => pixel_bounds(rect),
        None => Bounds::centered(None, DEFAULT_SIZE, cx),
    };
    if place.maximized {
        WindowBounds::Maximized(normal)
    } else {
        WindowBounds::Windowed(normal)
    }
}

fn shell_window_options(bounds: WindowBounds, cx: &App) -> WindowOptions {
    WindowOptions {
        window_bounds: Some(bounds),
        titlebar: Some(TitlebarOptions {
            title: Some(window_title(cx).into()),
            appears_transparent: frame_mode(cx) == FrameMode::Custom,
            ..Default::default()
        }),
        app_id: Some(APP_ID.to_owned()),
        window_min_size: Some(MIN_SIZE),
        window_decorations: Some(frame_mode(cx).decorations()),
        ..Default::default()
    }
}

fn x11_window(window: &Window) -> Result<u32, String> {
    match raw_window_handle::HasWindowHandle::window_handle(window).map(|h| h.as_raw()) {
        Ok(RawWindowHandle::Xcb(xcb)) => Ok(xcb.window.get()),
        handle => Err(format!("no X11 window ({handle:?})")),
    }
}

// MUST KILL: gpui's X11 backend (through hikari.6) sets no USPosition hint and requests window states before mapping.
fn place_on_x11(window: &Window, bounds: Bounds<Pixels>) {
    let x11_window = match x11_window(window) {
        Ok(id) => id,
        Err(err) => return eprintln!("window placement skipped: {err}"),
    };
    let scale = window.scale_factor();
    let physical = |v: Pixels| (f32::from(v) * scale).round() as i32;
    if let Err(err) = place_x11_window(
        x11_window,
        physical(bounds.origin.x),
        physical(bounds.origin.y),
        physical(bounds.size.width),
        physical(bounds.size.height),
    ) {
        eprintln!("window placement skipped: {err}");
    }
}

// MUST KILL: gpui's X11 bounds keep a stale origin across resizes and take frame-relative ones on moves.
fn bounds_on_screen(window: &Window, cx: &App) -> Bounds<Pixels> {
    let mut bounds = window.bounds();
    if backend(cx) == Backend::X11
        && let Ok((x, y)) = x11_window(window).and_then(x11_client_origin)
    {
        let scale = window.scale_factor();
        bounds.origin = point(px(x as f32 / scale), px(y as f32 / scale));
    }
    bounds
}

/// Moves an open shell window to `place`, as Qt's `placeShellWindow` does: the saved size, the
/// saved position except on Wayland, then maximised if it was.
pub(crate) fn place_open(window: &mut Window, place: WindowPlace, cx: &mut App) {
    hold_place(window, place, cx);
    if backend(cx) == Backend::X11 {
        return place_on_x11_explicitly(window, place, cx);
    }
    if window.is_maximized() {
        window.zoom_window();
        let id = window.window_handle().window_id();
        // MUST KILL: gpui's Wayland un-maximise restores its own size on the compositor's configure, undoing an earlier or nested resize.
        if backend(cx) != Backend::X11
            && with_windows(cx, |windows| {
                windows.entry(id).map(|w| w.placing = Some(place))
            })
            .flatten()
            .is_some()
        {
            return;
        }
    }
    place_normal(window, place, cx);
}

// MUST KILL: bounds events during a placement report the window manager's interim normal geometry; Qt keeps the placed one.
fn hold_place(window: &Window, place: WindowPlace, cx: &mut App) {
    let id = window.window_handle().window_id();
    let geometry = placed_rect(&place, &screens(cx), is_wayland(cx)).or(place.geometry);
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

// MUST KILL: gpui's X11 zoom toggles from a stale is_maximized, so a second placement before the WM answers cancels the first.
fn place_on_x11_explicitly(window: &mut Window, place: WindowPlace, cx: &mut App) {
    let set_maximized = |window: &Window, maximized: bool| {
        if let Err(err) = x11_window(window).and_then(|id| x11_set_maximized(id, maximized)) {
            eprintln!("window state skipped: {err}");
        }
    };
    set_maximized(window, false);
    if let Some(target) = placed_rect(&place, &screens(cx), false).map(pixel_bounds) {
        place_on_x11(window, target);
    }
    if place.maximized {
        set_maximized(window, true);
    }
}

fn place_normal(window: &mut Window, place: WindowPlace, cx: &mut App) {
    if let Some(target) = placed_rect(&place, &screens(cx), true).map(pixel_bounds) {
        window.resize(target.size.max(&MIN_SIZE));
    }
    if place.maximized {
        window.zoom_window();
    }
}

fn window_title(cx: &App) -> String {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
        return "HikariSub".to_owned();
    };
    let editing = cx.try_global::<WorkspaceHandle>().and_then(|ws| {
        let ws = ws.0.read(cx);
        let doc = ws.active_document()?;
        Some(
            ws.destination(doc)
                .and_then(Path::file_name)
                .map(|name| name.to_string_lossy().into_owned()),
        )
    });
    let i18n = i18n.read(cx);
    match editing {
        None => "HikariSub".to_owned(),
        Some(name) => {
            let name = name.unwrap_or_else(|| i18n.get("documents-untitled").into_owned());
            let mut args = FluentArgs::new();
            args.set("arg1", name);
            i18n.format("main-window-hikarisub-d02b6ff8", &args)
        }
    }
}

struct OpenShellWindow {
    id: WindowId,
    handle: AnyWindowHandle,
    place: WindowPlace,
    placing: Option<WindowPlace>,
    settling: bool,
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
    cx.set_global(hikari_shell::ScreenBoundsHook(bounds_on_screen));
    cx.set_global(ShellWindows::default());
    if cfg!(debug_assertions) && std::env::var_os(MULTIPLE_WINDOWS_ENV).is_some() {
        cx.set_global(MultipleWindows);
    }
    cx.on_window_closed(on_window_closed).detach();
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

/// Keeps the app running while it closes its windows to quit, and their saved places as they were.
/// The caller ends with `cx.quit()`.
pub(crate) fn begin_quit(cx: &mut App) {
    with_windows(cx, |windows| windows.quitting = true);
    cx.set_quit_mode(QuitMode::Explicit);
}

fn close_window(window: Option<&mut Window>, cx: &mut App) {
    let shell = |id: WindowId, cx: &App| {
        cx.try_global::<ShellWindows>()
            .is_some_and(|windows| windows.contains(id))
    };
    if let Some(window) = window
        && shell(window.window_handle().window_id(), cx)
    {
        if crate::lifecycle::admit_window_close(window.window_handle().window_id(), cx) {
            window.remove_window();
        }
        return;
    }
    if let Some(handle) = last_used(cx)
        && crate::lifecycle::admit_window_close(handle.window_id(), cx)
    {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

/// Closes the shell window `shell` without asking.
pub(crate) fn remove(shell: hikari_settings::WindowId, cx: &mut App) {
    let handle = cx.try_global::<ShellWindows>().and_then(|windows| {
        let mut open = windows.open.iter();
        open.find(|w| shell_window_of(w.id, cx) == Some(shell))
            .map(|w| w.handle)
    });
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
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
    let mut bounds = window_bounds_for(&place, cx);
    let x11 = backend(cx) == Backend::X11;
    if x11 {
        bounds = WindowBounds::Windowed(bounds.get_bounds());
    }
    let options = shell_window_options(bounds, cx);
    cx.open_window(options, move |window: &mut Window, cx: &mut App| {
        let shell = build(window, cx);
        track(&shell, place, window, cx);
        window.on_window_should_close(cx, |window, cx| {
            crate::lifecycle::admit_window_close(window.window_handle().window_id(), cx)
        });
        if x11 {
            window.on_next_frame(move |window, cx| {
                if backend(cx) == Backend::X11 {
                    place_open(window, place, cx);
                }
            });
        }
        shell
    })
}

fn track(shell: &Entity<ShellWindow>, place: WindowPlace, window: &mut Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    let handle = window.window_handle();
    with_windows(cx, |windows| {
        windows.open.push(OpenShellWindow {
            id,
            handle,
            place,
            placing: None,
            settling: false,
        });
        windows.last_active = Some(id);
    });
    shell.update(cx, |_, cx| {
        cx.observe_window_bounds(window, move |_, window, cx| {
            let bounds = bounds_on_screen(window, cx);
            let maximized = window.is_maximized();
            let full_screen = window.is_fullscreen();
            let placing = with_windows(cx, |windows| {
                if windows.quitting {
                    return None;
                }
                let entry = windows.entry(id)?;
                if !entry.settling {
                    entry.place = noted(entry.place, bounds, maximized, full_screen);
                } else if maximized {
                    entry.settling = false;
                }
                entry.placing.take_if(|_| !maximized)
            });
            if let Some(place) = placing.flatten() {
                window.on_next_frame(move |window, cx| place_normal(window, place, cx));
            }
        })
        .detach();
        cx.observe_window_activation(window, |shell, window, cx| {
            if window.is_window_active() {
                adopt_active(shell, window, cx);
            }
        })
        .detach();
        if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
            cx.subscribe_in(
                &ws,
                window,
                |_, _, _: &ActiveDocumentChanged, window, cx| {
                    window.set_window_title(&window_title(cx));
                },
            )
            .detach();
            cx.subscribe_in(&ws, window, |_, _, _: &WorkspaceChanged, window, cx| {
                window.set_window_title(&window_title(cx));
            })
            .detach();
        }
        if let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) {
            cx.subscribe_in(&i18n, window, |_, _, _: &LocaleChanged, window, cx| {
                window.set_window_title(&window_title(cx));
            })
            .detach();
        }
    });
    window.set_window_title(&window_title(cx));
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

/// Every shell window's place in Qt's `sessionWindows` order: window 0 first, then by opening.
pub(crate) fn places(cx: &App) -> Vec<WindowPlace> {
    cx.try_global::<ShellWindows>()
        .map(|windows| windows.open.iter().map(|w| w.place).collect())
        .unwrap_or_default()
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

fn names_a_file(request: &ForwardedRequest) -> bool {
    request
        .files
        .iter()
        .any(|file| !file.is_empty() && !is_app_link(file))
}

/// Routes launches forwarded by a second process: `-n` with files opens them in a new window,
/// everything else goes to the window used last, which comes to the front.
pub(crate) fn take_forwarded(requests: Vec<ForwardedRequest>, cx: &mut App) {
    let mut into_new = false;
    let mut into_active = false;
    for request in requests {
        if cx.has_global::<MultipleWindows>()
            && request.window == WindowRequest::New
            && names_a_file(&request)
        {
            if into_active {
                open_into_active(cx);
                into_active = false;
            }
            cx.update_global::<ForwardedLaunchQueue, _>(|queue, _| queue.take_request(request));
            open_at(WindowPlace::default(), cx, |window, cx| {
                cx.new(|cx| ShellWindow::new(window, cx))
            })
            .detach();
            into_new = true;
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
    let Some(handle) = cx
        .try_global::<ShellWindows>()
        .and_then(ShellWindows::active_handle)
        .and_then(|h| h.downcast::<ShellWindow>())
    else {
        return;
    };
    let _ = handle.update(cx, |shell, window, cx| {
        crate::video_wiring::drain_launch_files(&shell.dock, window, cx);
        window.activate_window();
    });
}

#[cfg(test)]
mod tests {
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

    fn shell_window(cx: &mut TestAppContext) -> AnyWindowHandle {
        let handle: AnyWindowHandle = cx.add_window(|_, _| Empty).into();
        cx.update(|cx| {
            let _ = handle.update(cx, |_, window, cx| register_shell_window(window, cx));
            with_windows(cx, |windows| {
                windows.open.push(OpenShellWindow {
                    id: handle.window_id(),
                    handle,
                    place: WindowPlace::default(),
                    placing: None,
                    settling: false,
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
        assert_eq!(placed_rect(&on_screen, &screens, false), on_screen.geometry);
        assert_eq!(
            placed_rect(&monitor_gone, &screens, false),
            Some(ScreenRect::new(640, 40, 1280, 800)),
            "a window whose monitor is gone comes back whole on a screen there is"
        );
        assert_eq!(
            placed_rect(&monitor_gone, &screens, true),
            monitor_gone.geometry,
            "Wayland keeps only the size, so the rect is not moved"
        );
        assert_eq!(placed_rect(&WindowPlace::default(), &screens, false), None);

        let full = Bounds::new(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0)));
        let maximized = noted(on_screen, full, true, false);
        assert_eq!(maximized.geometry, on_screen.geometry);
        assert!(maximized.maximized);
        let full_screen = noted(on_screen, full, false, true);
        assert_eq!(full_screen, on_screen, "full screen is never a saved state");
    }
}
