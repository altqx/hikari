use std::cell::Cell;
use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, Bounds, Context, FontWeight, Pixels, Point, Render, SharedString, Size,
    Window, px, size,
};

use crate::controls::text_width;
use crate::popup_window::{
    PopupSide, PopupWindowSpec, SCREEN_MARGIN, open_popup_window, resize_popup_window,
};

const LEAST_HEIGHT: Pixels = px(60.0);

/// Where a drop-down list's own window goes and how large it may get.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ListPlace {
    /// The control's bounds in its window.
    pub face: Bounds<Pixels>,
    /// Room for every item; the window gets less when the screen has less.
    pub wanted: Size<Pixels>,
    /// Less than `wanted` when a filter hides some items from the start.
    pub height_at_first: Pixels,
    pub gap: Pixels,
}

impl ListPlace {
    /// `origin` is the host window's place on the screen, if this program can know it.
    fn on_screen(
        &self,
        host: AnyWindowHandle,
        origin: Option<Point<Pixels>>,
        screen: Bounds<Pixels>,
    ) -> PopupWindowSpec {
        let Self {
            face, wanted, gap, ..
        } = *self;
        let anchor_screen = Bounds::new(origin.unwrap_or_default() + face.origin, face.size);
        let edges = gap + SCREEN_MARGIN;
        let below = screen.bottom() - anchor_screen.bottom() - edges;
        let above = anchor_screen.top() - screen.top() - edges;
        let (side, room) = match origin {
            None => (
                PopupSide::Below,
                (screen.size.height - face.size.height) / 2.0 - edges,
            ),
            Some(_) if wanted.height > below && above > below => (PopupSide::Above, above),
            Some(_) => (PopupSide::Below, below),
        };
        PopupWindowSpec {
            host,
            anchor: face,
            anchor_screen,
            screen,
            size: size(
                (wanted.width.max(face.size.width)).min(screen.size.width - SCREEN_MARGIN * 2.0),
                wanted.height.min(room.max(LEAST_HEIGHT)),
            ),
            side,
            gap,
        }
    }
}

/// A drop-down list in its own window, so that a small dialog doesn't limit it.
#[derive(Clone, Default)]
pub struct ListWindow {
    window: Rc<Cell<Option<AnyWindowHandle>>>,
    spec: Rc<Cell<Option<PopupWindowSpec>>>,
    over: Rc<Cell<bool>>,
}

impl ListWindow {
    /// Opens the list beside its control in `window`. `on_closed` runs when it closes or can't
    /// open, but not after [`Self::close`].
    pub fn open<V: Render>(
        place: ListPlace,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
        on_closed: impl FnOnce(&mut App) + 'static,
        window: &Window,
        cx: &mut App,
    ) -> Self {
        let list = Self::default();
        let placed_by_us = cx.compositor_name() != "Wayland";
        let display = (window.display(cx)).or_else(|| cx.displays().into_iter().next());
        let spec = place.on_screen(
            window.window_handle(),
            placed_by_us.then(|| window.bounds().origin),
            display.map_or_else(|| window.bounds(), |display| display.visible_bounds()),
        );
        list.spec.set(Some(spec));
        let mut first = spec;
        first.size.height = spec.size.height.min(place.height_at_first);
        let on_closed = Rc::new(Cell::new(Some(on_closed)));
        let over = Rc::clone(&list.over);
        let finish = move |cx: &mut App| {
            if let Some(on_closed) = on_closed.take()
                && !over.replace(true)
            {
                on_closed(cx);
            }
        };
        let failed = finish.clone();
        let opened = list.clone();
        let opening = open_popup_window(
            first,
            move |window, cx| {
                opened.window.set(Some(window.window_handle()));
                if opened.over.get() {
                    opened.close(cx);
                }
                build(window, cx)
            },
            finish,
            cx,
        );
        cx.spawn(async move |cx| {
            if let Err(error) = opening.await {
                eprintln!("a drop-down list can't open: {error}");
                cx.update(|cx| failed(cx));
            }
        })
        .detach();
        list
    }

    pub fn window(&self) -> Option<AnyWindowHandle> {
        self.window.get()
    }

    /// Makes the list's `window` as high as its rows now need, if there is room.
    pub fn fit(&self, height: Pixels, window: &mut Window) {
        if let Some(mut spec) = self.spec.get() {
            spec.size.height = spec.size.height.min(height);
            // X11 forgets the size of a window that isn't on the screen yet.
            window.on_next_frame(move |window, _| resize_popup_window(window, &spec));
            window.refresh();
        }
    }

    pub fn close(&self, cx: &mut App) {
        self.over.set(true);
        if let Some(window) = self.window.get() {
            cx.defer(move |cx| {
                let _ = window.update(cx, |_, window, _| window.remove_window());
            });
        }
    }
}

/// The width of the widest of `texts` in the program font.
pub fn widest_text<'a>(
    texts: impl IntoIterator<Item = &'a SharedString>,
    weight: FontWeight,
    window: &Window,
    cx: &App,
) -> Pixels {
    texts
        .into_iter()
        .map(|text| text_width(text, weight, window, cx))
        .fold(px(0.0), Pixels::max)
        .ceil()
}

#[cfg(test)]
mod tests {
    use gpui::{EmptyView, WindowHandle, WindowId, point};

    use super::*;
    use crate::popup_window::popup_window_bounds;

    #[test]
    fn a_list_takes_the_side_of_its_control_with_room_and_stays_on_the_screen() {
        let rect = |x, y, w, h| Bounds::new(point(px(x), px(y)), size(px(w), px(h)));
        let screen = rect(0.0, 0.0, 1000.0, 800.0);
        let host = WindowHandle::<EmptyView>::new(WindowId::from(1)).into();
        let placed = |face_top: f32, window: Option<(f32, f32)>, wanted: (f32, f32)| {
            let place = ListPlace {
                face: rect(10.0, face_top, 120.0, 24.0),
                wanted: size(px(wanted.0), px(wanted.1)),
                height_at_first: px(wanted.1),
                gap: px(2.0),
            };
            let origin = window.map(|(x, y)| point(px(x), px(y)));
            place.on_screen(host, origin, screen)
        };
        for (case, window, wanted, bounds) in [
            (
                "below",
                (100.0, 100.0),
                (300.0, 400.0),
                rect(110.0, 156.0, 300.0, 400.0),
            ),
            (
                "above at the screen's bottom",
                (100.0, 700.0),
                (300.0, 400.0),
                rect(110.0, 328.0, 300.0, 400.0),
            ),
            (
                "cut to the larger side",
                (100.0, 500.0),
                (300.0, 1500.0),
                rect(110.0, 8.0, 300.0, 520.0),
            ),
            (
                "as wide as its control",
                (100.0, 100.0),
                (50.0, 400.0),
                rect(110.0, 156.0, 120.0, 400.0),
            ),
            (
                "moved in from the right",
                (850.0, 100.0),
                (300.0, 400.0),
                rect(692.0, 156.0, 300.0, 400.0),
            ),
            (
                "wider than the screen",
                (100.0, 100.0),
                (2000.0, 400.0),
                rect(8.0, 156.0, 984.0, 400.0),
            ),
        ] {
            assert_eq!(
                popup_window_bounds(&placed(30.0, Some(window), wanted)),
                bounds,
                "{case}"
            );
        }
        let spec = placed(30.0, None, (300.0, 1500.0));
        assert!(
            spec.size.height * 2.0 + px(24.0) < screen.size.height,
            "it fits on one side wherever the compositor put the window"
        );
    }
}
