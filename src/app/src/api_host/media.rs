use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use gpui::App;
use hikari_api::{
    ApiError, ApiResult, AudioInfo, AudioPeaks, AudioPeaksError, BurnClipRequest, BurnModeChoice,
    BurnRendererChoice, CollectedMuxFont, CollectedMuxFonts, ExtractAudioRequest, KeyframesHost,
    MediaHost, MediaInspectRequest, MediaMuxHost, MediaStreamInfo, MuxJobSpec, OverlayFrame,
    RenderHost, SmallFrames, VideoFrameData, VideoFrameRequest, errors as api_errors,
    media_mux_ops::{format_mux_font_warnings, resolve_burn_backend},
};
use hikari_ass::{SaveOptions, encode_ass};
use hikari_audio_core::SharedAudioPeaks;
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_fonts::{
    CollectorAction, CollectorDocument, FontAttachment, FontCollector, FontServicePort,
    UsedFaceStatus,
};
use hikari_hss::HssId;
use hikari_hss_session::{GeneratedView, with_generated_lines};
use hikari_node_effects::karaoke_layout::Resolution;
use hikari_panel_video::{VideoFrameSource as _, VideoSourceMeta};
use hikari_seams::{
    AudioPeaksError as SeamPeaksError, AudioPeaksPort as _, SubtitleRendererFactory,
};
use hikari_shell::{generated_lines, picture_shows_generated_lines, unseen_generated_sources};
use hikari_video::sources::is_dummy_video;

use super::ports::AppCell;
use super::slow::{
    Done, ExactBurnVideo, SlowWork, TitleLook, Titles, VideoFile, VideoWork, Wanted,
};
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

    pub(super) fn resolution(&self) -> Resolution {
        Resolution {
            width: self.meta.width,
            height: self.meta.height,
        }
    }

    fn file(&self) -> VideoFile {
        VideoFile {
            path: self.path.clone(),
            matrix: self.live.input_matrix(),
        }
    }

    pub(super) fn path(&self) -> &Path {
        &self.path
    }

    pub(super) fn subtitle_provider(&self) -> String {
        self.live.subtitle_provider()
    }

    pub(super) fn subtitle_factory(
        &self,
        choice: BurnRendererChoice,
    ) -> Option<Arc<dyn SubtitleRendererFactory>> {
        match choice {
            BurnRendererChoice::Active => Some(self.live.active_subtitle_factory()),
            BurnRendererChoice::Libass | BurnRendererChoice::FfmpegLibass => {
                self.live.subtitle_factory_for("libass")
            }
            BurnRendererChoice::VsFilterMod => self.live.subtitle_factory_for("vsfiltermod"),
        }
    }

    pub(super) fn fps_fraction(&self) -> (u32, u32) {
        let fps = self.meta.fps;
        if !fps.is_finite() || fps <= 0.0 {
            return (24_000, 1_001);
        }
        if (fps - 24_000.0 / 1_001.0).abs() < 0.01 {
            (24_000, 1_001)
        } else if (fps - 30_000.0 / 1_001.0).abs() < 0.01 {
            (30_000, 1_001)
        } else if (fps - 60_000.0 / 1_001.0).abs() < 0.01 {
            (60_000, 1_001)
        } else {
            let num = (fps * 1000.0).round().max(1.0) as u32;
            (num, 1000)
        }
    }

    pub(super) fn frames_in_range(
        &self,
        start_ms: i64,
        end_ms: i64,
        fps_num: u32,
        fps_den: u32,
    ) -> Vec<(u64, i64)> {
        let Ok(total) = u64::try_from(self.meta.frame_count) else {
            return Vec::new();
        };
        if total == 0 {
            return Vec::new();
        }
        sample_frame_grid(start_ms, end_ms, fps_num, fps_den, |pts_ms| {
            let (mut low, mut high) = (0u64, total);
            while low < high {
                let mid = low + (high - low) / 2;
                if self.start_ms(mid)? <= pts_ms {
                    low = mid + 1;
                } else {
                    high = mid;
                }
            }
            Some(low.saturating_sub(1))
        })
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
    audio_path: Option<PathBuf>,
    /// The Document whose subtitles the video shows.
    pub(super) shown: Option<Shown>,
    pub(super) slow: &'a RefCell<SlowWork>,
    keyframes: OnceCell<Vec<i64>>,
}

