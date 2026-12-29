use hikari_video::overlay::{PixelOrder, PixelRect, blend_ass_bitmap_plain};
use std::cell::UnsafeCell;
use std::ffi::c_void;
use std::ptr;
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};
use std::thread::{self, Thread};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlendPath {
    Plain,
    Sse2,
    Avx2,
}

impl BlendPath {
    pub const fn name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::Sse2 => "SSE2",
            Self::Avx2 => "AVX2",
        }
    }
}

pub fn blend_path() -> BlendPath {
    static PATH: OnceLock<BlendPath> = OnceLock::new();
    *PATH.get_or_init(|| {
        #[cfg(target_arch = "x86_64")]
        {
            if std::arch::is_x86_feature_detected!("avx2") {
                BlendPath::Avx2
            } else {
                BlendPath::Sse2
            }
        }
        #[cfg(not(target_arch = "x86_64"))]
        {
            BlendPath::Plain
        }
    })
}

pub fn blend_path_available(path: BlendPath) -> bool {
    match path {
        BlendPath::Plain => true,
        BlendPath::Sse2 => blend_path() != BlendPath::Plain,
        BlendPath::Avx2 => blend_path() == BlendPath::Avx2,
    }
}

#[cfg(target_arch = "x86_64")]
mod x86 {
    use hikari_video::overlay::{PixelOrder, div255_round};
    use std::arch::x86_64::*;

    #[inline(always)]
    unsafe fn div255_x8(x: __m128i) -> __m128i {
        // SAFETY: SSE2 is baseline on x86_64.
        unsafe {
            let x = _mm_add_epi16(x, _mm_set1_epi16(128));
            _mm_srli_epi16(_mm_add_epi16(x, _mm_srli_epi16(x, 8)), 8)
        }
    }

    #[inline(always)]
    unsafe fn colour_of(color: u32, order: PixelOrder) -> __m128i {
        let r = (color >> 24) as i16;
        let g = ((color >> 16) & 0xff) as i16;
        let b = ((color >> 8) & 0xff) as i16;
        // SAFETY: SSE2 is baseline on x86_64.
        unsafe {
            match order {
                PixelOrder::Bgra => _mm_setr_epi16(b, g, r, 255, b, g, r, 255),
                PixelOrder::Rgba => _mm_setr_epi16(r, g, b, 255, r, g, b, 255),
            }
        }
    }

    #[inline(always)]
    fn solid_pixel_u32(color: u32, order: PixelOrder) -> u32 {
        let r = color >> 24;
        let g = (color >> 16) & 0xff;
        let b = (color >> 8) & 0xff;
        match order {
            PixelOrder::Bgra => b | (g << 8) | (r << 16) | (0xff << 24),
            PixelOrder::Rgba => r | (g << 8) | (b << 16) | (0xff << 24),
        }
    }

    #[inline(always)]
    unsafe fn blend_four_sse2(row: *mut u8, coverage: u32, colour: __m128i, opacity: __m128i) {
        // SAFETY: caller guarantees `row` points to 16 writable bytes and SSE2 is baseline.
        unsafe {
            let zero = _mm_setzero_si128();
            let full = _mm_set1_epi16(255);
            let v = _mm_unpacklo_epi8(_mm_cvtsi32_si128(coverage as i32), zero);
            let alpha = div255_x8(_mm_mullo_epi16(v, opacity));
            let alpha = _mm_unpacklo_epi16(alpha, alpha);
            let alpha_lo = _mm_unpacklo_epi32(alpha, alpha);
            let alpha_hi = _mm_unpackhi_epi32(alpha, alpha);
            let pixels = _mm_loadu_si128(row.cast::<__m128i>());
            let lo = _mm_unpacklo_epi8(pixels, zero);
            let hi = _mm_unpackhi_epi8(pixels, zero);
            let lo = div255_x8(_mm_add_epi16(
                _mm_mullo_epi16(colour, alpha_lo),
                _mm_mullo_epi16(lo, _mm_sub_epi16(full, alpha_lo)),
            ));
            let hi = div255_x8(_mm_add_epi16(
                _mm_mullo_epi16(colour, alpha_hi),
                _mm_mullo_epi16(hi, _mm_sub_epi16(full, alpha_hi)),
            ));
            _mm_storeu_si128(row.cast::<__m128i>(), _mm_packus_epi16(lo, hi));
        }
    }

