#![forbid(unsafe_code)]

//! A frame is `"HKRI" | u32 payload length | u16 kind | u16 code | u64 session | u64 run | u64 request | payload`,
//! little-endian. `lines` provides incremental `\n`-delimited framing for JSON-RPC and diagnostic pipes.

pub mod lines;

pub use lines::{Line, LineFramer, UNLIMITED};

use std::ops::Range;

pub const MAGIC: [u8; 4] = *b"HKRI";
pub const HEADER_LEN: usize = 36;
/// A frame with a longer payload is a protocol violation.
pub const MAX_PAYLOAD: usize = 64 << 20;
/// Consumed bytes `feed` leaves in front of a partial frame before moving it to the start of the buffer.
pub(crate) const COMPACT_AFTER: usize = 32 << 10;

/// A frame's `kind`, as `helper_protocol.h` numbers them.
pub mod kind {
    pub const HELLO: u16 = 1;
    pub const WELCOME: u16 = 2;
    pub const REFUSE: u16 = 3;
    pub const REQUEST: u16 = 10;
    pub const REPLY: u16 = 11;
    pub const PROGRESS: u16 = 12;
    pub const CANCEL: u16 = 13;
    pub const TERMINAL: u16 = 14;
    pub const SERVICE: u16 = 15;
    pub const SERVICE_REPLY: u16 = 16;
    pub const EVENT: u16 = 17;
}

/// A Terminal frame's `code`: how a request ended.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
#[repr(u16)]
pub enum Outcome {
    Ok = 0,
    Failed = 1,
    Cancelled = 2,
    Unsupported = 3,
    InvalidInput = 4,
}

impl Outcome {
    pub fn from_u16(code: u16) -> Option<Outcome> {
        [
            Outcome::Ok,
            Outcome::Failed,
            Outcome::Cancelled,
            Outcome::Unsupported,
            Outcome::InvalidInput,
        ]
        .into_iter()
        .find(|outcome| *outcome as u16 == code)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Header {
    pub kind: u16,
    pub code: u16,
    pub session: u64,
    pub run: u64,
    pub request: u64,
}

/// The header bytes of a frame carrying `payload_length` bytes, or `None` over `MAX_PAYLOAD`.
pub fn encode_header(header: &Header, payload_length: usize) -> Option<[u8; HEADER_LEN]> {
    if payload_length > MAX_PAYLOAD {
        return None;
    }
    let mut out = [0; HEADER_LEN];
    out[0..4].copy_from_slice(&MAGIC);
    out[4..8].copy_from_slice(&(payload_length as u32).to_le_bytes());
    out[8..10].copy_from_slice(&header.kind.to_le_bytes());
    out[10..12].copy_from_slice(&header.code.to_le_bytes());
    out[12..20].copy_from_slice(&header.session.to_le_bytes());
    out[20..28].copy_from_slice(&header.run.to_le_bytes());
    out[28..36].copy_from_slice(&header.request.to_le_bytes());
    Some(out)
}

/// Encodes a frame directly into `out` (clearing it first), reusing its capacity.
pub fn encode_into(header: &Header, payload: &[u8], out: &mut Vec<u8>) -> Option<()> {
    let hdr = encode_header(header, payload.len())?;
    out.clear();
    out.reserve(HEADER_LEN + payload.len());
    out.extend_from_slice(&hdr);
    out.extend_from_slice(payload);
    Some(())
}

/// A whole frame, or `None` when the payload is over `MAX_PAYLOAD`.
pub fn encode(header: &Header, payload: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    encode_into(header, payload, &mut out)?;
    Some(out)
}

/// A complete frame taken from a `Decoder`. Its payload is `Decoder::payload` until the next `feed`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Decoded {
    pub header: Header,
    payload: Range<usize>,
}

/// Takes bytes as they arrive and hands out complete frames. A malformed stream (bad magic, a payload over
/// `MAX_PAYLOAD`) fails for good: it takes no more bytes and yields no more frames.
#[derive(Debug, Default)]
pub struct Decoder {
    buffer: Vec<u8>,
    offset: usize,
    failed: bool,
}

impl Decoder {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn feed(&mut self, data: &[u8]) {
        if self.failed {
            return;
        }
        if self.offset == self.buffer.len() {
            self.buffer.clear();
            self.offset = 0;
        } else if self.offset >= COMPACT_AFTER {
            self.buffer.drain(..self.offset);
            self.offset = 0;
        }
        if self.buffer.len() == self.offset && data.len() >= HEADER_LEN && data[0..4] == MAGIC {
            let length = u32::from_le_bytes(field(data, 4)) as usize;
            if length <= MAX_PAYLOAD {
                let needed = HEADER_LEN + length;
                if self.buffer.capacity() < needed {
                    self.buffer.reserve_exact(needed - self.buffer.len());
                }
            }
        }
        if self.buffer.len() + data.len() > self.buffer.capacity() && data.len() >= COMPACT_AFTER {
            self.buffer.reserve_exact(data.len());
        }
        self.buffer.extend_from_slice(data);
        let available = &self.buffer[self.offset..];
        if available.len() >= HEADER_LEN && available[0..4] == MAGIC {
            let length = u32::from_le_bytes(field(available, 4)) as usize;
            if length <= MAX_PAYLOAD {
                let needed = self.offset + HEADER_LEN + length;
                if self.buffer.capacity() < needed {
                    self.buffer.reserve_exact(needed - self.buffer.len());
                }
            }
        }
    }

