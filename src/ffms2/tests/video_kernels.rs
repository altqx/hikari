use hikari_ffms2::yuv_simd::{
    RawVideoFrame, narrow_pairs, narrow_row, video_frame_to_bgra, video_frame_to_ycbcr,
    yuv_row_simd,
};
use hikari_video::frame::{
    ColorRange, ColorSpace, FramePool, IndexedFrame, PixelFormat, YcbcrPlanes, YuvMatrix, YuvSpace,
    yuv_row as yuv_row_scalar,
};
use std::sync::Arc;

struct Lcg(u64);

impl Lcg {
    fn new(seed: u64) -> Self {
        Self(seed)
    }

    fn next_u32(&mut self) -> u32 {
        self.0 = self.0.wrapping_mul(6364136223846793005).wrapping_add(1);
        (self.0 >> 32) as u32
    }

    fn next_u8(&mut self) -> u8 {
        self.next_u32() as u8
    }

    fn next_u16(&mut self) -> u16 {
        self.next_u32() as u16
    }
}

fn fill_uniform(
    format: PixelFormat,
    width: u32,
    height: u32,
    y_val: u8,
    u_val: u8,
    v_val: u8,
) -> (Vec<u8>, Vec<u8>, Vec<u8>, [usize; 3]) {
    let w = width as usize;
    let h = height as usize;
    let cw = w.div_ceil(2);
    let ch = if format == PixelFormat::Yuv422p8 {
        h
    } else {
        h.div_ceil(2)
    };
    let mut p0 = Vec::new();
    let mut p1 = Vec::new();
    let mut p2 = Vec::new();
    let strides;
    match format {
        PixelFormat::P010 | PixelFormat::P016 => {
            let s0 = w * 2;
            p0.resize(s0 * h, 0);
            for chunk in p0.as_chunks_mut::<2>().0 {
                chunk.copy_from_slice(&((u16::from(y_val)) << 8).to_le_bytes());
            }
            let s1 = cw * 4;
            p1.resize(s1 * ch, 0);
            for chunk in p1.as_chunks_mut::<4>().0 {
                chunk[0..2].copy_from_slice(&((u16::from(u_val)) << 8).to_le_bytes());
                chunk[2..4].copy_from_slice(&((u16::from(v_val)) << 8).to_le_bytes());
            }
            strides = [s0, s1, 0];
        }
        PixelFormat::Yuv420p10 => {
            let s0 = w * 2;
            p0.resize(s0 * h, 0);
            for chunk in p0.as_chunks_mut::<2>().0 {
                chunk.copy_from_slice(&((u16::from(y_val)) << 2).to_le_bytes());
            }
            let s1 = cw * 2;
            p1.resize(s1 * ch, 0);
            p2.resize(s1 * ch, 0);
            for chunk in p1.as_chunks_mut::<2>().0 {
                chunk.copy_from_slice(&((u16::from(u_val)) << 2).to_le_bytes());
            }
            for chunk in p2.as_chunks_mut::<2>().0 {
                chunk.copy_from_slice(&((u16::from(v_val)) << 2).to_le_bytes());
            }
            strides = [s0, s1, s1];
        }
        PixelFormat::Nv12 | PixelFormat::Nv21 => {
            p0 = vec![y_val; w * h];
            let s1 = cw * 2;
            p1.resize(s1 * ch, 0);
            let vu = format == PixelFormat::Nv21;
            for chunk in p1.as_chunks_mut::<2>().0 {
                chunk[0] = if vu { v_val } else { u_val };
                chunk[1] = if vu { u_val } else { v_val };
            }
            strides = [w, s1, 0];
        }
        PixelFormat::Yv12 => {
            p0 = vec![y_val; w * h];
            p1 = vec![v_val; cw * ch];
            p2 = vec![u_val; cw * ch];
            strides = [w, cw, cw];
        }
        PixelFormat::Yuv420p8 | PixelFormat::Yuv422p8 => {
            p0 = vec![y_val; w * h];
            p1 = vec![u_val; cw * ch];
            p2 = vec![v_val; cw * ch];
            strides = [w, cw, cw];
        }
        _ => unreachable!(),
    }
    (p0, p1, p2, strides)
}

