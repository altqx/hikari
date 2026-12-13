use std::sync::{Arc, Mutex};

use hikari_video::frame::{YuvMatrix, YuvSpace};
use hikari_video::overlay::{OverlayFrame, OverlayPixels, PixelRect};
use hikari_video::presenter::{
    BackendCaps, PlanarKind, PresentOutcome, PresentResult, PresentStage, Presentation,
    PresentationTransform, PresenterFrame, PresenterPort, RectF, SizeI, VideoPresenter,
    compare_images, cpu_reference, ycbcr_bytes, ycbcr_layout, ycbcr_to_bgra,
};

const KW: u32 = 96;
const KH: u32 = 64;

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

fn overlay_box(rect: PixelRect, w: i32, h: i32) -> Arc<OverlayFrame> {
    let stride = w as usize * 4;
    let mut pixels = vec![0u8; stride * h as usize];
    if !rect.is_empty() {
        for y in rect.y..(rect.y + rect.height) {
            for x in rect.x..(rect.x + rect.width) {
                let off = y as usize * stride + x as usize * 4;
                pixels[off..off + 4].fill(128);
            }
        }
    }
    Arc::new(OverlayFrame {
        width: w,
        height: h,
        stride,
        pixels: OverlayPixels::from_vec(pixels),
        empty: false,
        ..OverlayFrame::default()
    })
}

fn planar(kind: PlanarKind, w: u32, h: u32, matrix: YuvMatrix, seed: u64) -> Arc<PresenterFrame> {
    let layout = ycbcr_layout(w, h, kind, matrix).expect("valid planar layout");
    let len = ycbcr_bytes(&layout).expect("valid planar byte count");
    let mut data = vec![0u8; len];
    let mut state = seed.wrapping_mul(6364136223846793005).wrapping_add(1);
    for b in &mut data {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        *b = (state >> 24) as u8;
    }
    Arc::new(PresenterFrame::from_planar(layout, data))
}

fn presentation(
    generation: u64,
    frame: Arc<PresenterFrame>,
    overlay: Option<Arc<OverlayFrame>>,
) -> Presentation {
    Presentation {
        generation,
        frame: Some(frame),
        overlay,
        transform: PresentationTransform::default(),
        overlay_bounds_known: false,
        overlay_bounds: None,
    }
}

fn with_bounds(
    generation: u64,
    frame: Arc<PresenterFrame>,
    overlay: Option<Arc<OverlayFrame>>,
    bounds: Option<PixelRect>,
) -> Presentation {
    Presentation {
        generation,
        frame: Some(frame),
        overlay,
        transform: PresentationTransform::default(),
        overlay_bounds_known: true,
        overlay_bounds: bounds,
    }
}

// parity: PresenterTests::newerSubmissionsSupersedeOlderOnes
#[test]
fn newer_submissions_supersede_older_ones() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let first: Arc<Mutex<Option<PresentResult>>> = Arc::new(Mutex::new(None));
    let second: Arc<Mutex<Option<PresentResult>>> = Arc::new(Mutex::new(None));
    let f_cb = Arc::clone(&first);
    let s_cb = Arc::clone(&second);

    presenter.present(
        presentation(1, quadrants(KW, KH), None),
        Box::new(move |r| *f_cb.lock().unwrap() = Some(r)),
    );
    presenter.present(
        presentation(2, quadrants(KW, KH), None),
        Box::new(move |r| *s_cb.lock().unwrap() = Some(r)),
    );
    presenter.flush_frame();

    let first = first.lock().unwrap().take().expect("first resolved");
    let second = second.lock().unwrap().take().expect("second resolved");
    assert_eq!(first.outcome, PresentOutcome::Superseded);
    assert_eq!(first.stage, PresentStage::Submitted);
    assert_eq!(second.outcome, PresentOutcome::Accepted);
    assert_eq!(second.stage, PresentStage::Rendered);
    assert_eq!(presenter.presented_generation(), 2);
}

// parity: PresenterTests::resizingPlacesTheFrameWithoutReuploading
#[test]
fn resizing_places_the_frame_without_reuploading() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let res = presenter.present_and_flush(presentation(4, quadrants(KW, KH), None));
    assert_eq!(res.outcome, PresentOutcome::Accepted);
    let uploads_before = presenter.upload_stats().frame_uploads;

    presenter.resize(192, 96);
    assert_eq!(presenter.frame_rect(), RectF::new(24.0, 0.0, 144.0, 96.0));
    assert_eq!(presenter.upload_stats().frame_uploads, uploads_before);

    let grabbed = presenter.output_image().expect("output image");
    assert_eq!((grabbed.width, grabbed.height), (192, 96));
    assert_eq!(grabbed.pixel_rgb(10, 48), [0, 0, 0]);
    assert_eq!(grabbed.pixel_rgb(181, 48), [0, 0, 0]);
    let top_left = grabbed.pixel_rgb(24 + 36, 24);
    let bottom_right = grabbed.pixel_rgb(24 + 108, 72);
    assert!(top_left[0].abs_diff(200) <= 2 && top_left[1].abs_diff(40) <= 2);
    assert!(bottom_right[0].abs_diff(220) <= 2);
    assert_eq!(presenter.presented_generation(), 4);
}

