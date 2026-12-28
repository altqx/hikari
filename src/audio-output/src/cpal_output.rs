use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, OnceLock};

use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    Device, ErrorKind, Host, HostId, SampleFormat, Stream, StreamConfig, SupportedStreamConfigRange,
};
use rubato::audioadapter_buffers::direct::InterleavedSlice;
use rubato::{Fft, FixedSync, Resampler};

use crate::engine::{
    AudioOutputPort, CallbackTiming, ClockEstimate, OutputDevice, OutputEngine, OutputError,
    OutputFormat, OutputStatus, monotonic_seconds,
};
use crate::simulated::{matches_scoped_device, scoped_device_key};

const ALSA_NULL_DEVICE: &str = "null";
const ALSA_DEFAULT_DEVICE: &str = "default";
const HIDDEN_ALSA_PREFIXES: &[&str] = &[
    "lavrate",
    "samplerate",
    "speexrate",
    "speex",
    "upmix",
    "vdownmix",
    "oss",
    "a52",
    "usbstream",
    "dsnoop",
    "dmix",
    "dpl",
    "front",
    "rear",
    "center_lfe",
    "side",
    "surround21",
    "surround40",
    "surround41",
    "surround50",
    "surround51",
    "surround71",
    "hw",
    "plughw",
    "modem",
    "phoneline",
    "cards",
];
static OPEN_STREAMS: AtomicUsize = AtomicUsize::new(0);
static CACHED_DEVICES: OnceLock<Mutex<Vec<OutputDevice>>> = OnceLock::new();

fn device_cache() -> &'static Mutex<Vec<OutputDevice>> {
    CACHED_DEVICES.get_or_init(|| Mutex::new(Vec::new()))
}

#[derive(Debug, Clone)]
pub struct CpalOptions {
    pub host_api: String,
    pub queue_seconds: f64,
    /// Lists ALSA's `null` device, which takes samples as fast as they come and so has no clock.
    pub list_null_device: bool,
}

impl Default for CpalOptions {
    fn default() -> Self {
        Self {
            host_api: CpalOutput::default_host_api().to_owned(),
            queue_seconds: 0.5,
            list_null_device: false,
        }
    }
}

pub struct CpalOutput {
    options: CpalOptions,
    engine: Option<Arc<OutputEngine>>,
    stream: Option<Stream>,
    active: Arc<AtomicBool>,
    open_device_id: String,
    cached_devices: Vec<OutputDevice>,
}

impl Default for CpalOutput {
    fn default() -> Self {
        Self::new(CpalOptions::default())
    }
}

impl CpalOutput {
    pub fn new(options: CpalOptions) -> Self {
        Self {
            options,
            engine: None,
            stream: None,
            active: Arc::new(AtomicBool::new(false)),
            open_device_id: String::new(),
            cached_devices: Vec::new(),
        }
    }

