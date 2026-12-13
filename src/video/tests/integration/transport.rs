#![forbid(unsafe_code)]

use hikari_video::transport::{
    AudioOutputPort, GeneralPlayerPort, HandoffAck, HandoffError, IndexedSourcePort,
    MediaDescription, PlaybackState, PlayerClock, PlayerTrack, PresentOutcome, PresenterPort,
    SeekResult, StartedHandoff, TransportCoordinator, TransportFrame, TransportMode,
    TransportTimeline,
};
use std::collections::VecDeque;

#[derive(Clone, Copy)]
enum ClipKind {
    Cfr,
    Vfr,
    BFrames,
    Tracks,
}

fn build_timeline(kind: ClipKind) -> TransportTimeline {
    match kind {
        ClipKind::Cfr | ClipKind::BFrames => TransportTimeline {
            generation: 1,
            time_base_num: 1001,
            time_base_den: 24_000,
            pts: (0..48).collect(),
            audio_tracks: vec![1],
        },
        ClipKind::Vfr => {
            let mut pts = Vec::with_capacity(48);
            let mut t = 0i64;
            for i in 0..48i64 {
                pts.push(t);
                t += 30 + 20 * (i % 3);
            }
            TransportTimeline {
                generation: 1,
                time_base_num: 1,
                time_base_den: 1000,
                pts,
                audio_tracks: vec![1],
            }
        }
        ClipKind::Tracks => TransportTimeline {
            generation: 1,
            time_base_num: 1001,
            time_base_den: 24_000,
            pts: (0..48).collect(),
            audio_tracks: vec![1, 2],
        },
    }
}

fn encode_barcode_bgra(frame_index: i32) -> TransportFrame {
    let width = 32;
    let height = 32;
    let stride = width * 4;
    let mut bgra = vec![0u8; (stride * height) as usize];
    for by in 0..4 {
        for bx in 0..4 {
            let lit = (frame_index >> (by * 4 + bx)) & 1 != 0;
            let val = if lit { 255u8 } else { 0u8 };
            let x = (2 * bx + 1) * width / 8;
            let y = (2 * by + 1) * height / 8;
            let off = (y * stride + x * 4) as usize;
            bgra[off] = val;
            bgra[off + 1] = val;
            bgra[off + 2] = val;
            bgra[off + 3] = 255;
        }
    }
    TransportFrame {
        generation: 1,
        index: frame_index,
        pts: i64::from(frame_index),
        width,
        height,
        stride,
        bgra,
    }
}

fn decode_barcode_bgra(frame: &TransportFrame) -> i32 {
    let mut value = 0i32;
    for by in 0..4 {
        for bx in 0..4 {
            let x = (2 * bx + 1) * frame.width / 8;
            let y = (2 * by + 1) * frame.height / 8;
            let off = (y * frame.stride + x * 4) as usize;
            let luma = (i32::from(frame.bgra[off])
                + i32::from(frame.bgra[off + 1])
                + i32::from(frame.bgra[off + 2]))
                / 3;
            if luma > 128 {
                value |= 1 << (by * 4 + bx);
            }
        }
    }
    value
}

struct FakeGeneralPlayer {
    description: MediaDescription,
    playback_state: PlaybackState,
    clock: PlayerClock,
    last_delivered_frame: i32,
    pending_opens: VecDeque<u64>,
    pending_seeks: VecDeque<(u64, i64)>,
}

impl FakeGeneralPlayer {
    fn new(kind: ClipKind) -> Self {
        let timeline = build_timeline(kind);
        let audio_tracks = timeline
            .audio_tracks
            .iter()
            .enumerate()
            .map(|(i, _)| PlayerTrack {
                language: "und".to_owned(),
                title: format!("audio-{i}"),
                codec: "pcm".to_owned(),
            })
            .collect();
        let description = MediaDescription {
            generation: 1,
            duration_us: Some(2_000_000),
            seekable: true,
            audio_output: false,
            video_tracks: vec![PlayerTrack {
                language: "und".to_owned(),
                title: "video".to_owned(),
                codec: "h264".to_owned(),
            }],
            audio_tracks,
            subtitle_tracks: vec![PlayerTrack {
                language: "eng".to_owned(),
                title: "subs".to_owned(),
                codec: "ass".to_owned(),
            }],
            active_video: 0,
            active_audio: 0,
            active_subtitle: 0,
        };
        Self {
            description,
            playback_state: PlaybackState::Stopped,
            clock: PlayerClock::default(),
            last_delivered_frame: -1,
            pending_opens: VecDeque::new(),
            pending_seeks: VecDeque::new(),
        }
    }