    #[inline(always)]
    fn blend_tail_scalar(
        row: &mut [u8],
        cover: &[u8],
        from_x: usize,
        width: usize,
        opacity: u32,
        channels: [u32; 4],
    ) {
        for x in from_x..width {
            let alpha = div255_round(opacity * cover[x] as u32);
            if alpha == 0 {
                continue;
            }
            let inv = 255 - alpha;
            let px = &mut row[x * 4..x * 4 + 4];
            for c in 0..4 {
                px[c] = div255_round(channels[c] * alpha + px[c] as u32 * inv) as u8;
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub unsafe fn blend_sse2(
        dst: &mut [u8],
        dst_stride: usize,
        src: &[u8],
        src_stride: usize,
        width: usize,
        height: usize,
        color: u32,
        order: PixelOrder,
    ) {
        let opacity = 255 - (color & 0xff);
        let r = color >> 24;
        let g = (color >> 16) & 0xff;
        let b = (color >> 8) & 0xff;
        let channels = match order {
            PixelOrder::Bgra => [b, g, r, 255],
            PixelOrder::Rgba => [r, g, b, 255],
        };
        let wide = width & !3;
        // SAFETY: SSE2 is baseline and row/cover slices are bounds-checked by caller.
        unsafe {
            let colour = colour_of(color, order);
            let opacity_vec = _mm_set1_epi16(opacity as i16);
            for y in 0..height {
                let row = &mut dst[y * dst_stride..y * dst_stride + width * 4];
                let cover = &src[y * src_stride..y * src_stride + width];
                let mut x = 0;
                while x < wide {
                    let coverage =
                        u32::from_ne_bytes(cover[x..x + 4].try_into().expect("4 coverage bytes"));
                    if coverage != 0 {
                        blend_four_sse2(row.as_mut_ptr().add(x * 4), coverage, colour, opacity_vec);
                    }
                    x += 4;
                }
                if wide < width {
                    blend_tail_scalar(row, cover, wide, width, opacity, channels);
                }
            }
        }
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn div255_x8_avx2(x: __m128i) -> __m128i {
        let x = _mm_add_epi16(x, _mm_set1_epi16(128));
        _mm_srli_epi16(_mm_add_epi16(x, _mm_srli_epi16(x, 8)), 8)
    }

    #[target_feature(enable = "avx2")]
    #[inline]
    unsafe fn div255_x16(x: __m256i) -> __m256i {
        let x = _mm256_add_epi16(x, _mm256_set1_epi16(128));
        _mm256_srli_epi16(_mm256_add_epi16(x, _mm256_srli_epi16(x, 8)), 8)
    }

    #[target_feature(enable = "avx2")]
    #[allow(clippy::too_many_arguments)]
    pub unsafe fn blend_avx2_raw(
        dst_ptr: *mut u8,
        dst_stride: usize,
        src_ptr: *const u8,
        src_stride: usize,
        width: usize,
        height: usize,
        color: u32,
        order: PixelOrder,
    ) {
        let opacity = 255 - (color & 0xff);
        let r = color >> 24;
        let g = (color >> 16) & 0xff;
        let b = (color >> 8) & 0xff;
        let channels = match order {
            PixelOrder::Bgra => [b, g, r, 255],
            PixelOrder::Rgba => [r, g, b, 255],
        };
        let wide8 = width & !7;
        let wide4 = width & !3;
        // SAFETY: target_feature(avx2) is active and caller validated pointer bounds.
        unsafe {
            let zero = _mm256_setzero_si256();
            let colour4 = colour_of(color, order);
            let opacity8 = _mm_set1_epi16(opacity as i16);
            let colour = _mm256_broadcastsi128_si256(colour4);
            let full = _mm256_set1_epi16(255);
            let solid_x8 = _mm256_set1_epi32(solid_pixel_u32(color, order) as i32);
            let mask_raw_lo = _mm256_setr_epi8(
                0, -1, 0, -1, 0, -1, 0, -1, 1, -1, 1, -1, 1, -1, 1, -1, 4, -1, 4, -1, 4, -1, 4, -1,
                5, -1, 5, -1, 5, -1, 5, -1,
            );
            let mask_raw_hi = _mm256_setr_epi8(
                2, -1, 2, -1, 2, -1, 2, -1, 3, -1, 3, -1, 3, -1, 3, -1, 6, -1, 6, -1, 6, -1, 6, -1,
                7, -1, 7, -1, 7, -1, 7, -1,
            );
            let mask_u16_lo = _mm256_setr_epi8(
                0, -1, 0, -1, 0, -1, 0, -1, 2, -1, 2, -1, 2, -1, 2, -1, 8, -1, 8, -1, 8, -1, 8, -1,
                10, -1, 10, -1, 10, -1, 10, -1,
            );
            let mask_u16_hi = _mm256_setr_epi8(
                4, -1, 4, -1, 4, -1, 4, -1, 6, -1, 6, -1, 6, -1, 6, -1, 12, -1, 12, -1, 12, -1, 12,
                -1, 14, -1, 14, -1, 14, -1, 14, -1,
            );

            for y in 0..height {
                let row_ptr = dst_ptr.add(y * dst_stride);
                let cover_ptr = src_ptr.add(y * src_stride);
                let mut x = 0;
                if opacity == 255 {
                    while x < wide8 {
                        let coverage = cover_ptr.add(x).cast::<u64>().read_unaligned();
                        if coverage == 0 {
                            x += 8;
                            continue;
                        }
                        let at = row_ptr.add(x * 4);
                        if coverage == u64::MAX {
                            _mm256_storeu_si256(at.cast::<__m256i>(), solid_x8);
                            x += 8;
                            continue;
                        }
                        let cov_vec = _mm256_set1_epi64x(coverage as i64);
                        let alpha_lo = _mm256_shuffle_epi8(cov_vec, mask_raw_lo);
                        let alpha_hi = _mm256_shuffle_epi8(cov_vec, mask_raw_hi);
                        let pixels = _mm256_loadu_si256(at.cast::<__m256i>());
                        let (lo, hi) = if _mm256_testz_si256(pixels, pixels) != 0 {
                            (
                                div255_x16(_mm256_mullo_epi16(colour, alpha_lo)),
                                div255_x16(_mm256_mullo_epi16(colour, alpha_hi)),
                            )
                        } else {
                            let dst_lo = _mm256_unpacklo_epi8(pixels, zero);
                            let dst_hi = _mm256_unpackhi_epi8(pixels, zero);
                            (
                                div255_x16(_mm256_add_epi16(
                                    _mm256_mullo_epi16(colour, alpha_lo),
                                    _mm256_mullo_epi16(dst_lo, _mm256_sub_epi16(full, alpha_lo)),
                                )),
                                div255_x16(_mm256_add_epi16(
                                    _mm256_mullo_epi16(colour, alpha_hi),
                                    _mm256_mullo_epi16(dst_hi, _mm256_sub_epi16(full, alpha_hi)),
                                )),
                            )
                        };
                        _mm256_storeu_si256(at.cast::<__m256i>(), _mm256_packus_epi16(lo, hi));
                        x += 8;
                    }
                } else {
                    while x < wide8 {
                        let coverage = cover_ptr.add(x).cast::<u64>().read_unaligned();
                        if coverage == 0 {
                            x += 8;
                            continue;
                        }
                        let at = row_ptr.add(x * 4);
                        let v = _mm_cvtepu8_epi16(_mm_cvtsi64_si128(coverage as i64));
                        let alpha = div255_x8_avx2(_mm_mullo_epi16(v, opacity8));
                        let a256 = _mm256_broadcastsi128_si256(alpha);
                        let alpha_lo = _mm256_shuffle_epi8(a256, mask_u16_lo);
                        let alpha_hi = _mm256_shuffle_epi8(a256, mask_u16_hi);
                        let pixels = _mm256_loadu_si256(at.cast::<__m256i>());
                        let (lo, hi) = if _mm256_testz_si256(pixels, pixels) != 0 {
                            (
                                div255_x16(_mm256_mullo_epi16(colour, alpha_lo)),
                                div255_x16(_mm256_mullo_epi16(colour, alpha_hi)),
                            )
                        } else {
                            let dst_lo = _mm256_unpacklo_epi8(pixels, zero);
                            let dst_hi = _mm256_unpackhi_epi8(pixels, zero);
                            (
                                div255_x16(_mm256_add_epi16(
                                    _mm256_mullo_epi16(colour, alpha_lo),
                                    _mm256_mullo_epi16(dst_lo, _mm256_sub_epi16(full, alpha_lo)),
                                )),
                                div255_x16(_mm256_add_epi16(
                                    _mm256_mullo_epi16(colour, alpha_hi),
                                    _mm256_mullo_epi16(dst_hi, _mm256_sub_epi16(full, alpha_hi)),
                                )),
                            )
                        };
                        _mm256_storeu_si256(at.cast::<__m256i>(), _mm256_packus_epi16(lo, hi));
                        x += 8;
                    }
                }
                while x < wide4 {
                    let coverage = cover_ptr.add(x).cast::<u32>().read_unaligned();
                    if coverage != 0 {
                        blend_four_sse2(row_ptr.add(x * 4), coverage, colour4, opacity8);
                    }
                    x += 4;
                }
                if wide4 < width {
                    let row = std::slice::from_raw_parts_mut(row_ptr, width * 4);
                    let cover = std::slice::from_raw_parts(cover_ptr, width);
                    blend_tail_scalar(row, cover, wide4, width, opacity, channels);
                }
            }
        }
    }
}

/// Clipped single-frame coverage bitmap descriptor used by `clear_and_blend_bands`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ClippedBitmap {
    pub dst_x: usize,
    pub dst_y: usize,
    pub width: usize,
    pub height: usize,
    pub src_ptr: *const u8,
    pub src_stride: usize,
    pub color: u32,
}

// SAFETY: `ClippedBitmap` is only shared across worker threads during a synchronous
// `clear_and_blend_bands` call while the caller holds the owning libass/slice memory alive.
unsafe impl Sync for ClippedBitmap {}
// SAFETY: same synchronous borrow lifetime as `Sync`.
unsafe impl Send for ClippedBitmap {}

const BAND_ROWS: usize = 64;
const MAX_OVERLAY_THREADS: usize = 6;
const PARALLEL_MIN_HEIGHT: usize = 256;
const PARALLEL_MIN_BLEND_PIXELS: usize = 196_608;
const PARALLEL_MIN_CLEAR_PIXELS: usize = 262_144;
const PARALLEL_PIXELS_PER_WORKER: usize = 262_144;

const SLOT_IDLE: u8 = 0;
const SLOT_RUNNING: u8 = 1;

struct BatchSync {
    remaining: AtomicUsize,
    caller: Thread,
}

#[derive(Clone, Copy)]
struct WorkerTask {
    data: *const c_void,
    call: unsafe fn(*const c_void),
    batch: *const BatchSync,
}

// SAFETY: `WorkerTask` pointers are only read by workers while the caller's join guard blocks on `batch.remaining == 0`.
unsafe impl Send for WorkerTask {}

struct WorkerSlot {
    state: AtomicU8,
    panicked: AtomicBool,
    task: UnsafeCell<Option<WorkerTask>>,
    thread: OnceLock<Thread>,
}

// SAFETY: `task` is only written by the exclusive slot owner while `state == SLOT_IDLE` and read by the worker while `state == SLOT_RUNNING`.
unsafe impl Sync for WorkerSlot {}

fn worker_main(slot: &'static WorkerSlot) {
    loop {
        while slot.state.load(Ordering::Acquire) != SLOT_RUNNING {
            thread::park();
        }
        // SAFETY: `state == SLOT_RUNNING` transfers exclusive read ownership of `slot.task` to this worker.
        let task = unsafe { (*slot.task.get()).take() }.expect("task present");
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            // SAFETY: caller's join guard keeps `task.data` live until `batch.remaining` reaches 0.
            unsafe { (task.call)(task.data) };
        }))
        .is_err();
        slot.panicked.store(panicked, Ordering::Release);
        // SAFETY: `batch` stays alive on the caller's stack until `remaining.fetch_sub(1)` below completes.
        let (caller, is_last) = unsafe {
            let batch = &*task.batch;
            let caller = batch.caller.clone();
            slot.state.store(SLOT_IDLE, Ordering::Release);
            let is_last = batch.remaining.fetch_sub(1, Ordering::AcqRel) == 1;
            (caller, is_last)
        };
        if is_last {
            caller.unpark();
        }
    }
}

