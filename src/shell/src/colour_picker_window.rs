use std::rc::Rc;

use gpui::{
    AnyWindowHandle, App, AppContext as _, AvailableSpace, Bounds, Context, Div, Entity,
    FocusHandle, IntoElement, Pixels, Point, Render, RenderOnce, SharedString, Size, Stateful,
    Window, canvas, div, prelude::*, px, size,
};
use hikari_theme::UiFontStyled as _;

use crate::colour_picker_content::{ColourPickerContent, POPOVER_PADDING};
use crate::colour_popover::ColourPopover;
use crate::controls::{ControlColours, Popover, RADIUS, popover_backdrop, popover_panel, rgba};
use crate::popup_window::{PopupSide, PopupWindowSpec, open_popup_window, resize_popup_window};
use crate::shell_windows::adopt_window;

/// Shows the picker beside a host window that is too small for it, and covers the host meanwhile.
#[derive(IntoElement)]
pub(crate) struct ColourPickerOutside {
    pub picker: Entity<ColourPopover>,
}

impl RenderOnce for ColourPickerOutside {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let picker = self.picker;
        let generation = picker.read(cx).generation();
        let kept = picker.clone();
        let backdrop = popover_backdrop(
            ("colour-popover-outside", generation),
            move |cx| keep_from_host(&kept, cx),
            window,
            cx,
        );
        let host = window.window_handle();
        let focused = window.focused(cx);
        let opens = picker.update(cx, |picker, _| picker.start_own_window(host, focused));
        div()
            .child(backdrop)
            .children(opens.then(|| measure_then_open(picker, generation, window, cx)))
    }
}

fn keep_from_host(picker: &Entity<ColourPopover>, cx: &mut App) {
    let Some(popup) = picker.read(cx).own_window() else {
        picker.update(cx, |picker, cx| picker.accept(cx));
        return;
    };
    let picker = picker.clone();
    cx.defer(move |cx| {
        let _ = popup.update(cx, |_, window, cx| ColourPopover::keep(&picker, window, cx));
    });
}

fn panel(
    picker: &Entity<ColourPopover>,
    content: Entity<ColourPickerContent>,
    focus: &FocusHandle,
    cx: &App,
) -> Stateful<Div> {
    let title: SharedString = picker.read(cx).title().clone();
    let (kept, reverted) = (picker.clone(), picker.clone());
    let colours = ControlColours::active(cx);
    popover_panel(
        frame(&colours),
        "colour-popover",
        title,
        focus,
        POPOVER_PADDING,
        Rc::new(move |window, cx| ColourPopover::keep(&kept, window, cx)),
        Rc::new(move |_, cx| reverted.update(cx, |picker, cx| picker.cancel(cx))),
    )
    .child(content)
}

fn frame(colours: &ControlColours) -> Div {
    div()
        .bg(rgba(colours.panel))
        .border_1()
        .border_color(rgba(colours.line))
        .rounded(px(RADIUS))
        .text_color(rgba(colours.text))
}

fn whole_pixels(size: Size<Pixels>) -> Size<Pixels> {
    size.map(|side| side.ceil())
}

fn measure_then_open(
    picker: Entity<ColourPopover>,
    generation: u64,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let content = cx.new(|cx| ColourPickerContent::new(picker.clone(), window, cx));
    let panel = panel(&picker, content, &cx.focus_handle(), cx);
    canvas(
        move |_, window, cx| {
            let mut panel = div().ui_font(cx).child(panel).into_any_element();
            let natural = panel.layout_as_root(
                size(AvailableSpace::MaxContent, AvailableSpace::MaxContent),
                window,
                cx,
            );
            let host = window.bounds();
            let (anchor, side) = match picker.read(cx).anchor() {
                Some(anchor) => (anchor, PopupSide::Below),
                None => (
                    Bounds::new(Point::default(), window.viewport_size()),
                    PopupSide::Centered,
                ),
            };
            let spec = PopupWindowSpec {
                host: window.window_handle(),
                anchor,
                anchor_screen: anchor + host.origin,
                screen: window
                    .display(cx)
                    .map_or(host, |display| display.visible_bounds()),
                size: whole_pixels(natural),
                side,
                gap: px(Popover::GAP),
            };
            cx.defer(move |cx| open(picker, generation, spec, cx));
        },
        |_, _, _, _| {},
    )
    .absolute()
    .size_0()
}

fn open(picker: Entity<ColourPopover>, generation: u64, spec: PopupWindowSpec, cx: &mut App) {
    let shown = picker.clone();
    let closed = picker.downgrade();
    let opening = open_popup_window(
        spec,
        move |window, cx| {
            adopt_window(window, Some(spec.host.window_id()), cx);
            ColourPickerWindow::new(shown, spec, window, cx)
        },
        move |cx| {
            let _ = closed.update(cx, |picker, cx| picker.own_window_closed(generation, cx));
        },
        cx,
    );
    cx.spawn(async move |cx| {
        let popup = opening.await.ok().map(AnyWindowHandle::from);
        picker.update(cx, |picker, cx| {
            picker.own_window_opened(generation, popup, cx);
        });
    })
    .detach();
}

struct ColourPickerWindow {
    picker: Entity<ColourPopover>,
    content: Entity<ColourPickerContent>,
    spec: PopupWindowSpec,
    focus: FocusHandle,
}

impl ColourPickerWindow {
    fn new(
        picker: Entity<ColourPopover>,
        spec: PopupWindowSpec,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        Self {
            content: cx.new(|cx| ColourPickerContent::new(picker.clone(), window, cx)),
            picker,
            spec,
            focus,
        }
    }
}

impl Render for ColourPickerWindow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let spec = self.spec;
        let fit_window = canvas(
            move |bounds, window, _| {
                let natural = whole_pixels(bounds.size);
                if natural != whole_pixels(window.viewport_size()) {
                    window.on_next_frame(move |window, _| {
                        let spec = PopupWindowSpec {
                            size: natural,
                            ..spec
                        };
                        resize_popup_window(window, &spec);
                    });
                }
            },
            |_, _, _, _| {},
        );
        div().size_full().flex().items_start().ui_font(cx).child(
            div()
                .relative()
                .flex_none()
                .child(panel(&self.picker, self.content.clone(), &self.focus, cx))
                .child(fit_window.absolute().inset_0()),
        )
    }
}
