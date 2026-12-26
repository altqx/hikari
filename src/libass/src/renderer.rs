use crate::blend::{ClippedBitmap, blend_path, clear_and_blend_bands_ex, overlay_pool};
use crate::stacking::{ReplayPlan, StackingState};
use crate::sys::{
    self, ASS_Event, ASS_FontDiagnostics, ASS_FontSelection, ASS_Image, ASS_Library, ASS_Renderer,
    ASS_Track,
};
use hikari_fonts::subtitle_fonts_generation;
use hikari_seams::{ServiceError, SubtitleRenderer, SubtitleRendererFactory};
use hikari_video::overlay::{
    DrawnBoxes, FontLease, OverlayBuffers, OverlayFrame, OverlayPixels, PixelOrder, PixelRect,
    RenderCost, RenderError, RenderSnapshot,
};
use hikari_video::subtitle_render::{
    FontDiagnostic, SubtitleAtlas, SubtitleAtlasQuad, SubtitleAtlasStatus, SubtitleDirtyRect,
    SubtitleRenderConfig, SubtitleRenderCost, SubtitleRenderStatus, SubtitleRendererPort,
    SubtitleSurface, dirty_rect_is_empty, dirty_rect_unite,
};
use std::collections::HashMap;
use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_void};
use std::path::PathBuf;
use std::ptr::{self, NonNull};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

const MAX_DIMENSION: i32 = 16_384;
const MAX_CACHED_TRACKS: usize = 3;
const MAX_TRACK_BYTES: usize = 128 << 20;
const DEFAULT_BITMAP_CACHE_MIB: c_int = 128;
const MAX_SURFACE_SLOTS: usize = 16;
const DISPATCH_LARGE_FRAME_PIXELS: usize = 1920 * 1080 + 1;
const DISPATCH_MIN_JOBS: c_uint = 4;
const DISPATCH_PLAYBACK_IDLE_MS: u128 = 12;

struct DispatchHints {
    parallel: AtomicBool,
}

pub fn library_version() -> i32 {
    // SAFETY: pure C getter with no preconditions.
    unsafe { sys::ass_library_version() }
}

struct FrameJobs {
    job: sys::FrameJob,
    data: *mut c_void,
}

// SAFETY: libass permits distinct indices to run concurrently until the dispatcher returns.
unsafe impl Sync for FrameJobs {}

impl FrameJobs {
    fn run(&self, index: c_uint) {
        // SAFETY: the dispatcher visits each in-range index once and joins before returning.
        unsafe { (self.job)(self.data, index) }
    }
}

unsafe extern "C" fn dispatch_frame(
    user_data: *mut c_void,
    job: Option<sys::FrameJob>,
    data: *mut c_void,
    count: c_uint,
) -> c_int {
    if count == 0 {
        return 0;
    }
    let Some(job) = job else {
        return -1;
    };
    if data.is_null() {
        return -1;
    }
    std::panic::catch_unwind(|| {
        let jobs = FrameJobs { job, data };
        if count == 1 {
            jobs.run(0);
            return 0;
        }
        let allow_parallel = if user_data.is_null() {
            true
        } else {
            // SAFETY: `user_data` points to `Engine`'s heap-pinned `DispatchHints` while the dispatcher is registered.
            unsafe {
                (&*user_data.cast::<DispatchHints>())
                    .parallel
                    .load(Ordering::Relaxed)
            }
        };
        let Some(pool) = (allow_parallel && count >= DISPATCH_MIN_JOBS)
            .then(overlay_pool)
            .flatten()
        else {
            for i in 0..count {
                jobs.run(i);
            }
            return 0;
        };
        let max_extra = pool.max_threads().saturating_sub(1);
        let workers = max_extra.min((count - 1) as usize);
        let next = AtomicU32::new(0);
        let run_loop = || loop {
            let i = next.fetch_add(1, Ordering::Relaxed);
            if i >= count {
                break;
            }
            jobs.run(i);
        };
        pool.run(workers, &run_loop);
        0
    })
    .unwrap_or(-1)
}

fn script_hash(data: &[u8]) -> u64 {
    const P1: u64 = 0x9E37_79B1_85EB_CA87;
    const P2: u64 = 0xC2B2_AE3D_27D4_EB4F;
    const P3: u64 = 0x1656_67B1_9E37_79F9;
    const P4: u64 = 0x85EB_CA77_C2B2_AE63;
    const P5: u64 = 0x27D4_EB2F_1656_67C5;
    let round = |acc: u64, input: u64| {
        acc.wrapping_add(input.wrapping_mul(P2))
            .rotate_left(31)
            .wrapping_mul(P1)
    };
    let word = |slice: &[u8]| u64::from_le_bytes(slice[..8].try_into().expect("8 bytes"));

    let mut p = 0usize;
    let len = data.len();
    let mut h = if len >= 32 {
        let mut v1 = P1.wrapping_add(P2);
        let mut v2 = P2;
        let mut v3 = 0u64;
        let mut v4 = 0u64.wrapping_sub(P1);
        while len - p >= 32 {
            v1 = round(v1, word(&data[p..]));
            v2 = round(v2, word(&data[p + 8..]));
            v3 = round(v3, word(&data[p + 16..]));
            v4 = round(v4, word(&data[p + 24..]));
            p += 32;
        }
        let mut h = v1
            .rotate_left(1)
            .wrapping_add(v2.rotate_left(7))
            .wrapping_add(v3.rotate_left(12))
            .wrapping_add(v4.rotate_left(18));
        for v in [v1, v2, v3, v4] {
            h = (h ^ round(0, v)).wrapping_mul(P1).wrapping_add(P4);
        }
        h
    } else {
        P5
    };
    h = h.wrapping_add(len as u64);
    while len - p >= 8 {
        h = (h ^ round(0, word(&data[p..])))
            .rotate_left(27)
            .wrapping_mul(P1)
            .wrapping_add(P4);
        p += 8;
    }
    while p < len {
        h = (h ^ (data[p] as u64).wrapping_mul(P5))
            .rotate_left(11)
            .wrapping_mul(P1);
        p += 1;
    }
    h ^= h >> 33;
    h = h.wrapping_mul(P2);
    h ^= h >> 29;
    h = h.wrapping_mul(P3);
    h ^ (h >> 32)
}

#[derive(Default)]
struct DiagnosticsState {
    entries: Vec<FontDiagnostic>,
    uid_to_index: HashMap<i32, usize>,
}

unsafe extern "C" fn on_font_selected(data: *mut c_void, sel: *const ASS_FontSelection) {
    if data.is_null() || sel.is_null() {
        return;
    }
    // SAFETY: `data` points to `DiagnosticsState` owned by `Engine` and `sel` is valid for the callback.
    let (state, sel) = unsafe { (&mut *data.cast::<DiagnosticsState>(), &*sel) };
    let cstr_opt = |p: *const c_char| -> Option<String> {
        if p.is_null() {
            None
        } else {
            // SAFETY: libass guarantees NUL-terminated strings for the callback duration.
            Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        }
    };
    let requested = cstr_opt(sel.requested_family).unwrap_or_default();
    let selected = cstr_opt(sel.display_name)
        .or_else(|| cstr_opt(sel.postscript_name))
        .unwrap_or_default();
    let path = cstr_opt(sel.path).map(PathBuf::from);
    let idx = state.entries.len();
    state.entries.push(FontDiagnostic {
        requested_family: requested,
        selected_family: selected,
        selected_path: path,
        selected_index: sel.index,
        weight: if sel.bold != 0 { 700 } else { 400 },
        italic: sel.italic != 0,
        from_memory: sel.embedded != 0,
        simulated_bold: false,
        simulated_italic: false,
        missing_glyphs: 0,
    });
    if sel.uid >= 0 {
        state.uid_to_index.insert(sel.uid, idx);
    }
}

unsafe extern "C" fn on_face_opened(
    data: *mut c_void,
    uid: c_int,
    face_index: c_long,
    _num_faces: c_long,
    _postscript_name: *const c_char,
    _n_coords: c_int,
    _coords: *const f64,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` points to `DiagnosticsState` owned by `Engine`.
    let state = unsafe { &mut *data.cast::<DiagnosticsState>() };
    if let Some(&idx) = state.uid_to_index.get(&uid)
        && let Some(entry) = state.entries.get_mut(idx)
    {
        // c_long is i32 on Windows LLP64 and i64 on Unix LP64.
        #[allow(clippy::unnecessary_cast)]
        {
            entry.selected_index = face_index as i32;
        }
    }
}

unsafe extern "C" fn on_glyph_simulated(
    data: *mut c_void,
    uid: c_int,
    _glyph_index: c_uint,
    embolden: c_int,
    italicize: c_int,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` points to `DiagnosticsState` owned by `Engine`.
    let state = unsafe { &mut *data.cast::<DiagnosticsState>() };
    if let Some(&idx) = state.uid_to_index.get(&uid)
        && let Some(entry) = state.entries.get_mut(idx)
    {
        if embolden != 0 {
            entry.simulated_bold = true;
        }
        if italicize != 0 {
            entry.simulated_italic = true;
        }
    }
}

