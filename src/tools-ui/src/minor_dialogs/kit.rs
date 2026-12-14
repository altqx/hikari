use std::cell::Cell;
use std::collections::HashMap;
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, ClickEvent, Context, Div, ElementId,
    Entity, FocusHandle, Focusable, FontWeight, Global, Hsla, InteractiveElement as _, IntoElement,
    KeyDownEvent, MouseButton, MouseDownEvent, ParentElement as _, PathBuilder, Pixels, Render,
    SharedString, Stateful, StatefulInteractiveElement as _, Styled as _, TitlebarOptions, Window,
    WindowBounds, WindowKind, WindowOptions, WindowVisibility, anchored, canvas, deferred, div,
    point, px, relative, size,
};
use gpui_component::Root;
use gpui_component::input::{Input, InputState};
use hikari_shell::{I18nHandle, active_theme, colour_to_rgba};
use hikari_theme::{Colour, IconBridge, Roles};

use crate::with_app_i18n;

pub(crate) const BODY_MARGIN: f32 = 24.0;
pub(crate) const BODY_SPACING: f32 = 12.0;
pub(crate) const FONT_PX: f32 = 13.0;
pub(crate) const SMALL_FONT_PX: f32 = 12.0;
const QT_LINE_HEIGHT: f32 = 1.38;
const CONTROL_H: f32 = 24.0;
const SPIN_H: f32 = 26.0;
const RADIUS: f32 = 4.0;
pub(crate) const DEMI_BOLD: FontWeight = FontWeight::SEMIBOLD;

pub(crate) fn mono_family(cx: &App) -> SharedString {
    let configured = cx
        .try_global::<hikari_shell::FontRegistry>()
        .and_then(|r| r.mono_family().map(|f| SharedString::from(f.to_owned())));
    configured.unwrap_or_else(|| {
        SharedString::new_static(if cfg!(windows) {
            "Consolas"
        } else if cfg!(target_os = "macos") {
            "Menlo"
        } else {
            "DejaVu Sans Mono"
        })
    })
}

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    with_app_i18n(cx, |i18n| SharedString::from(i18n.get(id).into_owned()))
}

