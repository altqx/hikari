use gpui::{
    App, AppContext as _, Context, Entity, InteractiveElement as _, IntoElement,
    ParentElement as _, Render, SharedString, Stateful, Styled as _, Subscription, WeakEntity,
    Window, div, px,
};
use gpui_component::input::{Input, InputEvent, InputState};
use hikari_grid_core::{JumpTarget, jump_frame, parse_jump_target};
use hikari_shell::controls::BODY_TEXT;
use hikari_shell::{
    LocaleDirectionExt as _, TEXT_INPUT_KEY_CONTEXT, active_theme, colour_to_rgba,
    program_direction, with_text_menu,
};

use super::{TimeFieldProps, VideoPanelView};
use crate::transport::{TransportPalette, icon};

pub(super) const TIME_TEXT_SIZE: f32 = 20.0;

pub(super) fn time_line_height(text_size: f32) -> f32 {
    (text_size * 1.35).round()
}

pub(super) struct TypesettingTime(pub WeakEntity<VideoPanelView>);

impl Render for TypesettingTime {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let pal = TransportPalette::from_app(cx);
        let field = self.0.update(cx, |panel, cx| {
            let props = TimeFieldProps {
                ink: pal.text,
                row_id: "fullscreen-typesetting-time-row",
                field_id: "fullscreen-typesetting-time-field",
                time_id: "fullscreen-typesetting-time",
                editable_here: panel.fullscreen,
                text_size: BODY_TEXT,
            };
            let has_video = panel.has_video(cx);
            panel
                .render_time_field(&pal, props, has_video, window, cx)
                .into_any_element()
        });
        div().children(field.ok())
    }
}

#[derive(Default)]
pub(super) enum JumpToField {
    #[default]
    Closed,
    Asked,
    Open {
        input: Entity<InputState>,
        error: Option<SharedString>,
        _events: Subscription,
    },
}

impl VideoPanelView {
    pub fn is_jump_to_open(&self) -> bool {
        !matches!(self.jump_to, JumpToField::Closed)
    }

    /// Turns the shown time into a text field, in the window that shows the panel.
    pub fn open_jump_to(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_video(cx) {
            return false;
        }
        self.jump_to = JumpToField::Asked;
        if self.fullscreen {
            self.wake_fullscreen_bar(cx);
        }
        cx.notify();
        true
    }

