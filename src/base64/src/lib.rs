#![forbid(unsafe_code)]

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const DECODE: [i8; 256] = {
    let mut table = [-1i8; 256];
    let mut i = 0;
    while i < 64 {
        table[ALPHABET[i] as usize] = i as i8;
        i += 1;
    }
    table
};

/// Encoded byte length for `input_len` input bytes.
pub const fn encoded_len(input_len: usize) -> usize {
    input_len.div_ceil(3) * 4
}

/// Upper bound on decoded bytes for `input_len` base64 bytes.
pub const fn max_decoded_len(input_len: usize) -> usize {
    (input_len / 4) * 3
}

/// Encodes `bytes` into `out` (which must hold at least `encoded_len(bytes.len())` bytes).
pub fn encode_into(bytes: &[u8], out: &mut [u8]) -> usize {
    let needed = encoded_len(bytes.len());
    assert!(out.len() >= needed);
    let (in_chunks, remainder) = bytes.as_chunks::<3>();
    let (out_chunks, _) = out[..needed].as_chunks_mut::<4>();
    for (&[a, b, c], dst) in in_chunks.iter().zip(out_chunks.iter_mut()) {
        let v = ((a as u32) << 16) | ((b as u32) << 8) | (c as u32);
        dst[0] = ALPHABET[((v >> 18) & 63) as usize];
        dst[1] = ALPHABET[((v >> 12) & 63) as usize];
        dst[2] = ALPHABET[((v >> 6) & 63) as usize];
        dst[3] = ALPHABET[(v & 63) as usize];
    }
    let tail_index = in_chunks.len();
    match remainder {
        [a] => {
            let v = (*a as u32) << 16;
            let dst = &mut out_chunks[tail_index];
            dst[0] = ALPHABET[((v >> 18) & 63) as usize];
            dst[1] = ALPHABET[((v >> 12) & 63) as usize];
            dst[2] = b'=';
            dst[3] = b'=';
        }
        [a, b] => {
            let v = ((*a as u32) << 16) | ((*b as u32) << 8);
            let dst = &mut out_chunks[tail_index];
            dst[0] = ALPHABET[((v >> 18) & 63) as usize];
            dst[1] = ALPHABET[((v >> 12) & 63) as usize];
            dst[2] = ALPHABET[((v >> 6) & 63) as usize];
            dst[3] = b'=';
        }
        _ => {}
    }
    needed
}

/// Encodes `bytes` with the standard RFC 4648 alphabet and `=` padding.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = vec![0u8; encoded_len(bytes.len())];
    encode_into(bytes, &mut out);
    String::from_utf8(out).expect("base64 alphabet is ASCII")
}

/// Decodes standard padded base64 into `out`; returns `None` when `text` is invalid.
pub fn decode_into(text: &[u8], out: &mut [u8]) -> Option<usize> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    if text.is_empty() {
        return Some(0);
    }
    let max_out = max_decoded_len(text.len());
    assert!(out.len() >= max_out);
    let (head, last) = text.split_at(text.len() - 4);
    let head_in = head.as_chunks::<4>().0;
    let head_out_len = head_in.len() * 3;
    let (head_out, last_out) = out[..max_out].split_at_mut(head_out_len);
    let head_out_chunks = head_out.as_chunks_mut::<3>().0;
    for (&[c0, c1, c2, c3], dst) in head_in.iter().zip(head_out_chunks.iter_mut()) {
        let d0 = DECODE[c0 as usize];
        let d1 = DECODE[c1 as usize];
        let d2 = DECODE[c2 as usize];
        let d3 = DECODE[c3 as usize];
        if (d0 | d1 | d2 | d3) < 0 {
            return None;
        }
        let v = ((d0 as u32) << 18) | ((d1 as u32) << 12) | ((d2 as u32) << 6) | (d3 as u32);
        dst[0] = (v >> 16) as u8;
        dst[1] = (v >> 8) as u8;
        dst[2] = v as u8;
    }
    let pad = usize::from(last[3] == b'=') + usize::from(last[2] == b'=' && last[3] == b'=');
    let d0 = DECODE[last[0] as usize];
    let d1 = DECODE[last[1] as usize];
    let d2 = if pad == 2 {
        0
    } else {
        DECODE[last[2] as usize]
    };
    let d3 = if pad >= 1 {
        0
    } else {
        DECODE[last[3] as usize]
    };
    if (d0 | d1 | d2 | d3) < 0 {
        return None;
    }
    let v = ((d0 as u32) << 18) | ((d1 as u32) << 12) | ((d2 as u32) << 6) | (d3 as u32);
    match pad {
        0 => {
            last_out[0] = (v >> 16) as u8;
            last_out[1] = (v >> 8) as u8;
            last_out[2] = v as u8;
        }
        1 => {
            last_out[0] = (v >> 16) as u8;
            last_out[1] = (v >> 8) as u8;
        }
        2 => {
            last_out[0] = (v >> 16) as u8;
        }
        _ => unreachable!(),
    }
    Some(head_out_len + (3 - pad))
}

