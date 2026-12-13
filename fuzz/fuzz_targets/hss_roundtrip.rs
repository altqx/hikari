#![no_main]

use hikari_hss::{compile_to_ass, encode_hss, parse_hss, CompileOptions, NoopGeneratorProvider};
use libfuzzer_sys::fuzz_target;

fuzz_target!(|bytes: &[u8]| {
    let parsed = parse_hss(bytes);
    if !parsed.document.is_read_only() {
        let encoded = encode_hss(&parsed.document);
        let reparsed = parse_hss(&encoded);
        assert_eq!(parsed.document.blocks.len(), reparsed.document.blocks.len());
        let reencoded = encode_hss(&reparsed.document);
        assert_eq!(encoded, reencoded);
        if reparsed.document.header.includes.is_empty() {
            let _ = compile_to_ass(
                &reparsed.document,
                None,
                &NoopGeneratorProvider,
                &CompileOptions::default(),
            );
        }
    }
});