impl<'a> MediaPort<'a> {
    pub(super) fn new(
        video: Option<OpenVideo>,
        audio: Option<Arc<SharedAudioPeaks>>,
        audio_path: Option<PathBuf>,
        shown: Option<Shown>,
        slow: &'a RefCell<SlowWork>,
    ) -> Self {
        Self {
            video,
            audio,
            audio_path,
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

    fn media_streams(&self) -> Vec<MediaStreamInfo> {
        let path = self.video.as_ref().map(OpenVideo::path);
        let Some(path) = path.filter(|path| !is_dummy_video(&path.to_string_lossy())) else {
            return Vec::new();
        };
        let wanted = Wanted::VideoStreams(path.to_path_buf());
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::VideoStreams(streams)) => streams,
            _ => Vec::new(),
        }
    }

    fn audio_path(&self) -> Option<String> {
        let path = self.audio_path.as_ref()?;
        Some(path.to_string_lossy().into_owned())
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

    fn audio_rms_db(&self, start_ms: i64, end_ms: i64, buckets: usize) -> Option<Vec<f64>> {
        const MAX_RMS_SAMPLES: i64 = 10_000_000;
        if buckets == 0 || end_ms <= start_ms {
            return None;
        }
        let audio = self.audio.as_ref()?.audio()?;
        if !audio.finished() {
            return None;
        }
        let rate = i128::from(audio.sample_rate().max(0));
        if rate <= 0 {
            return None;
        }
        let total_samples = audio.sample_count().max(0);
        let first_wide = (i128::from(start_ms) * rate / 1000).clamp(0, i128::from(total_samples));
        let first = i64::try_from(first_wide).unwrap_or(total_samples);
        let span = i128::from(end_ms) - i128::from(start_ms);
        let count_wide = (span * rate / 1000).max(1);
        if count_wide > i128::from(MAX_RMS_SAMPLES) {
            return None;
        }
        let count = count_wide as usize;
        let mut raw = vec![0i16; count];
        audio.read(first, &mut raw);
        let mut out = Vec::with_capacity(buckets);
        let buckets_wide = i128::from(buckets as i64);
        for i in 0..buckets {
            let from = (count_wide * i128::from(i as i64) / buckets_wide) as usize;
            let to = ((count_wide * i128::from((i + 1) as i64) / buckets_wide) as usize)
                .max(from + 1)
                .min(count);
            let slice = &raw[from..to];
            if slice.is_empty() {
                out.push(-96.0);
                continue;
            }
            let sum_sq: f64 = slice
                .iter()
                .map(|&s| {
                    let v = f64::from(s) / 32768.0;
                    v * v
                })
                .sum();
            let rms = (sum_sq / slice.len() as f64).sqrt();
            if rms <= 0.0 {
                out.push(-96.0);
            } else {
                out.push((20.0 * rms.log10()).clamp(-96.0, 0.0));
            }
        }
        Some(out)
    }
}

pub(super) struct RenderPort<'a> {
    pub(super) video: Option<OpenVideo>,
    pub(super) fallback_renderer: Option<Arc<dyn SubtitleRendererFactory>>,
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

    fn render_at_time(
        &mut self,
        document: DocumentId,
        subtitles: &SubtitleDocument,
        time_ms: i64,
        width: u32,
        height: u32,
    ) -> Option<OverlayFrame> {
        let resolved = GeneratedInPicture::on(self.generated.get(&document), subtitles);
        let script = encode_ass(resolved.parts(), SaveOptions::default());
        let look = if let Some(video) = self.video.as_ref() {
            TitleLook {
                renderers: video.live.active_subtitle_factory(),
                fonts: video.live.subtitle_fonts(),
            }
        } else {
            TitleLook {
                renderers: Arc::clone(self.fallback_renderer.as_ref()?),
                fonts: Vec::new(),
            }
        };
        let work = VideoWork::Overlay {
            titles: Titles {
                script: script.into(),
                times_ms: vec![time_ms],
                look,
            },
            width,
            height,
        };
        match self.slow.borrow_mut().ask(Wanted::Video(work))? {
            Done::Overlay(overlay) => overlay,
            _ => None,
        }
    }
}

