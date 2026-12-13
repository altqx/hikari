use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_minisign::PublicKey;
use hikari_plugin_runtime::package::PackageFile;
use ring::signature::{Ed25519KeyPair, KeyPair};

#[allow(dead_code)]
pub struct TestSigner {
    pair: Ed25519KeyPair,
    pub public: PublicKey,
}

#[allow(dead_code)]
impl TestSigner {
    pub fn numbered(n: u8) -> Self {
        let mut seed = [0u8; 32];
        for (i, b) in seed.iter_mut().enumerate() {
            *b = n.wrapping_mul(31).wrapping_add(i as u8);
        }
        let id = [n, n.wrapping_add(1), 0xA1, 0xB2, 0xC3, 0xD4, 0xE5, 0xF6];
        let pair = Ed25519KeyPair::from_seed_unchecked(&seed).expect("valid Ed25519 seed");
        let mut key = [0u8; 32];
        key.copy_from_slice(pair.public_key().as_ref());
        Self {
            pair,
            public: PublicKey { id, key },
        }
    }

    pub fn public_key_line(&self) -> String {
        self.public.text()
    }

    pub fn sign(&self, message: &[u8], trusted_comment: &str) -> String {
        let digest = blake2b_512(message);
        let sig = self.pair.sign(&digest);
        let mut body = [0u8; 74];
        body[0] = b'E';
        body[1] = b'D';
        body[2..10].copy_from_slice(&self.public.id);
        body[10..74].copy_from_slice(sig.as_ref());

        let mut covered = Vec::with_capacity(64 + trusted_comment.len());
        covered.extend_from_slice(sig.as_ref());
        covered.extend_from_slice(trusted_comment.as_bytes());
        let global = self.pair.sign(&covered);

        format!(
            "untrusted comment: signature from test key\n{}\ntrusted comment: {}\n{}\n",
            hikari_base64::encode(&body),
            trusted_comment,
            hikari_base64::encode(global.as_ref()),
        )
    }
}

#[allow(dead_code)]
pub fn pf(path: &str, data: &[u8]) -> PackageFile {
    PackageFile {
        path: path.to_owned(),
        data: data.to_vec(),
    }
}

#[allow(dead_code)]
pub struct TempDir {
    pub path: PathBuf,
}

#[allow(dead_code)]
impl TempDir {
    pub fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-plugins-ui-{tag}-{}-{id}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).expect("create temp dir");
        Self { path }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

const BLAKE2B_IV: [u64; 8] = [
    0x6a09e667f3bcc908,
    0xbb67ae8584caa73b,
    0x3c6ef372fe94f82b,
    0xa54ff53a5f1d36f1,
    0x510e527fade682d1,
    0x9b05688c2b3e6c1f,
    0x1f83d9abfb41bd6b,
    0x5be0cd19137e2179,
];

const BLAKE2B_SIGMA: [[usize; 16]; 12] = [
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
    [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
    [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
    [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
    [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
    [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
    [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
    [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
    [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
    [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
];

fn blake2b_compress(h: &mut [u64; 8], block: &[u8; 128], t: u128, last: bool) {
    let mut m = [0u64; 16];
    for i in 0..16 {
        m[i] = u64::from_le_bytes(block[i * 8..(i + 1) * 8].try_into().unwrap());
    }
    let mut v = [0u64; 16];
    v[..8].copy_from_slice(h);
    v[8..].copy_from_slice(&BLAKE2B_IV);
    v[12] ^= t as u64;
    v[13] ^= (t >> 64) as u64;
    if last {
        v[14] = !v[14];
    }

    #[inline]
    fn g(v: &mut [u64; 16], a: usize, b: usize, c: usize, d: usize, x: u64, y: u64) {
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(x);
        v[d] = (v[d] ^ v[a]).rotate_right(32);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(24);
        v[a] = v[a].wrapping_add(v[b]).wrapping_add(y);
        v[d] = (v[d] ^ v[a]).rotate_right(16);
        v[c] = v[c].wrapping_add(v[d]);
        v[b] = (v[b] ^ v[c]).rotate_right(63);
    }

    for s in &BLAKE2B_SIGMA {
        g(&mut v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
        g(&mut v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
        g(&mut v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
        g(&mut v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
        g(&mut v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
        g(&mut v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
        g(&mut v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
        g(&mut v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
    }

    for i in 0..8 {
        h[i] ^= v[i] ^ v[i + 8];
    }
}

#[allow(dead_code)]
fn blake2b_512(input: &[u8]) -> [u8; 64] {
    let mut h = BLAKE2B_IV;
    h[0] ^= 0x0101_0040;
    let mut offset = 0usize;
    let mut t = 0u128;
    while input.len().saturating_sub(offset) > 128 {
        let block: &[u8; 128] = input[offset..offset + 128].try_into().unwrap();
        t += 128;
        blake2b_compress(&mut h, block, t, false);
        offset += 128;
    }
    let mut last_block = [0u8; 128];
    let rem = &input[offset..];
    last_block[..rem.len()].copy_from_slice(rem);
    t += rem.len() as u128;
    blake2b_compress(&mut h, &last_block, t, true);

    let mut out = [0u8; 64];
    for (i, word) in h.iter().enumerate() {
        out[i * 8..(i + 1) * 8].copy_from_slice(&word.to_le_bytes());
    }
    out
}
