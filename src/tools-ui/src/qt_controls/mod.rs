mod combo_box;
mod editable_combo;
mod spin_box;
mod text_field;

pub use combo_box::{ComboBox, ComboBoxEvent};
pub use editable_combo::{EditableComboBox, EditableComboEvent};
pub use spin_box::{SpinBox, SpinBoxEvent};
pub use text_field::{TextField, TextFieldEvent};

use std::collections::HashMap;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, ElementId, FontWeight, Hsla, IntoElement,
    ParentElement as _, PathBuilder, Pixels, Rgba, SharedString, Stateful, Styled as _, Window,
    canvas, div, point, prelude::*, px, svg,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_seams::FontQuery;
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    ServiceRegistryGlobal, SettingsHandle, active_theme, colour_to_rgba,
    empty_state_icon_asset_path,
};
use hikari_theme::{Colour, Roles};

pub const CONTROL_HEIGHT: f32 = 24.0;
pub const RADIUS: f32 = 4.0;
pub const POPUP_RADIUS: f32 = 6.0;
pub const FONT_PX: f32 = 13.0;

#[derive(Default)]
struct ResolvedFamilies(HashMap<String, SharedString>);

impl gpui::Global for ResolvedFamilies {}

const SANS_SUBSTITUTES: [&str; 4] = ["Liberation Sans", "Arial", "DejaVu Sans", "Noto Sans"];
const MONO_SUBSTITUTES: [&str; 4] = [
    "DejaVu Sans Mono",
    "Liberation Mono",
    "Noto Sans Mono",
    "Courier New",
];

fn installed_family(family: &str, cx: &App) -> Option<String> {
    cx.try_global::<ServiceRegistryGlobal>()?
        .font_resolver()
        .resolve(&FontQuery {
            family: family.to_owned(),
            weight: 400,
            italic: false,
        })
        .map(|face| face.family)
}

/// Returns the installed family that stands in for `requested`, or `None` when `requested` is installed.
pub fn substitute_family(requested: &str, cx: &mut App) -> Option<SharedString> {
    let family = resolve_font_family(requested, cx);
    (!family.eq_ignore_ascii_case(requested)).then_some(family)
}

// MUST KILL: GPUI skips fontconfig aliases and the FontResolver seam exact-matches, so substitutes are guessed here
pub fn resolve_font_family(requested: &str, cx: &mut App) -> SharedString {
    if let Some(found) = cx
        .try_global::<ResolvedFamilies>()
        .and_then(|cache| cache.0.get(requested))
    {
        return found.clone();
    }
    let substitutes: &[&str] = if requested.eq_ignore_ascii_case("monospace") {
        &MONO_SUBSTITUTES
    } else {
        &SANS_SUBSTITUTES
    };
    let family: SharedString = std::iter::once(requested)
        .chain(substitutes.iter().copied())
        .find_map(|family| installed_family(family, cx))
        .unwrap_or_else(|| requested.to_owned())
        .into();
    cx.default_global::<ResolvedFamilies>()
        .0
        .insert(requested.to_owned(), family.clone());
    family
}

pub fn ui_font_family(cx: &mut App) -> SharedString {
    let requested = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.read(cx).text(ids::PROGRAM_FONT, WindowId(0)))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "Tahoma".to_owned());
    resolve_font_family(&requested, cx)
}

