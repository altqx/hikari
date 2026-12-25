use gpui::{
    App, Bounds, BoxShadow, Div, Font, FontWeight, Hsla, PathBuilder, Pixels, Point, Rgba,
    SharedString, TextRun, Window, div, font, point, prelude::*, px,
};
use hikari_theme::{Colour, ResolvedTheme, UiFont};

use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Qt's program font at the default 10 pt, rounded to a whole pixel like Qt.
pub const BODY_TEXT: f32 = 13.0;
pub const CONTROL_HEIGHT: f32 = 24.0;
pub const RADIUS: f32 = 4.0;
pub const POPUP_RADIUS: f32 = 6.0;
pub const INDICATOR: f32 = 14.0;
pub const LABEL_SPACING: f32 = 6.0;

/// Qt's body text: the program font's size.
pub fn body_text(cx: &App) -> Pixels {
    UiFont::current(cx).size
}

/// Height of one line of control text, Qt's `QFontMetrics::height()`.
pub fn label_height(_window: &Window, cx: &App) -> f32 {
    f32::from(UiFont::label_height(cx))
}

/// How wide `text` is on one line in the program font.
pub fn text_width(text: &SharedString, weight: FontWeight, window: &Window, cx: &App) -> Pixels {
    let ui = UiFont::current(cx);
    // gpui refuses to shape a line with a line break in it.
    let line = SharedString::from(text.replace('\n', " "));
    let run = TextRun {
        len: line.len(),
        font: Font {
            weight,
            ..font(ui.family)
        },
        ..TextRun::default()
    };
    (window.text_system())
        .shape_line(line, ui.size, &[run], None)
        .width()
}

/// `(x, width)` of `count` equal cells across `total`, `spacing` apart, placed the way QtQuick
/// Layouts' `uniformCellWidths` places them: each cell's start and end rounded half up.
pub fn qt_uniform_cells(total: f32, count: usize, spacing: f32) -> Vec<(f32, f32)> {
    if count == 0 {
        return Vec::new();
    }
    let gaps = spacing * (count - 1) as f32;
    let cell = ((total - gaps) / count as f32).max(0.0);
    let round = |v: f32| (v + 0.5).floor();
    (0..count)
        .map(|i| {
            let start = i as f32 * (cell + spacing);
            let x = round(start);
            (x, round(start + cell) - x)
        })
        .collect()
}

/// qt-final `Button`: max(24, label height + 3 + 3).
pub fn button_height(window: &Window, cx: &App) -> f32 {
    CONTROL_HEIGHT.max(label_height(window, cx) + 6.0)
}
pub const ICON: f32 = 16.0;

/// The colours qt-final's `StyleColours` gave every control, read from the active theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ControlColours {
    pub focus: Colour,
    pub control: Colour,
    pub text: Colour,
    pub muted: Colour,
    pub line: Colour,
    pub background: Colour,
    pub panel: Colour,
    pub raised: Colour,
    pub field: Colour,
    pub accent: Colour,
    pub on_accent: Colour,
    pub select: Colour,
    pub hover: Colour,
    pub pressed: Colour,
    pub disabled: Colour,
    pub danger: Colour,
    pub warning: Colour,
    pub high_contrast: bool,
    pub dark: bool,
}

impl ControlColours {
    pub fn from_theme(theme: &ResolvedTheme) -> Self {
        let r = &theme.roles;
        Self {
            focus: r.focus(),
            control: r.control(),
            text: r.text(),
            muted: r.muted(),
            line: r.line(),
            background: r.background(),
            panel: r.panel(),
            raised: r.raised(),
            field: r.field(),
            accent: r.accent(),
            on_accent: r.on_accent(),
            select: r.select(),
            hover: r.hover(),
            pressed: r.pressed(),
            disabled: r.disabled(),
            danger: r.danger(),
            warning: r.warning(),
            high_contrast: theme.theme_type.is_high_contrast(),
            dark: theme.theme_type.is_dark(),
        }
    }

    pub fn active(cx: &App) -> Self {
        Self::from_theme(&active_theme(cx))
    }

    /// The colour Qt's `QPalette::Shadow` held: black on dark panels, the line colour on light ones.
    pub fn shadow(&self) -> Colour {
        if self.dark {
            Colour::from_rgb(0, 0, 0)
        } else {
            self.line
        }
    }

    /// Resting border for text inputs, combo boxes, and spin fields.
    pub fn field_border(&self) -> Colour {
        if self.high_contrast {
            self.control
        } else {
            with_opacity(self.control, 0.45)
        }
    }

