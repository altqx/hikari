use std::time::Duration;

use gpui::{
    Animation, AnimationExt as _, AnyElement, App, Div, ElementId, SharedString, Window, div,
    ease_in_out, prelude::*, px,
};
use hikari_theme::Colour;

use super::style::{ControlColours, focus_outline, over, rgba, with_opacity};

pub(super) const SWITCH_HEIGHT: f32 = 20.0;
const TRACK_WIDTH: f32 = 36.0;
const THUMB_SIZE: f32 = 14.0;
const THUMB_INSET: f32 = (SWITCH_HEIGHT - THUMB_SIZE) / 2.0;
const BORDER_WIDTH: f32 = 1.5;
const MOVE: Duration = Duration::from_millis(120);

fn lerp_colour(from: Colour, to: Colour, t: f32) -> Colour {
    let t = t.clamp(0.0, 1.0);
    let mix = |a: u8, b: u8| {
        let v = f32::from(a) + (f32::from(b) - f32::from(a)) * t;
        v.round().clamp(0.0, 255.0) as u8
    };
    Colour::from_rgba(
        mix(from.r(), to.r()),
        mix(from.g(), to.g()),
        mix(from.b(), to.b()),
        mix(from.a(), to.a()),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct SwitchPalette {
    track: Colour,
    track_hover: Colour,
    track_active: Colour,
    border: Colour,
    border_hover: Colour,
    thumb: Colour,
    thumb_hover: Colour,
}

fn switch_palette(
    c: &ControlColours,
    progress: f32,
    enabled: bool,
    window_active: bool,
    held: bool,
) -> SwitchPalette {
    let accent = if window_active || c.high_contrast {
        c.accent
    } else {
        with_opacity(c.accent, 0.72).composite(c.panel)
    };
    let (on_track, off_border, on_border, off_thumb, on_thumb) = if enabled {
        (accent, c.control, accent, c.muted, c.on_accent)
    } else {
        (c.disabled, c.disabled, c.disabled, c.disabled, c.field)
    };
    let track_base = lerp_colour(c.field, on_track, progress);
    let border = lerp_colour(off_border, on_border, progress);
    let thumb = lerp_colour(off_thumb, on_thumb, progress);
    let track_hover = over(c.hover, Some(track_base));
    let track_active = over(c.pressed, Some(track_base));
    SwitchPalette {
        track: if enabled && held {
            track_active
        } else {
            track_base
        },
        track_hover,
        track_active,
        border,
        border_hover: lerp_colour(c.text, accent, progress),
        thumb,
        thumb_hover: lerp_colour(c.text, c.on_accent, progress),
    }
}

fn thumb_left(progress: f32, mirrored: bool) -> f32 {
    let progress = progress.clamp(0.0, 1.0);
    let across = if mirrored { 1.0 - progress } else { progress };
    THUMB_INSET + across * (TRACK_WIDTH - THUMB_SIZE - 2.0 * THUMB_INSET)
}

struct Turn {
    on: bool,
    count: usize,
}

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
            .w(px(TRACK_WIDTH))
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
        let progress = if self.on { done } else { 1.0 - done };
        let palette = switch_palette(c, progress, self.enabled, window_active, self.held);
        let left = thumb_left(progress, self.mirrored);

        let mut pill = div()
            .id("switch-track")
            .absolute()
            .inset_0()
            .rounded_full()
            .border(px(BORDER_WIDTH))
            .bg(rgba(palette.track))
            .border_color(rgba(palette.border));

        let mut thumb = div()
            .id("switch-handle")
            .absolute()
            .top(px(THUMB_INSET))
            .left(px(left))
            .size(px(THUMB_SIZE))
            .rounded_full()
            .bg(rgba(palette.thumb));

        if self.enabled {
            let track_hover = rgba(palette.track_hover);
            let border_hover = rgba(palette.border_hover);
            let track_active = rgba(palette.track_active);
            let thumb_hover = rgba(palette.thumb_hover);
            pill = pill
                .group_hover(self.group.clone(), move |s| {
                    s.bg(track_hover).border_color(border_hover)
                })
                .group_active(self.group.clone(), move |s| s.bg(track_active));
            thumb = thumb.group_hover(self.group.clone(), move |s| s.bg(thumb_hover));
        }

        track
            .when(!self.enabled && !c.high_contrast, |el| el.opacity(0.6))
            .child(pill)
            .child(thumb)
            .when(self.focused, |el| {
                el.child(focus_outline(SWITCH_HEIGHT / 2.0, 1.0, c))
            })
    }
}

#[cfg(test)]
mod tests {
    use hikari_theme::{BuiltinTheme, ColourTheme, ThemePicks, resolve};

    use super::*;

    fn relative_luminance(c: Colour) -> f32 {
        let linear = |v: u8| {
            let s = f32::from(v) / 255.0;
            if s <= 0.03928 {
                s / 12.92
            } else {
                ((s + 0.055) / 1.055).powf(2.4)
            }
        };
        0.2126 * linear(c.r()) + 0.7152 * linear(c.g()) + 0.0722 * linear(c.b())
    }

    fn contrast_ratio(a: Colour, b: Colour) -> f32 {
        let (l1, l2) = (relative_luminance(a), relative_luminance(b));
        let (hi, lo) = if l1 >= l2 { (l1, l2) } else { (l2, l1) };
        (hi + 0.05) / (lo + 0.05)
    }

    #[test]
    fn pill_switch_states_have_distinct_contrast_and_rtl_geometry() {
        for builtin in BuiltinTheme::ALL {
            let theme = resolve(&ColourTheme::from(builtin).file, &ThemePicks::default());
            let c = ControlColours::from_theme(&theme);
            let off = switch_palette(&c, 0.0, true, true, false);
            let on = switch_palette(&c, 1.0, true, true, false);
            assert_ne!(
                off.track, on.track,
                "{builtin:?} track must differ ON vs OFF"
            );
            assert_eq!(on.track, c.accent, "{builtin:?} ON track uses solid accent");
            assert_eq!(on.thumb, c.on_accent, "{builtin:?} ON thumb uses on_accent");
            assert!(
                contrast_ratio(on.track, on.thumb) >= 4.5,
                "{builtin:?} ON thumb/track contrast too low"
            );
            assert!(
                contrast_ratio(off.track, off.thumb) >= 3.0,
                "{builtin:?} OFF thumb/track contrast too low"
            );
            assert!(
                contrast_ratio(off.track, off.border) >= 3.0,
                "{builtin:?} OFF border/track contrast too low"
            );
        }

        let left_off = thumb_left(0.0, false);
        let left_on = thumb_left(1.0, false);
        assert_eq!(left_off, THUMB_INSET);
        assert_eq!(left_on, TRACK_WIDTH - THUMB_INSET - THUMB_SIZE);
        assert_eq!(thumb_left(0.0, true), left_on);
        assert_eq!(thumb_left(1.0, true), left_off);
    }
}