    pub fn take_frame(&mut self) -> Option<Decoded> {
        let available = &self.buffer[self.offset..];
        if self.failed || available.len() < HEADER_LEN {
            return None;
        }
        if available[0..4] != MAGIC {
            self.failed = true;
            return None;
        }
        let length = u32::from_le_bytes(field(available, 4)) as usize;
        if length > MAX_PAYLOAD {
            self.failed = true;
            return None;
        }
        if available.len() < HEADER_LEN + length {
            return None;
        }
        let header = Header {
            kind: u16::from_le_bytes(field(available, 8)),
            code: u16::from_le_bytes(field(available, 10)),
            session: u64::from_le_bytes(field(available, 12)),
            run: u64::from_le_bytes(field(available, 20)),
            request: u64::from_le_bytes(field(available, 28)),
        };
        let start = self.offset + HEADER_LEN;
        self.offset = start + length;
        Some(Decoded {
            header,
            payload: start..self.offset,
        })
    }

    pub fn payload(&self, frame: &Decoded) -> &[u8] {
        &self.buffer[frame.payload.clone()]
    }

    pub fn failed(&self) -> bool {
        self.failed
    }

    pub fn reset(&mut self) {
        self.buffer.clear();
        self.offset = 0;
        self.failed = false;
    }
}

fn field<const N: usize>(bytes: &[u8], at: usize) -> [u8; N] {
    bytes[at..at + N]
        .try_into()
        .expect("the caller checked the header is complete")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(request: u64) -> Header {
        Header {
            kind: 11,
            code: 3,
            session: 7,
            run: 9,
            request,
        }
    }

    fn decode_all(decoder: &mut Decoder) -> Vec<(Header, Vec<u8>)> {
        let mut out = Vec::new();
        while let Some(frame) = decoder.take_frame() {
            out.push((frame.header, decoder.payload(&frame).to_vec()));
        }
        out
    }

    fn from_hex(hex: &str) -> Vec<u8> {
        if hex == "-" {
            return Vec::new();
        }
        (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).expect("golden hex"))
            .collect()
    }

    #[test]
    fn the_goldens_recorded_from_the_cpp_encode_and_decode_alike() {
        let lines = include_str!("../goldens.txt")
            .lines()
            .filter(|line| !line.is_empty() && !line.starts_with('#'));
        let mut count = 0;
        for line in lines {
            let fields: Vec<&str> = line.split(' ').collect();
            let number = |i: usize| fields[i].parse::<u64>().expect("golden number");
            let header = Header {
                kind: number(0) as u16,
                code: number(1) as u16,
                session: number(2),
                run: number(3),
                request: number(4),
            };
            let payload = from_hex(fields[5]);
            let bytes = from_hex(fields[6]);
            assert_eq!(encode(&header, &payload), Some(bytes.clone()), "{line}");
            let mut decoder = Decoder::new();
            decoder.feed(&bytes);
            assert_eq!(decode_all(&mut decoder), vec![(header, payload)], "{line}");
            count += 1;
        }
        assert!(count >= 6);
    }

