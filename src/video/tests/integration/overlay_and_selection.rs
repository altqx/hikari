#![forbid(unsafe_code)]

use hikari_video::overlay::{
    DrawnBoxes, OverlayBuffers, OverlayFrame, OverlayPixels, OverlaySize, PixelRect, ScreenView,
    overlay_bounds, overlay_size_for,
};
use hikari_video::selection::{is_vsfilter_mod, ordered_providers, resolve_provider};
use std::sync::Arc;

// parity: OverlaySize.FollowsTheScreenUpToEightK
#[test]
fn overlay_size_follows_the_screen_up_to_eight_k() {
    assert_eq!(
        overlay_size_for(1920, 1080, None),
        OverlaySize {
            width: 1920,
            height: 1080,
            video_width: 1920,
            video_height: 1080,
            window: PixelRect::EMPTY,
        }
    );
    assert!(!overlay_size_for(1920, 1080, None).scaled());
    assert_eq!(
        overlay_size_for(
            1920,
            1080,
            Some(ScreenView {
                width: 3840,
                height: 2160,
                visible: PixelRect::EMPTY,
            }),
        ),
        OverlaySize {
            width: 3840,
            height: 2160,
            video_width: 1920,
            video_height: 1080,
            window: PixelRect::EMPTY,
        }
    );
    assert!(
        overlay_size_for(
            1920,
            1080,
            Some(ScreenView {
                width: 3840,
                height: 2160,
                visible: PixelRect::EMPTY,
            }),
        )
        .scaled()
    );
    assert!(
        !overlay_size_for(
            1920,
            1080,
            Some(ScreenView {
                width: 1920,
                height: 1080,
                visible: PixelRect::EMPTY,
            }),
        )
        .scaled()
    );
    assert_eq!(
        overlay_size_for(
            1920,
            1080,
            Some(ScreenView {
                width: 15_360,
                height: 8640,
                visible: PixelRect::EMPTY,
            }),
        ),
        OverlaySize {
            width: 7680,
            height: 4320,
            video_width: 1920,
            video_height: 1080,
            window: PixelRect::EMPTY,
        }
    );
    assert_eq!(
        overlay_size_for(
            640,
            480,
            Some(ScreenView {
                width: 10_000,
                height: 1000,
                visible: PixelRect::EMPTY,
            }),
        ),
        OverlaySize {
            width: 7680,
            height: 768,
            video_width: 640,
            video_height: 480,
            window: PixelRect::EMPTY,
        }
    );
    assert_eq!(
        overlay_size_for(
            640,
            480,
            Some(ScreenView {
                width: 0,
                height: 0,
                visible: PixelRect::EMPTY,
            }),
        ),
        OverlaySize {
            width: 640,
            height: 480,
            video_width: 640,
            video_height: 480,
            window: PixelRect::EMPTY,
        }
    );
}

// parity: OverlayBounds.CoverTheVisiblePixels
#[test]
fn overlay_bounds_cover_the_visible_pixels() {
    let mut pixels = vec![0u8; 160];
    let mut o = OverlayFrame {
        width: 9,
        height: 4,
        stride: 40,
        pixels: OverlayPixels::from_vec(pixels.clone()),
        empty: false,
        ..OverlayFrame::default()
    };
    assert_eq!(overlay_bounds(&o), None);

    let set_alpha = |buf: &mut [u8], frame: &mut OverlayFrame, x: usize, y: usize| {
        buf[y * frame.stride + x * 4 + 3] = 1;
        frame.pixels = OverlayPixels::from_vec(buf.to_vec());
    };
    set_alpha(&mut pixels, &mut o, 3, 1);
    assert_eq!(overlay_bounds(&o), Some(PixelRect::new(3, 1, 1, 1)));
    set_alpha(&mut pixels, &mut o, 8, 2);
    set_alpha(&mut pixels, &mut o, 0, 3);
    assert_eq!(overlay_bounds(&o), Some(PixelRect::new(0, 1, 9, 3)));
    pixels[38] = 9;
    o.pixels = OverlayPixels::from_vec(pixels);
    assert_eq!(overlay_bounds(&o), Some(PixelRect::new(0, 1, 9, 3)));
    o.empty = true;
    assert_eq!(overlay_bounds(&o), None);
}

// parity: OverlayBlend.DrawnBoxesMergeOverlapsAndClearOnlyThem
#[test]
fn drawn_boxes_merge_overlaps_and_clear_only_them() {
    let mut boxes = DrawnBoxes::default();
    boxes.add(PixelRect::new(10, 10, 20, 10));
    boxes.add(PixelRect::new(12, 11, 20, 10));
    boxes.add(PixelRect::new(0, 0, 0, 5));
    boxes.add(PixelRect::new(60, 30, 4, 4));
    assert_eq!(
        boxes.boxes(),
        &[PixelRect::new(10, 10, 22, 11), PixelRect::new(60, 30, 4, 4)]
    );

    let (w, h) = (80usize, 40usize);
    let stride = w * 4;
    let mut pixels = vec![0x5Au8; stride * h];
    boxes.zero(&mut pixels, stride);
    for y in 0..h {
        for x in 0..w {
            let in_first = (10..32).contains(&x) && (10..21).contains(&y);
            let in_second = (60..64).contains(&x) && (30..34).contains(&y);
            let want = if in_first || in_second { 0u8 } else { 0x5Au8 };
            let off = y * stride + x * 4;
            assert_eq!(&pixels[off..off + 4], &[want; 4], "at ({x}, {y})");
        }
    }
}

