//! `MediaBackend` over FFMS2: the owner types of `media`, as the helper's seam asks for them.

use crate::media::{self, MediaError};
use hikari_media_helper::backend::{
    self as seam, Attachment, AudioProperties, CannotOpen, Delay, Frame, SubtitlePacket, Text,
    TrackText, VideoProperties,
};
use hikari_media_protocol::replies::PixelFormat;

pub struct Ffms2;

fn text(error: MediaError) -> Text {
    Text(error.0)
}

impl seam::MediaBackend for Ffms2 {
    type Indexer = media::Indexer;
    type Index = media::Index;
    type Video = media::VideoSource;
    type Audio = media::AudioSource;
    type Resampler = media::Resampler;

    fn indexer(&self, path: &[u8]) -> Result<media::Indexer, Text> {
        media::Indexer::open(path).map_err(text)
    }

    fn read_index(&self, path: &[u8]) -> Result<media::Index, Text> {
        media::Index::read(path).map_err(text)
    }

    fn video(
        &self,
        path: &[u8],
        track: i32,
        index: &media::Index,
        threads: i32,
    ) -> Result<media::VideoSource, Text> {
        media::VideoSource::open(path, track, index, threads).map_err(text)
    }

    fn audio(
        &self,
        path: &[u8],
        track: i32,
        index: &media::Index,
        delay: Delay,
    ) -> Result<media::AudioSource, Text> {
        let delay = match delay {
            Delay::NoShift => media::Delay::NoShift,
            Delay::FirstVideoTrack => media::Delay::FirstVideoTrack,
        };
        media::AudioSource::open(path, track, index, delay).map_err(text)
    }

    fn resampler(
        &self,
        input: &AudioProperties,
        out_channels: i32,
        out_rate: i32,
    ) -> Option<media::Resampler> {
        let input = media::AudioProperties {
            channel_layout: input.channel_layout,
            sample_count: input.samples,
            origin_us: input.origin_us,
            sample_format: input.sample_format,
            sample_rate: input.sample_rate,
            bits_per_sample: input.bits_per_sample,
            channels: input.channels,
        };
        media::Resampler::open(&input, out_channels, out_rate)
    }

    fn pixel_format(&self, format: i32) -> Option<PixelFormat> {
        media::pixel_format(format).map(|format| PixelFormat {
            name: format.name,
            rgb: format.rgb,
            components: format.components,
            chroma_shift_x: format.chroma_shift_x,
            chroma_shift_y: format.chroma_shift_y,
            bit_depth: format.bit_depth,
        })
    }

    fn chapters(
        &self,
        path: &[u8],
        each: &mut dyn FnMut(i64, i64, &[u8]) -> bool,
    ) -> Result<(), CannotOpen> {
        media::chapters(path, |start, end, title| each(start, end, title))
            .map_err(|media::CannotOpen| CannotOpen)
    }

    fn subtitles(
        &self,
        path: &[u8],
        track: i32,
        each: &mut dyn FnMut(&SubtitlePacket<'_>) -> bool,
    ) -> Result<(), CannotOpen> {
        media::subtitles(path, track, |packet| {
            each(&SubtitlePacket {
                start_ms: packet.start_ms,
                duration_ms: packet.duration_ms,
                total_ms: packet.total_ms,
                line: packet.line,
            })
        })
        .map_err(|media::CannotOpen| CannotOpen)
    }
}

impl seam::Indexer for media::Indexer {
    type Index = media::Index;

    fn track_count(&self) -> i32 {
        media::Indexer::track_count(self)
    }

    fn track_type(&self, track: i32) -> i32 {
        media::Indexer::track_type(self, track)
    }

    fn text(&self, track: i32, which: TrackText) -> Option<Vec<u8>> {
        let which = match which {
            TrackText::Name => media::TrackText::Name,
            TrackText::Language => media::TrackText::Language,
            TrackText::Codec => media::TrackText::Codec,
            TrackText::SubtitleFormat => media::TrackText::SubtitleFormat,
            TrackText::SubtitleExtradata => media::TrackText::SubtitleExtradata,
        };
        media::Indexer::text(self, track, which)
    }

