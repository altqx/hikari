use std::time::Duration;

use gpui::{AnyWindowHandle, App, AppContext as _, Bounds, Pixels, Point, Size, Task};
use hikari_dock::window_under;
use hikari_settings::WindowId;
use hikari_shell::{TabId, WorkspaceHandle, is_shell_window_open, shell_window_of};

use crate::ShellWindow;
use crate::windows::{close_emptied, handle_of, handles, is_wayland, open_sized};

/// Moves `tab` to place `index` of `window`'s tabs, or last. The window it leaves closes with its last tab.
pub(crate) fn move_tab(tab: TabId, window: WindowId, index: usize, cx: &mut App) {
    let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|ws| ws.0.clone()) else {
        return;
    };
    if !is_shell_window_open(window, cx) {
        return;
    }
    let left = ws.update(cx, |ws, cx| {
        let from = ws.tab_window(tab)?;
        ws.move_tab(tab, window, index, cx).then_some(from)
    });
    if let Some(left) = left {
        cx.defer(move |cx| close_emptied(left, cx));
    }
}

/// Moves `tab` to a new window of the size of its own, under the pointer if its place on the screen is given.
pub(crate) fn move_to_new_window(
    tab: TabId,
    pointer: Option<Point<Pixels>>,
    cx: &mut App,
) -> Task<()> {
    cx.spawn(async move |cx| {
        let Some(size) = cx.update(|cx| size_of_window_with(tab, cx)) else {
            return;
        };
        let Ok(opened) = cx.update(|cx| open_sized(size, pointer, cx)).await else {
            return;
        };
        cx.update(|cx| {
            let _ = opened.update(cx, |_, window, _| window.activate_window());
            if let Some(shell) = shell_window_of(opened.window_id(), cx) {
                move_tab(tab, shell, 0, cx);
            }
        });
    })
}

fn size_of_window_with(tab: TabId, cx: &mut App) -> Option<Size<Pixels>> {
    let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let window = ws.tab_window(tab).filter(|_| ws.tabs().contains(&tab))?;
    let handle = handle_of(window, cx)?;
    handle.update(cx, |_, window, _| window.bounds().size).ok()
}

/// Takes `tab` to the tab strip under `position` of `source`, or to a new window outside the app's windows.
pub(crate) fn drop_tab(tab: TabId, source: AnyWindowHandle, position: Point<Pixels>, cx: &mut App) {
    if is_wayland(cx) {
        drop_where_the_pointer_enters(tab, source, position, cx);
        return;
    }
    cx.defer(move |cx| {
        let dropped = source.update(cx, |_, window, cx| {
            let on_screen = window.bounds().origin + position;
            (window_under(position, window, cx), on_screen)
        });
        match dropped {
            Ok((Some((over, at)), _)) => drop_on(tab, over, at, cx),
            Ok((None, on_screen)) => move_to_new_window(tab, Some(on_screen), cx).detach(),
            Err(_) => {}
        }
    });
}

/// Wayland tells no window where the others are, but the one under the pointer gets it once the button is up.
fn drop_where_the_pointer_enters(
    tab: TabId,
    source: AnyWindowHandle,
    position: Point<Pixels>,
    cx: &mut App,
) {
    const ENTERS_WITHIN: Duration = Duration::from_millis(100);
    cx.spawn(async move |cx| {
        cx.background_executor().timer(ENTERS_WITHIN).await;
        cx.update(|cx| {
            let inside = source.update(cx, |_, window, _| {
                Bounds::new(Point::default(), window.viewport_size()).contains(&position)
            });
            if inside.unwrap_or(true) {
                return;
            }
            let entered = handles(cx).into_iter().find_map(|(_, handle)| {
                let at = handle.update(cx, |_, window, _| {
                    window.is_window_hovered().then(|| window.mouse_position())
                });
                Some((handle, at.ok()??))
            });
            match entered {
                Some((over, at)) => drop_on(tab, over, at, cx),
                None => move_to_new_window(tab, None, cx).detach(),
            }
        });
    })
    .detach();
}

fn drop_on(tab: TabId, over: AnyWindowHandle, at: Point<Pixels>, cx: &mut App) {
    let Some(shell) = shell_window_of(over.window_id(), cx) else {
        return;
    };
    let index = over.update(cx, |root, _, cx| {
        let root = root.downcast::<ShellWindow>().ok()?;
        root.read(cx).chrome.read(cx).tab_drop_index(at, cx)
    });
    if let Ok(Some(index)) = index {
        let _ = over.update(cx, |_, window, _| window.activate_window());
        move_tab(tab, shell, index, cx);
    }
}
