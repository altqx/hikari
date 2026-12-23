use std::collections::{HashMap, VecDeque};
use std::fs::{self, File, OpenOptions, TryLockError};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::{self, JoinHandle};

use hikari_audio_library::{AcquireKind, AcquireResult, AudioLibrary, LibraryStats};
use hikari_peak_pyramid::{PeakHeader, PeakPyramid};
use hikari_seams::{AudioPeaksError, AudioPeaksPort};

use crate::pcm::AudioPcmSource;

pub const PEAK_BLOCK: i32 = 256;

#[derive(Debug, Clone)]
pub struct WaveformPeaks {
    block: i32,
    samples: i64,
    lo: Vec<i16>,
    hi: Vec<i16>,
}

impl WaveformPeaks {
    pub fn new(block_samples: i32) -> Self {
        Self {
            block: block_samples.max(1),
            samples: 0,
            lo: Vec::new(),
            hi: Vec::new(),
        }
    }

    pub fn append(&mut self, samples: &[i16]) {
        let block = i64::from(self.block);
        for &sample in samples {
            if self.samples % block == 0 {
                self.lo.push(sample);
                self.hi.push(sample);
            } else {
                if let Some(last) = self.lo.last_mut() {
                    *last = (*last).min(sample);
                }
                if let Some(last) = self.hi.last_mut() {
                    *last = (*last).max(sample);
                }
            }
            self.samples += 1;
        }
    }

    pub fn range(&self, first: i64, count: i64) -> Option<(i16, i16)> {
        let first = first.max(0);
        if first >= self.samples || count <= 0 {
            return None;
        }
        let block = i64::from(self.block);
        let begin = (first / block) as usize;
        let last_sample = first.saturating_add(count).saturating_sub(1);
        let end = ((last_sample / block) as usize + 1).min(self.lo.len());
        if begin >= end {
            return None;
        }
        let lo = *self.lo[begin..end].iter().min()?;
        let hi = *self.hi[begin..end].iter().max()?;
        Some((lo, hi))
    }

    pub fn samples(&self) -> i64 {
        self.samples
    }

    pub fn block_samples(&self) -> i32 {
        self.block
    }
}

pub trait AudioStore: Send + Sync {
    fn append(&self, interleaved: &[i16], frames: i64) -> bool;
    fn read(&self, start: i64, count: i64, out: &mut [i16]);
    fn frames(&self) -> i64;
    fn channels(&self) -> i32;
    fn complete(&self) {}
}

struct RamStoreInner {
    frames: i64,
    blocks: Vec<Box<[i16]>>,
}

struct RamStore {
    channels: i32,
    inner: RwLock<RamStoreInner>,
}

impl RamStore {
    const BLOCK_BYTES: i64 = 1 << 22;

    fn new(channels: i32) -> Self {
        Self {
            channels: channels.max(1),
            inner: RwLock::new(RamStoreInner {
                frames: 0,
                blocks: Vec::new(),
            }),
        }
    }

    fn per_block(&self) -> i64 {
        Self::BLOCK_BYTES / (2 * i64::from(self.channels))
    }
}

impl AudioStore for RamStore {
    fn append(&self, interleaved: &[i16], mut frames: i64) -> bool {
        let ch = self.channels as usize;
        let per_block = self.per_block();
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let mut src_offset = 0usize;
        while frames > 0 {
            let used = inner.frames % per_block;
            if used == 0 {
                let len = (per_block as usize) * ch;
                let mut block = Vec::new();
                if block.try_reserve_exact(len).is_err() {
                    return false;
                }
                block.resize(len, 0i16);
                inner.blocks.push(block.into_boxed_slice());
            }
            let n = frames.min(per_block - used);
            let n_samples = (n as usize) * ch;
            let dst_start = (used as usize) * ch;
            let block = inner.blocks.last_mut().expect("block allocated");
            block[dst_start..dst_start + n_samples]
                .copy_from_slice(&interleaved[src_offset..src_offset + n_samples]);
            src_offset += n_samples;
            frames -= n;
            inner.frames += n;
        }
        true
    }

    fn read(&self, mut start: i64, mut count: i64, out: &mut [i16]) {
        let ch = self.channels as usize;
        let per_block = self.per_block();
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let mut dst_offset = 0usize;
        while count > 0 {
            let block_idx = (start / per_block) as usize;
            let offset = (start % per_block) as usize;
            let n = count.min(per_block - (offset as i64)) as usize;
            let n_samples = n * ch;
            let src_start = offset * ch;
            if let Some(block) = inner.blocks.get(block_idx) {
                out[dst_offset..dst_offset + n_samples]
                    .copy_from_slice(&block[src_start..src_start + n_samples]);
            } else {
                out[dst_offset..dst_offset + n_samples].fill(0);
            }
            dst_offset += n_samples;
            start += n as i64;
            count -= n as i64;
        }
    }

    fn frames(&self) -> i64 {
        self.inner.read().unwrap_or_else(|e| e.into_inner()).frames
    }

    fn channels(&self) -> i32 {
        self.channels
    }
}

pub fn ram_audio_store(channels: i32) -> Box<dyn AudioStore> {
    Box::new(RamStore::new(channels))
}

struct PendingPiece {
    start: i64,
    samples: Vec<i16>,
}

struct DiskState {
    pending: VecDeque<PendingPiece>,
    pending_bytes: usize,
    frames: i64,
    written: i64,
    complete: bool,
    failed: bool,
    stop: bool,
}

struct DiskShared {
    channels: i32,
    state: Mutex<DiskState>,
    wake: Condvar,
    drained: Condvar,
}

#[cfg(unix)]
struct PositionalReader {
    file: Option<File>,
}

#[cfg(unix)]
impl PositionalReader {
    fn new(file: File) -> Self {
        Self { file: Some(file) }
    }