    fn play_to_frame(&mut self, coordinator: &TransportCoordinator, frame: i32) {
        self.playback_state = PlaybackState::Playing;
        let frame_us = coordinator.frame_start_us(frame);
        self.clock = PlayerClock {
            valid: true,
            epoch: self.clock.epoch + 1,
            media_us: frame_us + 5_000,
            monotonic_seconds: 1.0,
            rate: 1.0,
            uncertainty_us: 10_000,
        };
        self.last_delivered_frame = frame;
    }

    fn deliver_seek(
        &mut self,
        coordinator: &TransportCoordinator,
        requested_us: i64,
    ) -> SeekResult {
        let frame = coordinator.frame_at(requested_us).max(0);
        let delivered_start_us = coordinator.frame_start_us(frame);
        self.last_delivered_frame = frame;
        SeekResult {
            generation: self.description.generation,
            requested_us,
            delivered_start_us,
            delivered_end_us: None,
        }
    }
}

impl GeneralPlayerPort for FakeGeneralPlayer {
    fn open(&mut self, handoff: u64, _path: &str) {
        self.pending_opens.push_back(handoff);
    }

    fn seek(&mut self, handoff: u64, us: i64) {
        self.pending_seeks.push_back((handoff, us));
    }

    fn stop(&mut self) {
        self.playback_state = PlaybackState::Stopped;
        self.clock.valid = false;
    }

    fn select_audio_track(&mut self, index: i32) -> bool {
        self.description.active_audio = index;
        true
    }

    fn select_subtitle_track(&mut self, index: i32) -> bool {
        self.description.active_subtitle = index;
        true
    }

    fn clock(&self) -> PlayerClock {
        self.clock
    }
}

struct FakeIndexedSource {
    timeline: TransportTimeline,
    opened_audio_track: Option<i32>,
    pending_opens: VecDeque<u64>,
    pending_audio_opens: VecDeque<(u64, i32)>,
    pending_frames: VecDeque<(u64, i32)>,
    cancels: usize,
}

impl FakeIndexedSource {
    fn new(kind: ClipKind) -> Self {
        Self {
            timeline: build_timeline(kind),
            opened_audio_track: None,
            pending_opens: VecDeque::new(),
            pending_audio_opens: VecDeque::new(),
            pending_frames: VecDeque::new(),
            cancels: 0,
        }
    }

    fn audio_samples(&self, count: usize) -> Vec<u8> {
        match self.opened_audio_track {
            Some(2) => vec![0u8; count * 2],
            Some(_) => vec![1u8; count * 2],
            None => Vec::new(),
        }
    }
}

impl IndexedSourcePort for FakeIndexedSource {
    fn open(&mut self, handoff: u64, _path: &str) {
        self.pending_opens.push_back(handoff);
    }

    fn open_audio(&mut self, handoff: u64, track: i32) {
        self.opened_audio_track = Some(track);
        self.pending_audio_opens.push_back((handoff, track));
    }

    fn frame(&mut self, handoff: u64, index: i32) {
        self.pending_frames.push_back((handoff, index));
    }

    fn cancel_reads(&mut self) {
        self.cancels += 1;
    }
}

#[derive(Default)]
struct SilentOutput {
    starts: usize,
    stops: usize,
}

impl AudioOutputPort for SilentOutput {
    fn stop(&mut self) {
        self.stops += 1;
    }
}

#[derive(Default)]
struct RecordingPresenter {
    shown: Vec<i32>,
    pending: VecDeque<u64>,
}

impl PresenterPort for RecordingPresenter {
    fn present(&mut self, handoff: u64, frame: TransportFrame) {
        self.shown.push(decode_barcode_bgra(&frame));
        self.pending.push_back(handoff);
    }
}

struct Rig {
    general: FakeGeneralPlayer,
    indexed: FakeIndexedSource,
    output: SilentOutput,
    presenter: RecordingPresenter,
    coordinator: TransportCoordinator,
}

impl Rig {
    fn new(kind: ClipKind) -> Self {
        Self {
            general: FakeGeneralPlayer::new(kind),
            indexed: FakeIndexedSource::new(kind),
            output: SilentOutput::default(),
            presenter: RecordingPresenter::default(),
            coordinator: TransportCoordinator::new(),
        }
    }

