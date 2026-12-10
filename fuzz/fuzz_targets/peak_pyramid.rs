#![no_main]

use hikari_peak_pyramid::{FORMAT_VERSION, PeakHeader, PeakPyramid};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    if input.len() < 40 {
        let header = PeakHeader {
            version: FORMAT_VERSION,
            path_hash: 0,
            track: 0,
            delay_frames: 0,
            sample_rate: 48_000,
            channels: 2,
            sample_count: 0,
        };
        let _ = PeakPyramid::decode(input, &header);
        return;
    }

    let header = PeakHeader {
        version: FORMAT_VERSION,
        path_hash: u64::from_le_bytes(input[0..8].try_into().unwrap()),
        track: i32::from_le_bytes(input[8..12].try_into().unwrap()),
        delay_frames: i64::from_le_bytes(input[12..20].try_into().unwrap()),
        sample_rate: i32::from_le_bytes(input[20..24].try_into().unwrap()),
        channels: i32::from_le_bytes(input[24..28].try_into().unwrap()),
        sample_count: i64::from_le_bytes(input[28..36].try_into().unwrap()),
    };
    let rest = &input[36..];
    if let Some(decoded) = PeakPyramid::decode(rest, &header) {
        let reencoded = decoded
            .encode(&header)
            .expect("a decoded pyramid re-encodes");
        assert_eq!(reencoded, rest);
        let _ = decoded.range(0, decoded.samples());
    }

    let channels = i32::from(rest.first().copied().unwrap_or(1) % 4) + 1;
    let samples: Vec<i16> = rest
        .as_chunks::<2>()
        .0
        .iter()
        .map(|&pair| i16::from_le_bytes(pair))
        .collect();
    let mut built = PeakPyramid::new();
    built.append_interleaved(&samples, channels);
    let roundtrip_header = PeakHeader {
        version: FORMAT_VERSION,
        path_hash: header.path_hash,
        track: header.track,
        delay_frames: header.delay_frames,
        sample_rate: 48_000,
        channels,
        sample_count: built.samples(),
    };
    let encoded = built
        .encode(&roundtrip_header)
        .expect("built pyramid encodes");
    let parsed = PeakPyramid::decode(&encoded, &roundtrip_header).expect("roundtrip decodes");
    assert_eq!(parsed, built);
});
