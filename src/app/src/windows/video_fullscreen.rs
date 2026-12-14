use gpui::{
    AnyWindowHandle, App, Bounds, DisplayId, Entity, Pixels, Render, Task, Window, WindowBounds,
    WindowDecorations, WindowHandle, WindowKind, WindowOptions, point, px, size,
};
use hikari_os_hooks::x11_monitors;
use hikari_video::fullscreen::{MonitorRect, fullscreen_monitor};

use super::{
    APP_ID, Backend, DEFAULT_SIZE, backend, bounds_on_screen, is_wayland, place_on_x11, screen_rect,
};

struct Monitor {
    bounds: Bounds<Pixels>,
    display: Option<DisplayId>,
}

// MUST KILL: gpui's X11 displays are X screens, not RandR monitors, so one display spans every monitor.
fn monitors(cx: &App) -> Vec<Monitor> {
    let displays = super::monitors(cx);
    if backend(cx) == Backend::X11
        && let Some(primary) = displays.first()
        && let Ok((rects, root_width)) = x11_monitors()
        && !rects.is_empty()
        && root_width > 0
    {
        let scale = root_width as f32 / f32::from(primary.bounds().size.width);
        let logical = |v: i32| px(v as f32 / scale);
        return rects
            .into_iter()
            .map(|(x, y, width, height)| Monitor {
                bounds: Bounds::new(
                    point(logical(x), logical(y)),
                    size(logical(width), logical(height)),
                ),
                display: None,
            })
            .collect();
    }
    displays
        .iter()
        .map(|display| Monitor {
            bounds: display.bounds(),
            display: Some(display.id()),
        })
        .collect()
}

/// The monitors qt-final's full-screen context menu offers, primary first.
pub(crate) fn monitor_count(cx: &App) -> usize {
    monitors(cx).len()
}

/// Qt's `VideoFullscreenController::monitorFor`: the monitor index for `monitor` (-1 the first,
/// 0 the main window's, n that one), or `None` without monitors.
pub(crate) fn monitor_for(monitor: i32, main: &Window, cx: &App) -> Option<usize> {
    let monitors = monitors(cx);
    if monitor == 0 && monitors.len() > 1 && is_wayland(cx) {
        let current = main.display(cx).map(|display| display.id());
        return Some(
            monitors
                .iter()
                .position(|m| m.display.is_some() && m.display == current)
                .unwrap_or(0),
        );
    }
    let rect = |bounds: Bounds<Pixels>| {
        let rect = screen_rect(bounds);
        MonitorRect {
            x: rect.x,
            y: rect.y,
            width: rect.width,
            height: rect.height,
        }
    };
    let rects: Vec<MonitorRect> = monitors.iter().map(|m| rect(m.bounds)).collect();
    usize::try_from(fullscreen_monitor(
        monitor,
        &rects,
        rect(bounds_on_screen(main, cx)),
    ))
    .ok()
}

/// Opens qt-final's frameless full-screen video window on monitor `index`, owned by `main` except
/// on Wayland, where a parent would keep the keyboard on the main window's output.
pub(crate) fn open<V: Render>(
    index: usize,
    main: AnyWindowHandle,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<gpui::Result<WindowHandle<V>>> {
    let monitor = monitors(cx).into_iter().nth(index);
    let bounds = monitor
        .as_ref()
        .map_or_else(|| Bounds::centered(None, DEFAULT_SIZE, cx), |m| m.bounds);
    let x11 = backend(cx) == Backend::X11;
    let owned = !is_wayland(cx);
    let options = WindowOptions {
        window_bounds: Some(if x11 {
            WindowBounds::Windowed(bounds)
        } else {
            WindowBounds::Fullscreen(bounds)
        }),
        titlebar: None,
        window_decorations: Some(WindowDecorations::Client),
        display_id: monitor.and_then(|m| m.display),
        app_id: Some(APP_ID.to_owned()),
        kind: if owned {
            WindowKind::Floating
        } else {
            WindowKind::Normal
        },
        parent: owned.then_some(main),
        ..Default::default()
    };
    cx.open_window(options, move |window: &mut Window, cx: &mut App| {
        let view = build(window, cx);
        if x11 {
            window.on_next_frame(move |window, _| fullscreen_on_x11(window, bounds));
        }
        view
    })
}

/// Qt's `place` for a shown full-screen video window: full screen again on monitor `index`.
/// Returns false where gpui can't choose the output, so the caller keeps the window where it is.
pub(crate) fn place(window: &mut Window, index: usize, cx: &mut App) -> bool {
    // MUST KILL: only gpui's X11 backend can move a full-screen window to another output (Wayland: hikari.7).
    if backend(cx) != Backend::X11 {
        return false;
    }
    let Some(monitor) = monitors(cx).into_iter().nth(index) else {
        return false;
    };
    if window.is_fullscreen() {
        window.toggle_fullscreen();
    }
    fullscreen_on_x11(window, monitor.bounds);
    true
}

fn fullscreen_on_x11(window: &mut Window, bounds: Bounds<Pixels>) {
    place_on_x11(window, bounds);
    window.toggle_fullscreen();
}
