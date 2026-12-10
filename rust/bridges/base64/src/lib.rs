use hikari_bridge_guard::{Panicked, guard};

#[cxx::bridge(namespace = "hikari::rust::base64")]
mod ffi {
    extern "Rust" {
        /// hikari::api::base64: encodes into caller-owned `out` (length >= ceil(bytes/3)*4).
        fn encode_into(bytes: &[u8], out: &mut [u8]) -> Result<usize>;
        /// hikari::api::fromBase64: decodes into caller-owned `out`; returns -1 on invalid input.
        fn decode_into(text: &[u8], out: &mut [u8]) -> Result<i64>;
    }
}

fn encode_into(bytes: &[u8], out: &mut [u8]) -> Result<usize, Panicked> {
    guard(|| hikari_base64::encode_into(bytes, out))
}

fn decode_into(text: &[u8], out: &mut [u8]) -> Result<i64, Panicked> {
    guard(|| match hikari_base64::decode_into(text, out) {
        Some(written) => i64::try_from(written).unwrap_or(-1),
        None => -1,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bridge_round_trips_and_rejects_invalid_text() {
        let mut encoded = vec![0u8; hikari_base64::encoded_len(6)];
        let enc_len = encode_into(b"hikari", &mut encoded).expect("encode succeeds");
        assert_eq!(&encoded[..enc_len], b"aGlrYXJp");

        let mut decoded = vec![0u8; hikari_base64::max_decoded_len(enc_len)];
        let dec_len = decode_into(&encoded[..enc_len], &mut decoded).expect("decode succeeds");
        assert_eq!(dec_len, 6);
        assert_eq!(&decoded[..6], b"hikari");

        let mut bad_out = vec![0u8; 16];
        assert_eq!(decode_into(b"not!base64", &mut bad_out), Ok(-1));
    }
}
