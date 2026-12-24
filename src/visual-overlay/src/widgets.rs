use std::cell::Cell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, AnyView, App, AppContext as _, Bounds, Context, Div, ElementId, EntityId,
    ImageSource, IntoElement, Pixels, Point, Render, RenderImage, Rgba, SharedString, Stateful,
    Subscription, Window, canvas, div, img, point, prelude::*, px,
};
use hikari_shell::{
    ContextMenuEvent, ContextMenuSpec, LayoutDirection, LocaleDirectionExt as _, active_theme,
    colour_to_rgba, context_menu_for, program_direction, show_context_menu, type_role_size,
};
use hikari_theme::{Colour, IconBridge, Roles, ThemeMetrics};

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub panel: Rgba,
    pub raised: Rgba,
    pub field: Rgba,
    pub text: Rgba,
    pub muted: Rgba,
    pub line: Rgba,
    pub control: Rgba,
    pub disabled: Rgba,
    pub accent: Rgba,
    pub on_accent: Rgba,
    pub select: Rgba,
    pub hover: Rgba,
    pub pressed: Rgba,
    pub danger: Rgba,
    pub high_contrast: bool,
    pub roles: Roles,
    pub dir: LayoutDirection,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let theme = active_theme(cx);
        let r = theme.roles;
        Self {
            panel: colour_to_rgba(r.panel()),
            raised: colour_to_rgba(r.raised()),
            field: colour_to_rgba(r.field()),
            text: colour_to_rgba(r.text()),
            muted: colour_to_rgba(r.muted()),
            line: colour_to_rgba(r.line()),
            control: colour_to_rgba(r.control()),
            disabled: colour_to_rgba(r.disabled()),
            accent: colour_to_rgba(r.accent()),
            on_accent: colour_to_rgba(r.on_accent()),
            select: colour_to_rgba(r.select()),
            hover: colour_to_rgba(r.hover()),
            pressed: colour_to_rgba(r.pressed()),
            danger: colour_to_rgba(r.danger()),
            high_contrast: theme.theme_type.is_high_contrast(),
            roles: r,
            dir: program_direction(cx),
        }
    }
}

pub(crate) fn row(gap: f32, dir: LayoutDirection) -> Div {
    div().flex().flex_row_for(dir).items_center().gap(px(gap))
}

/// Children keep their own width and stand where a line starts.
pub(crate) fn column(gap: f32, dir: LayoutDirection) -> Div {
    let column = div().flex().flex_col().gap(px(gap)).text_align_for(dir);
    match dir {
        LayoutDirection::Ltr => column.items_start(),
        LayoutDirection::Rtl => column.items_end(),
    }
}

pub(crate) struct Tip {
    text: SharedString,
}

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let mut body = div()
            .max_w(px(420.0))
            .px(px(6.0))
            .py(px(4.0))
            .rounded(px(ThemeMetrics::RADIUS))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .text_color(p.text)
            .text_size(type_role_size(12.0, cx))
            .flex()
            .flex_col()
            .child(hikari_shell::cuts_into_web_views());
        for line in self.text.split('\n') {
            body = body.child(SharedString::from(line.to_owned()));
        }
        body
    }
}

pub(crate) fn tip_builder(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();
    move |_window, cx| {
        let text = text.clone();
        cx.new(|_| Tip { text }).into()
    }
}

pub(crate) fn icon(
    role: &str,
    size: f32,
    tint: Colour,
    window: &Window,
    cx: &App,
) -> Option<AnyElement> {
    if role.is_empty() {
        return None;
    }
    let bridge = IconBridge::try_global(cx)?;
    let accent = active_theme(cx).roles.accent();
    bridge
        .icon_element(
            role,
            px(size),
            tint,
            accent,
            program_direction(cx).is_rtl(),
            window,
        )
        .map(IntoElement::into_any_element)
}

pub(crate) fn tool_button(
    id: impl Into<ElementId>,
    role: &str,
    size: f32,
    checked: bool,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    let tint = if enabled {
        p.roles.text()
    } else {
        p.roles.disabled()
    };
    let mut button = div()
        .id(id)
        .flex_shrink_0()
        .w(px(size))
        .h(px(size))
        .rounded(px(ThemeMetrics::RADIUS))
        .flex()
        .items_center()
        .justify_center();
    if checked && enabled {
        button = button.bg(p.select);
        if p.high_contrast {
            button = button.border_1().border_color(p.accent);
        }
    }
    if enabled {
        let tinted = |tint: Colour| {
            colour_to_rgba(if checked {
                tint.composite(p.roles.select())
            } else {
                tint
            })
        };
        let hover = tinted(p.roles.hover());
        let pressed = tinted(p.roles.pressed());
        button = button
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(pressed));
    }
    if let Some(el) = icon(role, 16.0, tint, window, cx) {
        button = button.child(el);
    }
    button
}

