#![forbid(unsafe_code)]

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";

const ENC_PAIR: [u16; 4096] = {
    let mut table = [0u16; 4096];
    let mut i = 0;
    while i < 4096 {
        table[i] = u16::from_ne_bytes([ALPHABET[i >> 6], ALPHABET[i & 63]]);
        i += 1;
    }
    table
};

const INVALID: u32 = 0x8000_0000;

const fn make_decode_table(shift: u32) -> [u32; 256] {
    let mut table = [INVALID; 256];
    let mut i = 0;
    while i < 64 {
        table[ALPHABET[i] as usize] = (i as u32) << shift;
        i += 1;
    }
    table
}

const DEC0: [u32; 256] = make_decode_table(18);
const DEC1: [u32; 256] = make_decode_table(12);
const DEC2: [u32; 256] = make_decode_table(6);
const DEC3: [u32; 256] = make_decode_table(0);

/// Encoded byte length for `input_len` input bytes.
pub const fn encoded_len(input_len: usize) -> usize {
    input_len.div_ceil(3) * 4
}

/// Upper bound on decoded bytes for `input_len` base64 bytes.
pub const fn max_decoded_len(input_len: usize) -> usize {
    (input_len / 4) * 3
}

#[inline(always)]
fn encode_quad_u32(v: u32) -> u32 {
    let hi = ENC_PAIR[((v >> 12) & 0xfff) as usize] as u32;
    let lo = ENC_PAIR[(v & 0xfff) as usize] as u32;
    #[cfg(target_endian = "little")]
    {
        hi | (lo << 16)
    }
    #[cfg(target_endian = "big")]
    {
        (hi << 16) | lo
    }
}

#[inline(always)]
fn encode_oct_u64(g: u64) -> u64 {
    let p0 = ENC_PAIR[((g >> 36) & 0xfff) as usize] as u64;
    let p1 = ENC_PAIR[((g >> 24) & 0xfff) as usize] as u64;
    let p2 = ENC_PAIR[((g >> 12) & 0xfff) as usize] as u64;
    let p3 = ENC_PAIR[(g & 0xfff) as usize] as u64;
    #[cfg(target_endian = "little")]
    {
        p0 | (p1 << 16) | (p2 << 32) | (p3 << 48)
    }
    #[cfg(target_endian = "big")]
    {
        (p0 << 48) | (p1 << 32) | (p2 << 16) | p3
    }
}

/// Encodes `bytes` into `out` (which must hold at least `encoded_len(bytes.len())` bytes).
pub fn encode_into(bytes: &[u8], out: &mut [u8]) -> usize {
    let needed = encoded_len(bytes.len());
    assert!(out.len() >= needed);
    let (in_blocks, in_rest) = bytes.as_chunks::<24>();
    let (out_head, out_rest) = out[..needed].split_at_mut(in_blocks.len() * 32);
    let out_blocks = out_head.as_chunks_mut::<32>().0;
    for (src, dst) in in_blocks.iter().zip(out_blocks.iter_mut()) {
        let a = u64::from_be_bytes([
            src[0], src[1], src[2], src[3], src[4], src[5], src[6], src[7],
        ]);
        let b = u64::from_be_bytes([
            src[8], src[9], src[10], src[11], src[12], src[13], src[14], src[15],
        ]);
        let c = u64::from_be_bytes([
            src[16], src[17], src[18], src[19], src[20], src[21], src[22], src[23],
        ]);
        let o0 = encode_oct_u64(a >> 16);
        let o1 = encode_oct_u64(((a & 0xffff) << 32) | (b >> 32));
        let o2 = encode_oct_u64(((b & 0xffff_ffff) << 16) | (c >> 48));
        let o3 = encode_oct_u64(c & 0xffff_ffff_ffff);
        dst[0..8].copy_from_slice(&o0.to_ne_bytes());
        dst[8..16].copy_from_slice(&o1.to_ne_bytes());
        dst[16..24].copy_from_slice(&o2.to_ne_bytes());
        dst[24..32].copy_from_slice(&o3.to_ne_bytes());
    }
    let (in_chunks, remainder) = in_rest.as_chunks::<3>();
    let (out_chunks, _) = out_rest.as_chunks_mut::<4>();
    for (&[a, b, c], dst) in in_chunks.iter().zip(out_chunks.iter_mut()) {
        let v = ((a as u32) << 16) | ((b as u32) << 8) | (c as u32);
        *dst = encode_quad_u32(v).to_ne_bytes();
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

fn decode_full_blocks(head: &[u8], out: &mut [u8]) -> Option<usize> {
    let head_out_len = (head.len() / 4) * 3;
    let (in_blocks, in_rest) = head.as_chunks::<16>();
    let (out_head, out_rest) = out[..head_out_len].split_at_mut(in_blocks.len() * 12);
    let out_blocks = out_head.as_chunks_mut::<12>().0;
    for (src, dst) in in_blocks.iter().zip(out_blocks.iter_mut()) {
        let v0 = DEC0[src[0] as usize]
            | DEC1[src[1] as usize]
            | DEC2[src[2] as usize]
            | DEC3[src[3] as usize];
        let v1 = DEC0[src[4] as usize]
            | DEC1[src[5] as usize]
            | DEC2[src[6] as usize]
            | DEC3[src[7] as usize];
        let v2 = DEC0[src[8] as usize]
            | DEC1[src[9] as usize]
            | DEC2[src[10] as usize]
            | DEC3[src[11] as usize];
        let v3 = DEC0[src[12] as usize]
            | DEC1[src[13] as usize]
            | DEC2[src[14] as usize]
            | DEC3[src[15] as usize];
        if ((v0 | v1 | v2 | v3) & INVALID) != 0 {
            return None;
        }
        let lo = ((v0 as u64) << 40) | ((v1 as u64) << 16) | ((v2 as u64) >> 8);
        let hi = (v2 << 24) | v3;
        dst[0..8].copy_from_slice(&lo.to_be_bytes());
        dst[8..12].copy_from_slice(&hi.to_be_bytes());
    }
    let head_in = in_rest.as_chunks::<4>().0;
    let head_out_chunks = out_rest.as_chunks_mut::<3>().0;
    for (&[c0, c1, c2, c3], dst) in head_in.iter().zip(head_out_chunks.iter_mut()) {
        let v = DEC0[c0 as usize] | DEC1[c1 as usize] | DEC2[c2 as usize] | DEC3[c3 as usize];
        if (v & INVALID) != 0 {
            return None;
        }
        dst[0] = (v >> 16) as u8;
        dst[1] = (v >> 8) as u8;
        dst[2] = v as u8;
    }
    Some(head_out_len)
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
    let head_out_len = (head.len() / 4) * 3;
    let (head_out, last_out) = out[..max_out].split_at_mut(head_out_len);
    decode_full_blocks(head, head_out)?;
    let pad = usize::from(last[3] == b'=') + usize::from(last[2] == b'=' && last[3] == b'=');
    let d0 = DEC0[last[0] as usize];
    let d1 = DEC1[last[1] as usize];
    let d2 = if pad == 2 { 0 } else { DEC2[last[2] as usize] };
    let d3 = if pad >= 1 { 0 } else { DEC3[last[3] as usize] };
    let v = d0 | d1 | d2 | d3;
    if (v & INVALID) != 0 {
        return None;
    }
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
