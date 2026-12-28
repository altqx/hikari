//! The helper's payloads as typed values, each encoding exactly as `reply::layout` lays it out.

use hikari_helper_messages::Writer;

/// Where an open or a display read failed. The host shows a different message for each.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Stage {
    Indexer = 0,
    Indexing = 1,
    Source = 2,
    Convert = 3,
    Read = 4,
    Host = 5,
}

/// The failure of Open, Probe, Index, OpenDisplayAudio and DisplayRead (other than a failed read).
pub fn staged(stage: Stage, text: &[u8]) -> Vec<u8> {
    let mut out = Writer::new();
    out.u8(stage as u8).str(text);
    out.into_vec()
}

/// A Progress frame of indexing: bytes done of the file's total.
pub fn indexing(done: i64, total: i64) -> Vec<u8> {
    let mut out = Writer::new();
    out.i64(done).i64(total);
    out.into_vec()
}

/// The Ok terminal of FrameBatch and Attachments.
pub fn count(count: i32) -> Vec<u8> {
    let mut out = Writer::new();
    out.i32(count);
    out.into_vec()
}

/// What FFmpeg says about the encoded pixel format; all empty and zero when it doesn't know it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PixelFormat {
    pub name: Vec<u8>,
    pub rgb: bool,
    pub components: i32,
    pub chroma_shift_x: i32,
    pub chroma_shift_y: i32,
    pub bit_depth: i32,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Opened {
    pub track: i32,
    pub fps_num: i64,
    pub fps_den: i64,
    pub time_base_num: i64,
    pub time_base_den: i64,
    pub pts: Vec<i64>,
    /// -1 when there is none.
    pub first_audio_track: i32,
    pub audio_tracks: Vec<i32>,
    pub keyframes: Vec<i32>,
    pub new_index: bool,
    pub handed_off: bool,
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
    pub pixel_format: PixelFormat,
}

impl Opened {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::with_capacity(160 + 8 * self.pts.len() + 4 * self.keyframes.len());
        out.i32(self.track)
            .i64(self.fps_num)
            .i64(self.fps_den)
            .i64(self.time_base_num)
            .i64(self.time_base_den);
        i64s(&mut out, &self.pts);
        out.i32(self.first_audio_track);
        i32s(&mut out, &self.audio_tracks);
        i32s(&mut out, &self.keyframes);
        out.u8(self.new_index.into()).u8(self.handed_off.into());
        for value in [
            self.width,
            self.height,
            self.sar_num,
            self.sar_den,
            self.color_space,
            self.color_range,
            self.primaries,
            self.transfer,
        ] {
            out.i32(value);
        }
        let format = &self.pixel_format;
        out.str(&format.name)
            .u8(format.rgb.into())
            .i32(format.components)
            .i32(format.chroma_shift_x)
            .i32(format.chroma_shift_y)
            .i32(format.bit_depth);
        out.into_vec()
    }
}

/// Frame's Ok terminal, after the pixels went out in Reply frames.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FrameDone {
    pub width: i32,
    pub height: i32,
    pub stride: i32,
    pub pts: i64,
}

impl FrameDone {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.i32(self.width)
            .i32(self.height)
            .i32(self.stride)
            .i64(self.pts);
        out.into_vec()
    }
}

/// OpenAudio's Ok terminal; OpenDisplayAudio's adds `new_index`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioOpened {
    pub track: i32,
    pub sample_format: i32,
    pub sample_rate: i32,
    pub bits_per_sample: i32,
    pub channels: i32,
    pub channel_layout: i64,
    pub samples: i64,
    pub origin_us: i64,
}

impl AudioOpened {
    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        self.put(&mut out);
        out.into_vec()
    }

    pub fn encode_display(&self, new_index: bool) -> Vec<u8> {
        let mut out = Writer::new();
        self.put(&mut out);
        out.u8(new_index.into());
        out.into_vec()
    }

    fn put(&self, out: &mut Writer) {
        out.i32(self.track)
            .i32(self.sample_format)
            .i32(self.sample_rate)
            .i32(self.bits_per_sample)
            .i32(self.channels)
            .i64(self.channel_layout)
            .i64(self.samples)
            .i64(self.origin_us);
    }
}

