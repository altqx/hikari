use std::fs::{self, OpenOptions};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};

use crate::display_audio::{
    AudioStore, DisplayAudio, cached_audio_store, disk_audio_store, ram_audio_store,
};
use crate::port::{
    AudioBlock, AudioFailure, AudioInfo, AudioStage, AudioTrack, BlockRead, DisplayAudioOpened,
    DisplayAudioPort, MediaProbe, SampleFormat, SourceError,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioCacheSettings {
    pub ram: bool,
    pub delay_ms: i32,
    pub cache_files_limit: i32,
    pub cache_dir: PathBuf,
    pub index_dir: PathBuf,
    pub accepted_streams: Vec<String>,
}

impl Default for AudioCacheSettings {
    fn default() -> Self {
        Self {
            ram: false,
            delay_ms: 0,
            cache_files_limit: 10,
            cache_dir: PathBuf::new(),
            index_dir: PathBuf::new(),
            accepted_streams: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioTrackChoice {
    pub track: Option<i32>,
    pub rows: Vec<String>,
    pub row_tracks: Vec<i32>,
}

fn base_name(path: &str) -> String {
    let slash = path.rfind(['/', '\\']);
    let mut name = match slash {
        Some(pos) => path[pos + 1..].to_owned(),
        None => path.to_owned(),
    };
    if let Some(dot) = name.rfind('.')
        && dot > 0
    {
        name.truncate(dot);
    }
    name
}

fn folder_hash(path: &str) -> String {
    let slash = path.rfind(['/', '\\']);
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    if let Some(end) = slash {
        for &b in &path.as_bytes()[..end] {
            let norm = if b == b'\\' { b'/' } else { b };
            hash ^= u64::from(norm);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
    }
    format!("{hash:016x}")
}

fn characters_before(text: &str, byte_at: usize) -> usize {
    text.as_bytes()
        .iter()
        .take(byte_at.min(text.len()))
        .filter(|&&b| (b & 0xC0) != 0x80)
        .count()
}

pub fn legacy_audio_track_choice(tracks: &[AudioTrack], accepted: &[String]) -> AudioTrackChoice {
    let mut choice = AudioTrackChoice::default();
    if tracks.is_empty() {
        return choice;
    }
    if tracks.len() == 1 {
        choice.track = Some(tracks[0].index);
        return choice;
    }
    let enabled_size = accepted.len();
    let mut lowest_index = enabled_size;
    for t in tracks {
        let mut name = if t.has_name {
            t.name.clone()
        } else {
            String::new()
        };
        let mut language = if t.has_language {
            t.language.clone()
        } else {
            String::new()
        };
        if t.has_language {
            if let (Some(start_b), Some(end_b)) = (language.rfind('['), language.rfind(']'))
                && end_b > start_b
            {
                if name.is_empty() && characters_before(&language, start_b) > 1 {
                    name = language[..start_b].to_owned();
                }
                language = language[start_b + 1..end_b].to_owned();
            }
            if enabled_size > 0
                && let Some(idx) = accepted
                    .iter()
                    .position(|a| a.eq_ignore_ascii_case(&language))
                && idx < lowest_index
            {
                lowest_index = idx;
                choice.track = Some(t.index);
                continue;
            }
        }
        let mut description = String::new();
        if t.has_name {
            description.push_str(&name);
        }
        if t.has_language {
            if t.has_name {
                description.push_str(" [");
            }
            description.push_str(&language);
            if t.has_name {
                description.push(']');
            }
        }
        if description.is_empty() {
            description.push_str("Untitled");
        }
        choice
            .rows
            .push(format!("{}: {} ({})", t.index, description, t.codec));
        choice.row_tracks.push(t.index);
    }
    if lowest_index < enabled_size {
        choice.rows.clear();
        choice.row_tracks.clear();
    } else {
        choice.track = None;
    }
    choice
}

pub fn legacy_accepted_streams(value: &str) -> Vec<String> {
    value
        .split(';')
        .filter(|piece| !piece.is_empty())
        .map(str::to_owned)
        .collect()
}

pub fn legacy_index_name(path: &str, track: i32) -> String {
    format!("{}_{track}.ffindex", base_name(path))
}

pub fn index_name(path: &str, track: i32) -> String {
    format!("{}_{}_{track}.ffindex", base_name(path), folder_hash(path))
}

pub fn audio_cache_name(path: &str, track: i32, channels: i32, delay_frames: i64) -> String {
    format!(
        "{}_{}_track{track}_{channels}ch_{delay_frames}.w64",
        base_name(path),
        folder_hash(path)
    )
}

pub fn index_file(dir: &Path, path: &str, track: i32) -> PathBuf {
    let file = dir.join(index_name(path, track));
    if file.exists() {
        return file;
    }
    let legacy = dir.join(legacy_index_name(path, track));
    if !legacy.exists() {
        return file;
    }
    if fs::copy(&legacy, &file).is_ok()
        && let Ok(meta) = fs::metadata(&legacy)
        && let Ok(modified) = meta.modified()
        && let Ok(f) = OpenOptions::new().write(true).open(&file)
    {
        let _ = f.set_modified(modified);
    }
    file
}

fn progress_permille(done: i64, total: i64) -> i64 {
    if total <= 0 {
        -1
    } else {
        (done.clamp(0, total) * 1000) / total
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AudioBoxState {
    Closed,
    Opening,
    Loading,
    Ready,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LogLevel {
    Shown,
    Warning,
    Debug,
}

pub type ObserverFn = Arc<dyn Fn() + Send + Sync>;
pub type LogFn = Arc<dyn Fn(&str, LogLevel) + Send + Sync>;
pub type SettingsFn = Arc<dyn Fn() -> AudioCacheSettings + Send + Sync>;
pub type ChooserAnswerFn = Box<dyn FnOnce(Option<i32>) + Send>;
pub type ChooserFn = Arc<dyn Fn(Vec<String>, ChooserAnswerFn) + Send + Sync>;
pub type DeferStepFn = Box<dyn FnOnce() + Send>;
pub type DeferFn = Arc<dyn Fn(DeferStepFn) + Send + Sync>;

struct Inner {
    port: Arc<dyn DisplayAudioPort>,
    observer: Option<ObserverFn>,
    log: Option<LogFn>,
    chooser: Option<ChooserFn>,
    settings: Option<SettingsFn>,
    defer: Option<DeferFn>,
    state: AudioBoxState,
    path: String,
    from_video: bool,
    video_new_index: bool,
    video_index_file: String,
    reused: bool,
    choosing: bool,
    declined: bool,
    error: Option<SourceError>,
    indexing: (i64, i64),
    audio: Option<Arc<DisplayAudio>>,
    cache_file: PathBuf,
    channels: i32,
    track: i32,
    delay: i64,
    ram: bool,
    source_frame: i64,
    source_end: i64,
    decode_end: i64,
    written: i64,
    silence: i64,
    block: i32,
    blocks: i32,
    progress: f32,
    request: u64,
}

pub struct AudioBox {
    inner: Arc<Mutex<Inner>>,
    alive: Arc<()>,
}

impl AudioBox {
    pub const BLOCK_FRAMES: i64 = 332_768;
    pub const RAM_BLOCK_BYTES: i64 = 1 << 22;
    pub const DUMMY_RATE: i32 = 44_100;
    pub const DUMMY_SAMPLES: i64 = 396_900_000;
    pub const DUMMY_NAME: &'static str = "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=396900000";

    pub fn dummy_name(samples: i64) -> String {
        format!(
            "dummy-audio:silence?sr=44100&bd=16&ch=1&ln={}",
            samples.max(1)
        )
    }

    pub fn is_dummy_name(name: &str) -> bool {
        name.starts_with("dummy")
    }

    pub fn dummy_samples(name: &str) -> i64 {
        let Some(at) = name.find("ln=") else {
            return Self::DUMMY_SAMPLES;
        };
        let rest = &name[at + 3..];
        let digits = match rest.find('&') {
            Some(end) => &rest[..end],
            None => rest,
        };
        match digits.parse::<i64>() {
            Ok(samples) if samples > 0 => samples,
            _ => Self::DUMMY_SAMPLES,
        }
    }

    pub fn new(port: Arc<dyn DisplayAudioPort>) -> Self {
        Self {
            inner: Arc::new(Mutex::new(Inner {
                port,
                observer: None,
                log: None,
                chooser: None,
                settings: None,
                defer: None,
                state: AudioBoxState::Closed,
                path: String::new(),
                from_video: false,
                video_new_index: false,
                video_index_file: String::new(),
                reused: false,
                choosing: false,
                declined: false,
                error: None,
                indexing: (0, 0),
                audio: None,
                cache_file: PathBuf::new(),
                channels: 0,
                track: -1,
                delay: 0,
                ram: false,
                source_frame: 0,
                source_end: 0,
                decode_end: 0,
                written: 0,
                silence: 0,
                block: 0,
                blocks: 0,
                progress: 0.0,
                request: 0,
            })),
            alive: Arc::new(()),
        }
    }

    pub fn set_observer(&self, observer: Option<ObserverFn>) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .observer = observer;
    }

    pub fn set_log(&self, log: Option<LogFn>) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).log = log;
    }

    pub fn set_chooser(&self, chooser: Option<ChooserFn>) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).chooser = chooser;
    }

    pub fn set_settings(&self, settings: Option<SettingsFn>) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .settings = settings;
    }

    pub fn set_defer(&self, defer: Option<DeferFn>) {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).defer = defer;
    }

    pub fn open(&self, path: &str) {
        self.close();
        let (request, observer) = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.request += 1;
            let request = s.request;
            s.path = path.to_owned();
            s.error = None;
            s.declined = false;
            s.from_video = false;
            s.video_new_index = false;
            s.video_index_file.clear();
            if Self::is_dummy_name(path) {
                let samples = Self::dummy_samples(path);
                let audio = if path.contains("noise") {
                    DisplayAudio::noise(Self::DUMMY_RATE, samples)
                } else {
                    DisplayAudio::silence(Self::DUMMY_RATE, samples)
                };
                s.audio = Some(Arc::new(audio));
                s.progress = 1.0;
                s.state = AudioBoxState::Ready;
                (0, s.observer.clone())
            } else if path.starts_with("?dummy") {
                drop(s);
                fail(&self.inner, SourceError::Unsupported);
                return;
            } else {
                (request, None)
            }
        };
        if request == 0 {
            if let Some(obs) = observer {
                obs();
            }
            return;
        }
        start_probe(&self.inner, &Arc::downgrade(&self.alive), request);
    }

    pub fn open_from_video(
        &self,
        path: &str,
        track: i32,
        video_new_index: bool,
        handoff_index_file: &str,
    ) {
        self.close();
        let (request, observer) = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.request += 1;
            let request = s.request;
            s.path = path.to_owned();
            s.error = None;
            s.declined = false;
            s.from_video = true;
            s.video_new_index = video_new_index;
            s.video_index_file = handoff_index_file.to_owned();
            s.state = AudioBoxState::Opening;
            s.indexing = (0, 0);
            s.progress = 0.0;
            (request, s.observer.clone())
        };
        if let Some(obs) = observer {
            obs();
        }
        open_track(&self.inner, &Arc::downgrade(&self.alive), request, track);
    }

    pub fn reopen(&self) -> bool {
        let (path, track, from_video) = {
            let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            if !matches!(s.state, AudioBoxState::Ready | AudioBoxState::Loading)
                || Self::is_dummy_name(&s.path)
            {
                return false;
            }
            (s.path.clone(), s.track, s.from_video)
        };
        self.close();
        let (request, observer) = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            s.request += 1;
            let request = s.request;
            s.path = path;
            s.error = None;
            s.declined = false;
            s.from_video = from_video;
            s.state = AudioBoxState::Opening;
            (request, s.observer.clone())
        };
        if let Some(obs) = observer {
            obs();
        }
        open_track(&self.inner, &Arc::downgrade(&self.alive), request, track);
        true
    }

    pub fn close(&self) {
        let (was_open, need_cancel, port, observer) = {
            let mut s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            let was_open = s.state != AudioBoxState::Closed;
            let need_cancel = matches!(s.state, AudioBoxState::Opening | AudioBoxState::Loading);
            if need_cancel {
                s.request += 1;
            }
            s.request += 1;
            s.state = AudioBoxState::Closed;
            s.audio = None;
            s.cache_file.clear();
            s.reused = false;
            s.path.clear();
            s.from_video = false;
            s.video_new_index = false;
            s.video_index_file.clear();
            s.choosing = false;
            s.indexing = (0, 0);
            s.progress = 0.0;
            s.channels = 0;
            s.track = -1;
            (
                was_open,
                need_cancel,
                Arc::clone(&s.port),
                s.observer.clone(),
            )
        };
        if need_cancel {
            port.cancel_display();
        }
        if was_open {
            port.close_display();
            if let Some(obs) = observer {
                obs();
            }
        }
    }

    pub fn state(&self) -> AudioBoxState {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).state
    }

    pub fn is_open(&self) -> bool {
        self.state() != AudioBoxState::Closed
    }

    pub fn path(&self) -> String {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .path
            .clone()
    }

    pub fn from_video(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .from_video
    }

    pub fn choosing(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .choosing
    }

    pub fn declined(&self) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .declined
    }

    pub fn error(&self) -> Option<SourceError> {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).error
    }

    pub fn indexing(&self) -> (i64, i64) {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .indexing
    }

    pub fn progress(&self) -> f32 {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .progress
    }

    pub fn audio(&self) -> Option<Arc<DisplayAudio>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .audio
            .clone()
    }

    pub fn shared_audio(&self) -> Option<Arc<DisplayAudio>> {
        self.audio()
    }

    pub fn track(&self) -> i32 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).track
    }

    pub fn delay_frames(&self) -> i64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).delay
    }

    pub fn cache_file(&self) -> PathBuf {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .cache_file
            .clone()
    }

    pub fn cache_reused(&self) -> bool {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).reused
    }

    pub fn serial(&self) -> u64 {
        self.inner.lock().unwrap_or_else(|e| e.into_inner()).request
    }
}