// parity: YuvRow.MatchesTheFormulaForEveryMatrixAndWidth
#[test]
fn yuv_row_matches_the_formula_for_every_matrix_and_width() {
    let mut matrices = Vec::new();
    for space in [
        YuvSpace::Bt601,
        YuvSpace::Bt709,
        YuvSpace::Bt2020,
        YuvSpace::Fcc,
        YuvSpace::Smpte240m,
    ] {
        for full in [false, true] {
            matrices.push(YuvMatrix::for_space(space, full));
        }
    }
    matrices.push(YuvMatrix {
        cy: 298,
        rv: 409,
        gu: -100,
        gv: -208,
        bu: 516,
        y_offset: 16,
        shift: 8,
    });
    matrices.push(YuvMatrix {
        cy: 298,
        rv: 459,
        gu: -55,
        gv: -136,
        bu: 541,
        y_offset: 16,
        shift: 8,
    });

    let mut rng = Lcg::new(7);
    for m in matrices {
        for width in 1..=67 {
            let mut y = vec![0u8; width];
            let mut u = vec![0u8; width / 2 + 9];
            let mut v = vec![0u8; width / 2 + 9];
            for s in &mut y {
                *s = rng.next_u8();
            }
            for i in 0..u.len() {
                u[i] = rng.next_u8();
                v[i] = rng.next_u8();
            }
            y[0] = 0;
            u[0] = 255;
            v[0] = 0;

            let mut got = vec![0u8; width * 4];
            let mut want = vec![0u8; width * 4];
            yuv_row_simd(m, &y, &u, &v, width, &mut got);
            yuv_row_scalar(m, &y, &u, &v, width, &mut want);
            assert_eq!(got, want, "mismatch at width {width}, cy {}", m.cy);
        }
    }
}

// parity: YuvRow.LimitedRangeBlackAndWhiteAreExact
#[test]
fn yuv_row_limited_range_black_and_white_are_exact() {
    for space in [
        YuvSpace::Bt601,
        YuvSpace::Bt709,
        YuvSpace::Bt2020,
        YuvSpace::Fcc,
        YuvSpace::Smpte240m,
    ] {
        let m = YuvMatrix::for_space(space, false);
        let y: Vec<u8> = (0..32).map(|x| if x % 2 == 1 { 235 } else { 16 }).collect();
        let u = vec![128u8; 24];
        let v = vec![128u8; 24];
        let mut out = vec![0u8; 128];
        yuv_row_simd(m, &y, &u, &v, 32, &mut out);
        for x in 0..32 {
            let expected = if x % 2 == 1 { 255 } else { 0 };
            assert_eq!(&out[x * 4..x * 4 + 3], &[expected, expected, expected]);
            assert_eq!(out[x * 4 + 3], 255);
        }
    }
    let m = YuvMatrix::for_space(YuvSpace::Bt709, false);
    let mut out = [0u8; 4];
    yuv_row_simd(m, &[63], &[102], &[240], 1, &mut out);
    assert!((i32::from(out[2]) - 255).abs() <= 1);
    assert!(out[1] <= 1);
    assert!(out[0] <= 1);
}

// parity: FramePool.ReusesAReleasedBuffer
#[test]
fn frame_pool_reuses_a_released_buffer() {
    let mut pool = FramePool::new(4);
    let first = Arc::new(pool.take(1024));
    let ptr = first.as_ptr();
    let held = Arc::clone(&first);
    assert!(!pool.recycle_arc(first));
    assert!(pool.recycle_arc(held));
    let second = pool.take(1024);
    assert_eq!(second.as_ptr(), ptr);
}

// parity: FramePool.AFrameMayOutliveItsPool
#[test]
fn frame_pool_a_frame_may_outlive_its_pool() {
    let buf = {
        let mut pool = FramePool::new(2);
        let mut v = pool.take(256);
        v.fill(0x5a);
        Arc::new(v)
    };
    assert_eq!(buf.len(), 256);
    assert!(buf.iter().all(|&b| b == 0x5a));
}

