use std::rc::Rc;

use gpui::{
    App, Bounds, Context, DispatchPhase, Div, Entity, FocusHandle, Hsla, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, Pixels, Point, Rgba, SharedString, Stateful,
    Window, accesskit, canvas, div, linear_color_stop, linear_gradient, prelude::*, px,
};
use hikari_editor_core::{SAMPLE_GRID_SIZE, TagColour, hsv_to_rgb};

use crate::controls::{ControlColours, focus_ring, rgba, with_tooltip};

pub(crate) const SPECTRUM: f32 = 256.0;
pub(crate) const HUE_WIDTH: f32 = 20.0;
const HUE_STOPS: [(f32, u32); 7] = [
    (0.0, 0xff0000ff),
    (43.0, 0xffff00ff),
    (85.0, 0x00ff00ff),
    (128.0, 0x00ffffff),
    (171.0, 0x0000ffff),
    (213.0, 0xff00ffff),
    (256.0, 0xff0002ff),
];

const SWATCH_COLUMNS: usize = 8;
const SWATCH: f32 = 20.0;
const SWATCH_GAP: f32 = 4.0;
pub(crate) const SWATCH_GRID_WIDTH: f32 =
    SWATCH_COLUMNS as f32 * SWATCH + (SWATCH_COLUMNS - 1) as f32 * SWATCH_GAP;

pub(crate) fn opaque(colour: TagColour) -> Rgba {
    gpui::rgba(u32::from_be_bytes([colour.r, colour.g, colour.b, 0xff]))
}

pub(crate) fn channel_at(offset: Pixels) -> u8 {
    f32::from(offset).floor().clamp(0.0, 255.0) as u8
}

pub(crate) fn step_channel(value: u8, delta: i32) -> u8 {
    (i32::from(value) + delta).clamp(0, 255) as u8
}

/// The channel step an arrow key asks for as (across, down), 16 at a time with Shift.
pub(crate) fn arrow_step(event: &KeyDownEvent) -> Option<(i32, i32)> {
    let step = if event.keystroke.modifiers.shift {
        16
    } else {
        1
    };
    match event.keystroke.key.as_str() {
        "left" => Some((-step, 0)),
        "right" => Some((step, 0)),
        "up" => Some((0, -step)),
        "down" => Some((0, step)),
        _ => None,
    }
}

/// The swatch an arrow key moves to; an arrow that would leave the grid stays put.
pub(crate) fn swatch_after(current: usize, key: &str, count: usize) -> Option<usize> {
    let next = match key {
        "left" => current.checked_sub(1),
        "right" => Some(current + 1),
        "up" => current.checked_sub(SWATCH_COLUMNS),
        "down" => Some(current + SWATCH_COLUMNS),
        _ => return None,
    };
    Some(next.filter(|&next| next < count).unwrap_or(current))
}

#[derive(Default)]
struct Drag {
    bounds: Option<Bounds<Pixels>>,
    pressed: bool,
}

type PickHandler = Rc<dyn Fn(Point<Pixels>, &mut Window, &mut App)>;

/// A slider surface that focuses and picks on press and keeps picking while dragged outside it.
fn drag_area(
    id: &'static str,
    focus: &FocusHandle,
    pick: PickHandler,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let drag: Entity<Drag> = window.use_keyed_state((id, 0usize), cx, |_, _| Drag::default());
    let pick_at = {
        let drag = drag.clone();
        move |position: Point<Pixels>, window: &mut Window, cx: &mut App| {
            if let Some(bounds) = drag.read(cx).bounds {
                pick(position - bounds.origin, window, cx);
            }
        }
    };
    let pressed = drag.read(cx).pressed;
    let recorder = drag.clone();
    let press = drag.clone();
    let press_focus = focus.clone();
    let press_pick = pick_at.clone();
    div()
        .id(id)
        .role(accesskit::Role::Slider)
        .relative()
        .track_focus(focus)
        .child(
            canvas(
                move |bounds, _, cx| recorder.update(cx, |drag, _| drag.bounds = Some(bounds)),
                |_, _, _, _| {},
            )
            .absolute()
            .size_full(),
        )
        .on_mouse_down(
            MouseButton::Left,
            move |event: &MouseDownEvent, window, cx| {
                window.focus(&press_focus, cx);
                window.prevent_default();
                press.update(cx, |drag, _| drag.pressed = true);
                press_pick(event.position, window, cx);
                window.refresh();
            },
        )
        .when(pressed, |area| {
            area.child(
                canvas(
                    |_, _, _| {},
                    move |_, _, window, _| {
                        window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble && event.dragging() {
                                pick_at(event.position, window, cx);
                            }
                        });
                        window.on_mouse_event(move |_: &MouseUpEvent, phase, window, cx| {
                            if phase == DispatchPhase::Bubble {
                                drag.update(cx, |drag, _| drag.pressed = false);
                                window.refresh();
                            }
                        });
                    },
                )
                .absolute()
                .size_0(),
            )
        })
}