/// The fonts a script burnt or muxed by an API call uses, still to be collected.
#[derive(Clone)]
pub(super) struct MuxFontWork {
    pub(super) service: Arc<dyn FontServicePort>,
    pub(super) document: SubtitleDocument,
    pub(super) offered: Vec<FontAttachment>,
}

impl MuxFontWork {
    pub(super) fn collect(self, cancel: &AtomicBool) -> CollectedMuxFonts {
        let script = encode_ass(self.document.parts(), SaveOptions::default());
        let doc = CollectorDocument {
            tab: 0,
            ass: true,
            script: script.clone(),
            document: Some(&self.document),
        };
        let Ok(review) = FontCollector::new(self.service.as_ref(), None).prepare(
            &[doc],
            CollectorAction::Attach,
            Some(cancel),
            self.offered,
            None,
        ) else {
            return CollectedMuxFonts {
                script,
                ..CollectedMuxFonts::default()
            };
        };
        let mut missing_seen = BTreeSet::new();
        let missing: Vec<String> = review
            .faces
            .iter()
            .filter(|f| f.status == UsedFaceStatus::Missing)
            .map(|f| f.family.as_str())
            .chain(review.missing_families.iter().map(String::as_str))
            .filter(|family| missing_seen.insert(family.to_ascii_lowercase()))
            .map(str::to_owned)
            .collect();
        let warnings = format_mux_font_warnings(&review);
        let fonts = review
            .files
            .into_iter()
            .filter_map(|f| {
                let bytes = f.bytes.filter(|b| !b.is_empty())?;
                Some(CollectedMuxFont {
                    name: f.name,
                    path: None,
                    bytes: Some(bytes.to_vec()),
                })
            })
            .collect();
        CollectedMuxFonts {
            script,
            fonts,
            missing,
            warnings,
        }
    }
}

pub(super) struct MediaMuxPort<'a> {
    pub(super) video: Option<OpenVideo>,
    pub(super) clips_dir: Option<PathBuf>,
    pub(super) font_service: Option<Arc<dyn FontServicePort>>,
    pub(super) slow: &'a RefCell<SlowWork>,
}