// parity: VideoFrameBgraTests::everyLayoutGivesTheSameColours
#[test]
fn video_frame_bgra_every_layout_gives_the_same_colours() {
    let formats = [
        PixelFormat::Nv12,
        PixelFormat::Nv21,
        PixelFormat::P010,
        PixelFormat::P016,
        PixelFormat::Yuv420p8,
        PixelFormat::Yv12,
        PixelFormat::Yuv420p10,
        PixelFormat::Yuv422p8,
    ];
    let m = YuvMatrix::for_space(YuvSpace::Bt709, false);
    let mut expected = [0u8; 4];
    yuv_row_scalar(m, &[120], &[60], &[200], 1, &mut expected);

    for fmt in formats {
        for (w, h) in [(32, 16), (35, 17)] {
            let (p0, p1, p2, strides) = fill_uniform(fmt, w, h, 120, 60, 200);
            let raw = RawVideoFrame {
                format: fmt,
                width: w,
                height: h,
                color_space: ColorSpace::Bt709,
                color_range: ColorRange::Limited,
                planes: [&p0, &p1, &p2],
                strides,
            };
            let mut out = IndexedFrame::default();
            assert!(video_frame_to_bgra(&raw, None, &mut out));
            assert_eq!(out.width, w);
            assert_eq!(out.height, h);
            for px in out.bgra.as_chunks::<4>().0 {
                assert_eq!(px, &expected, "format {fmt:?} {w}x{h}");
            }
        }
    }
}

// parity: VideoFrameBgraTests::theFramesMatrixAndRangeApply
#[test]
fn video_frame_bgra_the_frames_matrix_and_range_apply() {
    let (p0, p1, p2, strides) = fill_uniform(PixelFormat::Nv12, 16, 16, 120, 60, 200);
    let mut out_601 = IndexedFrame::default();
    let mut out_709 = IndexedFrame::default();
    let mut out_full = IndexedFrame::default();

    let raw_601 = RawVideoFrame {
        format: PixelFormat::Nv12,
        width: 16,
        height: 16,
        color_space: ColorSpace::Bt601,
        color_range: ColorRange::Limited,
        planes: [&p0, &p1, &p2],
        strides,
    };
    let raw_709 = RawVideoFrame {
        color_space: ColorSpace::Bt709,
        ..raw_601
    };
    let raw_full = RawVideoFrame {
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Full,
        ..raw_601
    };
    assert!(video_frame_to_bgra(&raw_601, None, &mut out_601));
    assert!(video_frame_to_bgra(&raw_709, None, &mut out_709));
    assert!(video_frame_to_bgra(&raw_full, None, &mut out_full));
    assert_ne!(out_601.bgra, out_709.bgra);
    assert_ne!(out_709.bgra, out_full.bgra);
}

// parity: VideoFrameBgraTests::theIndexedVideosMatrixApplies
#[test]
fn video_frame_bgra_the_indexed_videos_matrix_applies() {
    let (p0, p1, p2, strides) = fill_uniform(PixelFormat::Nv12, 16, 16, 120, 60, 200);
    let raw = RawVideoFrame {
        format: PixelFormat::Nv12,
        width: 16,
        height: 16,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Limited,
        planes: [&p0, &p1, &p2],
        strides,
    };
    let override_m = YuvMatrix::for_space(YuvSpace::Bt601, true);
    let mut expected = [0u8; 4];
    yuv_row_scalar(override_m, &[120], &[60], &[200], 1, &mut expected);

    let mut out = IndexedFrame::default();
    assert!(video_frame_to_bgra(&raw, Some(override_m), &mut out));
    assert_eq!(&out.bgra[0..4], &expected);
}

// parity: VideoFrameBgraTests::aPooledBufferIsReusedAsItIs
#[test]
fn video_frame_bgra_a_pooled_buffer_is_reused_as_it_is() {
    let (p0, p1, p2, strides) = fill_uniform(PixelFormat::Nv12, 16, 16, 100, 128, 128);
    let raw = RawVideoFrame {
        format: PixelFormat::Nv12,
        width: 16,
        height: 16,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Limited,
        planes: [&p0, &p1, &p2],
        strides,
    };
    let mut out = IndexedFrame {
        bgra: Arc::new(vec![0u8; 16 * 16 * 4]),
        ..IndexedFrame::default()
    };
    let ptr = out.bgra.as_ptr();
    assert!(video_frame_to_bgra(&raw, None, &mut out));
    assert_eq!(out.bgra.as_ptr(), ptr);
}

