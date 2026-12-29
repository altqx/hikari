use std::collections::HashMap;

use gpui::{
    AnyElement, AnyWindowHandle, App, AppContext as _, Bounds, Context, Div, Entity, Focusable,
    Global, IntoElement, KeyDownEvent, ParentElement as _, Pixels, Render, ScrollHandle,
    SharedString, Size, Styled as _, Window, WindowBounds, WindowId, WindowKind, WindowOptions,
    canvas, div, prelude::*, px, relative, size,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_i18n::FluentArgs;
use hikari_shell::controls::{ScrollBar, mark_focused_as_tab, push_button_focused};
use hikari_shell::{
    CommandError, DIALOG_MARGIN_PX, FramedView, FramedWindowSpec, IntMargins, IntRect, IntSize,
    LocaleDirectionExt as _, LogSeverity, SettingsEntity, SettingsHandle, UiFontStyled as _,
    WorkspaceEntity, WorkspaceHandle, active_theme, centred_dialog_rect, colour_to_rgba,
    dialog_top_margin, int_rect, log_notice, new_dialog_size, open_framed_window,
    program_direction, title_bar_height,
};

use crate::with_app_i18n;

pub const BODY_MARGIN: f32 = 24.0;
pub const BODY_SPACING: f32 = 12.0;
pub const FOOTER_SPACING: f32 = 8.0;
// MUST KILL: GPUI rounds x.5 px edges down and QtQuick rounds them up; this nudge, a share of the window height because GPUI rounds offsets given in px, turns x.5 into "up".
const HALF_PIXELS_ROUND_UP: f32 = 0.000_02;

pub(crate) fn workspace_and_settings(
    cx: &App,
) -> Result<(Entity<WorkspaceEntity>, Entity<SettingsEntity>), CommandError> {
    let workspace = cx
        .try_global::<WorkspaceHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("workspace unavailable".into()))?;
    let settings = cx
        .try_global::<SettingsHandle>()
        .map(|h| h.0.clone())
        .ok_or_else(|| CommandError::Execution("settings unavailable".into()))?;
    Ok((workspace, settings))
}

