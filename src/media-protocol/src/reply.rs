//! The payload layouts of the helper's Reply, Progress and Terminal frames, as data, and a reader for them.

use crate::Command;
pub use hikari_helper_framing::Outcome;
use hikari_helper_messages::Reader;

/// What the helper sends for a request: any number of Reply and Progress frames, then one Terminal.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Answer {
    Reply,
    Progress,
    Terminal(Outcome),
}

/// One field of a layout, named as `media_protocol.h` names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    U8(&'static str),
    I32(&'static str),
    I64(&'static str),
    Str(&'static str),
    Bytes(&'static str),
    /// The rest of the payload, with no length in front.
    Rest(&'static str),
    /// An `i32` count, then that many `i32`.
    I32s(&'static str),
    /// An `i32` count, then that many `i64`.
    I64s(&'static str),
    /// An `i32` count, then that many records.
    Records(&'static str, &'static [Shape]),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Value<'a> {
    U8(u8),
    I32(i32),
    I64(i64),
    Str(&'a [u8]),
    Bytes(&'a [u8]),
    I32s(Vec<i32>),
    I64s(Vec<i64>),
    Records(Vec<Vec<Field<'a>>>),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field<'a> {
    pub name: &'static str,
    pub value: Value<'a>,
}

use Shape::*;

/// A terminal that carries only a text, as the answer to an unknown command does.
pub const TEXT: &[Shape] = &[Rest("text")];
const STAGED: &[Shape] = &[U8("stage"), Str("text")];
const NOTHING: &[Shape] = &[];
const COUNT: &[Shape] = &[I32("count")];
const INDEXING: &[Shape] = &[I64("done"), I64("total")];

const OPEN: &[Shape] = &[
    I32("track"),
    I64("fpsNum"),
    I64("fpsDen"),
    I64("timeBaseNum"),
    I64("timeBaseDen"),
    I64s("pts"),
    I32("firstAudioTrack"),
    I32s("audioTracks"),
    I32s("keyframes"),
    U8("newIndex"),
    U8("handedOff"),
    I32("width"),
    I32("height"),
    I32("sarNum"),
    I32("sarDen"),
    I32("colorSpace"),
    I32("colorRange"),
    I32("primaries"),
    I32("transfer"),
    Str("pixelFormat"),
    U8("rgb"),
    I32("components"),
    I32("chromaShiftX"),
    I32("chromaShiftY"),
    I32("bitDepth"),
];

const AUDIO_PROPERTIES: [Shape; 8] = [
    I32("track"),
    I32("sampleFormat"),
    I32("rate"),
    I32("bitsPerSample"),
    I32("channels"),
    I64("channelLayout"),
    I64("sampleCount"),
    I64("originMicroseconds"),
];
const OPEN_AUDIO: &[Shape] = &AUDIO_PROPERTIES;
const OPEN_DISPLAY_AUDIO: &[Shape] = &{
    let mut shapes = [U8("newIndex"); 9];
    let mut i = 0;
    while i < AUDIO_PROPERTIES.len() {
        shapes[i] = AUDIO_PROPERTIES[i];
        i += 1;
    }
    shapes
};

const PROBE: &[Shape] = &[
    U8("hasVideo"),
    Records(
        "tracks",
        &[
            I32("track"),
            U8("hasName"),
            Str("name"),
            U8("hasLanguage"),
            Str("language"),
            Str("codec"),
        ],
    ),
];

/// The fields of `command`'s request after its command byte.
pub fn request_layout(command: Command) -> &'static [Shape] {
    use Command as C;
    match command {
        C::Open => &[
            Str("path"),
            I32("audioTrack"),
            Str("indexFile"),
            Str("handoffFile"),
            I32("decodeThreads"),
            I32("batchThreads"),
        ],
        C::Frame => &[I32("index")],
        C::OpenAudio => &[I32("track")],
        C::Audio => &[I64("start"), I64("count")],
        C::Chapters | C::Probe | C::SubtitleTracks | C::Attachments => &[Str("path")],
        C::PcmBegin => &[
            I64("start"),
            I64("count"),
            I32("outRate"),
            I32("outChannels"),
        ],
        C::PcmNext => &[I64("maxFrames")],
        C::OpenDisplayAudio => &[Str("path"), I32("track"), Str("indexFile")],
        C::DisplayRead => &[I64("start"), I64("frames"), I64("decode"), U8("fresh")],
        C::Subtitles => &[Str("path"), I32("track")],
        C::InputMatrix => &[I32("colorSpace"), I32("colorRange")],
        C::Close | C::FrameBatchDecoders => NOTHING,
        C::FrameBatch => &[
            I32("from"),
            I32("to"),
            I32("stride"),
            I32("maxEdge"),
            U8("luma"),
            I32("decoders"),
            I32("idleMs"),
        ],
        C::Index => &[
            Str("path"),
            I32("audioTrack"),
            Str("indexFile"),
            Str("handoffFile"),
        ],
    }
}

/// The layout of `answer`'s payload for `command`, or `None` when the helper sends no such frame for it.
pub fn layout(command: Command, answer: Answer) -> Option<&'static [Shape]> {
    use Answer::{Progress, Reply, Terminal};
    use Command as C;
    use Outcome::*;
    Some(match (command, answer) {
        (C::Open | C::OpenDisplayAudio | C::Index, Progress) => INDEXING,
        (C::Open, Terminal(Ok)) => OPEN,
        (C::Frame, Reply) => &[Rest("bgra")],
        (C::Frame, Terminal(Ok)) => &[I32("width"), I32("height"), I32("stride"), I64("pts")],
        (C::OpenAudio, Terminal(Ok)) => OPEN_AUDIO,
        (C::Audio, Terminal(Ok)) => &[I64("start"), I64("count"), Bytes("samples")],
        (C::Chapters, Terminal(Ok)) => &[Records(
            "chapters",
            &[I64("startUs"), I64("endUs"), Str("title")],
        )],
        (C::PcmBegin, Terminal(Ok)) => &[I64("start"), I64("count"), I64("total")],
        (C::PcmNext, Terminal(Ok)) => &[I64("frames"), U8("end"), Bytes("samples")],
        (C::OpenDisplayAudio, Terminal(Ok)) => OPEN_DISPLAY_AUDIO,
        (C::Probe, Terminal(Ok)) => PROBE,
        (C::Index, Terminal(Ok)) => NOTHING,
        (C::Open | C::Probe | C::OpenDisplayAudio | C::Index, Terminal(_)) => STAGED,
        (C::DisplayRead, Terminal(Ok)) => &[I64("start"), I64("frames"), Bytes("samples")],
        (C::DisplayRead, Terminal(Failed)) => &[U8("stage"), Str("text"), Bytes("samples")],
        (C::DisplayRead, Terminal(_)) => STAGED,
        (C::SubtitleTracks, Terminal(Ok)) => &[Records(
            "tracks",
            &[I32("track"), Str("name"), Str("language"), Str("codec")],
        )],
        (C::Subtitles, Progress) => &[I64("start"), I64("total")],
        (C::Subtitles, Reply) => &[Records(
            "packets",
            &[I64("start"), I64("duration"), Str("line")],
        )],
        (C::Subtitles, Terminal(Ok)) => &[
            Str("extradata"),
            Records("packets", &[I64("start"), I64("duration"), Str("line")]),
        ],
        (C::Subtitles | C::Attachments, Terminal(Cancelled)) => NOTHING,
        (C::Attachments, Reply) => &[
            I32("track"),
            U8("hasFilename"),
            Str("filename"),
            Str("mimetype"),
            Bytes("data"),
        ],
        (C::Attachments | C::FrameBatch, Terminal(Ok)) => COUNT,
        (C::InputMatrix | C::Close, Terminal(Ok)) => NOTHING,
        (C::FrameBatch, Reply) => &[I32("frame"), I32("width"), I32("height"), Bytes("pixels")],
        (C::FrameBatchDecoders, Terminal(Ok)) => &[I32("open")],
        (_, Terminal(_)) => TEXT,
        (_, Reply | Progress) => return None,
    })
}

/// The payload read as `shapes`, or `None` when it is short, a count is negative, or bytes are left over.
pub fn read<'a>(shapes: &[Shape], payload: &'a [u8]) -> Option<Vec<Field<'a>>> {
    let mut in_ = Reader::new(payload);
    let fields = read_fields(shapes, &mut in_, payload)?;
    (in_.ok() && in_.at_end()).then_some(fields)
}

fn read_fields<'a>(
    shapes: &[Shape],
    in_: &mut Reader<'a>,
    payload: &'a [u8],
) -> Option<Vec<Field<'a>>> {
    shapes
        .iter()
        .map(|shape| read_field(*shape, in_, payload))
        .collect()
}

fn read_field<'a>(shape: Shape, in_: &mut Reader<'a>, payload: &'a [u8]) -> Option<Field<'a>> {
    let (name, value) = match shape {
        U8(name) => (name, Value::U8(in_.u8())),
        I32(name) => (name, Value::I32(in_.i32())),
        I64(name) => (name, Value::I64(in_.i64())),
        Str(name) => (name, Value::Str(in_.str())),
        Bytes(name) => (name, Value::Bytes(in_.bytes())),
        Rest(name) => {
            let rest = payload.get(in_.position()..)?;
            *in_ = Reader::resume(payload, payload.len(), in_.ok());
            (name, Value::Bytes(rest))
        }
        I32s(name) => (name, Value::I32s(repeat(in_, |in_| Some(in_.i32()))?)),
        I64s(name) => (name, Value::I64s(repeat(in_, |in_| Some(in_.i64()))?)),
        Records(name, item) => (
            name,
            Value::Records(repeat(in_, |in_| read_fields(item, in_, payload))?),
        ),
    };
    in_.ok().then_some(Field { name, value })
}

/// An `i32` count, then that many items. Stops at the first item that runs past the end, so a large count in a short
/// payload allocates nothing.
fn repeat<'a, T>(
    in_: &mut Reader<'a>,
    mut item: impl FnMut(&mut Reader<'a>) -> Option<T>,
) -> Option<Vec<T>> {
    let count = usize::try_from(in_.i32()).ok()?;
    let mut items = Vec::new();
    for _ in 0..count {
        let next = item(in_)?;
        if !in_.ok() {
            return None;
        }
        items.push(next);
    }
    Some(items)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_helper_messages::Writer;

    #[test]
    fn open_ok_reads_its_arrays_and_every_field() {
        let mut out = Writer::new();
        out.i32(0).i64(24_000).i64(1001).i64(1).i64(1000);
        out.i32(2).i64(0).i64(42);
        out.i32(2).i32(1).i32(2);
        out.i32(1).i32(0);
        out.u8(1).u8(0);
        for value in [640, 360, 1, 1, 1, 0, 1, 1] {
            out.i32(value);
        }
        out.str(b"yuv420p").u8(0).i32(3).i32(1).i32(1).i32(8);
        let fields = read(OPEN, out.as_slice()).unwrap();
        assert_eq!(fields.len(), OPEN.len());
        assert_eq!(fields[5].value, Value::I64s(vec![0, 42]));
        assert_eq!(fields[7].value, Value::I32s(vec![2]));
        assert_eq!(fields[8].value, Value::I32s(vec![0]));
        assert_eq!(
            fields[19],
            Field {
                name: "pixelFormat",
                value: Value::Str(b"yuv420p")
            }
        );
    }

    #[test]
    fn a_short_payload_a_negative_count_or_left_over_bytes_read_as_nothing() {
        let shapes = &[I32("a"), I32s("b")];
        let whole = Writer::new().i32(7).i32(2).i32(1).i32(2).clone().into_vec();
        assert!(read(shapes, &whole).is_some());
        assert_eq!(read(shapes, &whole[..whole.len() - 1]), None);
        assert_eq!(read(shapes, &[whole.as_slice(), &[0]].concat()), None);
        assert_eq!(
            read(shapes, &Writer::new().i32(7).i32(-1).clone().into_vec()),
            None
        );
        assert_eq!(
            read(
                shapes,
                &Writer::new().i32(7).i32(i32::MAX).clone().into_vec()
            ),
            None
        );
    }

    #[test]
    fn records_and_the_rest_of_a_payload() {
        let chapters = layout(Command::Chapters, Answer::Terminal(Outcome::Ok)).unwrap();
        let payload = Writer::new()
            .i32(1)
            .i64(0)
            .i64(5_000_000)
            .str(b"One")
            .clone()
            .into_vec();
        assert_eq!(
            read(chapters, &payload),
            Some(vec![Field {
                name: "chapters",
                value: Value::Records(vec![vec![
                    Field {
                        name: "startUs",
                        value: Value::I64(0)
                    },
                    Field {
                        name: "endUs",
                        value: Value::I64(5_000_000)
                    },
                    Field {
                        name: "title",
                        value: Value::Str(b"One")
                    },
                ]]),
            }])
        );
        let eof = layout(Command::Frame, Answer::Terminal(Outcome::InvalidInput)).unwrap();
        assert_eq!(
            read(eof, crate::EOF),
            Some(vec![Field {
                name: "text",
                value: Value::Bytes(b"EOF")
            }])
        );
        assert_eq!(
            read(eof, b""),
            Some(vec![Field {
                name: "text",
                value: Value::Bytes(b"")
            }])
        );
    }

    #[test]
    fn every_request_reads_as_its_layout() {
        for command in Command::ALL {
            let shapes = request_layout(command);
            let mut out = Writer::new();
            out.u8(command as u8);
            for shape in shapes {
                match shape {
                    U8(_) => out.u8(1),
                    I32(_) => out.i32(2),
                    I64(_) => out.i64(3),
                    Str(_) => out.str(b"p"),
                    other => panic!("{other:?} in a request"),
                };
            }
            let bytes = out.into_vec();
            let request = crate::Request::decode(&bytes).unwrap();
            assert_eq!(request.encode(), bytes);
            assert_eq!(
                read(shapes, &bytes[1..]).map(|fields| fields.len()),
                Some(shapes.len())
            );
        }
    }

    #[test]
    fn display_audio_is_open_audio_then_new_index() {
        assert_eq!(&OPEN_DISPLAY_AUDIO[..8], OPEN_AUDIO);
        assert_eq!(OPEN_DISPLAY_AUDIO[8], U8("newIndex"));
    }

    #[test]
    fn every_command_has_a_terminal_and_only_some_have_replies_or_progress() {
        for command in Command::ALL {
            assert!(layout(command, Answer::Terminal(Outcome::Ok)).is_some());
            assert!(layout(command, Answer::Terminal(Outcome::Failed)).is_some());
        }
        let replies: Vec<Command> = Command::ALL
            .into_iter()
            .filter(|c| layout(*c, Answer::Reply).is_some())
            .collect();
        assert_eq!(
            replies,
            [
                Command::Frame,
                Command::Subtitles,
                Command::Attachments,
                Command::FrameBatch,
            ]
        );
        let progress: Vec<Command> = Command::ALL
            .into_iter()
            .filter(|c| layout(*c, Answer::Progress).is_some())
            .collect();
        assert_eq!(
            progress,
            [
                Command::Open,
                Command::OpenDisplayAudio,
                Command::Subtitles,
                Command::Index,
            ]
        );
    }
}