// parity: VideoFrameBgraTests::planesConvertToTheCpuPathsBytes
#[test]
fn video_frame_bgra_planes_convert_to_the_cpu_paths_bytes() {
    let mut rng = Lcg::new(99);
    for fmt in [
        PixelFormat::Nv12,
        PixelFormat::Nv21,
        PixelFormat::P010,
        PixelFormat::Yuv420p8,
        PixelFormat::Yv12,
        PixelFormat::Yuv420p10,
        PixelFormat::Yuv422p8,
    ] {
        let (w, h) = (67u32, 35u32);
        let cw = (w as usize).div_ceil(2);
        let ch = if fmt == PixelFormat::Yuv422p8 {
            h as usize
        } else {
            (h as usize).div_ceil(2)
        };
        let (mut p0, mut p1, mut p2, strides) = fill_uniform(fmt, w, h, 0, 0, 0);
        for b in &mut p0 {
            *b = rng.next_u8();
        }
        for b in &mut p1 {
            *b = rng.next_u8();
        }
        for b in &mut p2 {
            *b = rng.next_u8();
        }
        let raw = RawVideoFrame {
            format: fmt,
            width: w,
            height: h,
            color_space: ColorSpace::Bt709,
            color_range: ColorRange::Limited,
            planes: [&p0, &p1, &p2],
            strides,
        };
        let mut planes = YcbcrPlanes::default();
        assert!(video_frame_to_ycbcr(&raw, &mut planes));
        assert_eq!(planes.chroma_width as usize, cw);
        assert_eq!(planes.chroma_height as usize, ch);

        let mut from_planes = vec![0u8; w as usize * h as usize * 4];
        let m = YuvMatrix::for_space(YuvSpace::Bt709, false);
        for row in 0..h as usize {
            let crow = if fmt == PixelFormat::Yuv422p8 {
                row
            } else {
                row / 2
            };
            yuv_row_scalar(
                m,
                &planes.y[row * planes.y_stride..],
                &planes.u[crow * planes.u_stride..],
                &planes.v[crow * planes.v_stride..],
                w as usize,
                &mut from_planes[row * w as usize * 4..(row + 1) * w as usize * 4],
            );
        }

        let mut direct = IndexedFrame::default();
        assert!(video_frame_to_bgra(&raw, None, &mut direct));
        assert_eq!(
            direct.bgra.as_slice(),
            from_planes.as_slice(),
            "fmt {fmt:?}"
        );
    }
}

// parity: VideoFrameBgraTests::widePlanesNarrowAsTheScalarFormula
#[test]
fn video_frame_bgra_wide_planes_narrow_as_the_scalar_formula() {
    let mut rng = Lcg::new(1682);
    for high_bits in [true, false] {
        for len in [1usize, 7, 15, 16, 31, 32, 33, 67] {
            let mut src_u16 = Vec::with_capacity(len);
            let mut src_bytes = Vec::with_capacity(len * 2);
            for i in 0..len {
                let v = match i {
                    0 => 0,
                    1 => u16::MAX,
                    2 => 0x3ff,
                    3 => 0xff80,
                    _ => rng.next_u16(),
                };
                src_u16.push(v);
                src_bytes.extend_from_slice(&v.to_le_bytes());
            }
            let mut got = vec![0u8; len];
            narrow_row(&src_bytes, &mut got, len, high_bits);
            for (i, &v) in src_u16.iter().enumerate() {
                let want = if high_bits {
                    ((u32::from(v) + 128) >> 8).min(255) as u8
                } else {
                    ((u32::from(v) + 2) >> 2).min(255) as u8
                };
                assert_eq!(got[i], want, "row high_bits={high_bits} len={len} i={i}");
            }
        }

        for pairs in [1usize, 7, 8, 15, 16, 17, 35] {
            let mut src_bytes = Vec::with_capacity(pairs * 4);
            let mut want_u = Vec::with_capacity(pairs);
            let mut want_v = Vec::with_capacity(pairs);
            for i in 0..pairs {
                let u = if i == 0 { u16::MAX } else { rng.next_u16() };
                let v = if i == 0 { 0 } else { rng.next_u16() };
                src_bytes.extend_from_slice(&u.to_le_bytes());
                src_bytes.extend_from_slice(&v.to_le_bytes());
                let n = |val: u16| {
                    if high_bits {
                        ((u32::from(val) + 128) >> 8).min(255) as u8
                    } else {
                        ((u32::from(val) + 2) >> 2).min(255) as u8
                    }
                };
                want_u.push(n(u));
                want_v.push(n(v));
            }
            let mut got_u = vec![0u8; pairs];
            let mut got_v = vec![0u8; pairs];
            narrow_pairs(&src_bytes, &mut got_u, &mut got_v, pairs, high_bits);
            assert_eq!(got_u, want_u);
            assert_eq!(got_v, want_v);
        }
    }
}

