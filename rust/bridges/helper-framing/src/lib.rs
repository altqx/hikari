use hikari_bridge_guard::{Panicked, guard};
use hikari_helper_framing as framing;

#[cxx::bridge(namespace = "hikari::rust::framing")]
mod ffi {
    /// The header fields after the magic and the payload length.
    struct FrameHeader {
        kind: u16,
        code: u16,
        session: u64,
        run: u64,
        request: u64,
    }

    extern "Rust" {
        /// An incremental HKRI decoder: feed bytes, take complete frames.
        type FrameDecoder;

        fn new_frame_decoder() -> Box<FrameDecoder>;

        /// Ignored once the stream has failed.
        fn feed(self: &mut FrameDecoder, data: &[u8]) -> Result<()>;

        /// Takes the next complete frame into `header` and returns true. Its payload is `payload()` until the
        /// next `feed`.
        fn take_frame(self: &mut FrameDecoder, header: &mut FrameHeader) -> Result<bool>;

        /// The payload of the frame `take_frame` took last; empty before the first.
        fn payload(self: &FrameDecoder) -> &[u8];

        /// Bad magic or a payload over 64 MiB: the decoder takes and yields nothing more.
        fn failed(self: &FrameDecoder) -> bool;

        /// Writes the header of a frame carrying `payload_length` bytes into `out`, which holds 36 bytes. False,
        /// with `out` untouched, when the payload is over 64 MiB.
        fn encode_header(
            header: &FrameHeader,
            payload_length: usize,
            out: &mut [u8],
        ) -> Result<bool>;

        /// An incremental `\n`-delimited line framer: feed bytes, take complete lines without rescanning.
        type LineFramer;

        /// `max_line` is the per-line byte cap; 0 disables the cap.
        fn new_line_framer(max_line: usize) -> Box<LineFramer>;

        /// Updates the per-line byte cap (0 disables it) for subsequent `take_line` checks.
        fn set_max_line(self: &mut LineFramer, max_line: usize);

        /// Appends `data`; ignored once `exceeded()` is true. Invalidates `line()`.
        fn feed(self: &mut LineFramer, data: &[u8]) -> Result<()>;

        /// Takes the next complete `\n`-terminated line (excluding `\n`, preserving `\r`) and returns true.
        /// Its bytes are `line()` until the next `feed`, `discard_pending`, or `reset`.
        fn take_line(self: &mut LineFramer) -> Result<bool>;

        /// The bytes of the line `take_line` took last; empty before the first or after `feed`/`discard_pending`/`reset`.
        fn line(self: &LineFramer) -> &[u8];

        /// True once a complete or incomplete line exceeded `max_line`; cleared only by `reset`.
        fn exceeded(self: &LineFramer) -> bool;

        /// Unconsumed bytes currently buffered after the last taken line.
        fn pending(self: &LineFramer) -> &[u8];

        /// Drops buffered bytes and clears `line()`, without clearing `exceeded()`.
        fn discard_pending(self: &mut LineFramer);

        /// Drops buffered bytes, clears `line()`, and clears `exceeded()`.
        fn reset(self: &mut LineFramer);
    }
}

pub struct FrameDecoder {
    decoder: framing::Decoder,
    last: Option<framing::Decoded>,
}

pub struct LineFramer {
    framer: framing::LineFramer,
    last: Option<framing::Line>,
}

fn new_frame_decoder() -> Box<FrameDecoder> {
    Box::new(FrameDecoder {
        decoder: framing::Decoder::new(),
        last: None,
    })
}

fn new_line_framer(max_line: usize) -> Box<LineFramer> {
    Box::new(LineFramer {
        framer: framing::LineFramer::new(max_line),
        last: None,
    })
}

impl FrameDecoder {
    fn feed(&mut self, data: &[u8]) -> Result<(), Panicked> {
        guard(|| {
            self.last = None;
            self.decoder.feed(data);
        })
    }

    fn take_frame(&mut self, header: &mut ffi::FrameHeader) -> Result<bool, Panicked> {
        guard(|| {
            self.last = self.decoder.take_frame();
            let Some(frame) = &self.last else {
                return false;
            };
            *header = ffi::FrameHeader {
                kind: frame.header.kind,
                code: frame.header.code,
                session: frame.header.session,
                run: frame.header.run,
                request: frame.header.request,
            };
            true
        })
    }

