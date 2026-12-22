use crate::MediaIndex;
use hikari_subtitle::{DocumentTime, FrameRate, FrameTimeline, Provenance, VideoFrameIndex};
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Video stream properties matching `hikari-media-protocol::replies::Opened`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct VideoMetadata {
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub aspect_override: Option<f64>,
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
    pub bit_depth: i32,
    pub frame_count: i64,
    pub duration_ms: i64,
}

impl VideoMetadata {
    /// Pixel aspect ratio (`sar_num / sar_den`), defaulting to `1.0` when unspecified.
    pub fn pixel_aspect_ratio(self) -> f64 {
        if self.sar_num > 0 && self.sar_den > 0 {
            f64::from(self.sar_num) / f64::from(self.sar_den)
        } else {
            1.0
        }
    }

    /// Display aspect ratio expressed as `height / width`, matching `hikari-video-panel-fit`.
    pub fn display_aspect_height_over_width(self) -> Option<f64> {
        if let Some(override_w_over_h) = self.aspect_override
            && override_w_over_h.is_finite()
            && override_w_over_h > 0.0
        {
            return Some(1.0 / override_w_over_h);
        }
        if self.width <= 0 || self.height <= 0 {
            return None;
        }
        let display_w = f64::from(self.width) * self.pixel_aspect_ratio();
        if !display_w.is_finite() || display_w <= 0.0 {
            return None;
        }
        let aspect = f64::from(self.height) / display_w;
        aspect.is_finite().then_some(aspect)
    }
}

/// Attached audio stream properties shared between audio, video, and timing panels.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioMetadata {
    pub sample_rate: i32,
    pub channels: i32,
    pub sample_count: i64,
    pub duration_ms: i64,
    pub track: i32,
    pub delay_frames: i64,
}

/// Metadata describing an audio track discovered when opening a video container.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioTrackMeta {
    pub track: i32,
    pub language: String,
    pub title: String,
    pub channels: i32,
    pub sample_rate: i32,
}

/// Chapter boundary from a video container.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ChapterMarker {
    pub start_ms: i64,
    pub end_ms: i64,
    pub title: String,
}

/// Live ASS script override published by Template Editor (B10) for Video (B3) without mutating `Document`.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct VideoPreviewOverride {
    pub ass_bytes: Arc<[u8]>,
    pub revision: u64,
    pub active: bool,
}

impl VideoPreviewOverride {
    pub fn active(ass_bytes: Arc<[u8]>, revision: u64) -> Self {
        Self {
            ass_bytes,
            revision,
            active: true,
        }
    }

    pub fn inactive() -> Self {
        Self::default()
    }
}

/// Frame-to-millisecond mapping for CFR and VFR video streams.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Timecodes {
    #[default]
    None,
    Cfr {
        fps_num: i64,
        fps_den: i64,
        frame_count: i64,
    },
    Vfr {
        pts_ms: Vec<i64>,
        default_frame_ms: f64,
    },
}

impl Timecodes {
    /// Builds a CFR mapping; returns `Timecodes::None` when the rate is non-positive.
    pub fn cfr(fps_num: i64, fps_den: i64, frame_count: i64) -> Self {
        if fps_num <= 0 || fps_den <= 0 || frame_count <= 0 {
            return Self::None;
        }
        Self::Cfr {
            fps_num,
            fps_den,
            frame_count,
        }
    }

    /// Builds a monotonic VFR mapping from per-frame timestamps in milliseconds.
    pub fn vfr(mut pts_ms: Vec<i64>, default_frame_ms: f64) -> Self {
        if pts_ms.is_empty() {
            return Self::None;
        }
        for i in 1..pts_ms.len() {
            if pts_ms[i] < pts_ms[i - 1] {
                pts_ms[i] = pts_ms[i - 1];
            }
        }
        let fallback = if default_frame_ms.is_finite() && default_frame_ms > 0.0 {
            default_frame_ms
        } else {
            1000.0 / 23.976
        };
        Self::Vfr {
            pts_ms,
            default_frame_ms: fallback,
        }
    }

