//! Mode handoff coordinator between general playback and indexed frame access.

/// Active transport mode of a [`TransportCoordinator`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum TransportMode {
    #[default]
    None,
    General,
    Indexed,
    Switching,
}

/// Reason a transport open or mode handoff did not complete.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HandoffError {
    NotOpen,
    WrongMode,
    Superseded,
    SourceFailure,
}

/// Playback state of a general player.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum PlaybackState {
    #[default]
    Stopped,
    Playing,
    Paused,
}

/// Track metadata reported by a general player.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PlayerTrack {
    pub language: String,
    pub title: String,
    pub codec: String,
}

/// Open media description reported by a general player.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaDescription {
    pub generation: u64,
    pub duration_us: Option<i64>,
    pub seekable: bool,
    pub audio_output: bool,
    pub video_tracks: Vec<PlayerTrack>,
    pub audio_tracks: Vec<PlayerTrack>,
    pub subtitle_tracks: Vec<PlayerTrack>,
    pub active_video: i32,
    pub active_audio: i32,
    pub active_subtitle: i32,
}

impl Default for MediaDescription {
    fn default() -> Self {
        Self {
            generation: 0,
            duration_us: None,
            seekable: false,
            audio_output: false,
            video_tracks: Vec::new(),
            audio_tracks: Vec::new(),
            subtitle_tracks: Vec::new(),
            active_video: -1,
            active_audio: -1,
            active_subtitle: -1,
        }
    }
}

/// First video frame delivered after a general-player time seek.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SeekResult {
    pub generation: u64,
    pub requested_us: i64,
    pub delivered_start_us: i64,
    pub delivered_end_us: Option<i64>,
}

impl SeekResult {
    /// Signed difference between the delivered frame start and the requested time.
    pub fn error_us(&self) -> i64 {
        self.delivered_start_us.saturating_sub(self.requested_us)
    }
}

/// Clock reading from the general player's latest delivered frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlayerClock {
    pub valid: bool,
    pub epoch: u64,
    pub media_us: i64,
    pub monotonic_seconds: f64,
    pub rate: f64,
    pub uncertainty_us: i64,
}

impl Default for PlayerClock {
    fn default() -> Self {
        Self {
            valid: false,
            epoch: 0,
            media_us: 0,
            monotonic_seconds: 0.0,
            rate: 1.0,
            uncertainty_us: 0,
        }
    }
}

/// Indexed timeline metadata needed to translate between timestamps and frame indices.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TransportTimeline {
    pub generation: u64,
    pub time_base_num: i64,
    pub time_base_den: i64,
    pub pts: Vec<i64>,
    pub audio_tracks: Vec<i32>,
}

impl Default for TransportTimeline {
    fn default() -> Self {
        Self {
            generation: 0,
            time_base_num: 1,
            time_base_den: 1000,
            pts: Vec::new(),
            audio_tracks: Vec::new(),
        }
    }
}

/// Decoded frame handed off from the indexed source to the presenter.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransportFrame {
    pub generation: u64,
    pub index: i32,
    pub pts: i64,
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub bgra: Vec<u8>,
}

/// Outcome reported by a presenter after accepting or rejecting a handoff frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    Accepted,
    Rejected,
    Stale,
}

/// Acknowledgement returned once a mode switch has settled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct HandoffAck {
    pub to: TransportMode,
    pub handoff: u64,
    pub carried_us: i64,
    pub indexed_frame: i32,
    pub indexed_frame_us: i64,
    pub delivered: Option<SeekResult>,
}

/// Identifier of an in-flight open or switch request and any prior request it superseded.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct StartedHandoff {
    pub handoff: u64,
    pub superseded: Option<u64>,
}

/// General playback port driven by [`TransportCoordinator`].
pub trait GeneralPlayerPort {
    fn open(&mut self, handoff: u64, path: &str);
    fn seek(&mut self, handoff: u64, us: i64);
    fn stop(&mut self);
    fn select_audio_track(&mut self, index: i32) -> bool;
    fn select_subtitle_track(&mut self, index: i32) -> bool;
    fn clock(&self) -> PlayerClock;
}

