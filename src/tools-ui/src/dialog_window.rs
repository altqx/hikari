use std::collections::HashMap;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Div, Focusable, Global,
    IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, SharedString, Size, Styled as _,
    TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions, canvas, div, prelude::*, px,
    size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::{
    IntMargins, IntRect, IntSize, active_theme, centred_dialog_rect, colour_to_rgba,
};

use crate::qt_controls::FONT_PX;

pub const BODY_MARGIN: f32 = 24.0;
pub const BODY_SPACING: f32 = 12.0;
pub const FOOTER_SPACING: f32 = 8.0;

#[derive(Default)]
struct OpenDialogs(HashMap<&'static str, AnyWindowHandle>);

impl Global for OpenDialogs {}

pub struct DialogWindowSpec {
    pub id: &'static str,
    pub title: SharedString,
    pub size: Size<Pixels>,
    pub modal: bool,
    pub resizable: bool,
}

fn int_rect(bounds: Bounds<Pixels>) -> IntRect {
    IntRect::new(
        f32::from(bounds.origin.x).round() as i32,
        f32::from(bounds.origin.y).round() as i32,
        f32::from(bounds.size.width).round() as i32,
        f32::from(bounds.size.height).round() as i32,
    )
}

fn placement(
    opener: Option<&mut Window>,
    natural: Size<Pixels>,
    cx: &App,
) -> Option<Bounds<Pixels>> {
    let opener = opener?;
    let opener_rect = int_rect(opener.bounds());
    let screen = opener
        .display(cx)
        .map(|d| int_rect(d.bounds()))
        .unwrap_or(opener_rect);
    let rect = centred_dialog_rect(
        opener_rect,
        IntSize::new(
            f32::from(natural.width).ceil() as i32,
            f32::from(natural.height).ceil() as i32,
        ),
        screen,
        IntMargins::ZERO,
    );
    Some(Bounds::new(
        gpui::point(px(rect.x as f32), px(rect.y as f32)),
        size(px(rect.width as f32), px(rect.height as f32)),
    ))
}

pub fn is_dialog_open(id: &str, cx: &App) -> bool {
    cx.try_global::<OpenDialogs>()
        .is_some_and(|open| open.0.contains_key(id))
}

/// Opens `spec` as a Qt-style top-level dialog, or raises it when that dialog is already open.
pub fn open_dialog_window<V: Render + Focusable>(
    spec: DialogWindowSpec,
    opener: Option<&mut Window>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> bool {
    if let Some(handle) = cx
        .try_global::<OpenDialogs>()
        .and_then(|open| open.0.get(spec.id).copied())
    {
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return false;
        }
        cx.default_global::<OpenDialogs>().0.remove(spec.id);
    }
    let bounds = placement(opener, spec.size, cx);
    let options = WindowOptions {
        window_bounds: bounds.map(WindowBounds::Windowed),
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title.clone()),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: if spec.modal {
            WindowKind::Dialog
        } else {
            WindowKind::Floating
        },
        is_movable: true,
        is_resizable: spec.resizable,
        is_minimizable: false,
        ..Default::default()
    };
    let id = spec.id;
    let opened = cx.open_window(options, move |window, cx| {
        let view = cx.new(|cx| build(window, cx));
        let focus = view.read(cx).focus_handle(cx);
        hikari_shell::controls::focus_as_tab(&focus, window, cx);
        let window_id = window.window_handle().window_id();
        cx.on_window_closed(move |cx, closed| {
            if closed == window_id {
                let open = cx.default_global::<OpenDialogs>();
                if open.0.get(id).is_some_and(|h| h.window_id() == window_id) {
                    open.0.remove(id);
                }
            }
        })
        .detach();
        view
    });
    cx.spawn(async move |cx| {
        if let Ok(handle) = opened.await {
            cx.update(|cx| {
                cx.default_global::<OpenDialogs>()
                    .0
                    .insert(id, handle.into());
            });
        }
    })
    .detach();
    true
}

pub fn close_dialog_window(window: &mut Window) {
    window.remove_window();
}

