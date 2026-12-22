use std::sync::Arc;

use gpui::{
    AnyElement, App, ClickEvent, Div, ElementId, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, Stateful, StatefulInteractiveElement as _, Styled as _,
    Window, div, px,
};
use hikari_shell::{active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge, ThemeMetrics};

pub(crate) const ICON_PX: f32 = 16.0;

pub(crate) fn icon(
    role: &str,
    size: f32,
    colour: Colour,
    accent: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size), colour, accent, false, window))
        .map_or_else(
            || {
                div()
                    .w(px(size))
                    .h(px(size))
                    .flex_shrink_0()
                    .into_any_element()
            },
            IntoElement::into_any_element,
        )
}

pub(crate) fn themed_icon(
    role: &str,
    size: f32,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let roles = active_theme(cx).roles;
    if enabled {
        icon(role, size, roles.text(), roles.accent(), window, cx)
    } else {
        icon(role, size, roles.disabled(), roles.disabled(), window, cx)
    }
}

type ClickHandler = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// The style `Button` (and `IconTextButton` when `icon` is set): raised fill, control border,
/// accent fill with semibold on-accent text when highlighted.
pub(crate) struct Button {
    id: ElementId,
    label: SharedString,
    icon: Option<&'static str>,
    highlighted: bool,
    enabled: bool,
    on_click: Option<ClickHandler>,
}

