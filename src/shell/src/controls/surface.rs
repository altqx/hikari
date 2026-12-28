use std::rc::Rc;

use gpui::{
    AnyElement, App, Bounds, ClickEvent, Div, Entity, IntoElement, MouseButton, MouseDownEvent,
    ParentElement, Pixels, RenderOnce, ScrollHandle, SharedString, Size, Window, WindowControlArea,
    accesskit, div, prelude::*, px, size,
};

use super::button::{ClickHandler, icon_element};
use super::range::ScrollBar;
use super::style::{BUTTON_RADIUS, ControlColours, POPUP_RADIUS, over, rgba, transparent};
use super::tooltip::with_tooltip;
use crate::dialog_frame::DIALOG_MARGIN_PX;
use crate::i18n_layout::{LayoutDirection, LocaleDirectionExt as _, program_direction};
use crate::window_frame::FrameMode;

/// Floating popover surface: panel fill, refined border, 8 px radius, and soft elevation shadow.
#[track_caller]
pub fn popover_surface(colours: &ControlColours) -> Div {
    toast_surface(colours).child(crate::covers_web_views())
}

/// Floating toast or card surface without web-view occlusion.
pub fn toast_surface(colours: &ControlColours) -> Div {
    div()
        .bg(rgba(colours.panel))
        .border_1()
        .border_color(rgba(colours.popup_border()))
        .rounded(px(POPUP_RADIUS))
        .shadow(colours.popup_shadow())
}

/// Floating dropdown or menu list surface: panel fill, refined border, 8 px radius, soft shadow.
pub fn list_surface(colours: &ControlColours) -> Div {
    div()
        .bg(rgba(colours.panel))
        .border_1()
        .border_color(rgba(colours.popup_border()))
        .rounded(px(POPUP_RADIUS))
        .shadow(colours.popup_shadow())
}

/// qt-final's `StyleRow` focus frame (Style manager and Styles panel lists): a 1 px focus-colour
/// border over the whole current row while its list has active focus. Add it as the last child
/// of a `relative` row.
pub fn row_focus_frame(colours: &ControlColours) -> Div {
    div()
        .absolute()
        .inset_0()
        .border_1()
        .border_color(rgba(colours.focus))
}

/// qt-final's `GroupBox`: the title 9 px in, then a radius-4 line border around the content
/// with 9 px padding.
#[derive(IntoElement)]
pub struct GroupBox {
    title: Option<SharedString>,
    children: Vec<AnyElement>,
}

impl GroupBox {
    pub fn new(title: impl Into<SharedString>) -> Self {
        let title: SharedString = title.into();
        Self {
            title: (!title.is_empty()).then_some(title),
            children: Vec::new(),
        }
    }
}

impl ParentElement for GroupBox {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl RenderOnce for GroupBox {
    fn render(self, _window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let mut group = div().flex().flex_col().gap(px(6.0));
        if let Some(title) = self.title {
            group = group.child(
                div()
                    .px(px(9.0))
                    .text_color(rgba(c.text))
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(title),
            );
        }
        group.child(
            div()
                .flex()
                .flex_col()
                .gap(px(6.0))
                .p(px(9.0))
                .rounded(px(BUTTON_RADIUS))
                .border_1()
                .border_color(rgba(c.line))
                .children(self.children),
        )
    }
}

/// qt-final's `Frame`: a square 1 px line border with 9 px padding.
pub fn frame(colours: &ControlColours) -> Div {
    div().p(px(9.0)).border_1().border_color(rgba(colours.line))
}

/// qt-final's `FieldError`: a 14 px error icon and wrapped danger-coloured text, 6 px apart.
#[derive(IntoElement)]
pub struct FieldError {
    id: SharedString,
    text: SharedString,
}

impl FieldError {
    pub fn new(id: impl Into<SharedString>, text: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            text: text.into(),
        }
    }
}

