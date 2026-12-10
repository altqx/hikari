//! Incremental `\n`-delimited line framing with a remembered scan offset and bounded compaction.
//! Splits strictly on `b'\n'` and preserves any `\r` before `\n` so callers keep their exact stripping rules.

use std::ops::Range;

/// Pass as `max_line` to disable the per-line byte limit.
pub const UNLIMITED: usize = 0;

/// A complete line taken from a `LineFramer`. Its bytes are `LineFramer::line` until the next `feed`,
/// `discard_pending`, or `reset`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Line {
    range: Range<usize>,
}

/// Takes bytes as they arrive and yields complete `\n`-terminated lines in linear time.
/// Once a line (or incomplete line) exceeds `max_line` (when non-zero), `exceeded()` latches true and the framer
/// ignores further input until `reset()`.
#[derive(Debug, Default)]
pub struct LineFramer {
    buffer: Vec<u8>,
    offset: usize,
    scanned: usize,
    max_line: usize,
    exceeded: bool,
}

impl LineFramer {
    pub fn new(max_line: usize) -> Self {
        Self {
            buffer: Vec::new(),
            offset: 0,
            scanned: 0,
            max_line,
            exceeded: false,
        }
    }

    pub fn set_max_line(&mut self, max_line: usize) {
        self.max_line = max_line;
    }

    pub fn feed(&mut self, data: &[u8]) {
        if self.exceeded {
            return;
        }
        if self.offset == self.buffer.len() {
            self.buffer.clear();
            self.offset = 0;
            self.scanned = 0;
        } else if self.offset >= crate::COMPACT_AFTER {
            self.buffer.drain(..self.offset);
            self.scanned = self.scanned.saturating_sub(self.offset);
            self.offset = 0;
        }
        self.buffer.extend_from_slice(data);
    }

    pub fn take_line(&mut self) -> Option<Line> {
        if self.exceeded {
            return None;
        }
        let tail = self.buffer.get(self.scanned..)?;
        if let Some(rel) = memchr::memchr(b'\n', tail) {
            let end = self.scanned + rel;
            let start = self.offset;
            self.offset = end + 1;
            self.scanned = self.offset;
            if self.max_line > 0 && end - start > self.max_line {
                self.exceeded = true;
                return None;
            }
            return Some(Line { range: start..end });
        }
        self.scanned = self.buffer.len();
        if self.max_line > 0 && self.buffer.len() - self.offset > self.max_line {
            self.exceeded = true;
        }
        None
    }

    pub fn line(&self, line: &Line) -> &[u8] {
        self.buffer.get(line.range.clone()).unwrap_or(&[])
    }

    pub fn exceeded(&self) -> bool {
        self.exceeded
    }

    pub fn pending(&self) -> &[u8] {
        self.buffer.get(self.offset..).unwrap_or(&[])
    }

    /// Drops buffered bytes without clearing `exceeded()`.
    pub fn discard_pending(&mut self) {
        self.buffer.clear();
        self.offset = 0;
        self.scanned = 0;
    }

    /// Drops buffered bytes and clears `exceeded()`.
    pub fn reset(&mut self) {
        self.discard_pending();
        self.exceeded = false;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drain(framer: &mut LineFramer) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        while let Some(line) = framer.take_line() {
            out.push(framer.line(&line).to_vec());
        }
        out
    }

    #[test]
    fn splits_lines_and_preserves_cr_and_empty_lines() {
        let mut framer = LineFramer::new(UNLIMITED);
        framer.feed(b"first\n\nsecond\r\npartial");
        assert_eq!(
            drain(&mut framer),
            vec![b"first".to_vec(), b"".to_vec(), b"second\r".to_vec()]
        );
        assert_eq!(framer.pending(), b"partial");
        assert!(!framer.exceeded());
        framer.feed(b"-done\n");
        assert_eq!(drain(&mut framer), vec![b"partial-done".to_vec()]);
        assert!(framer.pending().is_empty());
    }

    #[test]
    fn chunked_delivery_matches_whole_stream() {
        let stream = b"{\"id\":1}\n{\"id\":2,\"text\":\"\xe3\x81\x82\"}\n\nlast\r\n";
        let mut framer = LineFramer::new(1024);
        let mut lines = Vec::new();
        for chunk in stream.chunks(1) {
            framer.feed(chunk);
            lines.extend(drain(&mut framer));
        }
        assert!(!framer.exceeded());
        assert_eq!(
            lines,
            vec![
                b"{\"id\":1}".to_vec(),
                b"{\"id\":2,\"text\":\"\xe3\x81\x82\"}".to_vec(),
                b"".to_vec(),
                b"last\r".to_vec(),
            ]
        );
    }

