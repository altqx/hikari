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

// parity: PresenterTests::submissionsForAnOldSurfaceAreRejected
#[test]
fn submissions_for_an_old_surface_are_rejected() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let first = presenter.present_and_flush(presentation(1, quadrants(KW, KH), None));
    assert_eq!(first.outcome, PresentOutcome::Accepted);

    let stale: Arc<Mutex<Option<PresentResult>>> = Arc::new(Mutex::new(None));
    let stale_cb = Arc::clone(&stale);
    presenter.present(
        presentation(2, quadrants(KW, KH), None),
        Box::new(move |r| *stale_cb.lock().unwrap() = Some(r)),
    );
    presenter.on_surface_changed();
    presenter.flush_frame();

    let stale = stale.lock().unwrap().take().expect("stale resolved");
    assert_eq!(stale.outcome, PresentOutcome::Error);
    assert_eq!(stale.stage, PresentStage::Submitted);
    assert_eq!(presenter.rejected_submissions(), 1);

    let fresh = presenter.present_and_flush(presentation(3, quadrants(KW, KH), None));
    assert_eq!(fresh.outcome, PresentOutcome::Accepted);
    assert_eq!(presenter.presented_generation(), 3);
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

// parity: PresenterTests::anEmptyOverlayIsNotDrawn
#[test]
fn an_empty_overlay_is_not_drawn() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    let frame = quadrants(KW, KH);
    let r = PixelRect::new(10, 10, 8, 6);
    assert_eq!(
        presenter
            .present_and_flush(with_bounds(
                1,
                Arc::clone(&frame),
                Some(overlay_box(r, KW as i32, KH as i32)),
                Some(r),
            ))
            .outcome,
        PresentOutcome::Accepted
    );
    let uploads = presenter.upload_stats().overlay_uploads;

    assert_eq!(
        presenter
            .present_and_flush(with_bounds(
                2,
                Arc::clone(&frame),
                Some(overlay_box(PixelRect::EMPTY, KW as i32, KH as i32)),
                None,
            ))
            .outcome,
        PresentOutcome::Accepted
    );
    assert_eq!(
        presenter
            .present_and_flush(presentation(3, Arc::clone(&frame), None))
            .outcome,
        PresentOutcome::Accepted
    );
    let mut empty_ov = (*overlay_box(PixelRect::EMPTY, KW as i32, KH as i32)).clone();
    empty_ov.empty = true;
    assert_eq!(
        presenter
            .present_and_flush(presentation(
                4,
                Arc::clone(&frame),
                Some(Arc::new(empty_ov))
            ))
            .outcome,
        PresentOutcome::Accepted
    );
    assert_eq!(presenter.upload_stats().overlay_uploads, uploads);
    assert_eq!(presenter.upload_stats().frame_uploads, 1);

    let grabbed = presenter.output_image().expect("output");
    let expected = cpu_reference(&frame, None).expect("ref");
    assert!(compare_images(grabbed, &expected, 2, 0).within_tolerance);

    assert_eq!(
        presenter
            .present_and_flush(presentation(5, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );
    assert_eq!(presenter.upload_stats().frame_uploads, 2);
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

// parity: PresenterTests::sharedVideoRectPlacesTheFrame
#[test]
fn shared_video_rect_places_the_frame() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());
    assert_eq!(
        presenter
            .present_and_flush(presentation(7, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );
    presenter.set_video_rect(RectF::new(10.0, 4.0, 60.0, 40.0));
    assert_eq!(presenter.frame_rect(), RectF::new(10.0, 4.0, 60.0, 40.0));
    presenter.set_source_rect(RectF::new(0.0, 0.0, 48.0, 32.0));

    let grabbed = presenter.output_image().expect("output");
    let inside = grabbed.pixel_rgb(40, 24);
    let outside = grabbed.pixel_rgb(5, 24);
    assert!(inside[0].abs_diff(200) <= 2 && inside[1].abs_diff(40) <= 2);
    assert_eq!(outside, [0, 0, 0]);

    presenter.set_video_rect(RectF::EMPTY);
    presenter.set_source_rect(RectF::EMPTY);
    assert!(!presenter.frame_rect().is_empty());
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

// parity: PresenterTests::ycbcrFramesFollowZoomAndPlacement
#[test]
fn ycbcr_frames_follow_zoom_and_placement() {
    let (w, h) = (95u32, 63u32);
    let frame = planar(
        PlanarKind::Nv12,
        w,
        h,
        YuvMatrix::for_space(YuvSpace::Bt709, false),
        3,
    );
    let cpu = Arc::new(ycbcr_to_bgra(&frame).expect("cpu convert"));
    let boxed = PixelRect::new(20, 11, 41, 23);
    let overlay = overlay_box(boxed, w as i32, h as i32);

    let placements = [
        (RectF::new(7.0, 5.0, 181.0, 121.0), RectF::EMPTY),
        (
            RectF::new(3.0, 9.0, 150.0, 100.0),
            RectF::new(13.0, 7.0, 50.0, 31.0),
        ),
        (
            RectF::new(11.0, 2.0, 60.0, 41.0),
            RectF::new(1.0, 3.0, 90.0, 59.0),
        ),
    ];

    for caps in [BackendCaps::default(), BackendCaps::software()] {
        let mut presenter = VideoPresenter::new(200, 150, caps);
        for (video, source) in placements {
            presenter.set_video_rect(video);
            presenter.set_source_rect(source);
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
            let reference = presenter.output_image().expect("ref").clone();

            let shown = presenter.present_and_flush(with_bounds(
                2,
                Arc::clone(&frame),
                Some(Arc::clone(&overlay)),
                Some(boxed),
            ));
            assert_eq!(shown.outcome, PresentOutcome::Accepted);
            let grabbed = presenter.output_image().expect("grabbed");
            let cmp = compare_images(grabbed, &reference, 2, 0);
            assert!(cmp.within_tolerance, "{video:?} {source:?}: {cmp:?}");
        }
        presenter.set_video_rect(RectF::EMPTY);
        presenter.set_source_rect(RectF::EMPTY);
    }
}

// parity: PresenterTests::cpuConversionsReuseOneBuffer
#[test]
fn cpu_conversions_reuse_one_buffer() {
    let matrix = YuvMatrix::for_space(YuvSpace::Bt709, false);
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::software());
    assert!(!presenter.converts_ycbcr());
    let before = presenter.upload_stats();
    for i in 0..3u64 {
        let shown = presenter.present_and_flush(presentation(
            10 + i,
            planar(PlanarKind::Nv12, KW, KH, matrix, i + 1),
            None,
        ));
        assert_eq!(shown.outcome, PresentOutcome::Accepted);
    }
    let after = presenter.upload_stats();
    assert_eq!(after.cpu_converted_frames, before.cpu_converted_frames + 3);
    assert!(after.cpu_conversion_buffers <= before.cpu_conversion_buffers + 1);
}

// parity: PresenterTests::aPlanarFrameShownAgainIsNotUploadedAgain
#[test]
fn a_planar_frame_shown_again_is_not_uploaded_again() {
    let a = PixelRect::new(10, 10, 8, 6);
    let b = PixelRect::new(50, 30, 10, 4);

    for caps in [BackendCaps::default(), BackendCaps::software()] {
        let mut presenter = VideoPresenter::new(KW as i32, KH as i32, caps);
        let frame = planar(
            PlanarKind::Nv12,
            KW,
            KH,
            YuvMatrix::for_space(YuvSpace::Bt709, false),
            1,
        );
        let shown = presenter.present_and_flush(with_bounds(
            1,
            Arc::clone(&frame),
            Some(overlay_box(a, KW as i32, KH as i32)),
            Some(a),
        ));
        assert_eq!(shown.outcome, PresentOutcome::Accepted);
        let first = presenter.upload_stats();

        let ov_b = overlay_box(b, KW as i32, KH as i32);
        assert_eq!(
            presenter
                .present_and_flush(with_bounds(
                    2,
                    Arc::clone(&frame),
                    Some(Arc::clone(&ov_b)),
                    Some(b),
                ))
                .outcome,
            PresentOutcome::Accepted
        );
        let second = presenter.upload_stats();
        assert_eq!(second.frame_uploads, first.frame_uploads);
        assert_eq!(second.planar_frame_uploads, first.planar_frame_uploads);
        assert_eq!(second.cpu_converted_frames, first.cpu_converted_frames);
        assert_eq!(second.overlay_uploads, first.overlay_uploads + 1);

        let grabbed = presenter.output_image().expect("output");
        let expected = cpu_reference(&frame, Some(&ov_b)).expect("ref");
        assert!(compare_images(grabbed, &expected, 2, 0).within_tolerance);

        assert_eq!(
            presenter
                .present_and_flush(presentation(3, quadrants(KW, KH), None))
                .outcome,
            PresentOutcome::Accepted
        );
        let bgra = presenter.output_image().expect("bgra");
        let bgra_ref = cpu_reference(&quadrants(KW, KH), None).expect("ref");
        assert!(compare_images(bgra, &bgra_ref, 2, 0).within_tolerance);

        let next = planar(
            PlanarKind::Yuv420p,
            KW,
            KH,
            YuvMatrix::for_space(YuvSpace::Bt601, false),
            9,
        );
        assert_eq!(
            presenter
                .present_and_flush(presentation(4, Arc::clone(&next), None))
                .outcome,
            PresentOutcome::Accepted
        );
        let again = presenter.output_image().expect("again");
        let next_ref = cpu_reference(&next, None).expect("ref");
        assert!(compare_images(again, &next_ref, 2, 0).within_tolerance);
    }
}

// parity: PresenterTests::theGpuPathIsChosenByTheBackend
#[test]
fn the_gpu_path_is_chosen_by_the_backend() {
    let mut gpu = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::gpu(16_384));
    assert_eq!(
        gpu.present_and_flush(presentation(1, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );
    assert!(gpu.converts_ycbcr());

    let mut bgra_only =
        VideoPresenter::new(KW as i32, KH as i32, BackendCaps::gpu_bgra_only(16_384));
    assert_eq!(
        bgra_only
            .present_and_flush(presentation(1, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );
    assert!(!bgra_only.converts_ycbcr());

    let mut sw = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::software());
    assert_eq!(
        sw.present_and_flush(presentation(1, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );
    assert!(!sw.converts_ycbcr());
}

// parity: PresenterTests::aPlaneThatCannotBeMadeFailsThePresent
#[test]
fn a_plane_that_cannot_be_made_fails_the_present() {
    let largest = 256u32;
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::gpu(largest));
    assert_eq!(
        presenter
            .present_and_flush(presentation(1, quadrants(KW, KH), None))
            .outcome,
        PresentOutcome::Accepted
    );
    assert!(presenter.converts_ycbcr());

    let matrix = YuvMatrix::for_space(YuvSpace::Bt709, false);
    let failed = presenter.present_and_flush(presentation(
        2,
        planar(PlanarKind::Nv12, largest + 2, 2, matrix, 1),
        None,
    ));
    assert_eq!(failed.outcome, PresentOutcome::Error);
    assert_eq!(failed.message, "texture upload failed");

    let shown = presenter.present_and_flush(presentation(
        3,
        planar(PlanarKind::Nv12, KW, KH, matrix, 1),
        None,
    ));
    assert_eq!(shown.outcome, PresentOutcome::Accepted);
}

// parity: PresenterTests::invalidInputIsRefusedAtSubmission
#[test]
fn invalid_input_is_refused_at_submission() {
    let mut presenter = VideoPresenter::new(KW as i32, KH as i32, BackendCaps::default());

    let broken = Arc::new(PresenterFrame::from_bgra(
        KW,
        KH,
        KW as usize * 4,
        vec![0; 10],
    ));
    let result = presenter.present_and_flush(presentation(6, broken, None));
    assert_eq!(result.outcome, PresentOutcome::Error);
    assert_eq!(result.stage, PresentStage::Submitted);

    let wrong_overlay = Arc::new(OverlayFrame {
        width: 10,
        height: 10,
        stride: 40,
        pixels: OverlayPixels::from_vec(vec![0; 399]),
        empty: false,
        ..OverlayFrame::default()
    });
    let mismatched =
        presenter.present_and_flush(presentation(6, quadrants(KW, KH), Some(wrong_overlay)));
    assert_eq!(mismatched.outcome, PresentOutcome::Error);
    assert_eq!(mismatched.stage, PresentStage::Submitted);

    let layout = ycbcr_layout(
        KW,
        KH,
        PlanarKind::Nv12,
        YuvMatrix::for_space(YuvSpace::Bt709, false),
    )
    .unwrap();
    let short_len = ycbcr_bytes(&layout).unwrap() - 1;
    let short_planes = Arc::new(PresenterFrame::from_planar(layout, vec![0; short_len]));
    let planes_res = presenter.present_and_flush(presentation(6, short_planes, None));
    assert_eq!(planes_res.outcome, PresentOutcome::Error);
    assert_eq!(planes_res.stage, PresentStage::Submitted);
}
