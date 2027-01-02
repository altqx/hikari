use gpui::{Hsla, Rgba, canvas, fill, linear_color_stop, linear_gradient, point, rgba, size};
use hikari_ass::ass_time_text;
use hikari_i18n::FluentArgs;
use hikari_theme::Colour;
use hikari_video::fullscreen::{
    fullscreen_keyframe_ticks, fullscreen_line_input, fullscreen_line_text,
};

use super::chrome_cache::volume_track;
use super::readouts::active_line_number;
use super::*;
use crate::context_menu::escape_key_text;

pub(super) const STRIP_INK: Colour = Colour(0xFFEE_F0F2);
pub(super) const STRIP_INK_MUTED: Colour = Colour(0x9EEE_F0F2);
/// Opens the menu of volume, speed and output device at `x` and `y` of the window.
pub const OUTPUT_MENU_COMMAND: &str = "AUDIO_OUTPUT_MENU";
const STRIP_HOVER: u32 = 0xFFFF_FF1F;
const STRIP_MIN_HEIGHT: f32 = 112.0;
const STRIP_MARGIN_X: f32 = 16.0;
const STRIP_MARGIN_Y: f32 = 12.0;
const STRIP_ROW_HEIGHT: f32 = 34.0;
const STRIP_BUTTON_PADDING: f32 = 7.0;
const STRIP_ICON_SIZE: f32 = 20.0;
const STRIP_VOLUME_WIDTH: f32 = 80.0;
const KEYFRAME_TICK_HEIGHT: f32 = 8.0;

