use hikari_video::frame::{
    ColorRange, ColorSpace, IndexedFrame, PixelFormat, YuvMatrix, YuvSpace,
    yuv_row as yuv_row_scalar,
};
use std::sync::{Arc, OnceLock};

const PARALLEL_PIXEL_THRESHOLD: usize = 1920 * 1080;
const STREAM_PIXEL_THRESHOLD: usize = 2560 * 1440;
const YUV_POOL_MAX_THREADS: usize = 6;

#[derive(Clone, Copy, Debug)]
pub struct RawVideoFrame<'a> {
    pub format: PixelFormat,
    pub width: u32,
    pub height: u32,
    pub color_space: ColorSpace,
    pub color_range: ColorRange,
    pub planes: [&'a [u8]; 3],
    pub strides: [usize; 3],
}

#[derive(Clone, Copy, Debug)]
struct LayoutShape {
    semi_planar: bool,
    wide_16: bool,
    high_bits: bool,
    swap_uv: bool,
    full_height_chroma: bool,
}

fn layout_shape(format: PixelFormat) -> Option<LayoutShape> {
    match format {
        PixelFormat::Nv12 => Some(LayoutShape {
            semi_planar: true,
            wide_16: false,
            high_bits: false,
            swap_uv: false,
            full_height_chroma: false,
        }),
        PixelFormat::Nv21 => Some(LayoutShape {
            semi_planar: true,
            wide_16: false,
            high_bits: false,
            swap_uv: true,
            full_height_chroma: false,
        }),
        PixelFormat::P010 | PixelFormat::P016 => Some(LayoutShape {
            semi_planar: true,
            wide_16: true,
            high_bits: true,
            swap_uv: false,
            full_height_chroma: false,
        }),
        PixelFormat::Yuv420p8 => Some(LayoutShape {
            semi_planar: false,
            wide_16: false,
            high_bits: false,
            swap_uv: false,
            full_height_chroma: false,
        }),
        PixelFormat::Yv12 => Some(LayoutShape {
            semi_planar: false,
            wide_16: false,
            high_bits: false,
            swap_uv: true,
            full_height_chroma: false,
        }),
        PixelFormat::Yuv420p10 => Some(LayoutShape {
            semi_planar: false,
            wide_16: true,
            high_bits: false,
            swap_uv: false,
            full_height_chroma: false,
        }),
        PixelFormat::Yuv422p8 => Some(LayoutShape {
            semi_planar: false,
            wide_16: false,
            high_bits: false,
            swap_uv: false,
            full_height_chroma: true,
        }),
        PixelFormat::Bgra8 | PixelFormat::Yuv444p8 => None,
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline]
fn simd_level() -> u8 {
    static LEVEL: OnceLock<u8> = OnceLock::new();
    *LEVEL.get_or_init(|| {
        if std::arch::is_x86_feature_detected!("avx2") {
            2
        } else if std::arch::is_x86_feature_detected!("sse2") {
            1
        } else {
            0
        }
    })
}

fn yuv_pool() -> Option<&'static rayon::ThreadPool> {
    static POOL: OnceLock<Option<rayon::ThreadPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = std::thread::available_parallelism()
            .map(|n| n.get().min(YUV_POOL_MAX_THREADS))
            .unwrap_or(1);
        if threads <= 1 {
            return None;
        }
        rayon::ThreadPoolBuilder::new()
            .num_threads(threads - 1)
            .thread_name(|idx| format!("hikari-yuv-{}", idx + 1))
            .build()
            .ok()
    })
    .as_ref()
}

pub fn matrix_for_raw(src: &RawVideoFrame<'_>, override_matrix: Option<YuvMatrix>) -> YuvMatrix {
    if let Some(m) = override_matrix {
        return m;
    }
    let space = match src.color_space {
        ColorSpace::Bt601 => YuvSpace::Bt601,
        ColorSpace::Bt709 => YuvSpace::Bt709,
        ColorSpace::Bt2020 => YuvSpace::Bt2020,
        ColorSpace::Fcc => YuvSpace::Fcc,
        ColorSpace::Smpte240m => YuvSpace::Smpte240m,
        ColorSpace::Unspecified => {
            if src.width > 1024 || src.height >= 600 {
                YuvSpace::Bt709
            } else {
                YuvSpace::Bt601
            }
        }
    };
    let full = src.color_range == ColorRange::Full;
    YuvMatrix::for_space(space, full)
}

#[inline]
fn narrow_u16(v: u16, high_bits: bool) -> u8 {
    let n = if high_bits {
        (u32::from(v) + 128) >> 8
    } else {
        (u32::from(v) + 2) >> 2
    };
    n.min(255) as u8
}

#[inline]
fn read_le_u16(bytes: &[u8], index: usize) -> u16 {
    let off = index * 2;
    u16::from_le_bytes([bytes[off], bytes[off + 1]])
}

pub fn narrow_row(src_bytes: &[u8], dst: &mut [u8], count: usize, high_bits: bool) {
    let n = count.min(dst.len()).min(src_bytes.len() / 2);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        match simd_level() {
            2 => {
                // SAFETY: AVX2 verified; `src_bytes` has at least `n * 2` bytes and `dst` has `n` bytes.
                unsafe {
                    if high_bits {
                        narrow_row_avx2::<true>(src_bytes.as_ptr(), dst.as_mut_ptr(), n);
                    } else {
                        narrow_row_avx2::<false>(src_bytes.as_ptr(), dst.as_mut_ptr(), n);
                    }
                }
                return;
            }
            1 => {
                // SAFETY: SSE2 verified; `src_bytes` has at least `n * 2` bytes and `dst` has `n` bytes.
                unsafe { narrow_row_sse2(src_bytes.as_ptr(), dst.as_mut_ptr(), n, high_bits) };
                return;
            }
            _ => {}
        }
    }
    for (i, out) in dst[..n].iter_mut().enumerate() {
        *out = narrow_u16(read_le_u16(src_bytes, i), high_bits);
    }
}

