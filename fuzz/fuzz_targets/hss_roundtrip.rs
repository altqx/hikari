#![no_main]

use hikari_hss::{encode_hss, parse_hss};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let parsed = parse_hss(bytes);
    if !parsed.document.is_read_only() {
        let encoded = encode_hss(&parsed.document);
        let reparsed = parse_hss(&encoded);
        assert_eq!(parsed.document.blocks.len(), reparsed.document.blocks.len());
        let reencoded = encode_hss(&reparsed.document);
        assert_eq!(encoded, reencoded);
    }
});