    fn index_audio(&mut self, track: Option<i32>) {
        media::Indexer::index_audio(self, track);
    }

    fn index(
        self,
        ignore_errors: bool,
        progress: &mut dyn FnMut(i64, i64) -> bool,
    ) -> Result<media::Index, Text> {
        media::Indexer::index(self, ignore_errors, progress).map_err(text)
    }

    fn attachment(&self, track: i32, each: &mut dyn FnMut(&Attachment<'_>)) -> bool {
        media::Indexer::attachment(self, track, |a| {
            each(&Attachment {
                filename: a.filename,
                mimetype: a.mimetype,
                data: a.data,
            });
        })
    }
}

impl seam::Index for media::Index {
    fn belongs_to(&self, source: &[u8]) -> Result<(), Text> {
        media::Index::belongs_to(self, source).map_err(text)
    }

    fn write(&self, path: &[u8]) -> Result<(), Text> {
        media::Index::write(self, path).map_err(text)
    }

    fn track_count(&self) -> i32 {
        media::Index::track_count(self)
    }

    fn track_type(&self, track: i32) -> i32 {
        media::Index::track_type(self, track)
    }

    fn first_track(&self, track_type: i32) -> Option<i32> {
        media::Index::first_track(self, track_type)
    }
}

impl seam::Video for media::VideoSource {
    fn properties(&self) -> VideoProperties {
        let p = media::VideoSource::properties(self);
        VideoProperties {
            fps_num: p.fps_num,
            fps_den: p.fps_den,
            time_base_num: p.time_base_num,
            time_base_den: p.time_base_den,
            frames: p.frames,
            sar_num: p.sar_num,
            sar_den: p.sar_den,
        }
    }

    fn frame_info(&self, frame: i32) -> Option<(i64, bool)> {
        media::VideoSource::frame_info(self, frame)
    }

    fn frame(&mut self, frame: i32) -> Result<Frame<'_>, Text> {
        let f = media::VideoSource::frame(self, frame).map_err(text)?;
        Ok(Frame {
            pixels: f.pixels,
            stride: f.stride,
            width: f.width,
            height: f.height,
            encoded_width: f.encoded_width,
            encoded_height: f.encoded_height,
            encoded_pixel_format: f.encoded_pixel_format,
            color_space: f.color_space,
            color_range: f.color_range,
            primaries: f.primaries,
            transfer: f.transfer,
        })
    }

    fn output_bgra(&mut self, width: i32, height: i32) -> Result<(), Text> {
        media::VideoSource::output_bgra(self, width, height).map_err(text)
    }

    fn input_matrix(&mut self, color_space: i32, color_range: i32) -> Result<(), Text> {
        media::VideoSource::input_matrix(self, color_space, color_range).map_err(text)
    }
}

impl seam::Audio for media::AudioSource {
    fn properties(&self) -> AudioProperties {
        let p = media::AudioSource::properties(self);
        AudioProperties {
            channel_layout: p.channel_layout,
            samples: p.sample_count,
            origin_us: p.origin_us,
            sample_format: p.sample_format,
            sample_rate: p.sample_rate,
            bits_per_sample: p.bits_per_sample,
            channels: p.channels,
        }
    }

    fn frame_bytes(&self) -> usize {
        media::AudioSource::frame_bytes(self)
    }

    fn output_display(&mut self) -> Result<i64, Text> {
        media::AudioSource::output_display(self).map_err(text)
    }

    fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), Text> {
        media::AudioSource::read(self, out, start, count).map_err(text)
    }
}

impl seam::Resampler for media::Resampler {
    fn convert(&mut self, out: &mut [f32], input: Option<&[u8]>) -> Result<usize, Text> {
        media::Resampler::convert(self, out, input).map_err(text)
    }
}