    pub fn default_host_api() -> &'static str {
        #[cfg(target_os = "windows")]
        {
            "WASAPI"
        }
        #[cfg(not(target_os = "windows"))]
        {
            ""
        }
    }

    pub fn available(&self) -> bool {
        !cpal::available_hosts().is_empty()
    }

    pub fn open_device_id(&self) -> &str {
        &self.open_device_id
    }

    pub fn output_latency(&self) -> f64 {
        self.engine.as_ref().map_or(0.0, |e| e.output_latency())
    }

    pub fn simulate_device_loss(&self) {
        if let Some(engine) = &self.engine {
            engine.inject_loss();
        }
    }

    fn default_host_id(&self, hosts: &[HostId]) -> HostId {
        if !self.options.host_api.is_empty()
            && let Some(&id) = hosts
                .iter()
                .find(|&&id| host_api_name(id) == self.options.host_api)
        {
            return id;
        }
        cpal::default_host().id()
    }

    fn enumerate_fresh(&self) -> Vec<OutputDevice> {
        let hosts = cpal::available_hosts();
        let default_host_id = self.default_host_id(&hosts);

        let mut out = Vec::new();
        let mut seen_ids = HashSet::new();
        let mut default_assigned = false;

        for host_id in hosts {
            let Ok(host) = cpal::host_from_id(host_id) else {
                continue;
            };
            let api = host_api_name(host_id).to_owned();
            let default_key = if host_id == default_host_id {
                host.default_output_device().and_then(|d| device_key(&d))
            } else {
                None
            };
            let Ok(devs) = playable_devices(&host) else {
                continue;
            };
            let indexed: Vec<(usize, Device, String)> = devs
                .into_iter()
                .enumerate()
                .filter_map(|(index, dev)| {
                    let key = device_key(&dev)?;
                    Some((index, dev, key))
                })
                .collect();
            let sysdefault_cards = if api == "ALSA" {
                alsa_sysdefault_cards(indexed.iter().map(|(_, _, key)| key.as_str()))
            } else {
                HashSet::new()
            };
            for (index, dev, key) in &indexed {
                if api == "ALSA"
                    && should_hide_alsa_device(
                        key,
                        self.options.list_null_device,
                        &sysdefault_cards,
                    )
                {
                    continue;
                }
                let (max_channels, default_sample_rate) = probe_device_caps(dev, host_id);
                if max_channels <= 0 {
                    continue;
                }
                let id = format!("{api}/{index}/{key}");
                if !seen_ids.insert(id.clone()) {
                    continue;
                }
                let name = format_device_display_name(dev, &api, key);
                let is_default = !default_assigned
                    && host_id == default_host_id
                    && default_key.as_deref() == Some(key.as_str());
                if is_default {
                    default_assigned = true;
                }
                out.push(OutputDevice {
                    id,
                    name,
                    host_api: api.clone(),
                    is_default,
                    max_channels,
                    default_sample_rate,
                });
            }
        }

        disambiguate_alsa_names(&mut out);

        if let Ok(mut shared) = device_cache().lock() {
            *shared = out.clone();
        }
        out
    }

    fn resolve_cpal_device(
        &mut self,
        device_id: &str,
    ) -> Result<(Device, OutputDevice), OutputError> {
        let list = if self.stream.is_some() {
            self.cached_devices.clone()
        } else {
            self.devices()
        };
        if device_id.is_empty() {
            let hosts = cpal::available_hosts();
            if !hosts.is_empty() {
                let host_id = self.default_host_id(&hosts);
                if let Ok(host) = cpal::host_from_id(host_id)
                    && let Some(dev) = host.default_output_device()
                    && let Some(key) = device_key(&dev)
                {
                    let api = host_api_name(host_id);
                    if let Some(target) = list
                        .iter()
                        .find(|d| {
                            d.host_api == api && scoped_device_key(&d.id) == Some(key.as_str())
                        })
                        .cloned()
                    {
                        // WASAPI only tells a stream about a new default device when it was opened through this one.
                        return Ok((dev, target));
                    }
                    let (max_channels, default_sample_rate) = probe_device_caps(&dev, host_id);
                    if max_channels > 0 {
                        let target = OutputDevice {
                            id: format!("{api}/0/{key}"),
                            name: format_device_display_name(&dev, api, &key),
                            host_api: api.to_owned(),
                            is_default: true,
                            max_channels,
                            default_sample_rate,
                        };
                        return Ok((dev, target));
                    }
                }
            }
            let target = list
                .iter()
                .find(|d| d.is_default)
                .or_else(|| list.first())
                .cloned()
                .ok_or(OutputError::NoDevice)?;
            return self.open_listed_device(target);
        }

        if let Some(target) = list
            .iter()
            .find(|d| matches_scoped_device(device_id, d))
            .cloned()
        {
            return self.open_listed_device(target);
        }

        self.open_hidden_device(device_id)
    }

    fn open_listed_device(
        &self,
        target: OutputDevice,
    ) -> Result<(Device, OutputDevice), OutputError> {
        let host_id = cpal::available_hosts()
            .into_iter()
            .find(|&id| host_api_name(id) == target.host_api)
            .ok_or(OutputError::DeviceUnavailable)?;
        let host = cpal::host_from_id(host_id).map_err(|_| OutputError::DeviceUnavailable)?;
        let devices = playable_devices(&host).map_err(|_| OutputError::DeviceUnavailable)?;
        let target_key = scoped_device_key(&target.id);
        let dev = devices
            .into_iter()
            .find(|d| device_key(d).as_deref() == target_key)
            .ok_or(OutputError::DeviceUnavailable)?;
        Ok((dev, target))
    }

    fn open_hidden_device(&self, device_id: &str) -> Result<(Device, OutputDevice), OutputError> {
        let (req_api, _) = device_id
            .split_once('/')
            .ok_or(OutputError::DeviceUnavailable)?;
        let req_key = scoped_device_key(device_id).ok_or(OutputError::DeviceUnavailable)?;
        if req_api == "ALSA" && req_key == ALSA_NULL_DEVICE && !self.options.list_null_device {
            return Err(OutputError::DeviceUnavailable);
        }
        let host_id = cpal::available_hosts()
            .into_iter()
            .find(|&id| host_api_name(id) == req_api)
            .ok_or(OutputError::DeviceUnavailable)?;
        let host = cpal::host_from_id(host_id).map_err(|_| OutputError::DeviceUnavailable)?;
        let devices = playable_devices(&host).map_err(|_| OutputError::DeviceUnavailable)?;
        let (index, dev) = devices
            .into_iter()
            .enumerate()
            .find(|(_, d)| device_key(d).as_deref() == Some(req_key))
            .ok_or(OutputError::DeviceUnavailable)?;
        let (max_channels, default_sample_rate) = probe_device_caps(&dev, host_id);
        if max_channels <= 0 {
            return Err(OutputError::DeviceUnavailable);
        }
        let name = format_device_display_name(&dev, req_api, req_key);
        Ok((
            dev,
            OutputDevice {
                id: format!("{req_api}/{index}/{req_key}"),
                name,
                host_api: req_api.to_owned(),
                is_default: false,
                max_channels,
                default_sample_rate,
            },
        ))
    }
}

impl Drop for CpalOutput {
    fn drop(&mut self) {
        self.close();
    }
}

impl AudioOutputPort for CpalOutput {
    fn devices(&mut self) -> Vec<OutputDevice> {
        if OPEN_STREAMS.load(Ordering::Acquire) > 0 {
            if !self.cached_devices.is_empty() {
                return self.cached_devices.clone();
            }
            if let Ok(shared) = device_cache().lock()
                && !shared.is_empty()
            {
                self.cached_devices = shared.clone();
                return self.cached_devices.clone();
            }
        }
        let fresh = self.enumerate_fresh();
        self.cached_devices = fresh.clone();
        fresh
    }

    fn open(&mut self, device_id: &str, format: OutputFormat) -> Result<OutputFormat, OutputError> {
        self.close();
        if format.channels <= 0 || format.channels > 128 {
            return Err(OutputError::InvalidFormat);
        }
        let (dev, meta) = self.resolve_cpal_device(device_id)?;
        let (stream_config, negotiated, est_latency) = negotiate_format(&dev, format, &meta)?;
        let engine = Arc::new(OutputEngine::new(
            negotiated,
            est_latency,
            self.options.queue_seconds,
        ));
        let active = Arc::new(AtomicBool::new(false));
        let underflow = Arc::new(AtomicBool::new(false));

        let build_stream = |config: StreamConfig| {
            let cb_engine = Arc::clone(&engine);
            let cb_active = Arc::clone(&active);
            let cb_underflow = Arc::clone(&underflow);
            let err_engine = Arc::clone(&engine);
            let err_active = Arc::clone(&active);
            let err_underflow = Arc::clone(&underflow);
            dev.build_output_stream(
                config,
                move |data: &mut [f32], info: &cpal::OutputCallbackInfo| {
                    if !cb_active.load(Ordering::Acquire) {
                        data.fill(0.0);
                        return;
                    }
                    let mono = monotonic_seconds();
                    let ts = info.timestamp();
                    let stream_s = (ts.callback.as_nanos() as f64) * 1e-9;
                    let dac_s = (ts.playback.as_nanos() as f64) * 1e-9;
                    let ok = cb_engine.render(
                        data,
                        CallbackTiming {
                            dac_time: if dac_s > stream_s { dac_s } else { 0.0 },
                            stream_time: stream_s,
                            monotonic: mono,
                            output_underflow: cb_underflow.swap(false, Ordering::AcqRel),
                        },
                    );
                    if !ok {
                        cb_active.store(false, Ordering::Release);
                        cb_engine.stream_finished();
                    }
                },
                move |err| match err.kind() {
                    ErrorKind::Xrun => err_underflow.store(true, Ordering::Release),
                    ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied => {}
                    _ => {
                        err_active.store(false, Ordering::Release);
                        err_engine.stream_finished();
                    }
                },
                None,
            )
        };

        let stream = match build_stream(stream_config) {
            Ok(stream) => stream,
            Err(_) if !matches!(stream_config.buffer_size, cpal::BufferSize::Default) => {
                build_stream(StreamConfig {
                    buffer_size: cpal::BufferSize::Default,
                    ..stream_config
                })
                .map_err(|err| open_error(&err, device_id.is_empty()))?
            }
            Err(err) => return Err(open_error(&err, device_id.is_empty())),
        };

        OPEN_STREAMS.fetch_add(1, Ordering::AcqRel);
        self.engine = Some(engine);
        self.stream = Some(stream);
        self.active = active;
        self.open_device_id = meta.id;
        Ok(negotiated)
    }

