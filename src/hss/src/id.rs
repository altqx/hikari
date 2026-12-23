use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashSet;
use std::fmt;

const BASE32_ALPHABET: &[u8; 32] = b"abcdefghijklmnopqrstuvwxyz234567";

/// Error returned when validating or generating an [`HssId`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum IdError {
    InvalidLength(usize),
    InvalidCharacter(char),
    EntropyUnavailable(String),
}

impl fmt::Display for IdError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidLength(len) => write!(f, "invalid id length {len} (expected 8..=16)"),
            Self::InvalidCharacter(ch) => write!(f, "invalid base32 id character {ch:?}"),
            Self::EntropyUnavailable(msg) => write!(f, "OS CSPRNG unavailable: {msg}"),
        }
    }
}

impl std::error::Error for IdError {}

/// Persistent block identifier: 8 to 16 lowercase RFC 4648 base32 characters (`a`–`z`, `2`–`7`).
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct HssId(Box<str>);

impl TryFrom<String> for HssId {
    type Error = IdError;

    fn try_from(raw: String) -> Result<Self, IdError> {
        Self::parse(&raw)
    }
}

impl From<HssId> for String {
    fn from(id: HssId) -> Self {
        id.0.into()
    }
}

impl HssId {
    pub const GENERATED_LEN: usize = 8;
    pub const MIN_LEN: usize = 8;
    pub const MAX_LEN: usize = 16;

    /// Validates a `.hss` identifier according to the version 1 grammar (8..=16 base32 chars).
    pub fn parse(raw: &str) -> Result<Self, IdError> {
        let len = raw.len();
        if !(Self::MIN_LEN..=Self::MAX_LEN).contains(&len) {
            return Err(IdError::InvalidLength(len));
        }
        for ch in raw.chars() {
            if !is_base32_char(ch) {
                return Err(IdError::InvalidCharacter(ch));
            }
        }
        Ok(Self(raw.into()))
    }

    /// Generates a new 8-character base32 identifier using the OS CSPRNG.
    pub fn generate() -> Result<Self, IdError> {
        let mut raw = [0u8; Self::GENERATED_LEN];
        getrandom::fill(&mut raw).map_err(|e| IdError::EntropyUnavailable(e.to_string()))?;
        let mut out = String::with_capacity(Self::GENERATED_LEN);
        for byte in raw {
            out.push(BASE32_ALPHABET[(byte & 0x1f) as usize] as char);
        }
        Ok(Self(out.into_boxed_str()))
    }

    /// An id made from this one that isn't in `taken`, the same on every run.
    pub(crate) fn derived_apart_from(&self, taken: &HashSet<Self>) -> Self {
        (0u32..)
            .map(|attempt| {
                let digest = Sha256::digest(format!("{self}\0{attempt}"));
                Self(
                    digest[..Self::GENERATED_LEN]
                        .iter()
                        .map(|byte| BASE32_ALPHABET[(byte & 0x1f) as usize] as char)
                        .collect::<String>()
                        .into_boxed_str(),
                )
            })
            .find(|id| !taken.contains(id))
            .expect("some id is free")
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<str> for HssId {
    fn as_ref(&self) -> &str {
        self.as_str()
    }
}

impl fmt::Display for HssId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

pub fn is_base32_char(ch: char) -> bool {
    matches!(ch, 'a'..='z' | '2'..='7')
}

/// Derives a deterministic 64-bit seed: first 8 bytes (little-endian) of
/// `SHA-256(block_seed \0 block_id \0 line_id)`. Pass `None` for `once` templates and graph-level seeds.
pub fn derive_line_seed(block_seed: &HssId, block_id: &HssId, line_id: Option<&HssId>) -> u64 {
    let mut hasher = Sha256::new();
    hasher.update(block_seed.as_str().as_bytes());
    hasher.update([0u8]);
    hasher.update(block_id.as_str().as_bytes());
    hasher.update([0u8]);
    if let Some(id) = line_id {
        hasher.update(id.as_str().as_bytes());
    }
    let digest = hasher.finalize();
    u64::from_le_bytes(digest[..8].try_into().expect("sha256 is 32 bytes"))
}

/// Low 53 bits of a derived seed, matching LuaJIT `math.randomseed` precision.
pub const fn lua_seed_53(seed: u64) -> u64 {
    seed & ((1u64 << 53) - 1)
}