    /// Builds the canonical `hikari_subtitle::FrameTimeline` for these timecodes.
    pub fn to_frame_timeline(&self) -> Option<FrameTimeline> {
        match self {
            Self::None => None,
            Self::Cfr {
                fps_num,
                fps_den,
                frame_count,
            } => {
                if *frame_count <= 0 {
                    return None;
                }
                let rate = FrameRate::make(*fps_num, *fps_den, Provenance::Exact).ok()?;
                Some(FrameTimeline::constant_rate(
                    rate,
                    DocumentTime::from_microseconds(0),
                    Some(*frame_count),
                ))
            }
            Self::Vfr {
                pts_ms,
                default_frame_ms,
            } => {
                if pts_ms.is_empty() {
                    return None;
                }
                let starts: Vec<DocumentTime> = pts_ms
                    .iter()
                    .map(|&ms| {
                        DocumentTime::from_milliseconds(ms)
                            .unwrap_or_else(|_| DocumentTime::from_microseconds(i64::MAX))
                    })
                    .collect();
                let last_end = pts_ms.last().and_then(|&last| {
                    DocumentTime::from_milliseconds(
                        last.saturating_add(default_frame_ms.round() as i64),
                    )
                    .ok()
                });
                Some(FrameTimeline::indexed(starts, last_end))
            }
        }
    }

    pub const fn has_exact_timebase(&self) -> bool {
        !matches!(self, Self::None)
    }

    pub fn frame_count(&self) -> i64 {
        match self {
            Self::None => 0,
            Self::Cfr { frame_count, .. } => *frame_count,
            Self::Vfr { pts_ms, .. } => pts_ms.len() as i64,
        }
    }

    /// Maps a timestamp in milliseconds to its zero-based frame index without allocating.
    #[inline]
    pub fn frame_at_ms(&self, ms: i64) -> Option<i64> {
        match self {
            Self::None => None,
            Self::Cfr {
                fps_num,
                fps_den,
                frame_count,
            } => {
                if *frame_count <= 0 || *fps_num <= 0 || *fps_den <= 0 {
                    return None;
                }
                if ms <= 0 {
                    return Some(0);
                }
                let num = i128::from(ms) * i128::from(*fps_num);
                let den = i128::from(*fps_den) * 1000;
                let frame = (num / den).clamp(0, i128::from(*frame_count - 1)) as i64;
                Some(frame)
            }
            Self::Vfr { pts_ms, .. } => {
                if pts_ms.is_empty() {
                    return None;
                }
                if ms <= pts_ms[0] {
                    return Some(0);
                }
                let idx = pts_ms.partition_point(|&t| t <= ms);
                Some(idx.saturating_sub(1).min(pts_ms.len() - 1) as i64)
            }
        }
    }

    /// Maps a start (`is_end == false`) or exclusive end (`is_end == true`) timestamp to a frame index.
    #[inline]
    pub fn frame_at_ms_for(&self, ms: i64, is_end: bool) -> Option<i64> {
        if !is_end {
            return self.frame_at_ms(ms);
        }
        let f = self.frame_at_ms(ms.saturating_sub(1))?;
        Some(f.max(0))
    }

    /// Maps a zero-based frame index to its presentation timestamp in milliseconds without allocating.
    #[inline]
    pub fn ms_at_frame(&self, frame: i64) -> Option<i64> {
        if frame < 0 {
            return None;
        }
        match self {
            Self::None => None,
            Self::Cfr {
                fps_num,
                fps_den,
                frame_count,
            } => {
                if *frame_count <= 0 || *fps_num <= 0 || *fps_den <= 0 {
                    return None;
                }
                let clamped = frame.min(*frame_count - 1);
                let num = i128::from(clamped) * i128::from(*fps_den) * 1000;
                let den = i128::from(*fps_num);
                let ms = ((num + den / 2) / den).clamp(0, i128::from(i64::MAX)) as i64;
                Some(ms)
            }
            Self::Vfr { pts_ms, .. } => {
                let idx = usize::try_from(frame).ok()?;
                pts_ms.get(idx).copied()
            }
        }
    }

    /// Maps a frame index to start (`is_end == false`) or end (`is_end == true`) boundary ms.
    #[inline]
    pub fn ms_at_frame_for(&self, frame: i64, is_end: bool) -> Option<i64> {
        let (start, end) = self.frame_bounds_ms(frame)?;
        Some(if is_end { end } else { start })
    }