/// Lays out a dialog body and footer like qt-final `DialogWindow.qml`, sizing the window height to
/// the content so collapsible sections grow and shrink it.
pub struct DialogLayout {
    width: Pixels,
    body: Vec<AnyElement>,
    leading: Vec<AnyElement>,
    buttons: Vec<AnyElement>,
    footer_rule: bool,
    flush: bool,
    fill: bool,
}

impl DialogLayout {
    pub fn new(width: f32) -> Self {
        Self {
            width: px(width),
            body: Vec::new(),
            leading: Vec::new(),
            buttons: Vec::new(),
            footer_rule: false,
            flush: false,
            fill: false,
        }
    }

    pub fn child(mut self, child: impl IntoElement) -> Self {
        self.body.push(child.into_any_element());
        self
    }

    pub fn children(mut self, children: impl IntoIterator<Item = AnyElement>) -> Self {
        self.body.extend(children);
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

    pub fn footer_rule(mut self) -> Self {
        self.footer_rule = true;
        self
    }

    pub fn flush(mut self) -> Self {
        self.flush = true;
        self
    }

    /// Fills a resizable window instead of sizing the window to the content.
    pub fn fill(mut self) -> Self {
        self.fill = true;
        self
    }

    pub fn render<V: 'static>(
        self,
        title: SharedString,
        window: &mut Window,
        cx: &mut Context<V>,
        on_escape: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
        on_enter: impl Fn(&mut V, &mut Window, &mut Context<V>) + 'static,
    ) -> Div {
        let roles = active_theme(cx).roles;
        let has_footer = !self.buttons.is_empty() || !self.leading.is_empty();
        let footer_margin = if self.footer_rule { 20.0 } else { 24.0 };
        let margin = if self.flush { 0.0 } else { BODY_MARGIN };
        let width = self.width;
        let viewport = window.viewport_size();
        let fill = self.fill;
        let mut column = div()
            .id("dialog-column")
            .a11y_dialog(title, false, false)
            .flex()
            .flex_col();
        if fill {
            column = column.size_full();
        } else {
            column = column.w(width).child(
                canvas(
                    move |bounds, window, _| {
                        let wanted = size(width, bounds.size.height.ceil());
                        if (wanted.height - viewport.height).abs() > px(0.5)
                            || (wanted.width - viewport.width).abs() > px(0.5)
                        {
                            window.on_next_frame(move |window, _| window.resize(wanted));
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        }
        column = column.child(
            div()
                .flex()
                .flex_col()
                .when(fill, |d| d.flex_1().min_h(px(0.0)))
                .gap(px(BODY_SPACING))
                .px(px(margin))
                .pt(px(if self.flush { 12.0 } else { margin }))
                .children(self.body),
        );
        if has_footer {
            if self.footer_rule {
                column = column.child(
                    div()
                        .when(!self.flush, |d| d.mt(px(footer_margin)))
                        .h(px(1.0))
                        .w_full()
                        .bg(colour_to_rgba(roles.line())),
                );
            }
            column = column.child(
                div()
                    .flex()
                    .flex_row()
                    .items_center()
                    .gap(px(FOOTER_SPACING))
                    .px(px(BODY_MARGIN))
                    .py(px(footer_margin))
                    .children(self.leading)
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_row()
                            .gap(px(FOOTER_SPACING))
                            .children(self.buttons),
                    ),
            );
        } else {
            column = column.child(div().h(px(24.0)));
        }
        div()
            .relative()
            .size_full()
            .font_family(crate::qt_controls::ui_font_family(cx))
            .text_size(px(FONT_PX))
            .line_height(px(16.0))
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                match ks.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        on_escape(this, window, cx);
                    }
                    "enter" if !ks.modifiers.control && !ks.modifiers.alt => {
                        cx.stop_propagation();
                        on_enter(this, window, cx);
                    }
                    "tab" => {
                        cx.stop_propagation();
                        if ks.modifiers.shift {
                            window.focus_prev(cx);
                        } else {
                            window.focus_next(cx);
                        }
                    }
                    _ => {}
                }
            }))
            .child(column)
    }
}