impl VideoPanelView {
    pub(super) fn render_fullscreen_strip(
        &mut self,
        over_video: bool,
        has_video: bool,
        frame_count: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let app_pal = TransportPalette::from_app(cx);
        let pal = TransportPalette {
            text: STRIP_INK,
            muted: colour_to_rgba(STRIP_INK_MUTED),
            hover: rgba(STRIP_HOVER),
            pressed: rgba(STRIP_HOVER),
            ..app_pal
        };
        let times = self.render_strip_times(&app_pal, has_video, frame_count, cx);
        let controls = self.render_strip_controls(&pal, has_video, frame_count, window, cx);
        let mut strip = div()
            .id("video-fullscreen-strip")
            .w_full()
            .flex_shrink_0()
            .flex()
            .flex_col()
            .justify_end()
            .gap(px(6.0))
            .min_h(px(if over_video { 0.0 } else { STRIP_MIN_HEIGHT }))
            .px(px(STRIP_MARGIN_X))
            .py(px(STRIP_MARGIN_Y))
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                this.set_fullscreen_pointer_over_bar(*hovered, cx);
            }))
            .on_scroll(cx.listener(Self::handle_controls_wheel))
            .on_mouse_down(MouseButton::Right, |_, _, cx| cx.stop_propagation())
            .on_mouse_up(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    cx.stop_propagation();
                    this.show_fullscreen_bar_menu(ev.position, window, cx);
                }),
            )
            .child(times)
            .child(controls);
        strip = if over_video {
            strip.bg(linear_gradient(
                180.0,
                linear_color_stop(Hsla::from(rgba(0x0000_0000)), 0.0),
                linear_color_stop(Hsla::from(rgba(0x0000_00D1)), 1.0),
            ))
        } else {
            strip.bg(rgba(0x0000_00FF))
        };
        strip
    }

    fn render_strip_times(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        frame_count: i64,
        cx: &mut Context<Self>,
    ) -> Div {
        let dir = program_direction(cx);
        let (position_ms, length_ms) = self
            .time_and_length_ms(cx)
            .filter(|_| has_video)
            .unwrap_or_default();
        let frame = self.current_frame;
        let ratio = if frame_count > 1 {
            (frame as f32 / (frame_count - 1) as f32).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let ticks_source: Vec<i32> = self.keyframes.iter().map(|&k| k as i32).collect();
        let tick_frames = i32::try_from(frame_count).unwrap_or(i32::MAX);
        let ticks = canvas(
            |_, _, _| {},
            move |bounds: Bounds<Pixels>, _, window, _| {
                let width = f32::from(bounds.size.width).round() as i32;
                let top = bounds.origin.y + (bounds.size.height - px(KEYFRAME_TICK_HEIGHT)) / 2.0;
                for x in fullscreen_keyframe_ticks(&ticks_source, tick_frames, width) {
                    let x = if dir.is_rtl() { width - 1 - x } else { x };
                    window.paint_quad(fill(
                        Bounds::new(
                            point(bounds.origin.x + px(x as f32), top),
                            size(px(1.0), px(KEYFRAME_TICK_HEIGHT)),
                        ),
                        rgba(0xFFFF_FF4D),
                    ));
                }
            },
        )
        .absolute()
        .size_full();
        let mut seek = slider(
            "video-fullscreen-seek",
            ratio,
            has_video,
            self.slider_drag == Some(SliderDrag::Seek),
            &self.seek_bounds,
            dir,
            pal,
        )
        .flex_1()
        .min_w_0()
        .h(px(SEEK_SLIDER_HEIGHT))
        .child(ticks)
        .children(self.chapter_marks(frame_count, dir, pal, cx));
        seek = self.seek_bar_value(seek, has_video, frame_count, cx);
        if has_video {
            seek = seek.on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _window, cx| {
                    this.begin_slider_drag(SliderDrag::Seek, ev.position.x, cx);
                }),
            );
        }
        let time_label = |text: String| {
            div()
                .flex_shrink_0()
                .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                .text_size(px(12.0))
                .text_color(colour_to_rgba(STRIP_INK_MUTED))
                .child(text)
        };
        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(10.0))
            .w_full()
            .child(time_label(ass_time_text(position_ms.max(0))))
            .child(seek)
            .child(time_label(ass_time_text(length_ms.max(0))))
    }

    fn render_strip_controls(
        &mut self,
        pal: &TransportPalette,
        has_video: bool,
        frame_count: i64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Div {
        let frame = self.current_frame;
        let (play_role, play_text) = if self.playing {
            ("media-pause", self.t("video-pause", cx))
        } else {
            ("media-play", self.t("video-play", cx))
        };
        let dir = program_direction(cx);
        let centred = div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .gap(px(2.0))
            .flex_shrink_0()
            .child(self.strip_action_button(
                "video-fullscreen-prev-frame",
                "frame-previous",
                self.t("video-previous-frame", cx),
                has_video && frame > 0,
                "GLOBAL_PREVIOUS_FRAME",
                window,
                cx,
            ))
            .child(self.strip_action_button(
                "video-fullscreen-play",
                play_role,
                play_text,
                has_video,
                "VIDEO_PLAY_PAUSE",
                window,
                cx,
            ))
            .child(self.strip_action_button(
                "video-fullscreen-next-frame",
                "frame-next",
                self.t("video-next-frame", cx),
                has_video && frame + 1 < frame_count,
                "GLOBAL_NEXT_FRAME",
                window,
                cx,
            ))
            .child(self.strip_action_button(
                "video-fullscreen-play-line",
                "play-line",
                self.t("video-play-the-current-line", cx),
                has_video,
                "GLOBAL_PLAY_ACTUAL_LINE",
                window,
                cx,
            ))
            .child(self.strip_action_button(
                "video-fullscreen-stop",
                "media-stop",
                self.t("video-stop", cx),
                has_video,
                "VIDEO_STOP",
                window,
                cx,
            ))
            .child(
                margin_before(div(), 10.0, dir).child(self.render_time_field(
                    pal,
                    TimeFieldProps {
                        ink: STRIP_INK,
                        row_id: "video-fullscreen-time-row",
                        field_id: "video-fullscreen-time-field",
                        time_id: "video-fullscreen-time",
                        editable_here: self.fullscreen,
                        text_size: super::jump_to::TIME_TEXT_SIZE,
                    },
                    has_video,
                    window,
                    cx,
                )),
            );

        let mut trailing = div().flex().flex_row_for(dir).items_center().gap(px(2.0));
        if has_video {
            trailing = trailing.child(self.render_zoom_readout(pal, STRIP_INK, window, cx));
        }
        trailing = trailing
            .child(self.strip_typeset_button(window, cx))
            .child(self.strip_speaker_button(has_video, window, cx))
            .child(volume_track(
                cx.weak_entity(),
                self.volume_snapshot(has_video, cx),
                &self.volume_bounds,
                STRIP_VOLUME_WIDTH,
                self.t("video-volume", cx),
                pal,
            ))
            .child(self.strip_action_button(
                "video-fullscreen-exit",
                "fullscreen-exit",
                self.t("video-leave-full-screen", cx),
                true,
                "VIDEO_FULL_SCREEN",
                window,
                cx,
            ));

        div()
            .flex()
            .flex_row_for(dir)
            .items_center()
            .w_full()
            .h(px(STRIP_ROW_HEIGHT))
            .child(
                div().flex_1().min_w_0().child(
                    margin_before(div(), 16.0, dir.flipped()).child(self.render_strip_line(cx)),
                ),
            )
            .child(centred)
            .child(div().flex_1().flex().justify_end_for(dir).child(trailing))
    }

    fn render_strip_line(&self, cx: &App) -> Div {
        let muted = colour_to_rgba(STRIP_INK_MUTED);
        let row = div()
            .flex()
            .flex_row_for(program_direction(cx))
            .items_center()
            .gap(px(8.0))
            .min_w_0()
            .overflow_hidden()
            .whitespace_nowrap();
        match strip_line(self.shell, cx) {
            Some((number, text)) => row
                .child(
                    div()
                        .flex_shrink_0()
                        .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                        .text_color(muted)
                        .child(number.to_string()),
                )
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .text_color(colour_to_rgba(STRIP_INK))
                        .child(text),
                ),
            None => row.child(
                div()
                    .min_w_0()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(muted)
                    .child(self.t("video-no-line-at-this-time", cx)),
            ),
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn strip_action_button(
        &self,
        id: &'static str,
        role: &str,
        text: SharedString,
        enabled: bool,
        action: &'static str,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let tip = self.strip_tip(&text, action, cx);
        let button = strip_button(id, role, text, None, enabled, window, cx).hk_tooltip(tip);
        if !enabled {
            return button;
        }
        button.on_mouse_down(
            MouseButton::Left,
            cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                cx.stop_propagation();
                if !this.trigger_button_gesture(action, ev.modifiers, ev.position, window, cx) {
                    this.run_transport_action(action, window, cx);
                }
            }),
        )
    }

    fn strip_typeset_button(&self, window: &Window, cx: &mut Context<Self>) -> Stateful<Div> {
        let label = self.t("video-typeset", cx);
        let tip = self
            .t("video-typeset-switch-to-full-screen", cx)
            .to_string();
        strip_button(
            "video-fullscreen-typeset",
            "tool-position",
            label.clone(),
            Some(label),
            true,
            window,
            cx,
        )
        .hk_tooltip(tip)
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _window, cx| {
                cx.stop_propagation();
                this.fullscreen_mode = FullscreenMode::Typesetting;
                cx.notify();
            }),
        )
    }

    fn strip_speaker_button(
        &self,
        has_video: bool,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let (role, text) = if is_muted(cx) {
            ("volume-muted", self.t("video-unmute", cx))
        } else {
            ("volume", self.t("video-mute", cx))
        };
        let mut args = FluentArgs::new();
        args.set("arg1", text.to_string());
        let tip = self
            .i18n
            .read(cx)
            .runtime()
            .format("video-wheel-volume-right-click-output", &args);
        let button = strip_button(
            "video-fullscreen-speaker",
            role,
            text,
            None,
            has_video,
            window,
            cx,
        )
        .hk_tooltip(tip);
        if !has_video {
            return button;
        }
        button
            .on_mouse_down(
                MouseButton::Left,
                |_: &MouseDownEvent, _window: &mut Window, cx: &mut App| {
                    cx.stop_propagation();
                    set_muted(!is_muted(cx), cx);
                },
            )
            .on_mouse_up(
                MouseButton::Right,
                |ev: &MouseUpEvent, window: &mut Window, cx: &mut App| {
                    cx.stop_propagation();
                    let at =
                        json!({ "x": f32::from(ev.position.x), "y": f32::from(ev.position.y) });
                    let _ = CommandRegistry::dispatch_global(
                        OUTPUT_MENU_COMMAND,
                        &at,
                        Some(window),
                        cx,
                    );
                },
            )
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
                cx.stop_propagation();
                let steps = whole_notches(&mut this.wheel_rest, wheel_notches(ev).1);
                this.step_volume(steps, cx);
            }))
    }

    fn strip_tip(&self, text: &str, action: &str, cx: &App) -> String {
        let i18n = self.i18n.read(cx);
        let key = self
            .shortcut_text(action, cx)
            .or_else(|| (action == "VIDEO_FULL_SCREEN").then(|| escape_key_text(i18n.runtime())));
        let hint = i18n.get("hotkeys-shift-click-to-set-a");
        match key {
            Some(key) => format!("{text} ({key})\n{hint}"),
            None => format!("{text}\n{hint}"),
        }
    }
}

