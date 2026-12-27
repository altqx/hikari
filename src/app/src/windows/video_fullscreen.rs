use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, Bounds, Entity, Pixels, Render, Task, Window, WindowBounds,
    WindowDecorations, WindowHandle, WindowKind, WindowOptions,
};
use hikari_panel_video::{VideoPanelView, install_video_fullscreen_opener, video_fullscreen_root};
use hikari_video::fullscreen::{MonitorRect, fullscreen_monitor};

use super::{APP_ID, DEFAULT_SIZE, is_wayland, monitors, screen_rect};

/// Opens the video panel's full-screen window on the monitor it asks for.
pub(super) fn install(cx: &mut App) {
    let opener = |monitor, panel: Entity<VideoPanelView>, main: &mut Window, cx: &mut App| {
        let index = monitor_for(monitor, main, cx).unwrap_or(0);
        if let Some(shown) = panel.read(cx).fullscreen_window() {
            let _ = shown.update(cx, |_, window, cx| place(window, index, cx));
            return;
        }
        let root = panel.clone();
        let opening = open(index, main.window_handle(), cx, move |window, cx| {
            video_fullscreen_root(root, window, cx)
        });
        cx.spawn(async move |cx| {
            if opening.await.is_err() {
                panel.update(cx, |panel, cx| panel.exit_fullscreen_in_window(None, cx));
            }
        })
        .detach();
    };
    install_video_fullscreen_opener(Rc::new(opener), cx);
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
                .position(|monitor| Some(monitor.id()) == current)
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
    let rects: Vec<MonitorRect> = monitors.iter().map(|m| rect(m.bounds())).collect();
    usize::try_from(fullscreen_monitor(monitor, &rects, rect(main.bounds()))).ok()
}

/// Opens qt-final's frameless full-screen video window on monitor `index`, owned by `main` except
/// on Wayland, where a parent would keep the keyboard on the main window's output.
fn open<V: Render>(
    index: usize,
    main: AnyWindowHandle,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) -> Task<gpui::Result<WindowHandle<V>>> {
    let monitor = monitors(cx).into_iter().nth(index);
    let bounds = monitor
        .as_ref()
        .map_or_else(|| Bounds::centered(None, DEFAULT_SIZE, cx), |m| m.bounds());
    let owned = !is_wayland(cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Fullscreen(bounds)),
        titlebar: None,
        window_decorations: Some(WindowDecorations::Client),
        display_id: monitor.map(|m| m.id()),
        app_id: Some(APP_ID.to_owned()),
        kind: if owned {
            WindowKind::Floating
        } else {
            WindowKind::Normal
        },
        parent: owned.then_some(main),
        inactive_frame_interval: None,
        low_power_frame_interval: None,
        thermal_frame_interval: None,
        ..Default::default()
    };
    cx.open_window(options, build)
}

/// Qt's `place` for a shown full-screen video window: full screen on monitor `index`. False
/// without that monitor.
fn place(window: &mut Window, index: usize, cx: &App) -> bool {
    let Some(monitor) = monitors(cx).into_iter().nth(index).map(|m| m.id()) else {
        return false;
    };
    let already = window.is_fullscreen()
        && window
            .display(cx)
            .is_some_and(|shown| shown.id() == monitor);
    if !already {
        window.toggle_fullscreen_on(monitor);
    }
    true
}
