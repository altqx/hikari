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

/// One named field of a layout.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shape {
    U8(&'static str),
    I32(&'static str),
    I64(&'static str),
    Str(&'static str),
    Bytes(&'static str),
    /// The rest of the payload, with no length in front.
    Rest(&'static str),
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
const INDEXING: &[Shape] = &[I64("done"), I64("total")];

const OPEN_DISPLAY_AUDIO: &[Shape] = &[
    I32("track"),
    I32("sampleFormat"),
    I32("rate"),
    I32("bitsPerSample"),
    I32("channels"),
    I64("channelLayout"),
    I64("sampleCount"),
    I64("originMicroseconds"),
    U8("newIndex"),
];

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
        C::Probe | C::SubtitleTracks => &[Str("path")],
        C::OpenDisplayAudio => &[Str("path"), I32("track"), Str("indexFile")],
        C::DisplayRead => &[I64("start"), I64("frames"), I64("decode"), U8("fresh")],
        C::Subtitles => &[Str("path"), I32("track")],
        C::Close => NOTHING,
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
        (C::OpenDisplayAudio | C::Index, Progress) => INDEXING,
        (C::OpenDisplayAudio, Terminal(Ok)) => OPEN_DISPLAY_AUDIO,
        (C::Probe, Terminal(Ok)) => PROBE,
        (C::Index | C::Close, Terminal(Ok)) => NOTHING,
        (C::Probe | C::OpenDisplayAudio | C::Index, Terminal(_)) => STAGED,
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
        (C::Subtitles, Terminal(Cancelled)) => NOTHING,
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
        Records(name, item) => (name, Value::Records(read_records(item, in_, payload)?)),
    };
    in_.ok().then_some(Field { name, value })
}

fn read_records<'a>(
    item: &[Shape],
    in_: &mut Reader<'a>,
    payload: &'a [u8],
) -> Option<Vec<Vec<Field<'a>>>> {
    let count = usize::try_from(in_.i32()).ok()?;
    let mut records = Vec::new();
    for _ in 0..count {
        let next = read_fields(item, in_, payload)?;
        if !in_.ok() {
            return None;
        }
        records.push(next);
    }
    Some(records)
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_helper_messages::Writer;

    #[test]
    fn a_short_payload_a_negative_count_or_left_over_bytes_read_as_nothing() {
        let shapes = &[I32("a"), Records("b", &[I32("c")])];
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
        let packets = layout(Command::Subtitles, Answer::Reply).unwrap();
        let payload = Writer::new()
            .i32(1)
            .i64(0)
            .i64(5_000)
            .str(b"One")
            .clone()
            .into_vec();
        assert_eq!(
            read(packets, &payload),
            Some(vec![Field {
                name: "packets",
                value: Value::Records(vec![vec![
                    Field {
                        name: "start",
                        value: Value::I64(0)
                    },
                    Field {
                        name: "duration",
                        value: Value::I64(5_000)
                    },
                    Field {
                        name: "line",
                        value: Value::Str(b"One")
                    },
                ]]),
            }])
        );
        let refused = layout(Command::Close, Answer::Terminal(Outcome::InvalidInput)).unwrap();
        assert_eq!(
            read(refused, crate::NOT_OPEN),
            Some(vec![Field {
                name: "text",
                value: Value::Bytes(b"not open")
            }])
        );
        assert_eq!(
            read(refused, b""),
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
}