pub(crate) fn tr_args(cx: &App, id: &str, args: &[(&str, hikari_i18n::FluentValue<'_>)]) -> String {
    let mut fluent = hikari_i18n::FluentArgs::new();
    for (k, v) in args {
        fluent.set(*k, v.clone());
    }
    with_app_i18n(cx, |i18n| i18n.format(id, &fluent))
}

#[derive(Clone, Copy)]
pub(crate) struct Palette {
    pub panel: Hsla,
    pub raised: Hsla,
    pub field: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub line: Hsla,
    pub control: Hsla,
    pub disabled: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub select: Hsla,
    pub hover: Hsla,
    pub pressed: Hsla,
    pub danger: Hsla,
    pub roles: Roles,
}

impl Palette {
    pub fn of(cx: &App) -> Self {
        let roles = active_theme(cx).roles;
        let c = |v| Hsla::from(colour_to_rgba(v));
        Self {
            panel: c(roles.panel()),
            raised: c(roles.raised()),
            field: c(roles.field()),
            text: c(roles.text()),
            muted: c(roles.muted()),
            line: c(roles.line()),
            control: c(roles.control()),
            disabled: c(roles.disabled()),
            accent: c(roles.accent()),
            on_accent: c(roles.on_accent()),
            select: c(roles.select()),
            hover: c(roles.hover()),
            pressed: c(roles.pressed()),
            danger: c(roles.danger()),
            roles,
        }
    }

    fn accent_darker(&self, factor: f32) -> Hsla {
        let mut a = self.accent;
        a.l /= factor;
        a
    }
}

pub(crate) fn icon(
    role: &str,
    size_px: f32,
    tint: Colour,
    window: &Window,
    cx: &App,
) -> AnyElement {
    let accent = active_theme(cx).roles.accent();
    IconBridge::try_global(cx)
        .and_then(|b| b.icon_element(role, px(size_px), tint, accent, false, window))
        .map(IntoElement::into_any_element)
        .unwrap_or_else(|| div().size(px(size_px)).into_any_element())
}

pub(crate) trait DialogBody: Render + Focusable {
    fn title(&self, cx: &App) -> SharedString;
    fn natural_width(&self) -> f32;
    fn resizable(&self) -> bool {
        false
    }
    fn press_enter(&mut self, _window: &mut Window, _cx: &mut Context<Self>) {}
    fn closed(&mut self, _cx: &mut Context<Self>) {}
}

#[derive(Default)]
struct OpenDialogs(HashMap<&'static str, AnyWindowHandle>);

impl Global for OpenDialogs {}

pub(crate) fn is_open(id: &str, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(id))
        .is_some_and(|h| cx.windows().iter().any(|w| w.window_id() == h.window_id()))
}

pub(crate) fn raise_if_open(id: &'static str, cx: &mut App) -> bool {
    if !is_open(id, cx) {
        return false;
    }
    let handle = cx.global::<OpenDialogs>().0[id];
    let _ = handle.update(cx, |_, window, _| window.activate_window());
    true
}

pub(crate) fn close_dialog(id: &'static str, cx: &mut App) {
    let handle = cx
        .try_global::<OpenDialogs>()
        .and_then(|d| d.0.get(id).copied());
    if let Some(handle) = handle {
        let _ = handle.update(cx, |_, window, _| window.remove_window());
    }
}

pub(crate) fn open_dialog<V: DialogBody + 'static>(
    id: &'static str,
    modal: bool,
    estimate: (f32, f32),
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) {
    if raise_if_open(id, cx) {
        return;
    }
    let opener = cx
        .active_window()
        .and_then(|w| w.update(cx, |_, window, _| window.bounds()).ok());
    let estimate = size(px(estimate.0), px(estimate.1));
    let bounds = match opener {
        Some(o) => Bounds::new(
            point(
                o.origin.x + (o.size.width - estimate.width) / 2.0,
                o.origin.y + (o.size.height - estimate.height) / 2.0,
            ),
            estimate,
        ),
        None => Bounds::centered(None, estimate, cx),
    };
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(SharedString::default()),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: if modal {
            WindowKind::Dialog
        } else {
            WindowKind::Floating
        },
        is_movable: true,
        is_resizable: true,
        is_minimizable: false,
        ..Default::default()
    };
    let opening = cx.open_window(options, move |window, cx| {
        let body = cx.new(|cx| build(window, cx));
        let title = body.read(cx).title(cx);
        window.set_window_title(&title);
        let focus = body.read(cx).focus_handle(cx);
        window.focus(&focus, cx);
        let host = cx.new(|cx| DialogWindowRoot::new(body, window, cx));
        cx.default_global::<OpenDialogs>()
            .0
            .insert(id, window.window_handle());
        cx.new(|cx| Root::new(host, window, cx))
    });
    opening.detach();
}

struct DialogWindowRoot<V: DialogBody> {
    body: Entity<V>,
    measured: Rc<Cell<Option<gpui::Size<Pixels>>>>,
    fitted: Option<gpui::Size<Pixels>>,
    _subscriptions: [gpui::Subscription; 2],
}

impl<V: DialogBody + 'static> DialogWindowRoot<V> {
    fn new(body: Entity<V>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let release = cx.on_release({
            let body = body.downgrade();
            move |_, cx| {
                let _ = body.update(cx, |b, cx| b.closed(cx));
            }
        });
        let shown = cx.observe_window_visibility(window, |this, visibility, window, cx| {
            if visibility == WindowVisibility::Visible {
                this.fit(window, cx);
            }
        });
        Self {
            body,
            measured: Rc::new(Cell::new(None)),
            fitted: None,
            _subscriptions: [release, shown],
        }
    }

    fn fit(&mut self, window: &mut Window, cx: &App) {
        let Some(natural) = self.measured.get() else {
            return;
        };
        let refits = !self.body.read(cx).resizable() || self.fitted.is_none();
        if refits && window.is_visible() && self.fitted != Some(natural) {
            self.fitted = Some(natural);
            if window.viewport_size() != natural {
                window.resize(natural);
            }
        }
    }
}