impl Drop for AudioBox {
    fn drop(&mut self) {
        let (need_cancel, port) = {
            let s = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            (
                matches!(s.state, AudioBoxState::Opening | AudioBoxState::Loading),
                Arc::clone(&s.port),
            )
        };
        if need_cancel {
            port.cancel_display();
        }
    }
}

fn is_current(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64) -> bool {
    if alive.upgrade().is_none() {
        return false;
    }
    inner.lock().unwrap_or_else(|e| e.into_inner()).request == request
}

fn notify(inner: &Arc<Mutex<Inner>>) {
    let obs = inner
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .observer
        .clone();
    if let Some(obs) = obs {
        obs();
    }
}

fn log_msg(inner: &Arc<Mutex<Inner>>, message: &str, level: LogLevel) {
    let log = inner.lock().unwrap_or_else(|e| e.into_inner()).log.clone();
    if let Some(log) = log {
        log(message, level);
    }
}

fn fail(inner: &Arc<Mutex<Inner>>, error: SourceError) {
    {
        let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
        s.request += 1;
        s.state = AudioBoxState::Closed;
        s.audio = None;
        s.cache_file.clear();
        s.reused = false;
        s.indexing = (0, 0);
        s.progress = 0.0;
        s.channels = 0;
        s.choosing = false;
        s.error = Some(error);
    }
    notify(inner);
}

fn start_probe(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64) {
    let (port, path) = {
        let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
        s.state = AudioBoxState::Opening;
        s.indexing = (0, 0);
        s.progress = 0.0;
        (Arc::clone(&s.port), s.path.clone())
    };
    notify(inner);
    let inner_cb = Arc::clone(inner);
    let alive_cb = alive.clone();
    port.probe(
        &path,
        Box::new(move |probe: Result<MediaProbe, AudioFailure>| {
            if !is_current(&inner_cb, &alive_cb, request) {
                return;
            }
            match probe {
                Err(f) => {
                    match f.stage {
                        AudioStage::Indexer => {
                            log_msg(
                                &inner_cb,
                                &format!("Indexing error occurred: {}", f.message),
                                LogLevel::Debug,
                            );
                        }
                        AudioStage::Host => {
                            let p = inner_cb
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .path
                                .clone();
                            log_msg(
                                &inner_cb,
                                &format!("Cannot open audio {p}"),
                                LogLevel::Shown,
                            );
                        }
                        _ => {}
                    }
                    fail(&inner_cb, f.error);
                }
                Ok(probe) => choose(&inner_cb, &alive_cb, request, probe),
            }
        }),
    );
}

fn choose(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64, probe: MediaProbe) {
    if probe.audio.is_empty() {
        fail(inner, SourceError::Unsupported);
        return;
    }
    let (settings_fn, chooser) = {
        let s = inner.lock().unwrap_or_else(|e| e.into_inner());
        (s.settings.clone(), s.chooser.clone())
    };
    let accepted = settings_fn.map_or_else(Vec::new, |f| f().accepted_streams);
    let choice = legacy_audio_track_choice(&probe.audio, &accepted);
    if let Some(track) = choice.track {
        open_track(inner, alive, request, track);
        return;
    }
    let Some(chooser) = chooser else {
        open_track(inner, alive, request, choice.row_tracks[0]);
        return;
    };
    {
        let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
        s.choosing = true;
    }
    notify(inner);
    let inner_cb = Arc::clone(inner);
    let alive_cb = alive.clone();
    let tracks = choice.row_tracks;
    chooser(
        choice.rows,
        Box::new(move |row| {
            if !is_current(&inner_cb, &alive_cb, request) {
                return;
            }
            {
                let mut s = inner_cb.lock().unwrap_or_else(|e| e.into_inner());
                s.choosing = false;
            }
            let Some(row) = row else {
                inner_cb.lock().unwrap_or_else(|e| e.into_inner()).declined = true;
                fail(&inner_cb, SourceError::Cancelled);
                return;
            };
            if row < 0 || (row as usize) >= tracks.len() {
                inner_cb.lock().unwrap_or_else(|e| e.into_inner()).declined = true;
                fail(&inner_cb, SourceError::Cancelled);
                return;
            }
            open_track(&inner_cb, &alive_cb, request, tracks[row as usize]);
        }),
    );
}