impl RenderOnce for FieldError {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let mut row = div()
            .id(self.id)
            .role(accesskit::Role::Alert)
            .aria_label(self.text.clone())
            .flex()
            .flex_row_for(program_direction(cx))
            .items_start()
            .gap(px(6.0))
            .text_color(rgba(c.danger));
        if self.text.is_empty() {
            return row;
        }
        if let Some(icon) = icon_element("notice-error", 14.0, c.danger, false, window, cx) {
            row = row.child(div().mt(px(1.0)).child(icon));
        }
        row.child(div().flex_1().min_w_0().child(self.text))
    }
}

/// A dialog button's `DialogButtonBox` role, which decides where it sits in the footer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterRole {
    Accept,
    Destructive,
    Action,
    Reject,
}

/// Qt's `QPlatformDialogHelper::ButtonLayout`, which qt-final's `DialogButtonBox` took from the
/// platform theme.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FooterLayout {
    /// Windows, and Linux desktops Qt has no theme for (Hyprland, a bare X server).
    Windows,
    /// macOS and GNOME-family desktops: reject before accept, accept rightmost.
    Gnome,
    Kde,
}

impl FooterLayout {
    pub fn current() -> Self {
        if cfg!(target_os = "macos") {
            return Self::Gnome;
        }
        if cfg!(target_os = "windows") {
            return Self::Windows;
        }
        let desktops = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default();
        let mut desktops = desktops.split(':').map(str::to_ascii_lowercase);
        let first_match = desktops.find_map(|d| match d.as_str() {
            "kde" => Some(Self::Kde),
            "gnome" | "unity" | "x-cinnamon" | "mate" | "xfce" | "lxde" | "budgie" | "pantheon" => {
                Some(Self::Gnome)
            }
            _ => None,
        });
        first_match.unwrap_or(Self::Windows)
    }

    fn rank(self, role: FooterRole) -> usize {
        use FooterRole::{Accept, Action, Destructive, Reject};
        let order = match self {
            Self::Windows => [Accept, Destructive, Action, Reject],
            Self::Gnome => [Action, Destructive, Reject, Accept],
            Self::Kde => [Action, Accept, Destructive, Reject],
        };
        order.iter().position(|r| *r == role).unwrap_or(0)
    }
}

/// Indices of `roles` in the order Qt's `DialogButtonBox` lays them out on this platform.
pub fn footer_order(roles: &[FooterRole]) -> Vec<usize> {
    footer_order_in(FooterLayout::current(), roles)
}

pub fn footer_order_in(layout: FooterLayout, roles: &[FooterRole]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..roles.len()).collect();
    order.sort_by_key(|&i| layout.rank(roles[i]));
    order
}

/// qt-final's `DialogWindow` as a card in the window: a 32 px title bar with the title 12 px
/// in and a 46 px close button, the body 24 px from the sides and 12 px below the bar, and a
/// footer 24 px in with leading actions on the left and the button box on the right.
#[derive(IntoElement)]
pub struct DialogCard {
    id: gpui::ElementId,
    title: SharedString,
    body: Vec<AnyElement>,
    leading: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
    title_buttons: Vec<TitleButton>,
    zoomable: bool,
    footer_rule: bool,
    footer_margin: Option<f32>,
    dir: LayoutDirection,
    custom_frame: bool,
    windowed: bool,
    grows: bool,
    fits_screen: bool,
    flush: bool,
    whole_body: bool,
}

impl DialogCard {
    pub const TITLE_BAR_HEIGHT: f32 = 32.0;
    const TITLE_BUTTON_WIDTH: f32 = 46.0;

