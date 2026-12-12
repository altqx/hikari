use hikari_libass::blend::{
    BlendPath, SliceBitmap, blend_ass_bitmap, blend_ass_bitmap_with_path, blend_path,
    blend_path_available, clear_and_blend_slices, composite_overlay, premultiply_straight_alpha,
};
use hikari_video::overlay::{
    DrawnBoxes, OverlayFrame, OverlayPixels, PixelOrder, PixelRect, blend_ass_bitmap_plain,
    composite_overlay_plain, premultiply_straight_alpha_plain,
};

struct XorShift64(u64);

impl XorShift64 {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn byte(&mut self) -> u8 {
        (self.next() & 0xff) as u8
    }

    fn u32(&mut self) -> u32 {
        (self.next() & 0xffff_ffff) as u32
    }
}

fn available_paths() -> Vec<BlendPath> {
    [BlendPath::Plain, BlendPath::Sse2, BlendPath::Avx2]
        .into_iter()
        .filter(|&p| blend_path_available(p))
        .collect()
}

// parity: OverlayBlend.ThePathIsOneThisMachineHas
#[test]
fn the_path_is_one_this_machine_has() {
    assert!(blend_path_available(blend_path()));
    assert!(blend_path_available(BlendPath::Plain));
    #[cfg(target_arch = "x86_64")]
    assert_ne!(blend_path(), BlendPath::Plain);
}

// parity: OverlayBlend.EveryCoverageAndOpacityMatchesThePlainPath
#[test]
fn every_coverage_and_opacity_matches_the_plain_path() {
    const W: usize = 256;
    let cover: Vec<u8> = (0..W).map(|i| i as u8).collect();
    for order in [PixelOrder::Bgra, PixelOrder::Rgba] {
        for path in available_paths() {
            for transparency in 0u32..256 {
                for under in [0u32, 1, 77, 128, 254, 255] {
                    let color = (0x30A0_E000u32 ^ (under << 16)) | transparency;
                    let mut plain: Vec<u8> = (0..W * 4)
                        .map(|i| ((under + (i as u32) * 37) & 0xff) as u8)
                        .collect();
                    let mut ours = plain.clone();
                    blend_ass_bitmap_with_path(
                        BlendPath::Plain,
                        &mut plain,
                        W * 4,
                        &cover,
                        W,
                        W,
                        1,
                        color,
                        order,
                    );
                    blend_ass_bitmap_with_path(
                        path,
                        &mut ours,
                        W * 4,
                        &cover,
                        W,
                        W,
                        1,
                        color,
                        order,
                    );
                    assert_eq!(
                        ours,
                        plain,
                        "{} {order:?} transparency={transparency} under={under}",
                        path.name()
                    );
                }
            }
        }
    }
}

// parity: OverlayBlend.SampleBitmapsMatchThePlainPath
#[test]
fn sample_bitmaps_match_the_plain_path() {
    let mut rng = XorShift64(2026_1013);
    const FRAME_W: usize = 97;
    const FRAME_H: usize = 41;
    const PITCH: usize = FRAME_W * 4 + 12;
    for order in [PixelOrder::Bgra, PixelOrder::Rgba] {
        for path in available_paths() {
            let mut plain = vec![0u8; PITCH * FRAME_H];
            let mut ours = plain.clone();
            for n in 0..400 {
                let w = 1 + (rng.next() as usize % 70);
                let h = 1 + (rng.next() as usize % 12);
                let x = rng.next() as usize % (FRAME_W - w + 1);
                let y = rng.next() as usize % (FRAME_H - h + 1);
                let stride = w + (rng.next() as usize % 16);
                let kind = rng.next() % 4;
                let mut bitmap = vec![0u8; stride * h];
                for b in &mut bitmap {
                    *b = match kind {
                        0 => rng.byte(),
                        1 => {
                            if !rng.next().is_multiple_of(3) {
                                0
                            } else {
                                rng.byte()
                            }
                        }
                        2 => {
                            if !rng.next().is_multiple_of(2) {
                                255
                            } else {
                                0
                            }
                        }
                        _ => (rng.next() % 8) as u8,
                    };
                }
                let mut color = rng.u32();
                if n % 7 == 0 {
                    color &= 0xffff_ff00;
                }
                if n % 11 == 0 {
                    color |= 0xff;
                }
                let at = y * PITCH + x * 4;
                blend_ass_bitmap_with_path(
                    BlendPath::Plain,
                    &mut plain[at..],
                    PITCH,
                    &bitmap,
                    stride,
                    w,
                    h,
                    color,
                    order,
                );
                blend_ass_bitmap_with_path(
                    path,
                    &mut ours[at..],
                    PITCH,
                    &bitmap,
                    stride,
                    w,
                    h,
                    color,
                    order,
                );
                assert_eq!(ours, plain, "{} {order:?} bitmap {n} {w}x{h}", path.name());
            }
        }
    }
}