/// Decodes standard padded base64; returns `None` when `text` is not valid base64.
pub fn decode(text: &[u8]) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    let mut out = vec![0u8; max_decoded_len(text.len())];
    let written = decode_into(text, &mut out)?;
    out.truncate(written);
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    // parity: Base64Oracle.EncodeAndDecodeMatchRecordedGoldens
    #[test]
    fn encodes_and_decodes_rfc4648_vectors() {
        for (raw, enc) in [
            (&b""[..], ""),
            (&b"f"[..], "Zg=="),
            (&b"fo"[..], "Zm8="),
            (&b"foo"[..], "Zm9v"),
            (&b"foob"[..], "Zm9vYg=="),
            (&b"fooba"[..], "Zm9vYmE="),
            (&b"foobar"[..], "Zm9vYmFy"),
            (&b"\0"[..], "AA=="),
            (&b"\0\0"[..], "AAA="),
            (&b"\0\0\0"[..], "AAAA"),
            (&b"\xff\xfe\xfd\xfc"[..], "//79/A=="),
            (&b"\x00\x10\x83\x10\x51\x87\x20\x92\x8b"[..], "ABCDEFGHIJKL"),
        ] {
            assert_eq!(encode(raw), enc);
            assert_eq!(decode(enc.as_bytes()).as_deref(), Some(raw));
        }
    }

    // parity: Base64Oracle.EdgePaddingAndInvalidInputsMatchLegacy
    #[test]
    fn matches_legacy_padding_and_invalid_rules() {
        assert_eq!(decode(b"").as_deref(), Some(&b""[..]));
        assert_eq!(decode(b"AB==").as_deref(), Some(&[0u8][..]));
        assert_eq!(decode(b"ABC=").as_deref(), Some(&[0u8, 16u8][..]));
        assert_eq!(decode(b"ABCD").as_deref(), Some(&[0u8, 16u8, 131u8][..]));
        assert_eq!(decode(b"////").as_deref(), Some(&[0xffu8, 0xff, 0xff][..]));
        assert_eq!(decode(b"++++").as_deref(), Some(&[0xfbu8, 0xef, 0xbe][..]));
        for invalid in [
            &b"A"[..],
            b"AB",
            b"ABC",
            b"=",
            b"==",
            b"===",
            b"====",
            b"A===",
            b"AA=A",
            b"A=AA",
            b"=AAA",
            b"AA==AAAA",
            b"AAA=AAAA",
            b"AAA====",
            b"ABCD====",
            b"AB\n=",
            b"AB =",
            b"AB-_",
            b"AB\0=",
            b"\xff\xff\xff\xff",
        ] {
            assert_eq!(decode(invalid), None, "{invalid:?}");
        }
    }

    // parity: Base64Oracle.EncodeAndDecodeMatchRecordedGoldens
    #[test]
    fn round_trips_all_byte_values() {
        let all: Vec<u8> = (0u8..=255u8).collect();
        let encoded = encode(&all);
        assert_eq!(decode(encoded.as_bytes()), Some(all));
    }

    fn ref_encode(bytes: &[u8]) -> String {
        const TABLE: &[u8; 64] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
        for chunk in bytes.chunks(3) {
            let a = u32::from(chunk[0]);
            let b = if chunk.len() > 1 {
                u32::from(chunk[1])
            } else {
                0
            };
            let c = if chunk.len() > 2 {
                u32::from(chunk[2])
            } else {
                0
            };
            let bits = (a << 16) | (b << 8) | c;
            out.push(TABLE[((bits >> 18) & 0x3f) as usize] as char);
            out.push(TABLE[((bits >> 12) & 0x3f) as usize] as char);
            out.push(if chunk.len() > 1 {
                TABLE[((bits >> 6) & 0x3f) as usize] as char
            } else {
                '='
            });
            out.push(if chunk.len() > 2 {
                TABLE[(bits & 0x3f) as usize] as char
            } else {
                '='
            });
        }
        out
    }

    fn ref_decode(text: &[u8]) -> Option<Vec<u8>> {
        if !text.len().is_multiple_of(4) {
            return None;
        }
        let val = |ch: u8| -> Option<u32> {
            match ch {
                b'A'..=b'Z' => Some(u32::from(ch - b'A')),
                b'a'..=b'z' => Some(u32::from(ch - b'a') + 26),
                b'0'..=b'9' => Some(u32::from(ch - b'0') + 52),
                b'+' => Some(62),
                b'/' => Some(63),
                _ => None,
            }
        };
        let mut out = Vec::with_capacity((text.len() / 4) * 3);
        for (idx, chunk) in text.as_chunks::<4>().0.iter().enumerate() {
            let is_last = (idx + 1) * 4 == text.len();
            let a = val(chunk[0])?;
            let b = val(chunk[1])?;
            if chunk[2] == b'=' {
                if !is_last || chunk[3] != b'=' {
                    return None;
                }
                out.push(((a << 2) | (b >> 4)) as u8);
            } else {
                let c = val(chunk[2])?;
                if chunk[3] == b'=' {
                    if !is_last {
                        return None;
                    }
                    out.push(((a << 2) | (b >> 4)) as u8);
                    out.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
                } else {
                    let d = val(chunk[3])?;
                    out.push(((a << 2) | (b >> 4)) as u8);
                    out.push((((b & 0x0f) << 4) | (c >> 2)) as u8);
                    out.push((((c & 0x03) << 6) | d) as u8);
                }
            }
        }
        Some(out)
    }

    // parity: Base64Oracle.RandomPayloadsAndTextMatchSideBySide
    #[test]
    fn random_payloads_and_text_match_side_by_side() {
        let mut state: u64 = 1704;
        let mut next_u32 = || -> u32 {
            state = state
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (state >> 32) as u32
        };

        for len in 0..=128usize {
            let mut raw = vec![0u8; len];
            for byte in &mut raw {
                *byte = (next_u32() & 0xff) as u8;
            }
            let encoded = encode(&raw);
            assert_eq!(encoded, ref_encode(&raw), "len={len}");
            assert_eq!(decode(encoded.as_bytes()), Some(raw), "len={len}");
        }

        const ALPHABET: &[u8] =
            b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/=-_ \n\x00\x7f\xff";
        for case in 0..5_000 {
            let len = (next_u32() as usize) % 64;
            let mut text = vec![0u8; len];
            for ch in &mut text {
                *ch = ALPHABET[(next_u32() as usize) % ALPHABET.len()];
            }
            assert_eq!(
                decode(&text),
                ref_decode(&text),
                "case={case} text={text:?}"
            );
        }
    }
}