pub fn mono_font_family(cx: &mut App) -> SharedString {
    resolve_font_family("monospace", cx)
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;
type ToggleHandler = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;
type ActivateHandler = Box<dyn Fn(usize, &mut Window, &mut App) + 'static>;

pub(crate) fn field_border(roles: &Roles, enabled: bool, editing: bool) -> Rgba {
    colour_to_rgba(if !enabled {
        roles.disabled()
    } else if editing {
        roles.accent()
    } else {
        roles.control()
    })
}

fn darker(colour: Colour, factor: f32) -> Rgba {
    let r = f32::from(colour.r()) / factor;
    let g = f32::from(colour.g()) / factor;
    let b = f32::from(colour.b()) / factor;
    Rgba {
        r: r / 255.0,
        g: g / 255.0,
        b: b / 255.0,
        a: f32::from(colour.a()) / 255.0,
    }
}

pub fn chevron(colour: Hsla, width: f32, height: f32, up: bool) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds: Bounds<Pixels>, _, window, _| {
            let o = bounds.origin;
            let (top, bottom) = if up { (height, 0.0) } else { (0.0, height) };
            let mut path = PathBuilder::stroke(px(1.5));
            path.move_to(point(o.x, o.y + px(top)));
            path.line_to(point(o.x + px(width / 2.0), o.y + px(bottom)));
            path.line_to(point(o.x + px(width), o.y + px(top)));
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .w(px(width))
    .h(px(height))
}

pub fn icon(role: &str, size: f32, colour: Rgba) -> AnyElement {
    match empty_state_icon_asset_path(role) {
        Some(path) => svg()
            .path(path)
            .size(px(size))
            .flex_none()
            .text_color(colour)
            .into_any_element(),
        None => div().size(px(size)).flex_none().into_any_element(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ButtonKind {
    Normal,
    Primary,
    Flat,
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    label: SharedString,
    kind: ButtonKind,
    enabled: bool,
    checked: bool,
    icon: Option<&'static str>,
    min_width: f32,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            kind: ButtonKind::Normal,
            enabled: true,
            checked: false,
            icon: None,
            min_width: 80.0,
            on_click: None,
        }
    }

    pub fn primary(mut self) -> Self {
        self.kind = ButtonKind::Primary;
        self
    }

    pub fn flat(mut self) -> Self {
        self.kind = ButtonKind::Flat;
        self.min_width = 0.0;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn checked(mut self, checked: bool) -> Self {
        self.checked = checked;
        self
    }

    pub fn icon(mut self, role: &'static str) -> Self {
        self.icon = Some(role);
        self
    }

    pub fn min_width(mut self, width: f32) -> Self {
        self.min_width = width;
        self
    }

    pub fn on_click(mut self, f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }
}

impl RenderOnce for Button {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let theme = active_theme(cx);
        let roles = theme.roles;
        let dark = theme.theme_type.is_dark();
        let enabled = self.enabled;
        let primary = self.kind == ButtonKind::Primary;
        let (bg, border, fg) = match self.kind {
            ButtonKind::Primary if enabled => (
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.on_accent()),
            ),
            ButtonKind::Primary => (
                gpui::transparent_black().into(),
                colour_to_rgba(roles.line()),
                colour_to_rgba(roles.disabled()),
            ),
            ButtonKind::Normal => (
                if enabled {
                    colour_to_rgba(roles.raised())
                } else {
                    gpui::transparent_black().into()
                },
                colour_to_rgba(if enabled {
                    roles.control()
                } else {
                    roles.disabled()
                }),
                colour_to_rgba(if enabled {
                    roles.text()
                } else {
                    roles.disabled()
                }),
            ),
            ButtonKind::Flat => (
                gpui::transparent_black().into(),
                gpui::transparent_black().into(),
                colour_to_rgba(if enabled {
                    roles.text()
                } else {
                    roles.disabled()
                }),
            ),
        };
        let hover_bg = if primary {
            darker(roles.accent(), if dark { 1.1 } else { 1.15 })
        } else {
            colour_to_rgba(roles.hover())
        };
        let pressed_bg = if primary {
            darker(roles.accent(), if dark { 1.25 } else { 1.35 })
        } else {
            colour_to_rgba(roles.pressed())
        };
        let icon_colour = colour_to_rgba(if enabled {
            roles.accent()
        } else {
            roles.disabled()
        });
        let mut button = div()
            .id(self.id)
            .a11y_button(self.label.clone())
            .h(px(CONTROL_HEIGHT))
            .min_w(px(self.min_width))
            .px(px(12.0))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .rounded(px(RADIUS))
            .border_1()
            .border_color(border)
            .bg(if self.checked { pressed_bg } else { bg })
            .text_color(fg)
            .when(primary, |d| d.font_weight(FontWeight::SEMIBOLD))
            .when(primary && enabled, |d| d.border_0())
            .when_some(self.icon, |d, role| d.child(icon(role, 16.0, icon_colour)))
            .child(div().whitespace_nowrap().child(self.label));
        if enabled {
            button = button
                .cursor_pointer()
                .hover(move |s| s.bg(hover_bg))
                .active(move |s| s.bg(pressed_bg));
            if let Some(on_click) = self.on_click {
                button = button.on_click(on_click);
            }
        }
        button
    }
}

#[derive(IntoElement)]
pub struct CheckBox {
    id: ElementId,
    label: SharedString,
    checked: bool,
    enabled: bool,
    on_toggle: Option<ToggleHandler>,
}

impl CheckBox {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>, checked: bool) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            checked,
            enabled: true,
            on_toggle: None,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(f));
        self
    }
}