fn open_track(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64, track: i32) {
    let (port, path, index) = {
        let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
        s.track = track;
        let settings = s
            .settings
            .as_ref()
            .map_or_else(AudioCacheSettings::default, |f| f());
        let index = if s.from_video && !s.video_index_file.is_empty() {
            s.video_index_file.clone()
        } else if settings.index_dir.as_os_str().is_empty() {
            String::new()
        } else {
            index_file(&settings.index_dir, &s.path, track)
                .to_string_lossy()
                .into_owned()
        };
        (Arc::clone(&s.port), s.path.clone(), index)
    };

    let inner_prog = Arc::clone(inner);
    let alive_prog = alive.clone();
    let progress = Box::new(move |indexed: i64, total: i64| {
        if !is_current(&inner_prog, &alive_prog, request) {
            return;
        }
        let moved = {
            let mut s = inner_prog.lock().unwrap_or_else(|e| e.into_inner());
            let moved =
                progress_permille(s.indexing.0, s.indexing.1) != progress_permille(indexed, total);
            s.indexing = (indexed, total);
            moved
        };
        if moved {
            notify(&inner_prog);
        }
    });

    let inner_done = Arc::clone(inner);
    let alive_done = alive.clone();
    let done = Box::new(move |opened: Result<DisplayAudioOpened, AudioFailure>| {
        if !is_current(&inner_done, &alive_done, request) {
            return;
        }
        match opened {
            Err(f) => {
                match f.stage {
                    AudioStage::Indexer => log_msg(
                        &inner_done,
                        &format!("Indexing error occurred: {}", f.message),
                        LogLevel::Debug,
                    ),
                    AudioStage::Indexing => {
                        if f.error != SourceError::Cancelled {
                            log_msg(
                                &inner_done,
                                &format!("Indexing error occurred: {}", f.message),
                                LogLevel::Shown,
                            );
                        }
                    }
                    AudioStage::Source => log_msg(
                        &inner_done,
                        &format!(
                            "An error occurred when creating audio source: {}",
                            f.message
                        ),
                        LogLevel::Shown,
                    ),
                    AudioStage::Convert => log_msg(
                        &inner_done,
                        &format!("An error occurred when converting audio: {}", f.message),
                        LogLevel::Shown,
                    ),
                    AudioStage::Read => {}
                    AudioStage::Host => {
                        if matches!(
                            f.error,
                            SourceError::HelperLost
                                | SourceError::MissingDependency
                                | SourceError::Busy
                                | SourceError::BackendFailure
                        ) {
                            let p = inner_done
                                .lock()
                                .unwrap_or_else(|e| e.into_inner())
                                .path
                                .clone();
                            log_msg(
                                &inner_done,
                                &format!("Cannot open audio {p}"),
                                LogLevel::Shown,
                            );
                        }
                    }
                }
                fail(&inner_done, f.error);
            }
            Ok(opened) => {
                let video_new_index = inner_done
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .video_new_index;
                handle_opened(
                    &inner_done,
                    &alive_done,
                    request,
                    opened.info,
                    opened.new_index || video_new_index,
                );
            }
        }
    });

    port.open_display_audio(&path, track, &index, progress, done);
}

fn handle_opened(
    inner: &Arc<Mutex<Inner>>,
    alive: &Weak<()>,
    request: u64,
    info: AudioInfo,
    new_index: bool,
) {
    if info.format != SampleFormat::S16
        || info.channels < 1
        || info.channels > 2
        || info.sample_rate <= 0
    {
        let p = inner.lock().unwrap_or_else(|e| e.into_inner()).path.clone();
        log_msg(inner, &format!("Cannot open audio {p}"), LogLevel::Shown);
        fail(inner, SourceError::BackendFailure);
        return;
    }

    let (settings, path, track) = {
        let s = inner.lock().unwrap_or_else(|e| e.into_inner());
        let settings = s
            .settings
            .as_ref()
            .map_or_else(AudioCacheSettings::default, |f| f());
        (settings, s.path.clone(), s.track)
    };

    let mut delay =
        (f64::from(info.sample_rate) * (f64::from(settings.delay_ms) / 1000.0)).round() as i64;
    if delay.abs() >= info.sample_count {
        if delay != 0 {
            log_msg(
                inner,
                "Delay failed, it's longer than audio duration time",
                LogLevel::Warning,
            );
        }
        delay = 0;
    }
    let sample_count = info.sample_count - (-delay).max(0);
    let ram = settings.ram;
    let mut reused = false;
    let mut cache_file = PathBuf::new();

    let store: Box<dyn AudioStore> = if ram {
        ram_audio_store(info.channels)
    } else {
        cache_file = settings
            .cache_dir
            .join(audio_cache_name(&path, track, info.channels, delay));
        if !new_index && cache_file.exists() {
            match cached_audio_store(&cache_file, info.channels) {
                Some(s) => {
                    reused = true;
                    s
                }
                None => {
                    fail(inner, SourceError::BackendFailure);
                    return;
                }
            }
        } else {
            match disk_audio_store(&cache_file, info.channels) {
                Ok(s) => s,
                Err(err_path) => {
                    log_msg(
                        inner,
                        &format!("Cannot create the audio cache {err_path}"),
                        LogLevel::Shown,
                    );
                    fail(inner, SourceError::BackendFailure);
                    return;
                }
            }
        }
    };

    let audio = Arc::new(DisplayAudio::new(
        info.sample_rate,
        sample_count,
        Some(store),
    ));
    let source_frame = (-delay).max(0);
    let source_end = sample_count + source_frame;
    let decode_end = sample_count;
    let silence = delay.max(0);
    let blocks =
        ((sample_count * 2 * i64::from(info.channels)) / AudioBox::RAM_BLOCK_BYTES) as i32 + 1;

    {
        let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
        s.channels = info.channels;
        s.delay = delay;
        s.ram = ram;
        s.reused = reused;
        s.cache_file = cache_file.clone();
        s.audio = Some(Arc::clone(&audio));
        s.source_frame = source_frame;
        s.source_end = source_end;
        s.decode_end = decode_end;
        s.silence = silence;
        s.written = 0;
        s.block = 0;
        s.blocks = blocks;
        s.progress = 0.0;
        s.state = AudioBoxState::Loading;
    }

    if reused {
        notify(inner);
        scan_next(inner, alive, request);
        return;
    }

    if !ram && silence > 0 && !audio.append_silence(silence, info.channels) {
        log_msg(
            inner,
            &format!("Cannot write the audio cache {}", cache_file.display()),
            LogLevel::Shown,
        );
        fail(inner, SourceError::BackendFailure);
        return;
    }
    notify(inner);
    read_next(inner, alive, request);
}

fn scan_next(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64) {
    let (audio, defer) = {
        let s = inner.lock().unwrap_or_else(|e| e.into_inner());
        (s.audio.clone(), s.defer.clone())
    };
    let Some(audio) = audio else {
        return;
    };
    if !audio.scan_stored(AudioBox::BLOCK_FRAMES) {
        mark_ready(inner);
        return;
    }
    let inner_cb = Arc::clone(inner);
    let alive_cb = alive.clone();
    let step: DeferStepFn = Box::new(move || {
        if is_current(&inner_cb, &alive_cb, request) {
            scan_next(&inner_cb, &alive_cb, request);
        }
    });
    if let Some(defer) = defer {
        defer(step);
    } else {
        step();
    }
}

fn mark_ready(inner: &Arc<Mutex<Inner>>) {
    let audio = {
        let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
        let audio = s.audio.clone();
        if let Some(ref a) = audio {
            a.finish();
        }
        s.progress = 1.0;
        s.state = AudioBoxState::Ready;
        audio
    };
    let _ = audio;
    notify(inner);
}

fn read_next(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64) {
    loop {
        let action = {
            let mut s = inner.lock().unwrap_or_else(|e| e.into_inner());
            if s.ram {
                if s.block >= s.blocks {
                    None
                } else {
                    let frame_bytes = 2 * i64::from(s.channels);
                    let sample_count = s.audio.as_ref().map_or(0, |a| a.sample_count());
                    let end = sample_count * frame_bytes;
                    let size = AudioBox::RAM_BLOCK_BYTES.min(end - s.written * frame_bytes);
                    let frames = size / frame_bytes;
                    let silent = (s.silence - s.written).clamp(0, frames);
                    if silent > 0 {
                        let ok = s
                            .audio
                            .as_ref()
                            .is_some_and(|a| a.append_silence(silent, s.channels));
                        if !ok {
                            drop(s);
                            log_msg(
                                inner,
                                "Not enough memory to cache the audio",
                                LogLevel::Shown,
                            );
                            fail(inner, SourceError::BackendFailure);
                            return;
                        }
                    }
                    s.written += silent;
                    if frames > silent {
                        Some((s.source_frame, frames - silent))
                    } else {
                        s.progress = if s.blocks > 1 {
                            s.block as f32 / (s.blocks - 1) as f32
                        } else {
                            1.0
                        };
                        s.block += 1;
                        Some((-1, 0))
                    }
                }
            } else if s.source_frame >= s.source_end {
                None
            } else {
                let count = AudioBox::BLOCK_FRAMES.min(s.source_end - s.source_frame);
                Some((s.source_frame, count))
            }
        };

        match action {
            None => {
                mark_ready(inner);
                return;
            }
            Some((-1, 0)) => {
                notify(inner);
            }
            Some((start, count)) => {
                read_source(inner, alive, request, start, count);
                return;
            }
        }
    }
}

