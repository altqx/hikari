use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use hikari_audio_output::{AudioOutputPort, OutputError, monotonic_seconds};

use crate::helper_client::{HelperAudioClient, PcmChunkCallback, PcmStreamCallback};
use crate::port::{PcmChunk, PcmStream, SourceError};

const AHEAD_SECONDS: f64 = 0.25;
const CHUNK_SECONDS: f64 = 0.05;

pub trait PcmStreamPort: Send + Sync {
    fn begin_pcm(
        &self,
        start: i64,
        count: i64,
        out_rate: i32,
        out_channels: i32,
        done: PcmStreamCallback,
    );
    fn next_pcm(&self, max_frames: i64, done: PcmChunkCallback);
}

impl PcmStreamPort for HelperAudioClient {
    fn begin_pcm(
        &self,
        start: i64,
        count: i64,
        out_rate: i32,
        out_channels: i32,
        done: PcmStreamCallback,
    ) {
        HelperAudioClient::begin_pcm(self, start, count, out_rate, out_channels, done);
    }

    fn next_pcm(&self, max_frames: i64, done: PcmChunkCallback) {
        HelperAudioClient::next_pcm(self, max_frames, done);
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct AuditionReport {
    pub source_start: i64,
    pub source_count: i64,
    pub output_rate: i32,
    pub output_channels: i32,
    pub output_frames: i64,
    pub started_at: f64,
    pub logical_stop_at: f64,
    pub last_frame_consumed_at: f64,
    pub audible_end_at: f64,
    pub output_latency: f64,
    pub underruns: u64,
    pub drained: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AuditionError {
    StreamOpenFailed(SourceError),
    StreamReadFailed(SourceError),
    DeviceLost,
    OutputStartFailed(OutputError),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum AuditionOutcome {
    Finished(AuditionReport),
    Failed(AuditionError),
}

enum Reply {
    Begin(u64, Result<PcmStream, SourceError>),
    Chunk(u64, Result<PcmChunk, SourceError>),
}

pub struct LineAudition<'a, O: AudioOutputPort + ?Sized> {
    source: Arc<dyn PcmStreamPort>,
    output: &'a mut O,
    inbox: Arc<Mutex<VecDeque<Reply>>>,
    active: bool,
    request_in_flight: bool,
    stream_ended: bool,
    started: bool,
    logical_stop_recorded: bool,
    generation: u64,
    base_consumed: u64,
    base_underruns: u64,
    written: i64,
    pending: Vec<f32>,
    report: AuditionReport,
    outcome: Option<AuditionOutcome>,
}

impl<'a, O: AudioOutputPort + ?Sized> LineAudition<'a, O> {
    pub fn new(source: Arc<dyn PcmStreamPort>, output: &'a mut O) -> Self {
        Self {
            source,
            output,
            inbox: Arc::new(Mutex::new(VecDeque::new())),
            active: false,
            request_in_flight: false,
            stream_ended: false,
            started: false,
            logical_stop_recorded: false,
            generation: 0,
            base_consumed: 0,
            base_underruns: 0,
            written: 0,
            pending: Vec::new(),
            report: AuditionReport::default(),
            outcome: None,
        }
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn take_outcome(&mut self) -> Option<AuditionOutcome> {
        self.outcome.take()
    }

    pub fn play(&mut self, start: i64, count: i64) -> bool {
        let format = self.output.format();
        if !self.output.status().open
            || count <= 0
            || format.sample_rate <= 0
            || format.channels <= 0
        {
            return false;
        }
        if self.active {
            self.stop();
        }
        self.output.stop();
        let status = self.output.status();
        self.report = AuditionReport {
            source_start: start,
            output_rate: format.sample_rate,
            output_channels: format.channels,
            ..AuditionReport::default()
        };
        self.base_consumed = status.frames_consumed;
        self.base_underruns = status.underruns;
        self.written = 0;
        self.pending.clear();
        self.request_in_flight = true;
        self.stream_ended = false;
        self.started = false;
        self.logical_stop_recorded = false;
        self.active = true;
        self.outcome = None;
        self.generation = self.generation.wrapping_add(1);
        let generation = self.generation;
        if let Ok(mut queue) = self.inbox.lock() {
            queue.clear();
        }
        let inbox = Arc::clone(&self.inbox);
        self.source.begin_pcm(
            start,
            count,
            format.sample_rate,
            format.channels,
            Box::new(move |res| {
                if let Ok(mut queue) = inbox.lock() {
                    queue.push_back(Reply::Begin(generation, res));
                }
            }),
        );
        self.pump();
        true
    }

    pub fn stop(&mut self) {
        if !self.active {
            return;
        }
        self.output.stop();
        if !self.logical_stop_recorded {
            self.report.logical_stop_at = monotonic_seconds();
            self.logical_stop_recorded = true;
        }
        self.finish(false);
    }

    pub fn pump(&mut self) -> Option<AuditionOutcome> {
        loop {
            self.drain_inbox();
            if !self.active {
                break;
            }
            let status = self.output.status();
            if status.device_lost {
                self.active = false;
                self.generation = self.generation.wrapping_add(1);
                self.outcome = Some(AuditionOutcome::Failed(AuditionError::DeviceLost));
                break;
            }
            let channels = usize::try_from(self.report.output_channels)
                .unwrap_or(1)
                .max(1);
            if !self.pending.is_empty() {
                let accepted = self.output.write(&self.pending);
                if accepted > 0 {
                    self.pending.drain(..accepted);
                    self.written = self.written.saturating_add((accepted / channels) as i64);
                }
            }
            if self.written > 0 && !self.started {
                if let Err(err) = self.output.start() {
                    self.active = false;
                    self.generation = self.generation.wrapping_add(1);
                    self.outcome = Some(AuditionOutcome::Failed(AuditionError::OutputStartFailed(
                        err,
                    )));
                    break;
                }
                self.started = true;
                self.report.started_at = monotonic_seconds();
            }
            let status = self.output.status();
            let consumed = status.frames_consumed.saturating_sub(self.base_consumed) as i64;
            let ahead = self.written.saturating_sub(consumed);
            let ahead_target = (AHEAD_SECONDS * f64::from(self.report.output_rate)).max(1.0) as i64;
            if self.pending.is_empty()
                && !self.stream_ended
                && !self.request_in_flight
                && ahead < ahead_target
            {
                self.request_in_flight = true;
                let generation = self.generation;
                let inbox = Arc::clone(&self.inbox);
                let chunk_frames =
                    (CHUNK_SECONDS * f64::from(self.report.output_rate)).max(1.0) as i64;
                self.source.next_pcm(
                    chunk_frames,
                    Box::new(move |res| {
                        if let Ok(mut queue) = inbox.lock() {
                            queue.push_back(Reply::Chunk(generation, res));
                        }
                    }),
                );
                let has_sync_reply = self.inbox.lock().map(|q| !q.is_empty()).unwrap_or(false);
                if has_sync_reply {
                    continue;
                }
            }
            if self.stream_ended
                && self.pending.is_empty()
                && !self.request_in_flight
                && !self.logical_stop_recorded
            {
                self.report.logical_stop_at = monotonic_seconds();
                self.logical_stop_recorded = true;
            }
            if self.logical_stop_recorded && consumed >= self.written {
                let clock = self.output.clock();
                if clock.last_ready_frames_consumed
                    == self.base_consumed.saturating_add(self.written as u64)
                {
                    self.report.last_frame_consumed_at = clock.last_ready_monotonic_seconds;
                    self.report.audible_end_at = clock.last_ready_monotonic_seconds
                        + (clock.last_ready_end_dac_seconds - clock.last_ready_stream_seconds);
                    self.report.output_latency =
                        self.report.audible_end_at - self.report.last_frame_consumed_at;
                }
                self.finish(true);
            }
            break;
        }
        self.outcome
    }

    fn drain_inbox(&mut self) {
        let replies: Vec<Reply> = {
            let Ok(mut queue) = self.inbox.lock() else {
                return;
            };
            queue.drain(..).collect()
        };
        for reply in replies {
            if !self.active {
                break;
            }
            match reply {
                Reply::Begin(generation, res) if generation == self.generation => {
                    self.request_in_flight = false;
                    match res {
                        Ok(stream) => {
                            self.report.source_count = stream.count;
                            self.report.output_frames = stream.total_frames;
                            self.stream_ended = stream.total_frames == 0;
                        }
                        Err(err) => {
                            self.active = false;
                            self.generation = self.generation.wrapping_add(1);
                            self.outcome = Some(AuditionOutcome::Failed(
                                AuditionError::StreamOpenFailed(err),
                            ));
                        }
                    }
                }
                Reply::Chunk(generation, res) if generation == self.generation => {
                    self.request_in_flight = false;
                    match res {
                        Ok(chunk) => {
                            self.pending.extend_from_slice(&chunk.samples);
                            self.stream_ended = chunk.end;
                        }
                        Err(err) => {
                            self.output.stop();
                            self.active = false;
                            self.generation = self.generation.wrapping_add(1);
                            self.outcome = Some(AuditionOutcome::Failed(
                                AuditionError::StreamReadFailed(err),
                            ));
                        }
                    }
                }
                Reply::Begin(_, _) | Reply::Chunk(_, _) => {}
            }
        }
    }

    fn finish(&mut self, drained: bool) {
        self.active = false;
        self.generation = self.generation.wrapping_add(1);
        let status = self.output.status();
        self.report.underruns = status.underruns.saturating_sub(self.base_underruns);
        self.report.drained = drained;
        if drained {
            self.report.output_frames = self.written;
        }
        self.outcome = Some(AuditionOutcome::Finished(self.report));
    }
}

impl<O: AudioOutputPort + ?Sized> Drop for LineAudition<'_, O> {
    fn drop(&mut self) {
        if self.active {
            self.output.stop();
            self.active = false;
            self.generation = self.generation.wrapping_add(1);
        }
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Mutex;
    use std::thread;
    use std::time::{Duration, Instant};

    use hikari_audio_output::{
        AudioOutputPort, CallbackTiming, ClockEstimate, CpalOutput, OutputDevice, OutputEngine,
        OutputError, OutputFormat, OutputStatus, SimulatedOutput, monotonic_seconds,
    };

    use super::*;

    const SOURCE_RATE: i32 = 48_000;
    const SOURCE_FRAMES: i64 = 480_000;

    fn ramp(index: i64) -> f32 {
        ((index.rem_euclid(32_768)) as f32) / 32_768.0
    }

    struct RampState {
        start: i64,
        count: i64,
        out_rate: i32,
        out_channels: i32,
        total_frames: i64,
        cursor: i64,
    }

    struct RampPcmSource {
        state: Mutex<RampState>,
    }

    impl RampPcmSource {
        fn new() -> Self {
            Self {
                state: Mutex::new(RampState {
                    start: 0,
                    count: 0,
                    out_rate: SOURCE_RATE,
                    out_channels: 2,
                    total_frames: 0,
                    cursor: 0,
                }),
            }
        }
    }

    impl PcmStreamPort for RampPcmSource {
        fn begin_pcm(
            &self,
            start: i64,
            count: i64,
            out_rate: i32,
            out_channels: i32,
            done: PcmStreamCallback,
        ) {
            let clamped_start = start.clamp(0, SOURCE_FRAMES);
            let clamped_count = count.max(0).min(SOURCE_FRAMES - clamped_start);
            let total_frames = if out_rate == SOURCE_RATE {
                clamped_count
            } else {
                ((i128::from(clamped_count) * i128::from(out_rate) + i128::from(SOURCE_RATE / 2))
                    / i128::from(SOURCE_RATE)) as i64
            };
            {
                let mut s = self.state.lock().expect("lock ramp");
                s.start = clamped_start;
                s.count = clamped_count;
                s.out_rate = out_rate;
                s.out_channels = out_channels;
                s.total_frames = total_frames;
                s.cursor = 0;
            }
            done(Ok(PcmStream {
                start: clamped_start,
                count: clamped_count,
                sample_rate: out_rate,
                channels: out_channels,
                total_frames,
            }));
        }

        fn next_pcm(&self, max_frames: i64, done: PcmChunkCallback) {
            let (first, take, end, start, count, out_rate, out_channels) = {
                let mut s = self.state.lock().expect("lock ramp");
                let remaining = (s.total_frames - s.cursor).max(0);
                let take = remaining.min(max_frames.max(1));
                let first = s.cursor;
                s.cursor += take;
                let end = s.cursor >= s.total_frames;
                (
                    first,
                    take,
                    end,
                    s.start,
                    s.count,
                    s.out_rate,
                    s.out_channels,
                )
            };
            let ch = out_channels.max(1) as usize;
            let mut samples = Vec::with_capacity((take as usize) * ch);
            for k in 0..take {
                let out_idx = first + k;
                let (left, right) = if out_rate == SOURCE_RATE {
                    let v = ramp(start + out_idx);
                    (v, -v)
                } else {
                    let src_pos = (out_idx as f64) * f64::from(SOURCE_RATE) / f64::from(out_rate);
                    let i0 = (src_pos.floor() as i64).clamp(0, (count - 1).max(0));
                    let i1 = (i0 + 1).min((count - 1).max(0));
                    let frac = (src_pos - (i0 as f64)) as f32;
                    let v = ramp(start + i0) * (1.0 - frac) + ramp(start + i1) * frac;
                    (v, -v)
                };
                if ch == 1 {
                    samples.push((left + right) * 0.5);
                } else {
                    samples.push(left);
                    samples.push(right);
                    if ch > 2 {
                        samples.resize(samples.len() + ch - 2, 0.0);
                    }
                }
            }
            done(Ok(PcmChunk {
                frame: first,
                count: take,
                samples,
                end,
            }));
        }
    }

    struct SimulatedDevice {
        format: OutputFormat,
        engine: OutputEngine,
        running: bool,
        stream: f64,
        rendered: Vec<f32>,
    }

    impl SimulatedDevice {
        fn new(format: OutputFormat) -> Self {
            Self {
                format,
                engine: OutputEngine::new(format, 0.05, 0.5),
                running: false,
                stream: 100.0,
                rendered: Vec::new(),
            }
        }

        fn tick(&mut self) {
            if !self.running {
                return;
            }
            let ch = self.format.channels as usize;
            let mut out = vec![0.0f32; 256 * ch];
            self.engine.render(
                &mut out,
                CallbackTiming {
                    dac_time: self.stream + 0.05,
                    stream_time: self.stream,
                    monotonic: monotonic_seconds(),
                    output_underflow: false,
                },
            );
            self.stream += 256.0 / f64::from(self.format.sample_rate);
            self.rendered.extend_from_slice(&out);
        }
    }

    impl AudioOutputPort for SimulatedDevice {
        fn devices(&mut self) -> Vec<OutputDevice> {
            Vec::new()
        }

        fn open(
            &mut self,
            _device_id: &str,
            _format: OutputFormat,
        ) -> Result<OutputFormat, OutputError> {
            Ok(self.format)
        }

        fn start(&mut self) -> Result<(), OutputError> {
            self.engine.started();
            self.running = true;
            Ok(())
        }

        fn stop(&mut self) {
            self.engine.stop_requested();
            self.running = false;
            self.engine.stopped();
        }

        fn close(&mut self) {
            self.stop();
        }

        fn format(&self) -> OutputFormat {
            self.format
        }

        fn write(&mut self, interleaved: &[f32]) -> usize {
            self.engine.write(interleaved)
        }

        fn status(&self) -> OutputStatus {
            self.engine.status()
        }

        fn clock(&self) -> ClockEstimate {
            self.engine.clock(monotonic_seconds())
        }
    }

    fn run_simulated(
        device: &mut SimulatedDevice,
        start: i64,
        count: i64,
        stop_after_ticks: Option<usize>,
    ) -> AuditionReport {
        let source = Arc::new(RampPcmSource::new());
        let mut audition = LineAudition::new(source, device);
        assert!(audition.play(start, count));
        for tick in 0..2_000 {
            if let Some(AuditionOutcome::Finished(report)) = audition.take_outcome() {
                return report;
            }
            if stop_after_ticks == Some(tick) {
                audition.stop();
            }
            if let Some(outcome) = audition.pump() {
                match outcome {
                    AuditionOutcome::Finished(report) => return report,
                    AuditionOutcome::Failed(err) => panic!("audition failed: {err:?}"),
                }
            }
            audition.output.tick();
        }
        panic!("simulated audition did not complete");
    }

    // parity: Audition.TheDeviceReceivesExactlyTheRange
    #[test]
    fn the_device_receives_exactly_the_range() {
        let mut device = SimulatedDevice::new(OutputFormat {
            sample_rate: 48_000,
            channels: 2,
        });
        let report = run_simulated(&mut device, 1000, 4800, None);
        assert!(report.drained);
        assert_eq!(report.output_frames, 4800);
        assert!(device.rendered.len() >= 4800 * 2);
        for k in 0..4800usize {
            assert_eq!(device.rendered[2 * k], ramp(1000 + k as i64), "frame {k}");
            assert_eq!(
                device.rendered[2 * k + 1],
                -ramp(1000 + k as i64),
                "frame {k}"
            );
        }
        for &sample in &device.rendered[4800 * 2..] {
            assert_eq!(sample, 0.0, "silence after the range");
        }
    }

    // parity: Audition.StopTailAndDrainAreSeparateMoments
    #[test]
    fn stop_tail_and_drain_are_separate_moments() {
        let mut device = SimulatedDevice::new(OutputFormat {
            sample_rate: 48_000,
            channels: 2,
        });
        let report = run_simulated(&mut device, 1000, 4800, None);
        assert!(report.drained);
        assert!(report.started_at <= report.logical_stop_at);
        assert!(report.logical_stop_at <= report.last_frame_consumed_at);
        assert!(report.audible_end_at > report.last_frame_consumed_at);
        assert!(report.output_latency >= 0.05);
        assert!(report.output_latency <= 0.05 + 256.0 / 48_000.0 + 1e-9);
    }

    // parity: Audition.ResampledOutputKeepsTheRangeDuration
    #[test]
    fn resampled_output_keeps_the_range_duration() {
        let mut device = SimulatedDevice::new(OutputFormat {
            sample_rate: 44_100,
            channels: 2,
        });
        let report = run_simulated(&mut device, 1000, 4800, None);
        assert!(report.drained);
        assert_eq!(report.output_frames, 4410);
        let mut last = 0usize;
        for (frame, pair) in device.rendered.as_chunks::<2>().0.iter().enumerate() {
            if pair[0] != 0.0 {
                last = frame;
            }
        }
        assert!(last <= 4410);
        assert!(last >= 4400);
    }

    // parity: Audition.AStopBeforeTheEndIsNotADrain
    #[test]
    fn a_stop_before_the_end_is_not_a_drain() {
        let mut device = SimulatedDevice::new(OutputFormat {
            sample_rate: 48_000,
            channels: 2,
        });
        let report = run_simulated(&mut device, 0, 96_000, Some(15));
        assert!(!report.drained);
        assert!(report.logical_stop_at > 0.0);
        assert_eq!(report.last_frame_consumed_at, 0.0);
    }

    enum AuditionTestPort {
        Cpal(Box<CpalOutput>),
        Simulated(Box<SimulatedOutput>),
    }

    impl AuditionTestPort {
        fn open_test_device() -> (Self, OutputFormat) {
            let requested = OutputFormat {
                sample_rate: 48_000,
                channels: 2,
            };
            if let Ok(wanted) = std::env::var("HIKARI_TEST_AUDIO_DEVICE")
                && !wanted.is_empty()
            {
                let mut cpal_out = CpalOutput::default();
                let id = cpal_out
                    .devices()
                    .into_iter()
                    .find(|d| d.name.contains(&wanted))
                    .expect("requested HIKARI_TEST_AUDIO_DEVICE missing")
                    .id;
                let format = cpal_out
                    .open(&id, requested)
                    .expect("open requested cpal device");
                return (Self::Cpal(Box::new(cpal_out)), format);
            }
            #[cfg(target_os = "linux")]
            {
                let mut cpal_out = CpalOutput::default();
                if let Some(null_dev) = cpal_out
                    .devices()
                    .into_iter()
                    .find(|d| d.host_api == "ALSA" && d.name == "null")
                    && let Ok(format) = cpal_out.open(&null_dev.id, requested)
                {
                    return (Self::Cpal(Box::new(cpal_out)), format);
                }
            }
            let mut sim = SimulatedOutput::new();
            let id = sim.devices()[0].id.clone();
            let format = sim.open(&id, requested).expect("open simulated output");
            (Self::Simulated(Box::new(sim)), format)
        }
    }

    impl AudioOutputPort for AuditionTestPort {
        fn devices(&mut self) -> Vec<OutputDevice> {
            match self {
                Self::Cpal(c) => c.devices(),
                Self::Simulated(s) => s.devices(),
            }
        }

        fn open(
            &mut self,
            device_id: &str,
            format: OutputFormat,
        ) -> Result<OutputFormat, OutputError> {
            match self {
                Self::Cpal(c) => c.open(device_id, format),
                Self::Simulated(s) => s.open(device_id, format),
            }
        }

        fn start(&mut self) -> Result<(), OutputError> {
            match self {
                Self::Cpal(c) => c.start(),
                Self::Simulated(s) => s.start(),
            }
        }

        fn stop(&mut self) {
            match self {
                Self::Cpal(c) => c.stop(),
                Self::Simulated(s) => s.stop(),
            }
        }

        fn close(&mut self) {
            match self {
                Self::Cpal(c) => c.close(),
                Self::Simulated(s) => s.close(),
            }
        }

        fn format(&self) -> OutputFormat {
            match self {
                Self::Cpal(c) => c.format(),
                Self::Simulated(s) => s.format(),
            }
        }

        fn write(&mut self, interleaved: &[f32]) -> usize {
            match self {
                Self::Cpal(c) => c.write(interleaved),
                Self::Simulated(s) => s.write(interleaved),
            }
        }

        fn status(&self) -> OutputStatus {
            match self {
                Self::Cpal(c) => c.status(),
                Self::Simulated(s) => s.status(),
            }
        }

        fn clock(&self) -> ClockEstimate {
            match self {
                Self::Cpal(c) => c.clock(),
                Self::Simulated(s) => s.clock(),
            }
        }
    }

    // parity: Audition.ThroughPortAudio
    #[test]
    fn through_cpal_output() {
        let (mut port, format) = AuditionTestPort::open_test_device();
        let source = Arc::new(RampPcmSource::new());
        let mut audition = LineAudition::new(source, &mut port);
        assert!(audition.play(0, 9600));
        let deadline = Instant::now() + Duration::from_secs(10);
        let report = loop {
            if let Some(outcome) = audition.pump() {
                match outcome {
                    AuditionOutcome::Finished(report) => break report,
                    AuditionOutcome::Failed(err) => panic!("cpal audition failed: {err:?}"),
                }
            }
            assert!(
                Instant::now() < deadline,
                "timed out waiting for cpal audition to drain"
            );
            thread::sleep(Duration::from_millis(5));
        };
        drop(audition);
        assert!(report.drained);
        assert_eq!(
            report.output_frames,
            9600 * i64::from(format.sample_rate) / 48_000
        );
        port.close();
    }

    #[test]
    fn rejects_invalid_play_and_reports_device_loss() {
        let mut closed = SimulatedOutput::new();
        let source: Arc<dyn PcmStreamPort> = Arc::new(RampPcmSource::new());
        {
            let mut audition = LineAudition::new(Arc::clone(&source), &mut closed);
            assert!(!audition.play(0, 4800));
        }
        let id = closed.devices()[0].id.clone();
        closed
            .open(
                &id,
                OutputFormat {
                    sample_rate: 48_000,
                    channels: 2,
                },
            )
            .expect("open");
        {
            let mut audition = LineAudition::new(Arc::clone(&source), &mut closed);
            assert!(!audition.play(0, 0));
            assert!(!audition.play(0, -10));
        }
        {
            let mut audition = LineAudition::new(source, &mut closed);
            assert!(audition.play(0, 48_000));
            audition.output.simulate_device_loss();
            let deadline = Instant::now() + Duration::from_secs(2);
            let outcome = loop {
                if let Some(outcome) = audition.pump() {
                    break outcome;
                }
                assert!(Instant::now() < deadline, "device loss was not reported");
                thread::sleep(Duration::from_millis(5));
            };
            assert_eq!(outcome, AuditionOutcome::Failed(AuditionError::DeviceLost));
            assert!(!audition.active());
        }
    }
}
