use gpui::{
    App, Bounds, Context, ElementId, InteractiveElement as _, IntoElement as _, KeyDownEvent,
    MouseButton, MouseDownEvent, ParentElement as _, Pixels, Point, SharedString, Stateful,
    Styled as _, Window, div, px,
};
use hikari_a11y::ControlA11yExt as _;
use hikari_i18n::FluentArgs;
use hikari_settings::WindowId;
use hikari_shell::controls::{
    ControlColours, HkTooltip as _, control_focus, focus_outline, tab_focused,
};
use hikari_shell::{
    ContextMenuEvent, ContextMenuSpec, MenuItem, WorkspaceHandle, colour_to_rgba, context_menu_for,
    show_context_menu,
};

use super::{VideoPanelView, active_line_span_ms};
use crate::transport::TransportPalette;

const READOUT_RADIUS: f32 = 2.0;

fn zoom_levels() -> Vec<MenuItem> {
    vec![
        MenuItem::command("GLOBAL_VIDEO_ZOOM_FIT", "main-window-fit-to-panel"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_50", "video-50"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_100", "video-100"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_200", "video-200"),
        MenuItem::command(
            "GLOBAL_VIDEO_ZOOM_DEVICE_PIXELS",
            "main-window-1-1-device-pixels",
        ),
        MenuItem::Separator,
        MenuItem::command("GLOBAL_VIDEO_ZOOM_IN", "main-window-zoom-in"),
        MenuItem::command("GLOBAL_VIDEO_ZOOM_OUT", "main-window-zoom-out"),
    ]
}

fn signed(number: i64, zero: &str) -> String {
    match number {
        0 => zero.to_owned(),
        1.. => format!("+{number}"),
        _ => format!("−{}", number.unsigned_abs()),
    }
}

pub(super) fn active_line_number(shell: WindowId, cx: &App) -> Option<usize> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.active_session_in(shell)?.read(cx).session();
    let row = session.document().row(session.selection().active?)?;
    Some(row + 1)
}

impl VideoPanelView {
    /// Makes a readout a button that a click or Space presses and Tab reaches; a click leaves the
    /// focus where it is.
    pub(super) fn readout_button(
        &self,
        readout: Stateful<gpui::Div>,
        id: &'static str,
        press: fn(&mut Self, Point<Pixels>, &mut Window, &mut Context<Self>),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let docked = !self.is_fullscreen_window(window);
        let focus = control_focus(
            &ElementId::from((ElementId::from(id), "focus")),
            None,
            docked,
            window,
            cx,
        );
        let ring = tab_focused(&focus, window, cx)
            .then(|| focus_outline(READOUT_RADIUS, 0.0, &ControlColours::active(cx)));
        readout
            .relative()
            .track_focus(&focus)
            .children(ring)
            .on_key_down(cx.listener(move |this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key == "space" && !ev.keystroke.modifiers.modified() {
                    if !ev.is_held {
                        press(this, window.mouse_position(), window, cx);
                    }
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    cx.stop_propagation();
                    window.prevent_default();
                    press(this, ev.position, window, cx);
                }),
            )
    }

    pub(super) fn time_tooltip(&self, cx: &App) -> String {
        let mut tip = self.t("video-jump-to", cx).to_string();
        if let Some(key) = self.shortcut_text("GLOBAL_JUMP_TO", cx) {
            tip = format!("{tip} ({key})");
        }
        match self.distance_from_active_line(cx) {
            Some(distance) => format!("{distance}\n{tip}"),
            None => tip,
        }
    }

    fn distance_from_active_line(&self, cx: &App) -> Option<String> {
        let shown_ms = self.frame_pts_ms(self.current_frame, cx)?;
        let (start_ms, end_ms) = active_line_span_ms(self.shell, cx)?;
        let line = active_line_number(self.shell, cx)?;
        let frames = self.current_frame - self.first_frame_at_ms(start_ms, cx);
        let from = |ms: i64| signed(shown_ms - ms / 10 * 10, "0");
        let mut args = FluentArgs::new();
        args.set("arg1", signed(frames, "+0"));
        args.set("arg2", line.to_string());
        args.set("arg3", from(start_ms));
        args.set("arg4", from(end_ms));
        let i18n = self.i18n.read(cx);
        Some(i18n.format("video-frames-from-line-s-start", &args))
    }

    fn open_zoom_menu(
        &mut self,
        pointer: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(host) = context_menu_for(window.window_handle().window_id(), cx) else {
            return;
        };
        let video = cx.entity().downgrade();
        let mut spec = ContextMenuSpec::new(pointer, zoom_levels()).on_activate(
            move |level, _, window, cx| {
                video
                    .update(cx, |video, cx| {
                        video.execute_video_action(level, Some(window), cx)
                    })
                    .unwrap_or(false)
            },
        );
        if let Some(readout) = self.zoom_readout_bounds.get() {
            spec = spec.below(readout);
        }
        if !show_context_menu(window, cx, spec) {
            return;
        }
        let closed = cx.subscribe(&host, |this, _, event: &ContextMenuEvent, cx| {
            if *event == ContextMenuEvent::Closed {
                this.close_zoom_menu(cx);
            }
        });
        self.zoom_menu = Some(closed);
        cx.notify();
    }

    pub(super) fn close_zoom_menu(&mut self, cx: &mut Context<Self>) {
        if self.zoom_menu.take().is_none() {
            return;
        }
        if self.fullscreen {
            self.fullscreen_bar_awake = true;
            self.restart_fullscreen_idle_timer(cx);
        }
        cx.notify();
    }

    pub(super) fn render_zoom_readout(
        &mut self,
        pal: &TransportPalette,
        ink: hikari_theme::Colour,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        let label = self.zoom_label(cx);
        let hover = pal.hover;
        let mut readout = div()
            .id("video-zoom-readout")
            .flex_shrink_0()
            .h(px(24.0))
            .px(px(6.0))
            .flex()
            .items_center()
            .rounded(px(READOUT_RADIUS))
            .text_color(colour_to_rgba(ink))
            .hover(move |s| s.bg(hover))
            .a11y_button(self.t1("video-video-zoom-2fde3857", &label, cx))
            .child(label);
        readout = if self.zoom_menu.is_some() {
            readout.bg(hover)
        } else {
            readout.hk_tooltip(self.t("video-video-zoom-dbfbb2a3", cx))
        };
        let readout = self.readout_button(
            readout,
            "video-zoom-readout",
            Self::open_zoom_menu,
            window,
            cx,
        );
        let drawn = std::rc::Rc::clone(&self.zoom_readout_bounds);
        div()
            .flex_shrink_0()
            .on_children_prepainted(move |children: Vec<Bounds<Pixels>>, _, _| {
                drawn.set(children.first().copied());
            })
            .child(readout.into_any_element())
    }

    pub(super) fn ask_jump_to(&mut self, _: Point<Pixels>, _: &mut Window, cx: &mut Context<Self>) {
        self.open_jump_to(cx);
    }

    pub(super) fn time_accessible_name(&self, time: &str, cx: &App) -> SharedString {
        self.t1("video-video-time-editable", time, cx)
    }
}