impl<V: DialogBody + 'static> Render for DialogWindowRoot<V> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        let resizable = self.body.read(cx).resizable();
        let width = self.body.read(cx).natural_width();
        self.fit(window, cx);
        let measured = self.measured.clone();
        let fill = resizable && self.fitted.is_some();
        let body = self.body.clone();
        let rtl = cx
            .try_global::<I18nHandle>()
            .is_some_and(|h| h.0.read(cx).right_to_left());
        div()
            .id("hikari-dialog-window")
            .size_full()
            .flex()
            .items_start()
            .bg(p.panel)
            .text_color(p.text)
            .text_size(px(FONT_PX))
            .line_height(relative(QT_LINE_HEIGHT))
            .when(rtl, |d| d.flex_row_reverse())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        window.remove_window();
                    }
                    "enter" => {
                        this.body.update(cx, |b, cx| b.press_enter(window, cx));
                    }
                    _ => {}
                }
            }))
            .child(
                div()
                    .relative()
                    .flex()
                    .flex_col()
                    .when(fill, |d| d.size_full())
                    .when(!fill, |d| d.flex_none())
                    .when(!fill && width > 0.0, |d| d.w(px(width)))
                    .child(body)
                    .child(
                        canvas(
                            move |bounds, window, _| {
                                let natural = gpui::Size {
                                    width: bounds.size.width.ceil(),
                                    height: bounds.size.height.ceil(),
                                };
                                if measured.get() != Some(natural) {
                                    measured.set(Some(natural));
                                    window.refresh();
                                }
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .inset_0(),
                    ),
            )
    }
}

pub(crate) fn body_column() -> Div {
    div()
        .flex()
        .flex_col()
        .gap(px(BODY_SPACING))
        .pt(px(BODY_MARGIN))
        .px(px(BODY_MARGIN))
}

pub(crate) fn footer(leading: Vec<AnyElement>, buttons: Vec<AnyElement>) -> Div {
    div()
        .flex()
        .flex_row()
        .items_center()
        .gap(px(8.0))
        .p(px(BODY_MARGIN))
        .children(leading)
        .child(div().flex_1())
        .child(div().flex().flex_row().gap(px(8.0)).children(buttons))
}

pub(crate) fn label(text: impl Into<SharedString>) -> Div {
    div().flex_none().child(text.into())
}

pub(crate) fn menu_heading(text: impl Into<SharedString>, inset: bool, cx: &App) -> Div {
    div()
        .when(inset, |d| d.px(px(12.0)))
        .pt(px(4.0))
        .pb(px(2.0))
        .text_size(px((FONT_PX * 0.85).round()))
        .font_weight(FontWeight::BOLD)
        .text_color(Palette::of(cx).muted)
        .child(text.into())
}

pub(crate) fn heading(text: impl Into<SharedString>) -> Div {
    div().font_weight(DEMI_BOLD).child(text.into())
}

pub(crate) fn button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    primary: bool,
    enabled: bool,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    let text: SharedString = text.into();
    let filled = primary && enabled;
    let base = div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(CONTROL_H))
        .min_w(px(80.0))
        .px(px(12.0))
        .rounded(px(RADIUS))
        .whitespace_nowrap();
    let styled = if filled {
        base.bg(p.accent)
            .text_color(p.on_accent)
            .font_weight(DEMI_BOLD)
            .hover(move |s| s.bg(p.accent_darker(1.1)))
            .active(move |s| s.bg(p.accent_darker(1.25)))
    } else if primary {
        base.border_1()
            .border_color(p.line)
            .text_color(p.disabled)
            .font_weight(DEMI_BOLD)
    } else if enabled {
        base.bg(p.raised)
            .border_1()
            .border_color(p.control)
            .text_color(p.text)
            .hover(move |s| s.bg(p.hover))
            .active(move |s| s.bg(p.pressed))
    } else {
        base.border_1()
            .border_color(p.disabled)
            .text_color(p.disabled)
    };
    styled
        .when(enabled, |d| d.cursor_pointer().on_click(on_click))
        .child(text)
}

