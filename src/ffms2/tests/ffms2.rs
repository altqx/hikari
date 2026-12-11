use hikari_ffms2::checks::{CHECKS, Fixtures};
use hikari_ffms2::media::Indexer;
use std::env;
use std::path::{Path, PathBuf};

fn repo_webm_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("src/ffms2 sits two levels under repo root")
        .join("tests/fixtures/webm")
}

#[test]
fn missing_file_fails_with_ffms2_error_text() {
    let err = match Indexer::open(b"/nonexistent/hikari-missing.mkv") {
        Ok(_) => panic!("opening a missing file must fail"),
        Err(err) => err,
    };
    assert!(!err.0.is_empty(), "FFMS2 error message should not be empty");
}

#[test]
fn every_webm_fixture_decodes_its_first_frame() {
    let webm = repo_webm_dir();
    let fixtures = Fixtures {
        generated: &webm,
        webm: &webm,
    };
    let (_, check) = CHECKS
        .iter()
        .find(|(name, _)| *name == "EveryWebmFileDecodesItsFirstFrame")
        .expect("webm check exists");
    check(&fixtures).unwrap_or_else(|e| panic!("webm check failed: {e}"));
}

#[test]
fn all_ffms2_checks_pass_when_generated_fixtures_provided() {
    let Some(generated) = env::var_os("HIKARI_MEDIA_FIXTURES").map(PathBuf::from) else {
        return;
    };
    let webm = env::var_os("HIKARI_WEBM_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(repo_webm_dir);
    let fixtures = Fixtures {
        generated: &generated,
        webm: &webm,
    };
    for (name, check) in CHECKS {
        check(&fixtures).unwrap_or_else(|e| panic!("FFMS2 check {name} failed: {e}"));
    }
}
