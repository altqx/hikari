use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::popup::{PopupAnchor, PopupConstraintAdjustment, PopupGravity, PopupOptions};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Pixels, Render, Size, Task, Window,
    WindowBounds, WindowHandle, WindowKind, WindowOptions, point, px,
};

const SCREEN_MARGIN: Pixels = px(8.0);

/// Whether `popup` plus 8 px margins doesn't fit in `host`.
pub fn popup_needs_window(host: Size<Pixels>, popup: Size<Pixels>) -> bool {
    host.width < popup.width + SCREEN_MARGIN * 2.0
        || host.height < popup.height + SCREEN_MARGIN * 2.0
}

/// Where a popup window goes relative to its anchor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PopupSide {
    /// Under the anchor, or over it when it fits only there.
    Below,
    /// Over the anchor, or under it when it fits only there.
    Above,
    /// Centred on the anchor, ignoring the gap.
    Centered,
}

/// Host window and placement for [`open_popup_window`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PopupWindowSpec {
    pub host: AnyWindowHandle,
    /// The anchor in the host window's coordinates, as element bounds are.
    pub anchor: Bounds<Pixels>,
    /// The same rectangle on the screen.
    pub anchor_screen: Bounds<Pixels>,
    /// The usable part of the screen, without task bars.
    pub screen: Bounds<Pixels>,
    pub size: Size<Pixels>,
    pub side: PopupSide,
    pub gap: Pixels,
}

/// Screen bounds of the popup, kept 8 px inside `spec.screen`.
pub fn popup_window_bounds(spec: &PopupWindowSpec) -> Bounds<Pixels> {
    let PopupWindowSpec {
        anchor_screen: anchor,
        screen,
        size,
        gap,
        ..
    } = *spec;
    let (left, right) = (
        screen.left() + SCREEN_MARGIN,
        screen.right() - SCREEN_MARGIN,
    );
    let (top, bottom) = (
        screen.top() + SCREEN_MARGIN,
        screen.bottom() - SCREEN_MARGIN,
    );
    let below = anchor.bottom() + gap;
    let above = anchor.top() - gap - size.height;
    let fits_below = below + size.height <= bottom;
    let fits_above = above >= top;

    let (x, y) = match spec.side {
        PopupSide::Below if !fits_below && fits_above => (anchor.left(), above),
        PopupSide::Below => (anchor.left(), below),
        PopupSide::Above if !fits_above && fits_below => (anchor.left(), below),
        PopupSide::Above => (anchor.left(), above),
        PopupSide::Centered => (
            anchor.center().x - size.width / 2.0,
            anchor.center().y - size.height / 2.0,
        ),
    };
    Bounds {
        origin: point(
            x.min(right - size.width).max(left),
            y.min(bottom - size.height).max(top),
        ),
        size,
    }
}

fn anchored_popup_options(spec: &PopupWindowSpec) -> PopupOptions {
    let (anchor, gravity, offset_y) = match spec.side {
        PopupSide::Below => (PopupAnchor::BottomLeft, PopupGravity::BottomRight, spec.gap),
        PopupSide::Above => (PopupAnchor::TopLeft, PopupGravity::TopRight, -spec.gap),
        PopupSide::Centered => (PopupAnchor::Center, PopupGravity::Center, px(0.0)),
    };
    PopupOptions {
        parent: spec.host,
        anchor_rect: spec.anchor,
        anchor,
        gravity,
        constraint_adjustment: PopupConstraintAdjustment::SLIDE_X
            | PopupConstraintAdjustment::FLIP_Y
            | PopupConstraintAdjustment::SLIDE_Y,
        offset: point(px(0.0), offset_y),
        grab: true,
    }
}

pub(crate) fn popup_window_options(
    bounds: Bounds<Pixels>,
    spec: Option<&PopupWindowSpec>,
    cx: &App,
) -> WindowOptions {
    // Wayland clients can't place their own windows, and gpui supports AnchoredPopup only there.
    let kind = match spec {
        Some(spec) if cx.compositor_name() == "Wayland" => {
            WindowKind::AnchoredPopup(anchored_popup_options(spec))
        }
        _ => WindowKind::PopUp,
    };
    WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: None,
        focus: true,
        show: true,
        kind,
        is_movable: false,
        is_resizable: false,
        ..Default::default()
    }
}

