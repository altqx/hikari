use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
#[cfg(target_os = "linux")]
use cpal::{DeviceId, HostId};
use cpal::{Device, SampleFormat, Stream, StreamConfig};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use crate::ring::{AtomicClock, AudioRing, ClockEstimate};
use crate::signal::{CHANNELS, SyntheticAudio};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DeviceTarget {
    AlsaNull,
    DefaultReal,
}

#[derive(Debug, Clone)]
pub struct PlaybackStats {
    pub device_name: String,
    pub sample_rate: u32,
    pub channels: u16,
    pub resampled: bool,
    pub start_latency_ms: f64,
    pub callbacks: u64,
    pub underruns: u64,
    pub discontinuities: u64,
    pub stream_errors: u64,
    pub frames_consumed: u64,
    pub dac_latency_ms: f64,
}

struct SharedState {
    ring: AudioRing,
    clock: AtomicClock,
    playing: AtomicBool,
    stop: AtomicBool,
    seek_gen: AtomicU64,
    seek_frame: AtomicU64,
    stream_errors: AtomicU64,
    origin: Instant,
}

pub struct PlaybackEngine {
    shared: Arc<SharedState>,
    stream: Stream,
    feeder: Option<JoinHandle<()>>,
    pub device_name: String,
    pub output_rate: u32,
    pub output_channels: u16,
    pub resampled: bool,
    pub start_latency_ms: f64,
    source_rate: u32,
}