pub(crate) fn icon_flat_button(
    id: impl Into<ElementId>,
    role: &str,
    text: impl Into<SharedString>,
    window: &Window,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    div()
        .id(id)
        .flex_none()
        .flex()
        .flex_row()
        .items_center()
        .justify_center()
        .gap(px(6.0))
        .h(px(CONTROL_H))
        .px(px(12.0))
        .rounded(px(RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover))
        .active(move |s| s.bg(p.pressed))
        .on_click(on_click)
        .child(icon(role, 16.0, p.roles.text(), window, cx))
        .child(text.into())
}

pub(crate) fn flat_button(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    cx: &App,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    div()
        .id(id)
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .h(px(CONTROL_H))
        .min_w(px(80.0))
        .px(px(12.0))
        .rounded(px(RADIUS))
        .cursor_pointer()
        .hover(move |s| s.bg(p.hover))
        .active(move |s| s.bg(p.pressed))
        .on_click(on_click)
        .child(text.into())
}

fn check_mark(colour: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let o = bounds.origin;
            let mut path = PathBuilder::stroke(px(1.6));
            path.move_to(o + point(px(3.0), px(7.0)));
            path.line_to(o + point(px(5.8), px(10.0)));
            path.line_to(o + point(px(11.0), px(4.0)));
            if let Ok(built) = path.build() {
                window.paint_path(built, colour);
            }
        },
    )
    .size_full()
}

pub(crate) fn checkbox(
    id: impl Into<ElementId>,
    text: Option<SharedString>,
    checked: bool,
    enabled: bool,
    cx: &App,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    let fill = if checked && enabled {
        p.accent
    } else {
        p.field
    };
    let border = if !enabled {
        p.disabled
    } else if checked {
        p.accent
    } else {
        p.control
    };
    let ink = if enabled { p.on_accent } else { p.disabled };
    let indicator = div()
        .flex_none()
        .size(px(14.0))
        .rounded(px(3.0))
        .bg(fill)
        .border_1()
        .border_color(border)
        .when(checked, |d| d.child(check_mark(ink)));
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .min_h(px(CONTROL_H))
        .when(enabled, |d| {
            d.cursor_pointer()
                .on_click(move |_, window, cx| on_toggle(&!checked, window, cx))
        })
        .child(indicator)
        .when_some(text, |d, t| {
            d.child(
                div()
                    .text_color(if enabled { p.text } else { p.disabled })
                    .overflow_hidden()
                    .text_ellipsis()
                    .child(t),
            )
        })
}

pub(crate) fn radio(
    id: impl Into<ElementId>,
    text: impl Into<SharedString>,
    checked: bool,
    enabled: bool,
    cx: &App,
    on_pick: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let p = Palette::of(cx);
    let border = if !enabled {
        p.disabled
    } else if checked {
        p.accent
    } else {
        p.control
    };
    div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .gap(px(6.0))
        .px(px(6.0))
        .min_h(px(CONTROL_H))
        .when(enabled, |d| d.cursor_pointer().on_click(on_pick))
        .child(
            div()
                .flex_none()
                .size(px(14.0))
                .rounded_full()
                .bg(p.field)
                .border_1()
                .border_color(border)
                .flex()
                .items_center()
                .justify_center()
                .when(checked, |d| {
                    d.child(div().size(px(6.0)).rounded_full().bg(if enabled {
                        p.accent
                    } else {
                        p.disabled
                    }))
                }),
        )
        .child(
            div()
                .text_color(if enabled { p.text } else { p.disabled })
                .child(text.into()),
        )
}

