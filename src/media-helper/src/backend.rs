//! What the helper needs from a decoder library. `hikari-ffms2` implements it over FFMS2; the tests implement it with
//! synthetic media.

/// A decoder library's error text, as its bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text(pub Vec<u8>);

impl Text {
    pub fn new(text: &[u8]) -> Text {
        Text(text.to_vec())
    }
}

/// A track's type, as FFMS2 numbers them.
pub mod track {
    pub const VIDEO: i32 = 0;
    pub const AUDIO: i32 = 1;
    pub const SUBTITLE: i32 = 3;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackText {
    Name = 0,
    Language = 1,
    Codec = 2,
    SubtitleFormat = 3,
    SubtitleExtradata = 4,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioProperties {
    pub samples: i64,
    pub sample_rate: i32,
    pub channels: i32,
}

pub struct SubtitlePacket<'a> {
    pub start_ms: i64,
    pub duration_ms: i64,
    /// The track's length, `i64::MIN` when the container doesn't say.
    pub total_ms: i64,
    /// The packet's bytes up to its first NUL.
    pub line: &'a [u8],
}

/// The container couldn't be opened, or has no such stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CannotOpen;

pub trait MediaBackend: Send + Sync + 'static {
    type Indexer: Indexer<Index = Self::Index>;
    type Index: Index;
    type Audio: Audio;

    fn indexer(&self, path: &[u8]) -> Result<Self::Indexer, Text>;
    fn read_index(&self, path: &[u8]) -> Result<Self::Index, Text>;
    /// Sample 0 is at the first video frame.
    fn audio(&self, path: &[u8], track: i32, index: &Self::Index) -> Result<Self::Audio, Text>;
    /// Every packet of `track` from the file's start; `each` returns false to stop.
    fn subtitles(
        &self,
        path: &[u8],
        track: i32,
        each: &mut dyn FnMut(&SubtitlePacket<'_>) -> bool,
    ) -> Result<(), CannotOpen>;
}

/// An indexer on one file. Dropping it unspent cancels it.
pub trait Indexer: Sized {
    type Index;
    fn track_count(&self) -> i32;
    fn track_type(&self, track: i32) -> i32;
    fn text(&self, track: i32, which: TrackText) -> Option<Vec<u8>>;
    /// Also indexes `track`. Only video is indexed otherwise.
    fn index_audio(&mut self, track: i32);
    /// `progress` gets bytes done and total, and returns false to cancel.
    fn index(
        self,
        ignore_errors: bool,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Self::Index, Text>;
}

/// A finished index.
pub trait Index: Send + Sync + 'static {
    /// Whether the index was made from `source`.
    fn belongs_to(&self, source: &[u8]) -> Result<(), Text>;
    fn write(&self, path: &[u8]) -> Result<(), Text>;
}

pub trait Audio: Send + 'static {
    fn properties(&self) -> AudioProperties;
    /// S16, stereo for more than one channel, else mono. Returns the output channel layout.
    fn output_display(&mut self) -> Result<i64, Text>;
    /// Decodes `count` samples from `start` into the front of `out`. On failure, the samples decoded first are kept.
    fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), Text>;
}