// parity: OverlayBlend.BuffersAreReusedOnlyWhenNobodyHoldsThem
#[test]
fn buffers_are_reused_only_when_nobody_holds_them() {
    let mut buffers = OverlayBuffers::default();
    assert!(buffers.set_size(4, 3));
    assert!(!buffers.set_size(4, 3));

    let (first_ptr, held_first) = {
        let first = buffers.acquire();
        first.pixels_mut().fill(9);
        first.drawn.add(PixelRect::new(0, 0, 4, 3));
        let ptr = first.bytes.as_ptr();
        (ptr, OverlayPixels::from_arc(Arc::clone(&first.bytes)))
    };

    let second_ptr = {
        let second = buffers.acquire();
        let ptr = second.bytes.as_ptr();
        assert_ne!(ptr, first_ptr);
        assert!(second.bytes.iter().all(|&b| b == 0));
        ptr
    };
    assert_eq!(buffers.count(), 2);
    assert_eq!(buffers.shown().expect("shown").bytes.as_ptr(), second_ptr);

    drop(held_first);
    {
        let third = buffers.acquire();
        assert_eq!(third.bytes.as_ptr(), first_ptr);
        assert!(third.bytes.iter().all(|&b| b == 0));
    }
    assert_eq!(buffers.shown().expect("shown").bytes.as_ptr(), first_ptr);

    let mut holders = Vec::new();
    for _ in 0..6 {
        holders.push(OverlayPixels::from_arc(Arc::clone(
            &buffers.acquire().bytes,
        )));
    }
    assert_eq!(buffers.count(), 4);
    for i in 0..holders.len() {
        for j in (i + 1)..holders.len() {
            assert!(!holders[i].same_buffer(&holders[j]));
        }
    }
    assert!(buffers.set_size(2, 2));
    assert_eq!(buffers.count(), 0);
    assert_eq!(buffers.acquire().bytes.len(), 16);
}

// parity: OverlayBlend.PixelsAreSharedAndCompareByContent
#[test]
fn pixels_are_shared_and_compare_by_content() {
    let a = OverlayPixels::from_vec(vec![1, 2, 3, 4]);
    let b = a.clone();
    assert!(a.same_buffer(&b));
    let c = OverlayPixels::from_vec(vec![1, 2, 3, 4]);
    assert_eq!(a, c);
    assert!(!a.same_buffer(&c));
    let mut d = a.clone();
    d.resize(6);
    assert_eq!(d.len(), 6);
    assert_eq!(d.as_slice()[3], 4);
    assert_eq!(d.as_slice()[5], 0);
    assert_eq!(a.len(), 4);
    d.assign(2, 7);
    assert_eq!(d, OverlayPixels::from_vec(vec![7, 7]));
    assert!(OverlayPixels::default().is_empty());
    assert!(!OverlayPixels::default().same_buffer(&OverlayPixels::default()));
}

// parity: RendererSelection.VsfilterModIsListedLastAndNeverTheDefault
#[test]
fn vsfilter_mod_is_listed_last_and_never_the_default() {
    assert_eq!(
        ordered_providers(&["vsfiltermod_textsub"]),
        vec!["libass", "vsfiltermod_textsub"]
    );
    assert_eq!(
        ordered_providers(&["other_textsub", "vsfiltermod_textsub"]),
        vec!["libass", "other_textsub", "vsfiltermod_textsub"]
    );
    assert_eq!(
        ordered_providers(&["vsfiltermod_textsub", "other_textsub"]),
        vec!["libass", "other_textsub", "vsfiltermod_textsub"]
    );
    assert_eq!(ordered_providers(&[]), vec!["libass"]);
    assert!(is_vsfilter_mod("vsfiltermod_textsub"));
    assert!(!is_vsfilter_mod("other_textsub"));

    let package = vec!["libass".to_owned(), "vsfiltermod_textsub".to_owned()];
    assert_eq!(resolve_provider("", &package), "libass");
    assert_eq!(resolve_provider("libass", &package), "libass");
    assert_eq!(
        resolve_provider("vsfiltermod_textsub", &package),
        "vsfiltermod_textsub"
    );
    assert_eq!(resolve_provider("VSFILTERMOD_TEXTSUB", &package), "libass");
    assert_eq!(resolve_provider("removed_textsub", &package), "libass");
    assert_eq!(resolve_provider("xy-vsfilter_textsub", &package), "libass");

    let only_libass = vec!["libass".to_owned()];
    assert_eq!(
        resolve_provider("xy-vsfilter_textsub", &only_libass),
        "libass"
    );
    assert_eq!(
        resolve_provider("vsfiltermod_textsub", &only_libass),
        "libass"
    );
}
