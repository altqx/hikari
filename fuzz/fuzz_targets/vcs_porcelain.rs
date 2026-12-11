#![no_main]

use hikari_vcs::{decode_text_bytes, is_valid_api_ref, parse_git_version, parse_porcelain_v2_z};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let _ = parse_porcelain_v2_z(input);
    let _ = decode_text_bytes(input);
    if let Ok(text) = std::str::from_utf8(input) {
        let _ = parse_git_version(text);
        let _ = is_valid_api_ref(text);
    }
});
