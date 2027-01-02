use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{App, Entity, Global};
use hikari_automation::{
    AegisubFrameTimes, FrequencyPeaks, MacroMediaPort, PeakAudio, PeakWork, ProjectProperties,
    VideoFrame, VideoSetup, VideoSize,
};
use hikari_document::{DocumentId, DocumentSession};
use hikari_seams::{MediaTimeline, Timecodes};
use hikari_settings::WindowId;
use hikari_shell::{WorkspaceEntity, WorkspaceHandle, active_shell_window, media_session_in};
use hikari_subtitle::gcd_u64;

pub type FrameReply = Box<dyn FnOnce(Option<VideoFrame>)>;

/// A document, and the shell window whose media is open for it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaPlace {
    pub window: WindowId,
    pub document: Option<DocumentId>,
}

impl MediaPlace {
    pub fn active(cx: &App) -> Self {
        Self::of_window(active_shell_window(cx), cx)
    }

    pub fn of_window(window: WindowId, cx: &App) -> Self {
        Self {
            window,
            document: workspace(cx).and_then(|ws| ws.active_in(window)),
        }
    }

    pub fn of_document(document: DocumentId, cx: &App) -> Self {
        Self {
            window: workspace(cx)
                .and_then(|ws| ws.window_of(document))
                .unwrap_or(WindowId(0)),
            document: Some(document),
        }
    }

    pub(super) fn session<'a>(&self, cx: &'a App) -> Option<&'a DocumentSession> {
        workspace(cx)?.session(self.document?, cx)
    }

    pub(super) fn subtitle_path(&self, cx: &App) -> Option<PathBuf> {
        workspace(cx)?
            .destination(self.document?)
            .map(Path::to_path_buf)
    }
}

fn workspace(cx: &App) -> Option<&WorkspaceEntity> {
    let workspace: &Entity<WorkspaceEntity> = &cx.try_global::<WorkspaceHandle>()?.0;
    Some(workspace.read(cx))
}

/// What only the app knows of the media at a [`MediaPlace`].
pub trait MacroMediaSource {
    fn video_setup(&self, place: MediaPlace, cx: &App) -> VideoSetup;
    fn sound(&self, place: MediaPlace, cx: &App) -> PeakAudio;
    /// Reads frame `number` in the video's own size; answers `None` when there is none.
    fn frame(
        &self,
        place: MediaPlace,
        number: i64,
        with_subtitles: bool,
        reply: FrameReply,
        cx: &mut App,
    );
}

pub struct MacroMediaHandle(pub Rc<dyn MacroMediaSource>);

impl Global for MacroMediaHandle {}

pub(super) enum SlowRead {
    Frame {
        place: MediaPlace,
        number: i64,
        with_subtitles: bool,
        reply: FrameReply,
    },
    Peaks(PeakWork, Box<dyn FnOnce(FrequencyPeaks)>),
}

impl SlowRead {
    pub(super) fn begin(self, cx: &mut App) {
        match self {
            Self::Frame {
                place,
                number,
                with_subtitles,
                reply,
            } => match cx.try_global::<MacroMediaHandle>().map(|m| Rc::clone(&m.0)) {
                Some(source) => source.frame(place, number, with_subtitles, reply, cx),
                None => reply(None),
            },
            Self::Peaks(work, reply) => {
                let found = cx.background_executor().spawn(async move { work() });
                cx.spawn(async move |_| reply(found.await)).detach();
            }
        }
    }
}

/// What the user can change by looking around while a script's dialog is open, as it was when the
/// dialog opened. Aegisub's dialogs block its window, so its scripts never see it change.
pub(super) struct HeldMedia {
    timeline: Option<MediaTimeline>,
    audio_selection: Option<(i64, i64)>,
    setup: VideoSetup,
}

impl HeldMedia {
    pub(super) fn read(place: MediaPlace, cx: &App) -> Self {
        let now = Media::new(place, cx);
        Self {
            timeline: now.timeline(|timeline| Some(timeline.clone())),
            audio_selection: now.audio_selection(),
            setup: now.video_setup(),
        }
    }
}

pub(super) struct Media<'a> {
    cx: &'a App,
    place: MediaPlace,
    held: Option<&'a HeldMedia>,
    pub(super) slow: Option<SlowRead>,
}

impl<'a> Media<'a> {
    pub(super) fn new(place: MediaPlace, cx: &'a App) -> Self {
        Self {
            cx,
            place,
            held: None,
            slow: None,
        }
    }

    pub(super) fn holding(mut self, held: Option<&'a HeldMedia>) -> Self {
        self.held = held;
        self
    }