    #[test]
    fn enforces_max_line_on_complete_and_incomplete_lines() {
        let mut framer = LineFramer::new(5);
        framer.feed(b"12345\n123456\n789\n");
        assert_eq!(drain(&mut framer), vec![b"12345".to_vec()]);
        assert!(framer.exceeded());
        framer.feed(b"ignored\n");
        assert!(drain(&mut framer).is_empty());

        framer.reset();
        assert!(!framer.exceeded());
        framer.feed(b"12345");
        assert!(drain(&mut framer).is_empty());
        assert!(!framer.exceeded());
        framer.feed(b"6");
        assert!(drain(&mut framer).is_empty());
        assert!(framer.exceeded());
    }

    #[test]
    fn discard_pending_keeps_exceeded_while_reset_clears_it() {
        let mut framer = LineFramer::new(4);
        framer.feed(b"12345");
        assert!(framer.take_line().is_none());
        assert!(framer.exceeded());
        framer.discard_pending();
        assert!(framer.pending().is_empty());
        assert!(framer.exceeded());
        framer.reset();
        assert!(!framer.exceeded());
        framer.feed(b"ok\n");
        assert_eq!(drain(&mut framer), vec![b"ok".to_vec()]);
    }

    #[test]
    fn dynamic_max_line_allows_auth_line_then_large_message_in_one_read() {
        let mut framer = LineFramer::new(10);
        framer.feed(b"secret\n0123456789abcdef\n");
        let auth = framer.take_line().expect("auth line fits");
        assert_eq!(framer.line(&auth), b"secret");
        assert!(!framer.exceeded());
        framer.set_max_line(64);
        let msg = framer.take_line().expect("post-auth message fits");
        assert_eq!(framer.line(&msg), b"0123456789abcdef");
        assert!(!framer.exceeded());
    }

    #[test]
    fn unlimited_mode_supports_partial_stderr_flush() {
        let mut framer = LineFramer::new(UNLIMITED);
        let long = vec![b'x'; 5000];
        framer.feed(&long);
        assert!(framer.take_line().is_none());
        assert!(!framer.exceeded());
        assert_eq!(framer.pending().len(), 5000);
        framer.discard_pending();
        assert!(framer.pending().is_empty());
        framer.feed(b"after\n");
        assert_eq!(drain(&mut framer), vec![b"after".to_vec()]);
    }

    #[test]
    fn mid_line_reads_compact_and_keep_buffer_bounded() {
        let line = [vec![b'a'; 64 * 1024], vec![b'\n']].concat();
        let stream = line.repeat(200);
        let mut framer = LineFramer::new(1 << 20);
        let mut taken = 0;
        let mut largest = 0;
        let mut done = 0;
        let mut read = line.len() / 2;
        while done < stream.len() {
            let end = (done + read).min(stream.len());
            framer.feed(&stream[done..end]);
            largest = largest.max(framer.buffer.capacity());
            while let Some(item) = framer.take_line() {
                assert_eq!(framer.line(&item).len(), 64 * 1024);
                taken += 1;
            }
            done = end;
            read = line.len();
        }
        assert_eq!(taken, 200);
        assert!(!framer.exceeded());
        assert!(
            largest <= 4 << 20,
            "buffer grew to {largest} bytes over a {} byte stream",
            stream.len()
        );
    }

    #[test]
    fn chunked_long_line_and_burst_short_lines_stay_complete() {
        let mut long_framer = LineFramer::new(32 << 20);
        let chunk = vec![b'z'; 64 * 1024];
        for _ in 0..512 {
            long_framer.feed(&chunk);
            assert!(long_framer.take_line().is_none());
            assert!(!long_framer.exceeded());
            assert_eq!(long_framer.scanned, long_framer.buffer.len());
        }
        long_framer.feed(b"\n");
        let got = long_framer.take_line().expect("32 MiB line");
        assert_eq!(long_framer.line(&got).len(), 32 << 20);
        assert!(!long_framer.exceeded());

        let mut burst_framer = LineFramer::new(1 << 20);
        let burst = b"{\"jsonrpc\":\"2.0\",\"method\":\"tick\"}\n".repeat(100_000);
        burst_framer.feed(&burst);
        let mut count = 0;
        while let Some(item) = burst_framer.take_line() {
            assert_eq!(burst_framer.line(&item).len(), 33);
            count += 1;
        }
        assert_eq!(count, 100_000);
        assert!(!burst_framer.exceeded());
    }
}
