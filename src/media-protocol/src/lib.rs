#![forbid(unsafe_code)]

//! The media helper's protocol, version 1. `src/backends/include/hikari/backends/media_protocol.h` documents every
//! field; [`reply`] holds the same layouts as data.

pub mod digest;
pub mod probe;
pub mod replies;
pub mod reply;

use hikari_helper_messages::{Reader, Writer};

pub const PROTOCOL_VERSION: u16 = 1;
pub const HELPER_NAME: &[u8] = b"hikari-media-helper";

/// The text of an `InvalidInput` terminal for a read past the end. The host matches it.
pub const EOF: &[u8] = b"EOF";
/// The text of an `InvalidInput` terminal for a read with nothing open. The host matches it.
pub const NOT_OPEN: &[u8] = b"not open";

/// The first byte of a request. 10 is retired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Command {
    Open = 1,
    Frame = 2,
    OpenAudio = 3,
    Audio = 4,
    Chapters = 5,
    PcmBegin = 6,
    PcmNext = 7,
    OpenDisplayAudio = 8,
    Probe = 9,
    DisplayRead = 11,
    SubtitleTracks = 12,
    Subtitles = 13,
    Attachments = 14,
    InputMatrix = 15,
    Close = 16,
    FrameBatch = 17,
    FrameBatchDecoders = 18,
    Index = 19,
}

impl Command {
    pub const ALL: [Command; 18] = [
        Command::Open,
        Command::Frame,
        Command::OpenAudio,
        Command::Audio,
        Command::Chapters,
        Command::PcmBegin,
        Command::PcmNext,
        Command::OpenDisplayAudio,
        Command::Probe,
        Command::DisplayRead,
        Command::SubtitleTracks,
        Command::Subtitles,
        Command::Attachments,
        Command::InputMatrix,
        Command::Close,
        Command::FrameBatch,
        Command::FrameBatchDecoders,
        Command::Index,
    ];

    pub fn from_u8(byte: u8) -> Option<Command> {
        Command::ALL
            .into_iter()
            .find(|command| *command as u8 == byte)
    }
}

/// A request as the host sends it. Paths and file names are UTF-8 bytes, passed to FFMS2 as they are.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request<'a> {
    Open {
        path: &'a [u8],
        audio_track: i32,
        index_file: &'a [u8],
        handoff_file: &'a [u8],
        decode_threads: i32,
        batch_threads: i32,
    },
    Frame {
        index: i32,
    },
    OpenAudio {
        track: i32,
    },
    Audio {
        start: i64,
        count: i64,
    },
    Chapters {
        path: &'a [u8],
    },
    PcmBegin {
        start: i64,
        count: i64,
        out_rate: i32,
        out_channels: i32,
    },
    PcmNext {
        max_frames: i64,
    },
    OpenDisplayAudio {
        path: &'a [u8],
        track: i32,
        index_file: &'a [u8],
    },
    Probe {
        path: &'a [u8],
    },
    DisplayRead {
        start: i64,
        frames: i64,
        decode: i64,
        fresh: bool,
    },
    SubtitleTracks {
        path: &'a [u8],
    },
    Subtitles {
        path: &'a [u8],
        track: i32,
    },
    Attachments {
        path: &'a [u8],
    },
    InputMatrix {
        color_space: i32,
        color_range: i32,
    },
    Close,
    FrameBatch {
        from: i32,
        to: i32,
        stride: i32,
        max_edge: i32,
        luma: bool,
        decoders: i32,
        idle_ms: i32,
    },
    FrameBatchDecoders,
    /// Indexes the file as `Open` does, and opens nothing.
    Index {
        path: &'a [u8],
        audio_track: i32,
        index_file: &'a [u8],
        handoff_file: &'a [u8],
    },
}

/// Why a payload is not a request. The helper answers both with a terminal: `Unsupported` for an unknown command,
/// `InvalidInput` for a malformed one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RequestError {
    /// The first byte names no command, or the payload is empty (read as 0).
    UnknownCommand(u8),
    /// The fields run past the end of the payload.
    Malformed(Command),
}

