#![forbid(unsafe_code)]

//! Minisign Ed25519 signature verification (prehashed and legacy) and SHA-256 hex digesting.

use sha2::{Digest, Sha256};

/// Maximum accepted `.minisig` text length in bytes.
pub const MAX_SIGNATURE_BYTES: usize = 64 * 1024;

const UNTRUSTED_PREFIX: &str = "untrusted comment: ";
const TRUSTED_PREFIX: &str = "trusted comment: ";
const HEX_UPPER: &[u8; 16] = b"0123456789ABCDEF";
const HEX_LOWER: &[u8; 16] = b"0123456789abcdef";

/// An Ed25519 minisign public key (`Ed` algorithm, 8-byte key ID, 32-byte key).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PublicKey {
    pub id: [u8; 8],
    pub key: [u8; 32],
}

impl PublicKey {
    /// Parses a whole `.pub` file or a bare base64 public-key line.
    pub fn parse(text: &str) -> Option<Self> {
        parse_public_key(text)
    }

    /// Formats the key ID as 16 upper-case hex digits in minisign display order.
    pub fn id_text(&self) -> String {
        let mut out = String::with_capacity(16);
        for &byte in self.id.iter().rev() {
            out.push(HEX_UPPER[(byte >> 4) as usize] as char);
            out.push(HEX_UPPER[(byte & 0x0f) as usize] as char);
        }
        out
    }

    /// Encodes the base64 line of a `.pub` file.
    pub fn text(&self) -> String {
        let mut bytes = [0u8; 42];
        bytes[0] = b'E';
        bytes[1] = b'd';
        bytes[2..10].copy_from_slice(&self.id);
        bytes[10..42].copy_from_slice(&self.key);
        hikari_base64::encode(&bytes)
    }
}

/// Parses a whole `.pub` file or a bare base64 public-key line.
pub fn parse_public_key(text: &str) -> Option<PublicKey> {
    let line = split_lines(text)
        .into_iter()
        .find(|candidate| !candidate.is_empty() && !candidate.starts_with(UNTRUSTED_PREFIX))?;
    let bytes = hikari_base64::decode(line.as_bytes())?;
    if bytes.len() != 42 || &bytes[0..2] != b"Ed" {
        return None;
    }
    let mut id = [0u8; 8];
    let mut key = [0u8; 32];
    id.copy_from_slice(&bytes[2..10]);
    key.copy_from_slice(&bytes[10..42]);
    Some(PublicKey { id, key })
}

/// Reason a `.minisig` signature was refused.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Refusal {
    Malformed,
    TooLarge,
    UnknownAlgorithm,
    UntrustedKey,
    BadSignature,
}

impl Refusal {
    /// Short diagnostic description for logs and non-localized errors.
    pub const fn as_str(self) -> &'static str {
        refusal_text(self)
    }
}

/// Short diagnostic description for a [`Refusal`].
pub const fn refusal_text(refusal: Refusal) -> &'static str {
    match refusal {
        Refusal::Malformed => "the signature file is malformed",
        Refusal::TooLarge => "the signature file is too large",
        Refusal::UnknownAlgorithm => "the signature uses an unknown algorithm",
        Refusal::UntrustedKey => "the signature is from a key that is not trusted",
        Refusal::BadSignature => "the signature does not match the file",
    }
}

/// Result of verifying a `.minisig` file against a trusted public key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Verified {
    pub key: PublicKey,
    pub trusted_comment: String,
    pub prehashed: bool,
}

/// Verifies a `.minisig` text against `message` using any matching key in `trusted`.
pub fn verify(message: &[u8], signature: &str, trusted: &[PublicKey]) -> Result<Verified, Refusal> {
    if signature.len() > MAX_SIGNATURE_BYTES {
        return Err(Refusal::TooLarge);
    }
    let lines = split_lines(signature);
    if lines.len() < 4
        || !lines[0].starts_with(UNTRUSTED_PREFIX)
        || !lines[2].starts_with(TRUSTED_PREFIX)
    {
        return Err(Refusal::Malformed);
    }
    let body = hikari_base64::decode(lines[1].as_bytes()).ok_or(Refusal::Malformed)?;
    let global = hikari_base64::decode(lines[3].as_bytes()).ok_or(Refusal::Malformed)?;
    if body.len() != 74 || global.len() != 64 {
        return Err(Refusal::Malformed);
    }
    let prehashed = match &body[0..2] {
        b"ED" => true,
        b"Ed" => false,
        _ => return Err(Refusal::UnknownAlgorithm),
    };
    let key = trusted
        .iter()
        .find(|candidate| candidate.id.as_slice() == &body[2..10])
        .copied()
        .ok_or(Refusal::UntrustedKey)?;

    let verifier_key =
        minisign_verify::PublicKey::from_base64(&key.text()).map_err(|_| Refusal::Malformed)?;
    let parsed_sig = minisign_verify::Signature::decode(signature).map_err(map_error)?;
    verifier_key
        .verify(message, &parsed_sig, true)
        .map_err(map_error)?;

    Ok(Verified {
        key,
        trusted_comment: parsed_sig.trusted_comment().to_owned(),
        prehashed,
    })
}

/// Returns the lower-case SHA-256 hex digest of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push(HEX_LOWER[(byte >> 4) as usize] as char);
        out.push(HEX_LOWER[(byte & 0x0f) as usize] as char);
    }
    out
}

fn split_lines(mut text: &str) -> Vec<&str> {
    let mut out = Vec::new();
    while !text.is_empty() {
        let (mut line, rest) = match text.find('\n') {
            Some(end) => (&text[..end], &text[end + 1..]),
            None => (text, ""),
        };
        if let Some(stripped) = line.strip_suffix('\r') {
            line = stripped;
        }
        out.push(line);
        text = rest;
    }
    out
}

fn map_error(error: minisign_verify::Error) -> Refusal {
    match error {
        minisign_verify::Error::InvalidEncoding | minisign_verify::Error::IoError(_) => {
            Refusal::Malformed
        }
        minisign_verify::Error::UnsupportedAlgorithm
        | minisign_verify::Error::UnexpectedAlgorithm
        | minisign_verify::Error::UnsupportedLegacyMode => Refusal::UnknownAlgorithm,
        minisign_verify::Error::UnexpectedKeyId => Refusal::UntrustedKey,
        minisign_verify::Error::InvalidSignature => Refusal::BadSignature,
    }
}
