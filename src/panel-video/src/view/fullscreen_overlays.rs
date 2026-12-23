use std::time::Duration;

use gpui::{Animation, AnimationExt as _, AnyElement, TextRun, font, rgba};
use hikari_shell::controls::busy_ring;
use hikari_theme::{UiFont, UiFontStyled as _};
use hikari_video::fullscreen::{fullscreen_progress_bar, fullscreen_progress_text};

use super::fullscreen_strip::{STRIP_INK, STRIP_INK_MUTED};
use super::*;
use crate::hud::render_cost_lines;

const HINT_SHOWN_FOR: Duration = Duration::from_secs(2);
const HINT_FADES_IN: Duration = Duration::from_millis(200);
const PROGRESS_TEXT_EXTRA_PX: f32 = 4.0 * 96.0 / 72.0;
const COST_TEXT_EXTRA_PX: f32 = 96.0 / 72.0;
const WHITE: u32 = 0xFFFF_FFFF;
const BLACK: u32 = 0x0000_00FF;
const SEEKING_SHADE: u32 = 0x0000_0073;

/// The "Press Esc" hint shown on entering full screen.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum FullscreenHint {
    #[default]
    Hidden,
    Shown,
    Fading,
}

/// White text with a black edge, for text over the picture.
fn outlined_text(text: SharedString, cx: &App) -> Div {
    let copy = |(x, y): (f32, f32), colour| {
        div()
            .absolute()
            .left(px(x))
            .top(px(y))
            .whitespace_nowrap()
            .text_color(rgba(colour))
            .child(text.clone())
    };
    let edge = [(-1.0, 0.0), (1.0, 0.0), (0.0, -1.0), (0.0, 1.0)];
    div()
        .relative()
        .ui_font(cx)
        .children(edge.map(|at| copy(at, BLACK)))
        .child(copy((0.0, 0.0), WHITE))
}

impl VideoPanelView {
    pub(super) fn render_cost_overlay(&self, cx: &App) -> Div {
        let cost = self
            .active_source(cx)
            .and_then(|source| source.subtitle_cost());
        let lines = render_cost_lines(cost.as_ref(), self.i18n.read(cx).runtime());
        let font = UiFont::current(cx);
        let text_size = font.size + px(COST_TEXT_EXTRA_PX);
        let line_height = font.line_height + px(COST_TEXT_EXTRA_PX);
        div()
            .absolute()
            .top(px(self.corner_text_top(cx)))
            .left(px(8.0))
            .flex()
            .flex_col()
            .gap(px(2.0))
            .children(lines.into_iter().map(|line| {
                outlined_text(line.into(), cx)
                    .text_size(text_size)
                    .line_height(line_height)
                    .h(line_height)
            }))
    }

    /// Says that the picture shows source Lines, so nobody takes their effects for lost.
    pub(super) fn render_source_lines_label(&self, cx: &App) -> Option<Div> {
        let document = self.document_with_generated_lines(cx)?;
        if picture_shows_generated_lines(document, cx) {
            return None;
        }
        let label = div()
            .absolute()
            .top(px(8.0))
            .right(px(8.0))
            .px(px(8.0))
            .py(px(3.0))
            .rounded(px(4.0))
            .bg(rgba(0x1B1D_21CC))
            .text_color(colour_to_rgba(STRIP_INK))
            .child(self.t("video-source-lines", cx));
        Some(label)
    }

    pub(super) fn show_fullscreen_hint(&mut self, cx: &mut Context<Self>) {
        self.fullscreen_hint = FullscreenHint::Shown;
        self.fullscreen_hint_task = Some(cx.spawn(async move |this, cx| {
            for (wait, next) in [
                (HINT_SHOWN_FOR, FullscreenHint::Fading),
                (HINT_FADES_IN, FullscreenHint::Hidden),
            ] {
                cx.background_executor().timer(wait).await;
                let _ = this.update(cx, |panel, cx| {
                    panel.fullscreen_hint = next;
                    cx.notify();
                });
            }
        }));
    }

    pub(super) fn hide_fullscreen_hint(&mut self) {
        self.fullscreen_hint = FullscreenHint::Hidden;
        self.fullscreen_hint_task = None;
    }