    fn open(&mut self, path: &str, audio_ordinal: i32) -> Result<TransportTimeline, HandoffError> {
        let StartedHandoff { handoff, .. } =
            self.coordinator
                .open(path, audio_ordinal, &mut self.indexed, &mut self.output);
        assert_eq!(self.indexed.pending_opens.pop_front(), Some(handoff));
        let timeline = self.indexed.timeline.clone();
        assert_eq!(
            self.coordinator.on_indexed_opened(
                handoff,
                Ok(timeline),
                &mut self.indexed,
                &mut self.general,
            ),
            None
        );
        if let Some((audio_handoff, _track)) = self.indexed.pending_audio_opens.pop_front() {
            assert_eq!(audio_handoff, handoff);
            assert_eq!(
                self.coordinator
                    .on_audio_opened(handoff, Ok(()), &mut self.general),
                None
            );
        }
        assert_eq!(self.general.pending_opens.pop_front(), Some(handoff));
        let desc = self.general.description.clone();
        self.coordinator
            .on_general_opened(handoff, Ok(desc), &mut self.general)
    }

    fn switch_to_indexed(&mut self) -> Result<HandoffAck, HandoffError> {
        let StartedHandoff { handoff, .. } = self
            .coordinator
            .to_indexed(&mut self.general, &mut self.indexed)?;
        let (req_handoff, index) = self.indexed.pending_frames.pop_front().expect("frame req");
        assert_eq!(req_handoff, handoff);
        let frame = encode_barcode_bgra(index);
        assert_eq!(
            self.coordinator
                .on_indexed_frame(handoff, Ok(frame), Some(&mut self.presenter)),
            None
        );
        assert_eq!(self.presenter.pending.pop_front(), Some(handoff));
        self.coordinator
            .on_presented(handoff, PresentOutcome::Accepted)
            .expect("presented ack")
    }

    fn switch_to_general(&mut self) -> Result<HandoffAck, HandoffError> {
        let StartedHandoff { handoff, .. } =
            self.coordinator
                .to_general(&mut self.general, &mut self.indexed, &mut self.output)?;
        let (req_handoff, requested_us) = self.general.pending_seeks.pop_front().expect("seek req");
        assert_eq!(req_handoff, handoff);
        let seek_result = self.general.deliver_seek(&self.coordinator, requested_us);
        self.coordinator
            .on_general_seeked(handoff, Ok(seek_result))
            .expect("seek ack")
    }
}

// parity: TransportTests::toIndexedAcknowledgesTheFrameThePlayerShowed
#[test]
fn to_indexed_acknowledges_the_frame_the_player_showed() {
    for (name, kind) in [
        ("cfr", ClipKind::Cfr),
        ("vfr", ClipKind::Vfr),
        ("bframes", ClipKind::BFrames),
    ] {
        let mut rig = Rig::new(kind);
        rig.open(name, 0).expect("open");
        assert_eq!(rig.coordinator.mode(), TransportMode::General);
        rig.general.play_to_frame(&rig.coordinator, 12);
        let showing = rig.general.last_delivered_frame;
        assert!(showing >= 10);

        let ack = rig.switch_to_indexed().expect("to_indexed");
        assert_eq!(rig.general.playback_state, PlaybackState::Stopped);
        assert_eq!(rig.coordinator.mode(), TransportMode::Indexed);
        assert_eq!(ack.to, TransportMode::Indexed);
        assert_eq!(ack.indexed_frame, showing);
        assert_eq!(
            ack.indexed_frame_us,
            rig.coordinator.frame_start_us(showing)
        );
        assert_eq!(rig.presenter.shown, vec![showing]);
        assert_eq!(rig.output.starts, 0);
    }
}

// parity: TransportTests::toGeneralStopsTheEditorOutputAndReportsTheDeliveredFrame
#[test]
fn to_general_stops_the_editor_output_and_reports_the_delivered_frame() {
    let mut rig = Rig::new(ClipKind::Cfr);
    rig.open("cfr", 0).expect("open");
    rig.general.play_to_frame(&rig.coordinator, 22);
    rig.switch_to_indexed().expect("to_indexed");

    let indexed = rig.coordinator.indexed_frame();
    assert_eq!(indexed, 22);
    let stops_before = rig.output.stops;
    rig.general.last_delivered_frame = -1;

    let ack = rig.switch_to_general().expect("to_general");
    assert_eq!(rig.coordinator.mode(), TransportMode::General);
    assert_eq!(ack.to, TransportMode::General);
    assert!(rig.output.stops > stops_before);
    assert!(ack.delivered.is_some());
    assert_eq!(ack.carried_us, rig.coordinator.frame_start_us(indexed));
    assert!((rig.general.last_delivered_frame - indexed).abs() <= 1);
}

