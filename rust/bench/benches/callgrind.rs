use std::hint::black_box;

use gungraun::prelude::*;
use hikari_ass::{Loaded, SaveOptions, encode_ass, load_ass};
use hikari_bench::{
    aegisub_keyframes, framed_stream, json_lines_burst, long_json_line, mixed_ass, tagged_lines,
};
use hikari_helper_framing::{Decoder, LineFramer};
use hikari_subtitle::DocumentParts;

fn loaded_mixed(lines: usize) -> DocumentParts {
    load_ass(&mixed_ass(lines)).document
}

#[library_benchmark]
#[bench::mixed_50k_lines(args = (50_000), setup = mixed_ass)]
fn ass_load(bytes: Vec<u8>) -> Loaded {
    black_box(load_ass(black_box(&bytes)))
}

#[library_benchmark]
#[bench::mixed_50k_lines(args = (50_000), setup = loaded_mixed)]
fn ass_encode(document: DocumentParts) -> Vec<u8> {
    black_box(encode_ass(black_box(&document), SaveOptions::default()))
}

#[library_benchmark]
#[bench::mixed_50k_lines_renderer(args = (50_000), setup = loaded_mixed)]
fn ass_encode_renderer(document: DocumentParts) -> Vec<u8> {
    black_box(encode_ass(
        black_box(&document),
        SaveOptions {
            renderer: true,
            hide_original_on_video: false,
        },
    ))
}

#[library_benchmark]
#[bench::aegisub_120k_frames(args = (120_000), setup = aegisub_keyframes)]
fn keyframes_parse(text: Vec<u8>) -> Vec<i32> {
    black_box(hikari_keyframes::parse(black_box(&text)))
}

#[library_benchmark]
#[bench::frames_10k_256_bytes(args = (10_000, 256), setup = framed_stream)]
fn helper_framing_decode(stream: Vec<u8>) -> usize {
    let mut decoder = Decoder::new();
    decoder.feed(black_box(&stream));
    let mut bytes = 0;
    while let Some(frame) = decoder.take_frame() {
        bytes += decoder.payload(&frame).len();
    }
    black_box(bytes)
}

#[library_benchmark]
#[bench::line_4mib_64k_chunks(args = (4 << 20), setup = long_json_line)]
fn line_framer_chunked_long_line(stream: Vec<u8>) -> usize {
    let mut framer = LineFramer::new(96 << 20);
    let mut bytes = 0;
    for chunk in black_box(&stream).chunks(64 * 1024) {
        framer.feed(chunk);
        while let Some(line) = framer.take_line() {
            bytes += framer.line(&line).len();
        }
    }
    black_box(bytes)
}

#[library_benchmark]
#[bench::lines_20k_burst(args = (20_000), setup = json_lines_burst)]
fn line_framer_burst_short_lines(stream: Vec<u8>) -> usize {
    let mut framer = LineFramer::new(96 << 20);
    framer.feed(black_box(&stream));
    let mut bytes = 0;
    while let Some(line) = framer.take_line() {
        bytes += framer.line(&line).len();
    }
    black_box(bytes)
}

#[library_benchmark]
#[bench::styled_10k_lines(args = (10_000), setup = tagged_lines)]
fn override_tags_tokenize(lines: Vec<String>) -> usize {
    let mut tokens = Vec::new();
    let mut total = 0;
    for line in &lines {
        hikari_override_tags::tokenize_into(black_box(line), &mut tokens);
        total += tokens.len();
    }
    black_box(total)
}

library_benchmark_group!(
    name = ass,
    benchmarks = [ass_load, ass_encode, ass_encode_renderer]
);
library_benchmark_group!(name = keyframes, benchmarks = keyframes_parse);
library_benchmark_group!(
    name = helper_framing,
    benchmarks = [
        helper_framing_decode,
        line_framer_chunked_long_line,
        line_framer_burst_short_lines
    ]
);
library_benchmark_group!(name = override_tags, benchmarks = override_tags_tokenize);

main!(library_benchmark_groups = [ass, keyframes, helper_framing, override_tags]);