#[derive(Default)]
struct OpenDialogs(HashMap<&'static str, AnyWindowHandle>);

impl Global for OpenDialogs {}

/// What each open dialog was opened over.
#[derive(Default)]
struct DialogPlaces(HashMap<WindowId, DialogPlace>);

impl Global for DialogPlaces {}

#[derive(Clone, Copy)]
struct DialogPlace {
    opener: IntRect,
    screen: IntRect,
    fitted: bool,
}

impl DialogPlace {
    fn over(opener: &mut Window, cx: &App) -> Self {
        let bounds = int_rect(opener.bounds());
        let screen = opener
            .display(cx)
            .map_or(bounds, |display| int_rect(display.visible_bounds()));
        Self {
            opener: bounds,
            screen,
            fitted: false,
        }
    }

    fn centred(&self, natural: Size<Pixels>) -> Bounds<Pixels> {
        let rect = centred_dialog_rect(
            self.opener,
            IntSize::new(
                f32::from(natural.width).ceil() as i32,
                f32::from(natural.height).ceil() as i32,
            ),
            self.screen,
            IntMargins::ZERO,
        );
        Bounds::new(
            gpui::point(px(rect.x as f32), px(rect.y as f32)),
            size(px(rect.width as f32), px(rect.height as f32)),
        )
    }

    fn widest(&self) -> Pixels {
        px((self.screen.width - 2 * DIALOG_MARGIN_PX).max(1) as f32)
    }

    fn tallest(&self) -> Pixels {
        px((self.screen.height - 2 * DIALOG_MARGIN_PX).max(1) as f32)
    }
}

/// The place of a dialog whose contents are measured for the first time.
fn first_fit(window: &Window, cx: &mut App) -> Option<DialogPlace> {
    let places = cx.default_global::<DialogPlaces>();
    let place = places.0.get_mut(&window.window_handle().window_id())?;
    (!std::mem::replace(&mut place.fitted, true)).then_some(*place)
}

pub struct DialogWindowSpec {
    pub id: &'static str,
    pub title: SharedString,
    pub size: Size<Pixels>,
    pub modal: bool,
    pub resizable: bool,
    /// The body brings its own margins, as qt-final's `flush`.
    pub flush: bool,
    /// Focus the first control without Qt's `TabFocusReason`, so no ring shows: for dialogs whose
    /// qt-final `open()` refocuses it with a bare `forceActiveFocus()` after `DialogWindow.qml`'s
    /// Tab-reason focus.
    pub plain_initial_focus: bool,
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
) {
    open_dialog_view(spec, opener, cx, move |window, cx| {
        cx.new(|cx| build(window, cx))
    });
}

/// [`open_dialog_window`] for a view that may outlive its window.
pub(crate) fn open_dialog_view<V: Render + Focusable>(
    spec: DialogWindowSpec,
    opener: Option<&mut Window>,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
) {
    if let Some(handle) = cx
        .try_global::<OpenDialogs>()
        .and_then(|open| open.0.get(spec.id).copied())
    {
        if handle
            .update(cx, |_, window, _| window.activate_window())
            .is_ok()
        {
            return;
        }
        cx.default_global::<OpenDialogs>().0.remove(spec.id);
    }
    let place = opener.map(|opener| DialogPlace::over(opener, cx));
    let size = new_dialog_size(spec.size, spec.flush, cx);
    let options = WindowOptions {
        window_bounds: place.map(|place| WindowBounds::Windowed(place.centred(size))),
        focus: true,
        show: true,
        kind: if spec.modal {
            WindowKind::Dialog
        } else {
            WindowKind::Floating
        },
        is_movable: true,
        is_minimizable: false,
        ..Default::default()
    };
    let id = spec.id;
    let title = spec.title;
    let plain_initial_focus = spec.plain_initial_focus;
    let framed = FramedWindowSpec {
        id,
        title: title.clone(),
        resizable: spec.resizable,
        closable: true,
    };
    let opened = open_framed_window(framed, options, cx, move |window, cx| {
        let window_id = window.window_handle().window_id();
        if let Some(place) = place {
            cx.default_global::<DialogPlaces>()
                .0
                .insert(window_id, place);
        }
        let view = build(window, cx);
        view.update(cx, |_, cx| {
            cx.on_focus_lost(window, |view, window, cx| {
                window.focus(&view.focus_handle(cx), cx);
            })
            .detach();
        });
        let focus = view.read(cx).focus_handle(cx);
        if plain_initial_focus {
            window.focus(&focus, cx);
        } else {
            hikari_shell::controls::focus_as_tab(&focus, window, cx);
        }
        cx.on_window_closed(move |cx, closed| {
            if closed == window_id {
                cx.default_global::<DialogPlaces>().0.remove(&window_id);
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
        let opened = opened.await;
        cx.update(|cx| match opened {
            Ok(handle) => {
                cx.default_global::<OpenDialogs>()
                    .0
                    .insert(id, handle.into());
            }
            Err(error) => report_unopened(&title, &error.to_string(), cx),
        });
    })
    .detach();
}

fn report_unopened(title: &str, reason: &str, cx: &mut App) {
    let mut args = FluentArgs::new();
    args.set("arg1", title);
    let headline = with_app_i18n(cx, |i| {
        i.format("documents-could-not-open-nothing-was", &args)
    });
    log_notice(cx, LogSeverity::Error, headline, reason);
}

pub(crate) fn open_dialog_of<V: 'static>(id: &str, cx: &App) -> Option<FramedView<V>> {
    let window = cx.try_global::<OpenDialogs>()?.0.get(id).copied()?;
    FramedView::in_window(window, cx)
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
    fit_width: bool,
    scroll: Option<ScrollHandle>,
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
            fit_width: false,
            scroll: None,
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

    /// Makes the window as wide as its widest row, like a qt-final dialog's `naturalWidth`; the
    /// width given to [`Self::new`] is then not used. Text that wraps must ask for a width of its own.
    pub fn fit_width(mut self) -> Self {
        self.fit_width = true;
        self
    }

    /// Scrolls the content of a dialog that would be taller than its screen; the buttons stay.
    pub fn scrolls(mut self, scroll: &ScrollHandle) -> Self {
        self.scroll = Some(scroll.clone());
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
        let dir = program_direction(cx);
        let has_footer = !self.buttons.is_empty() || !self.leading.is_empty();
        let footer_margin = if self.footer_rule { 20.0 } else { 24.0 };
        let margin = if self.flush { 0.0 } else { BODY_MARGIN };
        let width = self.width;
        let viewport = window.viewport_size();
        let bar = title_bar_height(window, cx);
        let top = if self.flush {
            px(12.0)
        } else {
            dialog_top_margin(window, cx)
        };
        let (fill, fit_width) = (self.fill, self.fit_width);
        let place = (cx.try_global::<DialogPlaces>())
            .and_then(|places| places.0.get(&window.window_handle().window_id()))
            .copied();
        let mut column = div()
            .id("dialog-column")
            .a11y_dialog(title, false, false)
            .flex()
            .flex_col();
        if fill {
            column = column.size_full();
        } else {
            column = if fit_width {
                column
                    .flex_none()
                    .when_some(place, |column, place| column.max_w(place.widest()))
            } else {
                column.w(width)
            };
            column = column.child(
                canvas(
                    move |bounds, window, cx| {
                        let width = if fit_width {
                            bounds.size.width.ceil()
                        } else {
                            width
                        };
                        let wanted = size(width, bounds.size.height.ceil() + bar);
                        let place = fit_width.then(|| first_fit(window, cx)).flatten();
                        if (wanted.height - viewport.height).abs() > px(0.5)
                            || (wanted.width - viewport.width).abs() > px(0.5)
                        {
                            window.on_next_frame(move |window, cx| {
                                if let Some(place) = place {
                                    window.resize(wanted);
                                    window.set_position(place.centred(wanted).origin);
                                } else {
                                    hikari_dock::resize_on_screen(window, wanted, cx);
                                }
                            });
                        }
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .inset_0(),
            );
        }
        let body = div()
            .flex()
            .flex_col()
            .gap(px(BODY_SPACING))
            .px(px(margin))
            .pt(top)
            .children(self.body);
        column = match self.scroll {
            Some(scroll) => column
                .when_some(place, |column, place| column.max_h(place.tallest() - bar))
                .child(
                    div()
                        .relative()
                        .flex()
                        .flex_col()
                        .min_h_0()
                        .child(
                            div()
                                .id("dialog-body")
                                .min_h_0()
                                .overflow_y_scroll()
                                .track_scroll(&scroll)
                                .child(body),
                        )
                        .child(
                            div()
                                .absolute()
                                .top_0()
                                .end_for(dir, px(0.0))
                                .h_full()
                                .child(ScrollBar::vertical("dialog-body-bar", &scroll)),
                        ),
                ),
            None => column.child(body.when(fill, |body| body.flex_1().min_h_0())),
        };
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
                    .flex_row_for(dir)
                    .items_center()
                    .gap(px(FOOTER_SPACING))
                    .px(px(BODY_MARGIN))
                    .py(px(footer_margin))
                    .children(self.leading)
                    .child(div().flex_1())
                    .child(
                        div()
                            .flex()
                            .flex_row_for(dir)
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
            .when(fit_width, |d| d.flex().items_start())
            .ui_font(cx)
            .text_align_for(dir)
            .bg(colour_to_rgba(roles.panel()))
            .text_color(colour_to_rgba(roles.text()))
            .on_key_down(cx.listener(move |this, event: &KeyDownEvent, window, cx| {
                let ks = &event.keystroke;
                match ks.key.as_str() {
                    "escape" => {
                        cx.stop_propagation();
                        on_escape(this, window, cx);
                    }
                    "enter"
                        if !ks.modifiers.control
                            && !ks.modifiers.alt
                            && !push_button_focused(window, cx) =>
                    {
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
                        mark_focused_as_tab(window, cx);
                    }
                    _ => {}
                }
            }))
            .child(column.relative().top(relative(HALF_PIXELS_ROUND_UP)))
    }
}