pub(crate) fn segmented(
    id: &'static str,
    choices: Vec<SharedString>,
    current: usize,
    cx: &App,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    let p = Palette::of(cx);
    let on_pick = Rc::new(on_pick);
    let count = choices.len();
    let cells = choices.into_iter().enumerate().map(|(i, text)| {
        let chosen = i == current;
        let on_pick = on_pick.clone();
        div()
            .id((id, i))
            .relative()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .px(px(10.0))
            .h_full()
            .cursor_pointer()
            .when(i > 0, |d| d.border_l_1().border_color(p.control))
            .when(i == 0, |d| d.rounded_l(px(RADIUS - 1.0)))
            .when(i + 1 == count, |d| d.rounded_r(px(RADIUS - 1.0)))
            .when(chosen, |d| d.bg(p.select))
            .when(!chosen, |d| d.hover(move |s| s.bg(p.raised.opacity(0.6))))
            .on_click(move |_, window, cx| {
                if !chosen {
                    on_pick(&i, window, cx);
                }
            })
            .child(
                div()
                    .when(chosen, |d| d.font_weight(DEMI_BOLD))
                    .child(text.clone()),
            )
            .child(
                div()
                    .h_0()
                    .overflow_hidden()
                    .font_weight(DEMI_BOLD)
                    .child(text),
            )
            .when(chosen, |d| {
                d.child(
                    div()
                        .absolute()
                        .bottom_0()
                        .left_0()
                        .right_0()
                        .h(px(2.0))
                        .bg(p.accent),
                )
            })
    });
    div()
        .flex_none()
        .grid()
        .grid_cols(count as u16)
        .h(px(CONTROL_H))
        .border_1()
        .border_color(p.control)
        .rounded(px(RADIUS))
        .children(cells)
}

