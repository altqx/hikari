use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use hikari_ffms2::Ffms2VideoDecoder;
use hikari_video::frame::{FramePool, VideoDecoder};
use hikari_video::overlay::{FontLease, OverlayFrame, RenderSnapshot};
use hikari_video::presenter::{
    BackendCaps, PresentOutcome, PresentStage, Presentation, PresentationTransform, PresenterFrame,
    VideoPresenter, compare_images, cpu_reference,
};

const KW: u32 = 96;
const KH: u32 = 64;
const TEST_FONT_FAMILY: &str = "ForkTest Sym0020";

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("repo root")
        .to_path_buf()
}

fn quadrants(w: u32, h: u32) -> Arc<PresenterFrame> {
    let stride = w as usize * 4;
    let mut bgra = vec![0u8; stride * h as usize];
    for y in 0..h {
        for x in 0..w {
            let (r, g, b) = if y < h / 2 {
                if x < w / 2 {
                    (200, 40, 40)
                } else {
                    (40, 200, 40)
                }
            } else if x < w / 2 {
                (40, 40, 200)
            } else {
                (220, 220, 220)
            };
            let off = y as usize * stride + x as usize * 4;
            bgra[off] = b;
            bgra[off + 1] = g;
            bgra[off + 2] = r;
            bgra[off + 3] = 255;
        }
    }
    Arc::new(PresenterFrame::from_bgra(w, h, stride, bgra))
}

fn libass_overlay(width: i32, height: i32) -> Arc<OverlayFrame> {
    let font_path = repo_root().join("tests/fixtures/libass-fork/forktest-sym0020.ttf");
    let font_bytes = Arc::new(fs::read(&font_path).expect("read test font"));
    let script = format!(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 96\nPlayResY: 64\n\n\
         [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, \
         OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, \
         Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
         MarginV, Encoding\n\
         Style: D,{TEST_FONT_FAMILY},20,&H4030A0E0,&H000000FF,&H00000000,&H00000000,0,0,0,0,\
         100,100,0,0,1,0,0,7,0,0,0,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:00.00,0:00:05.00,D,,0,0,0,,{{\\pos(10,10)\\p1}}m 0 0 l 50 0 40 30 0 40{{\\p0}}\n"
    )
    .into_bytes();
    let mut renderer = hikari_libass::try_new_renderer().expect("libass vcpkg feature enabled");
    renderer
        .prepare(RenderSnapshot {
            script,
            fonts: vec![FontLease {
                family: TEST_FONT_FAMILY.to_owned(),
                bytes: font_bytes,
            }],
            default_family: TEST_FONT_FAMILY.to_owned(),
            system_fonts: false,
        })
        .expect("prepare libass");
    let frame = renderer
        .render(1_000_000, width, height)
        .expect("render libass overlay");
    assert!(!frame.empty);
    Arc::new(frame)
}

// parity: PresenterTests::frameAndOverlayMatchTheCpuReference
#[test]
fn frame_and_overlay_match_the_cpu_reference() {
    let frame = quadrants(KW, KH);
    let overlay = libass_overlay(KW as i32, KH as i32);

    for caps in [BackendCaps::default(), BackendCaps::software()] {
        let mut presenter = VideoPresenter::new(160, 120, caps);
        presenter.resize(KW as i32, KH as i32);
        let result = presenter.present_and_flush(Presentation {
            generation: 7,
            frame: Some(Arc::clone(&frame)),
            overlay: Some(Arc::clone(&overlay)),
            transform: PresentationTransform::default(),
            overlay_bounds_known: false,
            overlay_bounds: None,
        });
        assert_eq!(result.outcome, PresentOutcome::Accepted);
        assert_eq!(result.stage, PresentStage::Rendered);
        assert_eq!(result.generation, 7);
        assert_eq!(presenter.presented_generation(), 7);

        let grabbed = presenter.output_image().expect("output");
        let expected = cpu_reference(&frame, Some(&overlay)).expect("cpu reference");
        let cmp = compare_images(grabbed, &expected, 2, 0);
        assert!(cmp.within_tolerance, "{caps:?}: {cmp:?}");
    }
}

// parity: PresenterTests::decodedColourFrameWithOverlayMatchesTheCpuReference
#[test]
fn decoded_colour_frame_with_overlay_matches_the_cpu_reference() {
    let media_path = repo_root().join("tests/fixtures/webm/vp9-opus.webm");
    let mut decoder = Ffms2VideoDecoder::open(&media_path, 1).expect("open vp9-opus.webm");
    let mut pool = FramePool::new(4);
    let decoded = decoder.decode_frame(3, &mut pool).expect("decode frame 3");
    let frame =
        Arc::new(PresenterFrame::from_video_frame(&decoded, None).expect("convert decoded frame"));
    let overlay = libass_overlay(frame.width as i32, frame.height as i32);

    for caps in [BackendCaps::default(), BackendCaps::software()] {
        let mut presenter = VideoPresenter::new(frame.width as i32, frame.height as i32, caps);
        let result = presenter.present_and_flush(Presentation {
            generation: 3,
            frame: Some(Arc::clone(&frame)),
            overlay: Some(Arc::clone(&overlay)),
            transform: PresentationTransform::default(),
            overlay_bounds_known: false,
            overlay_bounds: None,
        });
        assert_eq!(result.outcome, PresentOutcome::Accepted);
        assert_eq!(result.stage, PresentStage::Rendered);

        let grabbed = presenter.output_image().expect("output");
        let expected = cpu_reference(&frame, Some(&overlay)).expect("cpu reference");
        let cmp = compare_images(grabbed, &expected, 2, 0);
        assert!(cmp.within_tolerance, "{caps:?}: {cmp:?}");
    }
}
