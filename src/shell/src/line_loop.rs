use gpui::{App, Entity};

use crate::{MediaSessionEntity, MediaSessionHandle, VideoRequest};

/// A panel's "Loop the line": plays its source line's time over and over, and follows it.
#[derive(Debug, Default)]
pub struct LineLoop {
    span_ms: Option<(i64, i64)>,
}

fn media(cx: &App) -> Option<Entity<MediaSessionEntity>> {
    cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone())
}

fn ask(request: VideoRequest, cx: &mut App) {
    if let Some(media) = media(cx) {
        media.update(cx, |_, cx| cx.emit(request));
    }
}

impl LineLoop {
    pub fn has_video(cx: &App) -> bool {
        media(cx).is_some_and(|m| m.read(cx).timeline().video_path().is_some())
    }

    pub fn is_looping(cx: &App) -> bool {
        media(cx).is_some_and(|m| m.read(cx).video_loops())
    }

    pub fn start(&mut self, span_ms: (i64, i64), cx: &mut App) {
        self.span_ms = Some(span_ms);
        let (start_ms, end_ms) = span_ms;
        ask(VideoRequest::LoopSpan { start_ms, end_ms }, cx);
    }

    pub fn stop(&mut self, cx: &mut App) {
        self.span_ms = None;
        ask(VideoRequest::Pause, cx);
    }

    /// Moves a running loop to the source line's current time, and stops it without a line.
    pub fn follow(&mut self, span_ms: Option<(i64, i64)>, cx: &mut App) {
        if self.span_ms.is_none() || !Self::is_looping(cx) {
            return;
        }
        match span_ms {
            None => self.stop(cx),
            Some(span) if self.span_ms != Some(span) => self.start(span, cx),
            Some(_) => {}
        }
    }
}