pub fn narrow_pairs(
    src_bytes: &[u8],
    first: &mut [u8],
    second: &mut [u8],
    pairs: usize,
    high_bits: bool,
) {
    let n = pairs
        .min(first.len())
        .min(second.len())
        .min(src_bytes.len() / 4);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        match simd_level() {
            2 => {
                // SAFETY: AVX2 verified; `src_bytes` has `n * 4` bytes and `first`/`second` have `n` bytes.
                unsafe {
                    if high_bits {
                        narrow_pairs_avx2::<true>(
                            src_bytes.as_ptr(),
                            first.as_mut_ptr(),
                            second.as_mut_ptr(),
                            n,
                        );
                    } else {
                        narrow_pairs_avx2::<false>(
                            src_bytes.as_ptr(),
                            first.as_mut_ptr(),
                            second.as_mut_ptr(),
                            n,
                        );
                    }
                }
                return;
            }
            1 => {
                // SAFETY: SSE2 verified; `src_bytes` has `n * 4` bytes and `first`/`second` have `n` bytes.
                unsafe {
                    narrow_pairs_sse2(
                        src_bytes.as_ptr(),
                        first.as_mut_ptr(),
                        second.as_mut_ptr(),
                        n,
                        high_bits,
                    );
                }
                return;
            }
            _ => {}
        }
    }
    for i in 0..n {
        first[i] = narrow_u16(read_le_u16(src_bytes, 2 * i), high_bits);
        second[i] = narrow_u16(read_le_u16(src_bytes, 2 * i + 1), high_bits);
    }
}

fn deinterleave_u8_pairs(src: &[u8], first: &mut [u8], second: &mut [u8], pairs: usize) {
    let n = pairs.min(first.len()).min(second.len()).min(src.len() / 2);
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if simd_level() >= 2 {
            // SAFETY: AVX2 verified; `src` has `n * 2` bytes and `first`/`second` have `n` bytes.
            unsafe {
                deinterleave_u8_avx2(src.as_ptr(), first.as_mut_ptr(), second.as_mut_ptr(), n);
            }
            return;
        }
    }
    for i in 0..n {
        first[i] = src[2 * i];
        second[i] = src[2 * i + 1];
    }
}

/// SIMD-accelerated YUV420/422 row conversion to BGRA8, bit-exact with `hikari_video::frame::yuv_row`.
pub fn yuv_row_simd(m: YuvMatrix, y: &[u8], u: &[u8], v: &[u8], width: usize, out_bgra: &mut [u8]) {
    let n = width.min(y.len()).min(out_bgra.len() / 4);
    let chroma_needed = n.div_ceil(2);
    if u.len() < chroma_needed || v.len() < chroma_needed {
        return;
    }
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        match simd_level() {
            2 => {
                // SAFETY: AVX2 verified; slices have at least `n`, `ceil(n/2)`, `ceil(n/2)`, and `n*4` bytes.
                unsafe {
                    if m.shift == 10 {
                        yuv_row_avx2::<true, false>(
                            m,
                            y.as_ptr(),
                            u.as_ptr(),
                            v.as_ptr(),
                            n,
                            out_bgra.as_mut_ptr(),
                        );
                    } else {
                        yuv_row_avx2::<false, false>(
                            m,
                            y.as_ptr(),
                            u.as_ptr(),
                            v.as_ptr(),
                            n,
                            out_bgra.as_mut_ptr(),
                        );
                    }
                }
                return;
            }
            1 => {
                // SAFETY: SSE2 verified; slices have at least `n`, `ceil(n/2)`, `ceil(n/2)`, and `n*4` bytes.
                unsafe {
                    yuv_row_sse2(
                        m,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        n,
                        out_bgra.as_mut_ptr(),
                    );
                }
                return;
            }
            _ => {}
        }
    }
    yuv_row_scalar(m, y, u, v, n, out_bgra);
}

#[inline]
fn yuv_row_dispatch(
    m: YuvMatrix,
    y: &[u8],
    u: &[u8],
    v: &[u8],
    width: usize,
    out_bgra: &mut [u8],
    stream: bool,
) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    {
        if simd_level() >= 2 {
            // SAFETY: AVX2 verified; caller validated plane slice bounds for `width`.
            unsafe {
                match (m.shift == 10, stream) {
                    (true, true) => yuv_row_avx2::<true, true>(
                        m,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        width,
                        out_bgra.as_mut_ptr(),
                    ),
                    (true, false) => yuv_row_avx2::<true, false>(
                        m,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        width,
                        out_bgra.as_mut_ptr(),
                    ),
                    (false, true) => yuv_row_avx2::<false, true>(
                        m,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        width,
                        out_bgra.as_mut_ptr(),
                    ),
                    (false, false) => yuv_row_avx2::<false, false>(
                        m,
                        y.as_ptr(),
                        u.as_ptr(),
                        v.as_ptr(),
                        width,
                        out_bgra.as_mut_ptr(),
                    ),
                }
            }
            return;
        }
    }
    let _ = stream;
    yuv_row_simd(m, y, u, v, width, out_bgra);
}

