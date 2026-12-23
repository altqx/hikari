use std::borrow::Cow;
use std::collections::HashMap;
use std::ops::{Deref, DerefMut};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::{Context, Entity, EventEmitter, Global, SharedString};
use hikari_document::{DocumentId, LineId};
use hikari_seams::{
    AudioMetadata, AudioTrackMeta, ChapterMarker, EditorField, EditorFocusChannel,
    EditorFocusRequest, FontEnvironment, MediaTimeline, PlaybackClock, ProblemCounts,
    ProblemMarker, ProblemMarkersSnapshot, ProblemMarkersStore, ProblemSeverity, RowMark,
    RowMarksSnapshot, RowMarksStore, ServiceRegistry, TextOffsetSpace, Timecodes, VideoMetadata,
};
use hikari_task_pool::TaskPool;

use crate::adapters::{I18nEntity, SettingsEntity, SharedSessionEntity, WorkspaceEntity};
use crate::inline_overlay::InlineOverlayHost;
use crate::occlusion::OverlayOcclusion;
use crate::overlays::ToastHost;
use crate::video_preview::{PreviewSource, VideoChange, VideoPreviews};

/// Event emitted by [`MediaSessionEntity`] when clock, timeline, preview, or memory fonts change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct MediaSessionChanged {
    pub clock_changed: bool,
    /// Anything on the timeline but the shown frame.
    pub timeline_changed: bool,
    /// What the video shows, and the clock with it: comes for every frame while it plays.
    pub frame_changed: bool,
    pub preview_changed: bool,
    pub fonts_changed: bool,
    pub clock_generation: u64,
    pub timeline_generation: u64,
}

/// What another panel asks of the video. The Video panel carries it out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VideoRequest {
    /// Play this time over and over until a pause or a seek.
    LoopSpan {
        start_ms: i64,
        end_ms: i64,
    },
    Pause,
}

/// Thin GPUI [`Entity`] adapter over `hikari-seams` [`PlaybackClock`] and [`MediaTimeline`].
pub struct MediaSessionEntity {
    clock: PlaybackClock,
    timeline: MediaTimeline,
    previews: VideoPreviews,
    video_loops: bool,
    font_environment: FontEnvironment,
}

impl EventEmitter<MediaSessionChanged> for MediaSessionEntity {}
impl EventEmitter<VideoRequest> for MediaSessionEntity {}

/// Whether karaoke tap timing is on in the Audio panel.
pub struct TapTimingOn(pub bool);

impl Global for TapTimingOn {}

impl Default for MediaSessionEntity {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaSessionEntity {
    pub fn new() -> Self {
        Self {
            clock: PlaybackClock::default(),
            timeline: MediaTimeline::new(),
            previews: VideoPreviews::default(),
            video_loops: false,
            font_environment: FontEnvironment::default(),
        }
    }

    pub(crate) fn with_font_environment(mut self, fonts: FontEnvironment) -> Self {
        self.font_environment = fonts;
        self
    }

    pub fn clock(&self) -> &PlaybackClock {
        &self.clock
    }

    pub fn timeline(&self) -> &MediaTimeline {
        &self.timeline
    }

    pub(crate) fn video_previews(&self) -> &VideoPreviews {
        &self.previews
    }

    pub fn font_environment(&self) -> &FontEnvironment {
        &self.font_environment
    }

    #[inline]
    pub fn position_us(&self, now: Instant) -> i64 {
        self.clock.position_us(now)
    }

    #[inline]
    pub fn position_ms(&self, now: Instant) -> i64 {
        self.clock.position_ms(now)
    }

    #[inline]
    pub fn is_playing(&self) -> bool {
        self.clock.is_playing()
    }

    #[inline]
    pub fn current_frame(&self) -> Option<i64> {
        self.timeline.current_frame()
    }