fn outline(focused: bool, c: &ControlColours) -> Div {
    div()
        .absolute()
        .top(px(-1.0))
        .bottom(px(-1.0))
        .left(px(-1.0))
        .right(px(-1.0))
        .border_1()
        .border_color(rgba(if focused { c.focus } else { c.line }))
}

fn fade(angle: f32, colour: u32) -> Div {
    let from = Hsla::from(gpui::rgba(colour));
    div().absolute().size_full().bg(linear_gradient(
        angle,
        linear_color_stop(from, 0.0),
        linear_color_stop(from.opacity(0.0), 1.0),
    ))
}

/// Saturation across and value down, for one hue.
pub(crate) fn spectrum(
    (hue, saturation, value): (u8, u8, u8),
    label: SharedString,
    focus: &FocusHandle,
    pick: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let pure = hsv_to_rgb(i32::from(hue), 255, 255);
    let focused = focus.is_focused(window);
    drag_area("colour-spectrum", focus, Rc::new(pick), window, cx)
        .aria_label(label)
        .flex_none()
        .size(px(SPECTRUM))
        .child(
            div()
                .absolute()
                .size_full()
                .bg(opaque(TagColour::rgb(pure.a, pure.b, pure.c))),
        )
        .child(fade(90.0, 0xffffffff))
        .child(fade(180.0, 0x000000ff))
        .child(
            div()
                .absolute()
                .left(px(f32::from(saturation) - 5.0))
                .top(px(f32::from(value) - 5.0))
                .size(px(10.0))
                .rounded(px(5.0))
                .border_1()
                .border_color(gpui::rgba(if value > 127 {
                    0x000000ff
                } else {
                    0xffffffff
                })),
        )
        .child(outline(focused, &c))
}

pub(crate) fn hue_strip(
    hue: u8,
    label: SharedString,
    focus: &FocusHandle,
    pick: impl Fn(Point<Pixels>, &mut Window, &mut App) + 'static,
    window: &mut Window,
    cx: &mut App,
) -> Stateful<Div> {
    let c = ControlColours::active(cx);
    let focused = focus.is_focused(window);
    drag_area("colour-hue", focus, Rc::new(pick), window, cx)
        .aria_label(label)
        .aria_numeric_value(f64::from(hue))
        .aria_min_numeric_value(0.0)
        .aria_max_numeric_value(255.0)
        .flex_none()
        .w(px(HUE_WIDTH))
        .h(px(SPECTRUM))
        .children(HUE_STOPS.windows(2).map(|stops| {
            let ((top, from), (bottom, to)) = (stops[0], stops[1]);
            div()
                .absolute()
                .left_0()
                .w_full()
                .top(px(top))
                .h(px(bottom - top))
                .bg(linear_gradient(
                    180.0,
                    linear_color_stop(gpui::rgba(from), 0.0),
                    linear_color_stop(gpui::rgba(to), 1.0),
                ))
        }))
        .child(
            div()
                .absolute()
                .left_0()
                .w_full()
                .top(px(f32::from(hue) - 1.0))
                .h(px(3.0))
                .border_1()
                .border_color(rgba(c.text)),
        )
        .child(outline(focused, &c))
}

/// One Tab stop of swatches; the arrow keys move `current`.
pub(crate) struct SwatchGrid {
    pub id: &'static str,
    pub label: SharedString,
    pub swatches: Vec<(TagColour, SharedString)>,
    pub current: usize,
    pub focus: FocusHandle,
}

