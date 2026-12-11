use std::ffi::{c_char, c_double, c_int, c_long, c_longlong, c_uint, c_void};

#[repr(C)]
pub struct AssLibrary {
    _private: [u8; 0],
}

#[repr(C)]
pub struct AssRenderer {
    _private: [u8; 0],
}

#[repr(C)]
pub struct AssTrack {
    _private: [u8; 0],
}

pub const ASS_FONT_DIAGNOSTICS_VERSION: c_int = 1;
pub const ASS_FONTPROVIDER_NONE: c_int = 0;
pub const ASS_FONTPROVIDER_AUTODETECT: c_int = 1;

pub const ASS_FONT_STAGE_REQUESTED: c_int = 1;
pub const ASS_FONT_STAGE_DEFAULT_FAMILY: c_int = 2;
pub const ASS_FONT_STAGE_FALLBACK: c_int = 3;
pub const ASS_FONT_STAGE_DEFAULT_PATH: c_int = 4;

pub type AssReadFn = unsafe extern "C" fn(*mut c_void, *mut u8, usize, usize) -> usize;

#[repr(C)]
pub struct AssFontSelection {
    pub stage: c_int,
    pub requested_family: *const c_char,
    pub bold: c_uint,
    pub italic: c_uint,
    pub code: u32,
    pub path: *const c_char,
    pub display_name: *const c_char,
    pub postscript_name: *const c_char,
    pub index: c_int,
    pub uid: c_int,
    pub embedded: c_int,
    pub read: Option<AssReadFn>,
    pub read_data: *mut c_void,
}

#[repr(C)]
pub struct AssFontDiagnostics {
    pub version: c_int,
    pub selected: Option<unsafe extern "C" fn(*mut c_void, *const AssFontSelection)>,
    pub face_opened: Option<
        unsafe extern "C" fn(
            *mut c_void,
            c_int,
            c_long,
            c_long,
            *const c_char,
            c_int,
            *const c_double,
        ),
    >,
    pub glyph_simulated: Option<unsafe extern "C" fn(*mut c_void, c_int, c_uint, c_int, c_int)>,
    pub glyph_missing:
        Option<unsafe extern "C" fn(*mut c_void, u32, *const c_char, c_uint, c_uint)>,
}

pub type HikariFontMsgFn = unsafe extern "C" fn(*mut c_void, *const c_char, usize);

#[repr(C)]
pub struct HikariFontMsgCtx {
    pub cb: Option<HikariFontMsgFn>,
    pub data: *mut c_void,
}

unsafe extern "C" {
    pub fn ass_library_init() -> *mut AssLibrary;
    pub fn ass_library_done(lib: *mut AssLibrary);
    pub fn ass_library_version() -> c_int;
    pub fn ass_add_font(
        lib: *mut AssLibrary,
        name: *const c_char,
        data: *const c_char,
        size: c_int,
    );
    pub fn ass_set_font_diagnostics(
        lib: *mut AssLibrary,
        callbacks: *const AssFontDiagnostics,
        data: *mut c_void,
    );
    pub fn ass_renderer_init(lib: *mut AssLibrary) -> *mut AssRenderer;
    pub fn ass_renderer_done(renderer: *mut AssRenderer);
    pub fn ass_set_frame_size(renderer: *mut AssRenderer, w: c_int, h: c_int);
    pub fn ass_set_fonts(
        renderer: *mut AssRenderer,
        default_font: *const c_char,
        default_family: *const c_char,
        dfp: c_int,
        config: *const c_char,
        update: c_int,
    );
    pub fn ass_read_memory(
        lib: *mut AssLibrary,
        buf: *mut c_char,
        bufsize: usize,
        codepage: *const c_char,
    ) -> *mut AssTrack;
    pub fn ass_free_track(track: *mut AssTrack);
    pub fn ass_render_frame(
        renderer: *mut AssRenderer,
        track: *mut AssTrack,
        now: c_longlong,
        detect_change: *mut c_int,
    ) -> *mut c_void;

    pub fn hikari_font_set_message_cb(lib: *mut AssLibrary, ctx: *mut HikariFontMsgCtx);
    pub fn hikari_font_track_event_count(track: *const AssTrack) -> c_int;
    pub fn hikari_font_track_event_midpoint(track: *const AssTrack, index: c_int) -> i64;
    pub fn hikari_font_render_frame_rgba(
        renderer: *mut AssRenderer,
        track: *mut AssTrack,
        pts_ms: i64,
        rgba: *mut u8,
        width: c_int,
        height: c_int,
    );
}