pub(crate) fn separator(p: &Palette) -> Div {
    div()
        .w(px(1.0))
        .h(px(18.0))
        .ms_for(p.dir.flipped(), px(3.0))
        .bg(p.line)
        .flex_shrink_0()
}

pub(crate) type BoundsCell = Rc<Cell<Bounds<Pixels>>>;

pub(crate) fn bounds_probe(cell: BoundsCell, notify: Option<EntityId>) -> impl IntoElement {
    canvas(
        move |bounds, window, _cx| {
            let before = cell.get();
            cell.set(bounds);
            let moved = (f32::from(before.size.width) - f32::from(bounds.size.width)).abs() > 0.5
                || (f32::from(before.size.height) - f32::from(bounds.size.height)).abs() > 0.5;
            if let Some(entity) = notify
                && moved
            {
                window.on_next_frame(move |_, cx| cx.notify(entity));
            }
        },
        |_, _, _, _| {},
    )
    .absolute()
    .top_0()
    .left_0()
    .size_full()
}

pub(crate) fn fit(b: Bounds<Pixels>, width: i32, height: i32) -> (f32, f32, f32) {
    let ix = f32::from(b.origin.x) + 1.0;
    let iy = f32::from(b.origin.y) + 1.0;
    let iw = (f32::from(b.size.width) - 2.0).max(1.0);
    let ih = (f32::from(b.size.height) - 2.0).max(1.0);
    let zoom = (iw / width.max(1) as f32).min(ih / height.max(1) as f32);
    let left = ix + (iw - width as f32 * zoom) / 2.0;
    let top = iy + (ih - height as f32 * zoom) / 2.0;
    (zoom, left, top)
}

pub(crate) fn fitted_picture(
    image: &Arc<RenderImage>,
    b: Bounds<Pixels>,
    width: i32,
    height: i32,
) -> impl IntoElement + use<> {
    let (zoom, left, top) = fit(b, width, height);
    img(ImageSource::Render(image.clone()))
        .absolute()
        .left(px(left) - b.origin.x)
        .top(px(top) - b.origin.y)
        .w(px(width as f32 * zoom))
        .h(px(height as f32 * zoom))
}

/// A button that opens the window's shared menu; pressing it again closes the menu.
#[derive(Default)]
pub(crate) struct MenuButton {
    open: Option<Subscription>,
    pressed_while_open: bool,
}

impl MenuButton {
    pub(crate) fn is_open(&self) -> bool {
        self.open.is_some()
    }

    pub(crate) fn press(&mut self) {
        self.pressed_while_open = self.is_open();
    }
}

pub(crate) fn click_menu_button<T: 'static>(
    view: &mut T,
    button: fn(&mut T) -> &mut MenuButton,
    spec: ContextMenuSpec,
    window: &mut Window,
    cx: &mut Context<T>,
) {
    if std::mem::take(&mut button(view).pressed_while_open) {
        return;
    }
    let Some(host) = context_menu_for(window.window_handle().window_id(), cx) else {
        return;
    };
    if !show_context_menu(window, cx, spec) {
        return;
    }
    button(view).open = Some(
        cx.subscribe(&host, move |view, _, event: &ContextMenuEvent, cx| {
            if *event == ContextMenuEvent::Closed {
                button(view).open = None;
                cx.notify();
            }
        }),
    );
    cx.notify();
}

pub(crate) fn below(bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(bounds.origin.x, bounds.origin.y + bounds.size.height)
}

pub(crate) fn beside(bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(
        bounds.origin.x + bounds.size.width + px(2.0),
        bounds.origin.y,
    )
}

pub(crate) fn chevron(colour: Rgba) -> impl IntoElement {
    chevron_pointing(colour, false)
}

pub(crate) fn chevron_pointing(colour: Rgba, up: bool) -> impl IntoElement {
    let dy = if up { px(-1.75) } else { px(1.75) };
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let c = bounds.center();
            let mut path = gpui::PathBuilder::stroke(px(1.5));
            path.move_to(point(c.x - px(3.5), c.y - dy));
            path.line_to(point(c.x, c.y + dy));
            path.line_to(point(c.x + px(3.5), c.y - dy));
            if let Ok(path) = path.build() {
                window.paint_path(path, colour);
            }
        },
    )
    .size(px(10.0))
    .flex_none()
}

pub(crate) fn widest_label(current: String, entries: Vec<String>, cap: f32) -> Div {
    div()
        .flex()
        .flex_col()
        .flex_1()
        .min_w_0()
        .max_w(px(cap))
        .child(
            div()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(current),
        )
        .children(entries.into_iter().map(|e| {
            div()
                .h(px(0.0))
                .overflow_hidden()
                .whitespace_nowrap()
                .child(e)
        }))
}