impl SwatchGrid {
    pub fn render<V: 'static>(
        self,
        pick: fn(&mut V, usize, &mut Context<V>),
        go: fn(&mut V, usize, &mut Context<V>),
        window: &Window,
        cx: &mut Context<V>,
    ) -> Stateful<Div> {
        let c = ControlColours::active(cx);
        let count = self.swatches.len();
        let current = self.current;
        let focused = self.focus.is_focused(window);
        let current_name = self
            .swatches
            .get(current)
            .map(|(_, name)| name.clone())
            .unwrap_or_default();
        div()
            .id(self.id)
            .role(accesskit::Role::List)
            .aria_label(self.label)
            .aria_description(current_name)
            .track_focus(&self.focus)
            .on_key_down(cx.listener(move |view, event: &KeyDownEvent, _, cx| {
                match event.keystroke.key.as_str() {
                    "enter" => pick(view, current, cx),
                    "space" => {
                        pick(view, current, cx);
                        cx.stop_propagation();
                    }
                    key => {
                        if let Some(next) = swatch_after(current, key, count) {
                            go(view, next, cx);
                            cx.stop_propagation();
                        }
                    }
                }
            }))
            .flex()
            .flex_row()
            .flex_wrap()
            .gap(px(SWATCH_GAP))
            .w(px(SWATCH_GRID_WIDTH))
            .children(
                self.swatches
                    .into_iter()
                    .enumerate()
                    .map(|(index, (colour, name))| {
                        let at_current = index == current;
                        let cell = div()
                            .id((self.id, index))
                            .role(accesskit::Role::Button)
                            .aria_label(name.clone())
                            .when(at_current, |cell| cell.aria_active_descendant())
                            .flex_none()
                            .size(px(SWATCH))
                            .rounded(px(2.0))
                            .bg(opaque(colour))
                            .border_1()
                            .border_color(rgba(c.line))
                            .when(focused && at_current, |cell| cell.shadow(focus_ring(&c)))
                            .on_mouse_down(MouseButton::Left, |_, window, _| {
                                window.prevent_default()
                            })
                            .on_click(cx.listener(move |view, _, _, cx| pick(view, index, cx)));
                        with_tooltip(cell, Some(name))
                    }),
            )
    }
}

/// The pixels around the pointer, 8 px each; pressing one picks it.
pub(crate) fn screen_pixels<V: 'static>(
    cells: &[TagColour],
    label: SharedString,
    pick: fn(&mut V, usize, &mut Context<V>),
    cx: &mut Context<V>,
) -> Stateful<Div> {
    const MAGNIFICATION: f32 = 8.0;
    let c = ControlColours::active(cx);
    div()
        .id("colour-screen-pixels")
        .role(accesskit::Role::Image)
        .aria_label(label)
        .flex()
        .flex_row()
        .flex_wrap()
        .flex_none()
        .size(px(SAMPLE_GRID_SIZE as f32 * MAGNIFICATION + 2.0))
        .border_1()
        .border_color(rgba(c.line))
        .cursor_crosshair()
        .children(cells.iter().enumerate().map(|(index, &cell)| {
            div()
                .flex_none()
                .size(px(MAGNIFICATION))
                .bg(opaque(cell))
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(move |view, _, window, cx| {
                        window.prevent_default();
                        pick(view, index, cx);
                    }),
                )
        }))
}

#[cfg(test)]
mod tests {
    use super::{channel_at, swatch_after};
    use gpui::px;

    #[test]
    fn arrows_stay_inside_the_swatches_and_drags_inside_the_channel() {
        for (current, key, next) in [
            (0, "left", 0),
            (0, "up", 0),
            (8, "left", 7),
            (7, "right", 8),
            (3, "down", 11),
            (9, "up", 1),
            (11, "right", 11),
            (4, "down", 4),
        ] {
            assert_eq!(
                swatch_after(current, key, 12),
                Some(next),
                "{current} {key}"
            );
        }
        assert_eq!(swatch_after(3, "tab", 12), None);
        assert_eq!(
            [-40.0, 0.9, 127.5, 256.0].map(|x| channel_at(px(x))),
            [0, 0, 127, 255]
        );
    }
}