pub(crate) struct OverlayPool {
    slots: &'static [WorkerSlot],
    idle: Mutex<Vec<usize>>,
}

impl OverlayPool {
    fn new(threads: usize) -> Option<Self> {
        let workers = threads.saturating_sub(1).min(MAX_OVERLAY_THREADS - 1);
        if workers == 0 {
            return None;
        }
        let mut slots = Vec::with_capacity(workers);
        for _ in 0..workers {
            slots.push(WorkerSlot {
                state: AtomicU8::new(SLOT_IDLE),
                panicked: AtomicBool::new(false),
                task: UnsafeCell::new(None),
                thread: OnceLock::new(),
            });
        }
        let slots: &'static [WorkerSlot] = Box::leak(slots.into_boxed_slice());
        let mut idle = Vec::with_capacity(workers);
        for (idx, slot) in slots.iter().enumerate() {
            if let Ok(handle) = thread::Builder::new()
                .name(format!("hikari-libass-blend-{idx}"))
                .spawn(move || worker_main(slot))
            {
                let _ = slot.thread.set(handle.thread().clone());
                idle.push(idx);
            }
        }
        if idle.is_empty() {
            return None;
        }
        Some(Self {
            slots,
            idle: Mutex::new(idle),
        })
    }

    #[cfg(any(feature = "vcpkg", test))]
    pub(crate) fn max_threads(&self) -> usize {
        self.slots.len() + 1
    }