impl Button {
    pub(crate) fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            highlighted: false,
            enabled: true,
            on_click: None,
        }
    }

    pub(crate) fn icon(mut self, role: &'static str) -> Self {
        self.icon = Some(role);
        self
    }

    pub(crate) fn highlighted(mut self, on: bool) -> Self {
        self.highlighted = on;
        self
    }

    pub(crate) fn enabled(mut self, on: bool) -> Self {
        self.enabled = on;
        self
    }

    pub(crate) fn on_click(
        mut self,
        f: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.on_click = Some(Box::new(f));
        self
    }

    pub(crate) fn render(mut self, window: &Window, cx: &App) -> Stateful<Div> {
        let icon = self
            .icon
            .take()
            .map(|role| themed_icon(role, ICON_PX, self.enabled, window, cx));
        self.build(icon, cx)
    }

    pub(crate) fn render_without_icon(self, cx: &App) -> Stateful<Div> {
        self.build(None, cx)
    }

    fn build(self, icon: Option<AnyElement>, cx: &App) -> Stateful<Div> {
        let roles = active_theme(cx).roles;
        let (bg, border, ink) = if !self.enabled {
            (None, roles.disabled(), roles.disabled())
        } else if self.highlighted {
            (Some(roles.accent()), roles.accent(), roles.on_accent())
        } else {
            (Some(roles.raised()), roles.control(), roles.text())
        };
        let hover = if self.highlighted {
            roles.text().with_alpha(31)
        } else {
            roles.hover()
        };
        let mut el = div()
            .id(self.id)
            .flex()
            .flex_row()
            .items_center()
            .justify_center()
            .gap(px(4.0))
            .h(px(ThemeMetrics::CONTROL_HEIGHT))
            .min_w(px(80.0))
            .px(px(12.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(colour_to_rgba(ink))
            .flex_shrink_0();
        if let Some(bg) = bg {
            el = el.bg(colour_to_rgba(bg));
        }
        el = el.border_1().border_color(colour_to_rgba(border));
        if self.highlighted && self.enabled {
            el = el.font_weight(FontWeight::SEMIBOLD);
        }
        if let Some(icon) = icon {
            el = el.child(icon);
        }
        el = el.child(div().child(self.label));
        if self.enabled {
            el = el
                .cursor_pointer()
                .hover(move |s| s.bg(colour_to_rgba(blend(bg, hover))));
            if let Some(f) = self.on_click {
                el = el.on_click(move |e, w, cx| f(e, w, cx));
            }
        }
        el
    }
}

fn blend(base: Option<Colour>, overlay: Colour) -> Colour {
    let Some(base) = base else {
        return overlay;
    };
    let a = f32::from(((overlay.0 >> 24) & 0xFF) as u8) / 255.0;
    let mix = |shift: u32| {
        let b = ((base.0 >> shift) & 0xFF) as f32;
        let o = ((overlay.0 >> shift) & 0xFF) as f32;
        ((b * (1.0 - a) + o * a).round() as u32) << shift
    };
    Colour((base.0 & 0xFF00_0000) | mix(16) | mix(8) | mix(0))
}

/// The style `PrimaryButton`: accent fill, demibold on-accent text, min width 80.
pub(crate) fn primary_button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    enabled: bool,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .h(px(ThemeMetrics::CONTROL_HEIGHT))
        .min_w(px(80.0))
        .px(px(12.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .font_weight(FontWeight::SEMIBOLD)
        .flex_shrink_0()
        .child(label.into());
    if enabled {
        let accent = roles.accent();
        el = el
            .bg(colour_to_rgba(accent))
            .text_color(colour_to_rgba(roles.on_accent()))
            .cursor_pointer()
            .hover(move |s| s.bg(colour_to_rgba(darker(accent, 1.1))));
    } else {
        el = el
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .text_color(colour_to_rgba(roles.disabled()));
    }
    el
}

fn darker(c: Colour, factor: f32) -> Colour {
    let ch = |shift: u32| ((((c.0 >> shift) & 0xFF) as f32 / factor).round() as u32) << shift;
    Colour((c.0 & 0xFF00_0000) | ch(16) | ch(8) | ch(0))
}

/// The style `ToolButton` showing only an icon (`IconToolButton`): 24×24, padding 4.
pub(crate) fn icon_tool_button(
    id: impl Into<ElementId>,
    role: &str,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let mut el = div()
        .id(id)
        .flex()
        .items_center()
        .justify_center()
        .size(px(24.0))
        .p(px(4.0))
        .rounded(px(ThemeMetrics::RADIUS))
        .flex_shrink_0()
        .child(themed_icon(role, ICON_PX, enabled, window, cx));
    if enabled {
        let hover = roles.hover();
        el = el
            .cursor_pointer()
            .hover(move |s| s.bg(colour_to_rgba(hover)));
    }
    el
}

/// The style `CheckBox` indicator and label.
pub(crate) fn check_box(
    id: impl Into<ElementId>,
    checked: bool,
    enabled: bool,
    label: Option<SharedString>,
    cx: &App,
) -> Stateful<Div> {
    let roles = active_theme(cx).roles;
    let on = checked && enabled;
    let indicator = div()
        .relative()
        .size(px(14.0))
        .rounded(px(3.0))
        .border_1()
        .flex()
        .items_center()
        .justify_center()
        .bg(colour_to_rgba(if on {
            roles.accent()
        } else {
            roles.field()
        }))
        .border_color(colour_to_rgba(if !enabled {
            roles.disabled()
        } else if checked {
            roles.accent()
        } else {
            roles.control()
        }))
        .children(checked.then(|| {
            check_mark(if enabled {
                roles.on_accent()
            } else {
                roles.disabled()
            })
        }));
    let mut el = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .min_h(px(24.0))
        .flex_shrink_0()
        .child(indicator);
    if let Some(label) = label {
        el = el
            .text_color(colour_to_rgba(if enabled {
                roles.text()
            } else {
                roles.disabled()
            }))
            .child(label);
    }
    if enabled {
        el = el.cursor_pointer();
    }
    el
}

fn check_mark(colour: Colour) -> gpui::Img {
    let svg = format!(
        "<svg xmlns='http://www.w3.org/2000/svg' width='14' height='14' viewBox='0 0 14 14'>\
         <g fill='#{:02x}{:02x}{:02x}'>\
         <rect x='2.5' y='7' width='4.5' height='1.6' transform='rotate(45 4.75 7.8)'/>\
         <rect x='4.6' y='6' width='8' height='1.6' transform='rotate(-50 8.6 6.8)'/>\
         </g></svg>",
        colour.r(),
        colour.g(),
        colour.b()
    );
    gpui::img(Arc::new(gpui::Image::from_bytes(
        gpui::ImageFormat::Svg,
        svg.into_bytes(),
    )))
    .absolute()
    .top(px(-1.0))
    .left(px(-1.0))
    .size(px(14.0))
}

/// A Fusion-style horizontal progress bar.
pub(crate) fn progress_bar(done: usize, total: usize, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    let fraction = (done as f32 / total.max(1) as f32).clamp(0.0, 1.0);
    div()
        .w_full()
        .h(px(22.0))
        .rounded(px(2.0))
        .bg(colour_to_rgba(roles.background()))
        .child(
            div()
                .h_full()
                .w(gpui::relative(fraction))
                .rounded(px(2.0))
                .bg(colour_to_rgba(roles.accent())),
        )
}

/// A `Question` pane: raised fill, warning border, wrapped text over a row of buttons.
pub(crate) fn question(text: SharedString, actions: Vec<AnyElement>, cx: &App) -> Div {
    let roles = active_theme(cx).roles;
    div()
        .w_full()
        .p(px(6.0))
        .bg(colour_to_rgba(roles.raised()))
        .border_1()
        .border_color(colour_to_rgba(roles.warning()))
        .rounded(px(ThemeMetrics::RADIUS))
        .flex()
        .flex_col()
        .gap(px(6.0))
        .child(div().w_full().child(text))
        .child(div().flex().flex_row().gap(px(6.0)).children(actions))
}

pub(crate) fn hairline(cx: &App) -> Div {
    div()
        .w_full()
        .h(px(1.0))
        .flex_shrink_0()
        .bg(colour_to_rgba(active_theme(cx).roles.line()))
}

pub(crate) struct TextTip(pub SharedString);

impl gpui::Render for TextTip {
    fn render(&mut self, _window: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
        let roles = active_theme(cx).roles;
        div()
            .px(px(6.0))
            .py(px(3.0))
            .max_w(px(360.0))
            .bg(colour_to_rgba(roles.raised()))
            .border_1()
            .border_color(colour_to_rgba(roles.line()))
            .rounded(px(ThemeMetrics::RADIUS))
            .text_color(colour_to_rgba(roles.text()))
            .child(self.0.clone())
    }
}

pub(crate) fn tip(text: SharedString) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    move |_window, cx| gpui::AppContext::new(cx, |_| TextTip(text.clone())).into()
}
