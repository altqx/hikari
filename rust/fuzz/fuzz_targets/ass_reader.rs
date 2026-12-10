#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let loaded = hikari_ass::load_ass(bytes);
    assert_eq!(loaded.document.source.as_ref(), bytes);
});