impl RenderOnce for CheckBox {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let on = self.checked;
        let enabled = self.enabled;
        let fill = colour_to_rgba(if on && enabled {
            roles.accent()
        } else {
            roles.field()
        });
        let border = colour_to_rgba(if !enabled {
            roles.disabled()
        } else if on {
            roles.accent()
        } else {
            roles.control()
        });
        let ink = if enabled {
            roles.on_accent()
        } else {
            roles.disabled()
        }
        .to_hsla();
        let hover = colour_to_rgba(roles.hover());
        let indicator = div()
            .relative()
            .size(px(14.0))
            .flex_none()
            .rounded(px(3.0))
            .border_1()
            .border_color(border)
            .bg(fill)
            .when(enabled, |d| {
                d.child(
                    div()
                        .absolute()
                        .inset_0()
                        .rounded(px(2.0))
                        .group_hover("qt-check", move |s| s.bg(hover)),
                )
            })
            .when(on, |d| {
                d.child(
                    canvas(
                        |_, _, _| {},
                        move |bounds: Bounds<Pixels>, _, window, _| {
                            let o = bounds.origin;
                            let mut path = PathBuilder::stroke(px(1.6));
                            path.move_to(point(o.x + px(2.6), o.y + px(6.6)));
                            path.line_to(point(o.x + px(5.4), o.y + px(9.6)));
                            path.line_to(point(o.x + px(11.0), o.y + px(3.4)));
                            if let Ok(path) = path.build() {
                                window.paint_path(path, ink);
                            }
                        },
                    )
                    .absolute()
                    .top(px(-1.0))
                    .left(px(-1.0))
                    .size(px(14.0)),
                )
            });
        let label_colour = colour_to_rgba(if enabled {
            roles.text()
        } else {
            roles.disabled()
        });
        let mut row = div()
            .id(self.id)
            .a11y_checkbox(self.label.clone(), on)
            .h(px(CONTROL_HEIGHT))
            .px(px(6.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .text_color(label_colour)
            .child(indicator)
            .when(!self.label.is_empty(), |d| {
                d.child(div().whitespace_nowrap().child(self.label.clone()))
            });
        if enabled {
            row = row.group("qt-check").cursor_pointer();
            if let Some(on_toggle) = self.on_toggle {
                row = row.on_click(move |_, window, cx| on_toggle(!on, window, cx));
            }
        }
        row
    }
}

pub fn label(text: impl Into<SharedString>) -> Div {
    div().whitespace_nowrap().child(text.into())
}

pub fn field_label(text: impl Into<SharedString>, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .w(px(104.0))
        .flex_none()
        .text_color(colour_to_rgba(roles.text()))
        .whitespace_nowrap()
        .child(text.into())
}

pub fn form_row(label_text: impl Into<SharedString>, field: impl IntoElement, cx: &App) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(field_label(label_text, cx))
        .child(field)
}

pub fn form_row_no_label(field: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(12.0))
        .child(div().w(px(104.0)).flex_none())
        .child(field)
}

pub fn rule(cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .h(px(1.0))
        .w_full()
        .flex_none()
        .bg(colour_to_rgba(roles.line()))
}

pub struct FormSection {
    id: ElementId,
    title: SharedString,
    summary: String,
    expanded: bool,
    ruled: bool,
    on_toggle: Option<ToggleHandler>,
    body: Vec<AnyElement>,
}

impl FormSection {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            summary: String::new(),
            expanded: true,
            ruled: true,
            on_toggle: None,
            body: Vec::new(),
        }
    }

    pub fn expanded(mut self, expanded: bool) -> Self {
        self.expanded = expanded;
        self
    }

    pub fn summary(mut self, summary: String) -> Self {
        self.summary = summary;
        self
    }

    pub fn unruled(mut self) -> Self {
        self.ruled = false;
        self
    }

    pub fn on_toggle(mut self, f: impl Fn(bool, &mut Window, &mut App) + 'static) -> Self {
        self.on_toggle = Some(Box::new(f));
        self
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.body.push(child.into_any_element());
        self
    }

    pub fn render(self, cx: &App) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let ink = roles.text().to_hsla();
        let expanded = self.expanded;
        let arrow = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _| {
                let o = bounds.origin;
                let pts: [(f32, f32); 3] = if expanded {
                    [(4.5, 6.5), (8.0, 10.0), (11.5, 6.5)]
                } else {
                    [(6.5, 4.5), (10.0, 8.0), (6.5, 11.5)]
                };
                let mut path = PathBuilder::stroke(px(1.2));
                path.move_to(point(o.x + px(pts[0].0), o.y + px(pts[0].1)));
                path.line_to(point(o.x + px(pts[1].0), o.y + px(pts[1].1)));
                path.line_to(point(o.x + px(pts[2].0), o.y + px(pts[2].1)));
                if let Ok(path) = path.build() {
                    window.paint_path(path, ink);
                }
            },
        )
        .size(px(16.0))
        .flex_none();
        let mut header = div()
            .id(self.id.clone())
            .a11y_checkbox(self.title.clone(), expanded)
            .h(px(20.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(4.0))
            .cursor_pointer()
            .child(arrow)
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_color(colour_to_rgba(roles.text()))
                    .child(self.title),
            )
            .when(!self.summary.is_empty(), |d| {
                d.child(
                    div()
                        .ml(px(4.0))
                        .text_color(colour_to_rgba(roles.muted()))
                        .whitespace_nowrap()
                        .child(self.summary.clone()),
                )
            });
        if let Some(on_toggle) = self.on_toggle {
            header = header.on_click(move |_, window, cx| on_toggle(!expanded, window, cx));
        }
        let mut column = div()
            .id(ElementId::Name(SharedString::from(format!(
                "{}-section",
                self.id
            ))))
            .flex()
            .flex_col()
            .w_full()
            .gap(px(8.0));
        if self.ruled {
            column = column.child(rule(cx).mb(px(4.0)));
        }
        column = column.child(header);
        if expanded {
            column = column.child(
                div()
                    .flex()
                    .flex_col()
                    .w_full()
                    .gap(px(6.0))
                    .children(self.body),
            );
        }
        column
    }
}

