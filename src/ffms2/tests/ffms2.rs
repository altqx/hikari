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

// parity: dependency-load
#[test]
fn dependency_load_verifies_svg_ffms2_libass_fork_and_audio_hosts() {
    use hikari_audio_output::CpalOutput;
    use hikari_ffms2::Ffms2VideoDecoder;
    use hikari_icon_cache::{Rgb, rasterize_svg};
    use hikari_video::frame::{FramePool, VideoDecoder};

    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 16 16"><rect width="16" height="16" fill="#ff0000"/></svg>"##;
    let rgba = rasterize_svg(svg, Rgb::from_u32(0), Rgb::from_u32(0), 16, 16, false)
        .expect("resvg rasterizes SVG");
    let center = (8 * 16 + 8) * 4;
    assert_eq!(&rgba[center..center + 4], &[255, 0, 0, 255]);

    hikari_ffms2::media::init();
    let sample_webm = repo_webm_dir().join("vp8-vorbis.webm");
    let mut decoder = Ffms2VideoDecoder::open(&sample_webm, 1).expect("open WebM with FFMS2");
    let mut pool = FramePool::new(2);
    let frame = decoder
        .decode_frame(0, &mut pool)
        .expect("decode first WebM frame");
    assert!(frame.width > 0 && frame.height > 0);
    pool.recycle_frame(frame);

    let probe = hikari_libass::probe_fork_dependency_load()
        .expect("altqx libass fork extensions must be active");
    assert!(probe.library_version >= 0x0170_5020);
    assert_eq!(probe.atlas_pages, 1);
    assert!(probe.atlas_instances >= 1);

    assert!(
        CpalOutput::default().available(),
        "cpal must report at least one audio host API"
    );
}