    /// Returns `(start_ms, end_ms)` of `frame` without allocating.
    #[inline]
    pub fn frame_bounds_ms(&self, frame: i64) -> Option<(i64, i64)> {
        let start = self.ms_at_frame(frame)?;
        let end = match self {
            Self::None => return None,
            Self::Cfr {
                fps_num,
                fps_den,
                frame_count,
            } => {
                if frame + 1 < *frame_count {
                    self.ms_at_frame(frame + 1).unwrap_or(start)
                } else {
                    let num = i128::from(frame + 1) * i128::from(*fps_den) * 1000;
                    let den = i128::from(*fps_num);
                    ((num + den / 2) / den).clamp(i128::from(start), i128::from(i64::MAX)) as i64
                }
            }
            Self::Vfr {
                pts_ms,
                default_frame_ms,
            } => {
                let next_idx = usize::try_from(frame + 1).ok();
                if let Some(next) = next_idx.and_then(|i| pts_ms.get(i)).copied() {
                    next.max(start)
                } else {
                    start.saturating_add(default_frame_ms.round() as i64)
                }
            }
        };
        Some((start, end))
    }
}

const CENTISECOND_MARGIN: i64 = 5;

fn keyframe_times_without_video(frame: i32) -> (i64, i64) {
    let frame_ms = 1000.0 / (24_000.0_f32 / 1_001.0_f32);
    let shown = (f64::from(frame.max(0)) * f64::from(frame_ms)) as i64;
    (shown, (shown - 21) / 10 * 10)
}

/// Shared attached-media metadata, timecodes, chapters, and keyframes across panels.
#[derive(Clone, Debug)]
pub struct MediaTimeline {
    video_path: Option<PathBuf>,
    audio_path: Option<PathBuf>,
    video_index: Option<MediaIndex>,
    video: Option<VideoMetadata>,
    audio: Option<AudioMetadata>,
    audio_tracks: Arc<[AudioTrackMeta]>,
    chapters: Arc<[ChapterMarker]>,
    timecodes: Timecodes,
    frame_timeline: Option<FrameTimeline>,
    keyframes: Vec<i32>,
    keyframes_ms: Arc<[i64]>,
    keyframe_snap_ms: Arc<[i64]>,
    current_frame: Option<i64>,
    generation: u64,
    video_openings: u64,
}

impl Default for MediaTimeline {
    fn default() -> Self {
        Self::new()
    }
}

impl MediaTimeline {
    pub fn new() -> Self {
        Self {
            video_path: None,
            audio_path: None,
            video_index: None,
            video: None,
            audio: None,
            audio_tracks: Arc::from([]),
            chapters: Arc::from([]),
            timecodes: Timecodes::None,
            frame_timeline: None,
            keyframes: Vec::new(),
            keyframes_ms: Arc::from([]),
            keyframe_snap_ms: Arc::from([]),
            current_frame: None,
            generation: 1,
            video_openings: 0,
        }
    }

    pub fn video_path(&self) -> Option<&Path> {
        self.video_path.as_deref()
    }

    pub fn audio_path(&self) -> Option<&Path> {
        self.audio_path.as_deref()
    }

    /// The open video's index, for opening its audio.
    pub fn video_index(&self) -> Option<&MediaIndex> {
        self.video_index.as_ref()
    }

    pub const fn video(&self) -> Option<VideoMetadata> {
        self.video
    }

    pub const fn audio(&self) -> Option<AudioMetadata> {
        self.audio
    }

    pub fn audio_tracks(&self) -> &Arc<[AudioTrackMeta]> {
        &self.audio_tracks
    }

    pub fn chapters(&self) -> &Arc<[ChapterMarker]> {
        &self.chapters
    }

    pub const fn timecodes(&self) -> &Timecodes {
        &self.timecodes
    }

    #[inline]
    pub fn frame_timeline(&self) -> Option<&FrameTimeline> {
        self.frame_timeline.as_ref()
    }

    pub const fn has_exact_timebase(&self) -> bool {
        self.timecodes.has_exact_timebase()
    }

