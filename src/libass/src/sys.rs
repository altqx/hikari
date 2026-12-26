#![allow(non_camel_case_types)]

use std::ffi::{c_char, c_double, c_int, c_long, c_longlong, c_uchar, c_uint, c_void};

pub const ASS_FONTPROVIDER_NONE: c_int = 0;
pub const ASS_FONTPROVIDER_AUTODETECT: c_int = 1;
pub const ASS_FONT_DIAGNOSTICS_VERSION: c_int = 1;

#[repr(C)]
pub struct ASS_Library {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ASS_Renderer {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ASS_Style {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ASS_RenderPriv {
    _private: [u8; 0],
}

#[repr(C)]
pub struct ASS_ParserPriv {
    _private: [u8; 0],
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ASS_Event {
    pub start: c_longlong,
    pub duration: c_longlong,
    pub read_order: c_int,
    pub layer: c_int,
    pub style: c_int,
    pub name: *mut c_char,
    pub margin_l: c_int,
    pub margin_r: c_int,
    pub margin_v: c_int,
    pub effect: *mut c_char,
    pub text: *mut c_char,
    pub render_priv: *mut ASS_RenderPriv,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub struct ASS_Track {
    pub n_styles: c_int,
    pub max_styles: c_int,
    pub n_events: c_int,
    pub max_events: c_int,
    pub styles: *mut ASS_Style,
    pub events: *mut ASS_Event,
    pub style_format: *mut c_char,
    pub event_format: *mut c_char,
    pub track_type: c_int,
    pub play_res_x: c_int,
    pub play_res_y: c_int,
    pub timer: c_double,
    pub wrap_style: c_int,
    pub scaled_border_and_shadow: c_int,
    pub kerning: c_int,
    pub language: *mut c_char,
    pub ycbcr_matrix: c_int,
    pub default_style: c_int,
    pub name: *mut c_char,
    pub library: *mut ASS_Library,
    pub parser_priv: *mut ASS_ParserPriv,
    pub layout_res_x: c_int,
    pub layout_res_y: c_int,
}

#[repr(C)]
pub struct ASS_Image {
    pub w: c_int,
    pub h: c_int,
    pub stride: c_int,
    pub bitmap: *mut c_uchar,
    pub color: u32,
    pub dst_x: c_int,
    pub dst_y: c_int,
    pub next: *mut ASS_Image,
    pub kind: c_int,
}

#[repr(C)]
pub struct ASS_FontSelection {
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
    pub read: Option<unsafe extern "C" fn(*mut c_void, *mut c_uchar, usize, usize) -> usize>,
    pub read_data: *mut c_void,
}

#[repr(C)]
pub struct ASS_FontDiagnostics {
    pub version: c_int,
    pub selected: Option<unsafe extern "C" fn(*mut c_void, *const ASS_FontSelection)>,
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

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ASS_AtlasInstance {
    pub dst_x: i32,
    pub dst_y: i32,
    pub w: i32,
    pub h: i32,
    pub atlas_x: i32,
    pub atlas_y: i32,
    pub page: i32,
    pub color: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ASS_AtlasDirtyBand {
    pub page: c_int,
    pub y: c_int,
    pub height: c_int,
}

#[repr(C)]
pub struct ASS_Atlas {
    pub instances: *const ASS_AtlasInstance,
    pub n_instances: c_int,
    pub n_pages: c_int,
    pub width: c_int,
    pub height: c_int,
    pub buffer: *const c_uchar,
    pub pixels_changed: c_int,
    pub instances_changed: c_int,
}

pub type FrameJob = unsafe extern "C" fn(*mut c_void, c_uint);
pub type FrameDispatch =
    unsafe extern "C" fn(*mut c_void, Option<FrameJob>, *mut c_void, c_uint) -> c_int;

unsafe extern "C" {
    pub fn ass_library_version() -> c_int;
    pub fn ass_library_init() -> *mut ASS_Library;
    pub fn ass_library_done(priv_: *mut ASS_Library);
    pub fn ass_set_extract_fonts(priv_: *mut ASS_Library, extract: c_int);
    pub fn ass_set_fonts_dir(priv_: *mut ASS_Library, fonts_dir: *const c_char);
    pub fn ass_add_font(
        library: *mut ASS_Library,
        name: *const c_char,
        data: *const c_char,
        data_size: c_int,
    );
    pub fn ass_clear_fonts(library: *mut ASS_Library);
    pub fn ass_set_font_diagnostics(
        priv_: *mut ASS_Library,
        callbacks: *const ASS_FontDiagnostics,
        data: *mut c_void,
    );
    pub fn ass_renderer_init(priv_: *mut ASS_Library) -> *mut ASS_Renderer;
    pub fn ass_renderer_done(priv_: *mut ASS_Renderer);
    pub fn ass_set_frame_dispatch(
        priv_: *mut ASS_Renderer,
        dispatch: Option<FrameDispatch>,
        opaque: *mut c_void,
    );
    pub fn ass_set_frame_size(priv_: *mut ASS_Renderer, w: c_int, h: c_int);
    pub fn ass_set_storage_size(priv_: *mut ASS_Renderer, w: c_int, h: c_int);
    pub fn ass_set_pixel_aspect(priv_: *mut ASS_Renderer, par: c_double);
    pub fn ass_set_cache_limits(priv_: *mut ASS_Renderer, glyph_max: c_int, bitmap_max_size: c_int);
    pub fn ass_set_fonts(
        priv_: *mut ASS_Renderer,
        default_font: *const c_char,
        default_family: *const c_char,
        dfp: c_int,
        config: *const c_char,
        update: c_int,
    );
    pub fn ass_new_track(library: *mut ASS_Library) -> *mut ASS_Track;
    pub fn ass_read_memory(
        library: *mut ASS_Library,
        buf: *mut c_char,
        bufsize: usize,
        codepage: *const c_char,
    ) -> *mut ASS_Track;
    pub fn ass_free_track(track: *mut ASS_Track);
    pub fn ass_render_frame(
        priv_: *mut ASS_Renderer,
        track: *mut ASS_Track,
        now: c_longlong,
        detect_change: *mut c_int,
    ) -> *mut ASS_Image;
    pub fn ass_track_reset_layout_state(track: *mut ASS_Track);
    pub fn ass_track_events_modified(track: *mut ASS_Track, first_eid: c_int);
    pub fn ass_frame_pack_atlas(
        priv_: *mut ASS_Renderer,
        images: *mut ASS_Image,
        max_size: c_int,
        padding: c_int,
        max_pages: c_int,
    ) -> *const ASS_Atlas;
    pub fn ass_frame_atlas_reset(priv_: *mut ASS_Renderer);
    pub fn ass_frame_atlas_dirty_bands(
        priv_: *mut ASS_Renderer,
        out: *mut ASS_AtlasDirtyBand,
        cap: c_int,
    ) -> c_int;
    pub fn hikari_libass_silence_logs(library: *mut ASS_Library);
}