    pub(super) fn render_fullscreen_hint(&self, cx: &App) -> Option<AnyElement> {
        let (id, fades_out) = match self.fullscreen_hint {
            FullscreenHint::Hidden => return None,
            FullscreenHint::Shown => ("video-fullscreen-hint-in", false),
            FullscreenHint::Fading => ("video-fullscreen-hint-out", true),
        };
        let hint = div()
            .px(px(16.0))
            .py(px(7.0))
            .rounded_full()
            .bg(rgba(0x1B1D_21FF))
            .border_1()
            .border_color(rgba(0xFFFF_FF2E))
            .text_color(colour_to_rgba(STRIP_INK))
            .child(self.t("video-press-esc-to-exit-full", cx))
            .with_animation(id, Animation::new(HINT_FADES_IN), move |hint, done| {
                hint.opacity(if fades_out { 1.0 - done } else { done })
            });
        Some(
            div()
                .absolute()
                .top(px(40.0))
                .left_0()
                .right_0()
                .flex()
                .justify_center()
                .child(hint)
                .into_any_element(),
        )
    }

    pub(super) fn render_seeking(&self, cx: &App) -> Option<Div> {
        (self.seek_is_slow && self.is_seeking(cx)).then(|| {
            div()
                .absolute()
                .inset_0()
                .flex()
                .flex_col()
                .items_center()
                .justify_center()
                .gap(px(8.0))
                .bg(rgba(SEEKING_SHADE))
                .text_color(colour_to_rgba(STRIP_INK))
                .child(busy_ring(
                    "video-seeking",
                    34.0,
                    &ControlColours::active(cx),
                ))
                .child(self.t("video-seeking", cx))
        })
    }

    pub(super) fn render_undecodable_frame(&self, window: &Window, cx: &App) -> Option<Div> {
        let frame = self.active_source(cx)?.failed_frame()?;
        let text = self.t2(
            "video-can-t-decode-frame-of",
            &frame.to_string(),
            &self.video_name(cx),
            cx,
        );
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .items_center()
                .justify_center()
                .px(px(24.0))
                .bg(rgba(BLACK))
                .child(
                    div()
                        .w_full()
                        .max_w(px(640.0))
                        .flex()
                        .flex_col()
                        .items_center()
                        .gap(px(8.0))
                        .text_center()
                        .text_color(colour_to_rgba(STRIP_INK))
                        .children(icon(
                            "notice-warning",
                            34.0,
                            STRIP_INK,
                            STRIP_INK,
                            window,
                            cx,
                        ))
                        .child(div().w_full().child(text))
                        .child(
                            div()
                                .w_full()
                                .text_color(colour_to_rgba(STRIP_INK_MUTED))
                                .child(self.t("video-seek-to-another-time-or", cx)),
                        ),
                ),
        )
    }

    pub(super) fn render_fullscreen_progress(&self, window: &Window, cx: &App) -> Option<Div> {
        if !self.show_progress_bar || !self.fullscreen_overlays_shown() {
            return None;
        }
        let (time_ms, length_ms) = self.time_and_length_ms(cx)?;
        let text = SharedString::from(fullscreen_progress_text(time_ms, length_ms));
        let ui_font = UiFont::current(cx);
        let text_size = ui_font.size + px(PROGRESS_TEXT_EXTRA_PX);
        let run = TextRun {
            len: text.len(),
            font: font(ui_font.family.clone()),
            ..Default::default()
        };
        let line = window
            .text_system()
            .shape_line(text.clone(), text_size, &[run], None);
        let text_height = (line.ascent + line.descent).ceil();
        let bar = fullscreen_progress_bar(
            f32::from(window.viewport_size().width) as i32,
            f32::from(line.width.ceil()) as i32,
            f32::from(text_height) as i32,
            time_ms,
            length_ms,
        );
        let at = |left: i32, top: i32, width: i32, height: i32| {
            div()
                .absolute()
                .left(px(left as f32))
                .top(px(top as f32))
                .w(px(width.max(0) as f32))
                .h(px(height as f32))
        };
        let outline = |left, top, right, bottom, colour| {
            at(left, top, right - left + 1, bottom - top + 1)
                .border_1()
                .border_color(rgba(colour))
        };
        let label = outlined_text(text, cx)
            .absolute()
            .left(px(bar.text_left as f32))
            .top(px(bar.text_top as f32))
            .text_size(text_size)
            .line_height(text_height);
        Some(
            div()
                .absolute()
                .inset_0()
                .child(outline(
                    bar.frame_left,
                    bar.frame_top,
                    bar.frame_right,
                    bar.frame_bottom,
                    BLACK,
                ))
                .child(outline(
                    bar.inner_left,
                    bar.inner_top,
                    bar.inner_right,
                    bar.inner_bottom,
                    WHITE,
                ))
                .child(
                    at(
                        bar.bar_left,
                        bar.bar_y - bar.bar_width / 2,
                        bar.bar_right - bar.bar_left,
                        bar.bar_width,
                    )
                    .bg(rgba(WHITE)),
                )
                .child(label),
        )
    }
}
