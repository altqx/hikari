use hikari_bridge_guard::{Panicked, guard};

#[cxx::bridge(namespace = "hikari::rust::base64")]
mod ffi {
    struct Decoded {
        ok: bool,
        bytes: Vec<u8>,
    }

    extern "Rust" {
        /// hikari::api::base64: RFC 4648 base64 with `=` padding.
        fn encode(bytes: &[u8]) -> Result<String>;
        /// hikari::api::fromBase64: decodes padded base64; `ok` is false on invalid text.
        fn decode(text: &[u8]) -> Result<Decoded>;
    }
}

fn encode(bytes: &[u8]) -> Result<String, Panicked> {
    guard(|| hikari_base64::encode(bytes))
}

fn decode(text: &[u8]) -> Result<ffi::Decoded, Panicked> {
    guard(|| match hikari_base64::decode(text) {
        Some(bytes) => ffi::Decoded { ok: true, bytes },
        None => ffi::Decoded {
            ok: false,
            bytes: Vec::new(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_round_trips_and_rejects_invalid_text() {
        let encoded = encode(b"hikari").expect("encode succeeds");
        assert_eq!(encoded, "aGlrYXJp");
        let decoded = decode(encoded.as_bytes()).expect("decode succeeds");
        assert!(decoded.ok);
        assert_eq!(decoded.bytes, b"hikari");

        let bad = decode(b"not!base64").expect("decode succeeds");
        assert!(!bad.ok);
        assert!(bad.bytes.is_empty());
    }
}