unsafe extern "C" fn on_glyph_missing(
    data: *mut c_void,
    _code: u32,
    family: *const c_char,
    bold: c_uint,
    italic: c_uint,
) {
    if data.is_null() {
        return;
    }
    // SAFETY: `data` points to `DiagnosticsState` owned by `Engine`.
    let state = unsafe { &mut *data.cast::<DiagnosticsState>() };
    let fam = if family.is_null() {
        String::new()
    } else {
        // SAFETY: libass guarantees NUL-terminated family string for callback duration.
        unsafe { CStr::from_ptr(family) }
            .to_string_lossy()
            .into_owned()
    };
    if let Some(entry) = state
        .entries
        .iter_mut()
        .rev()
        .find(|e| e.requested_family == fam)
    {
        entry.missing_glyphs = entry.missing_glyphs.saturating_add(1);
    } else {
        state.entries.push(FontDiagnostic {
            requested_family: fam,
            selected_family: String::new(),
            selected_path: None,
            selected_index: 0,
            weight: if bold != 0 { 700 } else { 400 },
            italic: italic != 0,
            from_memory: false,
            simulated_bold: false,
            simulated_italic: false,
            missing_glyphs: 1,
        });
    }
}

#[derive(PartialEq, Eq)]
struct FontKey {
    leases: Vec<(String, usize)>,
    default_family: String,
    system_fonts: bool,
    reloads: u64,
    fonts_dir: Option<PathBuf>,
}

impl FontKey {
    fn from_snapshot(snapshot: &RenderSnapshot, fonts_dir: Option<&PathBuf>) -> Self {
        let leases = snapshot
            .fonts
            .iter()
            .map(|f| (f.family.clone(), f.bytes.as_ptr() as usize))
            .collect();
        Self {
            leases,
            default_family: snapshot.default_family.clone(),
            system_fonts: snapshot.system_fonts,
            reloads: subtitle_fonts_generation(),
            fonts_dir: fonts_dir.cloned(),
        }
    }
}

struct CachedTrack {
    hash: u64,
    size: usize,
    track: NonNull<ASS_Track>,
    stacking: StackingState,
    layout_epoch: u32,
    replay_track: Option<NonNull<ASS_Track>>,
    replay_layout_epoch: u32,
}

impl Drop for CachedTrack {
    fn drop(&mut self) {
        // SAFETY: `CachedTrack` exclusively owns both tracks; `replay_track` is always restored before drop.
        unsafe {
            if let Some(rt) = self.replay_track.take() {
                sys::ass_free_track(rt.as_ptr());
            }
            sys::ass_free_track(self.track.as_ptr());
        }
    }
}

// SAFETY: `CachedTrack` is owned exclusively by `Engine` under `LibassRenderer`'s mutexes.
unsafe impl Send for CachedTrack {}

struct ReplayTrackGuard<'a> {
    replay_track: *mut ASS_Track,
    saved: ASS_Track,
    real_events: *mut ASS_Event,
    eids: &'a [usize],
    replay_events: &'a mut Vec<ASS_Event>,
}

impl<'a> ReplayTrackGuard<'a> {
    /// # Safety
    /// `replay_track` and `real_track` must be valid, distinct tracks owned by the renderer, and
    /// `eids` must contain unique valid indices into `real_track.events`.
    unsafe fn enter(
        replay_track: *mut ASS_Track,
        real_track: *mut ASS_Track,
        eids: &'a [usize],
        replay_events: &'a mut Vec<ASS_Event>,
    ) -> Self {
        // SAFETY: `real_track` and `replay_track` are valid and non-aliasing.
        let real = unsafe { &*real_track };
        // SAFETY: `replay_track` is valid.
        let saved = unsafe { *replay_track };
        replay_events.clear();
        replay_events.reserve(eids.len());
        for &eid in eids {
            // SAFETY: caller guarantees `eid < real.n_events`.
            replay_events.push(unsafe { *real.events.add(eid) });
        }
        let mut borrowed = *real;
        borrowed.parser_priv = saved.parser_priv;
        borrowed.style_format = ptr::null_mut();
        borrowed.event_format = ptr::null_mut();
        borrowed.name = ptr::null_mut();
        borrowed.events = replay_events.as_mut_ptr();
        borrowed.n_events = replay_events.len() as c_int;
        borrowed.max_events = replay_events.capacity() as c_int;
        // SAFETY: `replay_track` is valid and restored on `Drop`.
        unsafe {
            *replay_track = borrowed;
            sys::ass_track_events_modified(replay_track, 0);
        }
        Self {
            replay_track,
            saved,
            real_events: real.events,
            eids,
            replay_events,
        }
    }
}

impl Drop for ReplayTrackGuard<'_> {
    fn drop(&mut self) {
        // SAFETY: returns any `render_priv` allocated during replay to `real_track` and restores `replay_track`.
        unsafe {
            for (k, &eid) in self.eids.iter().enumerate() {
                (*self.real_events.add(eid)).render_priv = self.replay_events[k].render_priv;
            }
            *self.replay_track = self.saved;
        }
        self.replay_events.clear();
    }
}

struct Engine {
    library: NonNull<ASS_Library>,
    renderer: NonNull<ASS_Renderer>,
    diagnostics: Box<DiagnosticsState>,
    dispatch_hints: Box<DispatchHints>,
    last_draw_end: Option<Instant>,
    key: FontKey,
    _fonts: Vec<FontLease>,
    tracks: Vec<CachedTrack>,
    replay_plan: ReplayPlan,
    replay_events: Vec<ASS_Event>,
    frame_width: i32,
    frame_height: i32,
    storage_width: i32,
    storage_height: i32,
    par: f64,
    bitmap_cache_mib: c_int,
    glyph_cache_max: c_int,
}

// SAFETY: libass library/renderer/tracks are only accessed under `LibassRenderer`'s locks (or `&mut self`).
unsafe impl Send for Engine {}

impl Engine {
    fn new(
        snapshot: &RenderSnapshot,
        fonts_dir: Option<&PathBuf>,
        bitmap_cache_mib: c_int,
        glyph_cache_max: c_int,
    ) -> Result<Self, RenderError> {
        let key = FontKey::from_snapshot(snapshot, fonts_dir);
        // SAFETY: `ass_library_init` allocates an independent library context.
        let lib =
            NonNull::new(unsafe { sys::ass_library_init() }).ok_or(RenderError::BackendFailure)?;
        let mut diagnostics = Box::new(DiagnosticsState::default());
        // SAFETY: `lib` is valid and `diagnostics` stays heap-pinned inside `Engine` until `Drop`.
        unsafe {
            sys::hikari_libass_silence_logs(lib.as_ptr());
            sys::ass_set_extract_fonts(lib.as_ptr(), 0);
            if let Some(dir) = fonts_dir
                && let Ok(c_dir) = CString::new(dir.to_string_lossy().as_bytes())
            {
                sys::ass_set_fonts_dir(lib.as_ptr(), c_dir.as_ptr());
            }
            let cbs = ASS_FontDiagnostics {
                version: sys::ASS_FONT_DIAGNOSTICS_VERSION,
                selected: Some(on_font_selected),
                face_opened: Some(on_face_opened),
                glyph_simulated: Some(on_glyph_simulated),
                glyph_missing: Some(on_glyph_missing),
            };
            sys::ass_set_font_diagnostics(
                lib.as_ptr(),
                &cbs,
                ptr::from_mut(diagnostics.as_mut()).cast::<c_void>(),
            );
            for lease in &snapshot.fonts {
                if let Ok(c_name) = CString::new(lease.family.as_bytes()) {
                    sys::ass_add_font(
                        lib.as_ptr(),
                        c_name.as_ptr(),
                        lease.bytes.as_ptr().cast::<c_char>(),
                        lease.bytes.len() as c_int,
                    );
                }
            }
        }
        // SAFETY: `lib` is a valid initialized `ASS_Library`.
        let renderer = match NonNull::new(unsafe { sys::ass_renderer_init(lib.as_ptr()) }) {
            Some(r) => r,
            None => {
                // SAFETY: clean up `lib` on renderer init failure.
                unsafe {
                    sys::ass_set_font_diagnostics(lib.as_ptr(), ptr::null(), ptr::null_mut());
                    sys::ass_library_done(lib.as_ptr());
                }
                return Err(RenderError::BackendFailure);
            }
        };
        let default_family = if snapshot.default_family.is_empty() {
            None
        } else {
            CString::new(snapshot.default_family.as_bytes()).ok()
        };
        let dfp = if snapshot.system_fonts {
            sys::ASS_FONTPROVIDER_AUTODETECT
        } else {
            sys::ASS_FONTPROVIDER_NONE
        };
        let mut dispatch_hints = Box::new(DispatchHints {
            parallel: AtomicBool::new(true),
        });
        // SAFETY: `renderer` is valid and `dispatch_hints` stays heap-pinned inside `Engine` until `Drop`.
        unsafe {
            sys::ass_set_frame_dispatch(
                renderer.as_ptr(),
                Some(dispatch_frame),
                ptr::from_mut(dispatch_hints.as_mut()).cast::<c_void>(),
            );
            sys::ass_set_cache_limits(renderer.as_ptr(), glyph_cache_max, bitmap_cache_mib);
            sys::ass_set_fonts(
                renderer.as_ptr(),
                ptr::null(),
                default_family.as_ref().map_or(ptr::null(), |s| s.as_ptr()),
                dfp,
                ptr::null(),
                1,
            );
        }
        Ok(Self {
            library: lib,
            renderer,
            diagnostics,
            dispatch_hints,
            last_draw_end: None,
            key,
            _fonts: snapshot.fonts.clone(),
            tracks: Vec::new(),
            replay_plan: ReplayPlan::default(),
            replay_events: Vec::new(),
            frame_width: 0,
            frame_height: 0,
            storage_width: 0,
            storage_height: 0,
            par: 1.0,
            bitmap_cache_mib,
            glyph_cache_max,
        })
    }