    pub fn keyframes(&self) -> &[i32] {
        &self.keyframes
    }

    pub fn keyframes_ms(&self) -> &Arc<[i64]> {
        &self.keyframes_ms
    }

    /// The time a line boundary takes when it snaps to each keyframe.
    pub fn keyframe_snap_ms(&self) -> &Arc<[i64]> {
        &self.keyframe_snap_ms
    }

    pub const fn current_frame(&self) -> Option<i64> {
        self.current_frame
    }

    /// Counts the changes; a new current frame alone is not one.
    pub const fn generation(&self) -> u64 {
        self.generation
    }

    /// Counts video opens and unloads, so reopening the same file still changes it.
    pub const fn video_openings(&self) -> u64 {
        self.video_openings
    }

    #[inline]
    pub fn frame_at_ms(&self, ms: i64) -> Option<i64> {
        let tl = self.frame_timeline.as_ref()?;
        let count = tl.frame_count()?;
        if count <= 0 {
            return None;
        }
        if ms <= 0 {
            return Some(0);
        }
        let Ok(t) = DocumentTime::from_milliseconds(ms) else {
            return Some(count - 1);
        };
        match tl.frame_containing(t) {
            Ok(idx) => Some(idx.value()),
            Err(_) => {
                if let Ok(first_us) = tl.frame_start_microseconds(VideoFrameIndex::new(0))
                    && i128::from(t.microseconds()) * i128::from(first_us.denominator())
                        < i128::from(first_us.numerator())
                {
                    return Some(0);
                }
                Some(count - 1)
            }
        }
    }

    #[inline]
    pub fn frame_at_ms_for(&self, ms: i64, is_end: bool) -> Option<i64> {
        if !is_end {
            return self.frame_at_ms(ms);
        }
        let f = self.frame_at_ms(ms.saturating_sub(1))?;
        Some(f.max(0))
    }

    #[inline]
    pub fn ms_at_frame(&self, frame: i64) -> Option<i64> {
        if frame < 0 {
            return None;
        }
        let tl = self.frame_timeline.as_ref()?;
        let target = match self.timecodes {
            Timecodes::Cfr { frame_count, .. } if frame_count > 0 => frame.min(frame_count - 1),
            _ => frame,
        };
        let us = tl
            .frame_start_microseconds(VideoFrameIndex::new(target))
            .ok()?;
        let num = i128::from(us.numerator());
        let den = i128::from(us.denominator()) * 1000;
        Some(((num + den / 2) / den).clamp(0, i128::from(i64::MAX)) as i64)
    }

    #[inline]
    pub fn ms_at_frame_for(&self, frame: i64, is_end: bool) -> Option<i64> {
        let (start, end) = self.frame_bounds_ms(frame)?;
        Some(if is_end { end } else { start })
    }

    #[inline]
    pub fn frame_bounds_ms(&self, frame: i64) -> Option<(i64, i64)> {
        let start = self.ms_at_frame(frame)?;
        let count = self.frame_timeline.as_ref()?.frame_count()?;
        let end = if frame + 1 < count {
            self.ms_at_frame(frame + 1)?.max(start)
        } else {
            self.timecodes.frame_bounds_ms(frame)?.1
        };
        Some((start, end))
    }

    /// Finds the previous (`direction < 0`), next (`direction > 0`), or closest (`direction == 0`) keyframe.
    #[inline]
    pub fn nearest_keyframe(&self, frame: i32, direction: i32) -> Option<i32> {
        if self.keyframes.is_empty() {
            return None;
        }
        if direction < 0 {
            let idx = self.keyframes.partition_point(|&kf| kf < frame);
            idx.checked_sub(1).map(|i| self.keyframes[i])
        } else if direction > 0 {
            let idx = self.keyframes.partition_point(|&kf| kf <= frame);
            self.keyframes.get(idx).copied()
        } else {
            let idx = self.keyframes.partition_point(|&kf| kf < frame);
            match (
                idx.checked_sub(1).map(|i| self.keyframes[i]),
                self.keyframes.get(idx).copied(),
            ) {
                (Some(prev), Some(next)) => {
                    if i64::from(frame) - i64::from(prev) <= i64::from(next) - i64::from(frame) {
                        Some(prev)
                    } else {
                        Some(next)
                    }
                }
                (Some(prev), None) => Some(prev),
                (None, Some(next)) => Some(next),
                (None, None) => None,
            }
        }
    }

