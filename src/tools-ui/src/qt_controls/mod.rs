use gpui::{
    AnyElement, App, Bounds, Div, ElementId, FontWeight, Hsla, IntoElement, ParentElement as _,
    PathBuilder, Pixels, SharedString, Stateful, Styled as _, Window, accesskit, canvas, div,
    point, prelude::*, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::controls::icon_element;
use hikari_shell::{
    LocaleDirectionExt as _, TypeRole, UiFont, active_theme, colour_to_rgba, program_direction,
};
use hikari_theme::Colour;

pub const CONTROL_HEIGHT: f32 = 24.0;
pub const RADIUS: f32 = 4.0;
pub const POPUP_RADIUS: f32 = 6.0;

pub fn ui_font_family(cx: &App) -> SharedString {
    UiFont::current(cx).family
}

pub fn mono_font_family(cx: &App) -> SharedString {
    UiFont::mono_family(cx)
}

type ToggleHandler = Box<dyn Fn(bool, &mut Window, &mut App) + 'static>;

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

#[derive(IntoElement)]
struct ThemedIcon {
    role: &'static str,
    size: f32,
    ink: Colour,
}

impl RenderOnce for ThemedIcon {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let disabled = self.ink == active_theme(cx).roles.disabled();
        icon_element(self.role, self.size, self.ink, disabled, window, cx)
            .unwrap_or_else(|| div().size(px(self.size)).flex_none().into_any_element())
    }
}

/// qt-final's `Icon`: `ink` with the theme's accent, or all in the disabled colour.
pub fn icon(role: &'static str, size: f32, ink: Colour) -> AnyElement {
    ThemedIcon { role, size, ink }.into_any_element()
}

pub fn label(text: impl Into<SharedString>) -> Div {
    div().whitespace_nowrap().child(text.into())
}

pub fn field_label(text: impl Into<SharedString>, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .w(px(124.0))
        .flex_none()
        .overflow_hidden()
        .text_ellipsis()
        .text_color(colour_to_rgba(roles.text()))
        .whitespace_nowrap()
        .child(text.into())
}

pub fn form_row(label_text: impl Into<SharedString>, field: impl IntoElement, cx: &App) -> Div {
    let dir = program_direction(cx);
    div()
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(12.0))
        .child(field_label(label_text, cx))
        .child(field)
}

pub fn form_row_no_label(field: impl IntoElement, cx: &App) -> Div {
    let dir = program_direction(cx);
    div()
        .flex()
        .flex_row_for(dir)
        .items_center()
        .gap(px(12.0))
        .child(div().w(px(124.0)).flex_none())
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

    pub fn children(mut self, children: impl IntoIterator<Item = impl IntoElement>) -> Self {
        let children = children.into_iter().map(IntoElement::into_any_element);
        self.body.extend(children);
        self
    }

    pub fn render(self, cx: &App) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let dir = program_direction(cx);
        let ink = roles.text().to_hsla();
        let expanded = self.expanded;
        let arrow = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _| {
                let o = bounds.origin;
                let pts: [(f32, f32); 3] = if expanded {
                    [(4.5, 6.5), (8.0, 10.0), (11.5, 6.5)]
                } else if dir.is_rtl() {
                    [(9.5, 4.5), (6.0, 8.0), (9.5, 11.5)]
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
        let collapsible = self.on_toggle.is_some();
        let mut header = div()
            .id(self.id.clone())
            .h(px(20.0))
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(4.0))
            .when(collapsible, |d| {
                d.a11y_checkbox(self.title.clone(), expanded)
                    .cursor_pointer()
                    .hover(|s| s.opacity(0.85))
                    .child(arrow)
            })
            .when(!collapsible, |d| {
                d.role(accesskit::Role::Heading)
                    .aria_label(self.title.clone())
            })
            .child(
                div()
                    .flex_none()
                    .font_weight(FontWeight::BOLD)
                    .text_color(colour_to_rgba(roles.text()))
                    .child(self.title),
            )
            .when(!self.summary.is_empty(), |d| {
                d.child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .ms_for(dir, px(4.0))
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

pub(crate) fn role_px(role: TypeRole, cx: &App) -> Pixels {
    UiFont::current(cx).role_size(role)
}

pub fn text_width(
    text: &SharedString,
    weight: FontWeight,
    window: &mut Window,
    cx: &mut App,
) -> Pixels {
    let size = UiFont::current(cx).size;
    text_width_at(text, weight, size, window, cx)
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