impl MediaMuxHost for MediaMuxPort<'_> {
    fn active_video_path(&self) -> Option<PathBuf> {
        self.video.as_ref().map(|v| v.path().to_path_buf())
    }

    fn active_renderer_name(&self) -> Option<String> {
        self.video.as_ref().map(OpenVideo::subtitle_provider)
    }

    fn clips_dir(&self) -> Option<PathBuf> {
        self.clips_dir.clone()
    }

    fn collect_fonts(
        &mut self,
        _document: DocumentId,
        subtitle_doc: &SubtitleDocument,
        _source_video: Option<&Path>,
    ) -> Option<CollectedMuxFonts> {
        let offered: Vec<FontAttachment> = self
            .video
            .as_ref()
            .map(|v| {
                v.live
                    .subtitle_fonts()
                    .into_iter()
                    .map(|lease| FontAttachment {
                        name: lease.family,
                        bytes: lease.bytes,
                    })
                    .collect()
            })
            .unwrap_or_default();
        let Some(service) = self.font_service.clone() else {
            return Some(CollectedMuxFonts {
                script: encode_ass(subtitle_doc.parts(), SaveOptions::default()),
                fonts: offered
                    .into_iter()
                    .map(|a| CollectedMuxFont {
                        name: a.name,
                        path: None,
                        bytes: Some(a.bytes.to_vec()),
                    })
                    .collect(),
                ..CollectedMuxFonts::default()
            });
        };
        let work = MuxFontWork {
            service,
            document: subtitle_doc.clone(),
            offered,
        };
        match self
            .slow
            .borrow_mut()
            .ask(Wanted::MuxFonts(Box::new(work)))?
        {
            Done::MuxFonts(collected) => Some(collected),
            _ => None,
        }
    }

    fn inspect_media(&mut self, request: MediaInspectRequest) -> Option<ApiResult> {
        let keyframes = if request.include_keyframes && request.is_active_video {
            self.video.as_ref().and_then(|v| {
                v.live
                    .timeline_snapshot()
                    .map(|(_, _, _, kfs)| kfs.into_iter().map(i64::from).collect())
            })
        } else {
            None
        };
        match self.slow.borrow_mut().ask(Wanted::MediaInspect {
            request: Box::new(request),
            keyframes,
        })? {
            Done::MediaMux(res) => Some(res),
            _ => None,
        }
    }

    fn extract_audio(&mut self, request: ExtractAudioRequest) -> Option<ApiResult> {
        let Some(clips_dir) = self.clips_dir.clone() else {
            return Some(Err(Box::new(ApiError::new(
                api_errors::UNAVAILABLE,
                "Clip scratch directory is not configured.",
            ))));
        };
        match self.slow.borrow_mut().ask(Wanted::ExtractAudio {
            request: Box::new(request),
            clips_dir,
        })? {
            Done::MediaMux(res) => Some(res),
            _ => None,
        }
    }

    fn plan_mux(&mut self, spec: MuxJobSpec) -> Option<ApiResult> {
        match self
            .slow
            .borrow_mut()
            .ask(Wanted::MuxPlan(Box::new(spec)))?
        {
            Done::MediaMux(res) => Some(res),
            _ => None,
        }
    }

    fn run_mux(&mut self, spec: MuxJobSpec) -> Option<ApiResult> {
        match self.slow.borrow_mut().ask(Wanted::MuxRun(Box::new(spec)))? {
            Done::MediaMux(res) => Some(res),
            _ => None,
        }
    }

    fn burn_clip(&mut self, request: BurnClipRequest) -> Option<ApiResult> {
        let Some(clips_dir) = self.clips_dir.clone() else {
            return Some(Err(Box::new(ApiError::new(
                api_errors::UNAVAILABLE,
                "Clip scratch directory is not configured.",
            ))));
        };
        let active_name = self.active_renderer_name();
        let (renderer_name, mode) =
            match resolve_burn_backend(request.renderer, request.mode, active_name.as_deref()) {
                Ok(pair) => pair,
                Err(e) => return Some(Err(e)),
            };
        let exact = if mode == BurnModeChoice::Exact {
            let Some(video) = self
                .video
                .as_ref()
                .filter(|v| hikari_matroska::mux::is_same_file(v.path(), &request.video_path))
            else {
                return Some(Err(Box::new(ApiError::new(
                    api_errors::UNAVAILABLE,
                    "Exact-parity burn requires the target video to be open in HikariSub (or use mode=\"fast\" with libass).",
                ))));
            };
            let Some(factory) = video.subtitle_factory(request.renderer) else {
                return Some(Err(Box::new(ApiError::new(
                    api_errors::UNAVAILABLE,
                    format!("Requested subtitle renderer \"{renderer_name}\" is not available."),
                ))));
            };
            let (fps_num, fps_den) = video.fps_fraction();
            let frames = video.frames_in_range(request.start_ms, request.end_ms, fps_num, fps_den);
            if frames.is_empty() {
                return Some(Err(Box::new(ApiError::new(
                    api_errors::INVALID_PARAMS,
                    "No video frames fall in the requested [startMs, endMs] range.",
                ))));
            }
            Some(ExactBurnVideo {
                video: video.file(),
                frames,
                width: video.meta.width.unsigned_abs(),
                height: video.meta.height.unsigned_abs(),
                fps_num,
                fps_den,
                look: TitleLook {
                    renderers: factory,
                    fonts: video.live.subtitle_fonts(),
                },
            })
        } else {
            None
        };
        match self.slow.borrow_mut().ask(Wanted::BurnClip {
            request: Box::new(request),
            clips_dir,
            renderer_name,
            mode,
            exact,
        })? {
            Done::MediaMux(res) => Some(res),
            _ => None,
        }
    }
}