    fn read_at_bytes(&self, offset: u64, buf: &mut [u8]) -> usize {
        use std::os::unix::fs::FileExt;
        let Some(file) = &self.file else {
            return 0;
        };
        let mut total = 0usize;
        while total < buf.len() {
            match file.read_at(&mut buf[total..], offset + total as u64) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        total
    }

    fn close(&mut self) {
        self.file = None;
    }
}

#[cfg(windows)]
struct PositionalReader {
    file: Mutex<Option<File>>,
}

#[cfg(windows)]
impl PositionalReader {
    fn new(file: File) -> Self {
        Self {
            file: Mutex::new(Some(file)),
        }
    }

    fn read_at_bytes(&self, offset: u64, buf: &mut [u8]) -> usize {
        use std::os::windows::fs::FileExt;
        let guard = self.file.lock().unwrap_or_else(|e| e.into_inner());
        let Some(file) = guard.as_ref() else {
            return 0;
        };
        let mut total = 0usize;
        while total < buf.len() {
            match file.seek_read(&mut buf[total..], offset + total as u64) {
                Ok(0) => break,
                Ok(n) => total += n,
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        total
    }

    fn close(&mut self) {
        *self.file.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

struct DiskStore {
    path: PathBuf,
    part_path: PathBuf,
    reused: bool,
    shared: Arc<DiskShared>,
    reader: PositionalReader,
    writer: Mutex<Option<JoinHandle<()>>>,
}

impl DiskStore {
    const MAX_PENDING_BYTES: usize = 64 << 20;

    fn create(path: &Path, channels: i32) -> Result<Self, String> {
        if let Some(parent) = path.parent()
            && !parent.as_os_str().is_empty()
        {
            let _ = fs::create_dir_all(parent);
        }
        let _ = fs::remove_file(path);
        for part in cache_parts_of(path) {
            if !is_being_written(&part) {
                let _ = fs::remove_file(part);
            }
        }
        let part_path = cache_part_for(path);
        let write_file = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(&part_path)
            .map_err(|_| part_path.to_string_lossy().into_owned())?;
        let _ = write_file.try_lock();
        let read_file = write_file
            .try_clone()
            .map_err(|_| part_path.to_string_lossy().into_owned())?;
        let shared = Arc::new(DiskShared {
            channels: channels.max(1),
            state: Mutex::new(DiskState {
                pending: VecDeque::new(),
                pending_bytes: 0,
                frames: 0,
                written: 0,
                complete: false,
                failed: false,
                stop: false,
            }),
            wake: Condvar::new(),
            drained: Condvar::new(),
        });
        let writer_shared = Arc::clone(&shared);
        let handle = thread::spawn(move || writer_loop(writer_shared, write_file));
        Ok(Self {
            path: path.to_path_buf(),
            part_path,
            reused: false,
            shared,
            reader: PositionalReader::new(read_file),
            writer: Mutex::new(Some(handle)),
        })
    }

    fn open_cached(path: &Path, channels: i32) -> Option<Self> {
        let ch = channels.max(1);
        let meta = fs::metadata(path).ok()?;
        if !meta.is_file() {
            return None;
        }
        let file = File::open(path).ok()?;
        let frames = (meta.len() as i64) / (2 * i64::from(ch));
        let shared = Arc::new(DiskShared {
            channels: ch,
            state: Mutex::new(DiskState {
                pending: VecDeque::new(),
                pending_bytes: 0,
                frames,
                written: frames,
                complete: true,
                failed: false,
                stop: true,
            }),
            wake: Condvar::new(),
            drained: Condvar::new(),
        });
        Some(Self {
            path: path.to_path_buf(),
            part_path: PathBuf::new(),
            reused: true,
            shared,
            reader: PositionalReader::new(file),
            writer: Mutex::new(None),
        })
    }
}

/// The unfinished cache file of one open. Every open has its own, so two running copies of the app
/// never write into each other's.
fn cache_part_for(path: &Path) -> PathBuf {
    static OPENED: AtomicU64 = AtomicU64::new(0);
    let nth = OPENED.fetch_add(1, Ordering::Relaxed);
    let mut os = path.as_os_str().to_os_string();
    os.push(format!(".{}-{nth}.part", std::process::id()));
    PathBuf::from(os)
}

pub(crate) fn is_cache_part_of(part: &Path, path: &Path) -> bool {
    let (Some(part_name), Some(name)) = (part.file_name(), path.file_name()) else {
        return false;
    };
    part.parent() == path.parent()
        && part_name
            .to_string_lossy()
            .strip_prefix(&*name.to_string_lossy())
            .is_some_and(|rest| rest.starts_with('.') && rest.ends_with(".part"))
}

pub(crate) fn cache_parts_of(path: &Path) -> Vec<PathBuf> {
    let entries = path.parent().and_then(|folder| fs::read_dir(folder).ok());
    entries
        .into_iter()
        .flatten()
        .flatten()
        .map(|entry| entry.path())
        .filter(|part| is_cache_part_of(part, path))
        .collect()
}

/// Whether a running copy of the app still writes `part`. A crash leaves it unlocked.
pub(crate) fn is_being_written(part: &Path) -> bool {
    File::open(part).is_ok_and(|file| matches!(file.try_lock(), Err(TryLockError::WouldBlock)))
}

fn part_path_for(path: &Path) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(".part");
    PathBuf::from(os)
}

#[cfg(unix)]
fn write_all_at(file: &File, bytes: &[u8], offset: u64) -> io::Result<()> {
    std::os::unix::fs::FileExt::write_all_at(file, bytes, offset)
}

#[cfg(windows)]
fn write_all_at(file: &File, mut bytes: &[u8], mut offset: u64) -> io::Result<()> {
    while !bytes.is_empty() {
        let written = std::os::windows::fs::FileExt::seek_write(file, bytes, offset)?;
        if written == 0 {
            return Err(io::ErrorKind::WriteZero.into());
        }
        bytes = &bytes[written..];
        offset += written as u64;
    }
    Ok(())
}

fn writer_loop(shared: Arc<DiskShared>, file: File) {
    let ch = shared.channels as usize;
    let mut byte_buf = Vec::<u8>::new();
    loop {
        let samples = {
            let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
            while !state.stop && (state.pending.is_empty() || state.failed) {
                state = shared.wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.stop {
                return;
            }
            state
                .pending
                .front()
                .map(|p| (p.start, p.samples.clone()))
                .expect("pending non-empty")
        };
        byte_buf.clear();
        byte_buf.reserve(samples.1.len() * 2);
        for &s in &samples.1 {
            byte_buf.extend_from_slice(&s.to_ne_bytes());
        }
        let offset = samples.0 as u64 * 2 * ch as u64;
        let ok = write_all_at(&file, &byte_buf, offset).is_ok();
        let mut state = shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if !ok {
            state.failed = true;
        } else {
            let frames = (samples.1.len() / ch) as i64;
            state.written = samples.0 + frames;
            state.pending_bytes = state.pending_bytes.saturating_sub(samples.1.len() * 2);
            state.pending.pop_front();
        }
        shared.drained.notify_all();
    }
}

impl Drop for DiskStore {
    fn drop(&mut self) {
        let (complete, failed) = {
            let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.complete && !self.reused {
                while !state.pending.is_empty() && !state.failed {
                    state = self
                        .shared
                        .drained
                        .wait(state)
                        .unwrap_or_else(|e| e.into_inner());
                }
            }
            state.stop = true;
            (state.complete, state.failed)
        };
        self.shared.wake.notify_all();
        if let Some(handle) = self.writer.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = handle.join();
        }
        self.reader.close();
        if self.reused {
            return;
        }
        if complete && !failed {
            let _ = fs::rename(&self.part_path, &self.path);
        } else {
            let _ = fs::remove_file(&self.part_path);
        }
    }
}

impl AudioStore for DiskStore {
    fn append(&self, interleaved: &[i16], frames: i64) -> bool {
        if self.reused {
            return false;
        }
        let ch = self.shared.channels as usize;
        let sample_count = (frames as usize) * ch;
        let piece_samples = interleaved[..sample_count].to_vec();
        let bytes = piece_samples.len() * 2;
        let mut state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.failed {
            return false;
        }
        while state.pending_bytes >= Self::MAX_PENDING_BYTES && !state.failed {
            state = self
                .shared
                .drained
                .wait(state)
                .unwrap_or_else(|e| e.into_inner());
        }
        if state.failed {
            return false;
        }
        let start = state.frames;
        state.pending_bytes += bytes;
        state.pending.push_back(PendingPiece {
            start,
            samples: piece_samples,
        });
        state.frames += frames;
        drop(state);
        self.shared.wake.notify_one();
        true
    }

    fn read(&self, start: i64, count: i64, out: &mut [i16]) {
        let ch = self.shared.channels as usize;
        let written = {
            let state = self.shared.state.lock().unwrap_or_else(|e| e.into_inner());
            for piece in &state.pending {
                let p_frames = (piece.samples.len() / ch) as i64;
                let from = start.max(piece.start);
                let to = (start + count).min(piece.start + p_frames);
                if from < to {
                    let src_start = ((from - piece.start) as usize) * ch;
                    let dst_start = ((from - start) as usize) * ch;
                    let n = ((to - from) as usize) * ch;
                    out[dst_start..dst_start + n]
                        .copy_from_slice(&piece.samples[src_start..src_start + n]);
                }
            }
            state.written
        };
        let on_disk = (written - start).clamp(0, count);
        if on_disk <= 0 {
            return;
        }
        let n_samples = (on_disk as usize) * ch;
        let n_bytes = n_samples * 2;
        let mut raw = vec![0u8; n_bytes];
        let byte_offset = (start as u64) * 2 * (ch as u64);
        let got_bytes = self.reader.read_at_bytes(byte_offset, &mut raw);
        let got_samples = got_bytes / 2;
        for (dst, &chunk) in out[..got_samples]
            .iter_mut()
            .zip(raw[..got_samples * 2].as_chunks::<2>().0.iter())
        {
            *dst = i16::from_ne_bytes(chunk);
        }
        out[got_samples..n_samples].fill(0);
    }

    fn frames(&self) -> i64 {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .frames
    }

    fn channels(&self) -> i32 {
        self.shared.channels
    }

    fn complete(&self) {
        self.shared
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .complete = true;
    }
}

pub fn disk_audio_store(path: &Path, channels: i32) -> Result<Box<dyn AudioStore>, String> {
    DiskStore::create(path, channels).map(|s| Box::new(s) as Box<dyn AudioStore>)
}

pub fn cached_audio_store(path: &Path, channels: i32) -> Option<Box<dyn AudioStore>> {
    DiskStore::open_cached(path, channels).map(|s| Box::new(s) as Box<dyn AudioStore>)
}

fn fill_noise(start: i64, count: i64, total: i64, out: &mut [i16]) {
    let last = (start + count).min(total);
    let first = start.max(0);
    for i in first..last {
        let mut z = (i as u64).wrapping_add(0x9E37_79B9_7F4A_7C15);
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        out[(i - start) as usize] = (((z ^ (z >> 31)) >> 48) as u16) as i16;
    }
}

struct DisplayInner {
    store: Option<Arc<dyn AudioStore>>,
    finished: bool,
    scanned: i64,
    pyramid: PeakPyramid,
}

pub struct DisplayAudio {
    rate: i32,
    count: i64,
    silence: bool,
    noise: bool,
    inner: RwLock<DisplayInner>,
}

impl DisplayAudio {
    pub fn new(sample_rate: i32, sample_count: i64, store: Option<Box<dyn AudioStore>>) -> Self {
        Self {
            rate: sample_rate,
            count: sample_count,
            silence: false,
            noise: false,
            inner: RwLock::new(DisplayInner {
                store: store.map(Arc::from),
                finished: false,
                scanned: 0,
                pyramid: PeakPyramid::new(),
            }),
        }
    }

    pub fn silence(sample_rate: i32, sample_count: i64) -> Self {
        Self {
            rate: sample_rate,
            count: sample_count,
            silence: true,
            noise: false,
            inner: RwLock::new(DisplayInner {
                store: None,
                finished: true,
                scanned: 0,
                pyramid: PeakPyramid::new(),
            }),
        }
    }

    pub fn noise(sample_rate: i32, sample_count: i64) -> Self {
        Self {
            rate: sample_rate,
            count: sample_count,
            silence: true,
            noise: true,
            inner: RwLock::new(DisplayInner {
                store: None,
                finished: true,
                scanned: 0,
                pyramid: PeakPyramid::new(),
            }),
        }
    }

    pub fn append_frames(&self, interleaved: &[i16], frames: i64, channels: i32) -> bool {
        if frames <= 0 {
            return true;
        }
        let store = Arc::clone(
            self.inner
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .store
                .get_or_insert_with(|| Arc::from(ram_audio_store(channels))),
        );
        if channels != store.channels() {
            return false;
        }
        let at = store.frames();
        // MUST KILL: a slow disk blocks this append, so no lock may be held that readers need
        if !store.append(interleaved, frames) {
            return false;
        }
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let keep = (self.count - at).clamp(0, frames) as usize;
        if keep > 0 {
            let ch = channels as usize;
            inner
                .pyramid
                .append_interleaved(&interleaved[..keep * ch], channels);
        }
        true
    }

    pub fn append_silence(&self, mut frames: i64, channels: i32) -> bool {
        const CHUNK: i64 = 1 << 16;
        let zero = vec![0i16; (CHUNK as usize) * (channels.max(1) as usize)];
        while frames > 0 {
            let n = frames.min(CHUNK);
            if !self.append_frames(&zero, n, channels) {
                return false;
            }
            frames -= n;
        }
        true
    }

    pub fn scan_stored(&self, frames: i64) -> bool {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        let Some(store) = inner.store.as_ref() else {
            return false;
        };
        let channels = store.channels();
        let ch = channels as usize;
        let keep = (self.count - inner.scanned).clamp(0, frames);
        if keep > 0 {
            let keep_usize = keep as usize;
            let mut buf = vec![0i16; keep_usize * ch];
            let stored = (store.frames() - inner.scanned).clamp(0, keep);
            if stored > 0 {
                store.read(inner.scanned, stored, &mut buf[..(stored as usize) * ch]);
            }
            inner.pyramid.append_interleaved(&buf, channels);
            inner.scanned += keep;
        }
        inner.scanned < self.count
    }

    pub fn load_peaks_sidecar(&self, path: &Path, expected: &PeakHeader) -> bool {
        let Ok(bytes) = fs::read(path) else {
            return false;
        };
        let Some(pyramid) = PeakPyramid::decode(&bytes, expected) else {
            return false;
        };
        if pyramid.samples() != self.count {
            return false;
        }
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        inner.pyramid = pyramid;
        inner.scanned = self.count;
        true
    }

    pub fn save_peaks_sidecar(&self, path: &Path, header: &PeakHeader) -> bool {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if !inner.finished || self.silence {
            return false;
        }
        let Some(bytes) = inner.pyramid.encode(header) else {
            return false;
        };
        let part = part_path_for(path);
        if fs::write(&part, &bytes).is_ok() {
            fs::rename(&part, path).is_ok()
        } else {
            let _ = fs::remove_file(&part);
            false
        }
    }

    pub fn finish(&self) {
        let mut inner = self.inner.write().unwrap_or_else(|e| e.into_inner());
        if let Some(store) = inner.store.as_ref()
            && store.frames() >= self.count
        {
            store.complete();
        }
        inner.finished = true;
    }

    pub fn sample_rate(&self) -> i32 {
        self.rate
    }

    pub fn sample_count(&self) -> i64 {
        self.count
    }

    pub fn decoded(&self) -> i64 {
        if self.silence {
            return self.count;
        }
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        inner.store.as_ref().map_or(0, |s| s.frames())
    }

    /// Whether these frames can be read, or lie outside the audio. Until then they read as silence.
    pub fn is_decoded(&self, start: i64, count: i64) -> bool {
        self.finished() || self.decoded() >= start.saturating_add(count).min(self.count)
    }

    pub fn finished(&self) -> bool {
        self.inner
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .finished
    }

    pub fn channels(&self) -> i32 {
        if self.silence {
            return 1;
        }
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        inner.store.as_ref().map_or(1, |s| s.channels())
    }

    pub fn read(&self, start: i64, out: &mut [i16]) {
        if out.is_empty() {
            return;
        }
        let count = out.len() as i64;
        out.fill(0);
        if self.noise {
            fill_noise(start, count, self.count, out);
            return;
        }
        if self.silence {
            return;
        }
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let Some(store) = inner.store.as_ref() else {
            return;
        };
        let have = store.frames().min(self.count);
        let first = start.clamp(0, have);
        let last = (start + count).clamp(0, have);
        if last <= first {
            return;
        }
        let n = (last - first) as usize;
        let dst_offset = (first - start) as usize;
        let channels = store.channels();
        if channels == 1 {
            store.read(first, last - first, &mut out[dst_offset..dst_offset + n]);
            return;
        }
        let ch = channels as usize;
        let mut interleaved = vec![0i16; n * ch];
        store.read(first, last - first, &mut interleaved);
        let dst_slice = &mut out[dst_offset..dst_offset + n];
        if ch == 2 {
            for (dst, &[left, right]) in dst_slice.iter_mut().zip(interleaved.as_chunks::<2>().0) {
                *dst = ((i32::from(left) + i32::from(right)) / 2) as i16;
            }
        } else {
            for (dst, frame) in dst_slice.iter_mut().zip(interleaved.chunks_exact(ch)) {
                let mut sum = 0i32;
                for &sample in frame {
                    sum += i32::from(sample);
                }
                *dst = (sum / channels) as i16;
            }
        }
    }

    pub fn read_frames(&self, start: i64, count: i64, out: &mut [i16]) {
        if count <= 0 {
            return;
        }
        let ch = self.channels() as usize;
        let needed = (count as usize) * ch;
        out[..needed].fill(0);
        if self.noise {
            fill_noise(start, count, self.count, &mut out[..count as usize]);
            return;
        }
        if self.silence {
            return;
        }
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        let Some(store) = inner.store.as_ref() else {
            return;
        };
        let have = store.frames().min(self.count);
        let first = start.clamp(0, have);
        let last = (start + count).clamp(0, have);
        if last > first {
            let dst_offset = ((first - start) as usize) * ch;
            let n = ((last - first) as usize) * ch;
            store.read(first, last - first, &mut out[dst_offset..dst_offset + n]);
        }
    }

    pub fn has_peaks(&self) -> bool {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        inner.finished && !self.silence
    }

    pub fn peaks_block_samples(&self) -> Option<i32> {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if inner.finished && !self.silence {
            Some(PEAK_BLOCK)
        } else {
            None
        }
    }

    pub fn peak_range(&self, first: i64, count: i64) -> Option<(i16, i16)> {
        self.pyramid_range(first, count)
    }

    pub fn pyramid_range(&self, first: i64, count: i64) -> Option<(i16, i16)> {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if !inner.finished || self.silence {
            return None;
        }
        inner.pyramid.range(first, count).map(|r| (r.lo, r.hi))
    }

    pub fn with_peak_pyramid<R>(&self, f: impl FnOnce(&PeakPyramid) -> R) -> Option<R> {
        let inner = self.inner.read().unwrap_or_else(|e| e.into_inner());
        if !inner.finished || self.silence {
            return None;
        }
        Some(f(&inner.pyramid))
    }
}

impl AudioPcmSource for DisplayAudio {
    fn sample_rate(&self) -> u32 {
        self.rate.max(0) as u32
    }

    fn sample_count(&self) -> i64 {
        self.count
    }

    fn decoded(&self) -> i64 {
        DisplayAudio::decoded(self)
    }

    fn read_mono_i16(&self, start_sample: i64, out: &mut [i16]) {
        self.read(start_sample, out);
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AudioPeakBuckets {
    pub min: Vec<i16>,
    pub max: Vec<i16>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AudioPeaksTooLong;

pub fn audio_peaks(
    audio: &DisplayAudio,
    start_ms: i64,
    end_ms: i64,
    buckets: i32,
) -> Result<AudioPeakBuckets, AudioPeaksTooLong> {
    const MAX_RAW_SAMPLES: i64 = 20_000_000;
    if buckets <= 0 {
        return Ok(AudioPeakBuckets::default());
    }
    let sample_rate = i128::from(audio.sample_rate().max(0));
    let first = (i128::from(start_ms) * sample_rate / 1000)
        .clamp(i128::from(i64::MIN), i128::from(i64::MAX)) as i64;
    let span_ms = i128::from(end_ms) - i128::from(start_ms);
    let count_wide = (span_ms * sample_rate / 1000).max(1);
    let count = count_wide.min(i128::from(i64::MAX)) as i64;
    let block = audio.peaks_block_samples();
    let from_table = block.is_some_and(|b| count / i64::from(buckets) >= i64::from(b));
    if !from_table && count_wide > i128::from(MAX_RAW_SAMPLES) {
        return Err(AudioPeaksTooLong);
    }
    let raw = if from_table {
        Vec::new()
    } else {
        let mut buf = vec![0i16; count as usize];
        audio.read(first, &mut buf);
        buf
    };
    let mut min_out = Vec::with_capacity(buckets as usize);
    let mut max_out = Vec::with_capacity(buckets as usize);
    let buckets_wide = i128::from(buckets);
    let count_i128 = i128::from(count);
    if from_table {
        audio.with_peak_pyramid(|pyramid| {
            for i in 0..buckets {
                let from = (count_i128 * i128::from(i) / buckets_wide) as i64;
                let to = ((count_i128 * i128::from(i + 1) / buckets_wide) as i64).max(from + 1);
                let (lo, hi) = pyramid
                    .range(first.saturating_add(from), to - from)
                    .map_or((0, 0), |r| (r.lo, r.hi));
                min_out.push(lo);
                max_out.push(hi);
            }
        });
        while min_out.len() < buckets as usize {
            min_out.push(0);
            max_out.push(0);
        }
    } else {
        for i in 0..buckets {
            let from = (count_i128 * i128::from(i) / buckets_wide) as i64;
            let to = ((count_i128 * i128::from(i + 1) / buckets_wide) as i64).max(from + 1);
            let slice = &raw[from as usize..to.min(count) as usize];
            let (lo, hi) = slice_min_max(slice);
            min_out.push(lo);
            max_out.push(hi);
        }
    }
    Ok(AudioPeakBuckets {
        min: min_out,
        max: max_out,
    })
}

/// Active audio peak source state held by [`SharedAudioPeaks`].
#[derive(Clone, Default)]
pub enum AudioPeaksState {
    #[default]
    None,
    Loading,
    Ready(Arc<DisplayAudio>),
}

/// Shared [`AudioPeaksPort`] adapter backed by the active [`DisplayAudio`].
#[derive(Default)]
pub struct SharedAudioPeaks {
    state: RwLock<AudioPeaksState>,
}

impl SharedAudioPeaks {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn with_audio(audio: Arc<DisplayAudio>) -> Self {
        Self {
            state: RwLock::new(AudioPeaksState::Ready(audio)),
        }
    }

    pub fn set_audio(&self, audio: Option<Arc<DisplayAudio>>) {
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        *guard = match audio {
            Some(audio) => AudioPeaksState::Ready(audio),
            None => AudioPeaksState::None,
        };
    }

    pub fn set_loading(&self) {
        let mut guard = self.state.write().unwrap_or_else(|e| e.into_inner());
        *guard = AudioPeaksState::Loading;
    }

    pub fn clear(&self) {
        self.set_audio(None);
    }

    pub fn audio(&self) -> Option<Arc<DisplayAudio>> {
        match &*self.state.read().unwrap_or_else(|e| e.into_inner()) {
            AudioPeaksState::Ready(audio) => Some(Arc::clone(audio)),
            AudioPeaksState::None | AudioPeaksState::Loading => None,
        }
    }
}

impl AudioPeaksPort for SharedAudioPeaks {
    fn sample_rate(&self) -> Option<u32> {
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        match &*guard {
            AudioPeaksState::Ready(audio) => {
                u32::try_from(audio.sample_rate()).ok().filter(|&r| r > 0)
            }
            AudioPeaksState::None | AudioPeaksState::Loading => None,
        }
    }

    fn peaks(
        &self,
        start_ms: i64,
        end_ms: i64,
        buckets: usize,
    ) -> Result<hikari_seams::AudioPeakBuckets, AudioPeaksError> {
        let audio = {
            let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
            match &*guard {
                AudioPeaksState::None => return Err(AudioPeaksError::NoAudio),
                AudioPeaksState::Loading => return Err(AudioPeaksError::Loading),
                AudioPeaksState::Ready(audio) => Arc::clone(audio),
            }
        };
        if audio.sample_rate() <= 0
            || (!audio.finished() && audio.decoded() == 0 && !audio.has_peaks())
        {
            return Err(AudioPeaksError::Loading);
        }
        if buckets == 0 || end_ms <= start_ms {
            return Ok(hikari_seams::AudioPeakBuckets::default());
        }
        let buckets = i32::try_from(buckets).unwrap_or(i32::MAX);
        audio_peaks(&audio, start_ms, end_ms, buckets)
            .map(|p| hikari_seams::AudioPeakBuckets {
                min: p.min,
                max: p.max,
            })
            .map_err(|AudioPeaksTooLong| AudioPeaksError::TooLongWhileLoading)
    }
}

fn slice_min_max(slice: &[i16]) -> (i16, i16) {
    let Some((&first, rest)) = slice.split_first() else {
        return (0, 0);
    };
    let mut lo = first;
    let mut hi = first;
    for &sample in rest {
        if sample < lo {
            lo = sample;
        }
        if sample > hi {
            hi = sample;
        }
    }
    (lo, hi)
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct WaveformColumns {
    pub min: Vec<i32>,
    pub peak: Vec<i32>,
}

pub fn legacy_waveform(
    audio: &DisplayAudio,
    start: i64,
    w: i32,
    h: i32,
    samples: i32,
    scale: f32,
) -> WaveformColumns {
    if w <= 0 {
        return WaveformColumns::default();
    }
    let mut out = WaveformColumns {
        min: vec![h; w as usize],
        peak: vec![0; w as usize],
    };
    let half_h = h / 2;
    let half_amplitude = (half_h as f32 * scale) as i32;
    let to_y = |sample: i32| -> i32 {
        let y = half_h - (sample * half_amplitude) / 0x8000;
        y.clamp(0, h)
    };

    if let Some(block) = audio.peaks_block_samples()
        && samples >= block * 4
        && audio
            .with_peak_pyramid(|pyramid| {
                let step = i64::from(samples);
                for i in 0..w {
                    let (lo, hi) = pyramid
                        .range(start + i64::from(i) * step, step)
                        .map_or((0, 0), |r| (r.lo, r.hi));
                    out.min[i as usize] = to_y(i32::from(hi));
                    out.peak[i as usize] = to_y(i32::from(lo));
                }
            })
            .is_some()
    {
        return out;
    }

    let n = i64::from(w) * i64::from(samples);
    if n <= 0 {
        return out;
    }
    let mut raw = vec![0i16; n as usize];
    audio.read(start, &mut raw);
    let stride = samples as usize;
    for (col, chunk) in raw.chunks_exact(stride).enumerate() {
        let (lo, hi) = slice_min_max(chunk);
        let y_lo = to_y(i32::from(lo));
        let y_hi = to_y(i32::from(hi));
        out.min[col] = y_lo.min(y_hi);
        out.peak[col] = y_lo.max(y_hi);
    }
    out
}

pub struct SharedAudioCache {
    library: Mutex<AudioLibrary>,
    items: Mutex<HashMap<u64, Arc<DisplayAudio>>>,
}

impl SharedAudioCache {
    pub fn new(max_idle_entries: usize, max_idle_ram_bytes: u64) -> Self {
        Self {
            library: Mutex::new(AudioLibrary::new(max_idle_entries, max_idle_ram_bytes)),
            items: Mutex::new(HashMap::new()),
        }
    }

    pub fn acquire(
        &self,
        path: &str,
        track: i32,
        delay_frames: i64,
        ram: bool,
        force_fresh: bool,
    ) -> (AcquireResult, Option<Arc<DisplayAudio>>) {
        let res = self
            .library
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .acquire(path, track, delay_frames, ram, force_fresh);
        if res.evicted_id != 0 {
            self.items
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&res.evicted_id);
        }
        let hit = if res.kind == AcquireKind::Hit {
            self.items
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .get(&res.entry_id)
                .cloned()
        } else {
            None
        };
        (res, hit)
    }

    pub fn mark_ready(&self, entry_id: u64, audio: Arc<DisplayAudio>, approx_bytes: u64) -> bool {
        let ok = self
            .library
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mark_ready(entry_id, approx_bytes);
        if ok {
            self.items
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(entry_id, audio);
        }
        ok
    }

    pub fn mark_failed(&self, entry_id: u64) {
        self.items
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&entry_id);
        self.library
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .mark_failed(entry_id);
    }

    pub fn release(&self, entry_id: u64) {
        let evicted = self
            .library
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .release(entry_id);
        if !evicted.is_empty() {
            let mut items = self.items.lock().unwrap_or_else(|e| e.into_inner());
            for id in evicted {
                items.remove(&id);
            }
        }
    }

    pub fn stats(&self) -> LibraryStats {
        self.library
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stats()
    }
}

#[cfg(test)]
mod tests {
    use std::io::Read;

    use super::*;
    use crate::pcm::audio_scale_from_slider;

    fn ramp(count: i32) -> Vec<i16> {
        (0..count)
            .map(|i| if i % 2 != 0 { i as i16 } else { -(i as i16) })
            .collect()
    }

    #[test]
    fn waveform_peaks_cover_whole_blocks() {
        let samples = ramp(1000);
        let mut peaks = WaveformPeaks::new(100);
        peaks.append(&samples);
        assert_eq!(peaks.range(0, 100), Some((-98, 99)));
        assert_eq!(peaks.range(200, 300), Some((-498, 499)));
        assert_eq!(peaks.range(150, 100), Some((-298, 299)));
    }

    #[test]
    fn waveform_peaks_pieces_partial_blocks_and_the_end() {
        let samples = ramp(1000);
        let mut whole = WaveformPeaks::new(100);
        let mut pieces = WaveformPeaks::new(100);
        whole.append(&samples);
        pieces.append(&samples[..37]);
        pieces.append(&samples[37..537]);
        pieces.append(&samples[537..]);
        for start in (0..1000).step_by(100) {
            assert_eq!(whole.range(start, 100), pieces.range(start, 100));
        }
        let short250 = ramp(250);
        let mut last = WaveformPeaks::new(100);
        last.append(&short250);
        assert_eq!(last.range(200, 50).map(|(_, hi)| hi), Some(249));
        assert_eq!(last.samples(), 250);
        assert_eq!(last.range(300, 100), None);
        assert!(last.range(200, 1000).is_some());
    }

    #[test]
    fn display_audio_mixes_down_like_legacy() {
        let audio = DisplayAudio::new(48_000, 4, None);
        let stereo = [-3i16, 0, 32767, 32767, -32768, -32767, 5, -2];
        assert!(audio.append_frames(&stereo, 4, 2));
        let mut out = [0i16; 6];
        audio.read(0, &mut out);
        assert_eq!(out, [-1, 32767, -32767, 1, 0, 0]);

        let mono = DisplayAudio::new(48_000, 2, None);
        assert!(mono.append_frames(&[-7, 9], 2, 1));
        mono.read(0, &mut out[..2]);
        assert_eq!(out[..2], [-7, 9]);
        assert!(!mono.has_peaks());
        mono.finish();
        assert_eq!(mono.peaks_block_samples(), Some(256));
    }

    #[test]
    fn display_audio_blank_audio_is_silence() {
        let audio = DisplayAudio::silence(44_100, 396_900_000);
        assert_eq!(audio.sample_count(), 396_900_000);
        assert_eq!(audio.decoded(), 396_900_000);
        assert!(audio.finished());
        assert!(!audio.has_peaks());
        let mut out = [1i16; 3];
        audio.read(396_899_999, &mut out);
        assert_eq!(out[0], 0);
        let columns = legacy_waveform(&audio, 0, 4, 100, 1323, 1.0);
        assert_eq!(columns.min, vec![50, 50, 50, 50]);
        assert_eq!(columns.peak, vec![50, 50, 50, 50]);
    }

    #[test]
    fn display_audio_noise_audio_is_the_same_noise_on_every_read() {
        let audio = DisplayAudio::noise(44_100, 396_900_000);
        assert_eq!(audio.sample_count(), 396_900_000);
        assert_eq!(audio.decoded(), 396_900_000);
        assert!(audio.finished());
        let mut first = vec![0i16; 4096];
        let mut again = vec![0i16; 4096];
        audio.read(1_000_000, &mut first);
        audio.read(1_000_000, &mut again);
        assert_eq!(first, again);
        let low = *first.iter().min().unwrap();
        let high = *first.iter().max().unwrap();
        assert!(low < -16_000);
        assert!(high > 16_000);
        let mut past = [1i16; 3];
        audio.read(396_899_999, &mut past);
        assert_ne!(past[0], 0);
        assert_eq!(past[1], 0);
        assert_eq!(past[2], 0);
        let mut frames = [0i16; 2];
        audio.read_frames(1_000_000, 2, &mut frames);
        assert_eq!(frames[0], first[0]);
        assert_eq!(frames[1], first[1]);
    }

    #[test]
    fn waveform_columns_from_samples_at_close_zoom() {
        let audio = DisplayAudio::new(48_000, 33, None);
        let mut mono = vec![0i16; 33];
        mono[3] = 32767;
        mono[7] = -32768;
        mono[22] = 16384;
        mono[25] = -1;
        audio.append_frames(&mono, 33, 1);
        audio.finish();
        let columns = legacy_waveform(&audio, 0, 4, 100, 11, 1.0);
        assert_eq!(columns.min, vec![1, 50, 25, 50]);
        assert_eq!(columns.peak, vec![100, 50, 50, 50]);
        let loud = legacy_waveform(&audio, 0, 3, 100, 11, audio_scale_from_slider(75));
        assert_eq!(loud.min, vec![0, 50, 0]);
        assert_eq!(loud.peak, vec![100, 50, 50]);
    }

    #[test]
    fn two_opens_of_one_file_keep_their_own_samples() {
        let dir = std::env::temp_dir().join(format!("hikari-two-opens-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("a_track1_1ch_0.w64");
        let samples = ramp(5_000);
        fs::create_dir_all(&dir).expect("cache folder");
        fs::write(dir.join("a_track1_1ch_0.w64.1-0.part"), [1; 64]).expect("crash left-over");
        let first = disk_audio_store(&path, 1).expect("first store");
        assert_eq!(cache_parts_of(&path).len(), 1);
        assert!(first.append(&samples, 5_000));
        first.complete();
        let second = disk_audio_store(&path, 1).expect("second store");
        assert!(second.append(&samples[..1_000], 1_000));

        let mut read = vec![0i16; 5_000];
        first.read(0, 5_000, &mut read);
        assert_eq!(read, samples);
        drop(first);
        assert_eq!(fs::metadata(&path).expect("first cache").len(), 10_000);
        drop(second);
        assert!(cache_parts_of(&path).is_empty());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_audio_the_disk_cache_reads_back_frames_before_they_are_written() {
        let dir = std::env::temp_dir().join(format!("hikari-v1-disk-store-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let path = dir.join("a_track1_2ch_0.w64");
        let store = disk_audio_store(&path, 2).expect("disk store");
        const PIECES: i64 = 40;
        const FRAMES: i64 = 5000;
        let sample = |frame: i64, channel: i64| -> i16 {
            ((frame * 7 + channel * 3) % 30_011 - 15_000) as i16
        };
        let mut piece = vec![0i16; (FRAMES as usize) * 2];
        for p in 0..PIECES {
            for i in 0..FRAMES {
                for c in 0..2 {
                    piece[(i as usize) * 2 + (c as usize)] = sample(p * FRAMES + i, c);
                }
            }
            assert!(store.append(&piece, FRAMES));
            assert_eq!(store.frames(), (p + 1) * FRAMES);
            let start = (p * FRAMES - 1234).max(0);
            let count = (p + 1) * FRAMES - start;
            let mut out = vec![1i16; (count as usize) * 2];
            store.read(start, count, &mut out);
            for i in 0..count {
                for c in 0..2 {
                    assert_eq!(
                        out[(i as usize) * 2 + (c as usize)],
                        sample(start + i, c),
                        "frame {}",
                        start + i
                    );
                }
            }
        }
        store.complete();
        drop(store);
        assert!(cache_parts_of(&path).is_empty());
        assert_eq!(
            fs::metadata(&path).unwrap().len(),
            (PIECES * FRAMES * 4) as u64
        );
        let mut raw = Vec::new();
        File::open(&path).unwrap().read_to_end(&mut raw).unwrap();
        let all: Vec<i16> = raw
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&c| i16::from_ne_bytes(c))
            .collect();
        let mut i = 0i64;
        while i < PIECES * FRAMES {
            assert_eq!(all[(i as usize) * 2 + 1], sample(i, 1));
            i += 997;
        }
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn display_audio_a_store_that_cannot_keep_frames_fails_the_append() {
        struct Full;
        impl AudioStore for Full {
            fn append(&self, _: &[i16], _: i64) -> bool {
                false
            }
            fn read(&self, _: i64, _: i64, _: &mut [i16]) {}
            fn frames(&self) -> i64 {
                0
            }
            fn channels(&self) -> i32 {
                1
            }
        }
        let audio = DisplayAudio::new(48_000, 10, Some(Box::new(Full)));
        assert!(!audio.append_frames(&[1, 2], 2, 1));
        assert!(!audio.append_silence(5, 1));
        let mut out = [9i16; 2];
        audio.read(0, &mut out);
        assert_eq!(out[0], 0);
    }

    #[test]
    fn shared_audio_peaks_reports_no_audio_loading_too_long_and_buckets() {
        let peaks = SharedAudioPeaks::new();
        assert!(!peaks.is_noop());
        assert_eq!(peaks.sample_rate(), None);
        assert_eq!(peaks.peaks(0, 1000, 4), Err(AudioPeaksError::NoAudio));

        peaks.set_loading();
        assert_eq!(peaks.sample_rate(), None);
        assert_eq!(peaks.peaks(0, 1000, 4), Err(AudioPeaksError::Loading));

        let loading_audio = Arc::new(DisplayAudio::new(48_000, 48_000, Some(ram_audio_store(1))));
        peaks.set_audio(Some(Arc::clone(&loading_audio)));
        assert_eq!(peaks.sample_rate(), Some(48_000));
        assert_eq!(peaks.peaks(0, 1000, 4), Err(AudioPeaksError::Loading));

        let mut samples = vec![0i16; 4_800];
        samples[100] = -12_000;
        samples[200] = 15_000;
        assert!(loading_audio.append_frames(&samples, samples.len() as i64, 1));
        assert_eq!(
            peaks.peaks(0, 100, 0),
            Ok(hikari_seams::AudioPeakBuckets::default())
        );
        assert_eq!(
            peaks.peaks(100, 100, 4),
            Ok(hikari_seams::AudioPeakBuckets::default())
        );
        assert_eq!(
            peaks.peaks(0, 1_000_000, 4),
            Err(AudioPeaksError::TooLongWhileLoading)
        );
        let got = peaks.peaks(0, 100, 2).expect("peaks");
        assert_eq!(got.min, vec![-12_000, 0]);
        assert_eq!(got.max, vec![15_000, 0]);

        loading_audio.finish();
        let after_finish = peaks.peaks(0, 1_000_000, 4).expect("table peaks");
        assert_eq!(after_finish.min.len(), 4);
        assert_eq!(after_finish.max.len(), 4);

        peaks.clear();
        assert!(peaks.audio().is_none());
        assert_eq!(peaks.peaks(0, 100, 2), Err(AudioPeaksError::NoAudio));
    }
}