/// The Ok terminal of Audio and DisplayRead: the first sample, the count, and their bytes.
pub fn samples(start: i64, count: i64, bytes: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(24 + bytes.len());
    out.i64(start).i64(count).bytes(bytes);
    out.into_vec()
}

/// DisplayRead's Failed terminal: the read's text, and the buffer as the failed read left it.
pub fn display_read_failed(text: &[u8], bytes: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(16 + text.len() + bytes.len());
    out.u8(Stage::Read as u8).str(text).bytes(bytes);
    out.into_vec()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Chapter<'a> {
    pub start_us: i64,
    pub end_us: i64,
    pub title: &'a [u8],
}

pub fn chapters(chapters: &[Chapter<'_>]) -> Vec<u8> {
    let mut out = Writer::new();
    out.i32(len(chapters.len()));
    for chapter in chapters {
        out.i64(chapter.start_us)
            .i64(chapter.end_us)
            .str(chapter.title);
    }
    out.into_vec()
}

/// PcmBegin's Ok terminal: the clamped range and how many output frames it makes.
pub fn pcm_begun(start: i64, count: i64, total: i64) -> Vec<u8> {
    let mut out = Writer::new();
    out.i64(start).i64(count).i64(total);
    out.into_vec()
}

/// PcmNext's Ok terminal: interleaved float frames, and whether the session has made all of them.
pub fn pcm_chunk(frames: i64, end: bool, samples: &[f32]) -> Vec<u8> {
    let mut out = Writer::with_capacity(17 + 4 * samples.len());
    out.i64(frames).u8(end.into());
    let bytes: Vec<u8> = samples
        .iter()
        .flat_map(|sample| sample.to_le_bytes())
        .collect();
    out.bytes(&bytes);
    out.into_vec()
}

/// An audio track Probe lists. FFMS2 tells a missing name or language apart from an empty one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProbedTrack<'a> {
    pub track: i32,
    pub name: Option<&'a [u8]>,
    pub language: Option<&'a [u8]>,
    pub codec: &'a [u8],
}