// parity: PresenterTests::onlyTheChangedOverlayRegionIsUploaded
#[test]
fn only_the_changed_overlay_region_is_uploaded() {
    let a = PixelRect::new(10, 10, 8, 6);
    let b = PixelRect::new(50, 30, 10, 4);

    for (caps, expected_second_region) in [
        (BackendCaps::default(), a.unite(b)),
        (BackendCaps::software(), PixelRect::new(48, 28, 14, 8)),
    ] {
        let mut presenter = VideoPresenter::new(KW as i32, KH as i32, caps);
        let frame = quadrants(KW, KH);
        let r1 = presenter.present_and_flush(with_bounds(
            1,
            Arc::clone(&frame),
            Some(overlay_box(a, KW as i32, KH as i32)),
            Some(a),
        ));
        assert_eq!(r1.outcome, PresentOutcome::Accepted);
        let first = presenter.upload_stats();
        assert_eq!(first.frame_uploads, 1);
        assert_eq!(first.overlay_uploads, 1);

        let ov_b = overlay_box(b, KW as i32, KH as i32);
        let r2 = presenter.present_and_flush(with_bounds(
            2,
            Arc::clone(&frame),
            Some(Arc::clone(&ov_b)),
            Some(b),
        ));
        assert_eq!(r2.outcome, PresentOutcome::Accepted);
        let second = presenter.upload_stats();
        assert_eq!(second.frame_uploads, 1);
        assert_eq!(second.overlay_uploads, 2);
        assert_eq!(second.last_overlay_upload, expected_second_region);

        let grabbed = presenter.output_image().expect("output");
        let expected = cpu_reference(&frame, Some(&ov_b)).expect("ref");
        assert!(compare_images(grabbed, &expected, 2, 0).within_tolerance);

        let ov_a = overlay_box(a, KW as i32, KH as i32);
        let r3 = presenter.present_and_flush(presentation(
            3,
            Arc::clone(&frame),
            Some(Arc::clone(&ov_a)),
        ));
        assert_eq!(r3.outcome, PresentOutcome::Accepted);
        assert_eq!(presenter.upload_stats().overlay_uploads, 3);
        let again = presenter.output_image().expect("output");
        let expected_a = cpu_reference(&frame, Some(&ov_a)).expect("ref");
        assert!(compare_images(again, &expected_a, 2, 0).within_tolerance);
    }
}

// parity: PresenterTests::aTextureThatCannotBeMadeFailsThePresent
#[test]
fn a_texture_that_cannot_be_made_fails_the_present() {
    let largest = 256u32;
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::gpu(largest));
    assert_eq!(
        presenter
            .present_and_flush(presentation(1, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );

    let failed = presenter.present_and_flush(presentation(2, quadrants(largest + 2, 2), None));
    assert_eq!(failed.outcome, PresentOutcome::Error);
    assert_eq!(failed.message, "texture upload failed");
    assert_eq!(presenter.presented_generation(), 1);

    let shown = presenter.present_and_flush(presentation(3, quadrants(KW, KH), None));
    assert_eq!(shown.outcome, PresentOutcome::Accepted);
    assert_eq!(shown.stage, PresentStage::Rendered);
    let grabbed = presenter.output_image().expect("output");
    let expected = cpu_reference(&quadrants(KW, KH), None).expect("ref");
    assert!(compare_images(grabbed, &expected, 2, 0).within_tolerance);
}

// parity: PresenterTests::anOverlayAtScreenSizeIsPlacedOnTheFrame
#[test]
fn an_overlay_at_screen_size_is_placed_on_the_frame() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let top_right = PixelRect::new(KW as i32, 0, KW as i32, KH as i32);
    let overlay = overlay_box(top_right, (KW * 2) as i32, (KH * 2) as i32);

    let check_shows = |p: &VideoPresenter| {
        let grabbed = p.output_image().expect("output");
        let covered = grabbed.pixel_rgb(72, 16);
        let left = grabbed.pixel_rgb(24, 16);
        let below = grabbed.pixel_rgb(72, 48);
        assert!(covered[0].abs_diff(148) <= 3 && covered[1].abs_diff(228) <= 3);
        assert!(left[0].abs_diff(200) <= 2);
        assert!(below[0].abs_diff(220) <= 2);
    };

    assert_eq!(
        presenter
            .present_and_flush(presentation(
                1,
                quadrants(KW, KH),
                Some(Arc::clone(&overlay))
            ))
            .outcome,
        PresentOutcome::Accepted
    );
    check_shows(&presenter);

    assert_eq!(
        presenter
            .present_and_flush(with_bounds(
                2,
                quadrants(KW, KH),
                Some(overlay),
                Some(top_right),
            ))
            .outcome,
        PresentOutcome::Accepted
    );
    check_shows(&presenter);

    assert_eq!(presenter.screen_size(), SizeI::new(KW as i32, KH as i32));
    let changes_before = presenter.screen_size_changes();
    presenter.set_source_rect(RectF::new(0.0, 0.0, KW as f64 / 2.0, KH as f64 / 2.0));
    assert_eq!(presenter.screen_size_changes(), changes_before + 1);
    assert_eq!(
        presenter.screen_size(),
        SizeI::new((KW * 2) as i32, (KH * 2) as i32)
    );
    presenter.set_source_rect(RectF::EMPTY);
    assert_eq!(presenter.screen_size(), SizeI::new(KW as i32, KH as i32));
}