fn read_source(inner: &Arc<Mutex<Inner>>, alive: &Weak<()>, request: u64, start: i64, count: i64) {
    let (port, read) = {
        let s = inner.lock().unwrap_or_else(|e| e.into_inner());
        let decode = (s.decode_end - start).clamp(0, count);
        (
            Arc::clone(&s.port),
            BlockRead {
                start,
                frames: count,
                decode,
                fresh: s.ram,
            },
        )
    };
    let inner_cb = Arc::clone(inner);
    let alive_cb = alive.clone();
    port.display_audio(
        read,
        Box::new(move |block: Result<AudioBlock, AudioFailure>| {
            if !is_current(&inner_cb, &alive_cb, request) {
                return;
            }
            let (channels, audio, ram, path, cache_file) = {
                let s = inner_cb.lock().unwrap_or_else(|e| e.into_inner());
                (
                    s.channels,
                    s.audio.clone(),
                    s.ram,
                    s.path.clone(),
                    s.cache_file.clone(),
                )
            };
            let Some(audio) = audio else {
                return;
            };
            let bytes = (count as usize) * (channels as usize) * 2;
            let kept = match block {
                Ok(b) => {
                    if b.channels != channels || b.count != count || b.samples.len() != bytes {
                        log_msg(
                            &inner_cb,
                            &format!("Cannot open audio {path}"),
                            LogLevel::Shown,
                        );
                        fail(&inner_cb, SourceError::BackendFailure);
                        return;
                    }
                    let samples = bytes_to_i16(&b.samples);
                    audio.append_frames(&samples, count, channels)
                }
                Err(f) if f.stage == AudioStage::Read || f.error == SourceError::EndOfStream => {
                    log_msg(
                        &inner_cb,
                        &format!("error audio{}", f.message),
                        LogLevel::Debug,
                    );
                    if f.samples.len() == bytes {
                        let samples = bytes_to_i16(&f.samples);
                        audio.append_frames(&samples, count, channels)
                    } else {
                        audio.append_silence(count, channels)
                    }
                }
                Err(f) => {
                    if matches!(
                        f.error,
                        SourceError::HelperLost | SourceError::Busy | SourceError::BackendFailure
                    ) {
                        log_msg(
                            &inner_cb,
                            &format!("Cannot open audio {path}"),
                            LogLevel::Shown,
                        );
                    }
                    fail(&inner_cb, f.error);
                    return;
                }
            };
            if !kept {
                let msg = if ram {
                    "Not enough memory to cache the audio".to_owned()
                } else {
                    format!("Cannot write the audio cache {}", cache_file.display())
                };
                log_msg(&inner_cb, &msg, LogLevel::Shown);
                fail(&inner_cb, SourceError::BackendFailure);
                return;
            }
            {
                let mut s = inner_cb.lock().unwrap_or_else(|e| e.into_inner());
                s.source_frame += count;
                if s.ram {
                    s.written += count;
                    s.progress = if s.blocks > 1 {
                        s.block as f32 / (s.blocks - 1) as f32
                    } else {
                        1.0
                    };
                    s.block += 1;
                } else {
                    s.progress = s.source_frame as f32 / s.source_end as f32;
                }
            }
            notify(&inner_cb);
            read_next(&inner_cb, &alive_cb, request);
        }),
    );
}

fn bytes_to_i16(bytes: &[u8]) -> Vec<i16> {
    bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&c| i16::from_le_bytes(c))
        .collect()
}

#[cfg(test)]
mod tests {
    use std::collections::VecDeque;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::time::Duration;

    use super::*;
    use crate::port::{OpenedCallback, ProbedCallback, ProgressCallback, ReadCallback};

    struct FakePortState {
        probed_path: String,
        pending_probe: Option<ProbedCallback>,
        opened_path: String,
        opened_track: i32,
        opened_index_file: String,
        pending_progress: Option<ProgressCallback>,
        pending_open: Option<OpenedCallback>,
        reads: VecDeque<(i64, i64, ReadCallback, BlockRead)>,
        block_buffer: Vec<i16>,
        cancels: i32,
    }

    impl Default for FakePortState {
        fn default() -> Self {
            Self {
                probed_path: String::new(),
                pending_probe: None,
                opened_path: String::new(),
                opened_track: -1,
                opened_index_file: String::new(),
                pending_progress: None,
                pending_open: None,
                reads: VecDeque::new(),
                block_buffer: Vec::new(),
                cancels: 0,
            }
        }
    }

    struct FakePort {
        state: Mutex<FakePortState>,
    }

    impl FakePort {
        fn new() -> Self {
            Self {
                state: Mutex::new(FakePortState::default()),
            }
        }

        fn probed(&self, tracks: Vec<AudioTrack>, has_video: bool) {
            let cb = self.state.lock().unwrap().pending_probe.take().unwrap();
            cb(Ok(MediaProbe {
                has_video,
                audio: tracks,
            }));
        }

        fn probed_one_track(&self) {
            self.probed(
                vec![AudioTrack {
                    index: 1,
                    has_name: false,
                    has_language: false,
                    name: String::new(),
                    language: String::new(),
                    codec: "aac".into(),
                }],
                false,
            );
        }

        fn progress(&self, done: i64, total: i64) {
            let mut cb = self.state.lock().unwrap().pending_progress.take();
            if let Some(ref mut f) = cb {
                f(done, total);
            }
            self.state.lock().unwrap().pending_progress = cb;
        }

        fn opened(&self, channels: i32, sample_count: i64, new_index: bool) {
            let (cb, track) = {
                let mut s = self.state.lock().unwrap();
                s.block_buffer.clear();
                (s.pending_open.take().unwrap(), s.opened_track)
            };
            cb(Ok(DisplayAudioOpened {
                info: AudioInfo {
                    track,
                    format: SampleFormat::S16,
                    sample_rate: 48_000,
                    bits_per_sample: 16,
                    channels,
                    channel_layout: 0,
                    sample_count,
                    origin_microseconds: 0,
                },
                new_index,
            }));
        }

        fn fail_open(&self, error: SourceError, stage: AudioStage, message: &str) {
            let cb = self.state.lock().unwrap().pending_open.take().unwrap();
            cb(Err(AudioFailure {
                error,
                stage,
                message: message.into(),
                samples: Vec::new(),
            }));
        }

        fn answer(&self, value: i16, channels: i32, ramp_frames: bool) {
            let (start, count, cb, req) = self.state.lock().unwrap().reads.pop_front().unwrap();
            let total_samples = (count as usize) * (channels as usize);
            let buf = {
                let mut s = self.state.lock().unwrap();
                let target = if req.fresh {
                    vec![0i16; total_samples]
                } else {
                    if s.block_buffer.len() < total_samples {
                        s.block_buffer.resize(total_samples, 0);
                    }
                    s.block_buffer[..total_samples].to_vec()
                };
                let mut buf = target;
                let decode = req.decode.clamp(0, count);
                for i in 0..decode {
                    let v = if ramp_frames {
                        ((start + i) % 30_000) as i16
                    } else {
                        value
                    };
                    for c in 0..(channels as usize) {
                        buf[(i as usize) * (channels as usize) + c] = v;
                    }
                }
                // Match legacy FFMS2/BlockRead bug: zeroes S16 samples [decode * channels, frames), counting samples not frames.
                let zero_from = ((decode as usize) * (channels as usize)).min(total_samples);
                let zero_to = (count as usize).min(total_samples);
                if zero_from < zero_to {
                    buf[zero_from..zero_to].fill(0);
                }
                if !req.fresh {
                    s.block_buffer[..total_samples].copy_from_slice(&buf);
                }
                buf
            };
            let mut bytes = Vec::with_capacity(total_samples * 2);
            for sample in buf {
                bytes.extend_from_slice(&sample.to_le_bytes());
            }
            cb(Ok(AudioBlock {
                start,
                count,
                channels,
                samples: bytes,
            }));
        }

        fn fail_read(
            &self,
            mut failure: AudioFailure,
            channels: i32,
            decoded_prefix: i64,
            fill_value: i16,
        ) {
            let (_, count, cb, req) = self.state.lock().unwrap().reads.pop_front().unwrap();
            if failure.stage == AudioStage::Read && channels > 0 {
                let total_samples = (count as usize) * (channels as usize);
                let mut s = self.state.lock().unwrap();
                let mut buf = if req.fresh {
                    vec![0i16; total_samples]
                } else {
                    if s.block_buffer.len() < total_samples {
                        s.block_buffer.resize(total_samples, 0);
                    }
                    s.block_buffer[..total_samples].to_vec()
                };
                let prefix = (decoded_prefix.clamp(0, count) as usize) * (channels as usize);
                buf[..prefix].fill(fill_value);
                if !req.fresh {
                    s.block_buffer[..total_samples].copy_from_slice(&buf);
                }
                let mut bytes = Vec::with_capacity(total_samples * 2);
                for sample in buf {
                    bytes.extend_from_slice(&sample.to_le_bytes());
                }
                failure.samples = bytes;
            }
            cb(Err(failure));
        }
    }

    impl DisplayAudioPort for FakePort {
        fn probe(&self, path: &str, done: ProbedCallback) {
            let mut s = self.state.lock().unwrap();
            s.probed_path = path.to_owned();
            s.pending_probe = Some(done);
        }

        fn open_display_audio(
            &self,
            path: &str,
            track: i32,
            index_file: &str,
            progress: ProgressCallback,
            done: OpenedCallback,
        ) {
            let mut s = self.state.lock().unwrap();
            s.opened_path = path.to_owned();
            s.opened_track = track;
            s.opened_index_file = index_file.to_owned();
            s.pending_progress = Some(progress);
            s.pending_open = Some(done);
        }

        fn display_audio(&self, read: BlockRead, done: ReadCallback) {
            self.state
                .lock()
                .unwrap()
                .reads
                .push_back((read.start, read.frames, done, read));
        }

        fn cancel_display(&self) {
            let mut s = self.state.lock().unwrap();
            s.cancels += 1;
            s.pending_probe = None;
            s.pending_open = None;
            s.reads.clear();
        }
    }

    struct BoxFixture {
        dir: PathBuf,
        source: Arc<FakePort>,
        settings: Arc<Mutex<AudioCacheSettings>>,
        logged: Arc<Mutex<Vec<(String, LogLevel)>>>,
        audio_box: AudioBox,
    }