impl PlaybackEngine {
    pub fn open(
        audio: Arc<SyntheticAudio>,
        target: DeviceTarget,
        audible: bool,
    ) -> Result<Self> {
        let open_start = Instant::now();
        let (device, device_name) = select_device(target)?;
        let gain = match target {
            DeviceTarget::AlsaNull => 1.0,
            DeviceTarget::DefaultReal => {
                if audible {
                    0.2
                } else {
                    0.0
                }
            }
        };

        let (config, output_rate, output_channels) = choose_config(&device, audio.sample_rate)?;
        let resampled = output_rate != audio.sample_rate;
        let queue_samples = (output_rate as usize / 2) * usize::from(output_channels);

        let shared = Arc::new(SharedState {
            ring: AudioRing::new(queue_samples),
            clock: AtomicClock::new(),
            playing: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            seek_gen: AtomicU64::new(0),
            seek_frame: AtomicU64::new(0),
            stream_errors: AtomicU64::new(0),
            origin: Instant::now(),
        });

        let cb_shared = Arc::clone(&shared);
        let cb_channels = usize::from(output_channels);
        let cb_rate = f64::from(output_rate);
        let src_rate = f64::from(audio.sample_rate);
        let mut consumed: u64 = 0;
        let mut epoch: u64 = 1;
        let mut seen_seek_gen: u64 = 0;
        let mut start_frame_src: u64 = 0;
        let mut flowing = false;
        let mut prev_cb_ns: Option<u64> = None;
        let mut prev_frames: usize = 0;
        let mut last_ready_consumed: u64 = 0;
        let mut last_ready_mono_ns: u64 = 0;

        let err_shared = Arc::clone(&shared);
        let stream = device
            .build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    let mono_ns = cb_shared.origin.elapsed().as_nanos() as u64;
                    let ts = info.timestamp();
                    let cb_ns = ts.callback.as_nanos() as u64;
                    let pb_ns = ts.playback.as_nanos() as u64;

                    let cur_seek_gen = cb_shared.seek_gen.load(Ordering::Acquire);
                    if cur_seek_gen != seen_seek_gen {
                        seen_seek_gen = cur_seek_gen;
                        start_frame_src = cb_shared.seek_frame.load(Ordering::Acquire);
                        consumed = 0;
                        last_ready_consumed = 0;
                        flowing = false;
                        epoch = epoch.wrapping_add(1);
                    }

                    let frames = data.len() / cb_channels.max(1);
                    if !cb_shared.playing.load(Ordering::Acquire) {
                        data.fill(0.0);
                        flowing = false;
                        cb_shared.clock.bump_callback();
                        return;
                    }

                    let popped_samples = cb_shared.ring.pop(data);
                    let ready = popped_samples / cb_channels.max(1);
                    let mut epoch_break = false;

                    if let Some(prev) = prev_cb_ns {
                        let expected_ns = ((prev_frames as f64 / cb_rate) * 1e9) as u64;
                        let actual_ns = cb_ns.saturating_sub(prev);
                        let threshold_ns = expected_ns.saturating_mul(4).max(250_000_000);
                        if actual_ns > expected_ns.saturating_add(threshold_ns) {
                            cb_shared.clock.bump_discontinuity();
                            epoch_break = true;
                        }
                    }

                    if flowing && ready < frames {
                        cb_shared.clock.bump_underrun();
                        epoch_break = true;
                    }
                    if epoch_break {
                        epoch = epoch.wrapping_add(1);
                    }
                    flowing = frames > 0 && ready == frames;

                    let consumed_src = ((consumed as f64) * (src_rate / cb_rate)) as u64;
                    let ready_src = ((ready as f64) * (src_rate / cb_rate)) as u64;
                    if ready > 0 {
                        last_ready_consumed = consumed_src.saturating_add(ready_src);
                        last_ready_mono_ns = mono_ns;
                    }

                    cb_shared.clock.publish(&ClockEstimate {
                        valid: true,
                        epoch,
                        frames_consumed: consumed_src,
                        ready_frames: ready as u32,
                        buffer_frames: frames as u32,
                        callback_ns: cb_ns,
                        playback_ns: pb_ns,
                        monotonic_ns: mono_ns,
                        start_frame: start_frame_src,
                        last_ready_frames_consumed: last_ready_consumed,
                        last_ready_monotonic_ns: last_ready_mono_ns,
                    });

                    consumed = consumed.saturating_add(ready as u64);
                    prev_cb_ns = Some(cb_ns);
                    prev_frames = frames;
                    cb_shared.clock.bump_callback();
                },
                move |_err| {
                    err_shared.stream_errors.fetch_add(1, Ordering::Relaxed);
                },
                None,
            )
            .context("building cpal f32 output stream")?;

        let start_latency_ms = open_start.elapsed().as_secs_f64() * 1_000.0;

        let feeder_shared = Arc::clone(&shared);
        let source_rate = audio.sample_rate;
        let feeder = thread::Builder::new()
            .name("audio-feeder".into())
            .spawn(move || {
                run_feeder(
                    audio,
                    feeder_shared,
                    output_rate,
                    usize::from(output_channels),
                    gain,
                );
            })
            .context("spawning audio feeder thread")?;

        Ok(Self {
            shared,
            stream,
            feeder: Some(feeder),
            device_name,
            output_rate,
            output_channels,
            resampled,
            start_latency_ms,
            source_rate,
        })
    }

    pub fn play(&self, start_frame: u64) {
        self.seek(start_frame);
        self.shared.playing.store(true, Ordering::Release);
        let _ = self.stream.play();
    }

    pub fn pause(&self) {
        self.shared.playing.store(false, Ordering::Release);
        let _ = self.stream.pause();
    }

    pub fn is_playing(&self) -> bool {
        self.shared.playing.load(Ordering::Acquire)
    }

    pub fn seek(&self, frame: u64) {
        self.shared.seek_frame.store(frame, Ordering::Release);
        self.shared.seek_gen.fetch_add(1, Ordering::AcqRel);
        self.shared.ring.clear();
    }

    pub fn current_frame(&self) -> f64 {
        let snap = self.shared.clock.snapshot();
        if !snap.valid {
            return self.shared.seek_frame.load(Ordering::Acquire) as f64;
        }
        let now_ns = self.shared.origin.elapsed().as_nanos() as u64;
        snap.interpolated_frame(now_ns, f64::from(self.source_rate))
    }

    pub fn clock_snapshot(&self) -> (ClockEstimate, u64) {
        let snap = self.shared.clock.snapshot();
        let now_ns = self.shared.origin.elapsed().as_nanos() as u64;
        (snap, now_ns)
    }

    pub fn stats(&self) -> PlaybackStats {
        let snap = self.shared.clock.snapshot();
        PlaybackStats {
            device_name: self.device_name.clone(),
            sample_rate: self.output_rate,
            channels: self.output_channels,
            resampled: self.resampled,
            start_latency_ms: self.start_latency_ms,
            callbacks: self.shared.clock.callbacks(),
            underruns: self.shared.clock.underruns(),
            discontinuities: self.shared.clock.discontinuities(),
            stream_errors: self.shared.stream_errors.load(Ordering::Relaxed),
            frames_consumed: snap.frames_consumed,
            dac_latency_ms: snap.dac_latency_secs() * 1_000.0,
        }
    }
}

