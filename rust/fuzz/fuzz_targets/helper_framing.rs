#![no_main]

use hikari_helper_framing::{Decoder, Header, encode};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let Some((&seed, stream)) = input.split_first() else {
        return;
    };
    let whole = decode(stream, |_| stream.len().max(1));
    let chunked = decode(stream, |i| 1 + (usize::from(seed) * 31 + i * 7) % 97);
    assert_eq!(whole, chunked);
    let reencoded: Vec<u8> = whole
        .0
        .iter()
        .flat_map(|(header, payload)| encode(header, payload).expect("a decoded frame fits"))
        .collect();
    assert!(stream.starts_with(&reencoded));
});

type Decoded = (Vec<(Header, Vec<u8>)>, bool);

fn decode(stream: &[u8], chunk: impl Fn(usize) -> usize) -> Decoded {
    let mut decoder = Decoder::new();
    let mut frames = Vec::new();
    let mut done = 0;
    let mut read = 0;
    while done < stream.len() {
        let end = (done + chunk(read)).min(stream.len());
        decoder.feed(&stream[done..end]);
        done = end;
        read += 1;
        while let Some(frame) = decoder.take_frame() {
            frames.push((frame.header, decoder.payload(&frame).to_vec()));
        }
    }
    (frames, decoder.failed())
}