    fn start(&mut self) -> Result<(), OutputError> {
        let Some(engine) = &self.engine else {
            return Err(OutputError::NotOpen);
        };
        if engine.status().device_lost {
            return Err(OutputError::DeviceLost);
        }
        let Some(stream) = &self.stream else {
            return Err(OutputError::NotOpen);
        };
        engine.started();
        self.active.store(true, Ordering::Release);
        if stream.play().is_err() {
            self.active.store(false, Ordering::Release);
            engine.stream_finished();
            return Err(OutputError::DeviceLost);
        }
        Ok(())
    }

    fn stop(&mut self) {
        self.active.store(false, Ordering::Release);
        if let Some(engine) = &self.engine {
            engine.stop_requested();
        }
        if let Some(stream) = &self.stream {
            let _ = stream.pause();
        }
        if let Some(engine) = &self.engine {
            engine.stream_finished();
            engine.stopped();
        }
    }

    fn close(&mut self) {
        self.stop();
        if self.stream.take().is_some() {
            OPEN_STREAMS.fetch_sub(1, Ordering::AcqRel);
        }
        self.engine = None;
        self.open_device_id.clear();
    }

    fn format(&self) -> OutputFormat {
        self.engine
            .as_ref()
            .map_or_else(OutputFormat::default, |e| e.format())
    }

    fn write(&mut self, interleaved: &[f32]) -> usize {
        self.engine.as_ref().map_or(0, |e| e.write(interleaved))
    }

    fn status(&self) -> OutputStatus {
        self.engine
            .as_ref()
            .map_or_else(OutputStatus::default, |e| e.status())
    }

    fn clock(&self) -> ClockEstimate {
        let now = monotonic_seconds();
        self.engine
            .as_ref()
            .map_or_else(ClockEstimate::default, |e| e.clock(now))
    }
}

pub struct ResamplerPipe {
    resampler: Fft<f32>,
    channels: usize,
    pending: Vec<f32>,
    scratch_out: Vec<f32>,
}

impl ResamplerPipe {
    pub fn new(
        input_rate: usize,
        output_rate: usize,
        channels: usize,
        chunk_frames: usize,
    ) -> Result<Self, OutputError> {
        let resampler = Fft::<f32>::new(
            input_rate,
            output_rate,
            chunk_frames.max(64),
            channels.max(1),
            FixedSync::Input,
        )
        .map_err(|_| OutputError::InvalidFormat)?;
        let max_out = resampler.output_frames_max();
        Ok(Self {
            resampler,
            channels: channels.max(1),
            pending: Vec::new(),
            scratch_out: vec![0.0; max_out * channels.max(1)],
        })
    }

    pub fn process(
        &mut self,
        interleaved_in: &[f32],
        out: &mut Vec<f32>,
    ) -> Result<(), OutputError> {
        self.pending.extend_from_slice(interleaved_in);
        let ch = self.channels;
        loop {
            let need_frames = self.resampler.input_frames_next();
            let need_samples = need_frames * ch;
            if self.pending.len() < need_samples {
                break;
            }
            let max_out = self.resampler.output_frames_max();
            if self.scratch_out.len() < max_out * ch {
                self.scratch_out.resize(max_out * ch, 0.0);
            }
            let in_view = InterleavedSlice::new(&self.pending[..need_samples], ch, need_frames)
                .map_err(|_| OutputError::BackendFailure)?;
            let mut out_view =
                InterleavedSlice::new_mut(&mut self.scratch_out[..max_out * ch], ch, max_out)
                    .map_err(|_| OutputError::BackendFailure)?;
            let (used, produced) = self
                .resampler
                .process_into_buffer(&in_view, &mut out_view, None)
                .map_err(|_| OutputError::BackendFailure)?;
            out.extend_from_slice(&self.scratch_out[..produced * ch]);
            self.pending.drain(..used * ch);
        }
        Ok(())
    }

    pub fn reset(&mut self) {
        self.pending.clear();
        self.resampler.reset();
    }
}

fn host_api_name(id: HostId) -> &'static str {
    match format!("{id:?}").as_str() {
        "Alsa" => "ALSA",
        "Jack" => "JACK",
        "Wasapi" => "WASAPI",
        "Asio" => "ASIO",
        "CoreAudio" => "CoreAudio",
        "AAudio" => "AAudio",
        "Oboe" => "Oboe",
        "PulseAudio" => "PulseAudio",
        "PipeWire" => "PipeWire",
        _ => "Host",
    }
}

/// The host's outputs, with its default even when it isn't listed: ALSA lists only PCMs that have a
/// `hint`, which a `pcm.!default` in `~/.asoundrc` usually lacks.
fn playable_devices(host: &Host) -> Result<Vec<Device>, cpal::Error> {
    let mut devices: Vec<Device> = host.output_devices()?.collect();
    if let Some(default) = host.default_output_device()
        && !devices
            .iter()
            .any(|dev| device_key(dev) == device_key(&default))
    {
        devices.push(default);
    }
    Ok(devices)
}