    fn current(&self) -> Option<NonNull<ASS_Track>> {
        self.tracks.first().map(|t| t.track)
    }

    fn reuse(&mut self, hash: u64, size: usize) -> bool {
        if let Some(pos) = self
            .tracks
            .iter()
            .position(|t| t.hash == hash && t.size == size)
        {
            self.tracks[..=pos].rotate_right(1);
            true
        } else {
            false
        }
    }

    fn show(&mut self, track: CachedTrack) -> Vec<CachedTrack> {
        self.tracks.insert(0, track);
        let mut total = 0usize;
        let mut keep = 0usize;
        for (i, t) in self.tracks.iter().enumerate() {
            if i == 0 || (i < MAX_CACHED_TRACKS && total + t.size <= MAX_TRACK_BYTES) {
                total += t.size;
                keep = i + 1;
            } else {
                break;
            }
        }
        self.tracks.drain(keep..).collect()
    }

    fn draw(&mut self, ms: i64, change: &mut c_int) -> (*mut ASS_Image, bool, bool) {
        let frame_pixels =
            (self.frame_width.max(0) as usize).saturating_mul(self.frame_height.max(0) as usize);
        let sustained_load = self
            .last_draw_end
            .is_some_and(|end| end.elapsed().as_millis() < DISPATCH_PLAYBACK_IDLE_MS);
        let allow_parallel = frame_pixels >= DISPATCH_LARGE_FRAME_PIXELS || sustained_load;
        self.dispatch_hints
            .parallel
            .store(allow_parallel, Ordering::Relaxed);

        let renderer = self.renderer.as_ptr();
        let library = self.library.as_ptr();
        let current = self.tracks.first_mut().expect("track present");
        let track = current.track.as_ptr();
        {
            // SAFETY: `track` is valid under the renderer lock.
            let raw = unsafe { &*track };
            let count = raw.n_events.max(0) as usize;
            if count > 0 && !raw.events.is_null() {
                // SAFETY: libass guarantees `events` holds `n_events` valid entries.
                let events = unsafe { std::slice::from_raw_parts(raw.events, count) };
                // SAFETY: `events` belongs to the live `track`.
                unsafe {
                    current
                        .stacking
                        .plan_for_frame(events, ms, &mut self.replay_plan);
                }
            } else {
                self.replay_plan.batches.clear();
                self.replay_plan.direct_placed.clear();
            }
        }

        let replayed = !self.replay_plan.batches.is_empty();
        if replayed {
            if current.replay_track.is_none() {
                // SAFETY: `library` is valid and owned by `Engine`.
                current.replay_track = NonNull::new(unsafe { sys::ass_new_track(library) });
                current.replay_layout_epoch = 0;
            }
            if let Some(rt) = current.replay_track {
                while current.replay_layout_epoch != current.layout_epoch {
                    // SAFETY: `rt` is a valid `ASS_Track` owned by `current`.
                    unsafe { sys::ass_track_reset_layout_state(rt.as_ptr()) };
                    current.replay_layout_epoch = current.replay_layout_epoch.wrapping_add(1);
                }
                for batch in &self.replay_plan.batches {
                    // SAFETY: `rt` and `track` are distinct valid tracks and `batch.eids` are valid unique indices.
                    let guard = unsafe {
                        ReplayTrackGuard::enter(
                            rt.as_ptr(),
                            track,
                            &batch.eids,
                            &mut self.replay_events,
                        )
                    };
                    for &time in &batch.times {
                        // SAFETY: `renderer` and `guard.replay_track` are valid under lock.
                        unsafe {
                            sys::ass_render_frame(
                                renderer,
                                guard.replay_track,
                                time,
                                ptr::null_mut(),
                            );
                        }
                    }
                    drop(guard);
                    current.stacking.mark_placed(&batch.to_mark_placed);
                }
            } else {
                let mut fallback_times: Vec<i64> = self
                    .replay_plan
                    .batches
                    .iter()
                    .flat_map(|b| b.times.iter().copied())
                    .collect();
                fallback_times.sort_unstable();
                fallback_times.dedup();
                for time in fallback_times {
                    // SAFETY: `renderer` and `track` are valid under lock.
                    unsafe { sys::ass_render_frame(renderer, track, time, ptr::null_mut()) };
                }
                for batch in &self.replay_plan.batches {
                    current.stacking.mark_placed(&batch.to_mark_placed);
                }
            }
        }

        // SAFETY: `renderer` and `track` are valid under the renderer lock.
        let images = unsafe { sys::ass_render_frame(renderer, track, ms, change) };
        current
            .stacking
            .mark_placed(&self.replay_plan.direct_placed);
        self.last_draw_end = Some(Instant::now());
        (images, replayed, allow_parallel)
    }

    fn ensure_sizes(
        &mut self,
        frame_w: i32,
        frame_h: i32,
        storage_w: i32,
        storage_h: i32,
        par: f64,
    ) {
        let resized = frame_w != self.frame_width
            || frame_h != self.frame_height
            || storage_w != self.storage_width
            || storage_h != self.storage_height
            || (par - self.par).abs() > f64::EPSILON;
        if resized {
            for track in &mut self.tracks {
                track.stacking.reset_placed();
            }
        }
        if frame_w != self.frame_width || frame_h != self.frame_height {
            // SAFETY: `self.renderer` is valid.
            unsafe { sys::ass_set_frame_size(self.renderer.as_ptr(), frame_w, frame_h) };
            self.frame_width = frame_w;
            self.frame_height = frame_h;
        }
        if storage_w != self.storage_width || storage_h != self.storage_height {
            // SAFETY: `self.renderer` is valid.
            unsafe { sys::ass_set_storage_size(self.renderer.as_ptr(), storage_w, storage_h) };
            self.storage_width = storage_w;
            self.storage_height = storage_h;
        }
        if (par - self.par).abs() > f64::EPSILON {
            // SAFETY: `self.renderer` is valid.
            unsafe { sys::ass_set_pixel_aspect(self.renderer.as_ptr(), par) };
            self.par = par;
        }
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        // SAFETY: `Engine` exclusively owns its tracks, renderer, and library; unregister diagnostics first.
        unsafe {
            sys::ass_set_frame_dispatch(self.renderer.as_ptr(), None, ptr::null_mut());
            sys::ass_set_font_diagnostics(self.library.as_ptr(), ptr::null(), ptr::null_mut());
        }
        self.tracks.clear();
        // SAFETY: tracks are freed before the renderer and library.
        unsafe {
            sys::ass_renderer_done(self.renderer.as_ptr());
            sys::ass_library_done(self.library.as_ptr());
        }
    }
}

/// Modified horizontal row band `[y, y + height)` on a single page of a packed R8 subtitle atlas.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AtlasDirtyBand {
    pub page: u32,
    pub y: u32,
    pub height: u32,
}

/// Zero-copy view of the R8 coverage atlas, quads, and incremental dirty bands packed by
/// `ass_frame_pack_atlas` and `ass_frame_atlas_dirty_bands`.
#[derive(Clone, Copy, Debug)]
pub struct PackedAtlasView<'a> {
    pub width: u32,
    pub height: u32,
    pub pages: u32,
    pub pixels: &'a [u8],
    pub instances: &'a [sys::ASS_AtlasInstance],
    pub pixels_changed: bool,
    pub instances_changed: bool,
    pub dirty_bands: &'a [AtlasDirtyBand],
}

struct ValidatedAtlas<'a> {
    width: u32,
    height: u32,
    pages: u32,
    total_height: u32,
    pixels: &'a [u8],
    instances: &'a [sys::ASS_AtlasInstance],
    pixels_changed: bool,
    instances_changed: bool,
}