    pub(super) fn show_asked_jump_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.jump_to, JumpToField::Asked)
            || self.is_fullscreen_window(window) != self.fullscreen
        {
            return;
        }
        let time = self.timecode_text();
        let input = cx.new(|cx| InputState::new(window, cx).default_value(time));
        let events =
            cx.subscribe_in(
                &input,
                window,
                |this, _, event: &InputEvent, window, cx| match event {
                    InputEvent::Change => this.set_jump_to_error(None, cx),
                    InputEvent::PressEnter { .. } => this.submit_jump_to(window, cx),
                    InputEvent::Blur => this.close_jump_to(cx),
                    InputEvent::Focus => {}
                },
            );
        self.jump_to = JumpToField::Open {
            input: input.clone(),
            error: None,
            _events: events,
        };
        window.defer(cx, move |window, cx| {
            input.update(cx, |input, cx| {
                input.focus(window, cx);
                input.select_all(window, cx);
            });
        });
    }

    fn set_jump_to_error(&mut self, message: Option<SharedString>, cx: &mut Context<Self>) {
        if let JumpToField::Open { error, .. } = &mut self.jump_to
            && *error != message
        {
            *error = message;
            cx.notify();
        }
    }

    fn jump_to_error(&self) -> Option<SharedString> {
        match &self.jump_to {
            JumpToField::Open { error, .. } => error.clone(),
            _ => None,
        }
    }

    fn close_jump_to(&mut self, cx: &mut Context<Self>) {
        if !self.is_jump_to_open() {
            return;
        }
        self.jump_to = JumpToField::Closed;
        if self.fullscreen {
            self.fullscreen_bar_awake = true;
            self.restart_fullscreen_idle_timer(cx);
        }
        cx.notify();
    }

    pub(super) fn leave_jump_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_jump_to(cx);
        let focus = if self.is_fullscreen_window(window) {
            &self.fullscreen_focus_handle
        } else {
            &self.focus_handle
        };
        window.focus(focus, cx);
    }

    fn submit_jump_to(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let JumpToField::Open { input, .. } = &self.jump_to else {
            return;
        };
        let text = input.read(cx).value();
        let Some(target) = parse_jump_target(&text) else {
            let message = self.t2(
                "video-not-a-time-or-frame",
                text.trim(),
                &self.timecode_text(),
                cx,
            );
            self.set_jump_to_error(Some(message), cx);
            return;
        };
        let frame = self.resolve_jump(target, cx).map_or(0, |(frame, _)| frame);
        self.leave_jump_to(window, cx);
        self.stop_at_frame(frame, window, cx);
    }

    /// The frame `target` leads to and the time it starts at in ms; `None` without a video.
    pub fn resolve_jump(&self, target: JumpTarget, cx: &App) -> Option<(i64, i64)> {
        let frame_count = self.active_meta(cx)?.frame_count;
        let time_of = |frame| self.frame_pts_ms(frame, cx).unwrap_or(0);
        let frame_at = |ms| {
            let after = self.first_frame_at_ms(ms, cx);
            if after > 0 && time_of(after) > ms {
                after - 1
            } else {
                after
            }
        };
        let shown = self.shown_frame(cx).unwrap_or(0);
        let frame = jump_frame(target, frame_count, shown, frame_at, time_of);
        Some((frame, time_of(frame)))
    }

    pub fn stop_at_frame(&mut self, frame: i64, window: &mut Window, cx: &mut Context<Self>) {
        if self.playing {
            self.toggle_play_pause(window, cx);
        }
        self.seek_to_frame(frame, cx);
    }

    pub(super) fn render_jump_to(
        &self,
        pal: &TransportPalette,
        props: TimeFieldProps,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<Stateful<gpui::Div>> {
        let JumpToField::Open { input, error, .. } = &self.jump_to else {
            return None;
        };
        if !props.editable_here {
            return None;
        }
        let line_height = time_line_height(props.text_size);
        let roles = active_theme(cx).roles;
        let edge = if error.is_some() {
            roles.danger()
        } else {
            roles.focus()
        };
        let field = Input::new(input)
            .appearance(false)
            .px(px(0.0))
            .py(px(0.0))
            .size_full()
            .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
            .text_size(px(props.text_size))
            .h(px(line_height))
            .line_height(px(line_height))
            .selection_colors(
                colour_to_rgba(roles.accent()),
                colour_to_rgba(roles.on_accent()),
            )
            .text_color(colour_to_rgba(roles.text()))
            .aria_label(self.t("video-jump-to", cx));
        let frame = with_text_menu(div().id(props.field_id), input, window, cx);
        Some(
            frame
                .key_context(TEXT_INPUT_KEY_CONTEXT)
                .relative()
                .px(px(4.0))
                .py(px(2.0))
                .rounded(px(2.0))
                .border_1()
                .border_color(colour_to_rgba(edge))
                .bg(pal.field)
                .font_family(hikari_theme::DEFAULT_MONO_FONT_FAMILY)
                .text_size(px(props.text_size))
                .line_height(px(line_height))
                .child(div().invisible().child(self.timecode_text()))
                .child(
                    div()
                        .absolute()
                        .inset_0()
                        .px(px(4.0))
                        .py(px(2.0))
                        .child(field),
                ),
        )
    }

    pub(super) fn render_jump_to_error(
        &self,
        window: &Window,
        cx: &Context<Self>,
    ) -> Option<impl IntoElement + use<>> {
        let message = self.jump_to_error().filter(|_| !self.fullscreen)?;
        let danger = active_theme(cx).roles.danger();
        Some(
            div()
                .id("video-jump-error")
                .flex()
                .flex_row_for(program_direction(cx))
                .items_center()
                .gap(px(4.0))
                .w_full()
                .text_color(colour_to_rgba(danger))
                .children(icon("notice-warning", 16.0, danger, danger, window, cx))
                .child(div().flex_1().min_w_0().child(message)),
        )
    }
}