/// The connected outputs and each host's default, read without opening a device.
pub fn connected_outputs() -> Vec<String> {
    cpal::available_hosts()
        .into_iter()
        .filter_map(|id| cpal::host_from_id(id).ok())
        .flat_map(|host| {
            let listed = playable_devices(&host).unwrap_or_default();
            listed.into_iter().chain(host.default_output_device())
        })
        .filter_map(|device| device_key(&device))
        .collect()
}

fn device_key(dev: &Device) -> Option<String> {
    if let Ok(id) = dev.id()
        && !id.id().is_empty()
    {
        return Some(id.id().to_owned());
    }
    description_name(dev)
}

fn description_name(dev: &Device) -> Option<String> {
    dev.description()
        .ok()
        .map(|d| d.name().to_owned())
        .filter(|s| !s.is_empty())
}

fn alsa_pcm_kind(key: &str) -> &str {
    key.split(':').next().unwrap_or(key)
}

fn alsa_card_name(key: &str) -> Option<&str> {
    let (_, args) = key.split_once(':')?;
    args.split(',')
        .find_map(|part| part.strip_prefix("CARD="))
        .filter(|card| !card.is_empty())
}

fn alsa_sysdefault_cards<'a>(keys: impl IntoIterator<Item = &'a str>) -> HashSet<&'a str> {
    keys.into_iter()
        .filter(|key| alsa_pcm_kind(key) == "sysdefault")
        .filter_map(alsa_card_name)
        .collect()
}

fn should_hide_alsa_device(
    key: &str,
    list_null_device: bool,
    sysdefault_cards: &HashSet<&str>,
) -> bool {
    if key == ALSA_NULL_DEVICE {
        return !list_null_device;
    }
    if key == ALSA_DEFAULT_DEVICE {
        return true;
    }
    let kind = alsa_pcm_kind(key);
    if kind == ALSA_DEFAULT_DEVICE
        && let Some(card) = alsa_card_name(key)
        && sysdefault_cards.contains(card)
    {
        return true;
    }
    HIDDEN_ALSA_PREFIXES.contains(&kind)
}

fn contains_ascii_case_insensitive(haystack: &str, needle: &str) -> bool {
    haystack
        .to_ascii_lowercase()
        .contains(&needle.to_ascii_lowercase())
}

fn format_alsa_display_name(key: &str, description: Option<&str>) -> String {
    if key == ALSA_NULL_DEVICE {
        return ALSA_NULL_DEVICE.to_owned();
    }
    let base = description
        .and_then(|desc| desc.lines().next())
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(key);

    match alsa_pcm_kind(key) {
        "hdmi" if !contains_ascii_case_insensitive(base, "hdmi") => {
            format!("{base} (HDMI)")
        }
        "iec958"
            if !contains_ascii_case_insensitive(base, "s/pdif")
                && !contains_ascii_case_insensitive(base, "spdif")
                && !contains_ascii_case_insensitive(base, "iec958") =>
        {
            format!("{base} (S/PDIF)")
        }
        _ => base.to_owned(),
    }
}

fn format_device_display_name(dev: &Device, api: &str, key: &str) -> String {
    let desc = description_name(dev);
    if api == "ALSA" {
        format_alsa_display_name(key, desc.as_deref())
    } else {
        desc.unwrap_or_else(|| key.to_owned())
    }
}

fn disambiguate_alsa_names(devices: &mut [OutputDevice]) {
    let mut counts: HashMap<String, usize> = HashMap::new();
    for dev in devices.iter().filter(|d| d.host_api == "ALSA") {
        *counts.entry(dev.name.clone()).or_insert(0) += 1;
    }
    for dev in devices.iter_mut().filter(|d| d.host_api == "ALSA") {
        if counts.get(&dev.name).copied().unwrap_or(0) > 1
            && let Some(key) = scoped_device_key(&dev.id)
        {
            dev.name = format!("{} ({key})", dev.name);
        }
    }
}