impl Drop for PlaybackEngine {
    fn drop(&mut self) {
        self.shared.playing.store(false, Ordering::Release);
        self.shared.stop.store(true, Ordering::Release);
        if let Some(handle) = self.feeder.take() {
            let _ = handle.join();
        }
    }
}

fn select_device(target: DeviceTarget) -> Result<(Device, String)> {
    match target {
        DeviceTarget::AlsaNull => {
            #[cfg(target_os = "linux")]
            {
                let host = cpal::host_from_id(HostId::Alsa)
                    .context("ALSA host unavailable in cpal")?;
                let id = DeviceId::new(HostId::Alsa, "null");
                let device = host
                    .device_by_id(&id)
                    .context("ALSA 'null' PCM not found; refusing to fall back to default device")?;
                Ok((device, "alsa:null".to_owned()))
            }
            #[cfg(not(target_os = "linux"))]
            {
                anyhow::bail!("ALSA 'null' PCM is Linux-only; pass --real-device on non-Linux hosts");
            }
        }
        DeviceTarget::DefaultReal => {
            let host = cpal::default_host();
            let device = host
                .default_output_device()
                .context("no default output audio device available")?;
            let name = device
                .description()
                .map(|d| d.name().to_owned())
                .unwrap_or_else(|_| "default".to_owned());
            Ok((device, name))
        }
    }
}

fn choose_config(device: &Device, preferred_rate: u32) -> Result<(StreamConfig, u32, u16)> {
    if let Ok(ranges) = device.supported_output_configs() {
        let mut best: Option<cpal::SupportedStreamConfig> = None;
        for range in ranges {
            if range.sample_format() != SampleFormat::F32 {
                continue;
            }
            if range.channels() != CHANNELS as u16 {
                continue;
            }
            if let Some(cfg) = range.try_with_sample_rate(preferred_rate) {
                let sc = cfg.config();
                return Ok((sc, preferred_rate, cfg.channels()));
            }
            if best.is_none() {
                best = Some(range.with_max_sample_rate());
            }
        }
        if let Some(cfg) = best {
            let rate = cfg.sample_rate();
            let ch = cfg.channels();
            return Ok((cfg.config(), rate, ch));
        }
    }

    let fallback = StreamConfig {
        channels: CHANNELS as u16,
        sample_rate: preferred_rate,
        buffer_size: cpal::BufferSize::Default,
    };
    Ok((fallback, preferred_rate, CHANNELS as u16))
}

fn run_feeder(
    audio: Arc<SyntheticAudio>,
    shared: Arc<SharedState>,
    output_rate: u32,
    output_channels: usize,
    gain: f32,
) {
    let mut pos_frame: usize = 0;
    let mut seen_seek_gen: u64 = 0;
    let chunk_frames: usize = 1024;
    let mut src_buf = vec![0.0f32; chunk_frames * CHANNELS];
    let mut out_buf = vec![0.0f32; chunk_frames * 4 * output_channels];

    let mut resampler = if output_rate != audio.sample_rate {
        Fft::<f32>::new(
            audio.sample_rate as usize,
            output_rate as usize,
            chunk_frames,
            CHANNELS,
            FixedSync::Input,
        )
        .ok()
    } else {
        None
    };

    while !shared.stop.load(Ordering::Acquire) {
        let cur_seek_gen = shared.seek_gen.load(Ordering::Acquire);
        if cur_seek_gen != seen_seek_gen {
            seen_seek_gen = cur_seek_gen;
            pos_frame = shared.seek_frame.load(Ordering::Acquire) as usize;
            if let Some(r) = resampler.as_mut() {
                r.reset();
            }
        }

        if !shared.playing.load(Ordering::Acquire) {
            thread::sleep(Duration::from_millis(5));
            continue;
        }

        let need_samples = chunk_frames * output_channels;
        if shared.ring.available_write() < need_samples {
            thread::sleep(Duration::from_millis(2));
            continue;
        }

        let req = resampler
            .as_ref()
            .map_or(chunk_frames, |r| r.input_frames_next());
        if src_buf.len() < req * CHANNELS {
            src_buf.resize(req * CHANNELS, 0.0);
        }
        src_buf[..req * CHANNELS].fill(0.0);
        let copied = audio.copy_interleaved_f32(pos_frame, &mut src_buf[..req * CHANNELS], gain);
        if copied == 0 {
            pos_frame = 0;
            continue;
        }
        pos_frame = (pos_frame + copied) % audio.frames.max(1);

        if let Some(r) = resampler.as_mut() {
            let max_out = r.output_frames_max();
            if out_buf.len() < max_out * CHANNELS {
                out_buf.resize(max_out * CHANNELS, 0.0);
            }
            if let Ok(in_view) = InterleavedSlice::new(&src_buf[..req * CHANNELS], CHANNELS, req)
                && let Ok(mut out_view) =
                    InterleavedSlice::new_mut(&mut out_buf[..max_out * CHANNELS], CHANNELS, max_out)
                && let Ok((_used_in, produced_out)) =
                    r.process_into_buffer(&in_view, &mut out_view, None)
            {
                let mut pushed = 0;
                let total = produced_out * CHANNELS;
                while pushed < total && !shared.stop.load(Ordering::Acquire) {
                    let n = shared.ring.push(&out_buf[pushed..total]);
                    if n == 0 {
                        thread::sleep(Duration::from_millis(1));
                    } else {
                        pushed += n;
                    }
                }
            }
        } else {
            let total = copied * CHANNELS;
            let mut pushed = 0;
            while pushed < total && !shared.stop.load(Ordering::Acquire) {
                let n = shared.ring.push(&src_buf[pushed..total]);
                if n == 0 {
                    thread::sleep(Duration::from_millis(1));
                } else {
                    pushed += n;
                }
            }
        }
    }
}