// parity: OverlayBlend.DivisionsRoundAsLegacy
#[test]
fn divisions_round_as_legacy() {
    let cover = [200u8];
    let mut pixel = [0u8; 4];
    blend_ass_bitmap(
        &mut pixel,
        4,
        &cover,
        1,
        1,
        1,
        0xFFFF_FF40,
        PixelOrder::Bgra,
    );
    assert_eq!(pixel[3], 150);
    assert_eq!(pixel[0], 150);
}

// parity: OverlayBlend.PremultiplyMatchesThePerPixelPassAndBoundsWhatIsDrawn
#[test]
fn premultiply_matches_the_per_pixel_pass_and_bounds_what_is_drawn() {
    let mut rng = XorShift64(7);
    for (w, h, dense) in [
        (37usize, 9usize, false),
        (64, 16, false),
        (1, 1, false),
        (2, 3, false),
        (37, 9, true),
        (131, 5, true),
    ] {
        let stride = w * 4;
        let mut frame = vec![0u8; stride * h];
        let count = if dense { w * h * 2 } else { (w * h) / 6 + 1 };
        for n in 0..count {
            let x = rng.next() as usize % w;
            let y = rng.next() as usize % h;
            let off = y * stride + x * 4;
            frame[off] = rng.byte();
            frame[off + 1] = rng.byte();
            frame[off + 2] = rng.byte();
            frame[off + 3] = if n % 4 == 0 {
                0
            } else if n % 5 == 0 {
                255
            } else {
                rng.byte()
            };
        }
        let mut expected = frame.clone();
        let want = premultiply_straight_alpha_plain(&mut expected, w, h, stride);
        let got = premultiply_straight_alpha(&mut frame, w, h, stride);
        assert_eq!(frame, expected, "{w}x{h}");
        assert_eq!(got, want, "{w}x{h}");
    }
    let mut blank = vec![0u8; 8 * 4 * 3];
    assert_eq!(
        premultiply_straight_alpha(&mut blank, 8, 3, 32),
        PixelRect::EMPTY
    );

    for a in 0u8..=255 {
        let mut row = vec![0u8; 256 * 4];
        for c in 0u8..=255 {
            let off = c as usize * 4;
            row[off] = c;
            row[off + 1] = c.wrapping_mul(3);
            row[off + 2] = 255 - c;
            row[off + 3] = a;
        }
        let mut expected = row.clone();
        let want = premultiply_straight_alpha_plain(&mut expected, 256, 1, 256 * 4);
        let got = premultiply_straight_alpha(&mut row, 256, 1, 256 * 4);
        assert_eq!(
            row, expected,
            "exhaustive premultiply mismatch at alpha={a}"
        );
        assert_eq!(
            got, want,
            "exhaustive premultiply bounds mismatch at alpha={a}"
        );
    }
}

