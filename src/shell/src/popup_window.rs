use std::cell::Cell;
use std::rc::{Rc, Weak};
use std::sync::Arc;
use std::time::Duration;

use gpui::popup::{PopupAnchor, PopupConstraintAdjustment, PopupGravity, PopupOptions};
use gpui::{
    AnyWindowHandle, App, AppContext as _, Bounds, Context, Global, Pixels, Render, Size, Task,
    Window, WindowBackgroundAppearance, WindowBounds, WindowHandle, WindowId, WindowKind,
    WindowOptions, point, px,
};

pub(crate) const SCREEN_MARGIN: Pixels = px(8.0);
// X11 window managers report one focus change as a loss and a gain some time apart.
const FOCUS_SETTLES: Duration = Duration::from_millis(100);
const FOCUS_RETURNS: Duration = Duration::from_millis(300);

/// Keeps popup windows open without the focus until it is dropped.
#[must_use]
pub struct PopupHold {
    _token: Rc<()>,
}

#[derive(Default)]
struct PopupHolds(Vec<(Option<WindowId>, Weak<()>)>);

impl Global for PopupHolds {}

impl PopupHolds {
    fn current(cx: &mut App) -> &mut Vec<(Option<WindowId>, Weak<()>)> {
        let holds = &mut cx.default_global::<Self>().0;
        holds.retain(|(_, token)| token.strong_count() > 0);
        holds
    }

    fn contain(popup: WindowId, cx: &mut App) -> bool {
        Self::current(cx)
            .iter()
            .any(|(held, _)| held.is_none_or(|held| held == popup))
    }

    fn dialog_is_up(cx: &mut App) -> bool {
        Self::current(cx).iter().any(|(held, _)| held.is_none())
    }
}

fn hold(popup: Option<WindowId>, cx: &mut App) -> PopupHold {
    let token = Rc::new(());
    PopupHolds::current(cx).push((popup, Rc::downgrade(&token)));
    PopupHold { _token: token }
}

/// Holds every popup window open while a system dialog of ours, such as a file dialog, is up.
/// Afterwards the popup under it takes the focus back, unless another app has it.
pub fn hold_popups_open(cx: &mut App) -> PopupHold {
    hold(None, cx)
}

/// Holds `host` open, if it is a popup window itself, while its own popup is up.
pub(crate) fn hold_host_open(host: AnyWindowHandle, cx: &mut App) -> PopupHold {
    hold(Some(host.window_id()), cx)
}

/// Runs `close` once the popup `window` had the focus and lost it. Returns whether it has the focus.
pub fn close_on_focus_loss<V: 'static>(
    window: &mut Window,
    cx: &mut Context<V>,
    close: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
) -> Rc<Cell<bool>> {
    let has_focus = Rc::new(Cell::new(false));
    let closing = Cell::new(None);
    let close = Rc::new(close);
    cx.observe_window_activation(window, {
        let has_focus = Rc::clone(&has_focus);
        move |_, window, cx| {
            let active = window.is_window_active();
            let had_focus = has_focus.replace(active);
            if active {
                closing.set(None);
            } else if had_focus {
                closing.set(Some(close_unless_held(Rc::clone(&close), window, cx)));
            }
        }
    })
    .detach();
    has_focus
}

