use std::sync::Arc;
use std::time::Duration;

use gpui::{App, Context, SharedString, Subscription, Task};
use hikari_ass::ass_time_text;
use hikari_document::SubtitleDocument;
use hikari_i18n::FluentValue;
use hikari_shell::style_preview::VideoBackdrop;
use hikari_shell::video_still::{StillPicture, VideoStill, VideoStillSource};
use hikari_shell::{MediaSessionChanged, MediaSessionHandle};

use crate::style_manager_panel::StyleManagerView;

const DELAY_AFTER_A_FRAME: Duration = Duration::from_millis(100);

const SCRIPT_INFO_THAT_CHANGES_THE_PICTURE: [&str; 8] = [
    "PlayResX",
    "PlayResY",
    "LayoutResX",
    "LayoutResY",
    "ScaledBorderAndShadow",
    "WrapStyle",
    "YCbCr Matrix",
    "Kerning",
];

pub(crate) type ScriptInfo = Vec<(&'static str, Vec<u8>)>;

pub(crate) fn script_info_for_the_picture(document: &SubtitleDocument) -> ScriptInfo {
    SCRIPT_INFO_THAT_CHANGES_THE_PICTURE
        .into_iter()
        .filter_map(|key| Some((key, document.script_info(key.as_bytes())?.to_vec())))
        .collect()
}

/// The picture of the video that the style preview is drawn over.
#[derive(Default)]
pub(crate) struct PreviewStill {
    shown: Option<(Arc<StillPicture>, i64)>,
    reading: Option<Task<()>>,
    changes: Option<Subscription>,
}

impl StyleManagerView {
    pub(crate) fn watch_video(&mut self, cx: &mut Context<Self>) {
        let media = cx.try_global::<MediaSessionHandle>().map(|m| m.0.clone());
        self.ui.still.changes = media.map(|media| {
            cx.subscribe(&media, |this, _, change: &MediaSessionChanged, cx| {
                if change.frame_changed || change.timeline_changed {
                    this.read_still(DELAY_AFTER_A_FRAME, cx);
                }
            })
        });
        self.read_still(Duration::ZERO, cx);
    }

    fn read_still(&mut self, delay: Duration, cx: &mut Context<Self>) {
        self.ui.still.reading = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let still = this.update(cx, |_, cx| {
                cx.try_global::<VideoStillSource>()
                    .map_or(VideoStill::NoVideo, |source| (source.0)(cx))
            });
            let shown = match still {
                Ok(VideoStill::NoVideo) => None,
                Ok(VideoStill::Shown { time_ms, draw }) => cx
                    .background_executor()
                    .spawn(async move { draw() })
                    .await
                    .map(|picture| (Arc::new(picture), time_ms)),
                Ok(VideoStill::Playing) | Err(_) => return,
            };
            let _ = this.update(cx, |this, cx| {
                this.ui.still.shown = shown;
                cx.notify();
            });
        }));
    }

    pub(crate) fn backdrop(&self, cx: &App) -> Option<(VideoBackdrop, SharedString)> {
        let (picture, time_ms) = self.ui.still.shown.clone()?;
        let session = self.active_session(cx);
        let document = session.as_ref().map(|session| session.read(cx).document());
        let script_info = document.map_or_else(Vec::new, script_info_for_the_picture);
        let backdrop = VideoBackdrop {
            picture,
            script_info,
        };
        Some((backdrop, self.still_label(time_ms, cx)))
    }

    fn still_label(&self, time_ms: i64, cx: &App) -> SharedString {
        let time = ass_time_text(time_ms);
        let row = self.active_session(cx).and_then(|session| {
            let session = session.read(cx).session();
            let active = session.selection().active?;
            session.document().row(active)
        });
        let Some(row) = row else {
            return time.into();
        };
        let args = [
            ("arg1", FluentValue::from((row + 1).to_string())),
            ("arg2", FluentValue::from(time)),
        ];
        self.tf("styles-line", &args, cx)
    }
}
