use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering, fence};
use std::thread;
use std::time::Instant;

use crate::ring::AudioRing;

static MONOTONIC_ORIGIN: OnceLock<Instant> = OnceLock::new();

pub fn monotonic_seconds() -> f64 {
    let origin = MONOTONIC_ORIGIN.get_or_init(Instant::now);
    1.0 + origin.elapsed().as_secs_f64()
}

#[derive(Debug, Clone, PartialEq)]
pub struct OutputDevice {
    pub id: String,
    pub name: String,
    pub host_api: String,
    pub is_default: bool,
    pub max_channels: i32,
    pub default_sample_rate: f64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputFormat {
    pub sample_rate: i32,
    pub channels: i32,
}

impl Default for OutputFormat {
    fn default() -> Self {
        Self {
            sample_rate: 48_000,
            channels: 2,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OutputError {
    NoDevice,
    DeviceUnavailable,
    InvalidFormat,
    NotOpen,
    DeviceLost,
    BackendFailure,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OutputStatus {
    pub open: bool,
    pub running: bool,
    pub device_lost: bool,
    pub callbacks: u64,
    pub frames_consumed: u64,
    pub silence_frames: u64,
    pub underruns: u64,
    pub discontinuities: u64,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ClockDomain {
    #[default]
    StreamTime,
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClockEstimate {
    pub valid: bool,
    pub epoch: u64,
    pub domain: ClockDomain,
    pub frames_consumed: u64,
    pub ready_frames: u32,
    pub buffer_frames: u32,
    pub dac_time_seconds: f64,
    pub dac_time_derived: bool,
    pub stream_time_seconds: f64,
    pub monotonic_seconds: f64,
    pub uncertainty_seconds: f64,
    pub last_ready_end_dac_seconds: f64,
    pub last_ready_stream_seconds: f64,
    pub last_ready_monotonic_seconds: f64,
    pub last_ready_frames_consumed: u64,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CallbackTiming {
    pub dac_time: f64,
    pub stream_time: f64,
    pub monotonic: f64,
    pub output_underflow: bool,
}

pub trait AudioOutputPort {
    fn devices(&mut self) -> Vec<OutputDevice>;
    fn open(&mut self, device_id: &str, format: OutputFormat) -> Result<OutputFormat, OutputError>;
    fn start(&mut self) -> Result<(), OutputError>;
    fn stop(&mut self);
    fn close(&mut self);
    fn format(&self) -> OutputFormat;
    fn write(&mut self, interleaved: &[f32]) -> usize;
    fn status(&self) -> OutputStatus;
    fn clock(&self) -> ClockEstimate;
}

fn queue_samples(format: OutputFormat, seconds: f64) -> usize {
    let rate = f64::from(format.sample_rate.max(1));
    let channels = usize::try_from(format.channels.max(1)).unwrap_or(1);
    let frames = (seconds * rate).ceil().max(1.0) as usize;
    frames.saturating_mul(channels)
}

fn store_f64(slot: &AtomicU64, value: f64) {
    slot.store(value.to_bits(), Ordering::Relaxed);
}

fn load_f64(slot: &AtomicU64) -> f64 {
    f64::from_bits(slot.load(Ordering::Relaxed))
}

pub struct OutputEngine {
    format: OutputFormat,
    output_latency: f64,
    ring: AudioRing,

    running: AtomicBool,
    stop_requested: AtomicBool,
    lost: AtomicBool,
    inject_loss: AtomicBool,
    epoch: AtomicU64,

    callbacks: AtomicU64,
    frames_consumed: AtomicU64,
    silence_frames: AtomicU64,
    underruns: AtomicU64,
    discontinuities: AtomicU64,
    buffer_seconds: AtomicU64,

    cb_flowing: AtomicBool,
    cb_has_previous: AtomicBool,
    cb_previous_stream_time: AtomicU64,
    cb_previous_frames: AtomicUsize,
    cb_consumed: AtomicU64,
    cb_longest_buffer: AtomicU64,
    cb_ready_end_dac: AtomicU64,
    cb_ready_stream: AtomicU64,
    cb_ready_monotonic: AtomicU64,
    cb_ready_consumed: AtomicU64,

    seq: AtomicU64,
    snap_valid: AtomicBool,
    snap_epoch: AtomicU64,
    snap_frames: AtomicU64,
    snap_ready: AtomicU32,
    snap_buffer: AtomicU32,
    snap_dac: AtomicU64,
    snap_derived: AtomicBool,
    snap_stream: AtomicU64,
    snap_monotonic: AtomicU64,
    snap_uncertainty: AtomicU64,
    snap_ready_end_dac: AtomicU64,
    snap_ready_stream: AtomicU64,
    snap_ready_monotonic: AtomicU64,
    snap_ready_consumed: AtomicU64,
}

impl OutputEngine {
    pub fn new(format: OutputFormat, output_latency: f64, queue_seconds: f64) -> Self {
        Self {
            format,
            output_latency,
            ring: AudioRing::new(queue_samples(format, queue_seconds)),
            running: AtomicBool::new(false),
            stop_requested: AtomicBool::new(false),
            lost: AtomicBool::new(false),
            inject_loss: AtomicBool::new(false),
            epoch: AtomicU64::new(0),
            callbacks: AtomicU64::new(0),
            frames_consumed: AtomicU64::new(0),
            silence_frames: AtomicU64::new(0),
            underruns: AtomicU64::new(0),
            discontinuities: AtomicU64::new(0),
            buffer_seconds: AtomicU64::new(0.0f64.to_bits()),
            cb_flowing: AtomicBool::new(false),
            cb_has_previous: AtomicBool::new(false),
            cb_previous_stream_time: AtomicU64::new(0.0f64.to_bits()),
            cb_previous_frames: AtomicUsize::new(0),
            cb_consumed: AtomicU64::new(0),
            cb_longest_buffer: AtomicU64::new(0.0f64.to_bits()),
            cb_ready_end_dac: AtomicU64::new(0.0f64.to_bits()),
            cb_ready_stream: AtomicU64::new(0.0f64.to_bits()),
            cb_ready_monotonic: AtomicU64::new(0.0f64.to_bits()),
            cb_ready_consumed: AtomicU64::new(0),
            seq: AtomicU64::new(0),
            snap_valid: AtomicBool::new(false),
            snap_epoch: AtomicU64::new(0),
            snap_frames: AtomicU64::new(0),
            snap_ready: AtomicU32::new(0),
            snap_buffer: AtomicU32::new(0),
            snap_dac: AtomicU64::new(0.0f64.to_bits()),
            snap_derived: AtomicBool::new(false),
            snap_stream: AtomicU64::new(0.0f64.to_bits()),
            snap_monotonic: AtomicU64::new(0.0f64.to_bits()),
            snap_uncertainty: AtomicU64::new(0.0f64.to_bits()),
            snap_ready_end_dac: AtomicU64::new(0.0f64.to_bits()),
            snap_ready_stream: AtomicU64::new(0.0f64.to_bits()),
            snap_ready_monotonic: AtomicU64::new(0.0f64.to_bits()),
            snap_ready_consumed: AtomicU64::new(0),
        }
    }

    pub fn format(&self) -> OutputFormat {
        self.format
    }

    pub fn output_latency(&self) -> f64 {
        self.output_latency
    }

    pub fn render(&self, out: &mut [f32], timing: CallbackTiming) -> bool {
        if self.inject_loss.load(Ordering::Relaxed) {
            out.fill(0.0);
            return false;
        }
        let channels = usize::try_from(self.format.channels.max(1)).unwrap_or(1);
        let frames = out.len() / channels;
        let ready = self.ring.pop(out) / channels;
        let rate = f64::from(self.format.sample_rate.max(1));
        let buffer_seconds = (frames as f64) / rate;

        let mut epoch_break = false;
        if self.cb_has_previous.load(Ordering::Relaxed) {
            let prev_frames = self.cb_previous_frames.load(Ordering::Relaxed);
            let prev_stream = load_f64(&self.cb_previous_stream_time);
            let expected = (prev_frames as f64) / rate;
            let gap = timing.stream_time - prev_stream - expected;
            if gap > (4.0 * expected).max(0.25) {
                self.discontinuities.fetch_add(1, Ordering::Relaxed);
                epoch_break = true;
            }
        }
        let flowing = self.cb_flowing.load(Ordering::Relaxed);
        if timing.output_underflow || (flowing && ready < frames) {
            self.underruns.fetch_add(1, Ordering::Relaxed);
            epoch_break = true;
        }
        if epoch_break {
            self.new_epoch();
        }
        self.cb_flowing
            .store(frames > 0 && ready == frames, Ordering::Relaxed);

        let consumed = self.cb_consumed.load(Ordering::Relaxed);
        let (dac_time_seconds, dac_time_derived, uncertainty_seconds) = if timing.dac_time > 0.0 {
            (timing.dac_time, false, buffer_seconds)
        } else {
            (
                timing.stream_time + self.output_latency,
                true,
                buffer_seconds + self.output_latency,
            )
        };

        if ready > 0 {
            let end_dac = dac_time_seconds + (ready as f64) / rate;
            store_f64(&self.cb_ready_end_dac, end_dac);
            store_f64(&self.cb_ready_stream, timing.stream_time);
            store_f64(&self.cb_ready_monotonic, timing.monotonic);
            self.cb_ready_consumed
                .store(consumed.saturating_add(ready as u64), Ordering::Relaxed);
        }

        let estimate = ClockEstimate {
            valid: true,
            epoch: self.epoch.load(Ordering::Acquire),
            domain: ClockDomain::StreamTime,
            frames_consumed: consumed,
            ready_frames: ready as u32,
            buffer_frames: frames as u32,
            dac_time_seconds,
            dac_time_derived,
            stream_time_seconds: timing.stream_time,
            monotonic_seconds: timing.monotonic,
            uncertainty_seconds,
            last_ready_end_dac_seconds: load_f64(&self.cb_ready_end_dac),
            last_ready_stream_seconds: load_f64(&self.cb_ready_stream),
            last_ready_monotonic_seconds: load_f64(&self.cb_ready_monotonic),
            last_ready_frames_consumed: self.cb_ready_consumed.load(Ordering::Relaxed),
        };
        self.publish(&estimate);

        let next_consumed = consumed.saturating_add(ready as u64);
        self.cb_consumed.store(next_consumed, Ordering::Relaxed);
        self.cb_has_previous.store(true, Ordering::Relaxed);
        store_f64(&self.cb_previous_stream_time, timing.stream_time);
        self.cb_previous_frames.store(frames, Ordering::Relaxed);
        if buffer_seconds > load_f64(&self.cb_longest_buffer) {
            store_f64(&self.cb_longest_buffer, buffer_seconds);
            store_f64(&self.buffer_seconds, buffer_seconds);
        }
        self.frames_consumed.store(next_consumed, Ordering::Relaxed);
        self.silence_frames
            .fetch_add((frames - ready) as u64, Ordering::Relaxed);
        self.callbacks.fetch_add(1, Ordering::Release);
        true
    }

    fn publish(&self, e: &ClockEstimate) {
        let seq = self.seq.load(Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(1), Ordering::Relaxed);
        fence(Ordering::Release);
        self.snap_valid.store(e.valid, Ordering::Relaxed);
        self.snap_epoch.store(e.epoch, Ordering::Relaxed);
        self.snap_frames.store(e.frames_consumed, Ordering::Relaxed);
        self.snap_ready.store(e.ready_frames, Ordering::Relaxed);
        self.snap_buffer.store(e.buffer_frames, Ordering::Relaxed);
        store_f64(&self.snap_dac, e.dac_time_seconds);
        self.snap_derived
            .store(e.dac_time_derived, Ordering::Relaxed);
        store_f64(&self.snap_stream, e.stream_time_seconds);
        store_f64(&self.snap_monotonic, e.monotonic_seconds);
        store_f64(&self.snap_uncertainty, e.uncertainty_seconds);
        store_f64(&self.snap_ready_end_dac, e.last_ready_end_dac_seconds);
        store_f64(&self.snap_ready_stream, e.last_ready_stream_seconds);
        store_f64(&self.snap_ready_monotonic, e.last_ready_monotonic_seconds);
        self.snap_ready_consumed
            .store(e.last_ready_frames_consumed, Ordering::Relaxed);
        self.seq.store(seq.wrapping_add(2), Ordering::Release);
    }

    pub fn stream_finished(&self) {
        if !self.stop_requested.load(Ordering::Acquire) {
            self.lost.store(true, Ordering::Release);
        }
        self.running.store(false, Ordering::Release);
        self.new_epoch();
    }

    pub fn write(&self, interleaved: &[f32]) -> usize {
        let channels = usize::try_from(self.format.channels.max(1)).unwrap_or(1);
        let n = (self.ring.writable().min(interleaved.len()) / channels) * channels;
        self.ring.push(&interleaved[..n])
    }

    pub fn started(&self) {
        self.cb_flowing.store(false, Ordering::Relaxed);
        self.cb_has_previous.store(false, Ordering::Relaxed);
        self.inject_loss.store(false, Ordering::Relaxed);
        self.stop_requested.store(false, Ordering::Release);
        self.new_epoch();
        self.running.store(true, Ordering::Release);
    }

    pub fn stop_requested(&self) {
        self.stop_requested.store(true, Ordering::Release);
    }

    pub fn stopped(&self) {
        self.running.store(false, Ordering::Release);
        self.new_epoch();
        self.ring.clear();
    }

    pub fn inject_loss(&self) {
        self.inject_loss.store(true, Ordering::Relaxed);
    }

    pub fn stall_limit(&self) -> f64 {
        (8.0 * load_f64(&self.buffer_seconds)).max(0.25)
    }

    pub fn status(&self) -> OutputStatus {
        OutputStatus {
            open: true,
            callbacks: self.callbacks.load(Ordering::Acquire),
            running: self.running.load(Ordering::Acquire),
            device_lost: self.lost.load(Ordering::Acquire),
            frames_consumed: self.frames_consumed.load(Ordering::Relaxed),
            silence_frames: self.silence_frames.load(Ordering::Relaxed),
            underruns: self.underruns.load(Ordering::Relaxed),
            discontinuities: self.discontinuities.load(Ordering::Relaxed),
        }
    }

    pub fn clock(&self, now: f64) -> ClockEstimate {
        loop {
            let before = self.seq.load(Ordering::Acquire);
            if (before & 1) != 0 {
                thread::yield_now();
                continue;
            }
            let mut e = ClockEstimate {
                valid: self.snap_valid.load(Ordering::Relaxed),
                epoch: self.snap_epoch.load(Ordering::Relaxed),
                domain: ClockDomain::StreamTime,
                frames_consumed: self.snap_frames.load(Ordering::Relaxed),
                ready_frames: self.snap_ready.load(Ordering::Relaxed),
                buffer_frames: self.snap_buffer.load(Ordering::Relaxed),
                dac_time_seconds: load_f64(&self.snap_dac),
                dac_time_derived: self.snap_derived.load(Ordering::Relaxed),
                stream_time_seconds: load_f64(&self.snap_stream),
                monotonic_seconds: load_f64(&self.snap_monotonic),
                uncertainty_seconds: load_f64(&self.snap_uncertainty),
                last_ready_end_dac_seconds: load_f64(&self.snap_ready_end_dac),
                last_ready_stream_seconds: load_f64(&self.snap_ready_stream),
                last_ready_monotonic_seconds: load_f64(&self.snap_ready_monotonic),
                last_ready_frames_consumed: self.snap_ready_consumed.load(Ordering::Relaxed),
            };
            fence(Ordering::Acquire);
            if self.seq.load(Ordering::Relaxed) != before {
                thread::yield_now();
                continue;
            }
            e.valid = e.valid
                && self.running.load(Ordering::Acquire)
                && !self.lost.load(Ordering::Acquire)
                && e.epoch == self.epoch.load(Ordering::Acquire)
                && (now - e.monotonic_seconds) <= self.stall_limit();
            return e;
        }
    }

    fn new_epoch(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;

    use super::*;

    const STEREO: OutputFormat = OutputFormat {
        sample_rate: 48_000,
        channels: 2,
    };
    const FRAMES: usize = 256;
    const BUFFER: f64 = (FRAMES as f64) / 48_000.0;

    fn ramp(samples: usize) -> Vec<f32> {
        (0..samples).map(|i| 1.0 + i as f32).collect()
    }

    struct Host<'a> {
        engine: &'a OutputEngine,
        out: Vec<f32>,
        index: usize,
        stream_offset: f64,
    }

    impl<'a> Host<'a> {
        fn new(engine: &'a OutputEngine) -> Self {
            Self {
                engine,
                out: vec![0.0; FRAMES * 2],
                index: 0,
                stream_offset: 0.0,
            }
        }

        fn tick(&mut self, underflow: bool) -> bool {
            let stream = 10.0 + self.stream_offset + (self.index as f64) * BUFFER;
            self.index += 1;
            self.engine.render(
                &mut self.out,
                CallbackTiming {
                    dac_time: stream + 0.05,
                    stream_time: stream,
                    monotonic: stream,
                    output_underflow: underflow,
                },
            )
        }
    }

    // parity: OutputEngine.WritesWholeFramesAndFillsSilence
    #[test]
    fn writes_whole_frames_and_fills_silence() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        assert_eq!(engine.write(&ramp(201)), 200);
        let mut host = Host::new(&engine);
        host.tick(false);
        for (i, &sample) in host.out.iter().enumerate().take(200) {
            assert_eq!(sample, 1.0 + i as f32);
        }
        for &v in &host.out[200..] {
            assert_eq!(v, 0.0);
        }
        let s = engine.status();
        assert_eq!(s.callbacks, 1);
        assert_eq!(s.frames_consumed, 100);
        assert_eq!(s.silence_frames, (FRAMES - 100) as u64);
        assert_eq!(s.underruns, 0);
    }

    // parity: OutputEngine.ClockIsAnEstimateWithItsUncertainty
    #[test]
    fn clock_is_an_estimate_with_its_uncertainty() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        assert!(!engine.clock(10.0).valid);
        engine.write(&ramp(FRAMES * 4));
        let mut host = Host::new(&engine);
        host.tick(false);
        host.tick(false);
        let e = engine.clock(10.0 + BUFFER);
        assert!(e.valid);
        assert_eq!(e.domain, ClockDomain::StreamTime);
        assert_eq!(e.frames_consumed, FRAMES as u64);
        assert_eq!(e.ready_frames, FRAMES as u32);
        assert_eq!(e.buffer_frames, FRAMES as u32);
        assert!((e.stream_time_seconds - (10.0 + BUFFER)).abs() < 1e-12);
        assert!((e.dac_time_seconds - (10.0 + BUFFER + 0.05)).abs() < 1e-12);
        assert!(!e.dac_time_derived);
        assert!((e.uncertainty_seconds - BUFFER).abs() < 1e-12);
    }

    // parity: OutputEngine.MissingDacTimeIsDerivedFromLatency
    #[test]
    fn missing_dac_time_is_derived_from_latency() {
        let engine = OutputEngine::new(STEREO, 0.03, 0.1);
        engine.started();
        let mut out = vec![0.0; FRAMES * 2];
        engine.render(
            &mut out,
            CallbackTiming {
                dac_time: 0.0,
                stream_time: 4.0,
                monotonic: 4.0,
                output_underflow: false,
            },
        );
        let e = engine.clock(4.0);
        assert!(e.valid);
        assert!(e.dac_time_derived);
        assert!((e.dac_time_seconds - 4.03).abs() < 1e-12);
        assert!((e.uncertainty_seconds - (BUFFER + 0.03)).abs() < 1e-12);
    }

    // parity: OutputEngine.UnderrunStartsANewEpoch
    #[test]
    fn underrun_starts_a_new_epoch() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        engine.write(&ramp(FRAMES * 2 * 2 + 20));
        let mut host = Host::new(&engine);
        host.tick(false);
        host.tick(false);
        let before = engine.clock(10.0).epoch;
        host.tick(false);
        assert_eq!(engine.status().underruns, 1);
        let after = engine.clock(10.0 + 2.0 * BUFFER);
        assert!(after.valid);
        assert!(after.epoch > before);
        assert_eq!(after.ready_frames, 10);
        host.tick(false);
        assert_eq!(engine.status().underruns, 1);
        assert_eq!(engine.clock(10.0 + 3.0 * BUFFER).epoch, after.epoch);
    }

    // parity: OutputEngine.HostUnderflowStartsANewEpoch
    #[test]
    fn host_underflow_starts_a_new_epoch() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        let mut host = Host::new(&engine);
        host.tick(false);
        let before = engine.clock(10.0).epoch;
        host.tick(true);
        assert_eq!(engine.status().underruns, 1);
        assert!(engine.clock(10.0 + BUFFER).epoch > before);
    }

    // parity: OutputEngine.StreamClockJumpIsADiscontinuity
    #[test]
    fn stream_clock_jump_is_a_discontinuity() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        let mut host = Host::new(&engine);
        host.tick(false);
        host.tick(false);
        let before = engine.clock(10.0).epoch;
        host.stream_offset = 30.0;
        host.tick(false);
        assert_eq!(engine.status().discontinuities, 1);
        assert!(engine.clock(40.0 + 2.0 * BUFFER).epoch > before);
    }

    // parity: OutputEngine.StalledCallbacksInvalidateTheEstimate
    #[test]
    fn stalled_callbacks_invalidate_the_estimate() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        let mut host = Host::new(&engine);
        host.tick(false);
        assert!(engine.clock(10.0 + engine.stall_limit()).valid);
        assert!(!engine.clock(10.0 + engine.stall_limit() + 0.01).valid);
    }

    // parity: OutputEngine.StopDiscardsQueuedAudioAndInvalidates
    #[test]
    fn stop_discards_queued_audio_and_invalidates() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        engine.write(&ramp(FRAMES * 2 * 2));
        let mut host = Host::new(&engine);
        host.tick(false);
        let epoch = engine.clock(10.0).epoch;
        engine.stop_requested();
        engine.stream_finished();
        engine.stopped();
        assert!(!engine.status().running);
        assert!(!engine.status().device_lost);
        assert!(!engine.clock(10.0).valid);
        engine.started();
        host.tick(false);
        assert!(engine.clock(10.0 + BUFFER).epoch > epoch);
        assert_eq!(host.out[0], 0.0);
        assert_eq!(engine.status().frames_consumed, FRAMES as u64);
    }