    #[test]
    fn a_batch_whose_reads_all_end_mid_frame_keeps_the_buffer_small() {
        let frame = encode(&header(1), &[7; 64 * 1024]).unwrap();
        let stream = frame.repeat(500);
        let mut decoder = Decoder::new();
        let mut taken = 0;
        let mut largest = 0;
        let mut done = 0;
        let mut read = frame.len() / 2;
        while done < stream.len() {
            let end = (done + read).min(stream.len());
            decoder.feed(&stream[done..end]);
            largest = largest.max(decoder.buffer.capacity());
            while decoder.take_frame().is_some() {
                taken += 1;
            }
            done = end;
            read = frame.len();
        }
        assert_eq!(taken, 500);
        assert!(
            largest <= 4 << 20,
            "the buffer grew to {largest} bytes over a {} byte stream",
            stream.len()
        );
    }

    #[test]
    fn a_frame_round_trips() {
        let mut decoder = Decoder::new();
        decoder.feed(&encode(&header(1), b"payload").unwrap());
        assert_eq!(
            decode_all(&mut decoder),
            vec![(header(1), b"payload".to_vec())]
        );
        assert!(!decoder.failed());
    }

    #[test]
    fn frames_split_across_reads_come_out_whole() {
        let mut stream = encode(&header(1), b"first").unwrap();
        stream.extend(encode(&header(2), b"").unwrap());
        stream.extend(encode(&header(3), &[0xab; 1000]).unwrap());
        let mut decoder = Decoder::new();
        let mut frames = Vec::new();
        for byte in &stream {
            decoder.feed(std::slice::from_ref(byte));
            frames.extend(decode_all(&mut decoder));
        }
        assert_eq!(
            frames,
            vec![
                (header(1), b"first".to_vec()),
                (header(2), Vec::new()),
                (header(3), vec![0xab; 1000])
            ]
        );
    }

    #[test]
    fn a_bad_magic_fails_the_stream_for_good() {
        let mut stream = encode(&header(1), b"x").unwrap();
        stream[0] = b'X';
        let mut decoder = Decoder::new();
        decoder.feed(&stream);
        assert!(decoder.take_frame().is_none());
        assert!(decoder.failed());
        decoder.feed(&encode(&header(2), b"y").unwrap());
        assert!(decoder.take_frame().is_none());
    }

    #[test]
    fn a_payload_over_the_limit_is_not_encoded() {
        assert_eq!(encode_header(&header(1), MAX_PAYLOAD + 1), None);
        assert_eq!(encode(&header(1), &vec![0; MAX_PAYLOAD + 1]), None);
    }

    #[test]
    fn a_payload_over_the_limit_fails_the_stream_from_its_header() {
        let mut bytes = encode_header(&header(1), 0).unwrap();
        bytes[4..8].copy_from_slice(&(MAX_PAYLOAD as u32 + 1).to_le_bytes());
        let mut decoder = Decoder::new();
        decoder.feed(&bytes);
        assert!(decoder.take_frame().is_none());
        assert!(decoder.failed());
    }

    #[test]
    fn a_payload_at_the_limit_is_a_frame() {
        let payload = vec![1; MAX_PAYLOAD];
        let mut decoder = Decoder::new();
        decoder.feed(&encode(&header(1), &payload).unwrap());
        let frame = decoder.take_frame().expect("a frame at the limit");
        assert_eq!(decoder.payload(&frame).len(), MAX_PAYLOAD);
    }

    #[test]
    fn the_header_is_little_endian() {
        let bytes = encode_header(&header(0x0102_0304_0506_0708), 0x030b_0c0d).unwrap();
        assert_eq!(&bytes[0..4], b"HKRI");
        assert_eq!(&bytes[4..8], &[0x0d, 0x0c, 0x0b, 0x03]);
        assert_eq!(&bytes[28..36], &[8, 7, 6, 5, 4, 3, 2, 1]);
    }
}