    pub fn set_video(
        &mut self,
        path: Option<PathBuf>,
        metadata: VideoMetadata,
        timecodes: Timecodes,
        keyframes: Vec<i32>,
    ) {
        self.video_path = path;
        self.video = Some(metadata);
        self.frame_timeline = timecodes.to_frame_timeline();
        self.timecodes = timecodes;
        self.set_keyframes_inner(keyframes);
        self.video_openings = self.video_openings.wrapping_add(1);
        self.bump();
    }

    pub fn set_video_index(&mut self, index: Option<MediaIndex>) {
        if self.video_index == index {
            return;
        }
        self.video_index = index;
        self.bump();
    }

    pub fn set_audio_tracks(&mut self, tracks: Vec<AudioTrackMeta>) {
        self.audio_tracks = Arc::from(tracks);
        self.bump();
    }

    pub fn set_chapters(&mut self, chapters: Vec<ChapterMarker>) {
        self.chapters = Arc::from(chapters);
        self.bump();
    }

    pub fn set_current_frame(&mut self, frame: Option<i64>) {
        self.current_frame = frame;
    }

    pub fn clear_video(&mut self) {
        if self.video_path.is_none()
            && self.video.is_none()
            && self.video_index.is_none()
            && self.audio_tracks.is_empty()
            && self.chapters.is_empty()
            && matches!(self.timecodes, Timecodes::None)
            && self.keyframes.is_empty()
            && self.current_frame.is_none()
        {
            return;
        }
        self.video_path = None;
        self.video_index = None;
        self.video = None;
        self.audio_tracks = Arc::from([]);
        self.chapters = Arc::from([]);
        self.timecodes = Timecodes::None;
        self.frame_timeline = None;
        self.keyframes.clear();
        self.keyframes_ms = Arc::from([]);
        self.keyframe_snap_ms = Arc::from([]);
        self.current_frame = None;
        self.video_openings = self.video_openings.wrapping_add(1);
        self.bump();
    }

    pub fn set_audio(&mut self, path: Option<PathBuf>, metadata: AudioMetadata) {
        self.audio_path = path;
        self.audio = Some(metadata);
        self.bump();
    }

    pub fn clear_audio(&mut self) {
        if self.audio_path.is_none() && self.audio.is_none() {
            return;
        }
        self.audio_path = None;
        self.audio = None;
        self.bump();
    }

    pub fn set_timecodes(&mut self, timecodes: Timecodes) {
        self.frame_timeline = timecodes.to_frame_timeline();
        self.timecodes = timecodes;
        self.rebuild_keyframes_ms();
        self.bump();
    }

    pub fn set_keyframes(&mut self, keyframes: Vec<i32>) {
        self.set_keyframes_inner(keyframes);
        self.bump();
    }

    fn set_keyframes_inner(&mut self, mut keyframes: Vec<i32>) {
        keyframes.sort_unstable();
        keyframes.dedup();
        self.keyframes = keyframes;
        self.rebuild_keyframes_ms();
    }

    fn rebuild_keyframes_ms(&mut self) {
        let times: Vec<(i64, i64)> = self
            .keyframes
            .iter()
            .filter_map(|&frame| {
                if self.frame_timeline.is_none() {
                    return Some(keyframe_times_without_video(frame));
                }
                let frame = i64::from(frame);
                Some((self.ms_at_frame(frame)?, self.line_start_at_frame(frame)?))
            })
            .collect();
        self.keyframes_ms = times.iter().map(|&(shown, _)| shown).collect();
        self.keyframe_snap_ms = times.iter().map(|&(_, snap)| snap).collect();
    }

    fn line_start_at_frame(&self, frame: i64) -> Option<i64> {
        if frame <= 0 {
            return Some(0);
        }
        let start = self.ms_at_frame(frame)?;
        let previous = self.ms_at_frame(frame - 1)?;
        Some((previous + (start - previous) / 2 + CENTISECOND_MARGIN).min(start))
    }

    fn bump(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}