fn validate_packed_atlas(
    packed: &sys::ASS_Atlas,
) -> Result<Option<ValidatedAtlas<'_>>, RenderError> {
    if packed.n_instances < 0 || packed.n_pages < 0 || packed.width < 0 || packed.height < 0 {
        return Err(RenderError::BackendFailure);
    }
    if packed.n_instances == 0 || packed.n_pages == 0 {
        return Ok(None);
    }
    if packed.width == 0
        || packed.height == 0
        || packed.buffer.is_null()
        || packed.instances.is_null()
    {
        return Err(RenderError::BackendFailure);
    }
    let width = packed.width as u32;
    let height = packed.height as u32;
    let pages = packed.n_pages as u32;
    let total_height = height
        .checked_mul(pages)
        .ok_or(RenderError::BackendFailure)?;
    let width_usize = usize::try_from(width).map_err(|_| RenderError::BackendFailure)?;
    let height_usize = usize::try_from(height).map_err(|_| RenderError::BackendFailure)?;
    let pages_usize = usize::try_from(pages).map_err(|_| RenderError::BackendFailure)?;
    let total_bytes = width_usize
        .checked_mul(height_usize)
        .and_then(|page_bytes| page_bytes.checked_mul(pages_usize))
        .filter(|&bytes| bytes <= isize::MAX as usize)
        .ok_or(RenderError::BackendFailure)?;
    let n_instances = usize::try_from(packed.n_instances)
        .ok()
        .filter(|&n| {
            n.checked_mul(std::mem::size_of::<sys::ASS_AtlasInstance>())
                .is_some_and(|bytes| bytes <= isize::MAX as usize)
        })
        .ok_or(RenderError::BackendFailure)?;
    // SAFETY: `packed.buffer` is non-null and `total_bytes` is checked within `isize::MAX` for the live atlas.
    let pixels = unsafe { std::slice::from_raw_parts(packed.buffer, total_bytes) };
    // SAFETY: `packed.instances` is non-null and `n_instances` is checked within `isize::MAX` for the live atlas.
    let instances = unsafe { std::slice::from_raw_parts(packed.instances, n_instances) };
    Ok(Some(ValidatedAtlas {
        width,
        height,
        pages,
        total_height,
        pixels,
        instances,
        pixels_changed: packed.pixels_changed != 0,
        instances_changed: packed.instances_changed != 0,
    }))
}

fn read_dirty_bands(
    renderer: *mut ASS_Renderer,
    bounds: Option<(u32, u32)>,
    out: &mut Vec<AtlasDirtyBand>,
) -> bool {
    out.clear();
    let mut stack = [sys::ASS_AtlasDirtyBand {
        page: 0,
        y: 0,
        height: 0,
    }; 8];
    // SAFETY: `renderer` is valid under lock and `stack` holds 8 writable entries.
    let total = unsafe {
        sys::ass_frame_atlas_dirty_bands(renderer, stack.as_mut_ptr(), stack.len() as c_int)
    };
    if total < 0 {
        return false;
    }
    if total == 0 {
        return true;
    }
    let total_usize = total as usize;
    let push_all_checked = |bands: &[sys::ASS_AtlasDirtyBand], dst: &mut Vec<AtlasDirtyBand>| {
        dst.reserve(bands.len());
        for band in bands {
            if band.page < 0 || band.y < 0 || band.height <= 0 {
                dst.clear();
                return false;
            }
            let page = band.page as u32;
            let y = band.y as u32;
            let height = band.height as u32;
            let Some(end_y) = y.checked_add(height) else {
                dst.clear();
                return false;
            };
            if let Some((max_pages, max_height)) = bounds
                && (page >= max_pages || end_y > max_height)
            {
                dst.clear();
                return false;
            }
            dst.push(AtlasDirtyBand { page, y, height });
        }
        true
    };
    if total_usize <= stack.len() {
        return push_all_checked(&stack[..total_usize], out);
    }
    let Ok(cap) = c_int::try_from(total_usize) else {
        return false;
    };
    let mut heap = vec![
        sys::ASS_AtlasDirtyBand {
            page: 0,
            y: 0,
            height: 0,
        };
        total_usize
    ];
    // SAFETY: `renderer` is valid under lock and `heap` has `total_usize` writable entries.
    let written = unsafe { sys::ass_frame_atlas_dirty_bands(renderer, heap.as_mut_ptr(), cap) };
    if written != total {
        return false;
    }
    push_all_checked(&heap[..total_usize], out)
}

#[derive(Clone, Copy, PartialEq, Eq)]
struct SurfaceSlotKey {
    ptr: usize,
    len: usize,
    width: u32,
    height: u32,
    stride: usize,
}

struct SurfaceSlot {
    key: SurfaceSlotKey,
    union_rect: Option<SubtitleDirtyRect>,
    drawn: DrawnBoxes,
}

struct SharedState {
    engine: Option<Box<Engine>>,
    generation: u64,
    redraw: bool,
    buffers: OverlayBuffers,
    bounds: PixelRect,
    window: PixelRect,
    config: SubtitleRenderConfig,
    memory_fonts: Vec<FontLease>,
    last_script: Vec<u8>,
    prev_boxes: Vec<PixelRect>,
    surface_slots: Vec<SurfaceSlot>,
    clipped_images: Vec<ClippedBitmap>,
    previous_images: Vec<ClippedBitmap>,
    atlas_dirty_bands: Vec<AtlasDirtyBand>,
    last_render_pooled: bool,
}

/// Thread-safe altqx libass renderer supporting concurrent `prepare` while `render` runs,
/// pooled BGRA overlay frames, zero-allocation RGBA surface rendering, and `ass_frame_pack_atlas`.
pub struct LibassRenderer {
    prepare_lock: Mutex<()>,
    state: Mutex<SharedState>,
    count_cost: AtomicBool,
}

impl Default for LibassRenderer {
    fn default() -> Self {
        Self::new()
    }
}

impl LibassRenderer {
    pub fn new() -> Self {
        Self {
            prepare_lock: Mutex::new(()),
            state: Mutex::new(SharedState {
                engine: None,
                generation: 0,
                redraw: true,
                buffers: OverlayBuffers::default(),
                bounds: PixelRect::EMPTY,
                window: PixelRect::EMPTY,
                config: SubtitleRenderConfig::default(),
                memory_fonts: Vec::new(),
                last_script: Vec::new(),
                prev_boxes: Vec::new(),
                surface_slots: Vec::new(),
                clipped_images: Vec::new(),
                previous_images: Vec::new(),
                atlas_dirty_bands: Vec::new(),
                last_render_pooled: false,
            }),
            count_cost: AtomicBool::new(false),
        }
    }

    pub fn set_count_cost(&self, on: bool) {
        self.count_cost.store(on, Ordering::Relaxed);
    }

    pub fn parsed_tracks(&self) -> usize {
        let guard = self.state.lock().expect("libass state lock");
        guard.engine.as_ref().map_or(0, |e| e.tracks.len())
    }

    pub fn engine_identity(&self) -> usize {
        let guard = self.state.lock().expect("libass state lock");
        guard
            .engine
            .as_ref()
            .map_or(0, |e| e.renderer.as_ptr() as usize)
    }

    pub fn font_diagnostics(&self, out: &mut Vec<FontDiagnostic>) {
        let guard = self.state.lock().expect("libass state lock");
        out.clear();
        if let Some(engine) = &guard.engine {
            out.extend(engine.diagnostics.entries.iter().cloned());
        }
    }

    /// Prepares a new render snapshot, parsing the script outside the render lock when the
    /// engine's font setup is unchanged so active renders do not stall.
    pub fn prepare_shared(&self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        let _prep = self.prepare_lock.lock().expect("libass prepare lock");
        let size = snapshot.script.len();
        let hash = script_hash(&snapshot.script);

        let (fonts_dir, bitmap_cache_mib, glyph_cache_max, parse_lib) = {
            let mut guard = self.state.lock().expect("libass state lock");
            let fonts_dir = guard.config.fonts_dir.clone();
            let key = FontKey::from_snapshot(&snapshot, fonts_dir.as_ref());
            if let Some(engine) = guard.engine.as_mut()
                && engine.key == key
            {
                if engine.reuse(hash, size) {
                    guard.redraw = true;
                    guard.generation += 1;
                    return Ok(guard.generation);
                }
                (
                    fonts_dir,
                    engine.bitmap_cache_mib,
                    engine.glyph_cache_max,
                    Some(engine.library),
                )
            } else {
                (
                    fonts_dir,
                    guard.config.bitmap_cache_mib.max(1) as c_int,
                    guard.config.glyph_cache_max as c_int,
                    None,
                )
            }
        };

        let mut fresh_engine = if parse_lib.is_none() {
            Some(Box::new(Engine::new(
                &snapshot,
                fonts_dir.as_ref(),
                bitmap_cache_mib,
                glyph_cache_max,
            )?))
        } else {
            None
        };

        let lib_ptr = fresh_engine
            .as_ref()
            .map(|e| e.library)
            .or(parse_lib)
            .expect("library handle");

        let mut script_buf = snapshot.script;
        // SAFETY: `lib_ptr` is alive (either `fresh_engine` or kept in `self.state` under `prepare_lock`).
        let track_ptr = NonNull::new(unsafe {
            sys::ass_read_memory(
                lib_ptr.as_ptr(),
                script_buf.as_mut_ptr().cast::<c_char>(),
                size,
                ptr::null(),
            )
        })
        .ok_or(RenderError::InvalidInput)?;

        let new_track = CachedTrack {
            hash,
            size,
            track: track_ptr,
            stacking: StackingState::default(),
            layout_epoch: 0,
            replay_track: None,
            replay_layout_epoch: 0,
        };

        let (gone, old_engine, generation) = {
            let mut guard = self.state.lock().expect("libass state lock");
            let (gone, old_engine) = if let Some(mut fresh) = fresh_engine.take() {
                let gone = fresh.show(new_track);
                let old = guard.engine.replace(fresh);
                guard.surface_slots.clear();
                (gone, old)
            } else {
                let engine = guard.engine.as_mut().expect("existing engine");
                let gone = engine.show(new_track);
                (gone, None)
            };
            guard.redraw = true;
            guard.generation += 1;
            (gone, old_engine, guard.generation)
        };

        drop(gone);
        drop(old_engine);
        Ok(generation)
    }

