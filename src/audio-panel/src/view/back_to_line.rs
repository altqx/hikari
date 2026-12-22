use gpui::{ClickEvent, Context, FontWeight, IntoElement, Window, div, img, prelude::*, px};
use hikari_a11y::ControlA11yExt as _;
use hikari_shell::controls::with_tooltip;
use hikari_shell::{HotkeyWindow, open_button_shortcut_gesture};
use hikari_theme::IconBridge;

use super::AudioPanelView;
use super::tap::TapPalette;

const ICON: f32 = 16.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum OutOfView {
    Before,
    After,
}

impl AudioPanelView {
    pub(super) fn line_out_of_view(&self, active: i32, lines: usize) -> Option<OutOfView> {
        let has_line = usize::try_from(active).is_ok_and(|active| active < lines);
        if !has_line || !self.view.has_source() || self.view.width() <= 0 {
            return None;
        }
        let (mut start, mut end) = (self.selection_start_ms, self.selection_end_ms);
        let syllables = self.karaoke.count();
        if self.karaoke_mode && syllables > 0 {
            let current = self.karaoke.current().clamp(0, syllables - 1);
            (start, end) = self.karaoke.visible_times(current, start, end);
        }
        if self.view.x_at_ms(i64::from(end)) < 0.0 {
            Some(OutOfView::Before)
        } else if self.view.x_at_ms(i64::from(start)) > self.view.width() as f32 {
            Some(OutOfView::After)
        } else {
            None
        }
    }

    pub(super) fn render_back_to_line(
        &self,
        side: OutOfView,
        window: &Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let pal = TapPalette::from_app(cx);
        let label = self.tr("audio-back-to-line", cx);
        let tip = self.audio_tip(
            &self.tr("audio-go-to-selection", cx),
            "AUDIO_GOTO",
            None,
            cx,
        );
        let icon = IconBridge::try_global(cx).and_then(|icons| {
            icons.render_image(
                "go-to-selection",
                ICON,
                ICON,
                window.scale_factor(),
                pal.text_colour,
                pal.accent_colour,
                side == OutOfView::Before,
            )
        });
        let (raised, select) = (pal.raised, pal.select);
        let chip = div()
            .id("audio-back-to-line")
            .absolute()
            .top(px(26.0))
            .map(|chip| match side {
                OutOfView::Before => chip.left(px(8.0)),
                OutOfView::After => chip.right(px(8.0)),
            })
            .h(px(26.0))
            .pl(px(5.0))
            .pr(px(7.0))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(6.0))
            .whitespace_nowrap()
            .rounded_full()
            .bg(pal.panel)
            .border_1()
            .border_color(pal.control)
            .hover(move |style| style.bg(raised))
            .active(move |style| style.bg(select))
            .block_mouse_except_scroll()
            .children(icon.map(|icon| img(icon).size(px(ICON)).flex_shrink_0()))
            .child(div().font_weight(FontWeight::BOLD).child(label.clone()))
            .children(
                self.bound_audio_key("AUDIO_GOTO", cx)
                    .map(|key| div().text_color(pal.muted).child(key)),
            )
            .a11y_button(label)
            .on_click(cx.listener(|this, event: &ClickEvent, window, cx| {
                if event.modifiers().shift
                    && open_button_shortcut_gesture(
                        "AUDIO_GOTO",
                        HotkeyWindow::Audio,
                        false,
                        window,
                        cx,
                    )
                {
                    return;
                }
                window.focus(&this.focus_handle, cx);
                this.dispatch_audio_action("AUDIO_GOTO", cx);
            }));
        with_tooltip(chip, Some(tip))
    }
}
