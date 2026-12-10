use std::hint::black_box;

use gungraun::prelude::*;
use hikari_ass::{Loaded, SaveOptions, encode_ass, load_ass};
use hikari_bench::{ae_motion_data, aegisub_keyframes, framed_stream, mixed_ass, tagged_lines};
use hikari_helper_framing::Decoder;
use hikari_motion_data::Track;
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

fn parsed_motion_data(frames: usize) -> Track {
    hikari_motion_data::parse(&ae_motion_data(frames)).expect("the generated file is a track")
}

#[library_benchmark]
#[bench::mocha_10k_frames(args = (10_000), setup = ae_motion_data)]
fn motion_data_parse(text: Vec<u8>) -> Option<Track> {
    black_box(hikari_motion_data::parse(black_box(&text)))
}

#[library_benchmark]
#[bench::mocha_10k_frames(args = (10_000), setup = parsed_motion_data)]
fn motion_data_write(track: Track) -> Vec<u8> {
    black_box(hikari_motion_data::write(black_box(&track)))
}

library_benchmark_group!(
    name = ass,
    benchmarks = [ass_load, ass_encode, ass_encode_renderer]
);
library_benchmark_group!(name = keyframes, benchmarks = keyframes_parse);
library_benchmark_group!(name = helper_framing, benchmarks = helper_framing_decode);
library_benchmark_group!(name = override_tags, benchmarks = override_tags_tokenize);
library_benchmark_group!(
    name = motion_data,
    benchmarks = [motion_data_parse, motion_data_write]
);

main!(library_benchmark_groups = [ass, keyframes, helper_framing, override_tags, motion_data]);