    /// Hover border for text inputs, combo boxes, and spin fields.
    pub fn field_border_hover(&self) -> Colour {
        if self.high_contrast {
            self.text
        } else {
            with_opacity(self.control, 0.85)
        }
    }

    /// Disabled border for text inputs, combo boxes, and spin fields.
    pub fn field_border_disabled(&self) -> Colour {
        if self.high_contrast {
            self.disabled
        } else {
            with_opacity(self.disabled, 0.30)
        }
    }
}

pub fn rgba(colour: Colour) -> Rgba {
    colour_to_rgba(colour)
}

pub fn transparent() -> Rgba {
    Rgba {
        r: 0.0,
        g: 0.0,
        b: 0.0,
        a: 0.0,
    }
}

/// `colour` with Qt's `Color.transparent(colour, alpha)` opacity.
pub fn with_opacity(colour: Colour, alpha: f32) -> Colour {
    colour.with_alpha((alpha.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// Paints `overlay` (a translucent state colour) over `base`; a translucent `base` keeps the overlay as is.
pub fn over(overlay: Colour, base: Option<Colour>) -> Colour {
    match base {
        Some(base) if base.a() == 0xFF => overlay.composite(base),
        _ => overlay,
    }
}

/// Qt's `QColor::darker(factor * 100)`: divides the HSV value by `factor`.
pub fn darker(colour: Colour, factor: f32) -> Colour {
    let (r, g, b) = (
        f32::from(colour.r()) / 255.0,
        f32::from(colour.g()) / 255.0,
        f32::from(colour.b()) / 255.0,
    );
    let max = r.max(g).max(b);
    if max <= 0.0 {
        return colour;
    }
    let value = max / factor;
    let scale = value / max;
    let to = |c: f32| (c * scale * 255.0).round().clamp(0.0, 255.0) as u8;
    Colour::from_rgba(to(r), to(g), to(b), colour.a())
}

/// Fusion's `highlightedOutline` for the accent: 25 % darker, or lightness 160 while brighter.
pub(crate) fn highlighted_outline(accent: Colour) -> Colour {
    const LIGHTNESS: f32 = 160.0;
    let dark = darker(accent, 1.25);
    let channels = [dark.r(), dark.g(), dark.b()].map(f32::from);
    let max = channels.into_iter().fold(0.0, f32::max);
    let min = channels.into_iter().fold(255.0, f32::min);
    if max <= LIGHTNESS {
        return dark;
    }
    let saturation = (max - min) / max;
    let reach = (255.0 - LIGHTNESS) * saturation;
    let [r, g, b] = channels.map(|c| {
        let hue = if max > min {
            (c - min) / (max - min)
        } else {
            0.5
        };
        (LIGHTNESS + reach * (2.0 * hue - 1.0)).round() as u8
    });
    Colour::from_rgba(r, g, b, dark.a())
}

/// Fusion's `buttonColor` for a pressed `button`, which its list rows also show while pressed.
pub fn pressed_button_colour(button: Colour) -> Colour {
    let [r, g, b] = [button.r(), button.g(), button.b()].map(i32::from);
    let grey = (r * 11 + g * 16 + b * 5) / 32;
    let lighter = 100 + ((180 - grey) / 6).max(1);
    let lit = darker(button, 100.0 / lighter as f32);
    let max = lit.r().max(lit.g()).max(lit.b());
    let paler = |c: u8| max - (f32::from(max - c) * 0.75).round() as u8;
    darker(
        Colour::from_rgba(paler(lit.r()), paler(lit.g()), paler(lit.b()), button.a()),
        1.1,
    )
}

/// Fusion's `buttonOutline`.
pub(crate) fn button_outline(colours: &ControlColours, highlighted: bool, enabled: bool) -> Colour {
    if !enabled {
        darker(darker(colours.panel, 1.4), 1.0 / 1.15)
    } else if highlighted {
        highlighted_outline(colours.accent)
    } else {
        darker(colours.panel, 1.4)
    }
}

/// Qt's `QColor::lighter(factor * 100)`: multiplies the HSV value by `factor`, and takes what goes
/// over the top off the saturation.
pub fn lighter(colour: Colour, factor: f32) -> Colour {
    let channels = [colour.r(), colour.g(), colour.b()].map(|c| f32::from(c) / 255.0);
    let max = channels.into_iter().fold(0.0, f32::max);
    let min = channels.into_iter().fold(1.0, f32::min);
    if max <= 0.0 {
        return colour;
    }
    let value = max * factor;
    let saturation = ((max - min) / max - (value - 1.0).max(0.0)).max(0.0);
    let [r, g, b] = channels.map(|c| {
        let away = if max > min {
            (max - c) / (max - min)
        } else {
            0.0
        };
        (value.min(1.0) * (1.0 - saturation * away) * 255.0).round() as u8
    });
    Colour::from_rgba(r, g, b, colour.a())
}

/// qt-final's `FocusFrame`: a 1 px outline just outside a control whose own border is `border` wide.
/// Add it as the control's child.
pub fn focus_outline(radius: f32, border: f32, colours: &ControlColours) -> Div {
    let outside = px(-(border + 1.0));
    div()
        .absolute()
        .top(outside)
        .bottom(outside)
        .left(outside)
        .right(outside)
        .rounded(px(if radius > 0.0 { radius + 1.0 } else { 0.0 }))
        .border_1()
        .border_color(rgba(colours.focus))
}

/// The 8-ring soft shadow of qt-final's `PopoverBackground`.
pub fn popover_shadow() -> Vec<BoxShadow> {
    (0..8)
        .map(|index| {
            let strength = 0.12 * ((8 - index) as f32 / 8.0).powi(2);
            BoxShadow {
                color: Hsla::from(rgba(Colour::from_rgba(
                    0,
                    0,
                    0,
                    (strength * 255.0).round() as u8,
                ))),
                offset: point(px(0.0), px(0.0)),
                blur_radius: px(0.0),
                spread_radius: px(index as f32 + 1.0),
                inset: false,
            }
        })
        .collect()
}

/// Fusion's 1 px offset drop shadow behind tool tips and menus.
pub fn offset_shadow(colour: Colour, opacity: f32) -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: Hsla::from(rgba(with_opacity(colour, opacity))),
        offset: point(px(1.0), px(1.0)),
        blur_radius: px(0.0),
        spread_radius: px(0.0),
        inset: false,
    }]
}