// parity: VideoFrameBgraTests::planesTakeOneAndAHalfBytesAPixel
#[test]
fn video_frame_bgra_planes_take_one_and_a_half_bytes_a_pixel() {
    let (p0, p1, p2, strides) = fill_uniform(PixelFormat::P010, 64, 32, 128, 128, 128);
    let raw = RawVideoFrame {
        format: PixelFormat::P010,
        width: 64,
        height: 32,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Limited,
        planes: [&p0, &p1, &p2],
        strides,
    };
    let mut planes = YcbcrPlanes::default();
    assert!(video_frame_to_ycbcr(&raw, &mut planes));
    let total = planes.y.len() + planes.u.len() + planes.v.len();
    assert_eq!(total, 64 * 32 * 3 / 2);
}

// parity: VideoFrameBgraTests::otherFormatsStayBgra
#[test]
fn video_frame_bgra_other_formats_stay_bgra() {
    let bgra_in = vec![0x42u8; 16 * 8 * 4];
    let raw = RawVideoFrame {
        format: PixelFormat::Bgra8,
        width: 16,
        height: 8,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Full,
        planes: [&bgra_in, &[], &[]],
        strides: [16 * 4, 0, 0],
    };
    let mut planes = YcbcrPlanes::default();
    assert!(!video_frame_to_ycbcr(&raw, &mut planes));
    let mut out = IndexedFrame::default();
    assert!(video_frame_to_bgra(&raw, None, &mut out));
    assert_eq!(out.bgra.as_slice(), bgra_in.as_slice());
}

// parity: VideoFrameBgraTests::anInvalidFrameGivesNothing
// parity: VideoFrameBgraTests::rotationAndMirroringAreNotApplied
#[test]
fn video_frame_bgra_an_invalid_frame_gives_nothing() {
    let raw = RawVideoFrame {
        format: PixelFormat::Nv12,
        width: 0,
        height: 0,
        color_space: ColorSpace::Unspecified,
        color_range: ColorRange::Unspecified,
        planes: [&[], &[], &[]],
        strides: [0, 0, 0],
    };
    let mut planes = YcbcrPlanes::default();
    let mut out = IndexedFrame::default();
    assert!(!video_frame_to_ycbcr(&raw, &mut planes));
    assert!(!video_frame_to_bgra(&raw, None, &mut out));

    let y = vec![16, 235, 16, 16, 16, 16, 16, 16];
    let uv = vec![128, 128, 128, 128];
    let oriented = RawVideoFrame {
        format: PixelFormat::Nv12,
        width: 4,
        height: 2,
        color_space: ColorSpace::Bt709,
        color_range: ColorRange::Limited,
        planes: [&y, &uv, &[]],
        strides: [4, 4, 0],
    };
    assert!(video_frame_to_bgra(&oriented, None, &mut out));
    assert!(out.bgra[4] > 200 && out.bgra[0] < 20 && out.bgra[4 * 4] < 20);
}

