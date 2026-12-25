use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::App;
use hikari_api::{
    AudioInfo, AudioPeaks, AudioPeaksError, KeyframesHost, MediaHost, OverlayFrame, RenderHost,
    SmallFrames, VideoFrameData, VideoFrameRequest,
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_audio_core::SharedAudioPeaks;
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_hss::HssId;
use hikari_hss_session::{GeneratedView, with_generated_lines};
use hikari_panel_video::{VideoFrameSource as _, VideoSourceMeta};
use hikari_seams::{AudioPeaksError as SeamPeaksError, AudioPeaksPort as _};
use hikari_shell::{generated_lines, picture_shows_generated_lines, unseen_generated_sources};

use super::ports::AppCell;
use super::slow::{Done, SlowWork, TitleLook, Titles, VideoFile, VideoWork, Wanted};
use super::with_i18n;
use crate::media_commands::{ReplaceKeyframesError, replace_keyframes};
use crate::video_source::LiveVideoFrameSource;

/// The generated Lines that the picture of a `.hss` shows.
pub(super) struct GeneratedInPicture {
    view: GeneratedView,
    unseen: BTreeSet<HssId>,
}

impl GeneratedInPicture {
    pub(super) fn of(document: DocumentId, cx: &App) -> Option<Self> {
        let view = generated_lines(document, cx)?;
        picture_shows_generated_lines(document, cx).then(|| Self {
            view,
            unseen: unseen_generated_sources(document, cx),
        })
    }

    fn on(this: Option<&Self>, document: &SubtitleDocument) -> SubtitleDocument {
        this.map_or_else(
            || document.clone(),
            |this| with_generated_lines(document, &this.view, &this.unseen),
        )
    }
}

/// The open video, as API operations read it.
#[derive(Clone)]
pub(super) struct OpenVideo {
    live: Arc<LiveVideoFrameSource>,
    path: PathBuf,
    meta: VideoSourceMeta,
}

impl OpenVideo {
    pub(super) fn of(live: &Arc<LiveVideoFrameSource>) -> Option<Self> {
        Some(Self {
            live: Arc::clone(live),
            path: live.path()?,
            meta: live.metadata()?,
        })
    }

    fn file(&self) -> VideoFile {
        VideoFile {
            path: self.path.clone(),
            matrix: self.live.input_matrix(),
        }
    }

    fn start_ms(&self, frame: u64) -> Option<i64> {
        let last = u64::try_from(self.meta.frame_count).ok()?.checked_sub(1)?;
        self.live
            .frame_time_ms(i64::try_from(frame.min(last)).ok()?)
    }

    fn titles(&self, document: &SubtitleDocument, frames: impl Iterator<Item = u64>) -> Titles {
        let script = encode_ass(document.parts(), SaveOptions::default());
        self.drawn(script, frames)
    }

    /// One frame, with `script` drawn on it if given.
    pub(super) fn picture(&self, frame: u64, script: Option<Vec<u8>>) -> VideoWork {
        VideoWork::Picture {
            video: self.file(),
            frame,
            titles: script.map(|script| self.drawn(script, std::iter::once(frame))),
        }
    }

    fn drawn(&self, script: Vec<u8>, frames: impl Iterator<Item = u64>) -> Titles {
        Titles {
            script: script.into(),
            times_ms: frames
                .map(|frame| self.start_ms(frame).unwrap_or_default())
                .collect(),
            look: TitleLook {
                renderers: self.live.active_subtitle_factory(),
                fonts: self.live.subtitle_fonts(),
            },
        }
    }
}

pub(super) struct KeyframesPort<'a, 'b>(pub(super) AppCell<'a, 'b>);

impl KeyframesHost for KeyframesPort<'_, '_> {
    fn set_keyframes(&mut self, frames: &[i64], file: Option<&str>) -> Result<(), String> {
        let frames: Vec<i32> = frames
            .iter()
            .map(|&frame| i32::try_from(frame).unwrap_or(i32::MAX))
            .collect();
        self.0
            .update(|cx| replace_keyframes(&frames, file.map(Path::new), cx))
            .map_err(|error| {
                let message = match error {
                    ReplaceKeyframesError::NoVideo => "video-no-video-is-open",
                    ReplaceKeyframesError::NotWritten => "video-the-keyframes-file-could-not",
                    ReplaceKeyframesError::NotOpened => "video-invalid-keyframes-format",
                };
                self.0
                    .read(|cx| with_i18n(cx, |i18n| i18n.get(message).into_owned()))
            })
    }
}

pub(super) struct Shown {
    pub(super) document: SubtitleDocument,
    pub(super) generated: Option<GeneratedInPicture>,
}

pub(super) struct MediaPort<'a> {
    pub(super) video: Option<OpenVideo>,
    pub(super) audio: Option<Arc<SharedAudioPeaks>>,
    /// The Document whose subtitles the video shows.
    pub(super) shown: Option<Shown>,
    pub(super) slow: &'a RefCell<SlowWork>,
    keyframes: OnceCell<Vec<i64>>,
}

