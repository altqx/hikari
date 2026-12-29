#![forbid(unsafe_code)]

//! The media helper's protocol, version 1. [`reply`] holds the layout of every payload.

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

/// The first byte of a request. 1 to 7, 10, 14, 15, 17 and 18 are retired.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum Command {
    OpenDisplayAudio = 8,
    Probe = 9,
    DisplayRead = 11,
    SubtitleTracks = 12,
    Subtitles = 13,
    Close = 16,
    Index = 19,
}

impl Command {
    pub const ALL: [Command; 7] = [
        Command::OpenDisplayAudio,
        Command::Probe,
        Command::DisplayRead,
        Command::SubtitleTracks,
        Command::Subtitles,
        Command::Close,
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
    Close,
    /// Indexes the file, and opens nothing.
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
            Request::OpenDisplayAudio { .. } => Command::OpenDisplayAudio,
            Request::Probe { .. } => Command::Probe,
            Request::DisplayRead { .. } => Command::DisplayRead,
            Request::SubtitleTracks { .. } => Command::SubtitleTracks,
            Request::Subtitles { .. } => Command::Subtitles,
            Request::Close => Command::Close,
            Request::Index { .. } => Command::Index,
        }
    }

    pub fn encode(&self) -> Vec<u8> {
        let mut out = Writer::new();
        out.u8(self.command() as u8);
        match *self {
            Request::Probe { path } | Request::SubtitleTracks { path } => out.str(path),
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
            Request::Close => &mut out,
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
            Command::Close => Request::Close,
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
            Request::Close,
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
        for byte in [0, 1, 2, 3, 4, 5, 6, 7, 10, 14, 15, 17, 18, 20] {
            assert_eq!(Command::from_u8(byte), None);
        }
    }

    #[test]
    fn a_request_decodes_to_itself() {
        for request in every_request() {
            assert_eq!(Request::decode(&request.encode()), Ok(request));
        }
    }

    #[test]
    fn index_is_laid_out_as_the_header_says() {
        let request = Request::Index {
            path: b"ab",
            audio_track: -1,
            index_file: b"",
            handoff_file: b"h",
        };
        let expected = [
            &[19][..],
            &[2, 0, 0, 0, b'a', b'b'],
            &(-1_i32).to_le_bytes(),
            &[0, 0, 0, 0],
            &[1, 0, 0, 0, b'h'],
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
