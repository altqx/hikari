//! The declarations of `media_c.h`. CMake builds `media_c.c` and links it, with FFMS2 and FFmpeg, into the binaries
//! that call this crate.

use std::ffi::{c_char, c_void};
use std::mem::{offset_of, size_of};

#[repr(C)]
pub struct Indexer {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct Index {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct Video {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct Audio {
    _opaque: [u8; 0],
}
#[repr(C)]
pub struct Resampler {
    _opaque: [u8; 0],
}

pub const TRACK_VIDEO: i32 = 0;
pub const TRACK_AUDIO: i32 = 1;
pub const TRACK_SUBTITLE: i32 = 3;
pub const TRACK_ATTACHMENT: i32 = 4;
pub const EVERY_AUDIO_TRACK: i32 = -2;
pub const DELAY_NO_SHIFT: i32 = -3;
pub const DELAY_FIRST_VIDEO_TRACK: i32 = -1;

pub const PIX_BGRA8: i32 = 1;
pub const PIX_YUV420P8: i32 = 2;
pub const PIX_NV12: i32 = 3;
pub const PIX_NV21: i32 = 4;
pub const PIX_P010: i32 = 5;
pub const PIX_P016: i32 = 6;
pub const PIX_YUV420P10: i32 = 7;
pub const PIX_YUV422P8: i32 = 8;
pub const PIX_YUV444P8: i32 = 9;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VideoProperties {
    pub fps_num: i64,
    pub fps_den: i64,
    pub time_base_num: i64,
    pub time_base_den: i64,
    pub frames: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub reserved: i32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub data: *const u8,
    pub stride: i64,
    pub width: i32,
    pub height: i32,
    pub encoded_width: i32,
    pub encoded_height: i32,
    pub encoded_pixel_format: i32,
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
    pub reserved: i32,
}

impl Default for Frame {
    fn default() -> Self {
        Frame {
            data: std::ptr::null(),
            stride: 0,
            width: 0,
            height: 0,
            encoded_width: 0,
            encoded_height: 0,
            encoded_pixel_format: 0,
            color_space: 0,
            color_range: 0,
            primaries: 0,
            transfer: 0,
            reserved: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PlanarFrameRaw {
    pub data: [*const u8; 4],
    pub stride: [i32; 4],
    pub width: i32,
    pub height: i32,
    pub encoded_width: i32,
    pub encoded_height: i32,
    pub pixel_format: i32,
    pub encoded_pixel_format: i32,
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
    pub bit_depth: i32,
    pub chroma_shift_x: i32,
    pub chroma_shift_y: i32,
    pub format_kind: i32,
}

impl Default for PlanarFrameRaw {
    fn default() -> Self {
        Self {
            data: [std::ptr::null(); 4],
            stride: [0; 4],
            width: 0,
            height: 0,
            encoded_width: 0,
            encoded_height: 0,
            pixel_format: 0,
            encoded_pixel_format: 0,
            color_space: 0,
            color_range: 0,
            primaries: 0,
            transfer: 0,
            bit_depth: 0,
            chroma_shift_x: 0,
            chroma_shift_y: 0,
            format_kind: 0,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelFormat {
    pub components: i32,
    pub chroma_shift_x: i32,
    pub chroma_shift_y: i32,
    pub bit_depth: i32,
    pub found: u8,
    pub rgb: u8,
    pub reserved: [u8; 6],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AudioProperties {
    pub channel_layout: i64,
    pub sample_count: i64,
    pub origin_us: i64,
    pub sample_format: i32,
    pub sample_rate: i32,
    pub bits_per_sample: i32,
    pub channels: i32,
}

const _: () = {
    assert!(size_of::<VideoProperties>() == 48);
    assert!(offset_of!(VideoProperties, fps_num) == 0);
    assert!(offset_of!(VideoProperties, fps_den) == 8);
    assert!(offset_of!(VideoProperties, time_base_num) == 16);
    assert!(offset_of!(VideoProperties, time_base_den) == 24);
    assert!(offset_of!(VideoProperties, frames) == 32);
    assert!(offset_of!(VideoProperties, sar_num) == 36);
    assert!(offset_of!(VideoProperties, sar_den) == 40);
    assert!(offset_of!(VideoProperties, reserved) == 44);

    assert!(size_of::<Frame>() == 56);
    assert!(offset_of!(Frame, data) == 0);
    assert!(offset_of!(Frame, stride) == 8);
    assert!(offset_of!(Frame, width) == 16);
    assert!(offset_of!(Frame, height) == 20);
    assert!(offset_of!(Frame, encoded_width) == 24);
    assert!(offset_of!(Frame, encoded_height) == 28);
    assert!(offset_of!(Frame, encoded_pixel_format) == 32);
    assert!(offset_of!(Frame, color_space) == 36);
    assert!(offset_of!(Frame, color_range) == 40);
    assert!(offset_of!(Frame, primaries) == 44);
    assert!(offset_of!(Frame, transfer) == 48);
    assert!(offset_of!(Frame, reserved) == 52);

    assert!(size_of::<PlanarFrameRaw>() == 104);
    assert!(offset_of!(PlanarFrameRaw, data) == 0);
    assert!(offset_of!(PlanarFrameRaw, stride) == 32);
    assert!(offset_of!(PlanarFrameRaw, width) == 48);
    assert!(offset_of!(PlanarFrameRaw, height) == 52);
    assert!(offset_of!(PlanarFrameRaw, encoded_width) == 56);
    assert!(offset_of!(PlanarFrameRaw, encoded_height) == 60);
    assert!(offset_of!(PlanarFrameRaw, pixel_format) == 64);
    assert!(offset_of!(PlanarFrameRaw, encoded_pixel_format) == 68);
    assert!(offset_of!(PlanarFrameRaw, color_space) == 72);
    assert!(offset_of!(PlanarFrameRaw, color_range) == 76);
    assert!(offset_of!(PlanarFrameRaw, primaries) == 80);
    assert!(offset_of!(PlanarFrameRaw, transfer) == 84);
    assert!(offset_of!(PlanarFrameRaw, bit_depth) == 88);
    assert!(offset_of!(PlanarFrameRaw, chroma_shift_x) == 92);
    assert!(offset_of!(PlanarFrameRaw, chroma_shift_y) == 96);
    assert!(offset_of!(PlanarFrameRaw, format_kind) == 100);

    assert!(size_of::<PixelFormat>() == 24);
    assert!(offset_of!(PixelFormat, components) == 0);
    assert!(offset_of!(PixelFormat, chroma_shift_x) == 4);
    assert!(offset_of!(PixelFormat, chroma_shift_y) == 8);
    assert!(offset_of!(PixelFormat, bit_depth) == 12);
    assert!(offset_of!(PixelFormat, found) == 16);
    assert!(offset_of!(PixelFormat, rgb) == 17);
    assert!(offset_of!(PixelFormat, reserved) == 18);

    assert!(size_of::<AudioProperties>() == 40);
    assert!(offset_of!(AudioProperties, channel_layout) == 0);
    assert!(offset_of!(AudioProperties, sample_count) == 8);
    assert!(offset_of!(AudioProperties, origin_us) == 16);
    assert!(offset_of!(AudioProperties, sample_format) == 24);
    assert!(offset_of!(AudioProperties, sample_rate) == 28);
    assert!(offset_of!(AudioProperties, bits_per_sample) == 32);
    assert!(offset_of!(AudioProperties, channels) == 36);
};

pub type ProgressFn = unsafe extern "C" fn(context: *mut c_void, done: i64, total: i64) -> i32;
pub type AttachmentFn = unsafe extern "C" fn(
    context: *mut c_void,
    filename: *const u8,
    filename_len: usize,
    has_filename: u8,
    mimetype: *const u8,
    mimetype_len: usize,
    data: *const u8,
    data_len: usize,
) -> i32;
pub type ChapterFn = unsafe extern "C" fn(
    context: *mut c_void,
    start_us: i64,
    end_us: i64,
    title: *const u8,
    title_len: usize,
) -> i32;
pub type SubtitleFn = unsafe extern "C" fn(
    context: *mut c_void,
    start_ms: i64,
    duration_ms: i64,
    total_ms: i64,
    line: *const u8,
    line_len: usize,
) -> i32;

unsafe extern "C" {
    pub fn hk_media_init();

    pub fn hk_media_indexer_open(
        path: *const u8,
        path_len: usize,
        error: *mut c_char,
        error_len: usize,
    ) -> *mut Indexer;
    pub fn hk_media_indexer_cancel(indexer: *mut Indexer);
    pub fn hk_media_indexer_track_count(indexer: *mut Indexer) -> i32;
    pub fn hk_media_indexer_track_type(indexer: *mut Indexer, track: i32) -> i32;
    pub fn hk_media_indexer_text(
        indexer: *mut Indexer,
        track: i32,
        which: i32,
        out: *mut u8,
        capacity: usize,
    ) -> i64;
    pub fn hk_media_indexer_index_audio(indexer: *mut Indexer, track: i32);
    pub fn hk_media_indexer_index(
        indexer: *mut Indexer,
        ignore_errors: u8,
        progress: Option<ProgressFn>,
        context: *mut c_void,
        error: *mut c_char,
        error_len: usize,
    ) -> *mut Index;
    pub fn hk_media_indexer_attachment(
        indexer: *mut Indexer,
        track: i32,
        each: AttachmentFn,
        context: *mut c_void,
    ) -> i32;

    pub fn hk_media_index_read(
        path: *const u8,
        path_len: usize,
        error: *mut c_char,
        error_len: usize,
    ) -> *mut Index;
    pub fn hk_media_index_belongs_to(
        index: *mut Index,
        source: *const u8,
        source_len: usize,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_index_write(
        index: *mut Index,
        path: *const u8,
        path_len: usize,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_index_free(index: *mut Index);
    pub fn hk_media_index_track_count(index: *mut Index) -> i32;
    pub fn hk_media_index_track_type(index: *mut Index, track: i32) -> i32;
    pub fn hk_media_index_first_track(index: *mut Index, track_type: i32) -> i32;

    pub fn hk_media_video_open(
        path: *const u8,
        path_len: usize,
        track: i32,
        index: *mut Index,
        threads: i32,
        error: *mut c_char,
        error_len: usize,
    ) -> *mut Video;
    pub fn hk_media_video_free(video: *mut Video);
    pub fn hk_media_video_read_properties(video: *mut Video, out: *mut VideoProperties);
    pub fn hk_media_video_frame_info(
        video: *mut Video,
        frame: i32,
        pts: *mut i64,
        keyframe: *mut u8,
    ) -> i32;
    pub fn hk_media_video_frame(
        video: *mut Video,
        frame: i32,
        out: *mut Frame,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_video_planar_frame(
        video: *mut Video,
        frame: i32,
        out: *mut PlanarFrameRaw,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_video_output_bgra(
        video: *mut Video,
        width: i32,
        height: i32,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_video_output_planar(
        video: *mut Video,
        width: i32,
        height: i32,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_video_reset_output_format(video: *mut Video);
    pub fn hk_media_video_input_matrix(
        video: *mut Video,
        color_space: i32,
        color_range: i32,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_pixel_format_describe(
        format: i32,
        out: *mut PixelFormat,
        name: *mut u8,
        capacity: usize,
    ) -> i64;

    pub fn hk_media_audio_open(
        path: *const u8,
        path_len: usize,
        track: i32,
        index: *mut Index,
        delay_mode: i32,
        error: *mut c_char,
        error_len: usize,
    ) -> *mut Audio;
    pub fn hk_media_audio_free(audio: *mut Audio);
    pub fn hk_media_audio_read_properties(audio: *mut Audio, out: *mut AudioProperties);
    pub fn hk_media_audio_output_display(
        audio: *mut Audio,
        channel_layout: *mut i64,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    pub fn hk_media_audio_read(
        audio: *mut Audio,
        out: *mut u8,
        start: i64,
        count: i64,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;

    pub fn hk_media_resampler_open(
        in_channel_layout: i64,
        in_channels: i32,
        in_sample_format: i32,
        in_rate: i32,
        out_channels: i32,
        out_rate: i32,
    ) -> *mut Resampler;
    pub fn hk_media_resampler_free(resampler: *mut Resampler);
    pub fn hk_media_resampler_convert(
        resampler: *mut Resampler,
        out: *mut f32,
        out_frames: i32,
        input: *const u8,
        in_frames: i32,
    ) -> i32;

    pub fn hk_media_chapters(
        path: *const u8,
        path_len: usize,
        each: ChapterFn,
        context: *mut c_void,
    ) -> i32;
    pub fn hk_media_subtitles(
        path: *const u8,
        path_len: usize,
        track: i32,
        each: SubtitleFn,
        context: *mut c_void,
    ) -> i32;

    #[cfg(unix)]
    pub fn hk_media_protect_stdout() -> i32;

    #[cfg(windows)]
    pub fn hk_media_protect_stdout_handle() -> *mut c_void;
}