    pub fn new(id: impl Into<gpui::ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            body: Vec::new(),
            leading: Vec::new(),
            buttons: Vec::new(),
            title_buttons: Vec::new(),
            zoomable: false,
            footer_rule: false,
            footer_margin: None,
            dir: LayoutDirection::Ltr,
            custom_frame: true,
            windowed: false,
            grows: false,
            fits_screen: false,
            flush: false,
            whole_body: false,
        }
    }

    /// Makes a resizable window larger when its body no longer fits, as qt-final's `minimumWidth`
    /// and `minimumHeight` follow the content.
    pub fn grows(mut self, grows: bool) -> Self {
        self.grows = grows;
        self
    }

    /// Keeps a fixed-size window no taller than its screen: the body scrolls, the footer stays.
    pub fn fits_screen(mut self, fits_screen: bool) -> Self {
        self.fits_screen = fits_screen;
        self
    }

    /// qt-final's `flush`: the body fills the card without the 24 px side and top margins.
    pub fn flush(mut self, flush: bool) -> Self {
        self.flush = flush;
        self
    }

    /// The body fills the window under the title bar and brings its own margins and footer.
    pub fn whole_body(mut self) -> Self {
        self.whole_body = true;
        self.flush(true)
    }

    /// The card is its dialog window's whole content: the bar moves the window, a custom frame
    /// gets qt-final's 1 px boundary off Windows, and the window manager draws everything else.
    pub fn windowed(mut self, frame: FrameMode) -> Self {
        self.windowed = true;
        self.custom_frame = frame == FrameMode::Custom;
        self
    }

    /// qt-final draws its own 32 px title bar only on Windows, KDE and GNOME (`appearance.titleBar`
    /// "auto"); elsewhere the window manager does and the body starts 24 px from the top.
    pub fn custom_frame(mut self, custom: bool) -> Self {
        self.custom_frame = custom;
        self
    }

    pub fn body(mut self, child: impl IntoElement) -> Self {
        self.body.push(child.into_any_element());
        self
    }

    pub fn leading(mut self, child: impl IntoElement) -> Self {
        self.leading.push(child.into_any_element());
        self
    }

    pub fn button(mut self, child: impl IntoElement) -> Self {
        self.buttons.push(child.into_any_element());
        self
    }

    pub fn footer_rule(mut self, rule: bool) -> Self {
        self.footer_rule = rule;
        self
    }

    /// qt-final's `footerMargin`: the footer's top and bottom margin, 20 with a rule and 24 without.
    /// Mirrors the title bar and the footer, as qt-final's LayoutMirroring on every window.
    pub fn direction(mut self, dir: LayoutDirection) -> Self {
        self.dir = dir;
        self
    }

    pub fn footer_margin(mut self, margin: Option<f32>) -> Self {
        self.footer_margin = margin;
        self
    }

    /// The Maximise or Restore button; double-clicking the title bar then does the same.
    pub fn zoom_button(mut self, maximized: bool, label: impl Into<SharedString>) -> Self {
        self.zoomable = true;
        let icon = if maximized {
            "window-restore"
        } else {
            "window-maximize"
        };
        self.title_button(icon, label, |_, window, _| window.zoom_window())
    }

    /// Adds a title bar button after the ones already there; qt-final's order is Help, Maximise, Close.
    pub fn title_button(
        mut self,
        icon: &'static str,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.title_buttons.push(TitleButton {
            icon,
            label: label.into(),
            on_click: Rc::new(handler),
        });
        self
    }

    pub fn on_close(
        self,
        label: impl Into<SharedString>,
        handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        self.title_button("window-close", label, handler)
    }
}

#[derive(Default)]
struct Growth {
    viewport: Size<Pixels>,
    missing: Size<Pixels>,
}

impl Growth {
    /// Drops an axis whose last growth left as much missing: its content follows the window.
    fn worth_asking(&mut self, missing: Size<Pixels>, viewport: Size<Pixels>) -> Size<Pixels> {
        let helps = |missing: Pixels, now: Pixels, asked: &mut Pixels, from: &mut Pixels| {
            let futile = *asked > px(0.0) && now > *from && missing >= *asked;
            if missing > px(0.0) && futile {
                return px(0.0);
            }
            (*asked, *from) = (missing, now);
            missing
        };
        let Self {
            viewport: from,
            missing: asked,
        } = self;
        size(
            helps(
                missing.width,
                viewport.width,
                &mut asked.width,
                &mut from.width,
            ),
            helps(
                missing.height,
                viewport.height,
                &mut asked.height,
                &mut from.height,
            ),
        )
    }
}

