use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use hikari_minisign::PublicKey;
use hikari_plugin_runtime::package::this_platform;
use ring::signature::{Ed25519KeyPair, KeyPair};

pub fn other_platform() -> &'static str {
    if this_platform() == "linux-x64" {
        "windows-x64"
    } else {
        "linux-x64"
    }
}

pub struct TestSigner {
    pair: Ed25519KeyPair,
    pub public: PublicKey,
}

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

    pub fn sign(&self, message: &[u8], trusted_comment: &str) -> String {
        let sig = self.pair.sign(message);
        let mut body = [0u8; 74];
        body[0] = b'E';
        body[1] = b'd';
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

pub struct TempDir {
    pub path: PathBuf,
}

impl TempDir {
    pub fn new(tag: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(1);
        let id = SEQ.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "hikari-plugin-runtime-{tag}-{}-{id}",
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