#[derive(IntoElement)]
pub struct SegmentedButtons {
    id: ElementId,
    choices: Vec<SharedString>,
    current: usize,
    enabled: bool,
    fill: bool,
    on_activate: Option<ActivateHandler>,
}

impl SegmentedButtons {
    pub fn new(id: impl Into<ElementId>, choices: Vec<SharedString>, current: usize) -> Self {
        Self {
            id: id.into(),
            choices,
            current,
            enabled: true,
            fill: false,
            on_activate: None,
        }
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn fill_width(mut self) -> Self {
        self.fill = true;
        self
    }

    pub fn on_activate(mut self, f: impl Fn(usize, &mut Window, &mut App) + 'static) -> Self {
        self.on_activate = Some(Box::new(f));
        self
    }
}

pub fn text_width(
    text: &SharedString,
    weight: FontWeight,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    text_width_at(text, weight, px(FONT_PX), window, cx)
}

pub fn text_width_at(
    text: &SharedString,
    weight: FontWeight,
    size: Pixels,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    let run = gpui::TextRun {
        len: text.len(),
        font: gpui::Font {
            family: ui_font_family(cx),
            weight,
            ..gpui::font("")
        },
        color: Hsla::default(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window
        .text_system()
        .shape_line(text.clone(), size, &[run], None)
        .width
}

impl RenderOnce for SegmentedButtons {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        let enabled = self.enabled;
        let divider = colour_to_rgba(if enabled {
            roles.control()
        } else {
            roles.line()
        });
        let widest = self
            .choices
            .iter()
            .map(|c| {
                text_width(c, FontWeight::NORMAL, window, cx).max(text_width(
                    c,
                    FontWeight::SEMIBOLD,
                    window,
                    cx,
                ))
            })
            .fold(px(0.0), Pixels::max)
            .ceil()
            + px(20.0);
        let count = self.choices.len();
        let select = colour_to_rgba(roles.select());
        let accent = colour_to_rgba(roles.accent());
        let hover = colour_to_rgba(roles.raised().with_alpha(153));
        let pressed = colour_to_rgba(roles.raised());
        let text = colour_to_rgba(if enabled {
            roles.text()
        } else {
            roles.disabled()
        });
        let on_activate = self.on_activate.map(std::rc::Rc::new);
        let current = self.current;
        let cells = self.choices.into_iter().enumerate().map(|(i, choice)| {
            let checked = i == current;
            let corner = px(RADIUS - 1.0);
            let mut cell = div()
                .id(i)
                .role(gpui::accesskit::Role::RadioButton)
                .aria_label(choice.clone())
                .relative()
                .flex_1()
                .flex_basis(px(0.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .whitespace_nowrap()
                .text_color(text)
                .when(i == 0, |d| d.rounded_l(corner))
                .when(i + 1 == count, |d| d.rounded_r(corner))
                .when(checked, |d| d.bg(select).font_weight(FontWeight::SEMIBOLD))
                .when(i > 0, |d| d.border_l_1().border_color(divider))
                .when(checked, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left_0()
                            .right_0()
                            .bottom_0()
                            .h(px(2.0))
                            .bg(accent),
                    )
                })
                .child(choice);
            if enabled && !checked {
                cell = cell
                    .cursor_pointer()
                    .hover(move |s| s.bg(hover))
                    .active(move |s| s.bg(pressed));
                if let Some(cb) = on_activate.clone() {
                    cell = cell.on_click(move |_, window, cx| cb(i, window, cx));
                }
            }
            cell
        });
        div()
            .id(self.id)
            .role(gpui::accesskit::Role::RadioGroup)
            .h(px(CONTROL_HEIGHT))
            .when(self.fill, |d| {
                d.w_full().min_w(widest * count as f32 + px(2.0))
            })
            .when(!self.fill, |d| d.w(widest * count as f32 + px(2.0)))
            .flex_none()
            .flex()
            .flex_row()
            .rounded(px(RADIUS))
            .border_1()
            .border_color(divider)
            .overflow_hidden()
            .children(cells)
    }
}