/// How much larger the body must be. A child that keeps the `side` margin at neither edge is placed
/// on purpose, such as an edge-to-edge line, and needs no width.
fn missing_room(children: &[Bounds<Pixels>], side: Pixels) -> Option<Size<Pixels>> {
    let (room, body) = children.split_first()?;
    let near = |a: Pixels, b: Pixels| (a - b).abs() < px(1.0);
    let widest = body
        .iter()
        .filter(|child| {
            near(child.left(), room.left() + side) || near(child.right(), room.right() - side)
        })
        .map(|child| child.size.width)
        .fold(px(0.0), Pixels::max);
    let missing = size(
        widest + side * 2.0 - room.size.width,
        body.last()?.bottom() - room.bottom(),
    );
    Some(missing.map(|missing| if missing < px(1.0) { px(0.0) } else { missing }))
}

fn grow_to_fit(
    children: &[Bounds<Pixels>],
    side: Pixels,
    growth: &Entity<Growth>,
    window: &mut Window,
    cx: &mut App,
) {
    if window.is_maximized() || window.is_fullscreen() {
        return;
    }
    let Some(missing) = missing_room(children, side) else {
        return;
    };
    let now = window.viewport_size();
    let missing = growth.update(cx, |growth, _| growth.worth_asking(missing, now));
    let largest = window
        .display(cx)
        .map_or(now, |display| display.visible_bounds().size);
    let next = size(
        (now.width + missing.width).min(largest.width.max(now.width)),
        (now.height + missing.height).min(largest.height.max(now.height)),
    );
    if next != now {
        hikari_dock::resize_on_screen(window, next, cx);
    }
}

fn pad_start(row: Div, dir: LayoutDirection) -> Div {
    match dir {
        LayoutDirection::Ltr => row.pl(px(12.0)),
        LayoutDirection::Rtl => row.pr(px(12.0)),
    }
}

fn footer_group(dir: LayoutDirection, buttons: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_row_for(dir)
        .gap(px(8.0))
        .children(buttons)
}

#[derive(Default)]
struct BodyScroll {
    needed: bool,
    handle: ScrollHandle,
}

fn scrolling_body(body: Div, handle: &ScrollHandle, dir: LayoutDirection) -> Div {
    div()
        .relative()
        .flex()
        .flex_col()
        .flex_grow_1()
        .min_h_0()
        .child(
            div()
                .id("dialog-body")
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(handle)
                .child(body),
        )
        .child(
            div()
                .absolute()
                .top_0()
                .end_for(dir, px(0.0))
                .h_full()
                .child(ScrollBar::vertical("dialog-body-bar", handle)),
        )
}

struct TitleButton {
    icon: &'static str,
    label: SharedString,
    on_click: ClickHandler,
}