fn probe_device_caps(dev: &Device, host_id: HostId) -> (i32, f64) {
    // ALSA has no metadata-only query: probing virtual hints opens PipeWire/JACK/OSS streams.
    #[cfg(target_os = "linux")]
    if host_id == HostId::Alsa {
        let _ = dev;
        return (2, 48_000.0);
    }
    let _ = host_id;
    let default_config = dev.default_output_config().ok();
    let max_ch = dev
        .supported_output_configs()
        .map(|ranges| ranges.map(|r| i32::from(r.channels())).max().unwrap_or(0))
        .unwrap_or(0);
    match default_config {
        Some(cfg) => (
            max_ch.max(i32::from(cfg.channels())),
            f64::from(cfg.sample_rate()),
        ),
        None if max_ch > 0 => (max_ch, 48_000.0),
        None => (2, 48_000.0),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RateRange {
    min: u32,
    max: u32,
}

impl RateRange {
    fn clamp(self, rate: u32) -> u32 {
        rate.clamp(self.min, self.max)
    }
}

fn pick_stream_rate(ranges: &[RateRange], requested: u32, preferred: u32) -> Option<(usize, u32)> {
    for target in [requested, preferred] {
        if target == 0 {
            continue;
        }
        if let Some(i) = ranges
            .iter()
            .position(|r| (r.min..=r.max).contains(&target))
        {
            return Some((i, target));
        }
    }
    let target = if preferred > 0 { preferred } else { requested };
    ranges
        .iter()
        .enumerate()
        .map(|(i, r)| (i, r.clamp(target)))
        .min_by_key(|&(_, rate)| (rate.abs_diff(target), std::cmp::Reverse(rate)))
}

/// ALSA lists its default device on a machine without any, so only opening it tells that there is none.
fn open_error(err: &cpal::Error, is_default: bool) -> OutputError {
    match err.kind() {
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable if is_default => {
            OutputError::NoDevice
        }
        ErrorKind::DeviceNotAvailable | ErrorKind::HostUnavailable => {
            OutputError::DeviceUnavailable
        }
        ErrorKind::DeviceBusy => OutputError::DeviceBusy,
        ErrorKind::UnsupportedConfig => OutputError::InvalidFormat,
        _ => OutputError::BackendFailure,
    }
}

fn negotiate_format(
    dev: &Device,
    requested: OutputFormat,
    meta: &OutputDevice,
) -> Result<(StreamConfig, OutputFormat, f64), OutputError> {
    let req_ch = u16::try_from(requested.channels).map_err(|_| OutputError::InvalidFormat)?;
    let req_rate = u32::try_from(requested.sample_rate).unwrap_or(0);
    let fallback_rate = match meta.default_sample_rate as u32 {
        0 => 48_000,
        rate => rate,
    };

    let offered: Vec<_> = dev
        .supported_output_configs()
        .map(Iterator::collect)
        .unwrap_or_default();
    let rate = stream_rate(&offered, req_ch, req_rate, fallback_rate);
    let buffer_size = preferred_buffer_size(&offered, req_ch, rate, &meta.host_api);
    let est_frames = match buffer_size {
        cpal::BufferSize::Fixed(frames) => f64::from(frames),
        cpal::BufferSize::Default => 256.0,
    };
    let latency = (est_frames / f64::from(rate.max(1))).max(0.005);
    Ok((
        StreamConfig {
            channels: req_ch,
            sample_rate: rate,
            buffer_size,
        },
        OutputFormat {
            sample_rate: rate as i32,
            channels: requested.channels,
        },
        latency,
    ))
}

fn preferred_buffer_size(
    offered: &[SupportedStreamConfigRange],
    channels: u16,
    rate: u32,
    host_api: &str,
) -> cpal::BufferSize {
    if host_api != "ALSA" || rate == 0 {
        return cpal::BufferSize::Default;
    }
    // ALSA defaults can exceed 80 ms on PipeWire/PulseAudio; target ~10 ms when the range permits.
    let target = (rate / 100).clamp(128, 1024);
    for cfg in offered {
        if cfg.sample_format() != SampleFormat::F32
            || cfg.channels() != channels
            || !(cfg.min_sample_rate()..=cfg.max_sample_rate()).contains(&rate)
        {
            continue;
        }
        if let cpal::SupportedBufferSize::Range { min, max } = *cfg.buffer_size()
            && min <= max
        {
            let frames = target.clamp(min, max);
            if frames > 0 {
                return cpal::BufferSize::Fixed(frames);
            }
        }
    }
    cpal::BufferSize::Default
}

/// WASAPI offers only the output's own channel count, yet plays every other one.
fn stream_rate(
    offered: &[SupportedStreamConfigRange],
    channels: u16,
    requested: u32,
    preferred: u32,
) -> u32 {
    let ranges: Vec<RateRange> = offered
        .iter()
        .filter(|r| r.sample_format() == SampleFormat::F32 && r.channels() == channels)
        .map(|r| RateRange {
            min: r.min_sample_rate(),
            max: r.max_sample_rate(),
        })
        .collect();
    match pick_stream_rate(&ranges, requested, preferred) {
        Some((_, rate)) => rate,
        None if (8_000..=384_000).contains(&requested) => requested,
        None => preferred,
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::thread;
    use std::time::{Duration, Instant};

    use super::*;
    use crate::simulated::SimulatedOutput;

    enum TestPort {
        #[cfg(target_os = "linux")]
        Cpal(CpalOutput),
        Simulated(Box<SimulatedOutput>),
    }

    impl TestPort {
        fn open_test_device() -> (Self, String) {
            #[cfg(target_os = "linux")]
            {
                let mut cpal_out = CpalOutput::new(CpalOptions {
                    list_null_device: true,
                    ..Default::default()
                });
                let devs = cpal_out.devices();
                if let Some(null_dev) = devs
                    .into_iter()
                    .find(|d| d.host_api == "ALSA" && d.name == ALSA_NULL_DEVICE)
                {
                    return (Self::Cpal(cpal_out), null_dev.id);
                }
            }
            let mut sim = SimulatedOutput::new();
            let id = sim.devices()[0].id.clone();
            (Self::Simulated(Box::new(sim)), id)
        }

        fn open_device_id(&self) -> String {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.open_device_id().to_owned(),
                Self::Simulated(s) => s.open_device_id(),
            }
        }

        fn output_latency(&self) -> f64 {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.output_latency(),
                Self::Simulated(s) => s.output_latency(),
            }
        }

        fn simulate_device_loss(&self) {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.simulate_device_loss(),
                Self::Simulated(s) => s.simulate_device_loss(),
            }
        }
    }

    impl AudioOutputPort for TestPort {
        fn devices(&mut self) -> Vec<OutputDevice> {
            match self {
                #[cfg(target_os = "linux")]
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
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.open(device_id, format),
                Self::Simulated(s) => s.open(device_id, format),
            }
        }
        fn start(&mut self) -> Result<(), OutputError> {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.start(),
                Self::Simulated(s) => s.start(),
            }
        }
        fn stop(&mut self) {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.stop(),
                Self::Simulated(s) => s.stop(),
            }
        }
        fn close(&mut self) {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.close(),
                Self::Simulated(s) => s.close(),
            }
        }
        fn format(&self) -> OutputFormat {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.format(),
                Self::Simulated(s) => s.format(),
            }
        }
        fn write(&mut self, interleaved: &[f32]) -> usize {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.write(interleaved),
                Self::Simulated(s) => s.write(interleaved),
            }
        }
        fn status(&self) -> OutputStatus {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.status(),
                Self::Simulated(s) => s.status(),
            }
        }
        fn clock(&self) -> ClockEstimate {
            match self {
                #[cfg(target_os = "linux")]
                Self::Cpal(c) => c.clock(),
                Self::Simulated(s) => s.clock(),
            }
        }
    }

    fn feed_until(port: &mut TestPort, limit: Duration, cond: impl Fn(&TestPort) -> bool) -> bool {
        let silence = vec![0.0f32; 4096];
        let deadline = Instant::now() + limit;
        while !cond(port) {
            port.write(&silence);
            if Instant::now() > deadline {
                return false;
            }
            thread::sleep(Duration::from_millis(5));
        }
        true
    }

    #[test]
    fn enumerates_scoped_device_ids() {
        let out = CpalOutput::default();
        assert!(out.available());
        let mut ids = HashSet::new();
        let mut defaults = 0usize;
        for device in out.enumerate_fresh() {
            assert_ne!(device.id.rsplit('/').next(), Some(ALSA_NULL_DEVICE));
            assert!(
                device.id.starts_with(&format!("{}/", device.host_api)),
                "unscoped id: {}",
                device.id
            );
            assert!(device.max_channels > 0);
            assert!(ids.insert(device.id.clone()), "duplicate id {}", device.id);
            if device.is_default {
                defaults += 1;
            }
        }
        assert!(defaults <= 1);
    }

    #[test]
    fn a_default_device_that_is_not_there_means_there_is_no_output_device() {
        let opened = |kind: ErrorKind, is_default| open_error(&kind.into(), is_default);
        let missing = ErrorKind::DeviceNotAvailable;
        assert_eq!(opened(missing, true), OutputError::NoDevice);
        assert_eq!(opened(missing, false), OutputError::DeviceUnavailable);
        assert_eq!(opened(ErrorKind::DeviceBusy, true), OutputError::DeviceBusy);
    }

    #[test]
    fn preferred_host_api_names_the_default_device() {
        #[cfg(target_os = "windows")]
        assert_eq!(CpalOutput::default_host_api(), "WASAPI");
        #[cfg(not(target_os = "windows"))]
        assert_eq!(CpalOutput::default_host_api(), "");

        let mut any = CpalOutput::default();
        assert!(any.available());
        let apis: HashSet<String> = any.devices().into_iter().map(|d| d.host_api).collect();
        for api in apis {
            let mut out = CpalOutput::new(CpalOptions {
                host_api: api.clone(),
                ..Default::default()
            });
            let mut defaults = 0usize;
            for d in out.devices() {
                if d.is_default {
                    defaults += 1;
                    assert_eq!(d.host_api, api);
                }
            }
            assert!(defaults <= 1);
        }
        let mut fallback = CpalOutput::new(CpalOptions {
            host_api: "No Such API".into(),
            ..Default::default()
        });
        let defaults = fallback
            .devices()
            .into_iter()
            .filter(|d| d.is_default)
            .count();
        assert!(defaults <= 1);
    }

    #[test]
    fn calls_without_a_stream_fail_cleanly() {
        let mut out = CpalOutput::default();
        assert_eq!(out.start(), Err(OutputError::NotOpen));
        assert_eq!(out.write(&[0.0; 8]), 0);
        assert!(!out.status().open);
        assert!(!out.clock().valid);
        out.stop();
        out.close();
        assert_eq!(
            out.open("NoSuchApi/0/none", OutputFormat::default()),
            Err(OutputError::DeviceUnavailable)
        );
        assert_eq!(
            out.open("malformed", OutputFormat::default()),
            Err(OutputError::DeviceUnavailable)
        );
    }

    #[test]
    fn refuses_unsupported_channel_counts() {
        let (mut out, id) = TestPort::open_test_device();
        assert_eq!(
            out.open(
                &id,
                OutputFormat {
                    sample_rate: 48_000,
                    channels: 0
                }
            ),
            Err(OutputError::InvalidFormat)
        );
        assert_eq!(
            out.open(
                &id,
                OutputFormat {
                    sample_rate: 48_000,
                    channels: 4096
                }
            ),
            Err(OutputError::InvalidFormat)
        );
    }

    #[test]
    fn consumes_queued_audio_and_publishes_a_clock() {
        let (mut out, id) = TestPort::open_test_device();
        let format = out
            .open(
                &id,
                OutputFormat {
                    sample_rate: 48_000,
                    channels: 2,
                },
            )
            .expect("open output");
        assert_eq!(format.channels, 2);
        assert!(out.output_latency() > 0.0);
        out.start().expect("start output");
        assert!(feed_until(&mut out, Duration::from_secs(3), |p| {
            p.status().frames_consumed >= 4_800 && p.clock().valid
        }));
        let e = out.clock();
        assert!(e.buffer_frames > 0);
        assert!(e.uncertainty_seconds > 0.0);
        if !e.dac_time_derived {
            assert!(e.dac_time_seconds >= e.stream_time_seconds);
        }
        let s = out.status();
        assert!(s.open);
        assert!(s.running);
        assert!(!s.device_lost);

        out.stop();
        assert!(!out.status().running);
        assert!(!out.status().device_lost);
        assert!(!out.clock().valid);
        out.start().expect("restart after stop");
        assert!(feed_until(&mut out, Duration::from_secs(3), |p| {
            p.clock().valid
        }));
        assert!(out.clock().epoch > e.epoch);
        out.close();
        assert!(!out.status().open);
    }

    #[test]
    fn reopens_by_id_after_a_rescan() {
        let (mut out, id) = TestPort::open_test_device();
        let same_device = |a: &str, b: &str| {
            let (a_api, a_rest) = a.split_once('/').unwrap();
            let (b_api, b_rest) = b.split_once('/').unwrap();
            let (_, a_name) = a_rest.split_once('/').unwrap();
            let (_, b_name) = b_rest.split_once('/').unwrap();
            a_api == b_api && a_name == b_name
        };
        out.open(&id, OutputFormat::default()).expect("first open");
        out.close();
        let devs = out.devices();
        assert!(!devs.is_empty());
        out.open(&id, OutputFormat::default()).expect("second open");
        assert!(same_device(&out.open_device_id(), &id));
        out.close();

        let (api, rest) = id.split_once('/').unwrap();
        let (_, name) = rest.split_once('/').unwrap();
        let moved = format!("{api}/9999/{name}");
        out.open(&moved, OutputFormat::default())
            .expect("reopen moved index");
        assert!(same_device(&out.open_device_id(), &id));
    }

    #[test]
    fn lost_stream_invalidates_and_reopen_recovers() {
        let (mut out, id) = TestPort::open_test_device();
        out.open(&id, OutputFormat::default()).expect("open");
        out.start().expect("start");
        assert!(feed_until(&mut out, Duration::from_secs(3), |p| {
            p.clock().valid
        }));
        out.simulate_device_loss();
        assert!(feed_until(&mut out, Duration::from_secs(3), |p| {
            p.status().device_lost
        }));
        assert!(!out.status().running);
        assert!(!out.clock().valid);
        assert_eq!(out.start(), Err(OutputError::DeviceLost));

        out.open(&id, OutputFormat::default()).expect("reopen");
        assert!(!out.status().device_lost);
        out.start().expect("restart after reopen");
        assert!(feed_until(&mut out, Duration::from_secs(3), |p| {
            p.status().frames_consumed > 0 && p.clock().valid
        }));
    }

    #[test]
    fn rescan_waits_while_a_stream_is_open() {
        let (mut out, id) = TestPort::open_test_device();
        out.open(&id, OutputFormat::default()).expect("open");
        out.start().expect("start");
        assert!(!out.devices().is_empty());
        let mut other = CpalOutput::default();
        let listed = other.devices();
        if OPEN_STREAMS.load(Ordering::Acquire) > 0 {
            assert!(!listed.is_empty());
        }
        assert!(out.status().open);
        assert!(out.status().running);
        out.close();
    }

    #[test]
    fn stream_rate_prefers_request_then_device_mix_rate_over_first_range() {
        let wasapi_shared: Vec<RateRange> = [8_000, 11_025, 16_000, 22_050, 44_100, 48_000, 96_000]
            .into_iter()
            .map(|r| RateRange { min: r, max: r })
            .collect();
        assert_eq!(
            pick_stream_rate(&wasapi_shared, 44_100, 48_000),
            Some((4, 44_100))
        );
        assert_eq!(
            pick_stream_rate(&wasapi_shared, 47_952, 48_000),
            Some((5, 48_000))
        );
        assert_eq!(
            pick_stream_rate(&wasapi_shared, 0, 48_000),
            Some((5, 48_000))
        );
        assert_eq!(
            pick_stream_rate(&wasapi_shared, 47_952, 50_000),
            Some((5, 48_000))
        );
        assert_eq!(
            pick_stream_rate(&wasapi_shared, 200_000, 0),
            Some((6, 96_000))
        );

        let continuous = [RateRange {
            min: 8_000,
            max: 192_000,
        }];
        assert_eq!(
            pick_stream_rate(&continuous, 47_952, 48_000),
            Some((0, 47_952))
        );
        assert_eq!(pick_stream_rate(&[], 48_000, 48_000), None);
    }

    #[test]
    fn scoped_ids_match_by_stable_key_or_display_name() {
        let speakers = OutputDevice {
            id: "WASAPI/0/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}".into(),
            name: "Speakers (High Definition Audio Device)".into(),
            host_api: "WASAPI".into(),
            is_default: true,
            max_channels: 2,
            default_sample_rate: 48_000.0,
        };
        assert!(matches_scoped_device(
            "WASAPI/3/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}",
            &speakers
        ));
        assert!(matches_scoped_device(
            "WASAPI/1/Speakers (High Definition Audio Device)",
            &speakers
        ));
        assert!(!matches_scoped_device(
            "ASIO/0/{0.0.0.00000000}.{046507fd-8bbf-47e6-afdb-47885c2d2be3}",
            &speakers
        ));
        assert!(!matches_scoped_device("WASAPI/0/{other}", &speakers));
    }

    #[test]
    fn resampler_pipe_converts_48k_to_44k1() {
        let mut pipe = ResamplerPipe::new(48_000, 44_100, 2, 1024).expect("create resampler");
        let input: Vec<f32> = (0..(48_000 * 2))
            .map(|i| ((i as f32) * 0.01).sin() * 0.5)
            .collect();
        let mut out = Vec::new();
        pipe.process(&input, &mut out).expect("resample");
        let out_frames = out.len() / 2;
        assert!(
            (out_frames as f64 - 44_100.0).abs() < 2_000.0,
            "got {out_frames} frames"
        );
        pipe.reset();
    }

    #[test]
    fn a_file_opens_with_channels_the_output_does_not_offer() {
        let stereo = |rate| {
            SupportedStreamConfigRange::new(
                2,
                rate,
                rate,
                cpal::SupportedBufferSize::Unknown,
                SampleFormat::F32,
            )
        };
        let offered = [stereo(44_100), stereo(48_000)];
        assert_eq!(stream_rate(&offered, 1, 44_100, 48_000), 44_100);
        assert_eq!(stream_rate(&offered, 6, 0, 48_000), 48_000);
        assert_eq!(stream_rate(&offered, 2, 96_000, 48_000), 48_000);
    }

    #[test]
    fn alsa_targets_low_latency_buffer_within_supported_range() {
        let range = |min, max| {
            SupportedStreamConfigRange::new(
                2,
                48_000,
                48_000,
                cpal::SupportedBufferSize::Range { min, max },
                SampleFormat::F32,
            )
        };
        assert_eq!(
            preferred_buffer_size(&[range(64, 4096)], 2, 48_000, "ALSA"),
            cpal::BufferSize::Fixed(480)
        );
        assert_eq!(
            preferred_buffer_size(&[range(512, 4096)], 2, 48_000, "ALSA"),
            cpal::BufferSize::Fixed(512)
        );
        assert_eq!(
            preferred_buffer_size(&[range(64, 4096)], 2, 48_000, "WASAPI"),
            cpal::BufferSize::Default
        );
    }

    #[test]
    fn alsa_filter_hides_virtual_plugins_aliases_and_bare_default() {
        let sysdefault_cards = alsa_sysdefault_cards([
            "pipewire",
            "sysdefault:CARD=Generic",
            "default:CARD=Generic",
            "default:CARD=OnlyDefault",
        ]);
        for hidden in [
            "default",
            "default:CARD=Generic",
            "lavrate",
            "samplerate",
            "speexrate",
            "speex",
            "upmix",
            "vdownmix",
            "oss",
            "a52",
            "a52:CARD=Generic",
            "usbstream",
            "usbstream:CARD=NVidia",
            "dsnoop",
            "dsnoop:CARD=Generic,DEV=0",
            "dmix",
            "dmix:CARD=Generic,DEV=0",
            "dpl",
            "dpl:CARD=Generic,DEV=0",
            "front:CARD=Generic,DEV=0",
            "rear:CARD=Generic,DEV=0",
            "center_lfe:CARD=Generic,DEV=0",
            "side:CARD=Generic,DEV=0",
            "surround21:CARD=Generic,DEV=0",
            "surround40:CARD=Generic,DEV=0",
            "surround41:CARD=Generic,DEV=0",
            "surround50:CARD=Generic,DEV=0",
            "surround51:CARD=Generic,DEV=0",
            "surround71:CARD=Generic,DEV=0",
            "hw:CARD=0,DEV=0",
            "plughw:CARD=0,DEV=0",
            "modem:CARD=0",
            "phoneline:CARD=0",
            "cards",
            "cards:0",
        ] {
            assert!(
                should_hide_alsa_device(hidden, false, &sysdefault_cards),
                "expected {hidden} to be hidden"
            );
        }

        assert!(should_hide_alsa_device("null", false, &sysdefault_cards));
        assert!(!should_hide_alsa_device("null", true, &sysdefault_cards));

        for kept in [
            "pipewire",
            "pulse",
            "jack",
            "sysdefault:CARD=Generic",
            "default:CARD=OnlyDefault",
            "hdmi:CARD=NVidia,DEV=0",
            "iec958:CARD=Generic,DEV=0",
            "custom_dac",
        ] {
            assert!(
                !should_hide_alsa_device(kept, false, &sysdefault_cards),
                "expected {kept} to be kept"
            );
        }

        #[cfg(target_os = "linux")]
        {
            let devices = CpalOutput::default().enumerate_fresh();
            let mut names = HashSet::new();
            for dev in devices.iter().filter(|d| d.host_api == "ALSA") {
                let key = scoped_device_key(&dev.id).expect("scoped ALSA key");
                assert_ne!(key, ALSA_DEFAULT_DEVICE);
                assert_ne!(key, ALSA_NULL_DEVICE);
                assert!(
                    !HIDDEN_ALSA_PREFIXES.contains(&alsa_pcm_kind(key)),
                    "unexpected hidden ALSA device {key}"
                );
                assert!(!dev.name.is_empty());
                assert!(
                    names.insert(dev.name.clone()),
                    "duplicate ALSA display name: {}",
                    dev.name
                );
            }
        }
    }

    #[test]
    fn alsa_display_names_format_descriptions_and_disambiguate_collisions() {
        let cases = [
            (
                "pipewire",
                Some("PipeWire Sound Server"),
                "PipeWire Sound Server",
            ),
            (
                "pulse",
                Some("PulseAudio Sound Server"),
                "PulseAudio Sound Server",
            ),
            (
                "sysdefault:CARD=III",
                Some("HyperX Cloud III, USB Audio\nDefault Audio Device"),
                "HyperX Cloud III, USB Audio",
            ),
            (
                "iec958:CARD=III,DEV=0",
                Some("HyperX Cloud III, USB Audio\nIEC958 (S/PDIF) Digital Audio Output"),
                "HyperX Cloud III, USB Audio (S/PDIF)",
            ),
            (
                "hdmi:CARD=NVidia,DEV=0",
                Some("HDA NVidia, 22E1W\nHDMI Audio Output"),
                "HDA NVidia, 22E1W (HDMI)",
            ),
            (
                "hdmi:CARD=NVidia,DEV=2",
                Some("HDA NVidia, HDMI 2\nHDMI Audio Output"),
                "HDA NVidia, HDMI 2",
            ),
            (
                "iec958:CARD=Foo,DEV=0",
                Some("Card, S/PDIF Output"),
                "Card, S/PDIF Output",
            ),
            ("custom_pcm", None, "custom_pcm"),
            (
                "null",
                Some("Discard all samples (playback) or generate zero samples (capture)"),
                "null",
            ),
        ];
        for (key, desc, expected) in cases {
            assert_eq!(format_alsa_display_name(key, desc), expected);
        }

        let make = |host_api: &str, id: &str, name: &str| OutputDevice {
            id: id.into(),
            name: name.into(),
            host_api: host_api.into(),
            is_default: false,
            max_channels: 2,
            default_sample_rate: 48_000.0,
        };
        let mut devices = vec![
            make("ALSA", "ALSA/1/hdmi:CARD=NVidia,DEV=0", "HDA NVidia, HDMI"),
            make("ALSA", "ALSA/2/hdmi:CARD=NVidia,DEV=1", "HDA NVidia, HDMI"),
            make(
                "ALSA",
                "ALSA/3/sysdefault:CARD=III",
                "HyperX Cloud III, USB Audio",
            ),
            make("WASAPI", "WASAPI/0/a", "Speakers"),
            make("WASAPI", "WASAPI/1/b", "Speakers"),
        ];
        disambiguate_alsa_names(&mut devices);
        assert_eq!(devices[0].name, "HDA NVidia, HDMI (hdmi:CARD=NVidia,DEV=0)");
        assert_eq!(devices[1].name, "HDA NVidia, HDMI (hdmi:CARD=NVidia,DEV=1)");
        assert_eq!(devices[2].name, "HyperX Cloud III, USB Audio");
        assert_eq!(devices[3].name, "Speakers");
        assert_eq!(devices[4].name, "Speakers");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn system_default_resolves_alsa_default_when_bare_default_is_hidden() {
        let mut out = CpalOutput::default();
        let listed = out.devices();
        assert!(
            listed
                .iter()
                .all(|d| scoped_device_key(&d.id) != Some(ALSA_DEFAULT_DEVICE)),
            "bare default should be hidden from listed choices"
        );

        let (dev, meta) = out
            .resolve_cpal_device("")
            .expect("empty id opens ALSA default");
        assert_eq!(device_key(&dev).as_deref(), Some(ALSA_DEFAULT_DEVICE));
        assert!(meta.id.ends_with("/default"), "unexpected id {}", meta.id);
        assert!(meta.is_default);

        let (saved_dev, saved_meta) = out
            .resolve_cpal_device("ALSA/99/default")
            .expect("previously saved ALSA default id still resolves");
        assert_eq!(device_key(&saved_dev).as_deref(), Some(ALSA_DEFAULT_DEVICE));
        assert!(saved_meta.id.ends_with("/default"));

        assert_eq!(
            out.resolve_cpal_device("ALSA/0/null").map(|(_, m)| m),
            Err(OutputError::DeviceUnavailable)
        );
    }
}
