#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum SampleFormat {
    #[default]
    Unknown = 0,
    U8 = 1,
    S16 = 2,
    S32 = 3,
    F32 = 4,
    F64 = 5,
}

impl SampleFormat {
    pub fn from_protocol(value: i32) -> Self {
        match value {
            0 => Self::U8,
            1 => Self::S16,
            2 => Self::S32,
            3 => Self::F32,
            4 => Self::F64,
            _ => Self::Unknown,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceError {
    NotOpen,
    EndOfStream,
    InvalidInput,
    Unsupported,
    Cancelled,
    Stale,
    Busy,
    HelperLost,
    MissingDependency,
    BackendFailure,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct AudioInfo {
    pub track: i32,
    pub format: SampleFormat,
    pub sample_rate: i32,
    pub bits_per_sample: i32,
    pub channels: i32,
    pub channel_layout: i64,
    pub sample_count: i64,
    pub origin_microseconds: i64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioBlock {
    pub start: i64,
    pub count: i64,
    pub channels: i32,
    pub samples: Vec<u8>,
}

impl AudioBlock {
    pub fn sample_i16(&self, frame: i64, channel: i32) -> i16 {
        let idx = ((frame as usize) * (self.channels as usize) + (channel as usize)) * 2;
        i16::from_le_bytes([self.samples[idx], self.samples[idx + 1]])
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct AudioTrack {
    pub index: i32,
    pub has_name: bool,
    pub has_language: bool,
    pub name: String,
    pub language: String,
    pub codec: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct MediaProbe {
    pub has_video: bool,
    pub audio: Vec<AudioTrack>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum AudioStage {
    Indexer = 0,
    Indexing = 1,
    Source = 2,
    Convert = 3,
    Read = 4,
    #[default]
    Host = 5,
}

impl AudioStage {
    pub fn from_protocol(value: u8) -> Self {
        match value {
            0 => Self::Indexer,
            1 => Self::Indexing,
            2 => Self::Source,
            3 => Self::Convert,
            4 => Self::Read,
            _ => Self::Host,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AudioFailure {
    pub error: SourceError,
    pub stage: AudioStage,
    pub message: String,
    pub samples: Vec<u8>,
}

impl Default for AudioFailure {
    fn default() -> Self {
        Self {
            error: SourceError::BackendFailure,
            stage: AudioStage::Host,
            message: String::new(),
            samples: Vec::new(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct BlockRead {
    pub start: i64,
    pub frames: i64,
    pub decode: i64,
    pub fresh: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DisplayAudioOpened {
    pub info: AudioInfo,
    pub new_index: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct IndexRequest {
    pub audio_track: i32,
    pub index_file: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct SourceTimeline {
    pub track: i32,
    pub fps_numerator: i64,
    pub fps_denominator: i64,
    pub time_base_numerator: i64,
    pub time_base_denominator: i64,
    pub pts: Vec<i64>,
    pub first_audio_track: i32,
    pub audio_tracks: Vec<i32>,
    pub keyframes: Vec<i32>,
    pub new_index: bool,
    pub handoff_index_file: String,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct PcmStream {
    pub start: i64,
    pub count: i64,
    pub sample_rate: i32,
    pub channels: i32,
    pub total_frames: i64,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct PcmChunk {
    pub frame: i64,
    pub count: i64,
    pub end: bool,
    pub samples: Vec<f32>,
}

pub type ProgressCallback = Box<dyn FnMut(i64, i64) + Send>;
pub type ProbedCallback = Box<dyn FnOnce(Result<MediaProbe, AudioFailure>) + Send>;
pub type OpenedCallback = Box<dyn FnOnce(Result<DisplayAudioOpened, AudioFailure>) + Send>;
pub type ReadCallback = Box<dyn FnOnce(Result<AudioBlock, AudioFailure>) + Send>;

pub trait DisplayAudioPort: Send + Sync {
    fn probe(&self, path: &str, done: ProbedCallback);
    fn open_display_audio(
        &self,
        path: &str,
        track: i32,
        index_file: &str,
        progress: ProgressCallback,
        done: OpenedCallback,
    );
    fn display_audio(&self, read: BlockRead, done: ReadCallback);
    fn cancel_display(&self);
    fn close_display(&self) {}
}