    pub(crate) fn workers_for(&self, work: usize, work_per_worker: usize, items: usize) -> usize {
        if items <= 1 {
            return 0;
        }
        let by_work = work / work_per_worker.max(1);
        by_work.min(items - 1).min(self.slots.len())
    }

    pub(crate) fn run<F: Fn() + Sync>(&self, extra_workers: usize, f: &F) {
        if extra_workers == 0 {
            f();
            return;
        }
        let want = extra_workers.min(self.slots.len());
        let mut claimed = [0usize; MAX_OVERLAY_THREADS];
        let mut total_claimed = 0usize;
        {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            while total_claimed < want {
                let Some(idx) = idle.pop() else {
                    break;
                };
                claimed[total_claimed] = idx;
                total_claimed += 1;
            }
        }
        if total_claimed == 0 {
            f();
            return;
        }

        unsafe fn invoke<F: Fn() + Sync>(data: *const c_void) {
            // SAFETY: caller's join guard keeps `data` alive until `batch.remaining` reaches 0.
            let f = unsafe { &*data.cast::<F>() };
            f();
        }

        struct JoinGuard<'a> {
            pool: &'a OverlayPool,
            batch: &'a BatchSync,
            claimed: [usize; MAX_OVERLAY_THREADS],
            total_claimed: usize,
            active: bool,
        }

