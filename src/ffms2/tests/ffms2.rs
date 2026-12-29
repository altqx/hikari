#[path = "../../media-protocol/tests/media_fixtures/mod.rs"]
#[allow(dead_code)]
mod media_fixtures;

use hikari_ffms2::checks::{CHECKS, Fixtures};
use std::env;
use std::fs;
use std::path::{Path, PathBuf};

fn repo_webm_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("src/ffms2 sits two levels under repo root")
        .join("tests/fixtures/webm")
}

struct GeneratedFixtures(PathBuf);

impl GeneratedFixtures {
    fn new() -> Self {
        let ffmpeg =
            media_fixtures::ffmpeg_binary().expect("ffmpeg is required for the FFMS2 checks");
        let generated = Self(env::temp_dir().join(format!(
            "hikari-ffms2-check-fixtures-{}",
            std::process::id()
        )));
        let _ = fs::remove_dir_all(&generated.0);
        let scratch = generated.0.join("scratch");
        fs::create_dir_all(&scratch).expect("create fixture temp dir");
        media_fixtures::ebml::write_mkv("subs", &generated.0.join("mkv-subs.mkv"));
        for name in [
            "cfr.mkv",
            "vfr.mkv",
            "audio.mkv",
            "tracks.mkv",
            "mkvextract.mkv",
            "long.mkv",
        ] {
            let path = generated.0.join(name);
            media_fixtures::ffmpeg::generate_ffmpeg_fixture(&ffmpeg, name, &path, &scratch);
        }
        generated
    }
}

impl Drop for GeneratedFixtures {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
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
fn all_ffms2_checks_pass() {
    let provided = env::var_os("HIKARI_MEDIA_FIXTURES").map(PathBuf::from);
    let temporary = provided.is_none().then(GeneratedFixtures::new);
    let generated = temporary.as_ref().map(|t| &t.0).or(provided.as_ref());
    let webm = env::var_os("HIKARI_WEBM_FIXTURES")
        .map(PathBuf::from)
        .unwrap_or_else(repo_webm_dir);
    let fixtures = Fixtures {
        generated: generated.expect("fixtures"),
        webm: &webm,
    };
    for (name, check) in CHECKS {
        check(&fixtures).unwrap_or_else(|e| panic!("FFMS2 check {name} failed: {e}"));
    }
}