#[inline]
fn sfence_if_stream(stream: bool) {
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    if stream && simd_level() >= 2 {
        #[cfg(target_arch = "x86")]
        use std::arch::x86::_mm_sfence;
        #[cfg(target_arch = "x86_64")]
        use std::arch::x86_64::_mm_sfence;
        // SAFETY: SSE2/AVX2 guarantees `_mm_sfence` availability.
        unsafe { _mm_sfence() };
    }
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let _ = stream;
}

/// Converts any supported raw video frame to BGRA8 directly row-by-row in L1 cache.
pub fn video_frame_to_bgra(
    src: &RawVideoFrame<'_>,
    matrix_override: Option<YuvMatrix>,
    out: &mut IndexedFrame,
) -> bool {
    if src.width == 0 || src.height == 0 {
        return false;
    }
    let w = src.width as usize;
    let h = src.height as usize;
    let Some(dst_stride) = w.checked_mul(4) else {
        return false;
    };
    let Some(total) = dst_stride.checked_mul(h) else {
        return false;
    };

    if src.format == PixelFormat::Bgra8 {
        if src.strides[0] < dst_stride || src.planes[0].len() < src.strides[0] * h {
            return false;
        }
        let mut buf = Arc::try_unwrap(std::mem::take(&mut out.bgra)).unwrap_or_default();
        buf.resize(total, 0);
        for row in 0..h {
            buf[row * dst_stride..(row + 1) * dst_stride].copy_from_slice(
                &src.planes[0][row * src.strides[0]..row * src.strides[0] + dst_stride],
            );
        }
        out.width = src.width;
        out.height = src.height;
        out.stride = dst_stride;
        out.bgra = Arc::new(buf);
        return true;
    }

    let Some(shape) = layout_shape(src.format) else {
        return false;
    };
    let cw = w.div_ceil(2);
    let y_bytes_per_row = if shape.wide_16 { w * 2 } else { w };
    if src.strides[0] < y_bytes_per_row || src.planes[0].len() < src.strides[0] * h {
        return false;
    }
    let ch_avail = if shape.semi_planar {
        let uv_bytes = if shape.wide_16 { cw * 4 } else { cw * 2 };
        if src.strides[1] < uv_bytes {
            return false;
        }
        src.planes[1].len() / src.strides[1]
    } else {
        let c_bytes = if shape.wide_16 { cw * 2 } else { cw };
        if src.strides[1] < c_bytes || src.strides[2] < c_bytes {
            return false;
        }
        (src.planes[1].len() / src.strides[1]).min(src.planes[2].len() / src.strides[2])
    };
    if ch_avail == 0 {
        return false;
    }

    let matrix = matrix_for_raw(src, matrix_override);
    let mut bgra = Arc::try_unwrap(std::mem::take(&mut out.bgra)).unwrap_or_default();
    bgra.resize(total, 0);

    let Some(pixels) = w.checked_mul(h) else {
        return false;
    };
    let stream = pixels >= STREAM_PIXEL_THRESHOLD;
    let need_uv_scratch = shape.semi_planar || shape.wide_16;
    let (u_idx, v_idx) = if shape.swap_uv { (2, 1) } else { (1, 2) };

    let make_scratch = || {
        (
            if shape.wide_16 {
                vec![0u8; w]
            } else {
                Vec::new()
            },
            if need_uv_scratch {
                vec![0u8; cw]
            } else {
                Vec::new()
            },
            if need_uv_scratch {
                vec![0u8; cw]
            } else {
                Vec::new()
            },
        )
    };

    let process_band =
        |y0: usize,
         dst: &mut [u8],
         (y_scratch, u_scratch, v_scratch): &mut (Vec<u8>, Vec<u8>, Vec<u8>)| {
            let rows = dst.len() / dst_stride;
            if rows == 0 {
                return;
            }
            let mut loaded_chroma_row: Option<usize> = None;

            for local in 0..rows {
                let row = y0 + local;
                let crow = if shape.full_height_chroma {
                    row
                } else {
                    row / 2
                }
                .min(ch_avail - 1);

                let y_line: &[u8] = if shape.wide_16 {
                    let s = &src.planes[0]
                        [row * src.strides[0]..row * src.strides[0] + y_bytes_per_row];
                    narrow_row(s, y_scratch, w, shape.high_bits);
                    y_scratch
                } else {
                    &src.planes[0][row * src.strides[0]..row * src.strides[0] + w]
                };

                let (u_line, v_line): (&[u8], &[u8]) = if need_uv_scratch {
                    if loaded_chroma_row != Some(crow) {
                        if shape.semi_planar {
                            let s =
                                &src.planes[1][crow * src.strides[1]..(crow + 1) * src.strides[1]];
                            if shape.wide_16 {
                                if shape.swap_uv {
                                    narrow_pairs(s, v_scratch, u_scratch, cw, shape.high_bits);
                                } else {
                                    narrow_pairs(s, u_scratch, v_scratch, cw, shape.high_bits);
                                }
                            } else if shape.swap_uv {
                                deinterleave_u8_pairs(s, v_scratch, u_scratch, cw);
                            } else {
                                deinterleave_u8_pairs(s, u_scratch, v_scratch, cw);
                            }
                        } else {
                            let su = &src.planes[u_idx]
                                [crow * src.strides[u_idx]..(crow + 1) * src.strides[u_idx]];
                            let sv = &src.planes[v_idx]
                                [crow * src.strides[v_idx]..(crow + 1) * src.strides[v_idx]];
                            narrow_row(su, u_scratch, cw, shape.high_bits);
                            narrow_row(sv, v_scratch, cw, shape.high_bits);
                        }
                        loaded_chroma_row = Some(crow);
                    }
                    (u_scratch, v_scratch)
                } else {
                    (
                        &src.planes[u_idx]
                            [crow * src.strides[u_idx]..crow * src.strides[u_idx] + cw],
                        &src.planes[v_idx]
                            [crow * src.strides[v_idx]..crow * src.strides[v_idx] + cw],
                    )
                };

                yuv_row_dispatch(
                    matrix,
                    y_line,
                    u_line,
                    v_line,
                    w,
                    &mut dst[local * dst_stride..(local + 1) * dst_stride],
                    stream,
                );
            }
            sfence_if_stream(stream);
        };

    if pixels >= PARALLEL_PIXEL_THRESHOLD
        && let Some(pool) = yuv_pool()
    {
        let total_threads = pool.current_num_threads() + 1;
        let band_rows = (h.div_ceil(total_threads).max(2) + 1) & !1;
        let chunk_bytes = band_rows * dst_stride;
        let mut chunks = bgra.chunks_mut(chunk_bytes);
        let first = chunks.next();
        let process = &process_band;
        let alloc_scratch = &make_scratch;
        pool.in_place_scope(|s| {
            for (idx, dst) in chunks.enumerate() {
                let band_idx = idx + 1;
                s.spawn(move |_| {
                    let mut scratch = alloc_scratch();
                    process(band_idx * band_rows, dst, &mut scratch);
                });
            }
            if let Some(dst) = first {
                let mut scratch = alloc_scratch();
                process(0, dst, &mut scratch);
            }
        });
    } else {
        let mut scratch = make_scratch();
        process_band(0, &mut bgra, &mut scratch);
    }

    out.width = src.width;
    out.height = src.height;
    out.stride = dst_stride;
    out.bgra = Arc::new(bgra);
    true
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn narrow_row_sse2(src: *const u8, dst: *mut u8, n: usize, high_bits: bool) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let bias = _mm_set1_epi16(if high_bits { 128 } else { 2 });
    let shift = _mm_cvtsi32_si128(if high_bits { 8 } else { 2 });
    let mut x = 0usize;
    while x + 16 <= n {
        // SAFETY: `x + 16 <= n`, so `src + 2*x` has 32 bytes and `dst + x` has 16 bytes.
        unsafe {
            let a = _mm_loadu_si128(src.add(x * 2) as *const __m128i);
            let b = _mm_loadu_si128(src.add((x + 8) * 2) as *const __m128i);
            let na = _mm_srl_epi16(_mm_adds_epu16(a, bias), shift);
            let nb = _mm_srl_epi16(_mm_adds_epu16(b, bias), shift);
            _mm_storeu_si128(dst.add(x) as *mut __m128i, _mm_packus_epi16(na, nb));
        }
        x += 16;
    }
    while x < n {
        // SAFETY: `x < n`.
        unsafe {
            let lo = *src.add(x * 2);
            let hi = *src.add(x * 2 + 1);
            *dst.add(x) = narrow_u16(u16::from_le_bytes([lo, hi]), high_bits);
        }
        x += 1;
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn narrow_row_avx2<const HIGH_BITS: bool>(src: *const u8, dst: *mut u8, n: usize) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let bias = _mm256_set1_epi16(if HIGH_BITS { 128 } else { 2 });
    let mut x = 0usize;
    while x + 64 <= n {
        // SAFETY: `x + 64 <= n`, so `src + 2*x` has 128 bytes and `dst + x` has 64 bytes.
        unsafe {
            let a0 = _mm256_adds_epu16(_mm256_loadu_si256(src.add(x * 2) as *const __m256i), bias);
            let b0 = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add((x + 16) * 2) as *const __m256i),
                bias,
            );
            let a1 = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add((x + 32) * 2) as *const __m256i),
                bias,
            );
            let b1 = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add((x + 48) * 2) as *const __m256i),
                bias,
            );
            let (na0, nb0, na1, nb1) = if HIGH_BITS {
                (
                    _mm256_srli_epi16::<8>(a0),
                    _mm256_srli_epi16::<8>(b0),
                    _mm256_srli_epi16::<8>(a1),
                    _mm256_srli_epi16::<8>(b1),
                )
            } else {
                (
                    _mm256_srli_epi16::<2>(a0),
                    _mm256_srli_epi16::<2>(b0),
                    _mm256_srli_epi16::<2>(a1),
                    _mm256_srli_epi16::<2>(b1),
                )
            };
            let o0 = _mm256_permute4x64_epi64(_mm256_packus_epi16(na0, nb0), 0xD8);
            let o1 = _mm256_permute4x64_epi64(_mm256_packus_epi16(na1, nb1), 0xD8);
            _mm256_storeu_si256(dst.add(x) as *mut __m256i, o0);
            _mm256_storeu_si256(dst.add(x + 32) as *mut __m256i, o1);
        }
        x += 64;
    }
    while x + 32 <= n {
        // SAFETY: `x + 32 <= n`, so `src + 2*x` has 64 bytes and `dst + x` has 32 bytes.
        unsafe {
            let a = _mm256_adds_epu16(_mm256_loadu_si256(src.add(x * 2) as *const __m256i), bias);
            let b = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add((x + 16) * 2) as *const __m256i),
                bias,
            );
            let (na, nb) = if HIGH_BITS {
                (_mm256_srli_epi16::<8>(a), _mm256_srli_epi16::<8>(b))
            } else {
                (_mm256_srli_epi16::<2>(a), _mm256_srli_epi16::<2>(b))
            };
            let ordered = _mm256_permute4x64_epi64(_mm256_packus_epi16(na, nb), 0xD8);
            _mm256_storeu_si256(dst.add(x) as *mut __m256i, ordered);
        }
        x += 32;
    }
    if x < n {
        // SAFETY: remaining slice `[x..n]` is in bounds.
        unsafe { narrow_row_sse2(src.add(x * 2), dst.add(x), n - x, HIGH_BITS) };
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn narrow_pairs_sse2(
    src: *const u8,
    first: *mut u8,
    second: *mut u8,
    pairs: usize,
    high_bits: bool,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let bias = _mm_set1_epi16(if high_bits { 128 } else { 2 });
    let shift = _mm_cvtsi32_si128(if high_bits { 8 } else { 2 });
    let most = _mm_set1_epi16(255);
    let low = _mm_set1_epi32(0xffff);
    let mut x = 0usize;
    while x + 8 <= pairs {
        // SAFETY: `x + 8 <= pairs`, so `src + 4*x` has 32 bytes and `first`/`second + x` have 8 bytes.
        unsafe {
            let a = _mm_min_epi16(
                _mm_srl_epi16(
                    _mm_adds_epu16(_mm_loadu_si128(src.add(x * 4) as *const __m128i), bias),
                    shift,
                ),
                most,
            );
            let b = _mm_min_epi16(
                _mm_srl_epi16(
                    _mm_adds_epu16(_mm_loadu_si128(src.add(x * 4 + 16) as *const __m128i), bias),
                    shift,
                ),
                most,
            );
            let firsts = _mm_packs_epi32(_mm_and_si128(a, low), _mm_and_si128(b, low));
            let seconds = _mm_packs_epi32(_mm_srli_epi32(a, 16), _mm_srli_epi32(b, 16));
            _mm_storel_epi64(
                first.add(x) as *mut __m128i,
                _mm_packus_epi16(firsts, firsts),
            );
            _mm_storel_epi64(
                second.add(x) as *mut __m128i,
                _mm_packus_epi16(seconds, seconds),
            );
        }
        x += 8;
    }
    while x < pairs {
        // SAFETY: `x < pairs`.
        unsafe {
            let u = u16::from_le_bytes([*src.add(x * 4), *src.add(x * 4 + 1)]);
            let v = u16::from_le_bytes([*src.add(x * 4 + 2), *src.add(x * 4 + 3)]);
            *first.add(x) = narrow_u16(u, high_bits);
            *second.add(x) = narrow_u16(v, high_bits);
        }
        x += 1;
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn narrow_pairs_avx2<const HIGH_BITS: bool>(
    src: *const u8,
    first: *mut u8,
    second: *mut u8,
    pairs: usize,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let bias = _mm256_set1_epi16(if HIGH_BITS { 128 } else { 2 });
    let shuf = _mm256_setr_epi8(
        0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7, 9, 11, 13, 15, 0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5,
        7, 9, 11, 13, 15,
    );
    let mut x = 0usize;
    while x + 32 <= pairs {
        // SAFETY: `x + 32 <= pairs`, so `src + 4*x` has 128 bytes and `first`/`second + x` have 32 bytes.
        unsafe {
            let a0 = _mm256_adds_epu16(_mm256_loadu_si256(src.add(x * 4) as *const __m256i), bias);
            let b0 = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add(x * 4 + 32) as *const __m256i),
                bias,
            );
            let a1 = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add(x * 4 + 64) as *const __m256i),
                bias,
            );
            let b1 = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add(x * 4 + 96) as *const __m256i),
                bias,
            );
            let (na0, nb0, na1, nb1) = if HIGH_BITS {
                (
                    _mm256_srli_epi16::<8>(a0),
                    _mm256_srli_epi16::<8>(b0),
                    _mm256_srli_epi16::<8>(a1),
                    _mm256_srli_epi16::<8>(b1),
                )
            } else {
                (
                    _mm256_srli_epi16::<2>(a0),
                    _mm256_srli_epi16::<2>(b0),
                    _mm256_srli_epi16::<2>(a1),
                    _mm256_srli_epi16::<2>(b1),
                )
            };
            let s0 = _mm256_shuffle_epi32::<0xD8>(_mm256_permute4x64_epi64(
                _mm256_shuffle_epi8(_mm256_packus_epi16(na0, nb0), shuf),
                0xD8,
            ));
            let s1 = _mm256_shuffle_epi32::<0xD8>(_mm256_permute4x64_epi64(
                _mm256_shuffle_epi8(_mm256_packus_epi16(na1, nb1), shuf),
                0xD8,
            ));
            let u32 = _mm256_permute2x128_si256(s0, s1, 0x20);
            let v32 = _mm256_permute2x128_si256(s0, s1, 0x31);
            _mm256_storeu_si256(first.add(x) as *mut __m256i, u32);
            _mm256_storeu_si256(second.add(x) as *mut __m256i, v32);
        }
        x += 32;
    }
    while x + 16 <= pairs {
        // SAFETY: `x + 16 <= pairs`, so `src + 4*x` has 64 bytes and `first`/`second + x` have 16 bytes.
        unsafe {
            let a = _mm256_adds_epu16(_mm256_loadu_si256(src.add(x * 4) as *const __m256i), bias);
            let b = _mm256_adds_epu16(
                _mm256_loadu_si256(src.add(x * 4 + 32) as *const __m256i),
                bias,
            );
            let (na, nb) = if HIGH_BITS {
                (_mm256_srli_epi16::<8>(a), _mm256_srli_epi16::<8>(b))
            } else {
                (_mm256_srli_epi16::<2>(a), _mm256_srli_epi16::<2>(b))
            };
            let packed = _mm256_permute4x64_epi64(_mm256_packus_epi16(na, nb), 0xD8);
            let split = _mm256_permute4x64_epi64(_mm256_shuffle_epi8(packed, shuf), 0xD8);
            _mm_storeu_si128(first.add(x) as *mut __m128i, _mm256_castsi256_si128(split));
            _mm_storeu_si128(
                second.add(x) as *mut __m128i,
                _mm256_extracti128_si256(split, 1),
            );
        }
        x += 16;
    }
    if x < pairs {
        // SAFETY: remaining pairs `[x..pairs]` are in bounds.
        unsafe {
            narrow_pairs_sse2(
                src.add(x * 4),
                first.add(x),
                second.add(x),
                pairs - x,
                HIGH_BITS,
            );
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn deinterleave_u8_avx2(src: *const u8, first: *mut u8, second: *mut u8, pairs: usize) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let shuf = _mm256_setr_epi8(
        0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5, 7, 9, 11, 13, 15, 0, 2, 4, 6, 8, 10, 12, 14, 1, 3, 5,
        7, 9, 11, 13, 15,
    );
    let mut x = 0usize;
    while x + 16 <= pairs {
        // SAFETY: `x + 16 <= pairs`, so `src + 2*x` has 32 bytes and `first`/`second + x` have 16 bytes.
        unsafe {
            let v = _mm256_loadu_si256(src.add(x * 2) as *const __m256i);
            let split = _mm256_permute4x64_epi64(_mm256_shuffle_epi8(v, shuf), 0xD8);
            _mm_storeu_si128(first.add(x) as *mut __m128i, _mm256_castsi256_si128(split));
            _mm_storeu_si128(
                second.add(x) as *mut __m128i,
                _mm256_extracti128_si256(split, 1),
            );
        }
        x += 16;
    }
    while x < pairs {
        // SAFETY: `x < pairs`.
        unsafe {
            *first.add(x) = *src.add(x * 2);
            *second.add(x) = *src.add(x * 2 + 1);
        }
        x += 1;
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[inline]
const fn pack_pair(a: i32, b: i32) -> i32 {
    (((b as u32) << 16) | ((a as u32) & 0xffff)) as i32
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "sse2")]
unsafe fn yuv_row_sse2(
    m: YuvMatrix,
    y: *const u8,
    u: *const u8,
    v: *const u8,
    width: usize,
    bgra: *mut u8,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let round = 1i32 << (m.shift.saturating_sub(1));
    let k_yv = _mm_set1_epi32(pack_pair(m.cy, m.rv));
    let k_yu = _mm_set1_epi32(pack_pair(m.cy, m.bu));
    let k_yug = _mm_set1_epi32(pack_pair(m.cy, m.gu));
    let k_v1 = _mm_set1_epi32(pack_pair(m.gv, round));
    let v_round = _mm_set1_epi32(round);
    let v_shift = _mm_cvtsi32_si128(m.shift as i32);
    let zero = _mm_setzero_si128();
    let one = _mm_set1_epi16(1);
    let y_off = _mm_set1_epi16(m.y_offset as i16);
    let c128 = _mm_set1_epi16(128);
    let alpha = _mm_set1_epi8(-1);

    let mut x = 0usize;
    while x + 16 <= width {
        // SAFETY: `x + 16 <= width`, so `y + x` has 16 bytes, `u`/`v + x/2` have 8 bytes, `bgra + 4*x` has 64 bytes.
        unsafe {
            let y8 = _mm_loadu_si128(y.add(x) as *const __m128i);
            let u16v = _mm_sub_epi16(
                _mm_unpacklo_epi8(_mm_loadl_epi64(u.add(x / 2) as *const __m128i), zero),
                c128,
            );
            let v16v = _mm_sub_epi16(
                _mm_unpacklo_epi8(_mm_loadl_epi64(v.add(x / 2) as *const __m128i), zero),
                c128,
            );

            let compute_eight = |yy: __m128i, uu: __m128i, vv: __m128i| {
                let yv_lo = _mm_unpacklo_epi16(yy, vv);
                let yv_hi = _mm_unpackhi_epi16(yy, vv);
                let yu_lo = _mm_unpacklo_epi16(yy, uu);
                let yu_hi = _mm_unpackhi_epi16(yy, uu);
                let v1_lo = _mm_unpacklo_epi16(vv, one);
                let v1_hi = _mm_unpackhi_epi16(vv, one);

                let r = _mm_packs_epi32(
                    _mm_sra_epi32(_mm_add_epi32(_mm_madd_epi16(yv_lo, k_yv), v_round), v_shift),
                    _mm_sra_epi32(_mm_add_epi32(_mm_madd_epi16(yv_hi, k_yv), v_round), v_shift),
                );
                let b = _mm_packs_epi32(
                    _mm_sra_epi32(_mm_add_epi32(_mm_madd_epi16(yu_lo, k_yu), v_round), v_shift),
                    _mm_sra_epi32(_mm_add_epi32(_mm_madd_epi16(yu_hi, k_yu), v_round), v_shift),
                );
                let g = _mm_packs_epi32(
                    _mm_sra_epi32(
                        _mm_add_epi32(_mm_madd_epi16(yu_lo, k_yug), _mm_madd_epi16(v1_lo, k_v1)),
                        v_shift,
                    ),
                    _mm_sra_epi32(
                        _mm_add_epi32(_mm_madd_epi16(yu_hi, k_yug), _mm_madd_epi16(v1_hi, k_v1)),
                        v_shift,
                    ),
                );
                (b, g, r)
            };

            let (b0, g0, r0) = compute_eight(
                _mm_sub_epi16(_mm_unpacklo_epi8(y8, zero), y_off),
                _mm_unpacklo_epi16(u16v, u16v),
                _mm_unpacklo_epi16(v16v, v16v),
            );
            let (b1, g1, r1) = compute_eight(
                _mm_sub_epi16(_mm_unpackhi_epi8(y8, zero), y_off),
                _mm_unpackhi_epi16(u16v, u16v),
                _mm_unpackhi_epi16(v16v, v16v),
            );
            let b = _mm_packus_epi16(b0, b1);
            let g = _mm_packus_epi16(g0, g1);
            let r = _mm_packus_epi16(r0, r1);
            let bg_lo = _mm_unpacklo_epi8(b, g);
            let bg_hi = _mm_unpackhi_epi8(b, g);
            let ra_lo = _mm_unpacklo_epi8(r, alpha);
            let ra_hi = _mm_unpackhi_epi8(r, alpha);
            _mm_storeu_si128(
                bgra.add(x * 4) as *mut __m128i,
                _mm_unpacklo_epi16(bg_lo, ra_lo),
            );
            _mm_storeu_si128(
                bgra.add(x * 4 + 16) as *mut __m128i,
                _mm_unpackhi_epi16(bg_lo, ra_lo),
            );
            _mm_storeu_si128(
                bgra.add(x * 4 + 32) as *mut __m128i,
                _mm_unpacklo_epi16(bg_hi, ra_hi),
            );
            _mm_storeu_si128(
                bgra.add(x * 4 + 48) as *mut __m128i,
                _mm_unpackhi_epi16(bg_hi, ra_hi),
            );
        }
        x += 16;
    }
    if x < width {
        let rem = width - x;
        // SAFETY: remaining slices are in bounds.
        unsafe {
            yuv_row_scalar(
                m,
                std::slice::from_raw_parts(y.add(x), rem),
                std::slice::from_raw_parts(u.add(x / 2), rem.div_ceil(2)),
                std::slice::from_raw_parts(v.add(x / 2), rem.div_ceil(2)),
                rem,
                std::slice::from_raw_parts_mut(bgra.add(x * 4), rem * 4),
            );
        }
    }
}

#[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
#[target_feature(enable = "avx2")]
unsafe fn yuv_row_avx2<const SHIFT10: bool, const STREAM: bool>(
    m: YuvMatrix,
    y: *const u8,
    u: *const u8,
    v: *const u8,
    width: usize,
    bgra: *mut u8,
) {
    #[cfg(target_arch = "x86")]
    use std::arch::x86::*;
    #[cfg(target_arch = "x86_64")]
    use std::arch::x86_64::*;

    let round = 1i32 << (m.shift.saturating_sub(1));
    let k_y1 = _mm256_set1_epi32(pack_pair(m.cy, round));
    let k_rv = _mm256_set1_epi32(pack_pair(0, m.rv));
    let k_bu = _mm256_set1_epi32(pack_pair(m.bu, 0));
    let k_guv = _mm256_set1_epi32(pack_pair(m.gu, m.gv));
    let v_shift = _mm_cvtsi32_si128(m.shift as i32);
    let one = _mm256_set1_epi16(1);
    let y_off = _mm256_set1_epi16(m.y_offset as i16);
    let c128 = _mm_set1_epi16(128);
    let alpha = _mm256_set1_epi8(-1);
    let aligned_stream = STREAM && ((bgra as usize) & 31) == 0;

    macro_rules! compute_16 {
        ($x_off:expr) => {{
            let y16 = _mm256_sub_epi16(
                _mm256_cvtepu8_epi16(_mm_loadu_si128(y.add($x_off) as *const __m128i)),
                y_off,
            );
            let yb_lo = _mm256_madd_epi16(_mm256_unpacklo_epi16(y16, one), k_y1);
            let yb_hi = _mm256_madd_epi16(_mm256_unpackhi_epi16(y16, one), k_y1);

            let u16 = _mm_sub_epi16(
                _mm_cvtepu8_epi16(_mm_loadl_epi64(u.add($x_off / 2) as *const __m128i)),
                c128,
            );
            let v16 = _mm_sub_epi16(
                _mm_cvtepu8_epi16(_mm_loadl_epi64(v.add($x_off / 2) as *const __m128i)),
                c128,
            );
            let uv = _mm256_inserti128_si256::<1>(
                _mm256_castsi128_si256(_mm_unpacklo_epi16(u16, v16)),
                _mm_unpackhi_epi16(u16, v16),
            );

            let rc = _mm256_madd_epi16(uv, k_rv);
            let bc = _mm256_madd_epi16(uv, k_bu);
            let gc = _mm256_madd_epi16(uv, k_guv);

            let r_lo = _mm256_add_epi32(yb_lo, _mm256_unpacklo_epi32(rc, rc));
            let r_hi = _mm256_add_epi32(yb_hi, _mm256_unpackhi_epi32(rc, rc));
            let b_lo = _mm256_add_epi32(yb_lo, _mm256_unpacklo_epi32(bc, bc));
            let b_hi = _mm256_add_epi32(yb_hi, _mm256_unpackhi_epi32(bc, bc));
            let g_lo = _mm256_add_epi32(yb_lo, _mm256_unpacklo_epi32(gc, gc));
            let g_hi = _mm256_add_epi32(yb_hi, _mm256_unpackhi_epi32(gc, gc));

            if SHIFT10 {
                (
                    _mm256_packs_epi32(
                        _mm256_srai_epi32::<10>(b_lo),
                        _mm256_srai_epi32::<10>(b_hi),
                    ),
                    _mm256_packs_epi32(
                        _mm256_srai_epi32::<10>(g_lo),
                        _mm256_srai_epi32::<10>(g_hi),
                    ),
                    _mm256_packs_epi32(
                        _mm256_srai_epi32::<10>(r_lo),
                        _mm256_srai_epi32::<10>(r_hi),
                    ),
                )
            } else {
                (
                    _mm256_packs_epi32(
                        _mm256_sra_epi32(b_lo, v_shift),
                        _mm256_sra_epi32(b_hi, v_shift),
                    ),
                    _mm256_packs_epi32(
                        _mm256_sra_epi32(g_lo, v_shift),
                        _mm256_sra_epi32(g_hi, v_shift),
                    ),
                    _mm256_packs_epi32(
                        _mm256_sra_epi32(r_lo, v_shift),
                        _mm256_sra_epi32(r_hi, v_shift),
                    ),
                )
            }
        }};
    }

    let mut x = 0usize;
    while x + 32 <= width {
        // SAFETY: `x + 32 <= width`, so `y + x` has 32 bytes, `u`/`v + x/2` have 16 bytes, `bgra + 4*x` has 128 bytes.
        unsafe {
            let (b16_0, g16_0, r16_0) = compute_16!(x);
            let (b16_1, g16_1, r16_1) = compute_16!(x + 16);

            let b8 = _mm256_packus_epi16(b16_0, b16_1);
            let g8 = _mm256_packus_epi16(g16_0, g16_1);
            let r8 = _mm256_packus_epi16(r16_0, r16_1);

            let bg_lo = _mm256_unpacklo_epi8(b8, g8);
            let bg_hi = _mm256_unpackhi_epi8(b8, g8);
            let ra_lo = _mm256_unpacklo_epi8(r8, alpha);
            let ra_hi = _mm256_unpackhi_epi8(r8, alpha);

            let p0 = _mm256_unpacklo_epi16(bg_lo, ra_lo);
            let p1 = _mm256_unpackhi_epi16(bg_lo, ra_lo);
            let p2 = _mm256_unpacklo_epi16(bg_hi, ra_hi);
            let p3 = _mm256_unpackhi_epi16(bg_hi, ra_hi);

            let o0 = _mm256_permute2x128_si256(p0, p1, 0x20);
            let o1 = _mm256_permute2x128_si256(p0, p1, 0x31);
            let o2 = _mm256_permute2x128_si256(p2, p3, 0x20);
            let o3 = _mm256_permute2x128_si256(p2, p3, 0x31);
            if aligned_stream {
                _mm256_stream_si256(bgra.add(x * 4) as *mut __m256i, o0);
                _mm256_stream_si256(bgra.add(x * 4 + 32) as *mut __m256i, o1);
                _mm256_stream_si256(bgra.add(x * 4 + 64) as *mut __m256i, o2);
                _mm256_stream_si256(bgra.add(x * 4 + 96) as *mut __m256i, o3);
            } else {
                _mm256_storeu_si256(bgra.add(x * 4) as *mut __m256i, o0);
                _mm256_storeu_si256(bgra.add(x * 4 + 32) as *mut __m256i, o1);
                _mm256_storeu_si256(bgra.add(x * 4 + 64) as *mut __m256i, o2);
                _mm256_storeu_si256(bgra.add(x * 4 + 96) as *mut __m256i, o3);
            }
        }
        x += 32;
    }
    while x + 16 <= width {
        // SAFETY: `x + 16 <= width`, so `y + x` has 16 bytes, `u`/`v + x/2` have 8 bytes, `bgra + 4*x` has 64 bytes.
        unsafe {
            let (b16, g16, r16) = compute_16!(x);
            let b8 = _mm256_packus_epi16(b16, b16);
            let g8 = _mm256_packus_epi16(g16, g16);
            let r8 = _mm256_packus_epi16(r16, r16);
            let bg = _mm256_unpacklo_epi8(b8, g8);
            let ra = _mm256_unpacklo_epi8(r8, alpha);
            let p0 = _mm256_unpacklo_epi16(bg, ra);
            let p1 = _mm256_unpackhi_epi16(bg, ra);
            let out_lo = _mm256_permute2x128_si256(p0, p1, 0x20);
            let out_hi = _mm256_permute2x128_si256(p0, p1, 0x31);
            if aligned_stream {
                _mm256_stream_si256(bgra.add(x * 4) as *mut __m256i, out_lo);
                _mm256_stream_si256(bgra.add(x * 4 + 32) as *mut __m256i, out_hi);
            } else {
                _mm256_storeu_si256(bgra.add(x * 4) as *mut __m256i, out_lo);
                _mm256_storeu_si256(bgra.add(x * 4 + 32) as *mut __m256i, out_hi);
            }
        }
        x += 16;
    }
    if x < width {
        let rem = width - x;
        // SAFETY: remaining slices are in bounds.
        unsafe {
            yuv_row_scalar(
                m,
                std::slice::from_raw_parts(y.add(x), rem),
                std::slice::from_raw_parts(u.add(x / 2), rem.div_ceil(2)),
                std::slice::from_raw_parts(v.add(x / 2), rem.div_ceil(2)),
                rem,
                std::slice::from_raw_parts_mut(bgra.add(x * 4), rem * 4),
            );
        }
    }
}