        impl Drop for JoinGuard<'_> {
            fn drop(&mut self) {
                if self.active {
                    while self.batch.remaining.load(Ordering::Acquire) != 0 {
                        thread::park();
                    }
                }
                if self.total_claimed > 0 {
                    let mut idle = self.pool.idle.lock().unwrap_or_else(|e| e.into_inner());
                    idle.extend_from_slice(&self.claimed[..self.total_claimed]);
                }
            }
        }

        let batch = BatchSync {
            remaining: AtomicUsize::new(total_claimed),
            caller: thread::current(),
        };
        let task = WorkerTask {
            data: ptr::from_ref(f).cast::<c_void>(),
            call: invoke::<F>,
            batch: ptr::from_ref(&batch),
        };
        let mut join = JoinGuard {
            pool: self,
            batch: &batch,
            claimed,
            total_claimed,
            active: true,
        };
        for &idx in &claimed[..total_claimed] {
            let slot = &self.slots[idx];
            slot.panicked.store(false, Ordering::Relaxed);
            // SAFETY: `idx` was exclusively popped from `self.idle` so `state == SLOT_IDLE`.
            unsafe {
                *slot.task.get() = Some(task);
            }
            slot.state.store(SLOT_RUNNING, Ordering::Release);
            if let Some(worker) = slot.thread.get() {
                worker.unpark();
            }
        }

        f();

        while batch.remaining.load(Ordering::Acquire) != 0 {
            thread::park();
        }
        join.active = false;
        let mut worker_panicked = false;
        for &idx in &claimed[..total_claimed] {
            worker_panicked |= self.slots[idx].panicked.load(Ordering::Acquire);
        }
        {
            let mut idle = self.idle.lock().unwrap_or_else(|e| e.into_inner());
            idle.extend_from_slice(&claimed[..total_claimed]);
        }
        join.total_claimed = 0;
        if worker_panicked {
            panic!("overlay worker thread panicked");
        }
    }
}

pub(crate) fn overlay_pool() -> Option<&'static OverlayPool> {
    static POOL: OnceLock<Option<OverlayPool>> = OnceLock::new();
    POOL.get_or_init(|| {
        let threads = thread::available_parallelism()
            .map_or(1, |n| n.get())
            .clamp(1, MAX_OVERLAY_THREADS);
        OverlayPool::new(threads)
    })
    .as_ref()
}

