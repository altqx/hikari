use hikari_media_helper::backend::{
    Audio, AudioProperties, CannotOpen, Index, Indexer, MediaBackend, SubtitlePacket, Text,
    TrackText, track,
};
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

#[derive(Clone, Debug)]
pub struct FakeTrack {
    pub kind: i32,
    pub name: Option<Vec<u8>>,
    pub language: Option<Vec<u8>>,
    pub codec: Vec<u8>,
    pub packets: Vec<(i64, i64, Vec<u8>)>,
    pub extradata: Vec<u8>,
}

impl FakeTrack {
    pub fn of(kind: i32) -> Self {
        FakeTrack {
            kind,
            name: None,
            language: None,
            codec: Vec::new(),
            packets: Vec::new(),
            extradata: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FakeFile {
    pub tracks: Vec<FakeTrack>,
    pub sample_rate: i32,
    pub channels: i32,
    pub samples: i64,
}

impl FakeFile {
    pub fn video() -> Self {
        FakeFile {
            tracks: vec![FakeTrack::of(track::VIDEO), FakeTrack::of(track::AUDIO)],
            sample_rate: 8000,
            channels: 2,
            samples: 20_000,
        }
    }
}

/// Sample `n` of channel `c` as S16: a ramp.
pub fn sample(n: i64, c: i64) -> i16 {
    ((n * 2 + c) % 30_000) as i16
}

#[derive(Default)]
pub struct Counts {
    pub indexings: AtomicUsize,
}

#[derive(Clone, Default)]
pub struct Fake {
    pub files: Arc<Mutex<HashMap<Vec<u8>, FakeFile>>>,
    pub counts: Arc<Counts>,
    pub progress_steps: Arc<AtomicI32>,
}

impl Fake {
    pub fn with(path: &[u8], file: FakeFile) -> Self {
        let fake = Fake::default();
        fake.files.lock().unwrap().insert(path.to_vec(), file);
        fake.progress_steps.store(4, Ordering::SeqCst);
        fake
    }

    fn file(&self, path: &[u8]) -> Result<FakeFile, Text> {
        self.files
            .lock()
            .unwrap()
            .get(path)
            .cloned()
            .ok_or_else(|| Text::new(b"no such file"))
    }
}

pub struct FakeIndexer {
    fake: Fake,
    path: Vec<u8>,
    file: FakeFile,
}

#[derive(Debug)]
pub struct FakeIndex {
    source: Vec<u8>,
    file: FakeFile,
}

impl MediaBackend for Fake {
    type Indexer = FakeIndexer;
    type Index = FakeIndex;
    type Audio = FakeAudio;

    fn indexer(&self, path: &[u8]) -> Result<FakeIndexer, Text> {
        Ok(FakeIndexer {
            fake: self.clone(),
            path: path.to_vec(),
            file: self.file(path)?,
        })
    }

    fn read_index(&self, path: &[u8]) -> Result<FakeIndex, Text> {
        let source = fs::read(std::str::from_utf8(path).unwrap())
            .map_err(|_| Text::new(b"unreadable index"))?;
        Ok(FakeIndex {
            file: self.file(&source)?,
            source,
        })
    }

    fn audio(&self, _path: &[u8], track: i32, index: &FakeIndex) -> Result<FakeAudio, Text> {
        if index.file.tracks.get(track as usize).map(|t| t.kind) != Some(track::AUDIO) {
            return Err(Text::new(b"not an audio track"));
        }
        Ok(FakeAudio {
            file: index.file.clone(),
        })
    }

    fn subtitles(
        &self,
        path: &[u8],
        track: i32,
        each: &mut dyn FnMut(&SubtitlePacket<'_>) -> bool,
    ) -> Result<(), CannotOpen> {
        let file = self.file(path).map_err(|_| CannotOpen)?;
        let track = file.tracks.get(track as usize).ok_or(CannotOpen)?;
        for (start_ms, duration_ms, line) in &track.packets {
            let packet = SubtitlePacket {
                start_ms: *start_ms,
                duration_ms: *duration_ms,
                total_ms: i64::MIN,
                line,
            };
            if !each(&packet) {
                break;
            }
        }
        Ok(())
    }
}

impl Indexer for FakeIndexer {
    type Index = FakeIndex;

    fn track_count(&self) -> i32 {
        self.file.tracks.len() as i32
    }

    fn track_type(&self, track: i32) -> i32 {
        self.file.tracks.get(track as usize).map_or(-1, |t| t.kind)
    }

    fn text(&self, track: i32, which: TrackText) -> Option<Vec<u8>> {
        let t = self.file.tracks.get(track as usize)?;
        match which {
            TrackText::Name => t.name.clone(),
            TrackText::Language => t.language.clone(),
            TrackText::Codec | TrackText::SubtitleFormat => Some(t.codec.clone()),
            TrackText::SubtitleExtradata => Some(t.extradata.clone()),
        }
    }

    fn index_audio(&mut self, _track: i32) {}

    fn index(
        self,
        _ignore_errors: bool,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<FakeIndex, Text> {
        self.fake.counts.indexings.fetch_add(1, Ordering::SeqCst);
        let steps = i64::from(self.fake.progress_steps.load(Ordering::SeqCst));
        for done in 0..=steps {
            if !progress(done * 100, steps * 100) {
                return Err(Text::new(b"Cancelled by the user"));
            }
        }
        Ok(FakeIndex {
            source: self.path,
            file: self.file,
        })
    }
}

impl Index for FakeIndex {
    fn belongs_to(&self, source: &[u8]) -> Result<(), Text> {
        if self.source == source {
            Ok(())
        } else {
            Err(Text::new(b"index mismatch"))
        }
    }

    fn write(&self, path: &[u8]) -> Result<(), Text> {
        fs::write(std::str::from_utf8(path).unwrap(), &self.source)
            .map_err(|_| Text::new(b"cannot write"))
    }
}

pub struct FakeAudio {
    file: FakeFile,
}

impl Audio for FakeAudio {
    fn properties(&self) -> AudioProperties {
        AudioProperties {
            samples: self.file.samples,
            sample_rate: self.file.sample_rate,
            channels: self.file.channels,
        }
    }

    fn output_display(&mut self) -> Result<i64, Text> {
        Ok(if self.file.channels > 1 { 3 } else { 4 })
    }

    fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), Text> {
        let channels = i64::from(self.file.channels.min(2));
        for n in 0..count {
            if start + n == self.file.samples / 2 + 1 {
                return Err(Text::new(b"bad packet"));
            }
            for c in 0..channels {
                let at = ((n * channels + c) * 2) as usize;
                out[at..at + 2].copy_from_slice(&sample(start + n, c).to_le_bytes());
            }
        }
        Ok(())
    }
}
