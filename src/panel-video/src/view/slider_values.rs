use hikari_shell::controls::{ValueHandler, accessible_slider};

use super::*;

impl VideoPanelView {
    pub(super) fn seek_bar_value(
        &self,
        seek: Stateful<Div>,
        has_video: bool,
        frame_count: i64,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let last = (frame_count - 1).max(0) as f64;
        let on_change = has_video
            .then(|| Self::on_slider_value(cx, |this, frame, cx| this.seek_to_frame(frame, cx)));
        accessible_slider(
            seek,
            self.current_frame.max(0) as f64,
            (0.0, last),
            1.0,
            on_change,
        )
        .aria_label(self.t("video-seek-bar", cx))
        .aria_description(self.timecode_text())
    }

    pub(super) fn volume_value(
        &self,
        track: Stateful<Div>,
        has_video: bool,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        let steps = if self.muted {
            VOLUME_MIN_STEPS
        } else {
            self.volume_steps
        };
        let on_change = has_video.then(|| {
            Self::on_slider_value(cx, |this, steps, cx| {
                this.set_volume_steps(steps as i32, cx);
                cx.notify();
            })
        });
        accessible_slider(
            track,
            f64::from(steps),
            (f64::from(VOLUME_MIN_STEPS), 0.0),
            1.0,
            on_change,
        )
        .aria_label(self.t("video-volume", cx))
    }

    fn on_slider_value(
        cx: &mut Context<Self>,
        set: fn(&mut Self, i64, &mut Context<Self>),
    ) -> ValueHandler {
        let panel = cx.entity().downgrade();
        Rc::new(move |value, _, cx| {
            let _ = panel.update(cx, |this, cx| set(this, value as i64, cx));
        })
    }
}
