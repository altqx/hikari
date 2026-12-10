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

/// Encodes `bytes` with the standard RFC 4648 alphabet and `=` padding.
pub fn encode(bytes: &[u8]) -> String {
    let mut out = Vec::with_capacity(bytes.len().div_ceil(3) * 4);
    let (chunks, remainder) = bytes.as_chunks::<3>();
    for &[a, b, c] in chunks {
        let v = ((a as u32) << 16) | ((b as u32) << 8) | (c as u32);
        out.extend_from_slice(&[
            ALPHABET[((v >> 18) & 63) as usize],
            ALPHABET[((v >> 12) & 63) as usize],
            ALPHABET[((v >> 6) & 63) as usize],
            ALPHABET[(v & 63) as usize],
        ]);
    }
    match remainder {
        [a] => {
            let v = (*a as u32) << 16;
            out.extend_from_slice(&[
                ALPHABET[((v >> 18) & 63) as usize],
                ALPHABET[((v >> 12) & 63) as usize],
                b'=',
                b'=',
            ]);
        }
        [a, b] => {
            let v = ((*a as u32) << 16) | ((*b as u32) << 8);
            out.extend_from_slice(&[
                ALPHABET[((v >> 18) & 63) as usize],
                ALPHABET[((v >> 12) & 63) as usize],
                ALPHABET[((v >> 6) & 63) as usize],
                b'=',
            ]);
        }
        _ => {}
    }
    String::from_utf8(out).expect("base64 alphabet is ASCII")
}

/// Decodes standard padded base64; returns `None` when `text` is not valid base64.
pub fn decode(text: &[u8]) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(4) {
        return None;
    }
    if text.is_empty() {
        return Some(Vec::new());
    }
    let mut out = Vec::with_capacity((text.len() / 4) * 3);
    let (head, last) = text.split_at(text.len() - 4);
    for &[c0, c1, c2, c3] in head.as_chunks::<4>().0 {
        let d0 = DECODE[c0 as usize];
        let d1 = DECODE[c1 as usize];
        let d2 = DECODE[c2 as usize];
        let d3 = DECODE[c3 as usize];
        if (d0 | d1 | d2 | d3) < 0 {
            return None;
        }
        let v = ((d0 as u32) << 18) | ((d1 as u32) << 12) | ((d2 as u32) << 6) | (d3 as u32);
        out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]);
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
        0 => out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8, v as u8]),
        1 => out.extend_from_slice(&[(v >> 16) as u8, (v >> 8) as u8]),
        2 => out.push((v >> 16) as u8),
        _ => unreachable!(),
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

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
        ] {
            assert_eq!(encode(raw), enc);
            assert_eq!(decode(enc.as_bytes()).as_deref(), Some(raw));
        }
    }

    #[test]
    fn matches_legacy_padding_and_invalid_rules() {
        assert_eq!(decode(b"AB==").as_deref(), Some(&[0u8][..]));
        assert_eq!(decode(b"===="), None);
        assert_eq!(decode(b"A==="), None);
        assert_eq!(decode(b"AA=A"), None);
        assert_eq!(decode(b"AA==AAAA"), None);
        assert_eq!(decode(b"ABC"), None);
        assert_eq!(decode(b"AB-_"), None);
    }

    #[test]
    fn round_trips_all_byte_values() {
        let all: Vec<u8> = (0u8..=255u8).collect();
        let encoded = encode(&all);
        assert_eq!(decode(encoded.as_bytes()), Some(all));
    }
}