// parity: TransportTests::aNewerSwitchSupersedesOneInFlight
#[test]
fn a_newer_switch_supersedes_one_in_flight() {
    let mut rig = Rig::new(ClipKind::Cfr);
    rig.open("cfr", 0).expect("open");
    rig.general.play_to_frame(&rig.coordinator, 7);

    let first = rig
        .coordinator
        .to_indexed(&mut rig.general, &mut rig.indexed)
        .expect("start to_indexed");
    assert_eq!(rig.coordinator.mode(), TransportMode::Switching);

    let second = rig
        .coordinator
        .to_general(&mut rig.general, &mut rig.indexed, &mut rig.output)
        .expect("start to_general");
    assert_eq!(second.superseded, Some(first.handoff));
    assert_eq!(rig.indexed.cancels, 1);

    let (late_handoff, late_idx) = rig.indexed.pending_frames.pop_front().expect("frame req");
    assert_eq!(late_handoff, first.handoff);
    assert_eq!(
        rig.coordinator.on_indexed_frame(
            late_handoff,
            Ok(encode_barcode_bgra(late_idx)),
            Some(&mut rig.presenter),
        ),
        None
    );
    assert!(rig.presenter.shown.is_empty());

    let (seek_handoff, requested_us) = rig.general.pending_seeks.pop_front().expect("seek req");
    assert_eq!(seek_handoff, second.handoff);
    let delivered = rig.general.deliver_seek(&rig.coordinator, requested_us);
    let ack = rig
        .coordinator
        .on_general_seeked(seek_handoff, Ok(delivered))
        .expect("seek settles")
        .expect("to_general succeeds");
    assert_eq!(ack.to, TransportMode::General);
    assert_eq!(rig.coordinator.mode(), TransportMode::General);
    assert!(rig.presenter.shown.is_empty());
}

// parity: TransportTests::tracksAreMatchedAndPlayerSubtitlesSuppressed
#[test]
fn tracks_are_matched_and_player_subtitles_suppressed() {
    let mut rig = Rig::new(ClipKind::Tracks);
    rig.open("tracks", 1).expect("open tracks");
    assert_eq!(rig.general.description.active_subtitle, -1);
    assert_eq!(rig.general.description.active_audio, 1);
    assert_eq!(rig.coordinator.timeline().audio_tracks.len(), 2);
    assert_eq!(rig.indexed.opened_audio_track, Some(2));
    let samples = rig.indexed.audio_samples(4);
    assert_eq!(samples.len(), 8);
    assert!(samples.iter().all(|&b| b == 0));
}

// parity: TransportTests::wrongModesAreRefused
#[test]
fn wrong_modes_are_refused() {
    let mut rig = Rig::new(ClipKind::Cfr);
    assert_eq!(
        rig.coordinator
            .to_indexed(&mut rig.general, &mut rig.indexed),
        Err(HandoffError::NotOpen)
    );
    assert_eq!(
        rig.coordinator
            .to_general(&mut rig.general, &mut rig.indexed, &mut rig.output),
        Err(HandoffError::NotOpen)
    );

    rig.open("cfr", 0).expect("open");
    assert_eq!(
        rig.coordinator
            .to_general(&mut rig.general, &mut rig.indexed, &mut rig.output),
        Err(HandoffError::WrongMode)
    );

    rig.general.play_to_frame(&rig.coordinator, 5);
    rig.switch_to_indexed().expect("to_indexed");
    assert_eq!(
        rig.coordinator
            .to_indexed(&mut rig.general, &mut rig.indexed),
        Err(HandoffError::WrongMode)
    );
}

#[test]
fn presenter_rejection_and_missing_presenter_behave_consistently() {
    let mut rig = Rig::new(ClipKind::Cfr);
    rig.open("cfr", 0).expect("open");
    rig.general.play_to_frame(&rig.coordinator, 8);

    let first = rig
        .coordinator
        .to_indexed(&mut rig.general, &mut rig.indexed)
        .expect("start to_indexed");
    let (_, idx) = rig.indexed.pending_frames.pop_front().expect("frame req");
    assert_eq!(
        rig.coordinator.on_indexed_frame(
            first.handoff,
            Ok(encode_barcode_bgra(idx)),
            Some(&mut rig.presenter),
        ),
        None
    );
    assert_eq!(
        rig.coordinator
            .on_presented(first.handoff, PresentOutcome::Rejected),
        Some(Err(HandoffError::SourceFailure))
    );
    assert_eq!(rig.coordinator.mode(), TransportMode::General);

    let second = rig
        .coordinator
        .to_indexed(&mut rig.general, &mut rig.indexed)
        .expect("start to_indexed without presenter");
    let (_, idx2) = rig.indexed.pending_frames.pop_front().expect("frame req");
    let ack = rig
        .coordinator
        .on_indexed_frame(second.handoff, Ok(encode_barcode_bgra(idx2)), None)
        .expect("immediate ack")
        .expect("accepted");
    assert_eq!(ack.indexed_frame, 8);
    assert_eq!(rig.coordinator.mode(), TransportMode::Indexed);
}