    /// Whether the window still has the media open that the script began with.
    fn is_still_open(&self) -> bool {
        let Some(held) = self.held else {
            return true;
        };
        let opened = |timeline: &MediaTimeline| {
            let [video, audio] = [timeline.video_path(), timeline.audio_path()];
            [video, audio].map(|path| path.map(Path::to_path_buf))
        };
        let now = media_session_in(self.place.window, self.cx)
            .map(|media| opened(media.read(self.cx).timeline()));
        now == held.timeline.as_ref().map(opened)
    }

    pub(super) fn timeline<R>(&self, read: impl FnOnce(&MediaTimeline) -> Option<R>) -> Option<R> {
        if let Some(held) = self.held {
            return read(held.timeline.as_ref()?);
        }
        let media = media_session_in(self.place.window, self.cx)?;
        read(media.read(self.cx).timeline())
    }

    fn video_setup(&self) -> VideoSetup {
        if let Some(held) = self.held {
            return held.setup.clone();
        }
        self.cx
            .try_global::<MacroMediaHandle>()
            .map(|source| source.0.video_setup(self.place, self.cx))
            .unwrap_or_default()
    }
}

fn frame_starts(timecodes: &Timecodes) -> Vec<i64> {
    match timecodes {
        Timecodes::Vfr { pts_ms, .. } => pts_ms.clone(),
        _ => (0..timecodes.frame_count())
            .map_while(|frame| timecodes.ms_at_frame(frame))
            .collect(),
    }
}

pub(super) fn path_text(path: Option<&Path>) -> String {
    path.map(|path| path.to_string_lossy().into_owned())
        .unwrap_or_default()
}

impl MacroMediaPort for Media<'_> {
    fn frame_times(&self) -> Option<AegisubFrameTimes> {
        self.timeline(|timeline| {
            AegisubFrameTimes::from_frame_starts(frame_starts(timeline.timecodes()))
        })
    }

    fn video_size(&self) -> Option<VideoSize> {
        self.timeline(|timeline| {
            let video = timeline.video().filter(|v| v.width > 0 && v.height > 0)?;
            let divisor = gcd_u64(video.width as u64, video.height as u64) as i32;
            Some(VideoSize {
                width: video.width,
                height: video.height,
                ar_x: video.width / divisor,
                ar_y: video.height / divisor,
            })
        })
    }

    fn keyframes(&self) -> Option<Vec<i64>> {
        self.timeline(|timeline| {
            timeline.video()?;
            Some(
                timeline
                    .keyframes()
                    .iter()
                    .copied()
                    .map(i64::from)
                    .collect(),
            )
        })
    }

    fn frame(&mut self, number: i64, with_subtitles: bool, reply: FrameReply) {
        if !self.is_still_open() {
            return reply(None);
        }
        self.slow = Some(SlowRead::Frame {
            place: self.place,
            number,
            with_subtitles,
            reply,
        });
    }

    fn audio_selection(&self) -> Option<(i64, i64)> {
        if let Some(held) = self.held {
            return held.audio_selection;
        }
        self.timeline(|timeline| timeline.audio_path().map(|_| ()))?;
        let session = self.place.session(self.cx)?;
        let active = session.selection().active?;
        let draft = session.draft_record().filter(|line| line.id == active);
        let line = match &draft {
            Some(line) => line,
            None => session.document().line(active)?,
        };
        Some((
            line.start.value.microseconds() / 1000,
            line.end.value.microseconds() / 1000,
        ))
    }

    fn project(&self) -> Option<ProjectProperties> {
        let open = self.timeline(|timeline| {
            Some(ProjectProperties {
                video_frame_shown: timeline.current_frame().unwrap_or(0),
                audio_file: path_text(timeline.audio_path()),
                video_file: path_text(timeline.video_path()),
                ..ProjectProperties::default()
            })
        });
        Some(ProjectProperties {
            video_setup: self.video_setup(),
            ..open.unwrap_or_default()
        })
    }

    fn file_name(&self) -> Option<String> {
        let path = self.place.subtitle_path(self.cx)?;
        Some(path.file_name()?.to_string_lossy().into_owned())
    }

    fn peak_audio(&self) -> PeakAudio {
        if !self.is_still_open() {
            return PeakAudio::None;
        }
        let source = self.cx.try_global::<MacroMediaHandle>();
        source.map_or(PeakAudio::None, |source| {
            source.0.sound(self.place, self.cx)
        })
    }

    fn measure_peaks(&mut self, work: PeakWork, reply: Box<dyn FnOnce(FrequencyPeaks)>) {
        self.slow = Some(SlowRead::Peaks(work, reply));
    }
}