fn sample_frame_grid(
    start_ms: i64,
    end_ms: i64,
    fps_num: u32,
    fps_den: u32,
    mut frame_at_ms: impl FnMut(i64) -> Option<u64>,
) -> Vec<(u64, i64)> {
    if end_ms <= start_ms || fps_num == 0 || fps_den == 0 {
        return Vec::new();
    }
    let num = i128::from(fps_num);
    let den = i128::from(fps_den);
    let mut out = Vec::new();
    let mut i = 0i128;
    loop {
        let offset_ms = (i * 1000 * den + num / 2) / num;
        let pts_ms = start_ms.saturating_add(i64::try_from(offset_ms).unwrap_or(i64::MAX));
        if pts_ms >= end_ms && !out.is_empty() {
            break;
        }
        let Some(frame) = frame_at_ms(pts_ms) else {
            break;
        };
        out.push((frame, pts_ms));
        i += 1;
        if pts_ms >= end_ms {
            break;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    use hikari_api::MediaMuxHost as _;
    use hikari_ass::load_ass;
    use hikari_document::{DocumentId, SubtitleDocument};
    use hikari_fonts::{
        FontCollection, FontError, FontReport, FontRequest, FontServiceEnvironment,
        FontServicePort, ReimportCheck, SystemFace,
    };

    use super::super::slow::{Done, SlowWork, Wanted};
    use super::{MediaMuxPort, sample_frame_grid};

    struct NoFonts;

    impl FontServicePort for NoFonts {
        fn resolve(
            &self,
            _: &FontServiceEnvironment,
            _: &[FontRequest],
        ) -> Result<FontReport, FontError> {
            Err(FontError::RendererUnavailable)
        }

        fn system_faces(&self) -> Vec<SystemFace> {
            Vec::new()
        }

        fn collect(
            &self,
            _: &[u8],
            _: &FontServiceEnvironment,
            _: Option<&AtomicBool>,
        ) -> Result<FontCollection, FontError> {
            Err(FontError::RendererUnavailable)
        }

        fn verify_reimport(
            &self,
            _: &[u8],
            _: &FontCollection,
            _: &str,
        ) -> Result<ReimportCheck, FontError> {
            Err(FontError::RendererUnavailable)
        }
    }

    #[test]
    fn fonts_are_slow_work_and_keep_the_script_they_were_collected_for() {
        let script = |text: &str| {
            let ass = format!(
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{text}\n"
            );
            SubtitleDocument::new(load_ass(ass.as_bytes()).document)
        };
        let slow = RefCell::new(SlowWork::default());
        let mut port = MediaMuxPort {
            video: None,
            clips_dir: None,
            font_service: Some(Arc::new(NoFonts)),
            slow: &slow,
        };
        let id = DocumentId(1);
        assert!(port.collect_fonts(id, &script("before"), None).is_none());
        let Some(Wanted::MuxFonts(work)) = slow.borrow_mut().take_missing() else {
            panic!("collecting fonts must be left to the studio");
        };
        let collected = work.clone().collect(&AtomicBool::new(false));
        slow.borrow_mut()
            .give(Wanted::MuxFonts(work), Done::MuxFonts(collected));

        let edited = port.collect_fonts(id, &script("edited"), None).unwrap();
        let burnt = String::from_utf8(edited.script).unwrap();
        assert!(burnt.contains(",,before"), "{burnt}");
    }

    #[test]
    fn sample_frame_grid_handles_vfr_still_cards_and_mid_frame_starts() {
        let vfr_pts = [0i64, 5000, 5042];
        let lookup = |ms: i64| -> Option<u64> {
            let idx = vfr_pts.partition_point(|&t| t <= ms);
            Some(idx.saturating_sub(1) as u64)
        };
        let still = sample_frame_grid(1000, 3000, 24, 1, lookup);
        assert_eq!(still.len(), 48);
        assert!(still.iter().all(|&(f, _)| f == 0));
        assert_eq!(still.first().unwrap().1, 1000);
        assert!(still.last().unwrap().1 < 3000);

        let cfr_pts: Vec<i64> = (0..20).map(|k| (k * 1000 + 12) / 24).collect();
        let cfr_lookup = |ms: i64| -> Option<u64> {
            let idx = cfr_pts.partition_point(|&t| t <= ms);
            Some(idx.saturating_sub(1) as u64)
        };
        let mid = sample_frame_grid(20, 100, 24, 1, cfr_lookup);
        assert_eq!(mid, vec![(0, 20), (1, 62)]);
    }
}