/// Opens a view in its own borderless window beside `spec.anchor`.
///
/// The view decides when to close: it handles Escape, and the host closes the popup through the
/// returned handle when its own window is clicked, because those clicks don't reach the popup.
/// On Wayland the compositor may refuse the input grab, which closes the popup at once.
///
/// The popup closes with its host. `on_closed` runs once however the popup closed, after the host
/// got the focus back if the popup had it, and never runs if the window fails to open.
pub fn open_popup_window<V: Render>(
    spec: PopupWindowSpec,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    on_closed: impl FnOnce(&mut App) + 'static,
    cx: &mut App,
) -> Task<Result<WindowHandle<V>, Arc<str>>> {
    let host = spec.host;
    let options = popup_window_options(popup_window_bounds(&spec), Some(&spec), cx);

    let opening = cx.open_window(options, move |window, cx| {
        let popup = window.window_handle();
        let had_focus = Rc::new(Cell::new(false));
        let view = cx.new(|cx| {
            let had_focus = Rc::clone(&had_focus);
            cx.observe_window_activation(window, move |_, window, _| {
                had_focus.set(window.is_window_active());
            })
            .detach();
            build(window, cx)
        });

        let on_closed = Rc::new(Cell::new(Some(on_closed)));
        let finish = move |cx: &mut App| {
            let Some(on_closed) = on_closed.take() else {
                return;
            };
            let had_focus = had_focus.get();
            // The host may be closing the popup from its own event handler, so it can't be updated yet.
            cx.defer(move |cx| {
                if had_focus {
                    let _ = host.update(cx, |_, window, _| window.activate_window());
                }
                on_closed(cx);
            });
        };
        let close_popup = move |cx: &mut App| {
            cx.defer(move |cx| {
                let _ = popup.update(cx, |_, window, _| window.remove_window());
            });
        };

        let closed = cx.on_window_closed({
            let finish = finish.clone();
            move |cx, id| {
                if id == popup.window_id() {
                    finish(cx);
                } else if id == host.window_id() {
                    close_popup(cx);
                }
            }
        });
        // gpui skips window-closed observers for a window closed from inside another observer.
        cx.observe_release(&view, move |_, cx| {
            drop(closed);
            finish(cx);
        })
        .detach();

        if !cx.windows().contains(&host) {
            close_popup(cx);
        }
        view
    });

    cx.spawn(async move |_| {
        opening
            .await
            .map_err(|err| Arc::<str>::from(format!("{err:#}")))
    })
}

/// Applies a changed `spec.size` to an open popup window and places it again.
pub fn resize_popup_window(window: &mut Window, spec: &PopupWindowSpec) {
    window.resize(spec.size);
    window.set_position(popup_window_bounds(spec).origin);
}

#[cfg(test)]
mod tests {
    use gpui::{WindowId, size};

    use super::*;

    #[test]
    fn popups_stay_beside_their_anchor_and_inside_the_screen() {
        let rect = |x, y, w, h| Bounds {
            origin: point(px(x), px(y)),
            size: size(px(w), px(h)),
        };
        let screen = rect(0.0, 0.0, 800.0, 600.0);
        let shifted = rect(1000.0, 100.0, 300.0, 200.0);
        let popup = (200.0, 150.0);
        use PopupSide::{Above, Below, Centered};
        for (case, anchor, (w, h), side, screen, origin) in [
            (
                "below",
                rect(100.0, 120.0, 120.0, 28.0),
                popup,
                Below,
                screen,
                (100.0, 152.0),
            ),
            (
                "above",
                rect(100.0, 300.0, 120.0, 28.0),
                popup,
                Above,
                screen,
                (100.0, 146.0),
            ),
            (
                "ends 8 px from the edge",
                rect(100.0, 410.0, 120.0, 28.0),
                popup,
                Below,
                screen,
                (100.0, 442.0),
            ),
            (
                "1 px too low flips",
                rect(100.0, 411.0, 120.0, 28.0),
                popup,
                Below,
                screen,
                (100.0, 257.0),
            ),
            (
                "too high flips",
                rect(100.0, 100.0, 120.0, 28.0),
                popup,
                Above,
                screen,
                (100.0, 132.0),
            ),
            (
                "fits on neither side",
                rect(100.0, 350.0, 120.0, 28.0),
                (200.0, 400.0),
                Below,
                screen,
                (100.0, 192.0),
            ),
            (
                "right edge",
                rect(700.0, 100.0, 80.0, 28.0),
                popup,
                Below,
                screen,
                (592.0, 132.0),
            ),
            (
                "centred",
                rect(100.0, 100.0, 400.0, 300.0),
                popup,
                Centered,
                screen,
                (200.0, 175.0),
            ),
            (
                "larger than the screen",
                rect(1050.0, 150.0, 80.0, 28.0),
                (400.0, 300.0),
                Below,
                shifted,
                (1008.0, 108.0),
            ),
        ] {
            let spec = PopupWindowSpec {
                host: WindowHandle::<gpui::EmptyView>::new(WindowId::from(1)).into(),
                anchor,
                anchor_screen: anchor,
                screen,
                size: size(px(w), px(h)),
                side,
                gap: px(4.0),
            };
            assert_eq!(
                popup_window_bounds(&spec),
                rect(origin.0, origin.1, w, h),
                "{case}"
            );
        }

        let popup = size(px(200.0), px(150.0));
        assert!(!popup_needs_window(size(px(216.0), px(166.0)), popup));
        assert!(popup_needs_window(size(px(215.0), px(166.0)), popup));
        assert!(popup_needs_window(size(px(216.0), px(165.0)), popup));
    }
}
