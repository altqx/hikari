use hikari_minisign::{PublicKey, Refusal, parse_public_key, refusal_text, verify};

/// Filename of the release manifest's minisign signature asset.
pub const MANIFEST_SIGNATURE_ASSET: &str = "hikarisub-update.json.minisig";

/// Shipped base64 public keys trusted to sign official HikariSub releases.
pub const RELEASE_KEYS: &[&str] = &["RWSZidnvIHp8qW7ynpUV8iDc/FH3riGpLuA+tz6zSeqwE3Q9Y+jmY5TH"];

/// Reason a release signature was rejected.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureProblem {
    Missing,
    TooLarge,
    Malformed,
    UnknownAlgorithm,
    UntrustedKey,
    BadSignature,
    OtherRelease,
}

fn problem_of(refusal: Refusal) -> SignatureProblem {
    match refusal {
        Refusal::Malformed => SignatureProblem::Malformed,
        Refusal::TooLarge => SignatureProblem::TooLarge,
        Refusal::UnknownAlgorithm => SignatureProblem::UnknownAlgorithm,
        Refusal::UntrustedKey => SignatureProblem::UntrustedKey,
        Refusal::BadSignature => SignatureProblem::BadSignature,
    }
}

/// Parses and returns all embedded release signing public keys.
pub fn release_keys() -> Vec<PublicKey> {
    RELEASE_KEYS
        .iter()
        .filter_map(|line| parse_public_key(line))
        .collect()
}

/// Formats the required minisign trusted comment (`"hikarisub <tag> <file>"`).
pub fn release_trusted_comment(tag: &str, file: &str) -> String {
    format!("hikarisub {tag} {file}")
}

/// Returns a short diagnostic string describing a [`SignatureProblem`].
pub const fn signature_problem_text(problem: SignatureProblem) -> &'static str {
    match problem {
        SignatureProblem::Missing => "the release has no signature",
        SignatureProblem::OtherRelease => "the signature is for another release or file",
        SignatureProblem::TooLarge => refusal_text(Refusal::TooLarge),
        SignatureProblem::Malformed => refusal_text(Refusal::Malformed),
        SignatureProblem::UnknownAlgorithm => refusal_text(Refusal::UnknownAlgorithm),
        SignatureProblem::UntrustedKey => refusal_text(Refusal::UntrustedKey),
        SignatureProblem::BadSignature => refusal_text(Refusal::BadSignature),
    }
}

/// Verifies `signature` over `bytes` against `trusted` keys and checks the trusted comment matches `(tag, file)`.
pub fn release_signature_problem(
    bytes: &[u8],
    signature: Option<&str>,
    tag: &str,
    file: &str,
    trusted: &[PublicKey],
) -> Option<SignatureProblem> {
    let sig = match signature {
        Some(sig) => sig,
        None => return Some(SignatureProblem::Missing),
    };
    let verified = match verify(bytes, sig, trusted) {
        Ok(v) => v,
        Err(refusal) => return Some(problem_of(refusal)),
    };
    if verified.trusted_comment != release_trusted_comment(tag, file) {
        return Some(SignatureProblem::OtherRelease);
    }
    None
}
