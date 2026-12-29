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
        let on_change = has_video.then(|| {
            let panel = cx.weak_entity();
            Rc::new(move |frame: f64, _: &mut Window, cx: &mut App| {
                let _ = panel.update(cx, |this, cx| this.seek_to_frame(frame as i64, cx));
            }) as ValueHandler
        });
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
}