/// Indexed media port driven by [`TransportCoordinator`].
pub trait IndexedSourcePort {
    fn open(&mut self, handoff: u64, path: &str);
    fn open_audio(&mut self, handoff: u64, track: i32);
    fn frame(&mut self, handoff: u64, index: i32);
    fn cancel_reads(&mut self);
}

/// Editor audio output port stopped when switching away from indexed editing.
pub trait AudioOutputPort {
    fn stop(&mut self);
}

/// Optional presenter port that displays the first indexed frame before handoff completes.
pub trait PresenterPort {
    fn present(&mut self, handoff: u64, frame: TransportFrame);
}

#[derive(Clone, Debug)]
enum Pending {
    Opening {
        handoff: u64,
        path: String,
        audio_ordinal: i32,
        resolved_ordinal: usize,
    },
    ToIndexed {
        handoff: u64,
        ack: HandoffAck,
        awaiting_present: bool,
    },
    ToGeneral {
        handoff: u64,
        ack: HandoffAck,
    },
}

impl Pending {
    fn handoff(&self) -> u64 {
        match *self {
            Self::Opening { handoff, .. }
            | Self::ToIndexed { handoff, .. }
            | Self::ToGeneral { handoff, .. } => handoff,
        }
    }
}

/// Coordinates open and mode handoffs between general playback and indexed frame access.
#[derive(Clone, Debug, Default)]
pub struct TransportCoordinator {
    mode: TransportMode,
    timeline: TransportTimeline,
    handoff: u64,
    indexed_frame: i32,
    pending: Option<Pending>,
}

impl TransportCoordinator {
    /// Creates an idle coordinator with no open media.
    pub fn new() -> Self {
        Self {
            mode: TransportMode::None,
            timeline: TransportTimeline::default(),
            handoff: 0,
            indexed_frame: -1,
            pending: None,
        }
    }

    pub fn mode(&self) -> TransportMode {
        self.mode
    }

    pub fn indexed_frame(&self) -> i32 {
        self.indexed_frame
    }

    pub fn timeline(&self) -> &TransportTimeline {
        &self.timeline
    }

    /// Presentation timestamp of `index` in microseconds, rounded to nearest.
    pub fn frame_start_us(&self, index: i32) -> i64 {
        let Ok(idx) = usize::try_from(index) else {
            return 0;
        };
        let Some(&pts) = self.timeline.pts.get(idx) else {
            return 0;
        };
        let den = i128::from(self.timeline.time_base_den);
        if den == 0 {
            return 0;
        }
        let num = i128::from(pts) * i128::from(self.timeline.time_base_num) * 1_000_000;
        let (num, den) = if den < 0 { (-num, -den) } else { (num, den) };
        let half = den / 2;
        let rounded = if num >= 0 {
            (num + half) / den
        } else {
            (num - half) / den
        };
        rounded.clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64
    }

    /// Frame index whose presentation interval holds `us`, or `-1` before frame 0 or with no table.
    pub fn frame_at(&self, us: i64) -> i32 {
        let Ok(count) = i32::try_from(self.timeline.pts.len()) else {
            return -1;
        };
        if count == 0 || us < self.frame_start_us(0) {
            return -1;
        }
        let mut lo = 0i32;
        let mut hi = count - 1;
        while lo < hi {
            let mid = lo + (hi - lo + 1) / 2;
            if self.frame_start_us(mid) <= us {
                lo = mid;
            } else {
                hi = mid - 1;
            }
        }
        lo
    }

    /// Opens `path` in general mode, matching `audio_ordinal` across the indexed source and player.
    pub fn open(
        &mut self,
        path: impl Into<String>,
        audio_ordinal: i32,
        indexed: &mut impl IndexedSourcePort,
        output: &mut impl AudioOutputPort,
    ) -> StartedHandoff {
        let path = path.into();
        let superseded = self.pending.take().map(|p| p.handoff());
        self.handoff = self.handoff.wrapping_add(1);
        let handoff = self.handoff;
        self.mode = TransportMode::None;
        output.stop();
        indexed.open(handoff, &path);
        self.pending = Some(Pending::Opening {
            handoff,
            path,
            audio_ordinal,
            resolved_ordinal: 0,
        });
        StartedHandoff {
            handoff,
            superseded,
        }
    }