    pub fn render_shared(
        &self,
        time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.draw_shared(time_us, width, height, width, height, PixelRect::EMPTY)
    }

    pub fn render_scaled_shared(
        &self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.draw_shared(
            time_us,
            width,
            height,
            video_width,
            video_height,
            PixelRect::EMPTY,
        )
    }

    pub fn render_window_shared(
        &self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
        window: PixelRect,
    ) -> Result<OverlayFrame, RenderError> {
        self.draw_shared(time_us, width, height, video_width, video_height, window)
    }

    fn draw_shared(
        &self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
        window: PixelRect,
    ) -> Result<OverlayFrame, RenderError> {
        let mut guard = self.state.lock().expect("libass state lock");
        let invalid = |w: i32, h: i32| w <= 0 || h <= 0 || w > MAX_DIMENSION || h > MAX_DIMENSION;
        if guard.engine.as_ref().and_then(|e| e.current()).is_none() {
            return Err(RenderError::NoSnapshot);
        }
        if invalid(width, height) || invalid(video_width, video_height) {
            return Err(RenderError::InvalidSize);
        }

        let par = guard.config.par;
        let ms = time_us / 1000;
        let count_enabled = self.count_cost.load(Ordering::Relaxed) || guard.config.count_cost;
        let mut change: c_int = 0;

        let (images, replayed, allow_parallel, cost) = {
            let engine = guard.engine.as_mut().expect("engine present");
            engine.ensure_sizes(width, height, video_width, video_height, par);
            let (images, replayed, allow_parallel) = engine.draw(ms, &mut change);
            let track = engine.current().expect("track present");
            let mut cost = RenderCost::default();
            if count_enabled {
                let started = Instant::now();
                // SAFETY: `track` and `images` remain valid until the next `ass_render_frame`.
                unsafe { count_render_cost(&mut cost, &*track.as_ptr(), ms, images) };
                cost.count_milliseconds = started.elapsed().as_secs_f64() * 1000.0;
            }
            (images, replayed, allow_parallel, cost)
        };
        guard.redraw |= replayed;

        let wx0 = window.x.clamp(0, width);
        let wy0 = window.y.clamp(0, height);
        let wx1 = (window.x + window.width).clamp(wx0, width);
        let wy1 = (window.y + window.height).clamp(wy0, height);
        let part = wx1 > wx0 && wy1 > wy0 && (wx1 - wx0 < width || wy1 - wy0 < height);
        let drawn = if part {
            PixelRect::new(wx0, wy0, wx1 - wx0, wy1 - wy0)
        } else {
            PixelRect::new(0, 0, width, height)
        };
        let moved = drawn.x != guard.window.x || drawn.y != guard.window.y;
        let resized = guard.buffers.set_size(drawn.width, drawn.height) || moved;
        guard.window = drawn;
        if resized {
            guard.bounds = PixelRect::EMPTY;
            guard.redraw = true;
        }

        let mut frame = OverlayFrame {
            width: drawn.width,
            height: drawn.height,
            stride: drawn.width as usize * 4,
            pixels: OverlayPixels::default(),
            x: if part { drawn.x } else { 0 },
            y: if part { drawn.y } else { 0 },
            whole_width: if part { width } else { 0 },
            whole_height: if part { height } else { 0 },
            changed: Vec::new(),
            bounds: None,
            empty: true,
            generation: guard.generation,
            cost,
        };

        let previous = guard
            .buffers
            .shown()
            .filter(|_| guard.last_render_pooled && !guard.redraw);
        if change == 0
            && let Some(shown) = previous
        {
            frame.pixels = OverlayPixels::from_arc(Arc::clone(&shown.bytes));
            frame.empty = guard.bounds.is_empty();
            if !frame.empty {
                frame.bounds = Some(guard.bounds);
            }
            return Ok(frame);
        }

        let previous_ptr = previous.map(|buf| buf.bytes.as_ptr());
        guard.redraw = false;
        guard.last_render_pooled = true;
        let stride = frame.stride;
        let (pixels_arc, bounds) = {
            let state = &mut *guard;
            let (buf, has_dirty) = state.buffers.acquire_raw();
            std::mem::swap(&mut state.clipped_images, &mut state.previous_images);
            state.prev_boxes.clear();
            if has_dirty {
                state.prev_boxes.extend_from_slice(buf.drawn.boxes());
                buf.drawn.clear();
            }
            let bounds = collect_clipped_images(
                images,
                drawn,
                &mut state.clipped_images,
                Some(&mut buf.drawn),
            );
            let bitmaps = if previous_ptr == Some(buf.bytes.as_ptr())
                && repaint_changes(
                    &mut state.previous_images,
                    &state.clipped_images,
                    &mut state.prev_boxes,
                ) {
                &state.previous_images
            } else {
                &state.clipped_images
            };
            let pixels = Arc::get_mut(&mut buf.bytes)
                .expect("pooled overlay buffer must be uniquely owned when acquired")
                .as_mut_slice();
            // SAFETY: `images` (and every `ClippedBitmap::src_ptr`) stays valid under `self.state`
            // until the next `ass_render_frame`, and all rects were clipped to `drawn`.
            unsafe {
                clear_and_blend_bands_ex(
                    pixels,
                    stride,
                    drawn.width as usize,
                    drawn.height as usize,
                    &state.prev_boxes,
                    bitmaps,
                    PixelOrder::Bgra,
                    blend_path(),
                    allow_parallel,
                );
            }
            (Arc::clone(&buf.bytes), bounds)
        };

        frame.pixels = OverlayPixels::from_arc(pixels_arc);
        frame.empty = bounds.is_empty();
        if !frame.empty {
            frame.bounds = Some(bounds);
        }
        if resized {
            frame
                .changed
                .push(PixelRect::new(0, 0, drawn.width, drawn.height));
        } else {
            if !guard.bounds.is_empty() {
                frame.changed.push(guard.bounds);
            }
            if !bounds.is_empty() && bounds != guard.bounds {
                frame.changed.push(bounds);
            }
        }
        guard.bounds = bounds;
        Ok(frame)
    }

    pub fn configure(&mut self, cfg: &SubtitleRenderConfig) -> Result<(), RenderError> {
        let mut guard = self.state.lock().expect("libass state lock");
        let prev_cache = (guard.config.bitmap_cache_mib, guard.config.glyph_cache_max);
        let prev_geometry = (
            guard.config.frame_width,
            guard.config.frame_height,
            guard.config.storage_width,
            guard.config.storage_height,
            guard.config.window,
        );
        guard.config = cfg.clone();
        if (
            cfg.frame_width,
            cfg.frame_height,
            cfg.storage_width,
            cfg.storage_height,
            cfg.window,
        ) != prev_geometry
        {
            guard.surface_slots.clear();
        }
        if let Some(engine) = guard.engine.as_mut()
            && (cfg.bitmap_cache_mib, cfg.glyph_cache_max) != prev_cache
        {
            let bm = if cfg.bitmap_cache_mib == 0 {
                DEFAULT_BITMAP_CACHE_MIB
            } else {
                cfg.bitmap_cache_mib as c_int
            };
            let gm = cfg.glyph_cache_max as c_int;
            // SAFETY: `engine.renderer` is valid under lock.
            unsafe { sys::ass_set_cache_limits(engine.renderer.as_ptr(), gm, bm) };
            engine.bitmap_cache_mib = bm;
            engine.glyph_cache_max = gm;
        }
        guard.redraw = true;
        Ok(())
    }

    pub fn add_memory_font(&mut self, name: &str, bytes: &Arc<[u8]>) {
        let mut guard = self.state.lock().expect("libass state lock");
        guard.memory_fonts.push(FontLease {
            family: name.to_owned(),
            bytes: Arc::clone(bytes),
        });
    }

    pub fn clear_memory_fonts(&mut self) {
        let mut guard = self.state.lock().expect("libass state lock");
        guard.memory_fonts.clear();
    }

