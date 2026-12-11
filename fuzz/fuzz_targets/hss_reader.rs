#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let parsed = hikari_hss::parse_hss(bytes);
    assert_eq!(parsed.document.source.as_ref(), bytes);
});
