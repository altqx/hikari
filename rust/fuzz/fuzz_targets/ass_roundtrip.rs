#![no_main]

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let document = load_ass(bytes).document;
    assert_eq!(encode_ass(&document, SaveOptions::default()), bytes);
    encode_ass(&document, SaveOptions { renderer: true, hide_original_on_video: false });
    encode_ass(&document, SaveOptions { renderer: true, hide_original_on_video: true });
});