#[test]
fn composite_overlay_matches_plain_across_sizes_and_bounds() {
    let mut rng = XorShift64(42);
    for (w, h, with_bounds) in [(37usize, 11usize, false), (65, 19, true), (131, 7, false)] {
        let stride = w * 4;
        let mut over = vec![0u8; stride * h];
        for y in 0..h {
            for x in 0..w {
                if rng.next().is_multiple_of(3) {
                    continue;
                }
                let off = y * stride + x * 4;
                let a = if rng.next().is_multiple_of(4) {
                    255
                } else {
                    rng.byte()
                };
                over[off] = ((rng.byte() as u32 * a as u32 + 127) / 255) as u8;
                over[off + 1] = ((rng.byte() as u32 * a as u32 + 127) / 255) as u8;
                over[off + 2] = ((rng.byte() as u32 * a as u32 + 127) / 255) as u8;
                over[off + 3] = a;
            }
        }
        let bounds = premultiply_straight_alpha_plain(&mut over.clone(), w, h, stride);
        let frame = OverlayFrame {
            width: w as i32,
            height: h as i32,
            stride,
            pixels: OverlayPixels::from_vec(over),
            bounds: with_bounds.then_some(bounds),
            empty: false,
            ..OverlayFrame::default()
        };
        let mut plain_dst: Vec<u8> = (0..stride * h).map(|_| rng.byte()).collect();
        let mut simd_dst = plain_dst.clone();
        composite_overlay_plain(&frame, &mut plain_dst, w, h, stride);
        composite_overlay(&frame, &mut simd_dst, w, h, stride);
        assert_eq!(simd_dst, plain_dst, "{w}x{h} with_bounds={with_bounds}");
    }
}

#[test]
fn parallel_band_clear_and_blend_is_byte_identical_and_deterministic() {
    let mut rng = XorShift64(0x5eed_cafe_1986);
    let w = 960usize;
    let h = 540usize;
    let stride = w * 4;

    let prev_boxes = vec![
        PixelRect::new(10, 20, 400, 180),
        PixelRect::new(180, 110, 500, 220),
        PixelRect::new(30, 300, 900, 210),
    ];

    let specs: &[(usize, usize, usize, usize, u32)] = &[
        (0, 0, 323, 145, 0x1122_3300),
        (100, 60, 411, 190, 0xffee_dd40),
        (512, 120, 437, 205, 0x2080_f000),
        (17, 250, 619, 173, 0xa040_9080),
        (240, 340, 703, 191, 0x00ff_8800),
        (75, 45, 811, 455, 0x4466_88c0),
    ];

    let owned_bitmaps: Vec<_> = specs
        .iter()
        .map(|&(dx, dy, bw, bh, color)| {
            let sstride = bw + 7;
            let mut data = vec![0u8; sstride * bh];
            for y in 0..bh {
                for x in 0..bw {
                    let v = match (x + y) % 11 {
                        0..=2 => 0,
                        3 => 255,
                        _ => rng.byte(),
                    };
                    data[y * sstride + x] = v;
                }
            }
            (dx, dy, bw, bh, data, sstride, color)
        })
        .collect();

    let slice_bitmaps: Vec<SliceBitmap<'_>> = owned_bitmaps
        .iter()
        .map(|(dx, dy, bw, bh, data, sstride, color)| SliceBitmap {
            dst_x: *dx,
            dst_y: *dy,
            width: *bw,
            height: *bh,
            src: data.as_slice(),
            src_stride: *sstride,
            color: *color,
        })
        .collect();

    for order in [PixelOrder::Bgra, PixelOrder::Rgba] {
        let initial: Vec<u8> = (0..stride * h).map(|_| rng.byte()).collect();
        let mut expected = initial.clone();
        let mut boxes = DrawnBoxes::default();
        for &r in &prev_boxes {
            boxes.add(r);
        }
        boxes.zero(&mut expected, stride);
        for bm in &slice_bitmaps {
            let off = bm.dst_y * stride + bm.dst_x * 4;
            blend_ass_bitmap_plain(
                &mut expected[off..],
                stride,
                bm.src,
                bm.src_stride,
                bm.width,
                bm.height,
                bm.color,
                order,
            );
        }

        for run in 0..4 {
            let mut actual = initial.clone();
            clear_and_blend_slices(
                &mut actual,
                stride,
                w,
                h,
                &prev_boxes,
                &slice_bitmaps,
                order,
                blend_path(),
            );
            assert_eq!(actual, expected, "order={order:?} run={run}");
        }
    }
}