    pub fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), RenderError> {
        let (fonts, default_family, system_fonts) = {
            let mut guard = self.state.lock().expect("libass state lock");
            guard.last_script.clear();
            guard.last_script.extend_from_slice(ass_bytes);
            (
                guard.memory_fonts.clone(),
                guard.config.default_family.clone().unwrap_or_default(),
                guard.config.system_fonts,
            )
        };
        let snapshot = RenderSnapshot {
            script: ass_bytes.to_vec(),
            fonts,
            default_family,
            system_fonts,
        };
        self.prepare_shared(snapshot).map(|_| ())
    }

    /// Calls `ass_track_events_modified(track, first_eid)` on the active track.
    pub fn notify_events_modified(&self, first_eid: i32) {
        let mut guard = self.state.lock().expect("libass state lock");
        if let Some(engine) = guard.engine.as_mut()
            && let Some(current) = engine.tracks.first_mut()
        {
            // SAFETY: `current.track` is valid under lock.
            unsafe {
                sys::ass_track_events_modified(current.track.as_ptr(), first_eid);
                sys::ass_track_reset_layout_state(current.track.as_ptr());
            }
            current.layout_epoch = current.layout_epoch.wrapping_add(1);
            current.stacking.invalidate_all();
            guard.redraw = true;
        }
    }

    /// Test helper: edits the `event_index`-th event's `Start` timestamp in place on the active track.
    pub fn edit_event_start_in_place(&self, event_index: usize, new_start_ms: i64) -> bool {
        let guard = self.state.lock().expect("libass state lock");
        let Some(engine) = &guard.engine else {
            return false;
        };
        let Some(track) = engine.current() else {
            return false;
        };
        // SAFETY: `track` is valid and `n_events` bounds `events`.
        unsafe {
            let t = &*track.as_ptr();
            if event_index >= t.n_events.max(0) as usize || t.events.is_null() {
                return false;
            }
            (*t.events.add(event_index)).start = new_start_ms;
            true
        }
    }

    /// Zero-allocation render into a caller-owned premultiplied RGBA8 surface.
    ///
    /// Pass the `drawn_bounds` returned by the last render into this surface as `prev_dirty`
    /// (provided the caller did not dirty pixels outside that rect), or pass a full-surface rect
    /// to force a full clear.
    pub fn render_into(
        &mut self,
        pts_ms: i64,
        prev_dirty: Option<SubtitleDirtyRect>,
        surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, RenderError> {
        let started = Instant::now();
        let mut guard = self.state.lock().expect("libass state lock");
        if guard.engine.as_ref().and_then(|e| e.current()).is_none() {
            return Err(RenderError::NoSnapshot);
        }
        let cfg_w = if guard.config.frame_width > 0 {
            guard.config.frame_width
        } else {
            surface.width
        };
        let cfg_h = if guard.config.frame_height > 0 {
            guard.config.frame_height
        } else {
            surface.height
        };
        let stor_w = if guard.config.storage_width > 0 {
            guard.config.storage_width
        } else {
            cfg_w
        };
        let stor_h = if guard.config.storage_height > 0 {
            guard.config.storage_height
        } else {
            cfg_h
        };
        let (fw, fh, sw, sh) = (cfg_w as i32, cfg_h as i32, stor_w as i32, stor_h as i32);
        let invalid = |w: i32, h: i32| w <= 0 || h <= 0 || w > MAX_DIMENSION || h > MAX_DIMENSION;
        if invalid(fw, fh) || invalid(sw, sh) || surface.width == 0 || surface.height == 0 {
            return Err(RenderError::InvalidSize);
        }
        let drawn = match guard.config.window {
            Some(win) if !dirty_rect_is_empty(win) => {
                let x0 = (win.x as i32).clamp(0, fw);
                let y0 = (win.y as i32).clamp(0, fh);
                let x1 = ((win.x + win.width) as i32).clamp(x0, fw);
                let y1 = ((win.y + win.height) as i32).clamp(y0, fh);
                PixelRect::new(x0, y0, x1 - x0, y1 - y0)
            }
            _ => PixelRect::new(0, 0, fw, fh),
        };
        if surface.width < drawn.width as u32 || surface.height < drawn.height as u32 {
            return Err(RenderError::InvalidSize);
        }
        let par = guard.config.par;
        let count_enabled = self.count_cost.load(Ordering::Relaxed) || guard.config.count_cost;
        let mut change: c_int = 0;

        guard.last_render_pooled = false;
        let (images, replayed, allow_parallel, cost_opt) = {
            let engine = guard.engine.as_mut().expect("engine present");
            engine.ensure_sizes(fw, fh, sw, sh, par);
            let (images, replayed, allow_parallel) = engine.draw(pts_ms, &mut change);
            let track = engine.current().expect("track present");
            let cost_opt = if count_enabled {
                let c_start = Instant::now();
                let mut c = RenderCost::default();
                // SAFETY: `track` and `images` are valid for this render.
                unsafe { count_render_cost(&mut c, &*track.as_ptr(), pts_ms, images) };
                Some(SubtitleRenderCost {
                    events: c.events.max(0) as u32,
                    images: c.images.max(0) as u32,
                    area: c.area.max(0) as u64,
                    blurred: c.blurred.max(0) as u32,
                    vector_clips: c.vector_clips.max(0) as u32,
                    render_ms: 0.0,
                    count_ms: c_start.elapsed().as_secs_f64() * 1000.0,
                })
            } else {
                None
            };
            (images, replayed, allow_parallel, cost_opt)
        };
        guard.redraw |= replayed;

        if change == 0 && !guard.redraw {
            return Ok(SubtitleRenderStatus::Unchanged);
        }
        guard.redraw = false;

        let cleared_rect = prev_dirty.filter(|&r| !dirty_rect_is_empty(r));
        let slot_key = SurfaceSlotKey {
            ptr: surface.rgba8_premul.as_ptr() as usize,
            len: surface.rgba8_premul.len(),
            width: surface.width,
            height: surface.height,
            stride: surface.stride_bytes,
        };
        let state = &mut *guard;
        let slot_idx = if let Some(pos) = state
            .surface_slots
            .iter()
            .position(|slot| slot.key == slot_key)
        {
            state.surface_slots[pos..].rotate_left(1);
            state.surface_slots.len() - 1
        } else {
            if state.surface_slots.len() >= MAX_SURFACE_SLOTS {
                state.surface_slots.remove(0);
            }
            state.surface_slots.push(SurfaceSlot {
                key: slot_key,
                union_rect: None,
                drawn: DrawnBoxes::default(),
            });
            state.surface_slots.len() - 1
        };
        let slot = &mut state.surface_slots[slot_idx];
        state.prev_boxes.clear();
        if let Some(prev) = cleared_rect {
            let covers_full_surface = prev.x == 0
                && prev.y == 0
                && prev.width >= surface.width
                && prev.height >= surface.height;
            if !covers_full_surface && slot.union_rect == Some(prev) && !slot.drawn.is_empty() {
                state.prev_boxes.extend_from_slice(slot.drawn.boxes());
            } else {
                let x0 = prev.x.min(surface.width);
                let y0 = prev.y.min(surface.height);
                let x1 = prev.x.saturating_add(prev.width).min(surface.width);
                let y1 = prev.y.saturating_add(prev.height).min(surface.height);
                if x0 < x1 && y0 < y1 {
                    state.prev_boxes.push(PixelRect::new(
                        x0 as i32,
                        y0 as i32,
                        (x1 - x0) as i32,
                        (y1 - y0) as i32,
                    ));
                }
            }
        }
        slot.drawn.clear();
        let bounds = collect_clipped_images(
            images,
            drawn,
            &mut state.clipped_images,
            Some(&mut slot.drawn),
        );
        let image_count = state.clipped_images.len();
        // SAFETY: `images` (and every `ClippedBitmap::src_ptr`) stays valid under `self.state`
        // until the next `ass_render_frame`, and all rects were clipped within `surface`.
        unsafe {
            clear_and_blend_bands_ex(
                surface.rgba8_premul,
                surface.stride_bytes,
                surface.width as usize,
                surface.height as usize,
                &state.prev_boxes,
                &state.clipped_images,
                PixelOrder::Rgba,
                blend_path(),
                allow_parallel,
            );
        }
        if bounds.is_empty() {
            slot.union_rect = None;
            slot.drawn.clear();
            return Ok(SubtitleRenderStatus::Empty { cleared_rect });
        }
        let drawn_bounds = SubtitleDirtyRect {
            x: bounds.x as u32,
            y: bounds.y as u32,
            width: bounds.width as u32,
            height: bounds.height as u32,
        };
        slot.union_rect = Some(drawn_bounds);
        let upload_rect = match cleared_rect {
            Some(prev) => dirty_rect_unite(prev, drawn_bounds),
            None => drawn_bounds,
        };
        let cost = cost_opt.map(|mut c| {
            c.render_ms = (started.elapsed().as_secs_f64() * 1000.0 - c.count_ms).max(0.0);
            c
        });
        Ok(SubtitleRenderStatus::Rendered {
            drawn_bounds,
            upload_rect,
            image_count,
            cost,
        })
    }

    /// Zero-allocation atlas packing via the altqx libass `ass_frame_pack_atlas` extension.
    pub fn render_atlas_into(
        &mut self,
        pts_ms: i64,
        max_size: i32,
        padding: i32,
        max_pages: i32,
        atlas: &mut SubtitleAtlas,
    ) -> Result<SubtitleAtlasStatus, RenderError> {
        let mut guard = self.state.lock().expect("libass state lock");
        let cfg_w = guard.config.frame_width as i32;
        let cfg_h = guard.config.frame_height as i32;
        let stor_w = if guard.config.storage_width > 0 {
            guard.config.storage_width as i32
        } else {
            cfg_w
        };
        let stor_h = if guard.config.storage_height > 0 {
            guard.config.storage_height as i32
        } else {
            cfg_h
        };
        let invalid = |w: i32, h: i32| w <= 0 || h <= 0 || w > MAX_DIMENSION || h > MAX_DIMENSION;
        if guard.engine.as_ref().and_then(|e| e.current()).is_none() {
            return Err(RenderError::NoSnapshot);
        }
        if invalid(cfg_w, cfg_h) || invalid(stor_w, stor_h) {
            return Err(RenderError::InvalidSize);
        }
        let started = Instant::now();
        let par = guard.config.par;
        let force_redraw = guard.redraw;
        let count_enabled = self.count_cost.load(Ordering::Relaxed) || guard.config.count_cost;
        guard.last_render_pooled = false;
        let mut change: c_int = 0;

        let engine = guard.engine.as_mut().expect("engine present");
        engine.ensure_sizes(cfg_w, cfg_h, stor_w, stor_h, par);
        let (images, replayed, _allow_parallel) = engine.draw(pts_ms, &mut change);
        if change == 0 && !force_redraw && !replayed {
            return Ok(SubtitleAtlasStatus::Unchanged);
        }
        let track = engine.current().expect("track present");
        let cost_opt = if count_enabled {
            let c_start = Instant::now();
            let mut c = RenderCost::default();
            // SAFETY: `track` and `images` are valid for this render.
            unsafe { count_render_cost(&mut c, &*track.as_ptr(), pts_ms, images) };
            Some(SubtitleRenderCost {
                events: c.events.max(0) as u32,
                images: c.images.max(0) as u32,
                area: c.area.max(0) as u64,
                blurred: c.blurred.max(0) as u32,
                vector_clips: c.vector_clips.max(0) as u32,
                render_ms: 0.0,
                count_ms: c_start.elapsed().as_secs_f64() * 1000.0,
            })
        } else {
            None
        };
        guard.redraw = false;

        let state = &mut *guard;
        let renderer_ptr = state
            .engine
            .as_mut()
            .expect("engine present")
            .renderer
            .as_ptr();
        // SAFETY: `renderer_ptr` and `images` are valid under lock.
        let packed = unsafe {
            sys::ass_frame_pack_atlas(renderer_ptr, images, max_size, padding, max_pages)
        };
        if packed.is_null() {
            state.atlas_dirty_bands.clear();
            return Err(RenderError::BackendFailure);
        }
        // SAFETY: `packed` is non-null and owned by `renderer_ptr` until next atlas/renderer call.
        let packed = unsafe { &*packed };
        let Some(valid) = validate_packed_atlas(packed)? else {
            atlas.clear();
            state.atlas_dirty_bands.clear();
            return Ok(SubtitleAtlasStatus::Empty);
        };
        if !read_dirty_bands(
            renderer_ptr,
            Some((valid.pages, valid.height)),
            &mut state.atlas_dirty_bands,
        ) && valid.pixels_changed
        {
            state
                .atlas_dirty_bands
                .extend((0..valid.pages).map(|page| AtlasDirtyBand {
                    page,
                    y: 0,
                    height: valid.height,
                }));
        }
        atlas.width = valid.width;
        atlas.height = valid.total_height;
        atlas.r8_coverage.clear();
        atlas.r8_coverage.extend_from_slice(valid.pixels);
        atlas.quads.clear();
        atlas.quads.extend(valid.instances.iter().map(|i| {
            let src_y = i
                .page
                .checked_mul(packed.height)
                .and_then(|base| base.checked_add(i.atlas_y))
                .and_then(|y| u16::try_from(y).ok())
                .unwrap_or(0);
            let r = ((i.color >> 24) & 0xff) as u8;
            let g = ((i.color >> 16) & 0xff) as u8;
            let b = ((i.color >> 8) & 0xff) as u8;
            let a = 255u8.saturating_sub((i.color & 0xff) as u8);
            SubtitleAtlasQuad {
                dst_x: i.dst_x,
                dst_y: i.dst_y,
                src_x: u16::try_from(i.atlas_x).unwrap_or(0),
                src_y,
                width: u16::try_from(i.w).unwrap_or(0),
                height: u16::try_from(i.h).unwrap_or(0),
                rgba: [r, g, b, a],
            }
        }));
        let cost = cost_opt.map(|mut c| {
            c.render_ms = (started.elapsed().as_secs_f64() * 1000.0 - c.count_ms).max(0.0);
            c
        });
        Ok(SubtitleAtlasStatus::Packed {
            quad_count: valid.instances.len(),
            cost,
        })
    }

    pub fn reset_atlas(&mut self) {
        let mut guard = self.state.lock().expect("libass state lock");
        guard.redraw = true;
        guard.atlas_dirty_bands.clear();
        if let Some(engine) = guard.engine.as_mut() {
            // SAFETY: `engine.renderer` is valid under lock.
            unsafe { sys::ass_frame_atlas_reset(engine.renderer.as_ptr()) };
        }
    }

    /// Queries the modified horizontal row bands from the most recent packed atlas frame.
    pub fn atlas_dirty_bands(&self, out: &mut Vec<AtlasDirtyBand>) {
        let guard = self.state.lock().expect("libass state lock");
        if let Some(engine) = &guard.engine {
            let _ = read_dirty_bands(engine.renderer.as_ptr(), None, out);
        } else {
            out.clear();
        }
    }

    /// Packs the active frame into libass's internal R8 atlas and borrows pages, quads,
    /// change flags, and dirty row bands directly without copying the R8 volume.
    pub fn with_packed_atlas_view<R>(
        &mut self,
        pts_ms: i64,
        max_size: i32,
        padding: i32,
        max_pages: i32,
        f: impl FnOnce(&PackedAtlasView<'_>) -> R,
    ) -> Result<R, RenderError> {
        let mut guard = self.state.lock().expect("libass state lock");
        let cfg_w = guard.config.frame_width as i32;
        let cfg_h = guard.config.frame_height as i32;
        let stor_w = if guard.config.storage_width > 0 {
            guard.config.storage_width as i32
        } else {
            cfg_w
        };
        let stor_h = if guard.config.storage_height > 0 {
            guard.config.storage_height as i32
        } else {
            cfg_h
        };
        let invalid = |w: i32, h: i32| w <= 0 || h <= 0 || w > MAX_DIMENSION || h > MAX_DIMENSION;
        if guard.engine.as_ref().and_then(|e| e.current()).is_none() {
            return Err(RenderError::NoSnapshot);
        }
        if invalid(cfg_w, cfg_h) || invalid(stor_w, stor_h) {
            return Err(RenderError::InvalidSize);
        }
        let par = guard.config.par;
        let mut change: c_int = 0;
        guard.last_render_pooled = false;
        guard.redraw = true;
        let state = &mut *guard;
        let engine = state.engine.as_mut().expect("engine present");
        engine.ensure_sizes(cfg_w, cfg_h, stor_w, stor_h, par);
        let (images, _replayed, _allow_parallel) = engine.draw(pts_ms, &mut change);
        let renderer_ptr = engine.renderer.as_ptr();
        // SAFETY: `renderer_ptr` and `images` are valid under lock.
        let packed = unsafe {
            sys::ass_frame_pack_atlas(renderer_ptr, images, max_size, padding, max_pages)
        };
        if packed.is_null() {
            state.atlas_dirty_bands.clear();
            return Err(RenderError::BackendFailure);
        }
        // SAFETY: `packed` and its slices remain valid until the next atlas/renderer call.
        let packed = unsafe { &*packed };
        let view = match validate_packed_atlas(packed)? {
            Some(valid) => {
                if !read_dirty_bands(
                    renderer_ptr,
                    Some((valid.pages, valid.height)),
                    &mut state.atlas_dirty_bands,
                ) && valid.pixels_changed
                {
                    state
                        .atlas_dirty_bands
                        .extend((0..valid.pages).map(|page| AtlasDirtyBand {
                            page,
                            y: 0,
                            height: valid.height,
                        }));
                }
                PackedAtlasView {
                    width: valid.width,
                    height: valid.height,
                    pages: valid.pages,
                    pixels: valid.pixels,
                    instances: valid.instances,
                    pixels_changed: valid.pixels_changed,
                    instances_changed: valid.instances_changed,
                    dirty_bands: &state.atlas_dirty_bands,
                }
            }
            None => {
                state.atlas_dirty_bands.clear();
                PackedAtlasView {
                    width: 0,
                    height: 0,
                    pages: 0,
                    pixels: &[],
                    instances: &[],
                    pixels_changed: packed.pixels_changed != 0,
                    instances_changed: packed.instances_changed != 0,
                    dirty_bands: &state.atlas_dirty_bands,
                }
            }
        };
        Ok(f(&view))
    }

    /// Packs the active frame into libass's internal R8 atlas and borrows the pages and quads
    /// directly without copying the R8 volume.
    pub fn with_packed_atlas<R>(
        &mut self,
        pts_ms: i64,
        max_size: i32,
        padding: i32,
        max_pages: i32,
        f: impl FnOnce(u32, u32, u32, &[u8], &[sys::ASS_AtlasInstance]) -> R,
    ) -> Result<R, RenderError> {
        self.with_packed_atlas_view(pts_ms, max_size, padding, max_pages, |view| {
            f(
                view.width,
                view.height,
                view.pages,
                view.pixels,
                view.instances,
            )
        })
    }
}

impl SubtitleRendererPort for LibassRenderer {
    fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError> {
        self.prepare_shared(snapshot)
    }

    fn render(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.render_shared(time_us, width, height)
    }

    fn render_scaled(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        self.render_scaled_shared(time_us, width, height, video_width, video_height)
    }

    fn render_window(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
        window: PixelRect,
    ) -> Result<OverlayFrame, RenderError> {
        self.render_window_shared(time_us, width, height, video_width, video_height, window)
    }
}

fn bitmap_rect(image: &ClippedBitmap) -> PixelRect {
    PixelRect::new(
        image.dst_x as i32,
        image.dst_y as i32,
        image.width as i32,
        image.height as i32,
    )
}

fn intersection(a: PixelRect, b: PixelRect) -> Option<PixelRect> {
    let x = a.x.max(b.x);
    let y = a.y.max(b.y);
    let right = (a.x + a.width).min(b.x + b.width);
    let bottom = (a.y + a.height).min(b.y + b.height);
    (x < right && y < bottom).then(|| PixelRect::new(x, y, right - x, bottom - y))
}

fn repaint_changes(
    previous: &mut Vec<ClippedBitmap>,
    current: &[ClippedBitmap],
    clear: &mut Vec<PixelRect>,
) -> bool {
    if current.len() != previous.len() || current.len() > 512 {
        return false;
    }
    let mut damage = [PixelRect::EMPTY; 32];
    let mut count = 0;
    for (old, new) in previous.iter().zip(current) {
        // libass keeps the previous frame alive through rendering, so equal addresses still identify immutable pixels.
        if old == new {
            continue;
        }
        let mut rect = bitmap_rect(old).unite(bitmap_rect(new));
        while let Some(i) = damage[..count]
            .iter()
            .position(|&r| intersection(r, rect).is_some())
        {
            rect = rect.unite(damage[i]);
            count -= 1;
            damage[i] = damage[count];
        }
        if count == damage.len() {
            return false;
        }
        damage[count] = rect;
        count += 1;
    }
    previous.clear();
    clear.clear();
    clear.extend_from_slice(&damage[..count]);
    for &image in current {
        for &rect in &damage[..count] {
            if let Some(hit) = intersection(bitmap_rect(&image), rect) {
                let x = hit.x as usize;
                let y = hit.y as usize;
                let offset = (y - image.dst_y) * image.src_stride + (x - image.dst_x);
                previous.push(ClippedBitmap {
                    dst_x: x,
                    dst_y: y,
                    width: hit.width as usize,
                    height: hit.height as usize,
                    src_ptr: image.src_ptr.wrapping_add(offset),
                    ..image
                });
            }
        }
    }
    true
}

fn collect_clipped_images(
    mut img_ptr: *mut ASS_Image,
    drawn: PixelRect,
    out: &mut Vec<ClippedBitmap>,
    mut boxes: Option<&mut hikari_video::overlay::DrawnBoxes>,
) -> PixelRect {
    out.clear();
    let mut bounds = PixelRect::EMPTY;
    while !img_ptr.is_null() {
        // SAFETY: `img_ptr` walks libass's linked list of valid `ASS_Image` nodes.
        let img = unsafe { &*img_ptr };
        img_ptr = img.next;
        if (img.color & 0xff) == 0xff || img.w <= 0 || img.h <= 0 || img.bitmap.is_null() {
            continue;
        }
        let x0 = drawn.x.max(img.dst_x);
        let y0 = drawn.y.max(img.dst_y);
        let x1 = (drawn.x + drawn.width).min(img.dst_x + img.w);
        let y1 = (drawn.y + drawn.height).min(img.dst_y + img.h);
        if x0 >= x1 || y0 >= y1 {
            continue;
        }
        let dst_x = (x0 - drawn.x) as usize;
        let dst_y = (y0 - drawn.y) as usize;
        let w = (x1 - x0) as usize;
        let h = (y1 - y0) as usize;
        let src_stride = img.stride as usize;
        let src_off = (y0 - img.dst_y) as usize * src_stride + (x0 - img.dst_x) as usize;
        // SAFETY: libass guarantees bitmap has at least `(img.h - 1) * img.stride + img.w` bytes.
        let src_ptr = unsafe { img.bitmap.add(src_off) };
        out.push(ClippedBitmap {
            dst_x,
            dst_y,
            width: w,
            height: h,
            src_ptr,
            src_stride,
            color: img.color,
        });
        let rect = PixelRect::new(dst_x as i32, dst_y as i32, w as i32, h as i32);
        if let Some(ref mut b) = boxes {
            b.add(rect);
        }
        bounds = bounds.unite(rect);
    }
    bounds
}

fn any_tag(text: &str, mut test: impl FnMut(&str) -> bool) -> bool {
    let bytes = text.as_bytes();
    let mut pos = 0usize;
    while let Some(rel_open) = text[pos..].find('{') {
        let open = pos + rel_open;
        let Some(rel_close) = text[open + 1..].find('}') else {
            return false;
        };
        let close = open + 1 + rel_close;
        let block = &text[open + 1..close];
        let mut at = 0usize;
        while let Some(rel_slash) = block[at..].find('\\') {
            let start = at + rel_slash + 1;
            let end = block[start..]
                .find('\\')
                .map_or(block.len(), |next| start + next);
            if test(&block[start..end]) {
                return true;
            }
            at = end;
        }
        pos = close + 1;
        if pos >= bytes.len() {
            break;
        }
    }
    false
}

fn tag_value(raw: &str) -> f64 {
    let trimmed = raw.trim_start_matches([' ', '\t']);
    let bytes = trimmed.as_bytes();
    let mut i = 0usize;
    if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
        i += 1;
    }
    let mut seen_digit = false;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        seen_digit = true;
        i += 1;
    }
    if i < bytes.len() && bytes[i] == b'.' {
        i += 1;
        while i < bytes.len() && bytes[i].is_ascii_digit() {
            seen_digit = true;
            i += 1;
        }
    }
    if !seen_digit {
        return 0.0;
    }
    trimmed[..i].parse::<f64>().unwrap_or(0.0)
}

