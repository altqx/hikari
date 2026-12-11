#![forbid(unsafe_code)]

use hikari_minisign::{
    MAX_SIGNATURE_BYTES, PublicKey, Refusal, parse_public_key, refusal_text, sha256_hex, verify,
};
use std::fs;
use std::path::PathBuf;

fn fixture_str(name: &str) -> String {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read_to_string(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn fixture_bytes(name: &str) -> Vec<u8> {
    let path = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures")
        .join(name);
    fs::read(&path).unwrap_or_else(|err| panic!("read {}: {err}", path.display()))
}

fn trusted_a() -> Vec<PublicKey> {
    vec![parse_public_key(&fixture_str("a.pub")).expect("a.pub")]
}

// parity: Minisign.APublicKeyReadsFromItsFileOrItsLine
#[test]
fn a_public_key_reads_from_its_file_or_its_line() {
    let key = parse_public_key(&fixture_str("a.pub")).expect("a.pub");
    assert_eq!(key.id_text(), "EFCDAB8967452301");
    assert_eq!(parse_public_key(&key.text()), Some(key));
    assert_eq!(
        key.text(),
        "RWQBI0VniavN7wOhB7/zzhC+HXDdGOdLwJln5NYwm6UNXx3chmQSVTG4"
    );
    assert_eq!(parse_public_key("RWQ"), None);
    assert_eq!(parse_public_key(""), None);
    assert_eq!(parse_public_key("untrusted comment: x\nnot base64!"), None);
}

// parity: Minisign.APrehashedSignatureVerifies
#[test]
fn a_prehashed_signature_verifies() {
    let trusted = trusted_a();
    let result = verify(
        &fixture_bytes("message.txt"),
        &fixture_str("prehashed.minisig"),
        &trusted,
    )
    .expect("prehashed verifies");
    assert!(result.prehashed);
    assert_eq!(
        result.trusted_comment,
        "hikarisub v1.0.0 hikarisub-update.json"
    );
    assert_eq!(result.key, trusted[0]);
}

// parity: Minisign.ALegacySignatureVerifies
#[test]
fn a_legacy_signature_verifies() {
    let trusted = trusted_a();
    let result = verify(
        &fixture_bytes("message.txt"),
        &fixture_str("legacy.minisig"),
        &trusted,
    )
    .expect("legacy verifies");
    assert!(!result.prehashed);
    assert_eq!(
        result.trusted_comment,
        "hikarisub v1.0.0 hikarisub-update.json"
    );
}

// parity: Minisign.ASignatureMinisignMadeVerifies
#[test]
fn a_signature_minisign_made_verifies() {
    let key = parse_public_key(&fixture_str("real.pub")).expect("real.pub");
    assert_eq!(key.id_text(), "9CA70DD5B29BD45D");
    let result = verify(
        &fixture_bytes("message.txt"),
        &fixture_str("real.minisig"),
        &[key],
    )
    .expect("real minisig verifies");
    assert_eq!(result.trusted_comment, "made by minisign 0.12");
}

// parity: Minisign.CarriageReturnsAreAllowed
#[test]
fn carriage_returns_are_allowed() {
    let crlf = fixture_str("prehashed.minisig").replace('\n', "\r\n");
    assert!(verify(&fixture_bytes("message.txt"), &crlf, &trusted_a()).is_ok());
}

// parity: Minisign.AChangedMessageIsRefused
#[test]
fn a_changed_message_is_refused() {
    let mut changed = fixture_bytes("message.txt");
    changed[0] = b'H';
    assert_eq!(
        verify(&changed, &fixture_str("prehashed.minisig"), &trusted_a()),
        Err(Refusal::BadSignature)
    );
    assert_eq!(
        verify(&changed, &fixture_str("legacy.minisig"), &trusted_a()),
        Err(Refusal::BadSignature)
    );
}

// parity: Minisign.AChangedTrustedCommentIsRefused
#[test]
fn a_changed_trusted_comment_is_refused() {
    assert_eq!(
        verify(
            &fixture_bytes("message.txt"),
            &fixture_str("changed-comment.minisig"),
            &trusted_a(),
        ),
        Err(Refusal::BadSignature)
    );
}

// parity: Minisign.AnUntrustedKeyIsRefused
#[test]
fn an_untrusted_key_is_refused() {
    let mut trusted = trusted_a();
    let message = fixture_bytes("message.txt");
    let sig = fixture_str("by-b.minisig");
    assert_eq!(verify(&message, &sig, &trusted), Err(Refusal::UntrustedKey));
    trusted.push(parse_public_key(&fixture_str("b.pub")).expect("b.pub"));
    assert!(verify(&message, &sig, &trusted).is_ok());
}

// parity: Minisign.AWrongKeyIdIsRefused
#[test]
fn a_wrong_key_id_is_refused() {
    assert_eq!(
        verify(
            &fixture_bytes("message.txt"),
            &fixture_str("b-claims-a.minisig"),
            &trusted_a(),
        ),
        Err(Refusal::BadSignature)
    );
}

// parity: Minisign.AnUnknownAlgorithmIsRefused
#[test]
fn an_unknown_algorithm_is_refused() {
    let mut signature = fixture_str("prehashed.minisig");
    let line = signature.find('\n').expect("newline") + 1;
    assert_eq!(&signature[line..line + 3], "RUQ");
    signature.replace_range(line + 1..line + 2, "X");
    assert_eq!(
        verify(&fixture_bytes("message.txt"), &signature, &trusted_a()),
        Err(Refusal::UnknownAlgorithm)
    );
}

// parity: Minisign.AnOversizeSignatureIsRefused
#[test]
fn an_oversize_signature_is_refused() {
    let mut signature = fixture_str("prehashed.minisig");
    signature.extend(std::iter::repeat_n('\n', MAX_SIGNATURE_BYTES));
    assert_eq!(
        verify(&fixture_bytes("message.txt"), &signature, &trusted_a()),
        Err(Refusal::TooLarge)
    );
}

// parity: Minisign.AMissingOrMalformedSignatureIsRefused
#[test]
fn a_missing_or_malformed_signature_is_refused() {
    let message = fixture_bytes("message.txt");
    let trusted = trusted_a();
    assert_eq!(verify(&message, "", &trusted), Err(Refusal::Malformed));
    assert_eq!(
        verify(
            &message,
            "untrusted comment: x\nRUQ\ntrusted comment: y\nAAAA\n",
            &trusted,
        ),
        Err(Refusal::Malformed)
    );
    let no_trusted_comment = fixture_str("prehashed.minisig")
        .replace("trusted comment: hikarisub", "trusted: hikarisub");
    assert_eq!(
        verify(&message, &no_trusted_comment, &trusted),
        Err(Refusal::Malformed)
    );
}

// parity: Minisign.EveryRefusalHasText
#[test]
fn every_refusal_has_text() {
    for refusal in [
        Refusal::Malformed,
        Refusal::TooLarge,
        Refusal::UnknownAlgorithm,
        Refusal::UntrustedKey,
        Refusal::BadSignature,
    ] {
        assert!(!refusal_text(refusal).is_empty());
        assert_eq!(refusal.as_str(), refusal_text(refusal));
    }
}

// parity: Sha256.MatchesSha256sum
#[test]
fn matches_sha256sum() {
    assert_eq!(
        sha256_hex(b""),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );
    assert_eq!(
        sha256_hex(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
}

#[test]
fn real_beta6_release_signatures_verify_with_release_key() {
    let release_key = parse_public_key("RWSZidnvIHp8qW7ynpUV8iDc/FH3riGpLuA+tz6zSeqwE3Q9Y+jmY5TH")
        .expect("release key");
    assert_eq!(release_key.id_text(), "A97C7A20EFD98999");

    let manifest = verify(
        &fixture_bytes("beta6/hikarisub-update.json"),
        &fixture_str("beta6/hikarisub-update.json.minisig"),
        &[release_key],
    )
    .expect("beta.6 update manifest verifies");
    assert!(manifest.prehashed);
    assert_eq!(
        manifest.trusted_comment,
        "hikarisub v0.1.0-beta.6 hikarisub-update.json"
    );

    let sums = verify(
        &fixture_bytes("beta6/SHA256SUMS"),
        &fixture_str("beta6/SHA256SUMS.minisig"),
        &[release_key],
    )
    .expect("beta.6 SHA256SUMS verifies");
    assert!(sums.prehashed);
    assert_eq!(sums.trusted_comment, "hikarisub v0.1.0-beta.6 SHA256SUMS");
}
