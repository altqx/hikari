#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let keyframes = hikari_keyframes::parse(input);
    assert_eq!(keyframes, hikari_keyframes::parse(input));
    let lines = input
        .split(|&byte| byte == b'\n')
        .filter(|line| !line.is_empty() && *line != b"\r")
        .count();
    assert!(keyframes.len() < lines.max(1));
    if !input.windows(20).any(|w| w == b"# keyframe format v1") {
        assert!(keyframes.windows(2).all(|pair| pair[0] < pair[1]));
    }
});