#[allow(clippy::too_many_arguments)]
unsafe fn render_band(
    band_dst: &mut [u8],
    dst_stride: usize,
    prev_boxes: &[PixelRect],
    bitmaps: &[ClippedBitmap],
    order: PixelOrder,
    path: BlendPath,
    by0: usize,
    by1: usize,
) {
    let band_ptr = band_dst.as_mut_ptr();
    for &rect in prev_boxes {
        if rect.is_empty() || rect.x < 0 || rect.y < 0 {
            continue;
        }
        let ry0 = (rect.y as usize).max(by0);
        let ry1 = (rect.y as usize)
            .saturating_add(rect.height as usize)
            .min(by1);
        if ry0 >= ry1 {
            continue;
        }
        let x_byte = rect.x as usize * 4;
        let row_bytes = rect.width as usize * 4;
        for y in ry0..ry1 {
            let local_y = y - by0;
            // SAFETY: caller validated every rect is inside `dst` and `band_dst` exclusively owns `[by0..by1)`.
            unsafe {
                ptr::write_bytes(band_ptr.add(local_y * dst_stride + x_byte), 0, row_bytes);
            }
        }
    }

    for bm in bitmaps {
        let iy0 = bm.dst_y.max(by0);
        let iy1 = bm.dst_y.saturating_add(bm.height).min(by1);
        if iy0 >= iy1 {
            continue;
        }
        let h = iy1 - iy0;
        let src_y_off = (iy0 - bm.dst_y) * bm.src_stride;
        let dst_off = (iy0 - by0) * dst_stride + bm.dst_x * 4;
        // SAFETY: `bm` bounds were validated inside `dst` and `band_dst` exclusively owns `[by0..by1)`.
        unsafe {
            let dptr = band_ptr.add(dst_off);
            let sptr = bm.src_ptr.add(src_y_off);
            blend_raw_with_path(
                path,
                dptr,
                dst_stride,
                sptr,
                bm.src_stride,
                bm.width,
                h,
                bm.color,
                order,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
unsafe fn blend_raw_with_path(
    path: BlendPath,
    dst_ptr: *mut u8,
    dst_stride: usize,
    src_ptr: *const u8,
    src_stride: usize,
    width: usize,
    height: usize,
    color: u32,
    order: PixelOrder,
) {
    #[cfg(target_arch = "x86_64")]
    {
        match path {
            BlendPath::Avx2 => {
                // SAFETY: `BlendPath::Avx2` is only produced when runtime AVX2 detection passed.
                unsafe {
                    x86::blend_avx2_raw(
                        dst_ptr, dst_stride, src_ptr, src_stride, width, height, color, order,
                    );
                }
                return;
            }
            BlendPath::Sse2 => {
                let dst_len = (height - 1) * dst_stride + width * 4;
                let src_len = (height - 1) * src_stride + width;
                // SAFETY: caller validated bounds for `width x height` and SSE2 is baseline.
                unsafe {
                    let dst = std::slice::from_raw_parts_mut(dst_ptr, dst_len);
                    let src = std::slice::from_raw_parts(src_ptr, src_len);
                    x86::blend_sse2(
                        dst, dst_stride, src, src_stride, width, height, color, order,
                    );
                }
                return;
            }
            BlendPath::Plain => {}
        }
    }
    let _ = path;
    let dst_len = (height - 1) * dst_stride + width * 4;
    let src_len = (height - 1) * src_stride + width;
    // SAFETY: caller validated bounds for `width x height`.
    let (dst, src) = unsafe {
        (
            std::slice::from_raw_parts_mut(dst_ptr, dst_len),
            std::slice::from_raw_parts(src_ptr, src_len),
        )
    };
    blend_ass_bitmap_plain(
        dst, dst_stride, src, src_stride, width, height, color, order,
    );
}

/// Clears `prev_boxes` and blends `bitmaps` into `dst` in cache-sized horizontal bands,
/// dispatching across a park-immediately worker pool for large frames.
///
/// # Safety
/// Every `ClippedBitmap` in `bitmaps` must have a valid `src_ptr` readable for
/// `(height - 1) * src_stride + width` bytes and fall within `(frame_width, frame_height)`.
#[allow(clippy::too_many_arguments)]
pub(crate) unsafe fn clear_and_blend_bands(
    dst: &mut [u8],
    dst_stride: usize,
    frame_width: usize,
    frame_height: usize,
    prev_boxes: &[PixelRect],
    bitmaps: &[ClippedBitmap],
    order: PixelOrder,
    path: BlendPath,
    allow_parallel: bool,
) {
    if frame_width == 0 || frame_height == 0 || (prev_boxes.is_empty() && bitmaps.is_empty()) {
        return;
    }
    let row_bytes = frame_width
        .checked_mul(4)
        .expect("frame_width * 4 overflow");
    assert!(dst_stride >= row_bytes);
    let min_dst_len = (frame_height - 1)
        .checked_mul(dst_stride)
        .and_then(|v| v.checked_add(row_bytes))
        .expect("dst buffer size overflow");
    assert!(dst.len() >= min_dst_len);
    for &rect in prev_boxes {
        if !rect.is_empty() {
            assert!(rect.x >= 0 && rect.y >= 0);
            let rx1 = (rect.x as usize)
                .checked_add(rect.width as usize)
                .expect("rect x + width overflow");
            let ry1 = (rect.y as usize)
                .checked_add(rect.height as usize)
                .expect("rect y + height overflow");
            assert!(rx1 <= frame_width);
            assert!(ry1 <= frame_height);
        }
    }
    for bm in bitmaps {
        let bx1 = bm
            .dst_x
            .checked_add(bm.width)
            .expect("bitmap dst_x + width overflow");
        let by1 = bm
            .dst_y
            .checked_add(bm.height)
            .expect("bitmap dst_y + height overflow");
        assert!(bx1 <= frame_width);
        assert!(by1 <= frame_height);
        assert!(bm.src_stride >= bm.width);
    }

    let effective_path = match path {
        #[cfg(target_arch = "x86_64")]
        BlendPath::Avx2 if std::arch::is_x86_feature_detected!("avx2") => BlendPath::Avx2,
        #[cfg(target_arch = "x86_64")]
        BlendPath::Avx2 => BlendPath::Sse2,
        other => other,
    };

    let clear_pixels: usize = prev_boxes
        .iter()
        .filter(|r| !r.is_empty())
        .fold(0usize, |acc, r| {
            acc.saturating_add((r.width as usize).saturating_mul(r.height as usize))
        });
    let blend_pixels: usize = bitmaps.iter().fold(0usize, |acc, b| {
        acc.saturating_add(b.width.saturating_mul(b.height))
    });

    let active_dst = &mut dst[..min_dst_len];
    let band_bytes = BAND_ROWS.saturating_mul(dst_stride);
    let work_pixels = blend_pixels.saturating_add(clear_pixels / 2);
    let use_parallel = allow_parallel
        && frame_height >= PARALLEL_MIN_HEIGHT
        && work_pixels >= PARALLEL_PIXELS_PER_WORKER
        && (blend_pixels >= PARALLEL_MIN_BLEND_PIXELS || clear_pixels >= PARALLEL_MIN_CLEAR_PIXELS);

    if use_parallel && let Some(pool) = overlay_pool() {
        let active: Vec<(usize, usize, usize)> = active_dst
            .chunks_mut(band_bytes)
            .enumerate()
            .filter_map(|(band_idx, band_dst)| {
                let by0 = band_idx * BAND_ROWS;
                let by1 = (by0 + BAND_ROWS).min(frame_height);
                let has_work = prev_boxes.iter().any(|rect| {
                    !rect.is_empty()
                        && rect.x >= 0
                        && rect.y >= 0
                        && (rect.y as usize) < by1
                        && (rect.y as usize).saturating_add(rect.height as usize) > by0
                }) || bitmaps.iter().any(|bm| {
                    bm.height > 0 && bm.dst_y < by1 && bm.dst_y.saturating_add(bm.height) > by0
                });
                has_work.then_some((band_idx, band_dst.as_mut_ptr() as usize, band_dst.len()))
            })
            .collect();
        let extra = pool.workers_for(work_pixels, PARALLEL_PIXELS_PER_WORKER, active.len());
        let next = AtomicUsize::new(0);
        pool.run(extra, &|| loop {
            let idx = next.fetch_add(1, Ordering::Relaxed);
            let Some(&(band_idx, ptr_addr, len)) = active.get(idx) else {
                break;
            };
            let by0 = band_idx * BAND_ROWS;
            let by1 = (by0 + BAND_ROWS).min(frame_height);
            // SAFETY: each `active` entry came from a disjoint `chunks_mut` slice of `active_dst`
            // and is claimed by at most one thread via `next.fetch_add`.
            unsafe {
                let band_dst = std::slice::from_raw_parts_mut(ptr_addr as *mut u8, len);
                render_band(
                    band_dst,
                    dst_stride,
                    prev_boxes,
                    bitmaps,
                    order,
                    effective_path,
                    by0,
                    by1,
                );
            }
        });
        return;
    }

    for (band_idx, band_dst) in active_dst.chunks_mut(band_bytes).enumerate() {
        let by0 = band_idx * BAND_ROWS;
        let by1 = (by0 + BAND_ROWS).min(frame_height);
        // SAFETY: all bounds validated above and `band_dst` exclusively owns `[by0..by1)`.
        unsafe {
            render_band(
                band_dst,
                dst_stride,
                prev_boxes,
                bitmaps,
                order,
                effective_path,
                by0,
                by1,
            );
        }
    }
}

/// Borrowed bitmap slice for [`clear_and_blend_slices`].
#[derive(Clone, Copy, Debug)]
pub struct SliceBitmap<'a> {
    pub dst_x: usize,
    pub dst_y: usize,
    pub width: usize,
    pub height: usize,
    pub src: &'a [u8],
    pub src_stride: usize,
    pub color: u32,
}

/// Safe slice-backed wrapper over `clear_and_blend_bands` for deterministic parity tests.
#[allow(clippy::too_many_arguments)]
pub fn clear_and_blend_slices(
    dst: &mut [u8],
    dst_stride: usize,
    frame_width: usize,
    frame_height: usize,
    prev_boxes: &[PixelRect],
    bitmaps: &[SliceBitmap<'_>],
    order: PixelOrder,
    path: BlendPath,
) {
    let mut clipped = Vec::with_capacity(bitmaps.len());
    for bm in bitmaps {
        if bm.width == 0 || bm.height == 0 || (bm.color & 0xff) == 0xff {
            continue;
        }
        assert!(bm.src_stride >= bm.width);
        assert!(bm.src.len() >= (bm.height - 1) * bm.src_stride + bm.width);
        clipped.push(ClippedBitmap {
            dst_x: bm.dst_x,
            dst_y: bm.dst_y,
            width: bm.width,
            height: bm.height,
            src_ptr: bm.src.as_ptr(),
            src_stride: bm.src_stride,
            color: bm.color,
        });
    }
    // SAFETY: every `src_ptr` borrows from `bitmaps` slices validated above for this call.
    unsafe {
        clear_and_blend_bands(
            dst,
            dst_stride,
            frame_width,
            frame_height,
            prev_boxes,
            &clipped,
            order,
            path,
            true,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn park_pool_handles_concurrent_dispatch_panics_and_serial_parallel_parity() {
        let Some(pool) = overlay_pool() else {
            return;
        };

        let mut handles = Vec::new();
        for caller_id in 0..4usize {
            handles.push(thread::spawn(move || {
                let items = 128usize;
                let counts: Vec<AtomicUsize> = (0..items).map(|_| AtomicUsize::new(0)).collect();
                let next = AtomicUsize::new(0);
                let extra = pool.max_threads().saturating_sub(1);
                pool.run(extra, &|| loop {
                    let i = next.fetch_add(1, Ordering::Relaxed);
                    if i >= items {
                        break;
                    }
                    counts[i].fetch_add(1, Ordering::Relaxed);
                });
                for (i, slot) in counts.iter().enumerate() {
                    assert_eq!(
                        slot.load(Ordering::Relaxed),
                        1,
                        "caller={caller_id} item={i}"
                    );
                }
            }));
        }
        for handle in handles {
            handle.join().expect("concurrent caller joined");
        }

        let panic_once = AtomicBool::new(false);
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            pool.run(2, &|| {
                if !panic_once.swap(true, Ordering::AcqRel) {
                    panic!("deliberate worker panic");
                }
            });
        }));
        assert!(panicked.is_err());

        let after_items = 64usize;
        let seen: Vec<AtomicUsize> = (0..after_items).map(|_| AtomicUsize::new(0)).collect();
        let next = AtomicUsize::new(0);
        pool.run(pool.max_threads().saturating_sub(1), &|| loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= after_items {
                break;
            }
            seen[i].fetch_add(1, Ordering::Relaxed);
        });
        assert!(seen.iter().all(|c| c.load(Ordering::Relaxed) == 1));

        let (w, h) = (1024usize, 512usize);
        let stride = w * 4;
        let prev = [
            PixelRect::new(16, 16, 400, 200),
            PixelRect::new(500, 240, 480, 240),
        ];
        let cov_a: Vec<u8> = (0..(500 * 220)).map(|i| ((i * 29) & 0xff) as u8).collect();
        let cov_b: Vec<u8> = (0..(600 * 240)).map(|i| ((i * 53) & 0xff) as u8).collect();
        let bitmaps = [
            ClippedBitmap {
                dst_x: 24,
                dst_y: 20,
                width: 500,
                height: 220,
                src_ptr: cov_a.as_ptr(),
                src_stride: 500,
                color: 0xe070_2040,
            },
            ClippedBitmap {
                dst_x: 380,
                dst_y: 200,
                width: 600,
                height: 240,
                src_ptr: cov_b.as_ptr(),
                src_stride: 600,
                color: 0x20c0_ff00,
            },
        ];
        for order in [PixelOrder::Bgra, PixelOrder::Rgba] {
            let initial: Vec<u8> = (0..stride * h).map(|i| ((i * 13) & 0xff) as u8).collect();
            let mut serial = initial.clone();
            let mut parallel = initial;
            // SAFETY: `cov_a` and `cov_b` outlive both calls and fit within `w x h`.
            unsafe {
                clear_and_blend_bands(
                    &mut serial,
                    stride,
                    w,
                    h,
                    &prev,
                    &bitmaps,
                    order,
                    blend_path(),
                    false,
                );
                clear_and_blend_bands(
                    &mut parallel,
                    stride,
                    w,
                    h,
                    &prev,
                    &bitmaps,
                    order,
                    blend_path(),
                    true,
                );
            }
            assert_eq!(
                parallel, serial,
                "serial vs parallel mismatch for {order:?}"
            );
        }
    }
}