    impl BoxFixture {
        fn new(name: &str) -> Self {
            static SEQ: AtomicI32 = AtomicI32::new(1);
            let id = SEQ.fetch_add(1, Ordering::Relaxed);
            let dir = std::env::temp_dir().join(format!(
                "hikari-audio-box-{name}-{}-{id}",
                std::process::id()
            ));
            let _ = fs::remove_dir_all(&dir);
            let settings = Arc::new(Mutex::new(AudioCacheSettings {
                cache_dir: dir.join("cache"),
                index_dir: dir.join("indices"),
                ..Default::default()
            }));
            let source = Arc::new(FakePort::new());
            let logged = Arc::new(Mutex::new(Vec::new()));
            let audio_box = AudioBox::new(Arc::clone(&source) as Arc<dyn DisplayAudioPort>);
            let s_ref = Arc::clone(&settings);
            audio_box.set_settings(Some(Arc::new(move || s_ref.lock().unwrap().clone())));
            let l_ref = Arc::clone(&logged);
            audio_box.set_log(Some(Arc::new(move |msg, lvl| {
                l_ref.lock().unwrap().push((msg.to_owned(), lvl));
            })));
            Self {
                dir,
                source,
                settings,
                logged,
                audio_box,
            }
        }
    }

    impl Drop for BoxFixture {
        fn drop(&mut self) {
            self.audio_box.close();
            let _ = fs::remove_dir_all(&self.dir);
        }
    }

    fn at(audio: &DisplayAudio, i: i64) -> i16 {
        let mut s = [-1i16; 1];
        audio.read(i, &mut s);
        s[0]
    }

    // parity: AudioBox.OpensIndexesAndCachesOnDiskInBlocks
    #[test]
    fn opens_indexes_and_caches_on_disk_in_blocks() {
        let f = BoxFixture::new("disk");
        let changes = Arc::new(AtomicI32::new(0));
        let c_ref = Arc::clone(&changes);
        f.audio_box.set_observer(Some(Arc::new(move || {
            c_ref.fetch_add(1, Ordering::Relaxed);
        })));
        f.audio_box.open("/media/episode.mkv");
        assert_eq!(
            f.source.state.lock().unwrap().probed_path,
            "/media/episode.mkv"
        );
        assert_eq!(f.audio_box.state(), AudioBoxState::Opening);
        f.source.probed_one_track();
        {
            let s = f.source.state.lock().unwrap();
            assert_eq!(s.opened_path, "/media/episode.mkv");
            assert_eq!(s.opened_track, 1);
            assert_eq!(
                PathBuf::from(&s.opened_index_file),
                f.settings
                    .lock()
                    .unwrap()
                    .index_dir
                    .join(index_name("/media/episode.mkv", 1))
            );
        }
        f.source.progress(40, 100);
        assert_eq!(f.audio_box.indexing(), (40, 100));
        f.source.opened(2, 400_000, true);
        assert_eq!(f.audio_box.state(), AudioBoxState::Loading);
        let file = f.settings.lock().unwrap().cache_dir.join(audio_cache_name(
            "/media/episode.mkv",
            1,
            2,
            0,
        ));
        assert_eq!(f.audio_box.cache_file(), file);
        let mut part = file.as_os_str().to_os_string();
        part.push(".part");
        let part = PathBuf::from(part);
        assert!(part.exists());
        {
            let s = f.source.state.lock().unwrap();
            assert_eq!(s.reads.len(), 1);
            let r = &s.reads[0];
            assert_eq!(r.0, 0);
            assert_eq!(r.1, 332_768);
            assert_eq!(r.3.decode, 332_768);
            assert!(!r.3.fresh);
        }
        f.source.answer(-3, 2, false);
        assert_eq!(f.audio_box.progress(), 332_768.0 / 400_000.0);
        {
            let s = f.source.state.lock().unwrap();
            assert_eq!(s.reads.len(), 1);
            assert_eq!(s.reads[0].0, 332_768);
            assert_eq!(s.reads[0].1, 400_000 - 332_768);
        }
        assert!(!f.audio_box.audio().unwrap().has_peaks());
        f.source.answer(100, 2, false);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        assert_eq!(f.audio_box.progress(), 1.0);
        let audio = f.audio_box.audio().unwrap();
        assert!(audio.has_peaks());
        assert_eq!(at(&audio, 332_767), -3);
        assert_eq!(at(&audio, 332_768), 100);
        assert_eq!(at(&audio, 400_000), 0);
        assert!(changes.load(Ordering::Relaxed) > 4);
        drop(audio);
        f.audio_box.close();
        assert!(!part.exists());
        assert_eq!(fs::metadata(&file).unwrap().len(), 400_000 * 4);
        assert!(f.logged.lock().unwrap().is_empty());
    }

    // parity: AudioBox.AnIncompleteDiskCacheIsRemoved
    #[test]
    fn an_incomplete_disk_cache_is_removed() {
        let f = BoxFixture::new("incomplete");
        f.audio_box.open("/media/a.wav");
        f.source.probed_one_track();
        f.source.opened(1, 1_000_000, true);
        f.source.answer(5, 1, false);
        let file = f.audio_box.cache_file();
        let mut part_os = file.as_os_str().to_os_string();
        part_os.push(".part");
        let part = PathBuf::from(part_os);
        assert!(part.exists());
        f.audio_box.close();
        assert_eq!(f.source.state.lock().unwrap().cancels, 1);
        assert!(!part.exists());
        assert!(!file.exists());
    }

    // parity: AudioBox.RamCacheReadsFourMebibyteBlocks
    #[test]
    fn ram_cache_reads_four_mebibyte_blocks() {
        let f = BoxFixture::new("ram");
        f.settings.lock().unwrap().ram = true;
        f.audio_box.open("/media/a.mkv");
        f.source.probed_one_track();
        f.source.opened(2, 1_500_000, true);
        assert!(f.audio_box.cache_file().as_os_str().is_empty());
        {
            let s = f.source.state.lock().unwrap();
            assert_eq!(s.reads.len(), 1);
            assert_eq!(s.reads[0].0, 0);
            assert_eq!(s.reads[0].1, 1_048_576);
            assert!(s.reads[0].3.fresh);
        }
        f.source.answer(0, 2, true);
        assert_eq!(f.audio_box.progress(), 0.0);
        {
            let s = f.source.state.lock().unwrap();
            assert_eq!(s.reads[0].0, 1_048_576);
            assert_eq!(s.reads[0].1, 1_500_000 - 1_048_576);
        }
        f.source.answer(0, 2, true);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        assert_eq!(f.audio_box.progress(), 1.0);
        assert_eq!(
            at(&f.audio_box.audio().unwrap(), 1_048_577),
            (1_048_577 % 30_000) as i16
        );
        assert!(!f.settings.lock().unwrap().cache_dir.exists());
    }

    // parity: AudioBox.DelayShiftsTheAudioAsLegacyCachesIt
    #[test]
    fn delay_shifts_the_audio_as_legacy_caches_it() {
        {
            let f = BoxFixture::new("delay-plus");
            f.settings.lock().unwrap().delay_ms = 100;
            f.audio_box.open("/media/a.mkv");
            f.source.probed_one_track();
            f.source.opened(1, 10_000, true);
            assert_eq!(f.audio_box.delay_frames(), 4800);
            assert_eq!(
                f.audio_box
                    .cache_file()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap(),
                audio_cache_name("/media/a.mkv", 1, 1, 4800)
            );
            assert_eq!(f.audio_box.audio().unwrap().sample_count(), 10_000);
            assert_eq!(f.source.state.lock().unwrap().reads[0].0, 0);
            assert_eq!(f.source.state.lock().unwrap().reads[0].1, 10_000);
            f.source.answer(0, 1, true);
            let audio = f.audio_box.audio().unwrap();
            assert_eq!(at(&audio, 4799), 0);
            assert_eq!(at(&audio, 4800), 0);
            assert_eq!(at(&audio, 4801), 1);
            assert_eq!(at(&audio, 9999), 5199);
            assert_eq!(at(&audio, 10_000), 0);
        }
        {
            let f = BoxFixture::new("delay-minus");
            f.settings.lock().unwrap().delay_ms = -100;
            f.audio_box.open("/media/a.mkv");
            f.source.probed_one_track();
            f.source.opened(1, 10_000, true);
            assert_eq!(
                f.audio_box
                    .cache_file()
                    .file_name()
                    .unwrap()
                    .to_str()
                    .unwrap(),
                audio_cache_name("/media/a.mkv", 1, 1, -4800)
            );
            assert_eq!(f.audio_box.audio().unwrap().sample_count(), 5200);
            {
                let s = f.source.state.lock().unwrap();
                assert_eq!(s.reads[0].0, 4800);
                assert_eq!(s.reads[0].1, 5200);
                assert_eq!(s.reads[0].3.decode, 400);
            }
            f.source.answer(0, 1, true);
            assert_eq!(f.audio_box.progress(), 1.0);
            let audio = f.audio_box.audio().unwrap();
            assert_eq!(at(&audio, 0), 4800);
            assert_eq!(at(&audio, 399), 5199);
            assert_eq!(at(&audio, 400), 0);
            assert_eq!(at(&audio, 5199), 0);
        }
        {
            let f = BoxFixture::new("delay-minus-stereo");
            f.settings.lock().unwrap().delay_ms = -3000;
            f.audio_box.open("/media/a.mkv");
            f.source.probed_one_track();
            f.source.opened(2, 700_000, true);
            assert_eq!(f.audio_box.audio().unwrap().sample_count(), 556_000);
            assert_eq!(f.source.state.lock().unwrap().reads[0].3.decode, 332_768);
            f.source.answer(0, 2, true);
            {
                let second = f.source.state.lock().unwrap().reads[0].3;
                assert_eq!(second.start, 476_768);
                assert_eq!(second.frames, 700_000 - 476_768);
                assert_eq!(second.decode, 556_000 - 476_768);
            }
            f.source.answer(0, 2, true);
            assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
            let audio = f.audio_box.audio().unwrap();
            assert_eq!(
                at(&audio, 332_768 + 50_000),
                ((476_768 + 50_000) % 30_000) as i16
            );
            assert_eq!(
                at(&audio, 332_768 + 79_231),
                ((476_768 + 79_231) % 30_000) as i16
            );
            assert_eq!(at(&audio, 332_768 + 79_232), 0);
            assert_eq!(at(&audio, 332_768 + 111_615), 0);
            assert_eq!(
                at(&audio, 332_768 + 111_616),
                ((144_000 + 111_616) % 30_000) as i16
            );
            assert_eq!(
                at(&audio, 556_000 - 1),
                ((144_000 + 223_231) % 30_000) as i16
            );
        }
        {
            let f = BoxFixture::new("delay-ram");
            f.settings.lock().unwrap().ram = true;
            f.settings.lock().unwrap().delay_ms = 100;
            f.audio_box.open("/media/a.mkv");
            f.source.probed_one_track();
            f.source.opened(1, 10_000, true);
            assert_eq!(f.source.state.lock().unwrap().reads[0].0, 0);
            assert_eq!(f.source.state.lock().unwrap().reads[0].1, 5200);
            f.source.answer(0, 1, true);
            assert_eq!(at(&f.audio_box.audio().unwrap(), 4801), 1);
            assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        }
        {
            let f = BoxFixture::new("delay-long");
            f.settings.lock().unwrap().delay_ms = 1000;
            f.audio_box.open("/media/a.mkv");
            f.source.probed_one_track();
            f.source.opened(1, 48_000, true);
            assert_eq!(f.audio_box.delay_frames(), 0);
            let logged = f.logged.lock().unwrap();
            assert_eq!(logged.len(), 1);
            assert_eq!(
                logged[0],
                (
                    "Delay failed, it's longer than audio duration time".to_owned(),
                    LogLevel::Warning
                )
            );
        }
    }