    fn payload(&self) -> &[u8] {
        self.last
            .as_ref()
            .map_or(&[], |frame| self.decoder.payload(frame))
    }

    fn failed(&self) -> bool {
        self.decoder.failed()
    }
}

impl LineFramer {
    fn set_max_line(&mut self, max_line: usize) {
        self.framer.set_max_line(max_line);
    }

    fn feed(&mut self, data: &[u8]) -> Result<(), Panicked> {
        guard(|| {
            self.last = None;
            self.framer.feed(data);
        })
    }

    fn take_line(&mut self) -> Result<bool, Panicked> {
        guard(|| {
            self.last = self.framer.take_line();
            self.last.is_some()
        })
    }

    fn line(&self) -> &[u8] {
        self.last
            .as_ref()
            .map_or(&[], |line| self.framer.line(line))
    }

    fn exceeded(&self) -> bool {
        self.framer.exceeded()
    }

    fn pending(&self) -> &[u8] {
        self.framer.pending()
    }

    fn discard_pending(&mut self) {
        self.last = None;
        self.framer.discard_pending();
    }

    fn reset(&mut self) {
        self.last = None;
        self.framer.reset();
    }
}

fn encode_header(
    header: &ffi::FrameHeader,
    payload_length: usize,
    out: &mut [u8],
) -> Result<bool, Panicked> {
    guard(|| {
        let header = framing::Header {
            kind: header.kind,
            code: header.code,
            session: header.session,
            run: header.run,
            request: header.request,
        };
        let Some(bytes) = framing::encode_header(&header, payload_length) else {
            return false;
        };
        out.copy_from_slice(&bytes);
        true
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(request: u64) -> ffi::FrameHeader {
        ffi::FrameHeader {
            kind: 10,
            code: 0,
            session: 1,
            run: 2,
            request,
        }
    }

    fn frame(request: u64, payload: &[u8]) -> Vec<u8> {
        let mut out = vec![0; framing::HEADER_LEN];
        assert!(encode_header(&header(request), payload.len(), &mut out).unwrap());
        out.extend_from_slice(payload);
        out
    }

    #[test]
    fn the_payload_stays_readable_until_the_next_feed() {
        let mut decoder = new_frame_decoder();
        let mut stream = frame(1, b"one");
        stream.extend(frame(2, b"two"));
        decoder.feed(&stream).unwrap();
        let mut taken = header(0);
        assert!(decoder.take_frame(&mut taken).unwrap());
        assert_eq!((taken.request, decoder.payload()), (1, &b"one"[..]));
        assert!(decoder.take_frame(&mut taken).unwrap());
        assert_eq!((taken.request, decoder.payload()), (2, &b"two"[..]));
        assert!(!decoder.take_frame(&mut taken).unwrap());
        assert!(decoder.payload().is_empty());
    }

    #[test]
    fn a_payload_over_64_mib_gets_no_header() {
        let mut out = [0xee; framing::HEADER_LEN];
        assert!(!encode_header(&header(1), framing::MAX_PAYLOAD + 1, &mut out).unwrap());
        assert_eq!(out, [0xee; framing::HEADER_LEN]);
    }

    #[test]
    fn a_wrong_sized_header_buffer_comes_back_as_an_error() {
        let mut out = [0; 4];
        assert!(encode_header(&header(1), 0, &mut out).is_err());
    }

    #[test]
    fn line_framer_clears_last_line_on_feed_discard_and_reset() {
        let mut framer = new_line_framer(16);
        framer.feed(b"one\ntwo\nrest").unwrap();
        assert!(framer.take_line().unwrap());
        assert_eq!(framer.line(), b"one");
        framer.feed(b"more").unwrap();
        assert!(framer.line().is_empty());
        assert!(framer.take_line().unwrap());
        assert_eq!(framer.line(), b"two");
        assert!(!framer.take_line().unwrap());
        assert!(framer.line().is_empty());
        assert_eq!(framer.pending(), b"restmore");

        framer.discard_pending();
        assert!(framer.pending().is_empty());
        assert!(framer.line().is_empty());

        framer.set_max_line(3);
        framer.feed(b"1234").unwrap();
        assert!(!framer.take_line().unwrap());
        assert!(framer.exceeded());
        framer.discard_pending();
        assert!(framer.exceeded());
        framer.reset();
        assert!(!framer.exceeded());
    }
}
