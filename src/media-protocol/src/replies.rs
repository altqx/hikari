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

/// The failure of Probe, Index, OpenDisplayAudio and DisplayRead (other than a failed read).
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

/// OpenDisplayAudio's Ok terminal, without the `new_index` flag that follows it.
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
    pub fn encode_display(&self, new_index: bool) -> Vec<u8> {
        let mut out = Writer::new();
        out.i32(self.track)
            .i32(self.sample_format)
            .i32(self.sample_rate)
            .i32(self.bits_per_sample)
            .i32(self.channels)
            .i64(self.channel_layout)
            .i64(self.samples)
            .i64(self.origin_us)
            .u8(new_index.into());
        out.into_vec()
    }
}

/// The Ok terminal of DisplayRead: the first sample, the count, and their bytes.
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

fn len(count: usize) -> i32 {
    i32::try_from(count).unwrap_or(i32::MAX)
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
    fn every_typed_payload_reads_as_its_layout() {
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
            (C::Index, failed, staged(Stage::Indexing, b"why"), 2),
            (C::Index, progress, indexing(1, 2), 2),
            (C::OpenDisplayAudio, OK, audio.encode_display(true), 9),
            (C::DisplayRead, OK, samples(0, 1, &[1, 2]), 3),
            (
                C::DisplayRead,
                failed,
                display_read_failed(b"why", &[0, 0]),
                3,
            ),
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