    pub fn update_clock(
        &mut self,
        f: impl FnOnce(&mut PlaybackClock),
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.clock.generation();
        f(&mut self.clock);
        let after = self.clock.generation();
        if after == before {
            return false;
        }
        cx.emit(MediaSessionChanged {
            clock_changed: true,
            timeline_changed: false,
            frame_changed: false,
            preview_changed: false,
            fonts_changed: false,
            clock_generation: after,
            timeline_generation: self.timeline.generation(),
        });
        cx.notify();
        true
    }

    pub fn update_timeline(
        &mut self,
        f: impl FnOnce(&mut MediaTimeline),
        cx: &mut Context<Self>,
    ) -> bool {
        let before = self.timeline.generation();
        f(&mut self.timeline);
        let after = self.timeline.generation();
        if after == before {
            return false;
        }
        cx.emit(MediaSessionChanged {
            clock_changed: false,
            timeline_changed: true,
            frame_changed: false,
            preview_changed: false,
            fonts_changed: false,
            clock_generation: self.clock.generation(),
            timeline_generation: after,
        });
        cx.notify();
        true
    }

    pub fn seek_us(&mut self, pts_us: i64, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.seek_us(pts_us, now), cx)
    }

    pub fn seek_ms(&mut self, ms: i64, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.seek_ms(ms, now), cx)
    }

    pub fn play_us(&mut self, at_pts_us: i64, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.play_us(at_pts_us, now), cx)
    }

    pub fn play_ms(&mut self, at_ms: i64, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.play_ms(at_ms, now), cx)
    }

    pub fn resume(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.resume(now), cx)
    }

    pub fn pause(&mut self, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.pause(now), cx)
    }

    pub fn set_rate(&mut self, rate: f64, now: Instant, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.set_rate(rate, now), cx)
    }

    /// Whether the video plays one span over and over.
    pub fn video_loops(&self) -> bool {
        self.video_loops
    }

    pub fn set_video_loops(&mut self, loops: bool, cx: &mut Context<Self>) {
        if self.video_loops != loops {
            self.video_loops = loops;
            cx.notify();
        }
    }

    pub fn sync_audio_master_us(
        &mut self,
        audio_pts_us: i64,
        now: Instant,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_clock(|clock| clock.sync_audio_master_us(audio_pts_us, now), cx)
    }

    pub fn set_audio_offset_us(&mut self, offset_us: i64, cx: &mut Context<Self>) -> bool {
        self.update_clock(|clock| clock.set_audio_offset_us(offset_us), cx)
    }

    pub fn set_current_frame(&mut self, frame: Option<i64>, cx: &mut Context<Self>) -> bool {
        if self.timeline.current_frame() == frame {
            return false;
        }
        self.timeline.set_current_frame(frame);
        self.emit_frame_changed(cx);
        true
    }

    /// Takes over what the Video panel shows: the frame, its time and whether it plays. The clock is
    /// anchored at `pts_us`, the frame's start, also when paused.
    pub fn show_video_frame(
        &mut self,
        frame: i64,
        pts_us: i64,
        playing: bool,
        now: Instant,
        cx: &mut Context<Self>,
    ) {
        if playing {
            self.clock.play_us(pts_us, now);
        } else {
            self.clock.pause(now);
            self.clock.seek_us(pts_us, now);
        }
        self.timeline.set_current_frame(Some(frame));
        self.emit_frame_changed(cx);
    }

    fn emit_frame_changed(&self, cx: &mut Context<Self>) {
        cx.emit(MediaSessionChanged {
            clock_changed: false,
            timeline_changed: false,
            frame_changed: true,
            preview_changed: false,
            fonts_changed: false,
            clock_generation: self.clock.generation(),
            timeline_generation: self.timeline.generation(),
        });
        cx.notify();
    }

    pub fn set_video(
        &mut self,
        path: Option<PathBuf>,
        metadata: VideoMetadata,
        timecodes: Timecodes,
        keyframes: Vec<i32>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_timeline(
            |timeline| timeline.set_video(path, metadata, timecodes, keyframes),
            cx,
        )
    }

    pub fn clear_video(&mut self, cx: &mut Context<Self>) -> bool {
        self.update_timeline(MediaTimeline::clear_video, cx)
    }

    pub fn set_audio(
        &mut self,
        path: Option<PathBuf>,
        metadata: AudioMetadata,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_timeline(|timeline| timeline.set_audio(path, metadata), cx)
    }

    pub fn clear_audio(&mut self, cx: &mut Context<Self>) -> bool {
        self.update_timeline(MediaTimeline::clear_audio, cx)
    }

    pub fn set_audio_tracks(
        &mut self,
        tracks: Vec<AudioTrackMeta>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.update_timeline(|timeline| timeline.set_audio_tracks(tracks), cx)
    }

    pub fn set_chapters(&mut self, chapters: Vec<ChapterMarker>, cx: &mut Context<Self>) -> bool {
        self.update_timeline(|timeline| timeline.set_chapters(chapters), cx)
    }

    pub fn set_timecodes(&mut self, timecodes: Timecodes, cx: &mut Context<Self>) -> bool {
        self.update_timeline(|timeline| timeline.set_timecodes(timecodes), cx)
    }

    pub fn set_keyframes(&mut self, keyframes: Vec<i32>, cx: &mut Context<Self>) -> bool {
        self.update_timeline(|timeline| timeline.set_keyframes(keyframes), cx)
    }

    pub(crate) fn set_video_change(
        &mut self,
        source: PreviewSource,
        change: Option<(DocumentId, VideoChange)>,
        cx: &mut Context<Self>,
    ) {
        if !self.previews.set(source, change) {
            return;
        }
        cx.emit(MediaSessionChanged {
            clock_changed: false,
            timeline_changed: false,
            frame_changed: false,
            preview_changed: true,
            fonts_changed: false,
            clock_generation: self.clock.generation(),
            timeline_generation: self.timeline.generation(),
        });
        cx.notify();
    }

    pub fn set_font_environment(&mut self, env: FontEnvironment, cx: &mut Context<Self>) -> bool {
        if self.font_environment == env {
            return false;
        }
        self.font_environment = env;
        cx.emit(MediaSessionChanged {
            clock_changed: false,
            timeline_changed: false,
            frame_changed: false,
            preview_changed: false,
            fonts_changed: true,
            clock_generation: self.clock.generation(),
            timeline_generation: self.timeline.generation(),
        });
        cx.notify();
        true
    }
}

