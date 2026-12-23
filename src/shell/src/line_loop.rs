use gpui::{App, Context, Entity, Subscription};
use hikari_settings::WindowId;

use crate::{MediaSessionEntity, VideoRequest, media_session_in};

/// A panel's "Loop the line": plays its source line's time over and over in the video of the
/// panel's own shell window, and follows the line.
#[derive(Debug)]
pub struct LineLoop {
    shell: WindowId,
    span_ms: Option<(i64, i64)>,
}

fn has_video_and_loops(media: &MediaSessionEntity) -> (bool, bool) {
    (media.timeline().video_path().is_some(), media.video_loops())
}

impl LineLoop {
    pub fn new(shell: WindowId) -> Self {
        Self {
            shell,
            span_ms: None,
        }
    }

    fn media(&self, cx: &App) -> Option<Entity<MediaSessionEntity>> {
        media_session_in(self.shell, cx)
    }

    fn ask(&self, request: VideoRequest, cx: &mut App) {
        if let Some(media) = self.media(cx) {
            media.update(cx, |_, cx| cx.emit(request));
        }
    }

    pub fn has_video(&self, cx: &App) -> bool {
        self.media(cx)
            .is_some_and(|media| has_video_and_loops(media.read(cx)).0)
    }

    pub fn is_looping(&self, cx: &App) -> bool {
        self.media(cx)
            .is_some_and(|media| has_video_and_loops(media.read(cx)).1)
    }

    /// Draws the panel again when [`Self::has_video`] or [`Self::is_looping`] changes.
    pub fn redraw_on_change<V: 'static>(&self, cx: &mut Context<V>) -> Option<Subscription> {
        let media = self.media(cx)?;
        let mut seen = has_video_and_loops(media.read(cx));
        Some(cx.observe(&media, move |_, media, cx| {
            let now = has_video_and_loops(media.read(cx));
            if std::mem::replace(&mut seen, now) != now {
                cx.notify();
            }
        }))
    }

    pub fn start(&mut self, span_ms: (i64, i64), cx: &mut App) {
        self.span_ms = Some(span_ms);
        let (start_ms, end_ms) = span_ms;
        self.ask(VideoRequest::LoopSpan { start_ms, end_ms }, cx);
    }

    pub fn stop(&mut self, cx: &mut App) {
        self.span_ms = None;
        self.ask(VideoRequest::Pause, cx);
    }

    /// Moves a running loop to the source line's current time, and stops it without a line.
    pub fn follow(&mut self, span_ms: Option<(i64, i64)>, cx: &mut App) {
        if self.span_ms.is_none() || !self.is_looping(cx) {
            return;
        }
        match span_ms {
            None => self.stop(cx),
            Some(span) if self.span_ms != Some(span) => self.start(span, cx),
            Some(_) => {}
        }
    }
}