fn strip_button(
    id: &'static str,
    role: &str,
    text: SharedString,
    label: Option<SharedString>,
    enabled: bool,
    window: &Window,
    cx: &App,
) -> Stateful<Div> {
    let ink = colour_to_rgba(STRIP_INK);
    let mut content = div()
        .flex()
        .flex_row_for(program_direction(cx))
        .items_center()
        .gap(px(6.0))
        .children(icon(
            role,
            STRIP_ICON_SIZE,
            STRIP_INK,
            STRIP_INK,
            window,
            cx,
        ))
        .children(label.map(|label| div().whitespace_nowrap().text_color(ink).child(label)));
    if !enabled {
        content = content.opacity(0.38);
    }
    let mut button = div()
        .id(id)
        .flex_shrink_0()
        .h(px(STRIP_ROW_HEIGHT))
        .min_w(px(STRIP_ROW_HEIGHT))
        .px(px(STRIP_BUTTON_PADDING))
        .rounded(px(4.0))
        .flex()
        .items_center()
        .justify_center()
        .child(content);
    if enabled {
        let hover: Rgba = rgba(STRIP_HOVER);
        button = button
            .hover(move |s| s.bg(hover))
            .active(move |s| s.bg(hover));
    }
    hikari_a11y::ControlA11yExt::a11y_button(button, text)
}

fn strip_line(shell: WindowId, cx: &App) -> Option<(usize, String)> {
    let session = shown_session(shell, cx)?.read(cx).session();
    let line = session.document().line(session.selection().active?)?;
    let text = String::from_utf8_lossy(&line.text);
    Some((
        active_line_number(shell, cx)?,
        fullscreen_line_text(fullscreen_line_input(&text)),
    ))
}
