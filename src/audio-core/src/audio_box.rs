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
    index_of_track: Option<(i32, String)>,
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

    /// The silence or noise a dummy audio name stands for.
    pub fn dummy_audio(name: &str) -> Option<DisplayAudio> {
        if !Self::is_dummy_name(name) {
            return None;
        }
        let samples = Self::dummy_samples(name);
        Some(if name.contains("noise") {
            DisplayAudio::noise(Self::DUMMY_RATE, samples)
        } else {
            DisplayAudio::silence(Self::DUMMY_RATE, samples)
        })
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
                index_of_track: None,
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
        self.open_with_index(path, None);
    }

    /// Opens `path` with an index that is there already, if its track is the one that is opened.
    pub fn open_with_index(&self, path: &str, index_of_track: Option<(i32, String)>) {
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
            s.index_of_track = index_of_track;
            if let Some(audio) = Self::dummy_audio(path) {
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
            s.index_of_track =
                (!handoff_index_file.is_empty()).then(|| (track, handoff_index_file.to_owned()));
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
            s.index_of_track = None;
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
        let of_video = s.index_of_track.as_ref().filter(|(of, _)| *of == track);
        let index = if let Some((_, file)) = of_video {
            file.clone()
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
    let used_index = PathBuf::from(&index);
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
                    &used_index,
                    opened.new_index || video_new_index,
                );
            }
        }
    });

    port.open_display_audio(&path, track, &index, progress, done);
}

fn is_older(file: &Path, than: &Path) -> bool {
    let modified = |path: &Path| path.metadata().and_then(|meta| meta.modified()).ok();
    modified(file)
        .zip(modified(than))
        .is_some_and(|(file, than)| file < than)
}

fn handle_opened(
    inner: &Arc<Mutex<Inner>>,
    alive: &Weak<()>,
    request: u64,
    info: AudioInfo,
    index: &Path,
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
        if !new_index && cache_file.exists() && !is_older(&cache_file, index) {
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
    while is_current(inner, alive, request) {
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
        if let Some(defer) = defer {
            let (inner, alive) = (Arc::clone(inner), alive.clone());
            defer(Box::new(move || scan_next(&inner, &alive, request)));
            return;
        }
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

    use super::*;
    use crate::display_audio::cache_parts_of;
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
        assert_eq!(cache_parts_of(&file).len(), 1);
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
        assert!(cache_parts_of(&file).is_empty());
        assert_eq!(fs::metadata(&file).unwrap().len(), 400_000 * 4);
        assert!(f.logged.lock().unwrap().is_empty());
    }

    #[test]
    fn an_incomplete_disk_cache_is_removed() {
        let f = BoxFixture::new("incomplete");
        f.audio_box.open("/media/a.wav");
        f.source.probed_one_track();
        f.source.opened(1, 1_000_000, true);
        f.source.answer(5, 1, false);
        let file = f.audio_box.cache_file();
        assert_eq!(cache_parts_of(&file).len(), 1);
        f.audio_box.close();
        assert_eq!(f.source.state.lock().unwrap().cancels, 1);
        assert!(cache_parts_of(&file).is_empty());
        assert!(!file.exists());
    }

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

    #[test]
    fn a_cache_older_than_the_index_belongs_to_a_replaced_file_and_is_read_again() {
        let f = BoxFixture::new("replaced");
        f.audio_box.open("/media/ep.mkv");
        f.source.probed_one_track();
        f.source.opened(1, 400_000, true);
        f.source.answer(0, 1, true);
        f.source.answer(0, 1, true);
        assert_eq!(f.audio_box.state(), AudioBoxState::Ready);
        let cache = f.audio_box.cache_file();
        f.audio_box.close();

        let index = f.dir.join("video.ffindex");
        fs::write(&index, "index").unwrap();
        let indexed = index.metadata().unwrap().modified().unwrap();
        for (cached_after_index, reused) in [(true, true), (false, false)] {
            let minute = std::time::Duration::from_secs(60);
            let cached = if cached_after_index {
                indexed + minute
            } else {
                indexed - minute
            };
            let file = fs::File::options().write(true).open(&cache).unwrap();
            file.set_modified(cached).unwrap();
            let index = index.to_string_lossy().into_owned();
            f.audio_box
                .open_with_index("/media/ep.mkv", Some((1, index)));
            f.source.probed_one_track();
            f.source.opened(1, 400_000, false);
            assert_eq!(f.audio_box.cache_reused(), reused);
            f.audio_box.close();
        }
    }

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
}
