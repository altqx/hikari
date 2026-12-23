use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Background, Div, ElementId, SharedString,
    Window, div, ease_in_out, linear_color_stop, linear_gradient, prelude::*, px,
};
use hikari_theme::Colour;

use super::style::{ControlColours, darker, rgba, transparent, with_opacity};

pub(super) const SWITCH_HEIGHT: f32 = 16.0;
const TRACK: f32 = 40.0;
const HANDLE: f32 = 20.0;
const MOVE: Duration = Duration::from_millis(100);
const FADE: Duration = Duration::from_millis(80);

/// A colour's HSV saturation and value, and how far each channel lies below the brightest one.
struct Tint {
    below: [f32; 3],
    saturation: f32,
    value: f32,
}

impl Tint {
    fn of(colour: Colour) -> Self {
        let channels = [colour.r(), colour.g(), colour.b()].map(|c| f32::from(c) / 255.0);
        let value = channels.into_iter().fold(0.0, f32::max);
        let spread = value - channels.into_iter().fold(1.0, f32::min);
        Self {
            below: channels.map(|c| {
                if spread > 0.0 {
                    (value - c) / spread
                } else {
                    0.0
                }
            }),
            saturation: if value > 0.0 { spread / value } else { 0.0 },
            value,
        }
    }

    fn colour(&self) -> Colour {
        self.between(self.value, self.value * (1.0 - self.saturation))
    }

    fn between(&self, brightest: f32, darkest: f32) -> Colour {
        let [r, g, b] = self.below.map(|below| {
            let channel = brightest - (brightest - darkest) * below;
            (channel.clamp(0.0, 1.0) * 255.0).round() as u8
        });
        Colour::from_rgb(r, g, b)
    }
}

/// Qt's `QColor::lighter(factor * 100)`: value past the maximum takes from the saturation.
fn lighter(colour: Colour, factor: f32) -> Colour {
    let mut tint = Tint::of(colour);
    let value = tint.value * factor;
    tint.saturation = (tint.saturation - (value - 1.0).max(0.0)).max(0.0);
    tint.value = value.min(1.0);
    tint.colour()
}

fn luma(colour: Colour) -> i32 {
    (i32::from(colour.r()) * 11 + i32::from(colour.g()) * 16 + i32::from(colour.b()) * 5) / 32
}

/// Fusion's `highlightedOutline`.
fn focused_outline(accent: Colour) -> Colour {
    const LIGHTNESS: f32 = 160.0 / 255.0;
    let outline = darker(accent, 1.25);
    let tint = Tint::of(outline);
    if tint.value <= LIGHTNESS {
        return outline;
    }
    let reach = (1.0 - LIGHTNESS) * tint.saturation;
    tint.between(LIGHTNESS + reach, LIGHTNESS - reach)
}

/// Fusion's `buttonColor`.
fn button(c: &ControlColours, focused: bool, hovered: bool, pressed: bool) -> Colour {
    let brighter = ((180 - luma(c.raised)) / 6).max(1);
    let mut tint = Tint::of(lighter(c.raised, 1.0 + brighter as f32 / 100.0));
    tint.saturation *= 0.75;
    let mut colour = tint.colour();
    if focused {
        colour = with_opacity(colour, 0.9).composite(lighter(focused_outline(c.accent), 1.3));
    }
    if !hovered {
        colour = darker(colour, 1.04);
    }
    if pressed {
        colour = darker(colour, 1.1);
    }
    colour
}

fn downwards(top: Colour, bottom: Colour) -> Background {
    linear_gradient(
        180.0,
        linear_color_stop(rgba(top), 0.0),
        linear_color_stop(rgba(bottom), 1.0),
    )
}

fn handle_face(c: &ControlColours, focused: bool, hovered: bool, pressed: bool) -> Background {
    let base = button(c, focused, hovered, pressed);
    downwards(lighter(base, 1.24), lighter(base, 1.02))
}

fn layer(left: f32, width: f32) -> Div {
    div()
        .absolute()
        .top_0()
        .left(px(left))
        .w(px(width))
        .h(px(SWITCH_HEIGHT))
        .rounded(px(2.0))
        .border_1()
}

struct Turn {
    on: bool,
    count: usize,
}

/// Fusion's `SwitchIndicator`, which qt-final's `Switch` kept.
#[derive(Clone)]
pub(super) struct SwitchIndicator {
    pub on: bool,
    pub enabled: bool,
    pub focused: bool,
    pub held: bool,
    pub mirrored: bool,
    pub group: SharedString,
}

impl SwitchIndicator {
    pub fn render(self, id: &ElementId, window: &mut Window, cx: &mut App) -> AnyElement {
        let on = self.on;
        let turn =
            window.use_keyed_state(ElementId::from((id.clone(), "turn")), cx, move |_, _| {
                Turn { on, count: 0 }
            });
        let count = turn.update(cx, |turn, _| {
            if turn.on != on {
                turn.on = on;
                turn.count += 1;
            }
            turn.count
        });
        let colours = ControlColours::active(cx);
        let window_active = window.is_window_active();
        let track = div()
            .relative()
            .flex_none()
            .w(px(TRACK))
            .h(px(SWITCH_HEIGHT));
        if count == 0 {
            return self
                .paint(track, 1.0, &colours, window_active)
                .into_any_element();
        }
        track
            .with_animation(
                ("turn", count),
                Animation::new(MOVE).with_easing(ease_in_out),
                move |track, done| self.paint(track, done, &colours, window_active),
            )
            .into_any_element()
    }

    fn paint(&self, track: Div, done: f32, c: &ControlColours, window_active: bool) -> Div {
        let outline = darker(c.panel, 1.4);
        let focus = focused_outline(c.accent);
        let mut groove = Tint::of(button(c, false, false, false));
        groove.value *= 0.9;
        let groove = groove.colour();

        let shown = (done * MOVE.as_secs_f32() / FADE.as_secs_f32()).min(1.0);
        let (moved, shown) = if self.on {
            (done, shown)
        } else {
            (1.0 - done, 1.0 - shown)
        };
        let across = if self.mirrored { 1.0 - moved } else { moved };
        let handle_left = across * (TRACK - HANDLE);
        let (fill_left, fill_width) = if self.mirrored {
            (handle_left, TRACK - handle_left)
        } else {
            (0.0, handle_left + HANDLE)
        };
        let fill = |colour| with_opacity(colour, if window_active { 1.0 } else { 0.5 });

        let mut handle = layer(handle_left, HANDLE)
            .bg(handle_face(c, self.focused, false, self.held))
            .border_color(rgba(if self.focused { focus } else { outline }))
            .child(
                div()
                    .absolute()
                    .inset_0()
                    .rounded(px(2.0))
                    .border_1()
                    .border_color(rgba(Colour::from_rgba(255, 255, 255, 30))),
            );
        if self.enabled {
            let hovered = handle_face(c, self.focused, true, self.held);
            let pressed = handle_face(c, self.focused, true, true);
            handle = handle
                .group_hover(self.group.clone(), move |s| s.bg(hovered))
                .group_active(self.group.clone(), move |s| s.bg(pressed));
        }
        track
            .child(
                layer(0.0, TRACK)
                    .bg(downwards(darker(groove, 1.1), lighter(groove, 1.1)))
                    .border_color(rgba(outline)),
            )
            .child(
                layer(fill_left, fill_width)
                    .bg(downwards(fill(c.accent), fill(lighter(c.accent, 1.2))))
                    .border_color(if self.enabled {
                        rgba(darker(focus, 1.1))
                    } else {
                        transparent()
                    })
                    .opacity(shown),
            )
            .child(handle)
    }
}