fn title_bar_button(
    button: TitleButton,
    c: &ControlColours,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement + use<> {
    let TitleButton {
        icon,
        label,
        on_click,
    } = button;
    let inactive = !window.is_window_active();
    let high_contrast = c.high_contrast;
    let line = c.line;
    let hover = if high_contrast { c.select } else { c.raised };
    let pressed = if high_contrast {
        c.select
    } else {
        over(c.pressed, Some(c.raised))
    };
    let face = div()
        .id(icon)
        .role(accesskit::Role::Button)
        .aria_label(label.clone())
        .flex_shrink_0()
        .w(px(DialogCard::TITLE_BUTTON_WIDTH))
        .h_full()
        .flex()
        .items_center()
        .justify_center()
        .when(high_contrast, |d| d.border_1().border_color(transparent()))
        .hover(move |s| {
            let s = s.bg(rgba(hover));
            if high_contrast {
                s.border_color(rgba(line))
            } else {
                s
            }
        })
        .active(move |s| s.bg(rgba(pressed)))
        .occlude()
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .on_click(move |event, window, cx| on_click(event, window, cx))
        .children(icon_element(icon, 16.0, c.text, inactive, window, cx));
    with_tooltip(face, Some(label))
}

impl RenderOnce for DialogCard {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let c = ControlColours::active(cx);
        let dir = self.dir;
        let mut bar = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .flex_none()
            .h(px(Self::TITLE_BAR_HEIGHT))
            .map(|bar| pad_start(bar, dir))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .map(|title| pad_start(title, dir.flipped()))
                    .text_align_for(dir)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .text_color(rgba(if self.windowed && !window.is_window_active() {
                        c.disabled
                    } else {
                        c.text
                    }))
                    .child(self.title.clone()),
            );
        if self.windowed {
            let zoomable = self.zoomable;
            bar = bar
                .window_control_area(WindowControlArea::Drag)
                .on_mouse_down(
                    MouseButton::Left,
                    move |event: &MouseDownEvent, window, _| {
                        if event.click_count != 2 {
                            window.start_window_move();
                        } else if zoomable {
                            window.zoom_window();
                        }
                    },
                )
                .on_mouse_down(MouseButton::Right, |event: &MouseDownEvent, window, _| {
                    window.show_window_menu(event.position);
                });
        }
        for button in self.title_buttons {
            bar = bar.child(title_bar_button(button, &c, window, cx));
        }
        if c.high_contrast {
            bar = bar.border_b_1().border_color(rgba(c.line));
        }
        let has_footer = !self.buttons.is_empty() || !self.leading.is_empty();
        let fills_screen = window.is_maximized() || window.is_fullscreen();
        let boundary = !self.windowed || (self.custom_frame && !cfg!(windows) && !fills_screen);
        let growth = window.use_keyed_state(
            gpui::ElementId::from((self.id.clone(), "growth")),
            cx,
            |_, _| Growth::default(),
        );
        let scroll = window.use_keyed_state(
            gpui::ElementId::from((self.id.clone(), "scroll")),
            cx,
            |_, _| BodyScroll::default(),
        );
        let BodyScroll { needed, handle } = scroll.read(cx);
        let handle = needed.then(|| handle.clone());
        let tallest = (self.fits_screen.then(|| window.display(cx)).flatten()).map(|display| {
            display.visible_bounds().size.height - px(2.0 * DIALOG_MARGIN_PX as f32)
        });
        let side = px(if self.flush { 0.0 } else { 24.0 });
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.0))
            .when(!self.flush, |body| {
                body.px(side)
                    .pt(px(if self.custom_frame { 12.0 } else { 24.0 }))
            });
        if self.grows {
            body = body
                .child(div().absolute().inset_0())
                .on_children_prepainted(move |children, window, cx| {
                    grow_to_fit(&children, side, &growth, window, cx)
                });
        } else if tallest.is_some() && handle.is_none() {
            body = body
                .child(div().absolute().inset_0())
                .on_children_prepainted(move |children, _, cx| {
                    if missing_room(&children, side).is_some_and(|room| room.height > px(0.0)) {
                        scroll.update(cx, |scroll, cx| {
                            scroll.needed = true;
                            cx.notify();
                        });
                    }
                });
        }
        let body = body.children(self.body);
        let body = match handle {
            Some(handle) => scrolling_body(body, &handle, dir),
            None => body.when(self.windowed, |body| body.flex_grow_1().min_h_0()),
        };
        let mut card = div()
            .id(self.id)
            .flex()
            .flex_col()
            .bg(rgba(c.panel))
            .when(boundary && !self.windowed, |card| {
                card.border_1()
                    .border_color(rgba(c.popup_border()))
                    .rounded(px(POPUP_RADIUS))
            })
            .when(!self.windowed, |card| card.shadow(c.popup_shadow()))
            .when(self.windowed, |card| card.size_full())
            .when_some(tallest, |card, tallest| card.max_h(tallest))
            .text_color(rgba(c.text))
            .when(self.custom_frame, |card| {
                card.child(div().flex_none().h(px(Self::TITLE_BAR_HEIGHT)))
            })
            .child(body);
        if has_footer {
            if self.footer_rule {
                card = card.child(div().flex_none().h(px(1.0)).bg(rgba(c.line)));
            }
            let margin = self
                .footer_margin
                .unwrap_or(if self.footer_rule { 20.0 } else { 24.0 });
            card = card.child(
                div()
                    .flex()
                    .flex_row_for(dir)
                    .flex_none()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(24.0))
                    .py(px(margin))
                    .child(footer_group(dir, self.leading))
                    .child(div().flex_1())
                    .child(footer_group(dir, self.buttons)),
            );
        } else if !self.whole_body {
            card = card.child(div().h(px(24.0)));
        }
        // Narrator reads a dialog's first element when it opens: the contents, not the Close button.
        let bar = bar.absolute().top_0().left_0().right_0();
        card.relative()
            .when(self.custom_frame, |card| card.child(bar))
            .when(boundary && self.windowed, |card| {
                card.child(
                    div()
                        .absolute()
                        .inset_0()
                        .border_1()
                        .border_color(rgba(c.line)),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_buttons_take_qts_platform_layout_order() {
        let roles = [
            FooterRole::Reject,
            FooterRole::Action,
            FooterRole::Accept,
            FooterRole::Destructive,
            FooterRole::Reject,
        ];
        assert_eq!(
            footer_order_in(FooterLayout::Windows, &roles),
            vec![2, 3, 1, 0, 4]
        );
        assert_eq!(
            footer_order_in(FooterLayout::Gnome, &roles),
            vec![1, 3, 0, 4, 2]
        );
        assert_eq!(
            footer_order_in(FooterLayout::Kde, &roles),
            vec![1, 2, 3, 0, 4]
        );
    }

    struct GrowingCard(fn() -> Div);

    impl gpui::Render for GrowingCard {
        fn render(&mut self, _: &mut Window, _: &mut gpui::Context<Self>) -> impl IntoElement {
            DialogCard::new("card", "Title")
                .windowed(FrameMode::Custom)
                .grows(true)
                .body((self.0)())
        }
    }

    struct FixedCard(f32);

    impl gpui::Render for FixedCard {
        fn render(&mut self, _: &mut Window, cx: &mut gpui::Context<Self>) -> impl IntoElement {
            let card = DialogCard::new("card", "Title")
                .windowed(FrameMode::Custom)
                .fits_screen(true)
                .body(div().flex_none().h(px(self.0)))
                .button(div().size(px(20.0)).debug_selector(|| "footer".into()));
            crate::overlays::dialog_window_root(Some(card.into_any_element()), true, cx)
        }
    }

    #[gpui::test]
    fn a_dialog_taller_than_its_screen_keeps_its_buttons_on_it(cx: &mut gpui::TestAppContext) {
        for (body, fits) in [(200.0, true), (3000.0, false)] {
            let (_, cx) = cx.add_window_view(|_, _| FixedCard(body));
            cx.simulate_resize(size(px(400.0), px(300.0)));
            for _ in 0..4 {
                cx.run_until_parked();
                let asked = cx.update(|window, _| window.bounds().size);
                cx.simulate_resize(asked);
            }
            let (height, screen) = cx.update(|window, cx| {
                let screen = window.display(cx).unwrap().visible_bounds().size.height;
                (window.viewport_size().height, screen)
            });
            let footer = cx.debug_bounds("footer").unwrap();
            assert!(footer.bottom() <= height, "{footer:?} in {height}");
            assert_eq!(height == screen - px(40.0), !fits, "{height}");
        }
    }

    #[gpui::test]
    fn a_dialog_grows_for_wide_content_but_not_for_edge_to_edge_content(
        cx: &mut gpui::TestAppContext,
    ) {
        let start = size(px(400.0), px(300.0));
        let cases: [(fn() -> Div, f32); 4] = [
            (|| div().h(px(20.0)), 400.0),
            (|| div().h(px(1.0)).mx(px(-24.0)), 400.0),
            (|| div().h(px(20.0)).w(px(500.0)).flex_none(), 548.0),
            (|| div().h(px(20.0)).mr(px(-24.0)), 424.0),
        ];
        for (body, expected) in cases {
            let (_, cx) = cx.add_window_view(|_, _| GrowingCard(body));
            cx.simulate_resize(start);
            for _ in 0..4 {
                cx.run_until_parked();
                let asked = cx.update(|window, _| window.bounds().size);
                cx.simulate_resize(asked);
            }
            let width = cx.update(|window, _| window.viewport_size().width);
            assert_eq!(width, px(expected));
        }
    }
}