pub fn enumerate_devices_summary() -> Vec<String> {
    let mut out = Vec::new();
    for host_id in cpal::available_hosts() {
        if let Ok(host) = cpal::host_from_id(host_id)
            && let Ok(devs) = host.output_devices()
        {
            for d in devs {
                let id = d.id().map(|i| i.id().to_owned()).unwrap_or_default();
                let desc = d
                    .description()
                    .map(|x| x.name().to_owned())
                    .unwrap_or_default();
                out.push(format!("{host_id:?}:{id} ({desc})"));
            }
        }
    }
    out
}

pub fn resample_48k_to_44k1_probe(input_interleaved: &[f32]) -> Result<(usize, f64)> {
    let chunk = 1024;
    let mut r = Fft::<f32>::new(48_000, 44_100, chunk, CHANNELS, FixedSync::Input)
        .context("creating rubato Fft resampler")?;
    let max_out = r.output_frames_max();
    let mut out_buf = vec![0.0f32; max_out * CHANNELS];
    let total_frames = input_interleaved.len() / CHANNELS;
    let mut offset = 0usize;
    let mut produced_total = 0usize;

    let t0 = Instant::now();
    while offset + r.input_frames_next() <= total_frames {
        let n_in = r.input_frames_next();
        let slice = &input_interleaved[offset * CHANNELS..(offset + n_in) * CHANNELS];
        let in_view = InterleavedSlice::new(slice, CHANNELS, n_in)?;
        let mut out_view =
            InterleavedSlice::new_mut(&mut out_buf[..max_out * CHANNELS], CHANNELS, max_out)?;
        let (used, produced) = r.process_into_buffer(&in_view, &mut out_view, None)?;
        offset += used;
        produced_total += produced;
    }
    let elapsed_ms = t0.elapsed().as_secs_f64() * 1_000.0;
    Ok((produced_total, elapsed_ms))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::signal::DEFAULT_SAMPLE_RATE;

    #[test]
    fn rubato_resamples_48k_to_44k1_cleanly() {
        let audio = SyntheticAudio::generate(2, DEFAULT_SAMPLE_RATE);
        let mut pcm = vec![0.0f32; audio.frames * CHANNELS];
        audio.copy_interleaved_f32(0, &mut pcm, 1.0);
        let (out_frames, ms) = resample_48k_to_44k1_probe(&pcm).expect("rubato succeeds");
        let expected = (audio.frames as f64) * (44_100.0 / 48_000.0);
        assert!(
            (out_frames as f64 - expected).abs() < 2_500.0,
            "got {out_frames}, expected ~{expected}"
        );
        assert!(ms >= 0.0);
    }

    #[test]
    fn cpal_enumerates_hosts_without_opening_streams() {
        let list = enumerate_devices_summary();
        #[cfg(target_os = "linux")]
        assert!(
            list.iter().any(|s| s.contains("Alsa:null")),
            "expected Alsa:null in {list:?}"
        );
        #[cfg(not(target_os = "linux"))]
        let _ = list;
    }
}