    // parity: OutputEngine.UnrequestedStreamEndIsDeviceLoss
    #[test]
    fn unrequested_stream_end_is_device_loss() {
        let engine = OutputEngine::new(STEREO, 0.02, 0.1);
        engine.started();
        let mut host = Host::new(&engine);
        host.tick(false);
        engine.inject_loss();
        assert!(!host.tick(false));
        engine.stream_finished();
        let s = engine.status();
        assert!(s.device_lost);
        assert!(!s.running);
        assert!(!engine.clock(10.0).valid);
    }

    // parity: OutputEngine.ClockSnapshotsAreNeverTornOrEmpty
    #[test]
    fn clock_snapshots_are_never_torn_or_empty() {
        let engine = Arc::new(OutputEngine::new(STEREO, 0.02, 0.1));
        engine.started();
        let mut init_out = vec![0.0; FRAMES * 2];
        engine.render(
            &mut init_out,
            CallbackTiming {
                dac_time: 0.5,
                stream_time: 0.0,
                monotonic: 0.0,
                output_underflow: false,
            },
        );
        let done = Arc::new(AtomicBool::new(false));
        let cb_engine = Arc::clone(&engine);
        let cb_done = Arc::clone(&done);
        let callback = thread::spawn(move || {
            let mut out = vec![0.0; FRAMES * 2];
            for k in 1..=300_000u64 {
                cb_engine.render(
                    &mut out,
                    CallbackTiming {
                        dac_time: (k as f64) + 0.5,
                        stream_time: k as f64,
                        monotonic: k as f64,
                        output_underflow: false,
                    },
                );
            }
            cb_done.store(true, Ordering::Release);
        });
        let mut reads = 0u64;
        let mut torn = 0u64;
        let mut empty = 0u64;
        while !done.load(Ordering::Acquire) {
            let e = engine.clock(0.0);
            reads += 1;
            if e.epoch == 0 {
                empty += 1;
            }
            if (e.dac_time_seconds - (e.stream_time_seconds + 0.5)).abs() > 1e-9
                || (e.monotonic_seconds - e.stream_time_seconds).abs() > 1e-9
            {
                torn += 1;
            }
        }
        callback.join().expect("callback thread");
        assert!(reads > 0);
        assert_eq!(torn, 0);
        assert_eq!(empty, 0);
    }
}