pub fn probed(has_video: bool, tracks: &[ProbedTrack<'_>]) -> Vec<u8> {
    let mut out = Writer::new();
    out.u8(has_video.into()).i32(len(tracks.len()));
    for track in tracks {
        out.i32(track.track)
            .u8(track.name.is_some().into())
            .str(track.name.unwrap_or_default())
            .u8(track.language.is_some().into())
            .str(track.language.unwrap_or_default())
            .str(track.codec);
    }
    out.into_vec()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubtitleTrack<'a> {
    pub track: i32,
    pub name: &'a [u8],
    pub language: &'a [u8],
    pub codec: &'a [u8],
}

pub fn subtitle_tracks(tracks: &[SubtitleTrack<'_>]) -> Vec<u8> {
    let mut out = Writer::new();
    out.i32(len(tracks.len()));
    for track in tracks {
        out.i32(track.track)
            .str(track.name)
            .str(track.language)
            .str(track.codec);
    }
    out.into_vec()
}

/// Target payload size per streamed `Subtitles` `Reply` chunk, safely under the 64 MiB frame cap.
pub const SUBTITLE_CHUNK_TARGET_BYTES: usize = 8 * 1024 * 1024;

/// Subtitle packets as they are read, for Subtitles' Reply chunks and Ok terminal.
#[derive(Debug, Default)]
pub struct Packets {
    count: i32,
    bytes: Writer,
}

impl Packets {
    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn encoded_packet_size(line_len: usize) -> usize {
        20usize.saturating_add(line_len)
    }

    pub fn chunk_len(&self) -> usize {
        4usize.saturating_add(self.bytes.as_slice().len())
    }

    pub fn encoded_len(&self, extradata_len: usize) -> usize {
        4usize
            .saturating_add(extradata_len)
            .saturating_add(self.chunk_len())
    }

    pub fn push(&mut self, start_ms: i64, duration_ms: i64, line: &[u8]) {
        self.bytes.i64(start_ms).i64(duration_ms).str(line);
        self.count += 1;
    }

    pub fn take_chunk(&mut self) -> Vec<u8> {
        let count = std::mem::take(&mut self.count);
        let bytes = std::mem::take(&mut self.bytes).into_vec();
        let mut out = Writer::with_capacity(4 + bytes.len());
        out.i32(count);
        let mut out = out.into_vec();
        out.extend_from_slice(&bytes);
        out
    }

    pub fn encode(&self, extradata: &[u8]) -> Vec<u8> {
        let packets = self.bytes.as_slice();
        let mut out = Writer::with_capacity(8 + extradata.len() + packets.len());
        out.str(extradata).i32(self.count);
        let mut out = out.into_vec();
        out.extend_from_slice(packets);
        out
    }
}

/// Subtitles' Progress: a packet's start of the track's total, in milliseconds.
pub fn subtitle_progress(start_ms: i64, total_ms: i64) -> Vec<u8> {
    let mut out = Writer::new();
    out.i64(start_ms).i64(total_ms);
    out.into_vec()
}

/// One Attachments Reply.
pub fn attachment(track: i32, filename: Option<&[u8]>, mimetype: &[u8], data: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(32 + mimetype.len() + data.len());
    out.i32(track)
        .u8(filename.is_some().into())
        .str(filename.unwrap_or_default())
        .str(mimetype)
        .bytes(data);
    out.into_vec()
}

/// One FrameBatch Reply: a shrunk frame.
pub fn batch_frame(frame: i32, width: i32, height: i32, pixels: &[u8]) -> Vec<u8> {
    let mut out = Writer::with_capacity(16 + pixels.len());
    out.i32(frame).i32(width).i32(height).bytes(pixels);
    out.into_vec()
}

/// FrameBatchDecoders' Ok terminal.
pub fn decoders(open: i32) -> Vec<u8> {
    count(open)
}

fn len(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
}

fn i32s(out: &mut Writer, values: &[i32]) {
    out.i32(len(values.len()));
    for value in values {
        out.i32(*value);
    }
}

fn i64s(out: &mut Writer, values: &[i64]) {
    out.i32(len(values.len()));
    for value in values {
        out.i64(*value);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Command;
    use crate::reply::{Answer, Field, Outcome, Value, layout, read};

    fn fields(command: Command, answer: Answer, payload: &[u8]) -> Vec<(&'static str, Value<'_>)> {
        let shapes = layout(command, answer).expect("a layout");
        read(shapes, payload)
            .expect("the payload reads as its layout")
            .into_iter()
            .map(|Field { name, value }| (name, value))
            .collect()
    }

    const OK: Answer = Answer::Terminal(Outcome::Ok);

    #[test]
    fn open_reads_back_field_for_field() {
        let opened = Opened {
            track: 0,
            fps_num: 24_000,
            fps_den: 1001,
            time_base_num: 1,
            time_base_den: 1000,
            pts: vec![0, 42],
            first_audio_track: 1,
            audio_tracks: vec![1, 2],
            keyframes: vec![0],
            new_index: true,
            handed_off: false,
            width: 640,
            height: 360,
            sar_num: 1,
            sar_den: 1,
            color_space: 1,
            color_range: 1,
            primaries: 1,
            transfer: 1,
            pixel_format: PixelFormat {
                name: b"yuv420p".to_vec(),
                rgb: false,
                components: 3,
                chroma_shift_x: 1,
                chroma_shift_y: 1,
                bit_depth: 8,
            },
        };
        let payload = opened.encode();
        let read = fields(Command::Open, OK, &payload);
        assert_eq!(read[5], ("pts", Value::I64s(vec![0, 42])));
        assert_eq!(read[7], ("audioTracks", Value::I32s(vec![1, 2])));
        assert_eq!(read[9], ("newIndex", Value::U8(1)));
        assert_eq!(read[19], ("pixelFormat", Value::Str(b"yuv420p")));
        assert_eq!(read[24], ("bitDepth", Value::I32(8)));
    }

    #[test]
    fn every_other_typed_payload_reads_as_its_layout() {
        use Command as C;
        let progress = Answer::Progress;
        let failed = Answer::Terminal(Outcome::Failed);
        let audio = AudioOpened {
            track: 1,
            sample_format: 1,
            sample_rate: 48_000,
            bits_per_sample: 16,
            channels: 2,
            channel_layout: 3,
            samples: 480,
            origin_us: -21,
        };
        let mut packets = Packets::default();
        packets.push(1000, 500, b"line");
        let cases: Vec<(Command, Answer, Vec<u8>, usize)> = vec![
            (C::Open, failed, staged(Stage::Indexing, b"why"), 2),
            (C::Open, progress, indexing(1, 2), 2),
            (
                C::Frame,
                OK,
                FrameDone {
                    width: 2,
                    height: 1,
                    stride: 8,
                    pts: 5,
                }
                .encode(),
                4,
            ),
            (C::OpenAudio, OK, audio.encode(), 8),
            (C::OpenDisplayAudio, OK, audio.encode_display(true), 9),
            (C::Audio, OK, samples(0, 1, &[1, 2, 3, 4]), 3),
            (C::DisplayRead, OK, samples(0, 1, &[1, 2]), 3),
            (
                C::DisplayRead,
                failed,
                display_read_failed(b"why", &[0, 0]),
                3,
            ),
            (
                C::Chapters,
                OK,
                chapters(&[Chapter {
                    start_us: 0,
                    end_us: 9,
                    title: b"A",
                }]),
                1,
            ),
            (C::PcmBegin, OK, pcm_begun(0, 10, 20), 3),
            (C::PcmNext, OK, pcm_chunk(1, true, &[0.5, -0.5]), 3),
            (
                C::Probe,
                OK,
                probed(
                    true,
                    &[ProbedTrack {
                        track: 1,
                        name: None,
                        language: Some(b"jpn"),
                        codec: b"aac",
                    }],
                ),
                2,
            ),
            (
                C::SubtitleTracks,
                OK,
                subtitle_tracks(&[SubtitleTrack {
                    track: 2,
                    name: b"",
                    language: b"eng",
                    codec: b"ass",
                }]),
                1,
            ),
            (C::Subtitles, progress, subtitle_progress(1, 2), 2),
            (
                C::Subtitles,
                Answer::Reply,
                {
                    let mut chunked = Packets::default();
                    chunked.push(1, 2, b"chunk");
                    chunked.take_chunk()
                },
                1,
            ),
            (C::Subtitles, OK, packets.encode(b"[Script Info]"), 2),
            (
                C::Attachments,
                Answer::Reply,
                attachment(3, Some(b"a.ttf"), b"font/ttf", &[9]),
                5,
            ),
            (C::Attachments, OK, count(1), 1),
            (C::FrameBatch, Answer::Reply, batch_frame(4, 1, 1, &[7]), 4),
            (C::FrameBatch, OK, count(1), 1),
            (C::FrameBatchDecoders, OK, decoders(2), 1),
        ];
        for (command, answer, payload, field_count) in cases {
            assert_eq!(
                fields(command, answer, &payload).len(),
                field_count,
                "{command:?} {answer:?}"
            );
        }
    }

    #[test]
    fn missing_names_are_flagged_apart_from_empty_ones() {
        let payload = probed(
            false,
            &[ProbedTrack {
                track: 1,
                name: None,
                language: Some(b""),
                codec: b"",
            }],
        );
        let read = fields(Command::Probe, OK, &payload);
        let Value::Records(tracks) = &read[1].1 else {
            panic!("records")
        };
        assert_eq!(tracks[0][1].value, Value::U8(0));
        assert_eq!(tracks[0][3].value, Value::U8(1));
    }

    #[test]
    fn pcm_samples_are_little_endian_floats() {
        let payload = pcm_chunk(1, false, &[1.0]);
        let read = fields(Command::PcmNext, OK, &payload);
        assert_eq!(read[2], ("samples", Value::Bytes(&1.0f32.to_le_bytes())));
    }

    #[test]
    fn packets_keep_their_order_and_count() {
        let mut packets = Packets::default();
        packets.push(0, 1, b"first");
        packets.push(5, 2, b"second");
        let chunk = packets.take_chunk();
        assert!(packets.is_empty());
        let chunk_fields = fields(Command::Subtitles, Answer::Reply, &chunk);
        let Value::Records(chunk_list) = &chunk_fields[0].1 else {
            panic!("records")
        };
        assert_eq!(chunk_list.len(), 2);
        assert_eq!(chunk_list[1][2].value, Value::Str(b"second"));

        packets.push(9, 3, b"third");
        let payload = packets.encode(b"[Script Info]");
        let read = fields(Command::Subtitles, OK, &payload);
        assert_eq!(read[0], ("extradata", Value::Str(b"[Script Info]")));
        let Value::Records(list) = &read[1].1 else {
            panic!("records")
        };
        assert_eq!(list.len(), 1);
        assert_eq!(list[0][2].value, Value::Str(b"third"));
    }
}
