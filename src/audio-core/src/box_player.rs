use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use hikari_audio_output::{
    AudioOutputPort, ClockEstimate, OutputDevice, OutputError, OutputFormat, OutputStatus,
};

use crate::display_audio::DisplayAudio;
use crate::pcm::apply_legacy_volume;
use crate::playback::AudioPlayerPort;

pub const WANTED_LATENCY_MS: i32 = 100;
pub const AHEAD_SECONDS: f64 = 0.25;
pub const CHUNK_FRAMES: i64 = 2048;
pub const STRETCH_SEQUENCE_MS: i32 = 40;
pub const STRETCH_SEEK_WINDOW_MS: i32 = 15;
pub const STRETCH_OVERLAP_MS: i32 = 8;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Pumping {
    #[default]
    Thread,
    Manual,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioPlayerFailure {
    OpenFailed,
    PlaybackFailed,
}

pub struct SharedOutput<O>(pub Arc<Mutex<O>>);

impl<O> Clone for SharedOutput<O> {
    fn clone(&self) -> Self {
        Self(Arc::clone(&self.0))
    }
}

impl<O: AudioOutputPort> AudioOutputPort for SharedOutput<O> {
    fn devices(&mut self) -> Vec<OutputDevice> {
        self.0.lock().unwrap().devices()
    }

    fn open(&mut self, device_id: &str, format: OutputFormat) -> Result<OutputFormat, OutputError> {
        self.0.lock().unwrap().open(device_id, format)
    }

    fn start(&mut self) -> Result<(), OutputError> {
        self.0.lock().unwrap().start()
    }

    fn stop(&mut self) {
        self.0.lock().unwrap().stop();
    }

    fn close(&mut self) {
        self.0.lock().unwrap().close();
    }

    fn format(&self) -> OutputFormat {
        self.0.lock().unwrap().format()
    }

    fn write(&mut self, interleaved: &[f32]) -> usize {
        self.0.lock().unwrap().write(interleaved)
    }

    fn status(&self) -> OutputStatus {
        self.0.lock().unwrap().status()
    }

    fn clock(&self) -> ClockEstimate {
        self.0.lock().unwrap().clock()
    }
}

fn sanitize_speed(speed: f64) -> f64 {
    if speed.is_finite() {
        speed.clamp(0.25, 1.0)
    } else {
        1.0
    }
}

struct WsolaStretcher {
    channels: usize,
    seq_len: usize,
    overlap_len: usize,
    seek_len: usize,
    output_hop: usize,
    nominal_skip: f64,
    skip_fract: f64,
    primed: bool,
    input: Vec<f32>,
    input_pos: usize,
    tail: Vec<f32>,
}

impl WsolaStretcher {
    fn new(sample_rate: i32, channels: usize, tempo: f64) -> Self {
        let tempo = sanitize_speed(tempo);
        let rate = sample_rate.max(1) as usize;
        let seq_len = (rate * STRETCH_SEQUENCE_MS as usize / 1000).max(16);
        let overlap_len = (rate * STRETCH_OVERLAP_MS as usize / 1000)
            .max(4)
            .min(seq_len / 2);
        let seek_len = (rate * STRETCH_SEEK_WINDOW_MS as usize / 1000).max(4);
        let output_hop = seq_len - overlap_len;
        let nominal_skip = (tempo * output_hop as f64).max(1.0);
        Self {
            channels: channels.max(1),
            seq_len,
            overlap_len,
            seek_len,
            output_hop,
            nominal_skip,
            skip_fract: 0.0,
            primed: false,
            input: Vec::new(),
            input_pos: 0,
            tail: vec![0.0; overlap_len * channels.max(1)],
        }
    }

    fn avail_frames(&self) -> usize {
        (self.input.len() - self.input_pos) / self.channels
    }

    fn consume_frames(&mut self, frames: usize) {
        self.input_pos += frames * self.channels;
        if self.input_pos >= 8192 * self.channels && self.input_pos * 2 >= self.input.len() {
            self.input.drain(..self.input_pos);
            self.input_pos = 0;
        }
    }

    fn best_offset(&self) -> usize {
        let ch = self.channels;
        let ov = self.overlap_len;
        let mut tail_energy = 0.0f64;
        for &v in &self.tail {
            tail_energy += f64::from(v) * f64::from(v);
        }
        if tail_energy < 1e-10 {
            return 0;
        }

        let score = |offset: usize, step: usize| -> f64 {
            let base = self.input_pos + offset * ch;
            let mut corr = 0.0f64;
            let mut norm = 0.0f64;
            let mut i = 0;
            while i < ov {
                for c in 0..ch {
                    let t = f64::from(self.tail[i * ch + c]);
                    let s = f64::from(self.input[base + i * ch + c]);
                    corr += t * s;
                    norm += s * s;
                }
                i += step;
            }
            if norm < 1e-12 {
                0.0
            } else {
                corr / norm.sqrt()
            }
        };

        let coarse_step = 8usize;
        let mut best_off = 0usize;
        let mut best_val = f64::NEG_INFINITY;
        let mut off = 0usize;
        while off <= self.seek_len {
            let val = score(off, 2);
            if val > best_val {
                best_val = val;
                best_off = off;
            }
            off += coarse_step;
        }
        let lo = best_off.saturating_sub(coarse_step);
        let hi = (best_off + coarse_step).min(self.seek_len);
        let mut fine_best = best_off;
        let mut fine_val = f64::NEG_INFINITY;
        for candidate in lo..=hi {
            let val = score(candidate, 1);
            if val > fine_val {
                fine_val = val;
                fine_best = candidate;
            }
        }
        fine_best
    }

    fn process(&mut self, interleaved: &[f32], out: &mut Vec<f32>) {
        out.clear();
        self.input.extend_from_slice(interleaved);
        let ch = self.channels;

        if !self.primed {
            if self.avail_frames() < self.seq_len {
                return;
            }
            let hop_samples = self.output_hop * ch;
            let seq_samples = self.seq_len * ch;
            out.extend_from_slice(&self.input[self.input_pos..self.input_pos + hop_samples]);
            self.tail.copy_from_slice(
                &self.input[self.input_pos + hop_samples..self.input_pos + seq_samples],
            );
            self.skip_fract += self.nominal_skip;
            let int_skip = self.skip_fract.floor() as usize;
            self.skip_fract -= int_skip as f64;
            self.consume_frames(int_skip);
            self.primed = true;
        }

        let sample_req = self.seq_len + self.seek_len;
        let inv_ov = 1.0f32 / self.overlap_len as f32;
        while self.avail_frames() >= sample_req {
            let offset = self.best_offset();
            let base = self.input_pos + offset * ch;
            for i in 0..self.overlap_len {
                let w = i as f32 * inv_ov;
                let inv_w = 1.0 - w;
                for c in 0..ch {
                    let a = self.tail[i * ch + c];
                    let b = self.input[base + i * ch + c];
                    out.push(a * inv_w + b * w);
                }
            }
            let mid_start = base + self.overlap_len * ch;
            let mid_end = base + self.output_hop * ch;
            out.extend_from_slice(&self.input[mid_start..mid_end]);
            let tail_end = base + self.seq_len * ch;
            self.tail.copy_from_slice(&self.input[mid_end..tail_end]);

            self.skip_fract += self.nominal_skip;
            let int_skip = self.skip_fract.floor() as usize;
            self.skip_fract -= int_skip as f64;
            self.consume_frames(int_skip);
        }
    }
}

type OutputFactory = Box<dyn FnMut() -> Box<dyn AudioOutputPort + Send> + Send>;
type AudioProvider = Box<dyn Fn() -> Option<Arc<DisplayAudio>> + Send + Sync>;
type ClockFn = Box<dyn Fn() -> f64 + Send + Sync>;
type FailCallback = Box<dyn FnMut(AudioPlayerFailure) + Send>;

struct PlayerState {
    make_output: OutputFactory,
    output: Option<Box<dyn AudioOutputPort + Send>>,
    audio: AudioProvider,
    playing_audio: Option<Arc<DisplayAudio>>,
    now: ClockFn,
    on_failed: Option<FailCallback>,
    device_name: String,
    rescan: bool,
    base: i64,
    waiting: bool,
    retry_at: Option<Instant>,
    attempts: i32,
    max_attempts: i32,
    retry_ms: i32,
    src_format: OutputFormat,
    out_format: OutputFormat,
    started: bool,
    one_shot: bool,
    volume: f64,
    mono: bool,
    start: i64,
    end: i64,
    next: i64,
    written: i64,
    range_frames: i64,
    base_consumed: u64,
    pending: Vec<f32>,
    phase: f64,
    primed: bool,
    previous: Vec<f32>,
    frames: Vec<i16>,
    source: Vec<f32>,
    converted: Vec<f32>,
    stretched: Vec<f32>,
    speed: f64,
    stretch: Option<WsolaStretcher>,
    clipping: bool,
    quit: bool,
    reopen: bool,
    pumping: Pumping,
}

struct Inner {
    lock: Mutex<PlayerState>,
    wake: Condvar,
    playing: AtomicBool,
}

impl PlayerState {
    fn play_speed(&self) -> f64 {
        if self.clipping { 1.0 } else { self.speed }
    }

    fn output_mut(&mut self) -> &mut dyn AudioOutputPort {
        if self.output.is_none() {
            self.output = Some((self.make_output)());
        }
        self.output.as_deref_mut().expect("output initialized")
    }

    fn consumed(&self) -> i64 {
        let Some(out) = self.output.as_deref() else {
            return 0;
        };
        out.status()
            .frames_consumed
            .wrapping_sub(self.base_consumed) as i64
    }

    fn emit_failure(&mut self, failure: AudioPlayerFailure) {
        if let Some(cb) = self.on_failed.as_mut() {
            cb(failure);
        }
    }

    fn release_output(&mut self) {
        self.reopen = false;
        if self.src_format.sample_rate > 0
            && let Some(out) = self.output.as_deref_mut()
        {
            out.close();
        }
        self.output = None;
        self.src_format = OutputFormat {
            sample_rate: 0,
            channels: 0,
        };
        self.out_format = OutputFormat {
            sample_rate: 0,
            channels: 0,
        };
    }

    fn halt(&mut self, playing_flag: &AtomicBool) {
        playing_flag.store(false, Ordering::Release);
        self.started = false;
        self.waiting = false;
        self.retry_at = None;
        self.pending.clear();
        self.playing_audio = None;
        if self.reopen {
            self.release_output();
        }
    }

    fn stop_locked(&mut self, playing_flag: &AtomicBool) {
        if !playing_flag.load(Ordering::Acquire) {
            return;
        }
        self.output_mut().stop();
        self.halt(playing_flag);
    }

    fn open_device(&mut self, want: OutputFormat) -> Result<OutputFormat, OutputError> {
        let rescan = self.rescan;
        let device_name = self.device_name.clone();
        let out = self.output_mut();
        if out.status().open {
            out.close();
        }
        let mut id = String::new();
        if rescan || !device_name.is_empty() {
            let devices = out.devices();
            if !device_name.is_empty() {
                let host_api = devices
                    .iter()
                    .find(|d| d.is_default)
                    .map(|d| d.host_api.as_str())
                    .unwrap_or("");
                if let Some(d) = devices.iter().find(|d| {
                    d.name == device_name && (host_api.is_empty() || d.host_api == host_api)
                }) {
                    id = d.id.clone();
                }
            }
        }
        self.rescan = false;
        let out = self.output_mut();
        let opened = out.open(&id, want);
        if opened.is_err() && !id.is_empty() {
            return out.open("", want);
        }
        opened
    }

    fn open_output(&mut self, audio: &DisplayAudio) -> bool {
        let want = OutputFormat {
            sample_rate: audio.sample_rate(),
            channels: audio.channels(),
        };
        let status = self.output_mut().status();
        if status.open && !status.device_lost && want == self.src_format && !self.rescan {
            return true;
        }
        match self.open_device(want) {
            Ok(opened) => {
                self.src_format = want;
                self.out_format = opened;
                true
            }
            Err(_) => {
                self.src_format = OutputFormat {
                    sample_rate: 0,
                    channels: 0,
                };
                self.out_format = OutputFormat {
                    sample_rate: 0,
                    channels: 0,
                };
                self.emit_failure(AudioPlayerFailure::OpenFailed);
                false
            }
        }
    }

    fn reset_stretch(&mut self) {
        let speed = self.play_speed();
        if speed >= 1.0 || self.src_format.sample_rate <= 0 || self.out_format.channels <= 0 {
            self.stretch = None;
            return;
        }
        self.stretch = Some(WsolaStretcher::new(
            self.src_format.sample_rate,
            self.out_format.channels as usize,
            speed,
        ));
    }

    fn clock_frames(&self, clock: &ClockEstimate) -> i64 {
        let rate = f64::from(self.out_format.sample_rate);
        let heard = (clock.frames_consumed.wrapping_sub(self.base_consumed) as f64)
            + ((self.now)()
                - clock.monotonic_seconds
                - (clock.dac_time_seconds - clock.stream_time_seconds))
                * rate;
        let max = self.consumed().max(0) as f64;
        heard.clamp(0.0, max) as i64
    }

    fn source_frames(&self, output_frames: i64) -> i64 {
        if self.src_format.sample_rate <= 0 || self.out_format.sample_rate <= 0 {
            return 0;
        }
        if self.stretch.is_none() {
            return output_frames * i64::from(self.src_format.sample_rate)
                / i64::from(self.out_format.sample_rate);
        }
        let heard = (output_frames as f64) * f64::from(self.src_format.sample_rate)
            / f64::from(self.out_format.sample_rate)
            * self.speed;
        let lead = AudioBoxPlayer::stretch_lead_ms(self.speed)
            * f64::from(self.src_format.sample_rate)
            / 1000.0;
        (heard + heard.min(lead)) as i64
    }

    fn heard_locked(&self) -> i64 {
        if !self.started
            || self.output.is_none()
            || self.out_format.sample_rate <= 0
            || self.src_format.sample_rate <= 0
        {
            return self.base;
        }
        let clock = self.output.as_deref().expect("checked").clock();
        let frames = if clock.valid {
            self.clock_frames(&clock)
        } else {
            self.consumed().max(0)
        };
        self.base + self.source_frames(frames)
    }

    fn lost_locked(&mut self) {
        self.base = self.heard_locked();
        self.waiting = true;
        self.started = false;
        self.pending.clear();
        if self.retry_at.is_none() {
            self.retry_at = Some(Instant::now());
        }
    }

    fn resume_locked(&mut self, frame: i64, playing_flag: &AtomicBool) {
        let want = self.src_format;
        if let Some(out) = self.output.as_deref_mut() {
            out.stop();
        }
        if self.reopen {
            self.release_output();
        }
        self.rescan = true;
        self.base = frame;
        self.next = frame;
        self.written = 0;
        self.pending.clear();
        self.primed = false;
        self.phase = 0.0;
        self.started = false;
        self.retry_at = None;
        let opened = self.open_device(want);
        self.src_format = want;
        match opened {
            Err(_) => {
                self.waiting = true;
                self.attempts += 1;
                if self.attempts >= self.max_attempts {
                    self.halt(playing_flag);
                    self.src_format = OutputFormat {
                        sample_rate: 0,
                        channels: 0,
                    };
                    self.out_format = OutputFormat {
                        sample_rate: 0,
                        channels: 0,
                    };
                    self.emit_failure(AudioPlayerFailure::PlaybackFailed);
                    return;
                }
                self.retry_at =
                    Some(Instant::now() + Duration::from_millis(self.retry_ms.max(0) as u64));
            }
            Ok(fmt) => {
                self.out_format = fmt;
                self.waiting = false;
                self.base_consumed = self.output_mut().status().frames_consumed;
                let rem = (self.end - frame).max(0);
                let out_frames = rem * i64::from(self.out_format.sample_rate)
                    / i64::from(self.src_format.sample_rate.max(1));
                self.range_frames = (out_frames as f64 / self.play_speed()) as i64;
                self.reset_stretch();
                self.fill(playing_flag);
            }
        }
    }

    fn restart_locked(&mut self, frame: i64, playing_flag: &AtomicBool) {
        self.output_mut().stop();
        self.base = frame;
        self.next = frame;
        self.written = 0;
        self.pending.clear();
        self.primed = false;
        self.phase = 0.0;
        self.started = false;
        self.base_consumed = self.output_mut().status().frames_consumed;
        let rem = (self.end - frame).max(0);
        let out_frames = rem * i64::from(self.out_format.sample_rate)
            / i64::from(self.src_format.sample_rate.max(1));
        self.range_frames = (out_frames as f64 / self.play_speed()) as i64;
        self.reset_stretch();
        self.fill(playing_flag);
    }

    fn pump_locked(&mut self, playing_flag: &AtomicBool) {
        if !playing_flag.load(Ordering::Acquire) {
            return;
        }
        if self.waiting {
            if self.retry_at.is_some_and(|at| Instant::now() >= at) {
                let frame = self.base;
                self.resume_locked(frame, playing_flag);
            }
            return;
        }
        if self.output_mut().status().device_lost {
            self.lost_locked();
            return;
        }
        if self.attempts > 0 && self.started && self.consumed() > 0 {
            self.attempts = 0;
        }
        if self.one_shot && self.started && self.consumed() >= self.range_frames {
            self.stop_locked(playing_flag);
            return;
        }
        self.fill(playing_flag);
    }

    fn fill(&mut self, playing_flag: &AtomicBool) {
        if self.src_format.sample_rate <= 0
            || self.out_format.sample_rate <= 0
            || self.src_format.channels <= 0
            || self.out_format.channels <= 0
        {
            return;
        }
        let src_channels = self.src_format.channels as usize;
        let out_channels = self.out_format.channels as usize;
        let resample = self.src_format.sample_rate != self.out_format.sample_rate;
        let step = f64::from(self.src_format.sample_rate) / f64::from(self.out_format.sample_rate);
        if !step.is_finite() || step <= 0.0 {
            return;
        }
        let ahead = (AHEAD_SECONDS * f64::from(self.out_format.sample_rate)) as i64;
        let written_before = self.written;

        while playing_flag.load(Ordering::Acquire) {
            if !self.pending.is_empty() {
                if self.output.is_none() {
                    self.output = Some((self.make_output)());
                }
                let accepted = self
                    .output
                    .as_deref_mut()
                    .expect("output initialized")
                    .write(&self.pending);
                self.pending.drain(..accepted);
                self.written += (accepted / out_channels) as i64;
                if !self.pending.is_empty() {
                    break;
                }
            }
            if self.written - self.consumed() >= ahead || self.written - written_before >= ahead {
                break;
            }
            let n = CHUNK_FRAMES;
            self.frames.clear();
            self.frames.resize(n as usize * src_channels, 0);
            let in_range = (self.end - self.next).clamp(0, n);
            if in_range > 0
                && let Some(audio) = self.playing_audio.as_deref()
            {
                let count = in_range as usize * src_channels;
                audio.read_frames(self.next, in_range, &mut self.frames[..count]);
                apply_legacy_volume(&mut self.frames[..count], self.volume);
            }
            self.next += n;

            self.source.clear();
            self.source.reserve(n as usize * out_channels);
            for i in 0..n as usize {
                let frame = &self.frames[i * src_channels..(i + 1) * src_channels];
                if self.mono && src_channels > 1 {
                    let sum: f32 = frame.iter().map(|&s| f32::from(s)).sum();
                    let avg = sum / src_channels as f32 / 32768.0;
                    for _ in 0..out_channels {
                        self.source.push(avg);
                    }
                } else {
                    for c in 0..out_channels {
                        self.source
                            .push(f32::from(frame[c.min(src_channels - 1)]) / 32768.0);
                    }
                }
            }

            if let Some(stretcher) = self.stretch.as_mut() {
                stretcher.process(&self.source, &mut self.stretched);
                std::mem::swap(&mut self.source, &mut self.stretched);
            }

            let frames = self.source.len() / out_channels;
            self.converted.clear();
            if !resample {
                std::mem::swap(&mut self.converted, &mut self.source);
            } else {
                for i in 0..frames {
                    let cur = &self.source[i * out_channels..(i + 1) * out_channels];
                    if !self.primed {
                        self.previous.clear();
                        self.previous.extend_from_slice(cur);
                        self.primed = true;
                        continue;
                    }
                    while self.phase < 1.0 {
                        let p = self.phase as f32;
                        for c in 0..out_channels {
                            let a = self.previous[c];
                            self.converted.push(a + (cur[c] - a) * p);
                        }
                        self.phase += step;
                    }
                    self.phase -= 1.0;
                    self.previous.copy_from_slice(cur);
                }
            }
            self.pending.extend_from_slice(&self.converted);
        }

        if playing_flag.load(Ordering::Acquire) && !self.started && self.written > 0 {
            if self.output_mut().start().is_err() {
                self.attempts += 1;
                if self.attempts >= self.max_attempts {
                    self.halt(playing_flag);
                    self.emit_failure(AudioPlayerFailure::PlaybackFailed);
                    return;
                }
                self.lost_locked();
                return;
            }
            self.started = true;
        }
    }
}

pub struct AudioBoxPlayer {
    inner: Arc<Inner>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl AudioBoxPlayer {
    pub fn new<O, A>(output: O, audio: A) -> Self
    where
        O: AudioOutputPort + Send + 'static,
        A: Fn() -> Option<Arc<DisplayAudio>> + Send + Sync + 'static,
    {
        let mut slot = Some(output);
        Self::from_factory(
            move || {
                Box::new(
                    slot.take()
                        .expect("single-instance output cannot be reopened"),
                )
            },
            audio,
        )
    }

    pub fn from_factory<F, A>(make_output: F, audio: A) -> Self
    where
        F: FnMut() -> Box<dyn AudioOutputPort + Send> + Send + 'static,
        A: Fn() -> Option<Arc<DisplayAudio>> + Send + Sync + 'static,
    {
        let origin = Instant::now();
        let state = PlayerState {
            make_output: Box::new(make_output),
            output: None,
            audio: Box::new(audio),
            playing_audio: None,
            now: Box::new(move || origin.elapsed().as_secs_f64()),
            on_failed: None,
            device_name: String::new(),
            rescan: false,
            base: 0,
            waiting: false,
            retry_at: None,
            attempts: 0,
            max_attempts: 12,
            retry_ms: 250,
            src_format: OutputFormat {
                sample_rate: 0,
                channels: 0,
            },
            out_format: OutputFormat {
                sample_rate: 0,
                channels: 0,
            },
            started: false,
            one_shot: false,
            volume: 1.0,
            mono: false,
            start: 0,
            end: 0,
            next: 0,
            written: 0,
            range_frames: 0,
            base_consumed: 0,
            pending: Vec::new(),
            phase: 0.0,
            primed: false,
            previous: Vec::new(),
            frames: Vec::new(),
            source: Vec::new(),
            converted: Vec::new(),
            stretched: Vec::new(),
            speed: 1.0,
            stretch: None,
            clipping: false,
            quit: false,
            reopen: false,
            pumping: Pumping::Thread,
        };
        Self {
            inner: Arc::new(Inner {
                lock: Mutex::new(state),
                wake: Condvar::new(),
                playing: AtomicBool::new(false),
            }),
            thread: Mutex::new(None),
        }
    }

    pub fn set_on_failed(&self, cb: impl FnMut(AudioPlayerFailure) + Send + 'static) {
        self.inner.lock.lock().unwrap().on_failed = Some(Box::new(cb));
    }

    pub fn set_pumping(&self, pumping: Pumping) {
        self.inner.lock.lock().unwrap().pumping = pumping;
    }

    pub fn set_clock(&self, now: impl Fn() -> f64 + Send + Sync + 'static) {
        self.inner.lock.lock().unwrap().now = Box::new(now);
    }

    pub fn set_output_device(&self, name: impl Into<String>) {
        self.inner.lock.lock().unwrap().device_name = name.into();
    }

    pub fn switch_output(&self) {
        let mut s = self.inner.lock.lock().unwrap();
        s.rescan = true;
        if self.inner.playing.load(Ordering::Acquire) {
            s.attempts = 0;
            let frame = if s.waiting { s.base } else { s.heard_locked() };
            s.resume_locked(frame, &self.inner.playing);
            return;
        }
        if s.src_format.sample_rate > 0
            && let Some(out) = s.output.as_deref_mut()
        {
            out.close();
        }
        s.src_format = OutputFormat {
            sample_rate: 0,
            channels: 0,
        };
        s.out_format = OutputFormat {
            sample_rate: 0,
            channels: 0,
        };
    }

    pub fn set_recovery(&self, attempts: i32, interval_ms: i32) {
        let mut s = self.inner.lock.lock().unwrap();
        s.max_attempts = attempts;
        s.retry_ms = interval_ms;
    }

    pub fn reopen_output(&self) {
        let mut s = self.inner.lock.lock().unwrap();
        if self.inner.playing.load(Ordering::Acquire) {
            s.reopen = true;
        } else {
            s.release_output();
        }
    }

    pub fn close(&self) {
        let mut s = self.inner.lock.lock().unwrap();
        s.stop_locked(&self.inner.playing);
        if s.src_format.sample_rate > 0
            && let Some(out) = s.output.as_deref_mut()
        {
            out.close();
        }
        s.src_format = OutputFormat {
            sample_rate: 0,
            channels: 0,
        };
        s.out_format = OutputFormat {
            sample_rate: 0,
            channels: 0,
        };
    }

    pub fn play(&self, start: i64, count: i64) {
        self.play_audio(None, start, count);
    }

    pub fn play_clip(&self, clip: Option<Arc<DisplayAudio>>) -> bool {
        let Some(clip) = clip else {
            return false;
        };
        let count = clip.sample_count();
        self.play_audio(Some(clip), 0, count);
        self.playing()
    }

    fn play_audio(&self, clip: Option<Arc<DisplayAudio>>, start: i64, count: i64) {
        let mut spawn_thread = false;
        {
            let mut s = self.inner.lock.lock().unwrap();
            let clipping = clip.is_some();
            let audio = if clipping { clip } else { (s.audio)() };
            let Some(audio) = audio else {
                return;
            };
            if !s.open_output(&audio) {
                return;
            }
            s.clipping = clipping;
            s.output_mut().stop();
            s.playing_audio = Some(audio);
            s.start = start;
            s.base = start;
            s.next = start;
            s.waiting = false;
            s.retry_at = None;
            s.attempts = 0;
            s.end = start + count;
            s.written = 0;
            s.pending.clear();
            s.primed = false;
            s.phase = 0.0;
            s.base_consumed = s.output_mut().status().frames_consumed;
            let bytes_per_frame = i64::from(s.src_format.channels) * 2;
            let wanted_bytes = i64::from(WANTED_LATENCY_MS)
                * (i64::from(s.src_format.sample_rate) * bytes_per_frame)
                / 1000;
            s.one_shot = count > 0 && count * bytes_per_frame < wanted_bytes;
            let out_frames = count * i64::from(s.out_format.sample_rate)
                / i64::from(s.src_format.sample_rate.max(1));
            s.range_frames = (out_frames as f64 / s.play_speed()) as i64;
            s.reset_stretch();
            self.inner.playing.store(true, Ordering::Release);
            s.started = false;
            s.fill(&self.inner.playing);
            if s.pumping == Pumping::Thread {
                spawn_thread = true;
            }
        }
        if spawn_thread {
            let mut handle = self.thread.lock().unwrap();
            if handle.is_none() {
                let inner = Arc::clone(&self.inner);
                *handle = Some(thread::spawn(move || fill_thread(inner)));
            }
        }
        self.inner.wake.notify_all();
    }

    pub fn playing(&self) -> bool {
        self.inner.playing.load(Ordering::Acquire)
    }

    pub fn playing_clip(&self, clip: &Arc<DisplayAudio>) -> bool {
        let s = self.inner.lock.lock().unwrap();
        self.inner.playing.load(Ordering::Acquire)
            && s.clipping
            && s.playing_audio
                .as_ref()
                .is_some_and(|a| Arc::ptr_eq(a, clip))
    }

    pub fn stop(&self) {
        let mut s = self.inner.lock.lock().unwrap();
        s.stop_locked(&self.inner.playing);
    }

    pub fn position(&self) -> i64 {
        let s = self.inner.lock.lock().unwrap();
        if !self.inner.playing.load(Ordering::Acquire) {
            return 0;
        }
        if !s.started || s.output.is_none() || s.out_format.sample_rate <= 0 {
            return s.base;
        }
        let clock = s.output.as_deref().expect("checked").clock();
        if !clock.valid {
            return s.base;
        }
        s.base + s.source_frames(s.clock_frames(&clock))
    }

    pub fn start_position(&self) -> i64 {
        self.inner.lock.lock().unwrap().start
    }

    pub fn end_position(&self) -> i64 {
        self.inner.lock.lock().unwrap().end
    }

    pub fn set_end_position(&self, end: i64) {
        let mut s = self.inner.lock.lock().unwrap();
        s.end = end;
        if self.inner.playing.load(Ordering::Acquire) && s.end <= s.next {
            s.stop_locked(&self.inner.playing);
        }
    }

    pub fn set_volume(&self, volume: f64) {
        self.inner.lock.lock().unwrap().volume = volume;
    }

    pub fn volume(&self) -> f64 {
        self.inner.lock.lock().unwrap().volume
    }

    pub fn set_mono(&self, mono: bool) {
        self.inner.lock.lock().unwrap().mono = mono;
    }

    pub fn mono(&self) -> bool {
        self.inner.lock.lock().unwrap().mono
    }

    pub fn set_speed(&self, speed: f64) {
        let mut s = self.inner.lock.lock().unwrap();
        let speed = sanitize_speed(speed);
        if speed == s.speed {
            return;
        }
        let playing = self.inner.playing.load(Ordering::Acquire);
        if !playing || s.waiting || !s.started || s.clipping {
            let restart = playing && !s.waiting && !s.clipping;
            s.speed = speed;
            if restart {
                let base = s.base;
                s.restart_locked(base, &self.inner.playing);
            }
            return;
        }
        let frame = s.heard_locked();
        s.speed = speed;
        s.restart_locked(frame, &self.inner.playing);
    }

    pub fn speed(&self) -> f64 {
        self.inner.lock.lock().unwrap().speed
    }

    pub fn stretch_lead_ms(speed: f64) -> f64 {
        let speed = sanitize_speed(speed);
        let seq_ms = f64::from(STRETCH_SEQUENCE_MS);
        let hop_ms = f64::from(STRETCH_SEQUENCE_MS - STRETCH_OVERLAP_MS);
        (1.0 - speed) * (seq_ms - 0.5 * speed * hop_ms)
    }

    pub fn output_format(&self) -> OutputFormat {
        self.inner.lock.lock().unwrap().out_format
    }

    pub fn source_format(&self) -> OutputFormat {
        self.inner.lock.lock().unwrap().src_format
    }

    pub fn next_frame(&self) -> i64 {
        self.inner.lock.lock().unwrap().next
    }

    pub fn pump(&self) {
        let mut s = self.inner.lock.lock().unwrap();
        s.pump_locked(&self.inner.playing);
    }
}

impl AudioPlayerPort for AudioBoxPlayer {
    fn play(&mut self, start: i64, count: i64) {
        AudioBoxPlayer::play(self, start, count);
    }

    fn stop(&mut self) {
        AudioBoxPlayer::stop(self);
    }

    fn playing(&self) -> bool {
        AudioBoxPlayer::playing(self)
    }

    fn position(&self) -> i64 {
        AudioBoxPlayer::position(self)
    }

    fn start_position(&self) -> i64 {
        AudioBoxPlayer::start_position(self)
    }

    fn end_position(&self) -> i64 {
        AudioBoxPlayer::end_position(self)
    }

    fn set_end_position(&mut self, end: i64) {
        AudioBoxPlayer::set_end_position(self, end);
    }

    fn set_volume(&mut self, volume: f64) {
        AudioBoxPlayer::set_volume(self, volume);
    }

    fn set_speed(&mut self, speed: f64) {
        AudioBoxPlayer::set_speed(self, speed);
    }

    fn play_clip(&mut self, clip: Arc<DisplayAudio>) -> bool {
        AudioBoxPlayer::play_clip(self, Some(clip))
    }

    fn close(&mut self) {
        AudioBoxPlayer::close(self);
    }
}

impl Drop for AudioBoxPlayer {
    fn drop(&mut self) {
        {
            let mut s = self.inner.lock.lock().unwrap();
            s.quit = true;
            if self.inner.playing.load(Ordering::Acquire)
                && let Some(out) = s.output.as_deref_mut()
            {
                out.stop();
            }
            self.inner.playing.store(false, Ordering::Release);
            s.playing_audio = None;
        }
        self.inner.wake.notify_all();
        if let Some(handle) = self.thread.lock().unwrap().take() {
            let _ = handle.join();
        }
    }
}

fn fill_thread(inner: Arc<Inner>) {
    let mut s = inner.lock.lock().unwrap();
    while !s.quit {
        if inner.playing.load(Ordering::Acquire) && s.pumping == Pumping::Thread {
            s.pump_locked(&inner.playing);
            let (guard, _) = inner
                .wake
                .wait_timeout(s, Duration::from_millis(5))
                .unwrap();
            s = guard;
        } else {
            s = inner.wake.wait(s).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;
    use std::sync::{Arc, Mutex};
    use std::thread;
    use std::time::{Duration, Instant};

    use hikari_audio_output::{
        AudioOutputPort, CallbackTiming, ClockEstimate, OutputDevice, OutputEngine, OutputError,
        OutputFormat, OutputStatus, SimulatedOutput,
    };

    use super::*;

    struct ManualDevice {
        refuse_rate_with: Option<OutputFormat>,
        refuse_open: bool,
        opens: i32,
        closes: i32,
        starts: i32,
        rendered: Vec<f32>,
        stream: f64,
        list: Vec<OutputDevice>,
        refuse_ids: Vec<String>,
        rescans: i32,
        opened: Vec<String>,
        now_offset: f64,
        engine: Option<OutputEngine>,
    }

    impl ManualDevice {
        fn new() -> Self {
            Self {
                refuse_rate_with: None,
                refuse_open: false,
                opens: 0,
                closes: 0,
                starts: 0,
                rendered: Vec::new(),
                stream: 0.0,
                list: Vec::new(),
                refuse_ids: Vec::new(),
                rescans: 0,
                opened: Vec::new(),
                now_offset: 0.0,
                engine: None,
            }
        }

        fn now(&self) -> f64 {
            1000.0 + self.stream + self.now_offset
        }

        fn render(&mut self, frames: usize) {
            let engine = self.engine.as_mut().expect("engine open");
            let fmt = engine.format();
            let mut out = vec![0.0f32; frames * fmt.channels as usize];
            if !engine.render(
                &mut out,
                CallbackTiming {
                    dac_time: self.stream + 0.05,
                    stream_time: self.stream,
                    monotonic: 1000.0 + self.stream,
                    output_underflow: false,
                },
            ) {
                engine.stream_finished();
            }
            self.rendered.extend_from_slice(&out);
            self.stream += frames as f64 / f64::from(fmt.sample_rate);
        }

        fn lose_device(&self) {
            if let Some(engine) = &self.engine {
                engine.inject_loss();
            }
        }
    }

    impl AudioOutputPort for ManualDevice {
        fn devices(&mut self) -> Vec<OutputDevice> {
            self.rescans += 1;
            self.list.clone()
        }

        fn open(
            &mut self,
            device_id: &str,
            mut format: OutputFormat,
        ) -> Result<OutputFormat, OutputError> {
            self.opens += 1;
            if self.refuse_open {
                return Err(OutputError::NoDevice);
            }
            if self.refuse_ids.iter().any(|id| id == device_id) {
                return Err(OutputError::DeviceUnavailable);
            }
            self.opened.push(device_id.to_string());
            if let Some(alt) = self.refuse_rate_with {
                format.sample_rate = alt.sample_rate;
            }
            self.engine = Some(OutputEngine::new(format, 0.05, 0.5));
            Ok(format)
        }

        fn start(&mut self) -> Result<(), OutputError> {
            self.starts += 1;
            self.engine.as_mut().expect("engine").started();
            Ok(())
        }

        fn stop(&mut self) {
            if let Some(engine) = &mut self.engine {
                engine.stop_requested();
                engine.stream_finished();
                engine.stopped();
            }
        }

        fn close(&mut self) {
            self.closes += 1;
            self.stop();
            self.engine = None;
        }

        fn format(&self) -> OutputFormat {
            self.engine.as_ref().map_or(
                OutputFormat {
                    sample_rate: 0,
                    channels: 0,
                },
                OutputEngine::format,
            )
        }

        fn write(&mut self, s: &[f32]) -> usize {
            self.engine.as_mut().map_or(0, |e| e.write(s))
        }

        fn status(&self) -> OutputStatus {
            self.engine
                .as_ref()
                .map_or_else(OutputStatus::default, OutputEngine::status)
        }

        fn clock(&self) -> ClockEstimate {
            let now = self.now();
            self.engine
                .as_ref()
                .map_or_else(ClockEstimate::default, |e| e.clock(now))
        }
    }

    fn stereo_ramp(rate: i32, frames: i64) -> Arc<DisplayAudio> {
        let audio = DisplayAudio::new(rate, frames, None);
        let mut data = vec![0i16; frames as usize * 2];
        for i in 0..frames {
            let v = (i % 30_000) as i16;
            data[i as usize * 2] = v;
            data[i as usize * 2 + 1] = -v;
        }
        assert!(audio.append_frames(&data, frames, 2));
        audio.finish();
        Arc::new(audio)
    }

    fn mono_audio(rate: i32, samples: &[i16]) -> Arc<DisplayAudio> {
        let audio = DisplayAudio::new(rate, samples.len() as i64, None);
        assert!(audio.append_frames(samples, samples.len() as i64, 1));
        audio.finish();
        Arc::new(audio)
    }

    fn bursts(frames: i64, onsets: &[i64]) -> Vec<i16> {
        let mut s = vec![0i16; frames as usize];
        for &x in onsets {
            let end = frames.min(x + 1200);
            for i in x..end {
                let v = 16000.0
                    * (2.0 * PI * 700.0 * (i as f64) / 48000.0).sin()
                    * (-((i - x) as f64) / 600.0).exp();
                s[i as usize] = v as i16;
            }
        }
        s
    }

    fn first_loud(rendered: &[f32], from: i64) -> i64 {
        let start = from.max(0) as usize;
        for (idx, &v) in rendered.iter().enumerate().skip(start) {
            if v.abs() > 0.05 {
                return idx as i64;
            }
        }
        -1
    }

    fn crossing_hz(rendered: &[f32], from: usize, count: usize, rate: i32) -> f64 {
        let mut ups = Vec::new();
        let end = (from + count).min(rendered.len());
        for i in (from + 1)..end {
            if rendered[i - 1] < 0.0 && rendered[i] >= 0.0 {
                ups.push(
                    (i - 1) as f64
                        + f64::from(rendered[i - 1]) / f64::from(rendered[i - 1] - rendered[i]),
                );
            }
        }
        if ups.len() < 2 {
            return 0.0;
        }
        (ups.len() - 1) as f64 * f64::from(rate) / (ups.last().unwrap() - ups.first().unwrap())
    }

    struct BoxFixture {
        device: Arc<Mutex<ManualDevice>>,
        audio: Arc<Mutex<Option<Arc<DisplayAudio>>>>,
        player: AudioBoxPlayer,
        failures: Arc<Mutex<Vec<AudioPlayerFailure>>>,
    }

    impl BoxFixture {
        fn new() -> Self {
            let device = Arc::new(Mutex::new(ManualDevice::new()));
            let audio = Arc::new(Mutex::new(Some(stereo_ramp(48_000, 48_000 * 10))));
            let failures = Arc::new(Mutex::new(Vec::new()));

            let audio_ref = Arc::clone(&audio);
            let player = AudioBoxPlayer::new(SharedOutput(Arc::clone(&device)), move || {
                audio_ref.lock().unwrap().clone()
            });
            player.set_pumping(Pumping::Manual);
            let dev_clock = Arc::clone(&device);
            player.set_clock(move || dev_clock.lock().unwrap().now());
            let fail_ref = Arc::clone(&failures);
            player.set_on_failed(move |f| fail_ref.lock().unwrap().push(f));
            Self {
                device,
                audio,
                player,
                failures,
            }
        }

        fn run(&self, buffers: usize) {
            for _ in 0..buffers {
                self.device.lock().unwrap().render(256);
                self.player.pump();
            }
        }
    }

    // parity: BoxPlayer.PlaysTheRangeThenSilence
    #[test]
    fn plays_the_range_then_silence() {
        let f = BoxFixture::new();
        f.player.play(1000, 4800);
        assert!(f.player.playing());
        assert_eq!(f.device.lock().unwrap().opens, 1);
        assert_eq!(
            f.player.output_format(),
            OutputFormat {
                sample_rate: 48_000,
                channels: 2
            }
        );
        assert_eq!(f.device.lock().unwrap().starts, 1);
        f.run(24);
        let d = f.device.lock().unwrap();
        assert!(d.rendered.len() >= 6144 * 2);
        for i in 0..4800usize {
            assert!((d.rendered[2 * i] - (1000 + i) as f32 / 32768.0).abs() < 1e-6);
            assert!((d.rendered[2 * i + 1] - -((1000 + i) as f32) / 32768.0).abs() < 1e-6);
        }
        for &v in &d.rendered[9600..] {
            assert_eq!(v, 0.0);
        }
        assert_eq!(d.status().underruns, 0);
        drop(d);
        assert!(f.player.playing());
        f.player.play(0, 4800);
        assert_eq!(f.device.lock().unwrap().opens, 1);
    }

    // parity: BoxPlayer.AppliesTheVolume
    #[test]
    fn applies_the_volume() {
        let f = BoxFixture::new();
        f.player.set_volume(1.5);
        f.player.play(1001, 4800);
        f.run(1);
        let d = f.device.lock().unwrap();
        assert!((d.rendered[0] - 1502.0 / 32768.0).abs() < 1e-6);
        assert!((d.rendered[1] - -1501.0 / 32768.0).abs() < 1e-6);
    }

    // parity: BoxPlayer.PlayMonoSendsTheAverageToEveryChannel
    #[test]
    fn play_mono_sends_the_average_to_every_channel() {
        let f = BoxFixture::new();
        let a = DisplayAudio::new(48_000, 48_000, None);
        let mut data = vec![0i16; 48_000 * 2];
        for i in (0..data.len()).step_by(2) {
            data[i] = 1000;
            data[i + 1] = 3001;
        }
        assert!(a.append_frames(&data, 48_000, 2));
        a.finish();
        *f.audio.lock().unwrap() = Some(Arc::new(a));
        assert!(!f.player.mono());
        f.player.set_mono(true);
        assert!(f.player.mono());
        f.player.play(0, 4800);
        assert_eq!(
            f.player.output_format(),
            OutputFormat {
                sample_rate: 48_000,
                channels: 2
            }
        );
        f.run(1);
        let d = f.device.lock().unwrap();
        assert!(d.rendered.len() >= 2);
        assert!((d.rendered[0] - 2000.5 / 32768.0).abs() < 1e-6);
        assert!((d.rendered[1] - 2000.5 / 32768.0).abs() < 1e-6);
    }

    // parity: BoxPlayer.PositionFollowsTheOutputClock
    #[test]
    fn position_follows_the_output_clock() {
        let f = BoxFixture::new();
        f.player.play(48_000, 48_000);
        assert_eq!(f.player.position(), 48_000);
        assert_eq!(f.player.start_position(), 48_000);
        assert_eq!(f.player.end_position(), 96_000);
        f.run(20);
        assert!((f.player.position() - (48_000 + 2720)).abs() <= 1);
        f.device.lock().unwrap().now_offset = 0.030;
        assert!((f.player.position() - (48_000 + 2720 + 1440)).abs() <= 1);
        f.device.lock().unwrap().now_offset = 0.1;
        assert_eq!(f.player.position(), 48_000 + 5120);
        f.device.lock().unwrap().now_offset = 1.0;
        assert_eq!(f.player.position(), 48_000);
        {
            let mut d = f.device.lock().unwrap();
            d.now_offset = 0.0;
            d.stream = 0.0;
        }
        assert_eq!(f.player.position(), 48_000);
        f.player.stop();
        assert!(!f.player.playing());
        assert_eq!(f.player.position(), 0);
    }

    // parity: BoxPlayer.PositionPassesTheEndIntoTheSilence
    #[test]
    fn position_passes_the_end_into_the_silence() {
        let f = BoxFixture::new();
        f.player.play(0, 4800);
        f.run(80);
        f.device.lock().unwrap().now_offset = 0.05;
        assert!((f.player.position() - 20_480).abs() <= 1);
        assert!(f.player.position() > f.player.end_position() + 8192);
        assert!(f.player.playing());
    }

    // parity: BoxPlayer.ShortRangeStopsItself
    #[test]
    fn short_range_stops_itself() {
        let f = BoxFixture::new();
        f.player.play(0, 4799);
        f.run(18);
        assert!(f.player.playing());
        f.run(1);
        assert!(!f.player.playing());
        assert_eq!(f.player.position(), 0);

        f.player.play(0, 4800);
        f.run(40);
        assert!(f.player.playing());
        f.player.play(100, 0);
        f.run(40);
        assert!(f.player.playing());
    }

    // parity: BoxPlayer.SetEndPosition
    #[test]
    fn set_end_position() {
        let f = BoxFixture::new();
        f.player.play(0, 48_000 * 5);
        f.run(2);
        assert!(f.player.next_frame() > 2048);
        f.player.set_end_position(400_000);
        assert!(f.player.playing());
        assert_eq!(f.player.end_position(), 400_000);
        f.player.set_end_position(1000);
        assert!(!f.player.playing());
    }

    // parity: BoxPlayer.ResamplesToTheDeviceRate
    #[test]
    fn resamples_to_the_device_rate() {
        let f = BoxFixture::new();
        *f.audio.lock().unwrap() = Some(stereo_ramp(24_000, 24_000 * 10));
        f.device.lock().unwrap().refuse_rate_with = Some(OutputFormat {
            sample_rate: 48_000,
            channels: 2,
        });
        f.player.play(100, 2400);
        assert_eq!(
            f.player.source_format(),
            OutputFormat {
                sample_rate: 24_000,
                channels: 2
            }
        );
        assert_eq!(
            f.player.output_format(),
            OutputFormat {
                sample_rate: 48_000,
                channels: 2
            }
        );
        f.run(10);
        {
            let d = f.device.lock().unwrap();
            for k in 0..400usize {
                let expected = (100.0 + k as f64 * 0.5) / 32768.0;
                assert!((f64::from(d.rendered[2 * k]) - expected).abs() < 1e-7);
            }
        }
        f.device.lock().unwrap().now_offset = 0.05;
        assert!((f.player.position() - (100 + 1280)).abs() <= 1);
    }

    // parity: BoxPlayer.MonoAudio
    #[test]
    fn mono_audio_reopens_on_channel_change() {
        let f = BoxFixture::new();
        let a = DisplayAudio::new(44_100, 44_100, None);
        let data = vec![1000i16; 44_100];
        assert!(a.append_frames(&data, 44_100, 1));
        *f.audio.lock().unwrap() = Some(Arc::new(a));
        f.player.play(0, 44_100);
        assert_eq!(
            f.player.output_format(),
            OutputFormat {
                sample_rate: 44_100,
                channels: 1
            }
        );
        f.run(1);
        {
            let d = f.device.lock().unwrap();
            assert_eq!(d.rendered.len(), 256);
            assert!((d.rendered[0] - 1000.0 / 32768.0).abs() < 1e-6);
        }
        *f.audio.lock().unwrap() = Some(stereo_ramp(48_000, 48_000));
        f.player.play(0, 4800);
        let d = f.device.lock().unwrap();
        assert_eq!(d.opens, 2);
        assert_eq!(d.closes, 1);
    }

    // parity: BoxPlayer.FailuresAreLogged
    #[test]
    fn failures_are_logged() {
        let f = BoxFixture::new();
        f.device.lock().unwrap().refuse_open = true;
        f.player.play(0, 4800);
        assert!(!f.player.playing());
        assert_eq!(
            *f.failures.lock().unwrap(),
            vec![AudioPlayerFailure::OpenFailed]
        );
        f.device.lock().unwrap().refuse_open = false;
        f.player.play(0, 48_000);
        assert!(f.player.playing());
        assert_eq!(f.device.lock().unwrap().opens, 2);
        f.player.set_recovery(2, 1);
        {
            let mut d = f.device.lock().unwrap();
            d.refuse_open = true;
            d.lose_device();
            d.render(256);
        }
        f.player.pump();
        let start = Instant::now();
        while f.failures.lock().unwrap().len() < 2 && start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(2));
            f.player.pump();
        }
        assert!(!f.player.playing());
        assert_eq!(
            f.failures.lock().unwrap().last().copied(),
            Some(AudioPlayerFailure::PlaybackFailed)
        );
        assert_eq!(f.device.lock().unwrap().opens, 4);
        f.device.lock().unwrap().refuse_open = false;
        f.player.play(0, 48_000);
        assert!(f.player.playing());
        assert_eq!(f.device.lock().unwrap().opens, 5);
        *f.audio.lock().unwrap() = None;
        f.player.stop();
        f.player.play(0, 100);
        assert!(!f.player.playing());
    }

    // parity: BoxPlayer.SimulatedOutputRunsInRealTime
    #[test]
    fn simulated_output_runs_in_real_time() {
        let audio = stereo_ramp(48_000, 48_000 * 10);
        let output = Arc::new(Mutex::new(SimulatedOutput::new()));
        let a = Arc::clone(&audio);
        let simulated = AudioBoxPlayer::new(SharedOutput(Arc::clone(&output)), move || {
            Some(Arc::clone(&a))
        });
        simulated.play(48_000, 48_000);
        thread::sleep(Duration::from_millis(300));
        let pos = simulated.position();
        assert!(pos > 48_000 + (48_000.0 * 0.15) as i64, "pos={pos}");
        assert!(pos < 48_000 + (48_000.0 * 0.45) as i64, "pos={pos}");
        simulated.stop();
        let st = output.lock().unwrap().status();
        assert_eq!(st.underruns, 0);
        assert!(!st.running);
    }

    // parity: BoxPlayer.TheFillThreadFeedsTheOutputWhileTheOwnerIsBusy
    #[test]
    fn the_fill_thread_feeds_the_output_while_the_owner_is_busy() {
        let audio = stereo_ramp(48_000, 48_000 * 10);
        let output = Arc::new(Mutex::new(SimulatedOutput::new()));
        let a = Arc::clone(&audio);
        let threaded = AudioBoxPlayer::new(SharedOutput(Arc::clone(&output)), move || {
            Some(Arc::clone(&a))
        });
        threaded.play(0, 48_000 * 3);
        thread::sleep(Duration::from_millis(700));
        let pos = threaded.position();
        assert!(pos > (48_000.0 * 0.55) as i64, "pos={pos}");
        assert!(pos < 48_000, "pos={pos}");
        assert!(threaded.next_frame() > pos);
        threaded.stop();
        assert_eq!(output.lock().unwrap().status().underruns, 0);
        threaded.play(0, 2400);
        let start = Instant::now();
        while threaded.playing() && start.elapsed() < Duration::from_secs(2) {
            thread::sleep(Duration::from_millis(5));
        }
        assert!(!threaded.playing());
    }

    // parity: BoxPlayer.ThePlayedAudioIsHeldUntilTheStop
    #[test]
    fn the_played_audio_is_held_until_the_stop() {
        let device = Arc::new(Mutex::new(ManualDevice::new()));
        let shared = stereo_ramp(48_000, 48_000);
        let watch = Arc::downgrade(&shared);
        let slot = Arc::new(Mutex::new(Some(shared)));
        let slot_ref = Arc::clone(&slot);
        let held = AudioBoxPlayer::new(SharedOutput(Arc::clone(&device)), move || {
            slot_ref.lock().unwrap().clone()
        });
        held.set_pumping(Pumping::Manual);
        held.play(0, 48_000);
        *slot.lock().unwrap() = None;
        assert!(watch.upgrade().is_some());
        device.lock().unwrap().render(256);
        held.pump();
        held.stop();
        assert!(watch.upgrade().is_none());
    }

    // parity: BoxPlayer.ADefaultChangeWhileIdleReopensAtTheNextPlay
    #[test]
    fn a_default_change_while_idle_reopens_at_the_next_play() {
        let f = BoxFixture::new();
        f.player.play(0, 4800);
        f.run(4);
        f.player.stop();
        assert_eq!(f.device.lock().unwrap().opens, 1);
        assert_eq!(f.device.lock().unwrap().rescans, 0);
        f.player.switch_output();
        assert_eq!(f.device.lock().unwrap().closes, 1);
        assert!(!f.player.playing());
        f.player.play(0, 4800);
        {
            let d = f.device.lock().unwrap();
            assert_eq!(d.rescans, 1);
            assert_eq!(d.opens, 2);
            assert_eq!(d.opened.last().map(String::as_str), Some(""));
        }
        f.run(4);
        {
            let d = f.device.lock().unwrap();
            let idx = d.rendered.len() - 1024 * 2 + 2;
            assert!((d.rendered[idx] - 1.0 / 32768.0).abs() < 1e-6);
        }
        f.player.play(0, 4800);
        let d = f.device.lock().unwrap();
        assert_eq!(d.opens, 2);
        assert_eq!(d.rescans, 1);
    }

    // parity: BoxPlayer.ADefaultChangeWhilePlayingGoesOnFromThePosition
    #[test]
    fn a_default_change_while_playing_goes_on_from_the_position() {
        let f = BoxFixture::new();
        f.player.play(48_000, 48_000 * 5);
        f.run(40);
        let heard = f.player.position();
        assert!((heard - (48_000 + 10_240 - 2400)).abs() <= 1);
        let before = f.device.lock().unwrap().rendered.len();
        f.player.switch_output();
        assert!(f.player.playing());
        {
            let d = f.device.lock().unwrap();
            assert_eq!(d.rescans, 1);
            assert_eq!(d.opens, 2);
            assert_eq!(d.closes, 1);
            assert_eq!(d.starts, 2);
        }
        assert_eq!(f.player.position(), heard);
        assert_eq!(f.player.start_position(), 48_000);
        assert_eq!(f.player.end_position(), 48_000 * 6);
        f.run(8);
        {
            let d = f.device.lock().unwrap();
            assert!(d.rendered.len() >= before + 2048 * 2);
            for i in 0..2048usize {
                let expected = ((heard + i as i64) % 30_000) as f32 / 32768.0;
                assert!((d.rendered[before + 2 * i] - expected).abs() < 1e-6);
            }
        }
        f.device.lock().unwrap().now_offset = 0.05;
        assert!((f.player.position() - (heard + 2048)).abs() <= 1);
        assert_eq!(f.device.lock().unwrap().status().underruns, 0);
        assert!(f.failures.lock().unwrap().is_empty());
    }

    // parity: BoxPlayer.LosingTheDeviceInUseGoesOnOnTheDefault
    #[test]
    fn losing_the_device_in_use_goes_on_on_the_default() {
        let f = BoxFixture::new();
        f.player.play(0, 48_000 * 5);
        f.run(40);
        {
            let mut d = f.device.lock().unwrap();
            d.lose_device();
            d.render(256);
        }
        f.player.pump();
        assert!(f.player.playing());
        f.player.pump();
        assert!(f.player.playing());
        {
            let d = f.device.lock().unwrap();
            assert_eq!(d.opens, 2);
            assert_eq!(d.rescans, 1);
        }
        assert!(f.failures.lock().unwrap().is_empty());
        let resumed = f.player.position();
        assert!(resumed >= 10_240 - 2400);
        assert!(resumed <= 10_240);
        let before = f.device.lock().unwrap().rendered.len();
        f.run(4);
        assert!(
            (f.device.lock().unwrap().rendered[before] - (resumed % 30_000) as f32 / 32768.0).abs()
                < 1e-6
        );
        assert!(f.failures.lock().unwrap().is_empty());
    }

    // parity: BoxPlayer.ALostDeviceWaitsForTheNextOne
    #[test]
    fn a_lost_device_waits_for_the_next_one() {
        let f = BoxFixture::new();
        f.player.set_recovery(100, 1000);
        f.player.play(0, 48_000 * 5);
        f.run(40);
        {
            let mut d = f.device.lock().unwrap();
            d.refuse_open = true;
            d.lose_device();
            d.render(256);
        }
        f.player.pump();
        f.player.pump();
        assert!(f.player.playing());
        let waiting = f.player.position();
        assert!(waiting > 0);
        f.device.lock().unwrap().refuse_open = false;
        f.player.switch_output();
        assert!(f.player.playing());
        assert_eq!(f.player.position(), waiting);
        let before = f.device.lock().unwrap().rendered.len();
        f.run(4);
        assert!(
            (f.device.lock().unwrap().rendered[before] - (waiting % 30_000) as f32 / 32768.0).abs()
                < 1e-6
        );
        assert!(f.failures.lock().unwrap().is_empty());
    }

    // parity: BoxPlayer.AChosenDeviceOpensByNameElseTheDefault
    #[test]
    fn a_chosen_device_opens_by_name_else_the_default() {
        let f = BoxFixture::new();
        f.device.lock().unwrap().list = vec![
            OutputDevice {
                id: "Windows DirectSound/3/Speakers (Razer BlackShark V2 X USB)".into(),
                name: "Speakers (Razer BlackShark V2 X USB)".into(),
                host_api: "Windows DirectSound".into(),
                is_default: false,
                max_channels: 2,
                default_sample_rate: 48_000.0,
            },
            OutputDevice {
                id: "Windows WASAPI/7/22E1W (NVIDIA High Definition Audio)".into(),
                name: "22E1W (NVIDIA High Definition Audio)".into(),
                host_api: "Windows WASAPI".into(),
                is_default: true,
                max_channels: 2,
                default_sample_rate: 48_000.0,
            },
            OutputDevice {
                id: "Windows WASAPI/8/Speakers (Razer BlackShark V2 X USB)".into(),
                name: "Speakers (Razer BlackShark V2 X USB)".into(),
                host_api: "Windows WASAPI".into(),
                is_default: false,
                max_channels: 2,
                default_sample_rate: 48_000.0,
            },
        ];
        f.player
            .set_output_device("Realtek Digital Output (Realtek(R) Audio)");
        f.player.play(0, 4800);
        assert!(f.player.playing());
        assert_eq!(
            f.device.lock().unwrap().opened.last().map(String::as_str),
            Some("")
        );
        assert!(f.failures.lock().unwrap().is_empty());
        f.player.stop();
        f.player
            .set_output_device("Speakers (Razer BlackShark V2 X USB)");
        f.player.switch_output();
        f.player.play(0, 48_000);
        assert_eq!(
            f.device.lock().unwrap().opened.last().map(String::as_str),
            Some("Windows WASAPI/8/Speakers (Razer BlackShark V2 X USB)")
        );
        f.run(4);
        f.device.lock().unwrap().list.pop();
        f.player.switch_output();
        assert!(f.player.playing());
        assert_eq!(
            f.device.lock().unwrap().opened.last().map(String::as_str),
            Some("")
        );
        {
            let mut d = f.device.lock().unwrap();
            d.list.push(OutputDevice {
                id: "Windows WASAPI/9/Speakers (Razer BlackShark V2 X USB)".into(),
                name: "Speakers (Razer BlackShark V2 X USB)".into(),
                host_api: "Windows WASAPI".into(),
                is_default: false,
                max_channels: 2,
                default_sample_rate: 48_000.0,
            });
            d.refuse_ids = vec!["Windows WASAPI/9/Speakers (Razer BlackShark V2 X USB)".into()];
        }
        f.player.switch_output();
        assert!(f.player.playing());
        assert_eq!(
            f.device.lock().unwrap().opened.last().map(String::as_str),
            Some("")
        );
        f.device.lock().unwrap().refuse_ids.clear();
        f.player.set_output_device("");
        f.player.switch_output();
        assert_eq!(
            f.device.lock().unwrap().opened.last().map(String::as_str),
            Some("")
        );
        assert!(f.failures.lock().unwrap().is_empty());
    }

    // parity: BoxPlayer.TheFillThreadRecoversALostDevice
    #[test]
    fn the_fill_thread_recovers_a_lost_device() {
        let audio = stereo_ramp(48_000, 48_000 * 10);
        let output = Arc::new(Mutex::new(SimulatedOutput::new()));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let a = Arc::clone(&audio);
        let threaded = AudioBoxPlayer::new(SharedOutput(Arc::clone(&output)), move || {
            Some(Arc::clone(&a))
        });
        let fail_ref = Arc::clone(&failures);
        threaded.set_on_failed(move |f| fail_ref.lock().unwrap().push(f));
        threaded.play(0, 48_000 * 3);
        thread::sleep(Duration::from_millis(200));
        output.lock().unwrap().simulate_device_loss();
        thread::sleep(Duration::from_millis(300));
        assert!(threaded.playing());
        let st = output.lock().unwrap().status();
        assert!(st.running);
        assert!(!st.device_lost);
        assert!(threaded.position() > (48_000.0 * 0.15) as i64);
        threaded.stop();
        assert!(failures.lock().unwrap().is_empty());
    }

    // parity: BoxPlayer.SpeedIsClampedAndOneLeavesTheFramesAlone
    #[test]
    fn speed_is_clamped_and_one_leaves_the_frames_alone() {
        let f = BoxFixture::new();
        assert_eq!(f.player.speed(), 1.0);
        f.player.set_speed(0.1);
        assert_eq!(f.player.speed(), 0.25);
        f.player.set_speed(2.0);
        assert_eq!(f.player.speed(), 1.0);
        f.player.play(1000, 4800);
        f.run(4);
        let d = f.device.lock().unwrap();
        for i in 0..1024usize {
            assert!((d.rendered[2 * i] - (1000 + i) as f32 / 32768.0).abs() < 1e-6);
        }
    }

    // parity: BoxPlayer.SlowedPlaybackKeepsThePitch
    #[test]
    fn slowed_playback_keeps_the_pitch() {
        let f = BoxFixture::new();
        let mut tone = vec![0i16; 48_000 * 2];
        for (i, sample) in tone.iter_mut().enumerate() {
            *sample = (12000.0 * (2.0 * PI * 440.0 * (i as f64) / 48_000.0).sin()) as i16;
        }
        for speed in [0.25, 1.0 / 3.0, 0.5, 0.75] {
            *f.audio.lock().unwrap() = Some(mono_audio(48_000, &tone));
            f.device.lock().unwrap().rendered.clear();
            f.player.set_speed(speed);
            f.player.play(0, 48_000);
            f.run((48_000.0 / speed / 256.0) as usize + 60);
            let d = f.device.lock().unwrap();
            let loud = d.rendered.iter().filter(|&&v| v.abs() > 0.01).count() as f64;
            assert!(
                (loud / 48_000.0 - 1.0 / speed).abs() <= 0.06 / speed,
                "speed={speed} loud={}",
                loud / 48_000.0
            );
            let hz = crossing_hz(&d.rendered, 9600, 24_000, 48_000);
            assert!((hz - 440.0).abs() <= 4.4, "speed={speed} hz={hz}");
            drop(d);
            f.player.stop();
        }
    }

    // parity: BoxPlayer.SlowedPositionFindsTheSoundsInTheAudio
    #[test]
    fn slowed_position_finds_the_sounds_in_the_audio() {
        let f = BoxFixture::new();
        let mut onsets = Vec::new();
        for k in 0..8i64 {
            onsets.push(24_000 + k * 23_000 + (k * 7919) % 5000);
        }
        let samples = bursts(48_000 * 5, &onsets);
        for speed in [0.25, 1.0 / 3.0, 0.5, 0.75] {
            *f.audio.lock().unwrap() = Some(mono_audio(48_000, &samples));
            f.player.set_speed(speed);
            f.device.lock().unwrap().rendered.clear();
            f.player.play(0, 48_000 * 5);
            f.run((*onsets.last().unwrap() as f64 / speed / 256.0) as usize + 40);
            f.player.stop();
            let heard: Vec<i64> = {
                let d = f.device.lock().unwrap();
                onsets
                    .iter()
                    .map(|&x| first_loud(&d.rendered, ((x - 4800) as f64 / speed) as i64))
                    .collect()
            };
            f.device.lock().unwrap().rendered.clear();
            let start = f.device.lock().unwrap().stream;
            f.player.play(0, 48_000 * 5);
            let mut k = 0usize;
            while k < onsets.len() {
                f.device.lock().unwrap().render(256);
                f.player.pump();
                let taken = ((f.device.lock().unwrap().stream - start) * 48_000.0).round() as i64;
                while k < onsets.len() && taken - 2400 >= heard[k] {
                    f.device.lock().unwrap().now_offset =
                        (heard[k] - (taken - 2400)) as f64 / 48_000.0;
                    let pos = f.player.position();
                    assert!(
                        (pos - onsets[k]).abs() <= 240,
                        "speed={speed} burst={k} pos={pos} expected={}",
                        onsets[k]
                    );
                    f.device.lock().unwrap().now_offset = 0.0;
                    k += 1;
                }
            }
            f.player.stop();
        }
    }

    // parity: BoxPlayer.ASpeedChangeGoesOnFromTheFrameBeingHeard
    #[test]
    fn a_speed_change_goes_on_from_the_frame_being_heard() {
        let f = BoxFixture::new();
        f.player.play(0, 48_000 * 5);
        f.run(40);
        assert!((f.player.position() - 7840).abs() <= 1);
        f.player.set_speed(0.5);
        assert!(f.player.playing());
        assert!((f.player.position() - 7840).abs() <= 1);
        f.run(80);
        let expected = 7840.0 + 9040.0 + AudioBoxPlayer::stretch_lead_ms(0.5) * 48.0;
        assert!((f.player.position() as f64 - expected).abs() <= 2.0);
        f.player.set_speed(1.0);
        f.run(40);
        assert!(f.player.position() > 7840 + 9040);
    }

    // parity: BoxPlayer.AClipPlaysAtSpeedOne
    #[test]
    fn a_clip_plays_at_speed_one() {
        let f = BoxFixture::new();
        f.player.set_speed(0.5);
        let clip = stereo_ramp(48_000, 4800);
        assert!(f.player.play_clip(Some(clip)));
        f.run(4);
        {
            let d = f.device.lock().unwrap();
            for i in 0..1024usize {
                assert!((d.rendered[2 * i] - i as f32 / 32768.0).abs() < 1e-6);
            }
        }
        assert_eq!(f.player.end_position(), 4800);
        assert!(!f.player.play_clip(None));
        f.device.lock().unwrap().rendered.clear();
        f.player.play(1000, 48_000);
        f.run(40);
        assert_eq!(f.player.speed(), 0.5);
        let d = f.device.lock().unwrap();
        assert!(d.rendered.iter().any(|&v| v != 0.0));
        assert!((d.rendered[2 * 5000] - (1000 + 5000) as f32 / 32768.0).abs() > 1e-6);
    }

    // parity: BoxPlayer.PlayingClipNamesTheClipThatPlays
    #[test]
    fn playing_clip_names_the_clip_that_plays() {
        let f = BoxFixture::new();
        let clip = stereo_ramp(48_000, 9600);
        assert!(f.player.play_clip(Some(Arc::clone(&clip))));
        assert!(f.player.playing_clip(&clip));
        f.run(40);
        assert!(f.player.playing());
        assert!(f.player.playing_clip(&clip));
        f.player.play(0, 48_000);
        assert!(!f.player.playing_clip(&clip));
        f.player.stop();
        assert!(!f.player.playing_clip(&clip));
    }

    struct TappedOutput<O> {
        inner: O,
        format: OutputFormat,
        taken: Vec<f32>,
        full: bool,
    }

    impl<O: AudioOutputPort> TappedOutput<O> {
        fn new(inner: O) -> Self {
            Self {
                inner,
                format: OutputFormat {
                    sample_rate: 48_000,
                    channels: 1,
                },
                taken: Vec::new(),
                full: false,
            }
        }

        fn taken_mono(&self) -> Vec<f32> {
            let ch = self.format.channels.max(1) as usize;
            self.taken.iter().step_by(ch).copied().collect()
        }
    }

    impl<O: AudioOutputPort> AudioOutputPort for TappedOutput<O> {
        fn devices(&mut self) -> Vec<OutputDevice> {
            self.inner.devices()
        }

        fn open(
            &mut self,
            device_id: &str,
            format: OutputFormat,
        ) -> Result<OutputFormat, OutputError> {
            let opened = self.inner.open(device_id, format)?;
            self.format = opened;
            Ok(opened)
        }

        fn start(&mut self) -> Result<(), OutputError> {
            self.inner.start()
        }

        fn stop(&mut self) {
            self.inner.stop();
        }

        fn close(&mut self) {
            self.inner.close();
        }

        fn format(&self) -> OutputFormat {
            self.inner.format()
        }

        fn write(&mut self, interleaved: &[f32]) -> usize {
            let taken = self.inner.write(interleaved);
            let cap = (3 * self.format.sample_rate * self.format.channels).max(0) as usize;
            let room = cap.saturating_sub(self.taken.len());
            let kept = taken.min(room);
            self.taken.extend_from_slice(&interleaved[..kept]);
            if kept == room {
                self.full = true;
            }
            taken
        }

        fn status(&self) -> OutputStatus {
            self.inner.status()
        }

        fn clock(&self) -> ClockEstimate {
            self.inner.clock()
        }
    }

    // parity: BoxPlayer.SlowedPlaybackThroughADevice
    #[test]
    fn slowed_playback_through_a_device() {
        let mut tone = vec![0i16; 48_000];
        for (i, sample) in tone.iter_mut().enumerate() {
            *sample = (3000.0 * (2.0 * PI * 440.0 * (i as f64) / 48_000.0).sin()) as i16;
        }
        let audio = mono_audio(48_000, &tone);
        let tapped = Arc::new(Mutex::new(TappedOutput::new(SimulatedOutput::new())));
        let failures = Arc::new(Mutex::new(Vec::new()));
        let a = Arc::clone(&audio);
        let player = AudioBoxPlayer::new(SharedOutput(Arc::clone(&tapped)), move || {
            Some(Arc::clone(&a))
        });
        let fail_ref = Arc::clone(&failures);
        player.set_on_failed(move |f| fail_ref.lock().unwrap().push(f));
        player.set_speed(0.5);
        player.play(0, 48_000);
        assert!(player.playing());
        let start = Instant::now();
        while player.playing()
            && !tapped.lock().unwrap().full
            && start.elapsed() < Duration::from_secs(6)
        {
            thread::sleep(Duration::from_millis(5));
        }
        player.stop();
        assert!(failures.lock().unwrap().is_empty());
        let t = tapped.lock().unwrap();
        let fmt = t.format;
        let taken = t.taken_mono();
        let first = taken.iter().position(|&v| v.abs() > 0.005);
        let last = taken.iter().rposition(|&v| v.abs() > 0.005);
        let loud = match (first, last) {
            (Some(a), Some(b)) if b >= a => (b - a + 1) as f64,
            _ => 0.0,
        };
        let hz = crossing_hz(
            &taken,
            (fmt.sample_rate / 5) as usize,
            fmt.sample_rate as usize,
            fmt.sample_rate,
        );
        assert!(
            (loud / f64::from(fmt.sample_rate) - 2.0).abs() <= 0.12,
            "loud_s={}",
            loud / f64::from(fmt.sample_rate)
        );
        assert!((hz - 440.0).abs() <= 4.4, "hz={hz}");
    }

    #[test]
    fn non_finite_speed_and_zero_sample_rate_do_not_hang() {
        let audio = mono_audio(48_000, &vec![1000i16; 4800]);
        let device = Arc::new(Mutex::new(ManualDevice::new()));
        let a = Arc::clone(&audio);
        let player = AudioBoxPlayer::new(SharedOutput(Arc::clone(&device)), move || {
            Some(Arc::clone(&a))
        });
        player.set_pumping(Pumping::Manual);

        player.set_speed(0.5);
        assert_eq!(player.speed(), 0.5);
        for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
            player.set_speed(bad);
            assert_eq!(player.speed(), 1.0);
            assert_eq!(AudioBoxPlayer::stretch_lead_ms(bad), 0.0);
        }

        let mut stretcher = WsolaStretcher::new(48_000, 2, f64::NAN);
        let mut out = Vec::new();
        stretcher.process(&vec![0.25f32; 8192 * 2], &mut out);
        assert!(!out.is_empty());

        struct ZeroRateOutput;
        impl AudioOutputPort for ZeroRateOutput {
            fn devices(&mut self) -> Vec<OutputDevice> {
                Vec::new()
            }
            fn open(
                &mut self,
                _device_id: &str,
                _format: OutputFormat,
            ) -> Result<OutputFormat, OutputError> {
                Ok(OutputFormat {
                    sample_rate: 0,
                    channels: 2,
                })
            }
            fn start(&mut self) -> Result<(), OutputError> {
                Ok(())
            }
            fn stop(&mut self) {}
            fn close(&mut self) {}
            fn format(&self) -> OutputFormat {
                OutputFormat {
                    sample_rate: 0,
                    channels: 2,
                }
            }
            fn write(&mut self, interleaved: &[f32]) -> usize {
                interleaved.len()
            }
            fn status(&self) -> OutputStatus {
                OutputStatus {
                    open: true,
                    ..OutputStatus::default()
                }
            }
            fn clock(&self) -> ClockEstimate {
                ClockEstimate::default()
            }
        }

        let a2 = Arc::clone(&audio);
        let zero_player = AudioBoxPlayer::new(ZeroRateOutput, move || Some(Arc::clone(&a2)));
        zero_player.set_pumping(Pumping::Manual);
        zero_player.play(0, 4800);
        zero_player.pump();
        {
            let mut s = zero_player.inner.lock.lock().unwrap();
            s.src_format.sample_rate = 0;
            s.out_format.sample_rate = 48_000;
        }
        zero_player.pump();
        zero_player.stop();
    }
}