#[test]
fn mixed_height_parallel_band_blend_and_1080p_composite_match_plain() {
    let mut rng = XorShift64(0x1986_2043_beef);
    for iter in 0..16usize {
        let (w, h) = if iter % 2 == 0 {
            (1024usize, 256usize)
        } else {
            (1280usize, 1080usize)
        };
        let stride = w * 4;
        let prev = vec![PixelRect::new(16, 8, (w - 32) as i32, (h - 16) as i32)];
        let bw = w - 21;
        let bh = h - 19;
        let mut cov = vec![0u8; bw * bh];
        for (i, slot) in cov.iter_mut().enumerate() {
            *slot = if i % 7 == 0 {
                0
            } else if i % 5 == 0 {
                255
            } else {
                (i.wrapping_mul(37) & 0xff) as u8
            };
        }
        let bms = [SliceBitmap {
            dst_x: 11,
            dst_y: 9,
            width: bw,
            height: bh,
            src: &cov,
            src_stride: bw,
            color: if iter % 2 == 0 {
                0x30a0_e000
            } else {
                0xf080_4060
            },
        }];
        let initial: Vec<u8> = (0..stride * h).map(|i| (i & 0xff) as u8).collect();
        let mut expected = initial.clone();
        let mut boxes = DrawnBoxes::default();
        for &r in &prev {
            boxes.add(r);
        }
        boxes.zero(&mut expected, stride);
        blend_ass_bitmap_plain(
            &mut expected[9 * stride + 11 * 4..],
            stride,
            &cov,
            bw,
            bw,
            bh,
            bms[0].color,
            PixelOrder::Bgra,
        );
        let mut actual = initial;
        clear_and_blend_slices(
            &mut actual,
            stride,
            w,
            h,
            &prev,
            &bms,
            PixelOrder::Bgra,
            blend_path(),
        );
        assert_eq!(actual, expected, "mixed-height iter={iter} {w}x{h}");
    }

    let (w, h) = (1920usize, 1080usize);
    let stride = w * 4;
    let mut over = vec![0u8; stride * h];
    for y in (0..h).step_by(3) {
        for x in 100..(w - 100) {
            let off = y * stride + x * 4;
            let a = if x % 4 == 0 { 255 } else { rng.byte() };
            over[off] = ((rng.byte() as u32 * a as u32 + 127) / 255) as u8;
            over[off + 1] = ((rng.byte() as u32 * a as u32 + 127) / 255) as u8;
            over[off + 2] = ((rng.byte() as u32 * a as u32 + 127) / 255) as u8;
            over[off + 3] = a;
        }
    }
    let frame = OverlayFrame {
        width: w as i32,
        height: h as i32,
        stride,
        pixels: OverlayPixels::from_vec(over),
        bounds: Some(PixelRect::new(100, 0, (w - 200) as i32, h as i32)),
        empty: false,
        ..OverlayFrame::default()
    };
    let mut plain_dst = vec![0x64u8; stride * h];
    let mut simd_dst = plain_dst.clone();
    composite_overlay_plain(&frame, &mut plain_dst, w, h, stride);
    composite_overlay(&frame, &mut simd_dst, w, h, stride);
    assert_eq!(simd_dst, plain_dst, "1080p parallel composite");
}