#[test]
fn parallel_p010_and_mixed_height_conversions_are_exact_and_deterministic() {
    for &(w, h) in &[(1920u32, 1080u32), (256u32, 256u32), (1922u32, 1082u32)] {
        let cw = (w as usize).div_ceil(2);
        let ch = (h as usize).div_ceil(2);
        let mut y_in = vec![0u8; w as usize * h as usize * 2];
        for (i, chunk) in y_in.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let v = (((i * 37 + 13) & 0x3ff) as u16) << 6;
            chunk.copy_from_slice(&v.to_le_bytes());
        }
        let mut uv_in = vec![0u8; cw * ch * 4];
        for (i, chunk) in uv_in.as_chunks_mut::<2>().0.iter_mut().enumerate() {
            let v = (((i * 53 + 7) & 0x3ff) as u16) << 6;
            chunk.copy_from_slice(&v.to_le_bytes());
        }
        let raw = RawVideoFrame {
            format: PixelFormat::P010,
            width: w,
            height: h,
            color_space: ColorSpace::Bt709,
            color_range: ColorRange::Limited,
            planes: [&y_in, &uv_in, &[]],
            strides: [w as usize * 2, cw * 4, 0],
        };

        let mut planes_a = YcbcrPlanes::default();
        let mut planes_b = YcbcrPlanes::default();
        assert!(video_frame_to_ycbcr(&raw, &mut planes_a));
        assert!(video_frame_to_ycbcr(&raw, &mut planes_b));
        assert_eq!(planes_a.y, planes_b.y);
        assert_eq!(planes_a.u, planes_b.u);
        assert_eq!(planes_a.v, planes_b.v);

        for row in [0usize, 1, 63, 64, 127, 128, h as usize - 1] {
            for col in [0usize, 1, 15, 16, 31, 32, w as usize - 1] {
                let idx = row * w as usize + col;
                let s = u16::from_le_bytes([y_in[idx * 2], y_in[idx * 2 + 1]]);
                let expected = (s.saturating_add(128) >> 8).min(255) as u8;
                assert_eq!(planes_a.y[idx], expected, "{w}x{h} y ({col},{row})");
            }
        }
        for row in [0usize, 1, 63, 64, ch - 1] {
            for col in [0usize, 1, 15, 16, 31, 32, cw - 1] {
                let idx = row * cw + col;
                let u_raw = u16::from_le_bytes([uv_in[idx * 4], uv_in[idx * 4 + 1]]);
                let v_raw = u16::from_le_bytes([uv_in[idx * 4 + 2], uv_in[idx * 4 + 3]]);
                assert_eq!(
                    planes_a.u[idx],
                    (u_raw.saturating_add(128) >> 8).min(255) as u8,
                    "{w}x{h} u ({col},{row})"
                );
                assert_eq!(
                    planes_a.v[idx],
                    (v_raw.saturating_add(128) >> 8).min(255) as u8,
                    "{w}x{h} v ({col},{row})"
                );
            }
        }

        let mut bgra_a = IndexedFrame::default();
        let mut bgra_b = IndexedFrame::default();
        assert!(video_frame_to_bgra(&raw, None, &mut bgra_a));
        assert!(video_frame_to_bgra(&raw, None, &mut bgra_b));
        assert_eq!(bgra_a.bgra, bgra_b.bgra);

        let matrix =
            hikari_video::frame::YuvMatrix::for_space(hikari_video::frame::YuvSpace::Bt709, false);
        let mut scalar_row = vec![0u8; w as usize * 4];
        for row in [0usize, 1, 63, 64, 65, h as usize - 1] {
            let crow = (row / 2).min(ch - 1);
            hikari_video::frame::yuv_row(
                matrix,
                &planes_a.y[row * w as usize..(row + 1) * w as usize],
                &planes_a.u[crow * cw..(crow + 1) * cw],
                &planes_a.v[crow * cw..(crow + 1) * cw],
                w as usize,
                &mut scalar_row,
            );
            assert_eq!(
                &bgra_a.bgra[row * w as usize * 4..(row + 1) * w as usize * 4],
                scalar_row.as_slice(),
                "{w}x{h} bgra row {row}"
            );
        }
    }
}