    // parity: AudioBox.AFailedDiskBlockKeepsWhatTheBlockBufferHeldAsLegacyCachesIt
    #[test]
    fn a_failed_disk_block_keeps_what_the_block_buffer_held_as_legacy_caches_it() {
        let f = BoxFixture::new("failed-block");
        f.audio_box.open("/media/a.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 800_000, true);
        f.source.answer(0, 1, true);
        f.source.fail_read(
            AudioFailure {
                error: SourceError::BackendFailure,
                stage: AudioStage::Read,
                message: "decode broke".into(),
                samples: Vec::new(),
            },
            1,
            1000,
            77,
        );
        f.source.answer(9, 1, false);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let audio = f.audio_box.audio().unwrap();
        assert_eq!(at(&audio, 332_767), (332_767 % 30_000) as i16);
        assert_eq!(at(&audio, 332_768), 77);
        assert_eq!(at(&audio, 332_768 + 999), 77);
        assert_eq!(at(&audio, 332_768 + 1000), 1000);
        assert_eq!(at(&audio, 332_768 + 1234), 1234);
        assert_eq!(at(&audio, 2 * 332_768), 9);
        assert_eq!(
            *f.logged.lock().unwrap(),
            vec![("error audiodecode broke".to_owned(), LogLevel::Debug)]
        );

        f.audio_box.open("/media/first.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 1000, true);
        f.source.fail_read(
            AudioFailure {
                error: SourceError::BackendFailure,
                stage: AudioStage::Read,
                message: "x".into(),
                samples: Vec::new(),
            },
            0,
            0,
            0,
        );
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        assert_eq!(at(&f.audio_box.audio().unwrap(), 10), 0);

        f.audio_box.open("/media/b.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 400_000, true);
        f.source.fail_read(
            AudioFailure {
                error: SourceError::HelperLost,
                stage: AudioStage::Host,
                message: String::new(),
                samples: Vec::new(),
            },
            0,
            0,
            0,
        );
        assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
        assert_eq!(f.audio_box.error(), Some(SourceError::HelperLost));
        assert_eq!(
            f.logged.lock().unwrap().last().unwrap().0,
            "Cannot open audio /media/b.mkv"
        );
    }

    // parity: AudioBox.AFailedRamBlockKeepsTheDecodedFramesAndIsSilenceAfter
    #[test]
    fn a_failed_ram_block_keeps_the_decoded_frames_and_is_silence_after() {
        let f = BoxFixture::new("failed-ram-block");
        f.settings.lock().unwrap().ram = true;
        f.audio_box.open("/media/a.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 3_000_000, true);
        f.source.answer(7, 1, false);
        f.source.fail_read(
            AudioFailure {
                error: SourceError::BackendFailure,
                stage: AudioStage::Read,
                message: "decode broke".into(),
                samples: Vec::new(),
            },
            1,
            500,
            5,
        );
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let audio = f.audio_box.audio().unwrap();
        assert_eq!(at(&audio, 2_097_151), 7);
        assert_eq!(at(&audio, 2_097_152), 5);
        assert_eq!(at(&audio, 2_097_651), 5);
        assert_eq!(at(&audio, 2_097_652), 0);
        assert_eq!(at(&audio, 2_999_999), 0);
    }

    // parity: AudioBox.ACacheIsReusedOnlyWithAnIndexReadFromItsFile
    #[test]
    fn a_cache_is_reused_only_with_an_index_read_from_its_file() {
        let f = BoxFixture::new("reuse");
        f.audio_box.open("/media/ep.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 400_000, true);
        f.source.answer(0, 1, true);
        f.source.answer(0, 1, true);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let file = f.audio_box.cache_file();
        f.audio_box.close();
        assert!(file.exists());

        let deferred: Arc<Mutex<Vec<DeferStepFn>>> = Arc::new(Mutex::new(Vec::new()));
        let d_ref = Arc::clone(&deferred);
        f.audio_box.set_defer(Some(Arc::new(move |step| {
            d_ref.lock().unwrap().push(step);
        })));
        f.audio_box.open("/media/ep.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 400_000, false);
        assert!(f.audio_box.cache_reused());
        assert_eq!(f.audio_box.cache_file(), file);
        assert!(f.source.state.lock().unwrap().reads.is_empty());
        assert_eq!(f.audio_box.state(), AudioBoxState::Loading);
        let step = {
            let mut list = deferred.lock().unwrap();
            assert_eq!(list.len(), 1);
            list.remove(0)
        };
        step();
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let audio = f.audio_box.audio().unwrap();
        assert!(audio.has_peaks());
        assert_eq!(at(&audio, 350_000), (350_000 % 30_000) as i16);
        assert_eq!(audio.peak_range(0, 256).map(|(_, hi)| hi), Some(255));
        drop(audio);
        f.audio_box.close();
        assert!(file.exists());

        f.audio_box.set_defer(None);
        f.audio_box.open("/media/ep.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 400_000, true);
        assert!(!f.audio_box.cache_reused());
        assert!(!file.exists());
        assert_eq!(f.source.state.lock().unwrap().reads.len(), 1);
        f.audio_box.close();

        f.settings.lock().unwrap().ram = true;
        f.audio_box.open("/media/ep.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 400_000, false);
        assert!(!f.audio_box.cache_reused());
        assert_eq!(f.source.state.lock().unwrap().reads.len(), 1);
    }

    // parity: AudioBox.FailuresLogLegacyMessages
    #[test]
    fn failures_log_legacy_messages() {
        let cases = [
            (
                SourceError::BackendFailure,
                AudioStage::Indexing,
                Some(("Indexing error occurred: boom", LogLevel::Shown)),
            ),
            (SourceError::Cancelled, AudioStage::Indexing, None),
            (
                SourceError::Unsupported,
                AudioStage::Source,
                Some((
                    "An error occurred when creating audio source: boom",
                    LogLevel::Shown,
                )),
            ),
            (
                SourceError::Unsupported,
                AudioStage::Convert,
                Some((
                    "An error occurred when converting audio: boom",
                    LogLevel::Shown,
                )),
            ),
            (
                SourceError::InvalidInput,
                AudioStage::Indexer,
                Some(("Indexing error occurred: boom", LogLevel::Debug)),
            ),
        ];
        for (err, stage, expected) in cases {
            let f = BoxFixture::new("messages");
            f.audio_box.open("/media/a.mkv");
            f.source.probed_one_track();
            f.source.fail_open(err, stage, "boom");
            assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
            assert_eq!(f.audio_box.error(), Some(err));
            let logged = f.logged.lock().unwrap();
            match expected {
                Some((msg, lvl)) => {
                    assert_eq!(logged.len(), 1);
                    assert_eq!(logged[0], (msg.to_owned(), lvl));
                }
                None => assert!(logged.is_empty()),
            }
        }
        let f = BoxFixture::new("probe");
        f.audio_box.open("/media/missing.wav");
        let cb = f.source.state.lock().unwrap().pending_probe.take().unwrap();
        cb(Err(AudioFailure {
            error: SourceError::InvalidInput,
            stage: AudioStage::Indexer,
            message: "Can't open".into(),
            samples: Vec::new(),
        }));
        assert_eq!(
            f.logged.lock().unwrap()[0],
            (
                "Indexing error occurred: Can't open".to_owned(),
                LogLevel::Debug
            )
        );
        f.audio_box.open("/media/video-only.mkv");
        f.source.probed(Vec::new(), true);
        assert_eq!(f.audio_box.error(), Some(SourceError::Unsupported));
        assert_eq!(f.logged.lock().unwrap().len(), 1);
    }

    // parity: AudioBox.AnUnwritableCacheEndsTheOpen
    #[test]
    fn an_unwritable_cache_ends_the_open() {
        let f = BoxFixture::new("unwritable");
        let cache_dir = f.settings.lock().unwrap().cache_dir.clone();
        fs::create_dir_all(&cache_dir).unwrap();
        let blocker = cache_dir.join("file");
        fs::write(&blocker, b"x").unwrap();
        f.settings.lock().unwrap().cache_dir = blocker.clone();
        f.audio_box.open("/media/a.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 1000, true);
        assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
        let logged = f.logged.lock().unwrap();
        assert_eq!(logged.len(), 1);
        assert!(logged[0].0.starts_with("Cannot create the audio cache "));
        f.settings.lock().unwrap().cache_dir = cache_dir;
    }

    // parity: AudioTracks.LegacyChoiceAndChooserRows
    #[test]
    fn audio_tracks_legacy_choice_and_chooser_rows() {
        let tracks = vec![
            AudioTrack {
                index: 1,
                has_name: true,
                has_language: true,
                name: "Main".into(),
                language: "jpn".into(),
                codec: "aac".into(),
            },
            AudioTrack {
                index: 2,
                has_name: false,
                has_language: true,
                name: String::new(),
                language: "Commentary [eng]".into(),
                codec: "ac3".into(),
            },
            AudioTrack {
                index: 3,
                has_name: false,
                has_language: false,
                name: String::new(),
                language: String::new(),
                codec: "flac".into(),
            },
            AudioTrack {
                index: 4,
                has_name: true,
                has_language: true,
                name: "Dub".into(),
                language: "pol".into(),
                codec: "opus".into(),
            },
        ];
        let ask = legacy_audio_track_choice(&tracks, &[]);
        assert_eq!(ask.track, None);
        assert_eq!(
            ask.rows,
            vec![
                "1: Main [jpn] (aac)",
                "2: eng (ac3)",
                "3: Untitled (flac)",
                "4: Dub [pol] (opus)"
            ]
        );
        assert_eq!(ask.row_tracks, vec![1, 2, 3, 4]);
        assert_eq!(
            legacy_audio_track_choice(&tracks, &["POL".into(), "eng".into()]).track,
            Some(4)
        );
        assert_eq!(
            legacy_audio_track_choice(&tracks, &["eng".into(), "pol".into()]).track,
            Some(2)
        );
        assert!(
            legacy_audio_track_choice(&tracks, &["eng".into()])
                .rows
                .is_empty()
        );
        assert_eq!(
            legacy_audio_track_choice(&tracks, &["ger".into()]).track,
            None
        );

        let named = vec![
            AudioTrack {
                index: 0,
                has_name: false,
                has_language: true,
                name: String::new(),
                language: "Commentary [eng]".into(),
                codec: "ac3".into(),
            },
            AudioTrack {
                index: 5,
                has_name: true,
                has_language: true,
                name: String::new(),
                language: "xy[ger]".into(),
                codec: "aac".into(),
            },
            AudioTrack {
                index: 6,
                has_name: true,
                has_language: true,
                name: String::new(),
                language: "x[ger]".into(),
                codec: "aac".into(),
            },
        ];
        assert_eq!(
            legacy_audio_track_choice(&named, &[]).rows,
            vec!["0: eng (ac3)", "5: xy [ger] (aac)", "6:  [ger] (aac)"]
        );
        assert_eq!(
            legacy_audio_track_choice(&tracks[2..3], &["eng".into()]).track,
            Some(3)
        );
        assert_eq!(legacy_audio_track_choice(&[], &[]).track, None);
        assert_eq!(legacy_accepted_streams("eng;;pol;"), vec!["eng", "pol"]);
        assert_eq!(
            legacy_index_name("C:\\media\\ep.01.mkv", 2),
            "ep.01_2.ffindex"
        );
        assert_eq!(legacy_index_name("/media/clip.mp4", -1), "clip_-1.ffindex");
    }

    // parity: AudioBox.SameNamedVideosInOtherFoldersGetTheirOwnIndexAndCache
    #[test]
    fn same_named_videos_in_other_folders_get_their_own_index_and_cache() {
        assert_ne!(
            index_name("/raws/Show - 01.mkv", 1),
            index_name("/encode/Show - 01.mkv", 1)
        );
        assert_ne!(
            audio_cache_name("/raws/Show - 01.mkv", 1, 2, 0),
            audio_cache_name("/encode/Show - 01.mkv", 1, 2, 0)
        );
        assert_eq!(
            index_name("/raws/Show - 01.mkv", 1),
            index_name("/raws/Show - 01.mp4", 1)
        );
        assert_eq!(
            index_name("C:\\raws\\ep.01.mkv", 2),
            index_name("C:/raws/ep.01.mkv", 2)
        );
        assert!(index_name("/raws/ep.01.mkv", 2).starts_with("ep.01_"));
        assert!(index_name("/raws/ep.01.mkv", 2).ends_with("_2.ffindex"));
        assert!(
            audio_cache_name("/raws/ep.01.mkv", 2, 2, -4800).ends_with("_track2_2ch_-4800.w64")
        );
    }

    // parity: AudioBox.AnIndexFileUnderItsLegacyNameIsCopiedToItsOwnName
    #[test]
    fn an_index_file_under_its_legacy_name_is_copied_to_its_own_name() {
        let dir = std::env::temp_dir().join(format!("hikari-legacy-index-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let legacy = dir.join(legacy_index_name("/raws/ep.mkv", 1));
        fs::write(&legacy, b"index bytes").unwrap();
        let written =
            fs::metadata(&legacy).unwrap().modified().unwrap() - Duration::from_secs(3600);
        OpenOptions::new()
            .write(true)
            .open(&legacy)
            .unwrap()
            .set_modified(written)
            .unwrap();
        let written = fs::metadata(&legacy).unwrap().modified().unwrap();

        let file = index_file(&dir, "/raws/ep.mkv", 1);
        assert_eq!(file, dir.join(index_name("/raws/ep.mkv", 1)));
        assert!(file.exists());
        assert_eq!(
            fs::metadata(&file).unwrap().len(),
            fs::metadata(&legacy).unwrap().len()
        );
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), written);
        assert!(legacy.exists());

        fs::write(&file, b"newer").unwrap();
        assert_eq!(index_file(&dir, "/raws/ep.mkv", 1), file);
        assert_eq!(fs::metadata(&file).unwrap().len(), 5);
        let absent = index_file(&dir, "/raws/other.mkv", 1);
        assert!(!absent.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    // parity: AudioBox.TheChooserPicksTheTrack
    #[test]
    fn the_chooser_picks_the_track() {
        let f = BoxFixture::new("chooser");
        let shown: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let answer: Arc<Mutex<Option<ChooserAnswerFn>>> = Arc::new(Mutex::new(None));
        let sh_ref = Arc::clone(&shown);
        let ans_ref = Arc::clone(&answer);
        f.audio_box.set_chooser(Some(Arc::new(move |rows, a| {
            *sh_ref.lock().unwrap() = rows;
            *ans_ref.lock().unwrap() = Some(a);
        })));
        let tracks = vec![
            AudioTrack {
                index: 1,
                has_name: true,
                has_language: false,
                name: "A".into(),
                language: String::new(),
                codec: "aac".into(),
            },
            AudioTrack {
                index: 2,
                has_name: true,
                has_language: false,
                name: "B".into(),
                language: String::new(),
                codec: "aac".into(),
            },
        ];
        f.audio_box.open("/media/a.mkv");
        f.source.probed(tracks.clone(), false);
        assert!(f.audio_box.choosing());
        assert_eq!(*shown.lock().unwrap(), vec!["1: A (aac)", "2: B (aac)"]);
        answer.lock().unwrap().take().unwrap()(Some(1));
        assert_eq!(f.source.state.lock().unwrap().opened_track, 2);
        assert!(!f.audio_box.choosing());

        f.audio_box.open("/media/b.mkv");
        f.source.probed(tracks, false);
        answer.lock().unwrap().take().unwrap()(None);
        assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
        assert_eq!(f.audio_box.error(), Some(SourceError::Cancelled));
        assert!(f.audio_box.declined());
        assert!(f.logged.lock().unwrap().is_empty());

        f.settings.lock().unwrap().accepted_streams = vec!["jpn".into()];
        f.audio_box.open("/media/c.mkv");
        f.source.probed(
            vec![
                AudioTrack {
                    index: 1,
                    has_name: true,
                    has_language: true,
                    name: "A".into(),
                    language: "eng".into(),
                    codec: "aac".into(),
                },
                AudioTrack {
                    index: 3,
                    has_name: true,
                    has_language: true,
                    name: "B".into(),
                    language: "jpn".into(),
                    codec: "aac".into(),
                },
            ],
            false,
        );
        assert!(answer.lock().unwrap().is_none());
        assert_eq!(f.source.state.lock().unwrap().opened_track, 3);
    }

    // parity: AudioBox.ReopenOpensTheSameTrackWithoutTheChooser
    #[test]
    fn reopen_opens_the_same_track_without_the_chooser() {
        let f = BoxFixture::new("reopen");
        let answer: Arc<Mutex<Option<ChooserAnswerFn>>> = Arc::new(Mutex::new(None));
        let asked = Arc::new(AtomicI32::new(0));
        let ans_ref = Arc::clone(&answer);
        let ask_ref = Arc::clone(&asked);
        f.audio_box.set_chooser(Some(Arc::new(move |_, a| {
            ask_ref.fetch_add(1, Ordering::Relaxed);
            *ans_ref.lock().unwrap() = Some(a);
        })));
        assert!(!f.audio_box.reopen());
        f.audio_box.open("/media/a.mkv");
        f.source.probed(
            vec![
                AudioTrack {
                    index: 1,
                    has_name: true,
                    has_language: false,
                    name: "A".into(),
                    language: String::new(),
                    codec: "aac".into(),
                },
                AudioTrack {
                    index: 2,
                    has_name: true,
                    has_language: false,
                    name: "B".into(),
                    language: String::new(),
                    codec: "aac".into(),
                },
            ],
            false,
        );
        answer.lock().unwrap().take().unwrap()(Some(1));
        f.source.opened(1, 1000, false);
        f.source.answer(4, 1, false);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let serial = f.audio_box.serial();
        {
            let mut s = f.source.state.lock().unwrap();
            s.opened_track = -1;
            s.probed_path.clear();
        }
        assert!(f.audio_box.reopen());
        assert_eq!(asked.load(Ordering::Relaxed), 1);
        assert!(f.source.state.lock().unwrap().probed_path.is_empty());
        assert_eq!(f.source.state.lock().unwrap().opened_track, 2);
        assert_eq!(f.audio_box.state(), AudioBoxState::Opening);
        assert_eq!(f.audio_box.path(), "/media/a.mkv");
        assert_ne!(f.audio_box.serial(), serial);
        f.source.opened(1, 1000, false);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        assert_eq!(f.audio_box.track(), 2);

        f.audio_box.open_from_video("/media/v.mkv", 3, false, "");
        f.source.opened(1, 1000, false);
        f.source.state.lock().unwrap().opened_track = -1;
        assert!(f.audio_box.reopen());
        assert!(f.audio_box.from_video());
        assert_eq!(f.source.state.lock().unwrap().opened_track, 3);

        f.audio_box.open(AudioBox::DUMMY_NAME);
        assert!(!f.audio_box.reopen());
        assert_eq!(f.audio_box.path(), AudioBox::DUMMY_NAME);
    }

    // parity: AudioBox.AStoredNoiseDummyOpensAsNoise
    #[test]
    fn a_stored_noise_dummy_opens_as_noise() {
        let f = BoxFixture::new("noise");
        f.audio_box
            .open("dummy-audio:noise?sr=44100&bd=16&ch=1&ln=441000");
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let audio = f.audio_box.audio().unwrap();
        assert_eq!(audio.sample_count(), 441_000);
        let mut samples = vec![0i16; 256];
        audio.read(0, &mut samples);
        assert!(samples.iter().any(|&s| s != 0));
        f.audio_box.open(AudioBox::DUMMY_NAME);
        let mut sample = [1i16; 1];
        f.audio_box.audio().unwrap().read(0, &mut sample);
        assert_eq!(sample[0], 0);
    }

    // parity: AudioBox.TheVideosAudioOpensTheVideosTrackFromItsIndexFile
    #[test]
    fn the_videos_audio_opens_the_videos_track_from_its_index_file() {
        let f = BoxFixture::new("from-video");
        let asked = Arc::new(AtomicI32::new(0));
        let ask_ref = Arc::clone(&asked);
        f.audio_box.set_chooser(Some(Arc::new(move |_, _| {
            ask_ref.fetch_add(1, Ordering::Relaxed);
        })));
        f.audio_box.open_from_video("/media/v.mkv", 3, true, "");
        assert!(f.audio_box.from_video());
        assert!(f.source.state.lock().unwrap().probed_path.is_empty());
        assert_eq!(asked.load(Ordering::Relaxed), 0);
        assert_eq!(f.source.state.lock().unwrap().opened_track, 3);
        assert_eq!(
            PathBuf::from(&f.source.state.lock().unwrap().opened_index_file),
            f.settings
                .lock()
                .unwrap()
                .index_dir
                .join(index_name("/media/v.mkv", 3))
        );
        f.source.opened(2, 1000, false);
        assert_eq!(f.source.state.lock().unwrap().reads.len(), 1);
        f.source.answer(4, 2, false);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let file = f.audio_box.cache_file();
        assert_eq!(
            file.file_name().unwrap().to_str().unwrap(),
            audio_cache_name("/media/v.mkv", 3, 2, 0)
        );
        f.audio_box.close();
        assert_eq!(f.source.state.lock().unwrap().cancels, 0);

        f.audio_box.open_from_video("/media/v.mkv", 3, false, "");
        f.source.opened(2, 1000, false);
        assert!(f.audio_box.cache_reused());
        assert!(f.source.state.lock().unwrap().reads.is_empty());
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);

        f.audio_box.open_from_video("/media/v.mkv", 3, true, "");
        f.source.opened(2, 1000, false);
        assert!(!f.audio_box.cache_reused());
        assert_eq!(f.source.state.lock().unwrap().reads.len(), 1);
        f.audio_box.close();
        assert_eq!(f.source.state.lock().unwrap().cancels, 1);
    }

    // parity: AudioBox.TheVideosHandedOverIndexStandsInForItsIndexFile
    #[test]
    fn the_videos_handed_over_index_stands_in_for_its_index_file() {
        let f = BoxFixture::new("from-video-handoff");
        f.audio_box
            .open_from_video("/media/v.mkv", 3, true, "/tmp/hikari-index-abc123.ffindex");
        assert_eq!(
            f.source.state.lock().unwrap().opened_index_file,
            "/tmp/hikari-index-abc123.ffindex"
        );
        f.source.opened(2, 1000, false);
        assert!(!f.audio_box.cache_reused());
        assert_eq!(f.source.state.lock().unwrap().reads.len(), 1);
        f.audio_box.open("/media/v.mkv");
        f.source.probed_one_track();
        assert_eq!(
            PathBuf::from(&f.source.state.lock().unwrap().opened_index_file),
            f.settings
                .lock()
                .unwrap()
                .index_dir
                .join(index_name("/media/v.mkv", 1))
        );
        f.audio_box.open_from_video("/media/v.mkv", 3, false, "");
        assert_eq!(
            PathBuf::from(&f.source.state.lock().unwrap().opened_index_file),
            f.settings
                .lock()
                .unwrap()
                .index_dir
                .join(index_name("/media/v.mkv", 3))
        );
    }

    // parity: AudioBox.ClosingDropsLateAnswersAndAFailedOpenLeavesNoAudio
    #[test]
    fn closing_drops_late_answers_and_a_failed_open_leaves_no_audio() {
        let f = BoxFixture::new("late");
        f.audio_box.open("/media/a.wav");
        f.source.probed_one_track();
        f.source.opened(1, 1_000_000, true);
        let late = f.source.state.lock().unwrap().reads.pop_front().unwrap().2;
        f.audio_box.close();
        assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
        late(Err(AudioFailure {
            error: SourceError::HelperLost,
            stage: AudioStage::Host,
            message: String::new(),
            samples: Vec::new(),
        }));
        assert!(f.audio_box.audio().is_none());
        assert!(f.logged.lock().unwrap().is_empty());

        f.audio_box.open("/media/b.wav");
        f.audio_box.open("/media/c.wav");
        f.source.probed_one_track();
        f.source
            .fail_open(SourceError::InvalidInput, AudioStage::Indexer, "x");
        assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
        assert_eq!(f.audio_box.error(), Some(SourceError::InvalidInput));
        assert_eq!(f.audio_box.path(), "/media/c.wav");
    }

    // parity: AudioBox.BlankAudio
    #[test]
    fn blank_audio() {
        let f = BoxFixture::new("blank");
        f.audio_box.open(AudioBox::DUMMY_NAME);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        assert!(f.source.state.lock().unwrap().probed_path.is_empty());
        let audio = f.audio_box.audio().unwrap();
        assert_eq!(audio.sample_rate(), 44_100);
        assert_eq!(audio.sample_count(), 396_900_000);
        assert_eq!(audio.sample_count() * 1000 / 44_100, 9_000_000);
        f.audio_box
            .open("?dummy:23.976000:40000:1280:720:47:163:254:");
        assert_eq!(f.audio_box.state(), AudioBoxState::Closed);
        assert_eq!(f.audio_box.error(), Some(SourceError::Unsupported));
    }

    // parity: AudioBox.BlankAudioOfAGivenLength
    #[test]
    fn blank_audio_of_a_given_length() {
        let f = BoxFixture::new("blank-len");
        let name = AudioBox::dummy_name(88_200);
        assert_eq!(name, "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=88200");
        assert!(AudioBox::is_dummy_name(&name));
        assert!(!AudioBox::is_dummy_name(
            "?dummy:25.000000:50:320:240:47:163:254:"
        ));
        f.audio_box.open(&name);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        assert!(f.source.state.lock().unwrap().probed_path.is_empty());
        assert_eq!(f.audio_box.audio().unwrap().sample_count(), 88_200);
        assert_eq!(f.audio_box.path(), name);
        assert_eq!(
            AudioBox::dummy_samples(AudioBox::DUMMY_NAME),
            AudioBox::DUMMY_SAMPLES
        );
        assert_eq!(AudioBox::dummy_samples("dummy"), AudioBox::DUMMY_SAMPLES);
        assert_eq!(
            AudioBox::dummy_samples("dummy-audio:silence?ln=0"),
            AudioBox::DUMMY_SAMPLES
        );
        assert_eq!(
            AudioBox::dummy_samples("dummy-audio:silence?ln=12x"),
            AudioBox::DUMMY_SAMPLES
        );
        assert_eq!(
            AudioBox::dummy_samples("dummy-audio:silence?ln=12&sr=44100"),
            12
        );
        assert_eq!(
            AudioBox::dummy_name(0),
            "dummy-audio:silence?sr=44100&bd=16&ch=1&ln=1"
        );
    }
}