impl<'a> MediaPort<'a> {
    pub(super) fn new(
        video: Option<OpenVideo>,
        audio: Option<Arc<SharedAudioPeaks>>,
        shown: Option<Shown>,
        slow: &'a RefCell<SlowWork>,
    ) -> Self {
        Self {
            video,
            audio,
            shown,
            slow,
            keyframes: OnceCell::new(),
        }
    }

    fn drawn_titles(&self, frames: impl Iterator<Item = u64>) -> Option<Titles> {
        let video = self.video.as_ref()?;
        let shown = self.shown.as_ref()?;
        let document = GeneratedInPicture::on(shown.generated.as_ref(), &shown.document);
        Some(video.titles(&document, frames))
    }
}

impl MediaHost for MediaPort<'_> {
    fn video_open(&self) -> bool {
        self.video.is_some()
    }

    fn video_size(&self) -> (u32, u32) {
        self.video.as_ref().map_or((0, 0), |video| {
            (
                video.meta.width.unsigned_abs(),
                video.meta.height.unsigned_abs(),
            )
        })
    }

    fn video_aspect(&self) -> (u32, u32) {
        let (width, height) = self.video_size();
        let (mut divisor, mut rest) = (width, height);
        while rest != 0 {
            (divisor, rest) = (rest, divisor % rest);
        }
        let divisor = divisor.max(1);
        (width / divisor, height / divisor)
    }

    fn video_path(&self) -> Option<String> {
        self.video
            .as_ref()
            .map(|video| video.path.to_string_lossy().into_owned())
    }

    fn video_fps(&self) -> Option<f64> {
        self.video
            .as_ref()
            .map(|video| video.meta.fps)
            .filter(|fps| fps.is_finite() && *fps > 0.0)
    }

    fn video_frame_count(&self) -> Option<u64> {
        self.video
            .as_ref()
            .and_then(|video| u64::try_from(video.meta.frame_count).ok())
    }

    fn video_duration_ms(&self) -> Option<i64> {
        let video = self.video.as_ref()?;
        let count = u64::try_from(video.meta.frame_count).ok()?;
        let last = count.checked_sub(1)?;
        let last_ms = video.start_ms(last)?;
        let frame_ms = if video.meta.fps.is_finite() && video.meta.fps > 0.0 {
            (1000.0 / video.meta.fps).round() as i64
        } else {
            0
        };
        Some(last_ms.saturating_add(frame_ms))
    }

    fn subtitle_renderer(&self) -> Option<String> {
        self.video
            .as_ref()
            .map(|video| video.live.active_subtitle_provider_name())
    }

    fn frame_shown(&self) -> u64 {
        self.slow.borrow_mut().frame_shown(|| {
            self.video
                .as_ref()
                .and_then(|video| video.live.presented_frame())
                .and_then(|frame| u64::try_from(frame).ok())
                .unwrap_or_default()
        })
    }

    fn frame_from_ms(&self, ms: i64) -> Option<u64> {
        let video = self.video.as_ref()?;
        let (mut low, mut high) = (0, u64::try_from(video.meta.frame_count).ok()?);
        while low < high {
            let middle = low + (high - low) / 2;
            if video.start_ms(middle)? <= ms {
                low = middle + 1;
            } else {
                high = middle;
            }
        }
        Some(low.saturating_sub(1))
    }

    fn ms_from_frame(&self, frame: u64) -> Option<i64> {
        self.video.as_ref()?.start_ms(frame)
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        let video = self.video.as_ref()?;
        let keyframes = self.keyframes.get_or_init(|| {
            video
                .live
                .timeline_snapshot()
                .map(|(_, _, _, keyframes)| keyframes.into_iter().map(i64::from).collect())
                .unwrap_or_default()
        });
        Some(keyframes.clone())
    }

    fn frame_bgra(&mut self, frame: u64, with_subtitles: bool) -> Option<VideoFrameData> {
        let video = self.video.as_ref()?.file();
        let titles = with_subtitles
            .then(|| self.drawn_titles(std::iter::once(frame)))
            .flatten();
        let work = VideoWork::Picture {
            video,
            frame,
            titles,
        };
        match self.slow.borrow_mut().ask(Wanted::Video(work))? {
            Done::Picture(picture) => picture,
            _ => None,
        }
    }

    fn small_frames(
        &mut self,
        request: VideoFrameRequest,
        with_subtitles: bool,
    ) -> Option<Result<SmallFrames, u64>> {
        let video = self.video.as_ref()?.file();
        let titles = with_subtitles
            .then(|| self.drawn_titles(request.frames()))
            .flatten();
        let work = VideoWork::Small {
            video,
            request,
            titles,
        };
        match self.slow.borrow_mut().ask(Wanted::Video(work))? {
            Done::Small(frames) => Some(frames),
            _ => None,
        }
    }

    fn audio_open(&self) -> bool {
        self.audio
            .as_ref()
            .is_some_and(|audio| !matches!(audio.peaks(0, 0, 1), Err(SeamPeaksError::NoAudio)))
    }

    fn audio_info(&self) -> Option<AudioInfo> {
        let audio = self.audio.as_ref()?.audio()?;
        let rate = i64::from(audio.sample_rate());
        (rate > 0).then(|| AudioInfo {
            ready: audio.finished(),
            duration_ms: audio.sample_count() * 1000 / rate,
            sample_rate: rate,
            channels: audio.channels(),
        })
    }

    fn audio_peaks(
        &self,
        start_ms: i64,
        end_ms: i64,
        buckets: usize,
    ) -> Result<AudioPeaks, AudioPeaksError> {
        let audio = self.audio.as_ref().ok_or(AudioPeaksError::Unavailable)?;
        audio
            .peaks(start_ms, end_ms, buckets)
            .map(|peaks| AudioPeaks {
                min: peaks.min,
                max: peaks.max,
            })
            .map_err(|error| match error {
                SeamPeaksError::NoAudio => AudioPeaksError::Unavailable,
                SeamPeaksError::Loading | SeamPeaksError::TooLongWhileLoading => {
                    AudioPeaksError::Loading
                }
            })
    }
}

pub(super) struct RenderPort<'a> {
    pub(super) video: Option<OpenVideo>,
    pub(super) generated: HashMap<DocumentId, GeneratedInPicture>,
    pub(super) slow: &'a RefCell<SlowWork>,
}

impl RenderHost for RenderPort<'_> {
    fn render(
        &mut self,
        document: DocumentId,
        subtitles: &SubtitleDocument,
        frame: u64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        let video = self.video.as_ref()?;
        if frame >= u64::try_from(video.meta.frame_count).ok()? {
            return None;
        }
        let work = VideoWork::Overlay {
            titles: video.titles(
                &GeneratedInPicture::on(self.generated.get(&document), subtitles),
                std::iter::once(frame),
            ),
            width,
            height,
        };
        match self.slow.borrow_mut().ask(Wanted::Video(work))? {
            Done::Overlay(overlay) => overlay,
            _ => None,
        }
    }
}