pub(crate) fn text_field(
    state: &Entity<InputState>,
    width: Option<f32>,
    monospace: bool,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Div {
    let p = Palette::of(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    div()
        .flex()
        .items_center()
        .h(px(CONTROL_H))
        .rounded(px(RADIUS))
        .bg(p.field)
        .border_1()
        .border_color(if !enabled {
            p.disabled
        } else if focused {
            p.accent
        } else {
            p.control
        })
        .when(!enabled, |d| d.text_color(p.disabled))
        .map(|d| match width {
            Some(w) => d.w(px(w)).flex_none(),
            None => d.flex_1(),
        })
        .child(
            Input::new(state)
                .appearance(false)
                .disabled(!enabled)
                .px(px(8.0))
                .py(px(0.0))
                .h(px(CONTROL_H - 2.0))
                .text_size(px(FONT_PX))
                .when(monospace, |i| i.font_family(mono_family(cx))),
        )
}

pub(crate) fn new_input(
    value: impl Into<SharedString>,
    placeholder: Option<SharedString>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<InputState> {
    let value: SharedString = value.into();
    cx.new(|cx| {
        let state = InputState::new(window, cx).default_value(value);
        match placeholder {
            Some(p) => state.placeholder(p),
            None => state,
        }
    })
}

pub(crate) fn input_text(state: &Entity<InputState>, cx: &App) -> String {
    state.read(cx).value().to_string()
}

pub(crate) fn spin_box(
    state: &Entity<InputState>,
    width: f32,
    enabled: bool,
    window: &Window,
    cx: &App,
    on_step: impl Fn(&i64, &mut Window, &mut App) + 'static,
) -> Div {
    let p = Palette::of(cx);
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let on_step = Rc::new(on_step);
    let arrow = |id: &'static str, up: bool| {
        let on_step = on_step.clone();
        div()
            .id(id)
            .w(px(12.0))
            .h(px(10.0))
            .rounded(px(2.0))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(move |s| s.bg(p.hover))
            .active(move |s| s.bg(p.pressed))
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(move |_, window, cx| on_step(if up { &1 } else { &-1 }, window, cx))
            .child(Chevron {
                colour: p.muted,
                up,
            })
    };
    div()
        .flex()
        .flex_row()
        .items_center()
        .flex_none()
        .w(px(width))
        .h(px(SPIN_H))
        .rounded(px(RADIUS))
        .bg(p.field)
        .border_1()
        .border_color(if !enabled {
            p.disabled
        } else if focused {
            p.accent
        } else {
            p.control
        })
        .when(!enabled, |d| d.text_color(p.disabled))
        .child(
            div().flex_1().child(
                Input::new(state)
                    .appearance(false)
                    .disabled(!enabled)
                    .pl(px(8.0))
                    .pr(px(0.0))
                    .py(px(0.0))
                    .h(px(SPIN_H - 2.0))
                    .text_size(px(FONT_PX)),
            ),
        )
        .when(enabled, |d| {
            d.child(
                div()
                    .flex()
                    .flex_col()
                    .mr(px(4.0))
                    .child(arrow("spin-up", true))
                    .child(arrow("spin-down", false)),
            )
        })
}

pub(crate) fn parse_int(state: &Entity<InputState>, cx: &App) -> Option<i64> {
    let digits: String = input_text(state, cx)
        .chars()
        .filter(|c| c.is_ascii_digit() || *c == '-')
        .collect();
    digits.parse().ok()
}

pub(crate) fn set_input(
    state: &Entity<InputState>,
    value: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    let value: SharedString = value.into();
    state.update(cx, |s, cx| s.set_value(value, window, cx));
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn editable_combo(
    id: &'static str,
    state: &Entity<InputState>,
    items: &[SharedString],
    width: f32,
    open: bool,
    window: &Window,
    cx: &App,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    let p = Palette::of(cx);
    let text = input_text(state, cx);
    let current = items.iter().position(|i| i.as_ref() == text.trim());
    let focused = state.read(cx).focus_handle(cx).is_focused(window);
    let on_toggle = Rc::new(on_toggle);
    let toggle = on_toggle.clone();
    let field = div()
        .flex()
        .flex_row()
        .items_center()
        .h(px(CONTROL_H))
        .rounded(px(RADIUS))
        .bg(p.field)
        .border_1()
        .border_color(if focused || open { p.accent } else { p.control })
        .child(
            div().flex_1().child(
                Input::new(state)
                    .appearance(false)
                    .pl(px(8.0))
                    .pr(px(0.0))
                    .py(px(0.0))
                    .h(px(CONTROL_H - 2.0))
                    .text_size(px(FONT_PX)),
            ),
        )
        .child(
            div()
                .id((id, usize::MAX))
                .w(px(26.0))
                .h_full()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .on_click(move |_, window, cx| toggle(&!open, window, cx))
                .child(Chevron {
                    colour: p.muted,
                    up: false,
                }),
        );
    div()
        .flex()
        .flex_col()
        .w(px(width))
        .flex_none()
        .child(field)
        .children(open.then(|| {
            combo_popup(
                id,
                items,
                current,
                Some(width),
                cx,
                on_toggle,
                Rc::new(on_pick),
            )
        }))
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn combo(
    id: &'static str,
    items: &[SharedString],
    current: Option<usize>,
    width: Option<f32>,
    open: bool,
    cx: &App,
    on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
    on_pick: impl Fn(&usize, &mut Window, &mut App) + 'static,
) -> Div {
    let p = Palette::of(cx);
    let shown = current
        .and_then(|i| items.get(i))
        .cloned()
        .unwrap_or_default();
    let on_toggle = Rc::new(on_toggle);
    let on_pick = Rc::new(on_pick);
    let toggle = on_toggle.clone();
    let field = div()
        .id(id)
        .flex()
        .flex_row()
        .items_center()
        .h(px(CONTROL_H))
        .pl(px(8.0))
        .pr(px(6.0))
        .rounded(px(RADIUS))
        .bg(p.field)
        .border_1()
        .border_color(if open { p.accent } else { p.control })
        .hover(move |s| s.border_color(p.text))
        .cursor_pointer()
        .on_click(move |_, window, cx| toggle(&!open, window, cx))
        .child(
            div()
                .flex_1()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .child(shown),
        )
        .child(Chevron {
            colour: p.muted,
            up: false,
        });
    let popup = open.then(|| combo_popup(id, items, current, width, cx, on_toggle, on_pick));
    div()
        .flex()
        .flex_col()
        .map(|d| match width {
            Some(w) => d.w(px(w)).flex_none(),
            None => d.flex_1(),
        })
        .child(field)
        .children(popup)
}

#[allow(clippy::too_many_arguments)]
fn combo_popup(
    id: &'static str,
    items: &[SharedString],
    current: Option<usize>,
    width: Option<f32>,
    cx: &App,
    on_toggle: Rc<dyn Fn(&bool, &mut Window, &mut App)>,
    on_pick: Rc<dyn Fn(&usize, &mut Window, &mut App)>,
) -> gpui::Deferred {
    let p = Palette::of(cx);

    let rows = items.iter().cloned().enumerate().map(|(i, text)| {
        let on_pick = on_pick.clone();
        let on_toggle = on_toggle.clone();
        div()
            .id((id, i + 1))
            .h(px(CONTROL_H))
            .px(px(8.0))
            .flex()
            .items_center()
            .rounded(px(RADIUS))
            .whitespace_nowrap()
            .cursor_pointer()
            .when(Some(i) == current, |d| d.bg(p.select))
            .hover(move |s| s.bg(p.hover))
            .on_click(move |_, window, cx| {
                on_toggle(&false, window, cx);
                on_pick(&i, window, cx);
            })
            .child(text)
    });
    let close = on_toggle.clone();
    deferred(
        anchored().snap_to_window_with_margin(px(4.0)).child(
            div()
                .id((id, 0usize))
                .occlude()
                .mt(px(2.0))
                .p(px(4.0))
                .bg(p.raised)
                .border_1()
                .border_color(p.line)
                .rounded(px(6.0))
                .shadow_md()
                .text_size(px(FONT_PX))
                .text_color(p.text)
                .when_some(width, |d, w| d.min_w(px(w)))
                .on_mouse_down_out(move |_: &MouseDownEvent, window, cx| close(&false, window, cx))
                .children(rows),
        ),
    )
    .with_priority(1)
}

struct Chevron {
    colour: Hsla,
    up: bool,
}

impl IntoElement for Chevron {
    type Element = gpui::Canvas<()>;

    fn into_element(self) -> Self::Element {
        let colour = self.colour;
        let tip = if self.up { -2.0 } else { 2.0 };
        canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let c = bounds.center();
                let mut path = PathBuilder::stroke(px(1.3));
                path.move_to(c + point(px(-4.0), px(-tip)));
                path.line_to(c + point(px(0.0), px(tip)));
                path.line_to(c + point(px(4.0), px(-tip)));
                if let Ok(built) = path.build() {
                    window.paint_path(built, colour);
                }
            },
        )
        .w(px(12.0))
        .h(px(12.0))
        .flex_none()
    }
}

pub(crate) fn list_frame(cx: &App) -> Div {
    let p = Palette::of(cx);
    div()
        .bg(p.field)
        .border_1()
        .border_color(p.line)
        .overflow_hidden()
}

pub(crate) fn notice(text: impl Into<SharedString>, error: bool, window: &Window, cx: &App) -> Div {
    let p = Palette::of(cx);
    let tint = if error {
        p.roles.danger()
    } else {
        p.roles.warning()
    };
    div()
        .flex()
        .flex_row()
        .gap(px(6.0))
        .child(div().mt(px(2.0)).child(icon(
            if error {
                "notice-error"
            } else {
                "notice-warning"
            },
            14.0,
            tint,
            window,
            cx,
        )))
        .child(div().flex_1().child(text.into()))
}

pub(crate) fn field_error(text: impl Into<SharedString>, cx: &App) -> Div {
    div().text_color(Palette::of(cx).danger).child(text.into())
}

impl<V: DialogBody + 'static> Focusable for DialogWindowRoot<V> {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.body.read(cx).focus_handle(cx)
    }
}

struct TipView(SharedString);

impl Render for TipView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let p = Palette::of(cx);
        div()
            .max_w(px(360.0))
            .px(px(8.0))
            .py(px(4.0))
            .bg(p.raised)
            .border_1()
            .border_color(p.line)
            .rounded(px(RADIUS))
            .text_size(px(SMALL_FONT_PX))
            .text_color(p.text)
            .child(self.0.clone())
    }
}

pub(crate) fn tip(
    text: impl Into<SharedString>,
) -> impl Fn(&mut Window, &mut App) -> gpui::AnyView + 'static {
    let text: SharedString = text.into();
    move |_, cx| cx.new(|_| TipView(text.clone())).into()
}