    /// Completes the indexed-source open stage of an in-flight [`Self::open`].
    pub fn on_indexed_opened(
        &mut self,
        handoff: u64,
        result: Result<TransportTimeline, ()>,
        indexed: &mut impl IndexedSourcePort,
        general: &mut impl GeneralPlayerPort,
    ) -> Option<Result<(), HandoffError>> {
        if handoff != self.handoff {
            return Some(Err(HandoffError::Superseded));
        }
        let Some(Pending::Opening {
            path,
            audio_ordinal,
            ..
        }) = self.pending.take()
        else {
            return Some(Err(HandoffError::Superseded));
        };
        let Ok(timeline) = result else {
            return Some(Err(HandoffError::SourceFailure));
        };
        self.timeline = timeline;
        let max_ordinal = self.timeline.audio_tracks.len().saturating_sub(1);
        let clamped = audio_ordinal.max(0) as usize;
        let ordinal = clamped.min(max_ordinal);
        if let Some(&track) = self.timeline.audio_tracks.get(ordinal) {
            indexed.open_audio(handoff, track);
        } else {
            general.open(handoff, &path);
        }
        self.pending = Some(Pending::Opening {
            handoff,
            path,
            audio_ordinal,
            resolved_ordinal: ordinal,
        });
        None
    }

    /// Completes the indexed audio-track open stage of an in-flight [`Self::open`].
    pub fn on_audio_opened(
        &mut self,
        handoff: u64,
        result: Result<(), ()>,
        general: &mut impl GeneralPlayerPort,
    ) -> Option<Result<(), HandoffError>> {
        if handoff != self.handoff {
            return Some(Err(HandoffError::Superseded));
        }
        let Some(Pending::Opening {
            path,
            audio_ordinal,
            resolved_ordinal,
            ..
        }) = self.pending.take()
        else {
            return Some(Err(HandoffError::Superseded));
        };
        if result.is_err() {
            return Some(Err(HandoffError::SourceFailure));
        }
        general.open(handoff, &path);
        self.pending = Some(Pending::Opening {
            handoff,
            path,
            audio_ordinal,
            resolved_ordinal,
        });
        None
    }

    /// Completes the general-player open stage of an in-flight [`Self::open`].
    pub fn on_general_opened(
        &mut self,
        handoff: u64,
        result: Result<MediaDescription, ()>,
        general: &mut impl GeneralPlayerPort,
    ) -> Result<TransportTimeline, HandoffError> {
        if handoff != self.handoff {
            return Err(HandoffError::Superseded);
        }
        let Some(Pending::Opening {
            resolved_ordinal, ..
        }) = self.pending.take()
        else {
            return Err(HandoffError::Superseded);
        };
        let Ok(description) = result else {
            return Err(HandoffError::SourceFailure);
        };
        general.select_subtitle_track(-1);
        if !description.audio_tracks.is_empty() {
            let track = resolved_ordinal.min(description.audio_tracks.len() - 1) as i32;
            general.select_audio_track(track);
        }
        self.mode = TransportMode::General;
        Ok(self.timeline.clone())
    }

    /// Begins switching from general playback to indexed frame access.
    pub fn to_indexed(
        &mut self,
        general: &mut impl GeneralPlayerPort,
        indexed: &mut impl IndexedSourcePort,
    ) -> Result<StartedHandoff, HandoffError> {
        if self.mode == TransportMode::None {
            return Err(HandoffError::NotOpen);
        }
        if self.mode != TransportMode::General {
            return Err(HandoffError::WrongMode);
        }
        self.handoff = self.handoff.wrapping_add(1);
        let handoff = self.handoff;
        self.mode = TransportMode::Switching;
        let carried_us = general.clock().media_us;
        general.stop();
        let index = self.frame_at(carried_us).max(0);
        let ack = HandoffAck {
            to: TransportMode::Indexed,
            handoff,
            carried_us,
            indexed_frame: index,
            indexed_frame_us: self.frame_start_us(index),
            delivered: None,
        };
        self.pending = Some(Pending::ToIndexed {
            handoff,
            ack,
            awaiting_present: false,
        });
        indexed.frame(handoff, index);
        Ok(StartedHandoff {
            handoff,
            superseded: None,
        })
    }