fn is_blur_tag(tag: &str) -> bool {
    if let Some(rest) = tag.strip_prefix("blur") {
        tag_value(rest) > 0.0
    } else if let Some(rest) = tag.strip_prefix("be") {
        tag_value(rest) > 0.0
    } else {
        false
    }
}

fn is_vector_clip_tag(tag: &str) -> bool {
    let tag = tag.strip_prefix('i').unwrap_or(tag);
    let Some(rest) = tag.strip_prefix("clip(") else {
        return false;
    };
    let args = rest.find(')').map_or(rest, |end| &rest[..end]);
    args.bytes().any(|b| matches!(b, b'm' | b'M' | b'n' | b'N'))
}

unsafe fn count_render_cost(
    cost: &mut RenderCost,
    track: &ASS_Track,
    ms: i64,
    mut images: *mut ASS_Image,
) {
    cost.counted = true;
    let n_events = track.n_events.max(0) as usize;
    if n_events > 0 && !track.events.is_null() {
        // SAFETY: libass guarantees `track.events` has `n_events` valid entries.
        let events = unsafe { std::slice::from_raw_parts(track.events, n_events) };
        for ev in events {
            if ev.start > ms || ev.start + ev.duration <= ms {
                continue;
            }
            cost.events += 1;
            if !ev.text.is_null() {
                // SAFETY: libass guarantees `ev.text` is NUL-terminated.
                let text = unsafe { CStr::from_ptr(ev.text) }.to_string_lossy();
                if any_tag(&text, is_blur_tag) {
                    cost.blurred += 1;
                }
                if any_tag(&text, is_vector_clip_tag) {
                    cost.vector_clips += 1;
                }
            }
        }
    }
    while !images.is_null() {
        // SAFETY: `images` walks libass's linked list of valid `ASS_Image` nodes.
        let img = unsafe { &*images };
        cost.images += 1;
        cost.area += img.w as i64 * img.h as i64;
        images = img.next;
    }
}

