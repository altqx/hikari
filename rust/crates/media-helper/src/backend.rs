//! What the helper needs from a decoder library. `hikari-ffms2-bridge` implements it over FFMS2; the tests implement it
//! with synthetic media.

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
    pub const ATTACHMENT: i32 = 4;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackText {
    Name,
    Language,
    Codec,
    SubtitleFormat,
    SubtitleExtradata,
}

pub struct Attachment<'a> {
    pub filename: Option<&'a [u8]>,
    pub mimetype: &'a [u8],
    pub data: &'a [u8],
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoProperties {
    pub fps_num: i64,
    pub fps_den: i64,
    pub time_base_num: i64,
    pub time_base_den: i64,
    pub frames: i32,
    pub sar_num: i32,
    pub sar_den: i32,
}

/// A decoded frame, valid until the next call on its source.
pub struct Frame<'a> {
    /// The first plane: `stride` bytes per row, `height` rows.
    pub pixels: &'a [u8],
    pub stride: usize,
    pub width: i32,
    pub height: i32,
    pub encoded_width: i32,
    pub encoded_height: i32,
    pub encoded_pixel_format: i32,
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioProperties {
    pub channel_layout: i64,
    pub samples: i64,
    /// The first sample's time.
    pub origin_us: i64,
    /// FFMS2's sample format number.
    pub sample_format: i32,
    pub sample_rate: i32,
    pub bits_per_sample: i32,
    pub channels: i32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delay {
    /// Sample 0 is the first decoded sample; its time is the origin.
    NoShift,
    /// Sample 0 is at the first video frame.
    FirstVideoTrack,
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
    type Video: Video;
    type Audio: Audio;
    type Resampler: Resampler;

    fn indexer(&self, path: &[u8]) -> Result<Self::Indexer, Text>;
    fn read_index(&self, path: &[u8]) -> Result<Self::Index, Text>;
    /// A source on `track` that decodes on `threads` threads. Sources may be opened on any thread.
    fn video(
        &self,
        path: &[u8],
        track: i32,
        index: &Self::Index,
        threads: i32,
    ) -> Result<Self::Video, Text>;
    fn audio(
        &self,
        path: &[u8],
        track: i32,
        index: &Self::Index,
        delay: Delay,
    ) -> Result<Self::Audio, Text>;
    /// From `input`'s format to interleaved float; `None` when it can't convert.
    fn resampler(
        &self,
        input: &AudioProperties,
        out_channels: i32,
        out_rate: i32,
    ) -> Option<Self::Resampler>;
    /// The name and shape of a pixel format number, `None` for an unknown one.
    fn pixel_format(&self, format: i32) -> Option<hikari_media_protocol::replies::PixelFormat>;
    /// Each chapter's start and end in microseconds and its title; `each` returns false to stop.
    fn chapters(
        &self,
        path: &[u8],
        each: &mut dyn FnMut(i64, i64, &[u8]) -> bool,
    ) -> Result<(), CannotOpen>;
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
    /// Also indexes `track`, or every audio track for `None`. Only video is indexed otherwise.
    fn index_audio(&mut self, track: Option<i32>);
    /// `progress` gets bytes done and total, and returns false to cancel.
    fn index(
        self,
        ignore_errors: bool,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<Self::Index, Text>;
    /// Calls `each` with the track's attachment; false when it has none.
    fn attachment(&self, track: i32, each: &mut dyn FnMut(&Attachment<'_>)) -> bool;
}

/// A finished index. Video sources on several threads read it at once.
pub trait Index: Send + Sync + 'static {
    /// Whether the index was made from `source`.
    fn belongs_to(&self, source: &[u8]) -> Result<(), Text>;
    fn write(&self, path: &[u8]) -> Result<(), Text>;
    fn track_count(&self) -> i32;
    fn track_type(&self, track: i32) -> i32;
    fn first_track(&self, track_type: i32) -> Option<i32>;
}

pub trait Video: Send + 'static {
    fn properties(&self) -> VideoProperties;
    /// The frame's PTS and whether it is a keyframe, `None` out of range.
    fn frame_info(&self, frame: i32) -> Option<(i64, bool)>;
    fn frame(&mut self, frame: i32) -> Result<Frame<'_>, Text>;
    /// BGRA output at `width` by `height`, bicubic.
    fn output_bgra(&mut self, width: i32, height: i32) -> Result<(), Text>;
    /// Decodes as if the source's matrix and range were these.
    fn input_matrix(&mut self, color_space: i32, color_range: i32) -> Result<(), Text>;
}

pub trait Audio: Send + 'static {
    fn properties(&self) -> AudioProperties;
    /// Bytes of one sample on every output channel.
    fn frame_bytes(&self) -> usize;
    /// S16, stereo for more than one channel, else mono. Returns the output channel layout.
    fn output_display(&mut self) -> Result<i64, Text>;
    /// Decodes `count` samples from `start` into the front of `out`. On failure, the samples decoded first are kept.
    fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), Text>;
}

pub trait Resampler: Send + 'static {
    /// Converts whole input frames, or flushes for `None`, into the front of `out`. Returns the frames written.
    fn convert(&mut self, out: &mut [f32], input: Option<&[u8]>) -> Result<usize, Text>;
}