/// Thin GPUI [`Entity`] adapter over [`EditorFocusChannel`] delivering focus jumps to the edit box.
pub struct EditorFocusEntity {
    channel: EditorFocusChannel,
}

impl EventEmitter<EditorFocusRequest> for EditorFocusEntity {}

impl Default for EditorFocusEntity {
    fn default() -> Self {
        Self::new()
    }
}

impl EditorFocusEntity {
    pub fn new() -> Self {
        Self {
            channel: EditorFocusChannel::new(),
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &mut self,
        line: Option<LineId>,
        field: EditorField,
        byte_range: Option<std::ops::Range<usize>>,
        space: TextOffsetSpace,
        select_all: bool,
        reveal_panel: bool,
        cx: &mut Context<Self>,
    ) -> u64 {
        let seq = self
            .channel
            .request(line, field, byte_range, space, select_all, reveal_panel);
        self.publish(cx);
        seq
    }

    pub fn select_only(
        &mut self,
        line: Option<LineId>,
        field: EditorField,
        byte_range: Option<std::ops::Range<usize>>,
        space: TextOffsetSpace,
        cx: &mut Context<Self>,
    ) -> u64 {
        let seq = self.channel.select_only(line, field, byte_range, space);
        self.publish(cx);
        seq
    }

    fn publish(&mut self, cx: &mut Context<Self>) {
        if let Some(req) = self.channel.latest().cloned() {
            cx.emit(req);
        }
        cx.notify();
    }

    pub fn latest(&self) -> Option<&EditorFocusRequest> {
        self.channel.latest()
    }

    pub fn take_if_newer(&self, last_seen: &mut u64) -> Option<EditorFocusRequest> {
        self.channel.take_if_newer(last_seen)
    }

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        self.channel.clear();
        cx.notify();
    }
}