fn render_error_to_service(err: RenderError) -> ServiceError {
    ServiceError::new(format!("{err:?}"))
}

impl SubtitleRenderer for LibassRenderer {
    fn configure(&mut self, cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
        LibassRenderer::configure(self, cfg).map_err(render_error_to_service)
    }

    fn add_memory_font(&mut self, name: &str, bytes: &Arc<[u8]>) {
        LibassRenderer::add_memory_font(self, name, bytes);
    }

    fn clear_memory_fonts(&mut self) {
        LibassRenderer::clear_memory_fonts(self);
    }

    fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
        LibassRenderer::set_script(self, ass_bytes).map_err(render_error_to_service)
    }

    fn notify_events_modified(&mut self) {
        LibassRenderer::notify_events_modified(self, 0);
    }

    fn render_into(
        &mut self,
        pts_ms: i64,
        prev_dirty: Option<SubtitleDirtyRect>,
        surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, ServiceError> {
        LibassRenderer::render_into(self, pts_ms, prev_dirty, surface)
            .map_err(render_error_to_service)
    }

    fn render_atlas_into(
        &mut self,
        pts_ms: i64,
        atlas: &mut SubtitleAtlas,
    ) -> Result<SubtitleAtlasStatus, ServiceError> {
        LibassRenderer::render_atlas_into(self, pts_ms, 2048, 1, 4, atlas)
            .map_err(render_error_to_service)
    }

    fn font_diagnostics(&self, out: &mut Vec<FontDiagnostic>) {
        LibassRenderer::font_diagnostics(self, out);
    }
}

/// Factory constructing `LibassRenderer` instances behind `hikari_seams::SubtitleRendererFactory`.
#[derive(Clone, Copy, Debug, Default)]
pub struct LibassRendererFactory;

impl SubtitleRendererFactory for LibassRendererFactory {
    fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
        Ok(Box::new(LibassRenderer::new()))
    }
}
