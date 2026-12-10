//! A MediaBackend over synthetic files: frames whose pixels name their frame, a counting audio ramp, and texts.

use hikari_media_helper::backend::{
    Attachment, Audio, AudioProperties, CannotOpen, Delay, Frame, Index, Indexer, MediaBackend,
    Resampler, SubtitlePacket, Text, TrackText, Video, VideoProperties, track,
};
use hikari_media_protocol::replies::PixelFormat;
use std::collections::HashMap;
use std::fs;
use std::sync::atomic::{AtomicI32, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

/// A filename when it has one, a MIME type and the bytes.
pub type FakeAttachment = (Option<Vec<u8>>, Vec<u8>, Vec<u8>);

#[derive(Clone, Debug)]
pub struct FakeTrack {
    pub kind: i32,
    pub name: Option<Vec<u8>>,
    pub language: Option<Vec<u8>>,
    pub codec: Vec<u8>,
    pub attachment: Option<FakeAttachment>,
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
            attachment: None,
            packets: Vec::new(),
            extradata: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct FakeFile {
    pub tracks: Vec<FakeTrack>,
    pub frames: i32,
    pub width: i32,
    pub height: i32,
    /// Every `keyframe_every`th frame is a keyframe.
    pub keyframe_every: i32,
    /// Frames that fail to decode.
    pub broken: Vec<i32>,
    pub sample_rate: i32,
    pub channels: i32,
    pub samples: i64,
    pub chapters: Vec<(i64, i64, Vec<u8>)>,
}

impl FakeFile {
    pub fn video(frames: i32, width: i32, height: i32) -> Self {
        FakeFile {
            tracks: vec![FakeTrack::of(track::VIDEO), FakeTrack::of(track::AUDIO)],
            frames,
            width,
            height,
            keyframe_every: 4,
            broken: Vec::new(),
            sample_rate: 8000,
            channels: 2,
            samples: 20_000,
            chapters: Vec::new(),
        }
    }
}

/// The BGRA of `frame`: blue is the frame number, green the column, red the row.
pub fn pixel(frame: i32, x: usize, y: usize) -> [u8; 4] {
    [frame as u8, x as u8, y as u8, 255]
}

/// Sample `n` of channel `c` as S16: a ramp.
pub fn sample(n: i64, c: i64) -> i16 {
    ((n * 2 + c) % 30_000) as i16
}

#[derive(Default)]
pub struct Counts {
    pub indexings: AtomicUsize,
    pub video_opens: AtomicUsize,
    pub index_reads: AtomicUsize,
}

#[derive(Clone, Default)]
pub struct Fake {
    pub files: Arc<Mutex<HashMap<Vec<u8>, FakeFile>>>,
    pub counts: Arc<Counts>,
    /// The progress steps each indexing reports.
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

/// An index is the file it was made from; written, it is that path's bytes.
#[derive(Debug)]
pub struct FakeIndex {
    source: Vec<u8>,
    file: FakeFile,
}

impl MediaBackend for Fake {
    type Indexer = FakeIndexer;
    type Index = FakeIndex;
    type Video = FakeVideo;
    type Audio = FakeAudio;
    type Resampler = FakeResampler;

    fn indexer(&self, path: &[u8]) -> Result<FakeIndexer, Text> {
        Ok(FakeIndexer {
            fake: self.clone(),
            path: path.to_vec(),
            file: self.file(path)?,
        })
    }

    fn read_index(&self, path: &[u8]) -> Result<FakeIndex, Text> {
        self.counts.index_reads.fetch_add(1, Ordering::SeqCst);
        let source = fs::read(std::str::from_utf8(path).unwrap())
            .map_err(|_| Text::new(b"unreadable index"))?;
        Ok(FakeIndex {
            file: self.file(&source)?,
            source,
        })
    }

    fn video(
        &self,
        _path: &[u8],
        track: i32,
        index: &FakeIndex,
        _threads: i32,
    ) -> Result<FakeVideo, Text> {
        if index.file.tracks.get(track as usize).map(|t| t.kind) != Some(track::VIDEO) {
            return Err(Text::new(b"not a video track"));
        }
        self.counts.video_opens.fetch_add(1, Ordering::SeqCst);
        Ok(FakeVideo {
            file: index.file.clone(),
            buffer: Vec::new(),
            matrix: None,
        })
    }

    fn audio(
        &self,
        _path: &[u8],
        track: i32,
        index: &FakeIndex,
        _delay: Delay,
    ) -> Result<FakeAudio, Text> {
        if index.file.tracks.get(track as usize).map(|t| t.kind) != Some(track::AUDIO) {
            return Err(Text::new(b"not an audio track"));
        }
        Ok(FakeAudio {
            file: index.file.clone(),
            display: None,
        })
    }

    fn resampler(
        &self,
        input: &AudioProperties,
        out_channels: i32,
        out_rate: i32,
    ) -> Option<FakeResampler> {
        (input.sample_rate > 0).then_some(FakeResampler {
            in_channels: input.channels as usize,
            out_channels: out_channels as usize,
            in_rate: i64::from(input.sample_rate),
            out_rate: i64::from(out_rate),
            pending: 0,
            tail: 3,
        })
    }

    fn pixel_format(&self, format: i32) -> Option<PixelFormat> {
        (format == 0).then(|| PixelFormat {
            name: b"yuv420p".to_vec(),
            rgb: false,
            components: 3,
            chroma_shift_x: 1,
            chroma_shift_y: 1,
            bit_depth: 8,
        })
    }

    fn chapters(
        &self,
        path: &[u8],
        each: &mut dyn FnMut(i64, i64, &[u8]) -> bool,
    ) -> Result<(), CannotOpen> {
        let file = self.file(path).map_err(|_| CannotOpen)?;
        for (start, end, title) in &file.chapters {
            if !each(*start, *end, title) {
                break;
            }
        }
        Ok(())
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

    fn index_audio(&mut self, _track: Option<i32>) {}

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

    fn attachment(&self, track: i32, each: &mut dyn FnMut(&Attachment<'_>)) -> bool {
        let Some((filename, mimetype, data)) = self
            .file
            .tracks
            .get(track as usize)
            .and_then(|t| t.attachment.as_ref())
        else {
            return false;
        };
        each(&Attachment {
            filename: filename.as_deref(),
            mimetype,
            data,
        });
        true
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

    fn track_count(&self) -> i32 {
        self.file.tracks.len() as i32
    }

    fn track_type(&self, track: i32) -> i32 {
        self.file.tracks.get(track as usize).map_or(-1, |t| t.kind)
    }

    fn first_track(&self, track_type: i32) -> Option<i32> {
        self.file
            .tracks
            .iter()
            .position(|t| t.kind == track_type)
            .map(|t| t as i32)
    }
}

pub struct FakeVideo {
    file: FakeFile,
    buffer: Vec<u8>,
    matrix: Option<(i32, i32)>,
}

/// Rows are padded to this many bytes past the picture.
pub const PADDING: usize = 8;

impl Video for FakeVideo {
    fn properties(&self) -> VideoProperties {
        VideoProperties {
            fps_num: 25,
            fps_den: 1,
            time_base_num: 1,
            time_base_den: 1000,
            frames: self.file.frames,
            sar_num: 1,
            sar_den: 1,
        }
    }

    fn frame_info(&self, frame: i32) -> Option<(i64, bool)> {
        (0..self.file.frames)
            .contains(&frame)
            .then(|| (i64::from(frame) * 40, frame % self.file.keyframe_every == 0))
    }

    fn frame(&mut self, frame: i32) -> Result<Frame<'_>, Text> {
        if self.file.broken.contains(&frame) {
            return Err(Text::new(b"broken frame"));
        }
        let (width, height) = (self.file.width as usize, self.file.height as usize);
        let stride = width * 4 + PADDING;
        self.buffer = vec![0xAB; stride * height];
        for y in 0..height {
            for x in 0..width {
                let mut p = pixel(frame, x, y);
                if let Some((space, _)) = self.matrix {
                    p[3] = space as u8;
                }
                self.buffer[y * stride + x * 4..][..4].copy_from_slice(&p);
            }
        }
        Ok(Frame {
            pixels: &self.buffer,
            stride,
            width: self.file.width,
            height: self.file.height,
            encoded_width: self.file.width,
            encoded_height: self.file.height,
            encoded_pixel_format: 0,
            color_space: 1,
            color_range: 1,
            primaries: 1,
            transfer: 1,
        })
    }

    fn output_bgra(&mut self, _width: i32, _height: i32) -> Result<(), Text> {
        Ok(())
    }

    fn input_matrix(&mut self, color_space: i32, color_range: i32) -> Result<(), Text> {
        self.matrix = Some((color_space, color_range));
        Ok(())
    }
}

pub struct FakeAudio {
    file: FakeFile,
    display: Option<i64>,
}

impl Audio for FakeAudio {
    fn properties(&self) -> AudioProperties {
        AudioProperties {
            channel_layout: 3,
            samples: self.file.samples,
            origin_us: -21,
            sample_format: 1,
            sample_rate: self.file.sample_rate,
            bits_per_sample: 16,
            channels: self.file.channels,
        }
    }

    fn frame_bytes(&self) -> usize {
        2 * self.channels_out()
    }

    fn output_display(&mut self) -> Result<i64, Text> {
        let layout = if self.file.channels > 1 { 3 } else { 4 };
        self.display = Some(layout);
        Ok(layout)
    }

    fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), Text> {
        let channels = self.channels_out() as i64;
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

impl FakeAudio {
    fn channels_out(&self) -> usize {
        match self.display {
            Some(_) if self.file.channels > 1 => 2,
            Some(_) => 1,
            None => self.file.channels as usize,
        }
    }
}

/// Makes `in * out_rate / in_rate` frames of each input, holding back what doesn't fit, then a short tail on flush.
pub struct FakeResampler {
    in_channels: usize,
    out_channels: usize,
    in_rate: i64,
    out_rate: i64,
    pending: usize,
    tail: usize,
}

impl Resampler for FakeResampler {
    fn convert(&mut self, out: &mut [f32], input: Option<&[u8]>) -> Result<usize, Text> {
        let room = out.len() / self.out_channels;
        match input {
            Some(input) => {
                let frames = input.len() / (2 * self.in_channels);
                self.pending += (frames as i64 * self.out_rate / self.in_rate) as usize;
            }
            None => {
                self.pending += std::mem::take(&mut self.tail);
            }
        }
        let made = self.pending.min(room);
        self.pending -= made;
        out[..made * self.out_channels].fill(0.25);
        Ok(made)
    }
}