fn stroke(window: &mut Window, from: Point<Pixels>, to: Point<Pixels>, width: f32, colour: Rgba) {
    let mut builder = PathBuilder::stroke(px(width));
    builder.move_to(from);
    builder.line_to(to);
    if let Ok(path) = builder.build() {
        window.paint_path(path, colour);
    }
}

/// qt-final's `Chevron`: two 1.5 px strokes meeting in the middle, pointing down unless `up`.
pub fn paint_chevron(window: &mut Window, bounds: Bounds<Pixels>, up: bool, colour: Rgba) {
    let w = f32::from(bounds.size.width);
    let h = f32::from(bounds.size.height);
    let x0 = f32::from(bounds.origin.x);
    let y0 = f32::from(bounds.origin.y);
    let (edge, middle) = if up { (h, 0.0) } else { (0.0, h) };
    let at = |x: f32, y: f32| point(px(x0 + x), px(y0 + y));
    stroke(
        window,
        at(w / 4.0 - h / 2.0, edge),
        at(w / 2.0, middle),
        1.5,
        colour,
    );
    stroke(
        window,
        at(w / 2.0, middle),
        at(3.0 * w / 4.0 + h / 2.0, edge),
        1.5,
        colour,
    );
}

/// The arrow of a list section that folds, in a 12 px square at `origin`.
pub fn paint_fold_arrow(window: &mut Window, origin: Point<Pixels>, folded: bool, colour: Rgba) {
    let at = |x: f32, y: f32| {
        let (x, y) = if folded { (y, 12.0 - x) } else { (x, y) };
        point(origin.x + px(x), origin.y + px(y))
    };
    stroke(window, at(3.0, 4.5), at(6.0, 7.5), 1.25, colour);
    stroke(window, at(6.0, 7.5), at(9.0, 4.5), 1.25, colour);
}

/// qt-final's check box tick, drawn `zoom` times its size in the 14 px indicator at `origin`.
pub fn paint_check_mark(window: &mut Window, origin: Point<Pixels>, zoom: f32, colour: Rgba) {
    let at = |x: f32, y: f32| point(origin.x + px(x * zoom), origin.y + px(y * zoom));
    stroke(window, at(3.16, 6.21), at(6.34, 9.39), 1.6 * zoom, colour);
    stroke(window, at(6.03, 9.86), at(11.17, 3.74), 1.6 * zoom, colour);
}

#[cfg(test)]
mod tests {
    use super::qt_uniform_cells;

    #[test]
    fn uniform_cells_round_half_up_like_qt_layouts() {
        assert_eq!(
            qt_uniform_cells(622.0, 4, 12.0),
            vec![(0.0, 147.0), (159.0, 146.0), (317.0, 147.0), (476.0, 146.0)]
        );
        assert_eq!(
            qt_uniform_cells(100.0, 2, 10.0),
            vec![(0.0, 45.0), (55.0, 45.0)]
        );
        assert!(qt_uniform_cells(100.0, 0, 10.0).is_empty());
    }
}