/// Event emitted by [`ProblemsEntity`] when diagnostic markers or row marks update.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProblemsChanged {
    pub problems_generation: u64,
    pub row_marks_generation: u64,
    pub problems_changed: bool,
    pub row_marks_changed: bool,
}

/// The shown QC notes of the active Document, for the Grid's flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct QcMarks {
    pub notes: HashMap<LineId, Vec<String>>,
    pub current: Option<LineId>,
}

/// Thin GPUI [`Entity`] adapter over [`ProblemMarkersStore`] and [`RowMarksStore`].
pub struct ProblemsEntity {
    problems: ProblemMarkersStore,
    row_marks: RowMarksStore,
    row_marks_since: Option<SharedString>,
    qc_marks: QcMarks,
}

impl EventEmitter<ProblemsChanged> for ProblemsEntity {}

impl Default for ProblemsEntity {
    fn default() -> Self {
        Self::new()
    }
}

impl ProblemsEntity {
    pub fn new() -> Self {
        Self {
            problems: ProblemMarkersStore::new(),
            row_marks: RowMarksStore::new(),
            row_marks_since: None,
            qc_marks: QcMarks::default(),
        }
    }

    pub fn snapshot(&self) -> &ProblemMarkersSnapshot {
        self.problems.snapshot()
    }

    pub fn row_marks(&self) -> &RowMarksSnapshot {
        self.row_marks.snapshot()
    }

    pub fn qc_marks(&self) -> &QcMarks {
        &self.qc_marks
    }

    pub fn set_qc_marks(&mut self, marks: QcMarks, cx: &mut Context<Self>) {
        if marks == self.qc_marks {
            return;
        }
        self.qc_marks = marks;
        cx.emit(ProblemsChanged {
            problems_generation: self.problems.snapshot().generation(),
            row_marks_generation: self.row_marks.snapshot().generation(),
            problems_changed: false,
            row_marks_changed: true,
        });
        cx.notify();
    }

    #[inline]
    pub fn worst_severity(&self, line: LineId) -> Option<ProblemSeverity> {
        self.problems.snapshot().worst_severity(line)
    }

    #[inline]
    pub fn for_line(&self, line: LineId) -> &[ProblemMarker] {
        self.problems.snapshot().for_line(line)
    }

    #[inline]
    pub fn counts(&self) -> ProblemCounts {
        self.problems.snapshot().counts_by_severity()
    }

    #[inline]
    pub fn has_marks(&self, line: LineId) -> bool {
        self.row_marks.snapshot().has_marks(line)
    }

    #[inline]
    pub fn marks_for_line(&self, line: LineId) -> &[RowMark] {
        self.row_marks.snapshot().for_line(line)
    }

    pub fn replace_source(
        &mut self,
        source: impl Into<Cow<'static, str>>,
        markers: Vec<ProblemMarker>,
        document_revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.problems
            .replace_source(source, markers, document_revision);
        cx.emit(ProblemsChanged {
            problems_generation: self.problems.snapshot().generation(),
            row_marks_generation: self.row_marks.snapshot().generation(),
            problems_changed: true,
            row_marks_changed: false,
        });
        cx.notify();
    }

    pub fn clear_source(&mut self, source: &str, document_revision: u64, cx: &mut Context<Self>) {
        self.problems.clear_source(source, document_revision);
        cx.emit(ProblemsChanged {
            problems_generation: self.problems.snapshot().generation(),
            row_marks_generation: self.row_marks.snapshot().generation(),
            problems_changed: true,
            row_marks_changed: false,
        });
        cx.notify();
    }