impl<'a> Request<'a> {
    pub fn command(&self) -> Command {
        match self {
            Request::Open { .. } => Command::Open,
            Request::Frame { .. } => Command::Frame,
            Request::OpenAudio { .. } => Command::OpenAudio,
            Request::Audio { .. } => Command::Audio,
            Request::Chapters { .. } => Command::Chapters,
            Request::PcmBegin { .. } => Command::PcmBegin,
            Request::PcmNext { .. } => Command::PcmNext,
            Request::OpenDisplayAudio { .. } => Command::OpenDisplayAudio,
            Request::Probe { .. } => Command::Probe,
            Request::DisplayRead { .. } => Command::DisplayRead,
            Request::SubtitleTracks { .. } => Command::SubtitleTracks,
            Request::Subtitles { .. } => Command::Subtitles,
            Request::Attachments { .. } => Command::Attachments,
            Request::InputMatrix { .. } => Command::InputMatrix,
            Request::Close => Command::Close,
            Request::FrameBatch { .. } => Command::FrameBatch,
            Request::FrameBatchDecoders => Command::FrameBatchDecoders,
            Request::Index { .. } => Command::Index,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.u8(self.command() as u8);
        match *self {
            Request::Open {
                path,
                audio_track,
                index_file,
                handoff_file,
                decode_threads,
                batch_threads,
            } => out
                .str(path)
                .i32(audio_track)
                .str(index_file)
                .str(handoff_file)
                .i32(decode_threads)
                .i32(batch_threads),
            Request::Frame { index } => out.i32(index),
            Request::OpenAudio { track } => out.i32(track),
            Request::Audio { start, count } => out.i64(start).i64(count),
            Request::Chapters { path }
            | Request::Probe { path }
            | Request::SubtitleTracks { path }
            | Request::Attachments { path } => out.str(path),
            Request::PcmBegin {
                start,
                count,
                out_rate,
                out_channels,
            } => out.i64(start).i64(count).i32(out_rate).i32(out_channels),
            Request::PcmNext { max_frames } => out.i64(max_frames),
            Request::OpenDisplayAudio {
                path,
                track,
                index_file,
            } => out.str(path).i32(track).str(index_file),
            Request::DisplayRead {
                start,
                frames,
                decode,
                fresh,
            } => out.i64(start).i64(frames).i64(decode).u8(u8::from(fresh)),
            Request::Subtitles { path, track } => out.str(path).i32(track),
            Request::InputMatrix {
                color_space,
                color_range,
            } => out.i32(color_space).i32(color_range),
            Request::FrameBatch {
                from,
                to,
                stride,
                max_edge,
                luma,
                decoders,
                idle_ms,
            } => out
                .i32(from)
                .i32(to)
                .i32(stride)
                .i32(max_edge)
                .u8(u8::from(luma))
                .i32(decoders)
                .i32(idle_ms),
            Request::Close | Request::FrameBatchDecoders => &mut out,
            Request::Index {
                path,
                audio_track,
                index_file,
                handoff_file,
            } => out
                .str(path)
                .i32(audio_track)
                .str(index_file)
                .str(handoff_file),
        };
        out.into_vec()
    }

    /// Reads a request as the C++ helper does: fields in order, bytes after the last field ignored, and any non-zero
    /// flag byte true. Ranges and counts are the helper's to check.
    pub fn decode(payload: &'a [u8]) -> Result<Request<'a>, RequestError> {
        let mut in_ = Reader::new(payload);
        let byte = in_.u8();
        let command = Command::from_u8(byte).ok_or(RequestError::UnknownCommand(byte))?;
        let request = match command {
            Command::Open => Request::Open {
                path: in_.str(),
                audio_track: in_.i32(),
                index_file: in_.str(),
                handoff_file: in_.str(),
                decode_threads: in_.i32(),
                batch_threads: in_.i32(),
            },
            Command::Frame => Request::Frame { index: in_.i32() },
            Command::OpenAudio => Request::OpenAudio { track: in_.i32() },
            Command::Audio => Request::Audio {
                start: in_.i64(),
                count: in_.i64(),
            },
            Command::Chapters => Request::Chapters { path: in_.str() },
            Command::PcmBegin => Request::PcmBegin {
                start: in_.i64(),
                count: in_.i64(),
                out_rate: in_.i32(),
                out_channels: in_.i32(),
            },
            Command::PcmNext => Request::PcmNext {
                max_frames: in_.i64(),
            },
            Command::OpenDisplayAudio => Request::OpenDisplayAudio {
                path: in_.str(),
                track: in_.i32(),
                index_file: in_.str(),
            },
            Command::Probe => Request::Probe { path: in_.str() },
            Command::DisplayRead => Request::DisplayRead {
                start: in_.i64(),
                frames: in_.i64(),
                decode: in_.i64(),
                fresh: in_.u8() != 0,
            },
            Command::SubtitleTracks => Request::SubtitleTracks { path: in_.str() },
            Command::Subtitles => Request::Subtitles {
                path: in_.str(),
                track: in_.i32(),
            },
            Command::Attachments => Request::Attachments { path: in_.str() },
            Command::InputMatrix => Request::InputMatrix {
                color_space: in_.i32(),
                color_range: in_.i32(),
            },
            Command::Close => Request::Close,
            Command::FrameBatch => Request::FrameBatch {
                from: in_.i32(),
                to: in_.i32(),
                stride: in_.i32(),
                max_edge: in_.i32(),
                luma: in_.u8() != 0,
                decoders: in_.i32(),
                idle_ms: in_.i32(),
            },
            Command::FrameBatchDecoders => Request::FrameBatchDecoders,
            Command::Index => Request::Index {
                path: in_.str(),
                audio_track: in_.i32(),
                index_file: in_.str(),
                handoff_file: in_.str(),
            },
        };
        if in_.ok() {
            Ok(request)
        } else {
            Err(RequestError::Malformed(command))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn every_request() -> Vec<Request<'static>> {
        vec![
            Request::Open {
                path: b"/media/a.mkv",
                audio_track: -2,
                index_file: b"/tmp/a.ffindex",
                handoff_file: b"",
                decode_threads: 1,
                batch_threads: 2,
            },
            Request::Frame { index: 41 },
            Request::OpenAudio { track: 3 },
            Request::Audio {
                start: 1 << 40,
                count: 4096,
            },
            Request::Chapters { path: b"c.mkv" },
            Request::PcmBegin {
                start: 0,
                count: 48_000,
                out_rate: 44_100,
                out_channels: 2,
            },
            Request::PcmNext { max_frames: 1024 },
            Request::OpenDisplayAudio {
                path: "\u{65e5}\u{672c}.mkv".as_bytes(),
                track: 1,
                index_file: b"",
            },
            Request::Probe { path: b"p.mp4" },
            Request::DisplayRead {
                start: -1,
                frames: 8,
                decode: 4,
                fresh: true,
            },
            Request::SubtitleTracks { path: b"s.mkv" },
            Request::Subtitles {
                path: b"s.mkv",
                track: 2,
            },
            Request::Attachments { path: b"f.mkv" },
            Request::InputMatrix {
                color_space: 1,
                color_range: 2,
            },
            Request::Close,
            Request::FrameBatch {
                from: 0,
                to: 99,
                stride: 10,
                max_edge: 160,
                luma: false,
                decoders: 2,
                idle_ms: 5_000,
            },
            Request::FrameBatchDecoders,
            Request::Index {
                path: b"/media/a.mkv",
                audio_track: 1,
                index_file: b"/tmp/a.ffindex",
                handoff_file: b"/tmp/b.ffindex",
            },
        ]
    }

    #[test]
    fn every_command_has_one_request_and_its_wire_byte() {
        let requests = every_request();
        let commands: Vec<Command> = requests.iter().map(Request::command).collect();
        assert_eq!(commands, Command::ALL);
        for command in Command::ALL {
            assert_eq!(Command::from_u8(command as u8), Some(command));
        }
        assert_eq!(Command::from_u8(10), None);
        assert_eq!(Command::from_u8(0), None);
        assert_eq!(Command::from_u8(20), None);
    }

    #[test]
    fn a_request_decodes_to_itself() {
        for request in every_request() {
            assert_eq!(Request::decode(&request.encode()), Ok(request));
        }
    }

    #[test]
    fn open_is_laid_out_as_the_header_says() {
        let request = Request::Open {
            path: b"ab",
            audio_track: -1,
            index_file: b"",
            handoff_file: b"h",
            decode_threads: 1,
            batch_threads: 2,
        };
        let expected = [
            &[1][..],
            &[2, 0, 0, 0, b'a', b'b'],
            &(-1_i32).to_le_bytes(),
            &[0, 0, 0, 0],
            &[1, 0, 0, 0, b'h'],
            &[1, 0, 0, 0],
            &[2, 0, 0, 0],
        ]
        .concat();
        assert_eq!(request.encode(), expected);
    }

    #[test]
    fn every_truncated_request_is_malformed() {
        for request in every_request() {
            let bytes = request.encode();
            for end in 1..bytes.len() {
                assert_eq!(
                    Request::decode(&bytes[..end]),
                    Err(RequestError::Malformed(request.command())),
                    "{request:?} cut at {end}"
                );
            }
        }
    }

    #[test]
    fn unknown_and_empty_requests_name_their_byte() {
        assert_eq!(Request::decode(&[]), Err(RequestError::UnknownCommand(0)));
        assert_eq!(
            Request::decode(&[10]),
            Err(RequestError::UnknownCommand(10))
        );
        assert_eq!(
            Request::decode(&[200, 1, 2]),
            Err(RequestError::UnknownCommand(200))
        );
    }

    #[test]
    fn trailing_bytes_and_any_non_zero_flag_are_read_as_the_cpp_helper_reads_them() {
        let mut bytes = Request::DisplayRead {
            start: 0,
            frames: 1,
            decode: 1,
            fresh: true,
        }
        .encode();
        *bytes.last_mut().unwrap() = 7;
        bytes.extend_from_slice(b"tail");
        assert_eq!(
            Request::decode(&bytes),
            Ok(Request::DisplayRead {
                start: 0,
                frames: 1,
                decode: 1,
                fresh: true
            })
        );
        assert_eq!(Request::decode(&[16, 9, 9]), Ok(Request::Close));
    }
}