fn close_unless_held<V: 'static>(
    close: Rc<impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static>,
    window: &Window,
    cx: &mut Context<V>,
) -> Task<()> {
    let popup = window.window_handle().window_id();
    cx.spawn_in(window, async move |view, cx| {
        let mut held = false;
        let mut under_dialog = false;
        let mut delay = FOCUS_SETTLES;
        loop {
            cx.background_executor().timer(delay).await;
            let was_held = held;
            let Ok(our_active_window) = cx.update(|_, cx| {
                held = PopupHolds::contain(popup, cx);
                if held {
                    under_dialog = PopupHolds::dialog_is_up(cx);
                }
                cx.active_window()
            }) else {
                return;
            };
            if !held {
                if under_dialog && our_active_window.is_some() {
                    let _ = cx.update(|window, _| window.activate_window());
                    return;
                }
                if !was_held {
                    break;
                }
            }
            delay = if held { FOCUS_SETTLES } else { FOCUS_RETURNS };
        }
        let _ = view.update_in(cx, |view, window, cx| close(view, window, cx));
    })
}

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
        window_background: WindowBackgroundAppearance::Transparent,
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
/// The popup closes when it loses the focus, unless its own popup or a [`PopupHold`] keeps it
/// open. The view handles Escape, and the host can close the popup through the returned handle.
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
    let host_hold = hold_host_open(host, cx);
    let options = popup_window_options(popup_window_bounds(&spec), Some(&spec), cx);

    let opening = cx.open_window(options, move |window, cx| {
        let popup = window.window_handle();
        let mut has_focus = Rc::default();
        let view = cx.new(|cx| {
            has_focus = close_on_focus_loss(window, cx, |_, window, _| window.remove_window());
            build(window, cx)
        });

        let on_closed = Rc::new(Cell::new(Some((on_closed, host_hold))));
        let finish = move |cx: &mut App| {
            let Some((on_closed, _host_hold)) = on_closed.take() else {
                return;
            };
            let had_focus = has_focus.get();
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
    use gpui::{EmptyView, TestAppContext, VisualTestContext, size};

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
                host: WindowHandle::<EmptyView>::new(WindowId::from(1)).into(),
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
    const LONG: Duration = Duration::from_secs(2);

    fn open_host(cx: &mut TestAppContext) -> AnyWindowHandle {
        let host = cx.add_window(|_, _| EmptyView).into();
        focus(host, cx);
        host
    }

    async fn open_popup(host: AnyWindowHandle, cx: &mut TestAppContext) -> AnyWindowHandle {
        let anchor = Bounds::default();
        let spec = PopupWindowSpec {
            host,
            anchor,
            anchor_screen: anchor,
            screen: Bounds {
                origin: point(px(0.0), px(0.0)),
                size: size(px(800.0), px(600.0)),
            },
            size: size(px(200.0), px(150.0)),
            side: PopupSide::Below,
            gap: px(4.0),
        };
        cx.update(|cx| open_popup_window(spec, |_, _| EmptyView, |_| {}, cx))
            .await
            .expect("popup window")
            .into()
    }

    fn focus(window: AnyWindowHandle, cx: &mut TestAppContext) {
        window
            .update(cx, |_, window, _| window.activate_window())
            .expect("open window");
        cx.run_until_parked();
    }

    fn switch_to_another_app(from: AnyWindowHandle, cx: &mut TestAppContext) {
        VisualTestContext::from_window(from, cx).deactivate_window();
    }

    fn wait(time: Duration, cx: &mut TestAppContext) {
        let step = Duration::from_millis(50);
        for _ in 0..time.as_millis() / step.as_millis() {
            cx.executor().advance_clock(step);
            cx.run_until_parked();
        }
    }

    fn is_open(window: AnyWindowHandle, cx: &mut TestAppContext) -> bool {
        cx.windows().contains(&window)
    }

    #[gpui::test]
    async fn an_app_switch_closes_the_popup_and_keeps_the_focus_away(cx: &mut TestAppContext) {
        let host = open_host(cx);
        let popup = open_popup(host, cx).await;
        focus(popup, cx);

        switch_to_another_app(popup, cx);
        focus(popup, cx);
        wait(LONG, cx);
        assert!(is_open(popup, cx), "the focus came straight back");

        switch_to_another_app(popup, cx);
        wait(LONG, cx);
        assert!(!is_open(popup, cx));
        assert_eq!(cx.update(|cx| cx.active_window()), None);
    }

    #[gpui::test]
    async fn a_popup_that_never_had_the_focus_stays_open(cx: &mut TestAppContext) {
        let host = open_host(cx);
        let popup = open_popup(host, cx).await;
        switch_to_another_app(host, cx);
        wait(LONG, cx);
        assert!(is_open(popup, cx));
    }

    #[gpui::test]
    async fn a_popup_stays_open_under_its_own_popup(cx: &mut TestAppContext) {
        let host = open_host(cx);
        let parent = open_popup(host, cx).await;
        focus(parent, cx);

        let child = open_popup(parent, cx).await;
        focus(child, cx);
        wait(LONG, cx);
        assert!(is_open(parent, cx) && is_open(child, cx));

        child
            .update(cx, |_, window, _| window.remove_window())
            .expect("open child");
        wait(LONG, cx);
        assert!(
            is_open(parent, cx),
            "closing the child gives the focus back"
        );

        let child = open_popup(parent, cx).await;
        focus(child, cx);
        switch_to_another_app(child, cx);
        wait(LONG, cx);
        assert!(!is_open(child, cx) && !is_open(parent, cx));
        assert_eq!(cx.update(|cx| cx.active_window()), None);
    }

    #[gpui::test]
    async fn a_popup_stays_open_under_a_system_dialog(cx: &mut TestAppContext) {
        let host = open_host(cx);
        let popup = open_popup(host, cx).await;
        focus(popup, cx);

        let dialog = cx.update(hold_popups_open);
        switch_to_another_app(popup, cx);
        wait(LONG, cx);
        assert!(is_open(popup, cx));
        drop(dialog);
        focus(popup, cx);
        wait(LONG, cx);
        assert!(is_open(popup, cx));

        let dialog = cx.update(hold_popups_open);
        switch_to_another_app(popup, cx);
        wait(LONG, cx);
        drop(dialog);
        wait(LONG, cx);
        assert!(!is_open(popup, cx), "the focus stayed in another app");

        let popup = open_popup(host, cx).await;
        focus(popup, cx);
        let dialog = cx.update(hold_popups_open);
        switch_to_another_app(popup, cx);
        wait(LONG, cx);
        focus(host, cx);
        drop(dialog);
        wait(LONG, cx);
        assert_eq!(cx.update(|cx| cx.active_window()), Some(popup));
    }
}