    pub fn replace_row_marks(
        &mut self,
        source: impl Into<Cow<'static, str>>,
        marks: Vec<RowMark>,
        cx: &mut Context<Self>,
    ) {
        self.row_marks.replace_source(source, marks);
        cx.emit(ProblemsChanged {
            problems_generation: self.problems.snapshot().generation(),
            row_marks_generation: self.row_marks.snapshot().generation(),
            problems_changed: false,
            row_marks_changed: true,
        });
        cx.notify();
    }

    /// What the source control marks compare with, when that isn't the last commit.
    pub fn row_marks_since(&self) -> Option<&SharedString> {
        self.row_marks_since.as_ref()
    }

    pub fn set_row_marks_since(&mut self, since: Option<SharedString>, cx: &mut Context<Self>) {
        if self.row_marks_since == since {
            return;
        }
        self.row_marks_since = since;
        cx.emit(ProblemsChanged {
            problems_generation: self.problems.snapshot().generation(),
            row_marks_generation: self.row_marks.snapshot().generation(),
            problems_changed: false,
            row_marks_changed: true,
        });
        cx.notify();
    }

    pub fn clear_row_marks(&mut self, source: &str, cx: &mut Context<Self>) {
        self.row_marks.clear_source(source);
        cx.emit(ProblemsChanged {
            problems_generation: self.problems.snapshot().generation(),
            row_marks_generation: self.row_marks.snapshot().generation(),
            problems_changed: false,
            row_marks_changed: true,
        });
        cx.notify();
    }
}

/// GPUI [`Global`] wrapper around [`ServiceRegistry`] populated by `hikari-app`.
#[derive(Clone, Default)]
pub struct ServiceRegistryGlobal(pub ServiceRegistry);

impl Global for ServiceRegistryGlobal {}

impl ServiceRegistryGlobal {
    pub fn new(registry: ServiceRegistry) -> Self {
        Self(registry)
    }
}

impl Deref for ServiceRegistryGlobal {
    type Target = ServiceRegistry;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl DerefMut for ServiceRegistryGlobal {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

/// GPUI [`Global`] wrapper for the shared background [`TaskPool`].
#[derive(Clone)]
pub struct TaskPoolGlobal(pub Arc<TaskPool>);

impl Global for TaskPoolGlobal {}

impl Deref for TaskPoolGlobal {
    type Target = TaskPool;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

macro_rules! global_entity_handle {
    ($doc:literal, $name:ident, $entity:ty) => {
        #[doc = $doc]
        #[derive(Clone)]
        pub struct $name(pub Entity<$entity>);

        impl Global for $name {}

        impl Deref for $name {
            type Target = Entity<$entity>;

            fn deref(&self) -> &Self::Target {
                &self.0
            }
        }
    };
}

global_entity_handle!(
    "Global handle to the application [`SettingsEntity`].",
    SettingsHandle,
    SettingsEntity
);
global_entity_handle!(
    "Global handle to the application [`I18nEntity`].",
    I18nHandle,
    I18nEntity
);
global_entity_handle!(
    "Global handle to the application [`WorkspaceEntity`].",
    WorkspaceHandle,
    WorkspaceEntity
);
global_entity_handle!(
    "Global handle to the application [`SharedSessionEntity`].",
    SharedSessionHandle,
    SharedSessionEntity
);
global_entity_handle!(
    "Global handle to the application [`MediaSessionEntity`].",
    MediaSessionHandle,
    MediaSessionEntity
);
global_entity_handle!(
    "Global handle to the application [`EditorFocusEntity`].",
    EditorFocusHandle,
    EditorFocusEntity
);
global_entity_handle!(
    "Global handle to the application [`ProblemsEntity`].",
    ProblemsHandle,
    ProblemsEntity
);
global_entity_handle!(
    "Global handle to the [`ToastHost`] with the notices of every main window.",
    ToastHandle,
    ToastHost
);
global_entity_handle!(
    "Global handle to the main window [`InlineOverlayHost`].",
    InlineOverlayHandle,
    InlineOverlayHost
);
global_entity_handle!(
    "Global handle to the application [`OverlayOcclusion`] coordinator.",
    OverlayOcclusionHandle,
    OverlayOcclusion
);
