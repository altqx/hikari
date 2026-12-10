#![no_main]

use libfuzzer_sys::fuzz_target;

fuzz_target!(|input: &[u8]| {
    let encoded = hikari_base64::encode(input);
    assert_eq!(
        hikari_base64::decode(encoded.as_bytes()).as_deref(),
        Some(input)
    );
    if let Some(decoded) = hikari_base64::decode(input) {
        let reencoded = hikari_base64::encode(&decoded);
        assert_eq!(
            hikari_base64::decode(reencoded.as_bytes()).as_deref(),
            Some(decoded.as_slice())
        );
    }
});