    /// Completes the indexed frame decode stage of an in-flight [`Self::to_indexed`].
    ///
    /// Returns `Some(result)` when the switch settles immediately (on failure or when `presenter`
    /// is `None`), or `None` when the frame has been handed to `presenter` and awaits
    /// [`Self::on_presented`].
    pub fn on_indexed_frame(
        &mut self,
        handoff: u64,
        result: Result<TransportFrame, ()>,
        presenter: Option<&mut dyn PresenterPort>,
    ) -> Option<Result<HandoffAck, HandoffError>> {
        if handoff != self.handoff {
            return None;
        }
        let Some(Pending::ToIndexed {
            ack,
            awaiting_present: false,
            ..
        }) = self.pending.take()
        else {
            return None;
        };
        let Ok(frame) = result else {
            self.mode = TransportMode::General;
            return Some(Err(HandoffError::SourceFailure));
        };
        if let Some(presenter) = presenter {
            self.pending = Some(Pending::ToIndexed {
                handoff,
                ack,
                awaiting_present: true,
            });
            presenter.present(handoff, frame);
            None
        } else {
            self.indexed_frame = ack.indexed_frame;
            self.mode = TransportMode::Indexed;
            Some(Ok(ack))
        }
    }

    /// Completes the presenter stage of an in-flight [`Self::to_indexed`].
    pub fn on_presented(
        &mut self,
        handoff: u64,
        outcome: PresentOutcome,
    ) -> Option<Result<HandoffAck, HandoffError>> {
        if handoff != self.handoff {
            return None;
        }
        let Some(Pending::ToIndexed {
            ack,
            awaiting_present: true,
            ..
        }) = self.pending.take()
        else {
            return None;
        };
        if outcome != PresentOutcome::Accepted {
            self.mode = TransportMode::General;
            return Some(Err(HandoffError::SourceFailure));
        }
        self.indexed_frame = ack.indexed_frame;
        self.mode = TransportMode::Indexed;
        Some(Ok(ack))
    }

    /// Begins switching from indexed mode (or superseding an in-flight switch) back to general playback.
    pub fn to_general(
        &mut self,
        general: &mut impl GeneralPlayerPort,
        indexed: &mut impl IndexedSourcePort,
        output: &mut impl AudioOutputPort,
    ) -> Result<StartedHandoff, HandoffError> {
        if self.mode == TransportMode::None {
            return Err(HandoffError::NotOpen);
        }
        if self.mode == TransportMode::General {
            return Err(HandoffError::WrongMode);
        }
        let superseded = self.pending.take().map(|p| p.handoff());
        self.handoff = self.handoff.wrapping_add(1);
        let handoff = self.handoff;
        self.mode = TransportMode::Switching;
        output.stop();
        indexed.cancel_reads();
        let index = self.indexed_frame.max(0);
        let indexed_frame_us = self.frame_start_us(index);
        let ack = HandoffAck {
            to: TransportMode::General,
            handoff,
            carried_us: indexed_frame_us,
            indexed_frame: index,
            indexed_frame_us,
            delivered: None,
        };
        self.pending = Some(Pending::ToGeneral { handoff, ack });
        general.seek(handoff, ack.carried_us);
        Ok(StartedHandoff {
            handoff,
            superseded,
        })
    }

    /// Completes the general-player seek stage of an in-flight [`Self::to_general`].
    pub fn on_general_seeked(
        &mut self,
        handoff: u64,
        result: Result<SeekResult, ()>,
    ) -> Option<Result<HandoffAck, HandoffError>> {
        if handoff != self.handoff {
            return None;
        }
        let Some(Pending::ToGeneral { mut ack, .. }) = self.pending.take() else {
            return None;
        };
        let Ok(delivered) = result else {
            self.mode = TransportMode::Indexed;
            return Some(Err(HandoffError::SourceFailure));
        };
        ack.delivered = Some(delivered);
        self.mode = TransportMode::General;
        Some(Ok(ack))
    }
}