// parity: PresenterTests::anOverlayOfABrokenLayoutIsRefused
#[test]
fn an_overlay_of_a_broken_layout_is_refused() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let mut broken =
        (*overlay_box(PixelRect::new(0, 0, 4, 4), (KW * 2) as i32, (KH * 2) as i32)).clone();
    broken.stride = 4;
    let res =
        presenter.present_and_flush(presentation(1, quadrants(KW, KH), Some(Arc::new(broken))));
    assert_eq!(res.outcome, PresentOutcome::Error);
    assert_eq!(res.message, "overlay layout does not match its buffer");
}

// parity: PresenterTests::pixelAspectWidensTheFrame
#[test]
fn pixel_aspect_widens_the_frame() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let mut p = presentation(5, quadrants(KW, KH), None);
    p.transform = PresentationTransform { pixel_aspect: 2.0 };
    assert_eq!(
        presenter.present_and_flush(p).outcome,
        PresentOutcome::Accepted
    );
    assert_eq!(presenter.frame_rect(), RectF::new(0.0, 16.0, 96.0, 32.0));
}

// parity: PresenterTests::ycbcrFramesShowAsTheirCpuConversion
#[test]
fn ycbcr_frames_show_as_their_cpu_conversion() {
    let kinds = [PlanarKind::Nv12, PlanarKind::Yuv420p, PlanarKind::Yuv422p];
    let sizes = [(96u32, 64u32), (95, 63), (33, 17), (2, 1)];
    let matrices = [
        YuvMatrix::for_space(YuvSpace::Bt709, false),
        YuvMatrix::for_space(YuvSpace::Bt601, true),
        YuvMatrix {
            cy: 298,
            rv: 409,
            gu: -100,
            gv: -208,
            bu: 516,
            y_offset: 16,
            shift: 8,
        },
    ];

    for caps in [BackendCaps::default(), BackendCaps::software()] {
        for kind in kinds {
            for (w, h) in sizes {
                for (mi, matrix) in matrices.iter().copied().enumerate() {
                    let frame = planar(kind, w, h, matrix, u64::from(w * 7 + h) + mi as u64);
                    let cpu = Arc::new(ycbcr_to_bgra(&frame).expect("cpu convert"));
                    let boxed = PixelRect::new(
                        (w / 4) as i32,
                        (h / 3) as i32,
                        (w / 2).max(1) as i32,
                        (h / 3).max(1) as i32,
                    );
                    let overlay = overlay_box(boxed, w as i32, h as i32);

                    let mut presenter = VideoPresenter::new(w as i32, h as i32, caps);
                    assert_eq!(
                        presenter
                            .present_and_flush(with_bounds(
                                1,
                                Arc::clone(&cpu),
                                Some(Arc::clone(&overlay)),
                                Some(boxed),
                            ))
                            .outcome,
                        PresentOutcome::Accepted
                    );
                    let reference = presenter.output_image().expect("ref output").clone();
                    let cpu_ref = cpu_reference(&cpu, Some(&overlay)).expect("cpu ref");
                    assert!(compare_images(&reference, &cpu_ref, 2, 0).within_tolerance);

                    let before = presenter.upload_stats();
                    let result = presenter.present_and_flush(with_bounds(
                        2,
                        Arc::clone(&frame),
                        Some(overlay),
                        Some(boxed),
                    ));
                    assert_eq!(result.outcome, PresentOutcome::Accepted);
                    assert_eq!(result.stage, PresentStage::Rendered);
                    let after = presenter.upload_stats();
                    if presenter.converts_ycbcr() {
                        assert_eq!(after.planar_frame_uploads, before.planar_frame_uploads + 1);
                        assert_eq!(
                            after.last_frame_bytes,
                            ycbcr_bytes(&frame.ycbcr.unwrap()).unwrap()
                        );
                        assert_eq!(after.cpu_converted_frames, before.cpu_converted_frames);
                    } else {
                        assert_eq!(after.cpu_converted_frames, before.cpu_converted_frames + 1);
                        assert_eq!(after.planar_frame_uploads, before.planar_frame_uploads);
                    }
                    let grabbed = presenter.output_image().expect("grabbed");
                    let cmp = compare_images(grabbed, &reference, 2, 0);
                    assert!(cmp.within_tolerance, "{kind:?} {w}x{h} m{mi}: {cmp:?}");
                    assert!(cmp.max_channel_delta <= 1, "{cmp:?}");
                }
            }
        }
    }
}
