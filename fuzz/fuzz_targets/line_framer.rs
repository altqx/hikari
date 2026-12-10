#![no_main]

use hikari_helper_framing::{LineFramer, UNLIMITED};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    if input.len() < 2 {
        return;
    }
    let seed = input[0];
    let limit = match input[1] % 6 {
        0 => UNLIMITED,
        1 => 1,
        2 => 8,
        3 => 32,
        4 => 128,
        _ => 1024,
    };
    let stream = &input[2..];
    let whole = decode(stream, limit, |_| stream.len().max(1));
    let chunked = decode(stream, limit, |i| 1 + (usize::from(seed) * 31 + i * 7) % 97);
    assert_eq!(whole, chunked);
    if !whole.1 {
        let mut rebuilt = Vec::with_capacity(stream.len());
        for line in &whole.0 {
            assert!(!line.contains(&b'\n'));
            if limit != UNLIMITED {
                assert!(line.len() <= limit);
            }
            rebuilt.extend_from_slice(line);
            rebuilt.push(b'\n');
        }
        rebuilt.extend_from_slice(&whole.2);
        assert_eq!(rebuilt, stream);
    }
});

type Decoded = (Vec<Vec<u8>>, bool, Vec<u8>);

fn decode(stream: &[u8], limit: usize, chunk: impl Fn(usize) -> usize) -> Decoded {
    let mut framer = LineFramer::new(limit);
    let mut lines = Vec::new();
    let mut done = 0;
    let mut read = 0;
    while done < stream.len() {
        let end = (done + chunk(read)).min(stream.len());
        framer.feed(&stream[done..end]);
        done = end;
        read += 1;
        while let Some(line) = framer.take_line() {
            lines.push(framer.line(&line).to_vec());
        }
    }
    let exceeded = framer.exceeded();
    let pending = if exceeded {
        Vec::new()
    } else {
        framer.pending().to_vec()
    };
    (lines, exceeded, pending)
}
