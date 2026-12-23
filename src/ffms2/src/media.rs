//! Owner types over the C seam. Each handle frees itself on drop; borrowed views can't outlive the call that made
//! them valid.

use crate::sys;
use std::any::Any;
use std::ffi::{c_char, c_void};
use std::mem::ManuallyDrop;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::ptr::NonNull;
use std::sync::{Mutex, Once};

pub(crate) const ERROR_LEN: usize = 1024;
const TEXT_GUESS: usize = 256;

/// FFMS2's or FFmpeg's error text, as bytes.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MediaError(pub Vec<u8>);

impl MediaError {
    pub(crate) fn from_buffer(buffer: &[c_char; ERROR_LEN]) -> MediaError {
        MediaError(
            buffer
                .iter()
                .take_while(|c| **c != 0)
                .map(|c| *c as u8)
                .collect(),
        )
    }

    fn mismatch(text: &str) -> MediaError {
        MediaError(text.as_bytes().to_vec())
    }
}

/// Calls `FFMS_Init` once per process.
pub fn init() {
    static INIT: Once = Once::new();
    // SAFETY: FFMS_Init takes no pointers, and Once runs it a single time.
    INIT.call_once(|| unsafe { sys::hk_media_init() });
}

/// Duplicates the protocol stdout channel and redirects C stdout to stderr.
pub fn protect_protocol_stdout() -> Option<std::fs::File> {
    #[cfg(unix)]
    {
        use std::os::fd::FromRawFd;
        // SAFETY: hk_media_protect_stdout returns a newly dup'd fd owned by this caller, or -1.
        let fd = unsafe { sys::hk_media_protect_stdout() };
        // SAFETY: fd >= 0 is a valid, exclusively owned descriptor from dup(1).
        (fd >= 0).then(|| unsafe { std::fs::File::from_raw_fd(fd) })
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::FromRawHandle;
        // SAFETY: hk_media_protect_stdout_handle returns an owned HANDLE from DuplicateHandle, or null.
        let handle = unsafe { sys::hk_media_protect_stdout_handle() };
        // SAFETY: non-null handle is an exclusively owned OS handle from DuplicateHandle.
        (!handle.is_null()).then(|| unsafe { std::fs::File::from_raw_handle(handle) })
    }
}

/// FFMS2 builds sources from an index under one process-wide lock, as `frame_batch.cpp` does.
static SOURCE_OPEN: Mutex<()> = Mutex::new(());

fn open_lock() -> std::sync::MutexGuard<'static, ()> {
    SOURCE_OPEN
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// A callback's state while C runs it: the caller's closure and a panic caught inside it.
struct Relay<F> {
    each: F,
    panic: Option<Box<dyn Any + Send>>,
}

impl<F> Relay<F> {
    fn new(each: F) -> Self {
        Relay { each, panic: None }
    }

    /// 0 to go on, 1 to stop; a panic stops the operation and is resumed once C has returned.
    fn call(&mut self, call: impl FnOnce(&mut F) -> bool) -> i32 {
        if self.panic.is_some() {
            return 1;
        }
        match catch_unwind(AssertUnwindSafe(|| call(&mut self.each))) {
            Ok(true) => 0,
            Ok(false) => 1,
            Err(payload) => {
                self.panic = Some(payload);
                1
            }
        }
    }

    fn context(&mut self) -> *mut c_void {
        (self as *mut Self).cast()
    }

    fn finish(self) {
        if let Some(payload) = self.panic {
            resume_unwind(payload);
        }
    }
}

/// # Safety
/// `pointer` must point at `len` readable bytes for the returned lifetime, or `len` must be 0.
unsafe fn bytes<'a>(pointer: *const u8, len: usize) -> &'a [u8] {
    if len == 0 || pointer.is_null() {
        return &[];
    }
    // SAFETY: the caller guarantees `len` readable bytes at `pointer`.
    unsafe { std::slice::from_raw_parts(pointer, len) }
}

/// Reads a text that C copies into a caller buffer and whose whole length it returns, -1 for none.
fn copied_text(mut read: impl FnMut(&mut [u8]) -> i64) -> Option<Vec<u8>> {
    let mut buffer = vec![0; TEXT_GUESS];
    let len = usize::try_from(read(&mut buffer)).ok()?;
    if len > buffer.len() {
        buffer.resize(len, 0);
        let again = usize::try_from(read(&mut buffer)).ok()?;
        buffer.truncate(again.min(len));
    } else {
        buffer.truncate(len);
    }
    Some(buffer)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrackText {
    Name = 0,
    Language = 1,
    Codec = 2,
    SubtitleFormat = 3,
    SubtitleExtradata = 4,
}

pub struct AttachmentView<'a> {
    pub filename: Option<&'a [u8]>,
    pub mimetype: &'a [u8],
    pub data: &'a [u8],
}

/// An FFMS2 indexer on one file. Dropping an unspent one cancels it.
pub struct Indexer(NonNull<sys::Indexer>);

// SAFETY: an FFMS2 indexer has no thread affinity; Indexer isn't Sync, so one thread uses it at a time.
unsafe impl Send for Indexer {}

impl Indexer {
    pub fn open(path: &[u8]) -> Result<Indexer, MediaError> {
        init();
        let mut error = [0; ERROR_LEN];
        // SAFETY: path and error are valid for the call; C copies the path.
        let indexer = unsafe {
            sys::hk_media_indexer_open(path.as_ptr(), path.len(), error.as_mut_ptr(), ERROR_LEN)
        };
        NonNull::new(indexer)
            .map(Indexer)
            .ok_or_else(|| MediaError::from_buffer(&error))
    }

    pub fn track_count(&self) -> i32 {
        // SAFETY: self holds a live indexer.
        unsafe { sys::hk_media_indexer_track_count(self.0.as_ptr()) }
    }

    /// FFMS2's track type, or -1 for a track out of range.
    pub fn track_type(&self, track: i32) -> i32 {
        // SAFETY: self holds a live indexer; C checks the range.
        unsafe { sys::hk_media_indexer_track_type(self.0.as_ptr(), track) }
    }

    /// The text as FFMS2's bytes up to their NUL, or `None` when FFMS2 has none.
    pub fn text(&self, track: i32, which: TrackText) -> Option<Vec<u8>> {
        copied_text(|out| {
            // SAFETY: self holds a live indexer, and C writes at most out.len() bytes into out.
            unsafe {
                sys::hk_media_indexer_text(
                    self.0.as_ptr(),
                    track,
                    which as i32,
                    out.as_mut_ptr(),
                    out.len(),
                )
            }
        })
    }

    /// Indexes every audio track, or `Some(track)` alone; FFMS2 indexes no audio by default.
    pub fn index_audio(&mut self, track: Option<i32>) {
        let track = track.unwrap_or(sys::EVERY_AUDIO_TRACK);
        // SAFETY: self holds a live indexer; C checks the track.
        unsafe { sys::hk_media_indexer_index_audio(self.0.as_ptr(), track) }
    }

    /// Indexes the file. `progress` gets done and total bytes, and returns false to cancel.
    pub fn index<F: FnMut(i64, i64) -> bool>(
        self,
        ignore_errors: bool,
        progress: F,
    ) -> Result<Index, MediaError> {
        let spent = ManuallyDrop::new(self);
        let mut relay = Relay::new(progress);
        let mut error = [0; ERROR_LEN];
        // SAFETY: C consumes the indexer whatever happens, so it is never used again; relay lives for the call.
        let index = unsafe {
            sys::hk_media_indexer_index(
                spent.0.as_ptr(),
                u8::from(ignore_errors),
                Some(progress_relay::<F>),
                relay.context(),
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        let index = NonNull::new(index)
            .map(Index)
            .ok_or_else(|| MediaError::from_buffer(&error));
        relay.finish();
        index
    }

    /// Calls `each` with the track's attachment; false when the track has none.
    pub fn attachment<F: FnMut(&AttachmentView<'_>)>(&self, track: i32, each: F) -> bool {
        let mut relay = Relay::new(each);
        // SAFETY: self holds a live indexer; relay lives for the call.
        let missing = unsafe {
            sys::hk_media_indexer_attachment(
                self.0.as_ptr(),
                track,
                attachment_relay::<F>,
                relay.context(),
            )
        };
        relay.finish();
        missing == 0
    }
}

impl Drop for Indexer {
    fn drop(&mut self) {
        // SAFETY: an unspent indexer is live, and cancelling frees it.
        unsafe { sys::hk_media_indexer_cancel(self.0.as_ptr()) }
    }
}

unsafe extern "C" fn progress_relay<F: FnMut(i64, i64) -> bool>(
    context: *mut c_void,
    done: i64,
    total: i64,
) -> i32 {
    // SAFETY: context is the Relay<F> that Indexer::index passed for this call.
    let relay = unsafe { &mut *context.cast::<Relay<F>>() };
    relay.call(|each| each(done, total))
}

#[allow(clippy::too_many_arguments)]
unsafe extern "C" fn attachment_relay<F: FnMut(&AttachmentView<'_>)>(
    context: *mut c_void,
    filename: *const u8,
    filename_len: usize,
    has_filename: u8,
    mimetype: *const u8,
    mimetype_len: usize,
    data: *const u8,
    data_len: usize,
) -> i32 {
    // SAFETY: context is the Relay<F> that Indexer::attachment passed for this call.
    let relay = unsafe { &mut *context.cast::<Relay<F>>() };
    // SAFETY: C passes pointers to the attachment's bytes, valid until this callback returns.
    let view = unsafe {
        AttachmentView {
            filename: (has_filename != 0).then(|| bytes(filename, filename_len)),
            mimetype: bytes(mimetype, mimetype_len),
            data: bytes(data, data_len),
        }
    };
    relay.call(|each| {
        each(&view);
        true
    })
}

/// An FFMS2 index. Read-only once built, so decoder threads share it.
pub struct Index(NonNull<sys::Index>);

// SAFETY: FFMS2 only reads an index after indexing, and sources are made from it under SOURCE_OPEN.
unsafe impl Send for Index {}
// SAFETY: as for Send; every &self call only reads the index.
unsafe impl Sync for Index {}

impl Index {
    pub fn read(path: &[u8]) -> Result<Index, MediaError> {
        init();
        let mut error = [0; ERROR_LEN];
        // SAFETY: path and error are valid for the call; C copies the path.
        let index = unsafe {
            sys::hk_media_index_read(path.as_ptr(), path.len(), error.as_mut_ptr(), ERROR_LEN)
        };
        NonNull::new(index)
            .map(Index)
            .ok_or_else(|| MediaError::from_buffer(&error))
    }

    /// Ok when FFMS2 matches the index to `source` (by size and a hash of the file's ends).
    pub fn belongs_to(&self, source: &[u8]) -> Result<(), MediaError> {
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live index; source and error are valid for the call.
        let result = unsafe {
            sys::hk_media_index_belongs_to(
                self.0.as_ptr(),
                source.as_ptr(),
                source.len(),
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }

    pub fn write(&self, path: &[u8]) -> Result<(), MediaError> {
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live index; path and error are valid for the call.
        let result = unsafe {
            sys::hk_media_index_write(
                self.0.as_ptr(),
                path.as_ptr(),
                path.len(),
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if result == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }

    pub fn track_count(&self) -> i32 {
        // SAFETY: self holds a live index.
        unsafe { sys::hk_media_index_track_count(self.0.as_ptr()) }
    }

    pub fn track_type(&self, track: i32) -> i32 {
        // SAFETY: self holds a live index; C checks the range.
        unsafe { sys::hk_media_index_track_type(self.0.as_ptr(), track) }
    }

    pub fn first_track(&self, track_type: i32) -> Option<i32> {
        // SAFETY: self holds a live index.
        let track = unsafe { sys::hk_media_index_first_track(self.0.as_ptr(), track_type) };
        (track >= 0).then_some(track)
    }
}

impl Drop for Index {
    fn drop(&mut self) {
        // SAFETY: self holds a live index, freed once.
        unsafe { sys::hk_media_index_free(self.0.as_ptr()) }
    }
}

pub use sys::{AudioProperties, VideoProperties};

/// A decoded frame, valid until the next call on its source.
pub struct FrameView<'a> {
    /// The first plane: `stride * height` bytes.
    pub pixels: &'a [u8],
    pub stride: usize,
    pub width: i32,
    pub height: i32,
    pub encoded_width: i32,
    pub encoded_height: i32,
    pub encoded_pixel_format: i32,
    pub color_space: i32,
    pub color_range: i32,
    pub primaries: i32,
    pub transfer: i32,
}

/// One borrowed plane from FFMS2.
#[derive(Clone, Copy, Debug)]
pub struct PlaneSlice<'a> {
    pub bytes: &'a [u8],
    pub stride: usize,
    pub width: u32,
    pub height: u32,
}

/// Borrowed native planar frame view directly from FFMS2 without swscale conversion.
pub struct PlanarFrameView<'a> {
    pub planes: [Option<PlaneSlice<'a>>; 3],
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

/// An FFMS2 video source. Sources copy their track out of the index, so they don't borrow it.
pub struct VideoSource(NonNull<sys::Video>);

// SAFETY: an FFMS2 video source has no thread affinity; VideoSource isn't Sync, so one thread uses it at a time.
unsafe impl Send for VideoSource {}

impl VideoSource {
    pub fn open(
        path: &[u8],
        track: i32,
        index: &Index,
        threads: i32,
    ) -> Result<VideoSource, MediaError> {
        let mut error = [0; ERROR_LEN];
        let _open = open_lock();
        // SAFETY: path, index and error are valid for the call; SOURCE_OPEN serializes reads of the shared index.
        let video = unsafe {
            sys::hk_media_video_open(
                path.as_ptr(),
                path.len(),
                track,
                index.0.as_ptr(),
                threads,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        NonNull::new(video)
            .map(VideoSource)
            .ok_or_else(|| MediaError::from_buffer(&error))
    }

    pub fn properties(&self) -> VideoProperties {
        let mut out = VideoProperties::default();
        // SAFETY: self holds a live source, and out is a valid VideoProperties.
        unsafe { sys::hk_media_video_read_properties(self.0.as_ptr(), &mut out) };
        out
    }

    /// The frame's PTS and whether it is a keyframe, or `None` out of range.
    pub fn frame_info(&self, frame: i32) -> Option<(i64, bool)> {
        let (mut pts, mut keyframe) = (0, 0);
        // SAFETY: self holds a live source; C checks the range and writes both outputs.
        let missing = unsafe {
            sys::hk_media_video_frame_info(self.0.as_ptr(), frame, &mut pts, &mut keyframe)
        };
        (missing == 0).then_some((pts, keyframe != 0))
    }

    pub fn frame(&mut self, frame: i32) -> Result<FrameView<'_>, MediaError> {
        let mut out = sys::Frame::default();
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source; out and error are valid for the call.
        let failed = unsafe {
            sys::hk_media_video_frame(
                self.0.as_ptr(),
                frame,
                &mut out,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed != 0 {
            return Err(MediaError::from_buffer(&error));
        }
        let stride = usize::try_from(out.stride).unwrap_or(0);
        let height = usize::try_from(out.height).unwrap_or(0);
        // SAFETY: FFMS2's frame holds stride * height bytes in its first plane until the next call on this source,
        // which needs &mut self, so the view's borrow of self keeps it valid.
        let pixels = unsafe { bytes(out.data, stride.saturating_mul(height)) };
        Ok(FrameView {
            pixels,
            stride,
            width: out.width,
            height: out.height,
            encoded_width: out.encoded_width,
            encoded_height: out.encoded_height,
            encoded_pixel_format: out.encoded_pixel_format,
            color_space: out.color_space,
            color_range: out.color_range,
            primaries: out.primaries,
            transfer: out.transfer,
        })
    }

    /// Converts every later frame to BGRA at the given size, bicubic.
    pub fn output_bgra(&mut self, width: i32, height: i32) -> Result<(), MediaError> {
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source; error is valid for the call.
        let failed = unsafe {
            sys::hk_media_video_output_bgra(
                self.0.as_ptr(),
                width,
                height,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }

    /// Requests native planar YUV output (no swscale BGRA conversion) for subsequent frames.
    pub fn output_planar(&mut self, width: i32, height: i32) -> Result<(), MediaError> {
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source; error is valid for the call.
        let failed = unsafe {
            sys::hk_media_video_output_planar(
                self.0.as_ptr(),
                width,
                height,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }

    /// Resets FFMS2's output format override back to the stream's native encoded format.
    pub fn reset_output_format(&mut self) {
        // SAFETY: self holds a live source.
        unsafe { sys::hk_media_video_reset_output_format(self.0.as_ptr()) };
    }

    /// Decodes `frame` and borrows its raw planes directly from FFMS2 without swscale conversion.
    pub fn planar_frame(&mut self, frame: i32) -> Result<PlanarFrameView<'_>, MediaError> {
        let mut out = sys::PlanarFrameRaw::default();
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source; out and error are valid for the call.
        let failed = unsafe {
            sys::hk_media_video_planar_frame(
                self.0.as_ptr(),
                frame,
                &mut out,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed != 0 {
            return Err(MediaError::from_buffer(&error));
        }
        let h = usize::try_from(out.height).unwrap_or(0);
        let cw = usize::try_from(out.width)
            .unwrap_or(0)
            .div_ceil(1usize << out.chroma_shift_x.clamp(0, 4));
        let ch = h.div_ceil(1usize << out.chroma_shift_y.clamp(0, 4));
        let mut planes: [Option<PlaneSlice<'_>>; 3] = [None, None, None];
        for (i, slot) in planes.iter_mut().enumerate() {
            let ptr = out.data[i];
            let stride = usize::try_from(out.stride[i]).unwrap_or(0);
            if ptr.is_null() || stride == 0 {
                continue;
            }
            let (pw, ph) = if i == 0 {
                (u32::try_from(out.width).unwrap_or(0), h)
            } else {
                (cw as u32, ch)
            };
            // SAFETY: FFMS2 keeps every plane's `stride * ph` bytes valid until the next `&mut self` call.
            let slice = unsafe { bytes(ptr, stride.saturating_mul(ph)) };
            *slot = Some(PlaneSlice {
                bytes: slice,
                stride,
                width: pw,
                height: ph as u32,
            });
        }
        Ok(PlanarFrameView {
            planes,
            width: out.width,
            height: out.height,
            encoded_width: out.encoded_width,
            encoded_height: out.encoded_height,
            pixel_format: out.pixel_format,
            encoded_pixel_format: out.encoded_pixel_format,
            color_space: out.color_space,
            color_range: out.color_range,
            primaries: out.primaries,
            transfer: out.transfer,
            bit_depth: out.bit_depth,
            chroma_shift_x: out.chroma_shift_x,
            chroma_shift_y: out.chroma_shift_y,
            format_kind: out.format_kind,
        })
    }

    /// Reads later frames as this FFMS2 colour space and range, the pixel format kept.
    pub fn input_matrix(&mut self, color_space: i32, color_range: i32) -> Result<(), MediaError> {
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source; error is valid for the call.
        let failed = unsafe {
            sys::hk_media_video_input_matrix(
                self.0.as_ptr(),
                color_space,
                color_range,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }
}

impl Drop for VideoSource {
    fn drop(&mut self) {
        // SAFETY: self holds a live source, freed once.
        unsafe { sys::hk_media_video_free(self.0.as_ptr()) }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PixelFormat {
    pub name: Vec<u8>,
    pub rgb: bool,
    pub components: i32,
    pub chroma_shift_x: i32,
    pub chroma_shift_y: i32,
    pub bit_depth: i32,
}

/// FFmpeg's description of a pixel format number, or `None` for an unknown one.
pub fn pixel_format(format: i32) -> Option<PixelFormat> {
    let mut description = sys::PixelFormat::default();
    let name = copied_text(|out| {
        // SAFETY: description is valid, and C writes at most out.len() bytes into out.
        unsafe {
            sys::hk_media_pixel_format_describe(
                format,
                &mut description,
                out.as_mut_ptr(),
                out.len(),
            )
        }
    })?;
    (description.found != 0).then_some(PixelFormat {
        name,
        rgb: description.rgb != 0,
        components: description.components,
        chroma_shift_x: description.chroma_shift_x,
        chroma_shift_y: description.chroma_shift_y,
        bit_depth: description.bit_depth,
    })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delay {
    /// Sample 0 is the first decoded sample; its time is the origin.
    NoShift,
    /// Sample 0 is at the first video frame.
    FirstVideoTrack,
}

/// An FFMS2 audio source.
pub struct AudioSource {
    audio: NonNull<sys::Audio>,
    frame_bytes: usize,
}

// SAFETY: an FFMS2 audio source has no thread affinity; AudioSource isn't Sync, so one thread uses it at a time.
unsafe impl Send for AudioSource {}

impl AudioSource {
    pub fn open(
        path: &[u8],
        track: i32,
        index: &Index,
        delay: Delay,
    ) -> Result<AudioSource, MediaError> {
        let delay = match delay {
            Delay::NoShift => sys::DELAY_NO_SHIFT,
            Delay::FirstVideoTrack => sys::DELAY_FIRST_VIDEO_TRACK,
        };
        let mut error = [0; ERROR_LEN];
        let _open = open_lock();
        // SAFETY: path, index and error are valid for the call; SOURCE_OPEN serializes reads of the shared index.
        let audio = unsafe {
            sys::hk_media_audio_open(
                path.as_ptr(),
                path.len(),
                track,
                index.0.as_ptr(),
                delay,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        let audio = NonNull::new(audio).ok_or_else(|| MediaError::from_buffer(&error))?;
        let mut source = AudioSource {
            audio,
            frame_bytes: 0,
        };
        let properties = source.properties();
        source.frame_bytes =
            usize::try_from(properties.bits_per_sample / 8 * properties.channels).unwrap_or(0);
        Ok(source)
    }

    /// The source's properties; after `output_display` the channels and format stay the source's.
    pub fn properties(&self) -> AudioProperties {
        let mut out = AudioProperties::default();
        // SAFETY: self holds a live source, and out is a valid AudioProperties.
        unsafe { sys::hk_media_audio_read_properties(self.audio.as_ptr(), &mut out) };
        out
    }

    /// Bytes of one sample on every output channel.
    pub fn frame_bytes(&self) -> usize {
        self.frame_bytes
    }

    /// S16 output, stereo for more than one source channel, else mono. Returns the output channel layout.
    pub fn output_display(&mut self) -> Result<i64, MediaError> {
        let stereo = self.properties().channels > 1;
        let mut layout = 0;
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source; layout and error are valid for the call.
        let failed = unsafe {
            sys::hk_media_audio_output_display(
                self.audio.as_ptr(),
                &mut layout,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed != 0 {
            return Err(MediaError::from_buffer(&error));
        }
        self.frame_bytes = if stereo { 4 } else { 2 };
        Ok(layout)
    }

    /// Decodes `count` samples from `start` into the front of `out`.
    pub fn read(&mut self, out: &mut [u8], start: i64, count: i64) -> Result<(), MediaError> {
        let needed = usize::try_from(count)
            .ok()
            .and_then(|count| count.checked_mul(self.frame_bytes));
        if needed.is_none_or(|needed| needed > out.len()) {
            return Err(MediaError::mismatch(
                "the buffer is smaller than the samples asked for",
            ));
        }
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live source, and out holds count samples at the output format, checked above.
        let failed = unsafe {
            sys::hk_media_audio_read(
                self.audio.as_ptr(),
                out.as_mut_ptr(),
                start,
                count,
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        if failed == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }
}

impl Drop for AudioSource {
    fn drop(&mut self) {
        // SAFETY: self holds a live source, freed once.
        unsafe { sys::hk_media_audio_free(self.audio.as_ptr()) }
    }
}

/// A swresample context to interleaved float. One resampler continues across chunks, so they join without seams.
pub struct Resampler {
    swr: NonNull<sys::Resampler>,
    in_frame_bytes: usize,
    out_channels: usize,
}

// SAFETY: a swresample context has no thread affinity; Resampler isn't Sync, so one thread uses it at a time.
unsafe impl Send for Resampler {}

fn sample_bytes(ffms_format: i32) -> Option<usize> {
    match ffms_format {
        0 => Some(1),
        1 => Some(2),
        2 | 3 => Some(4),
        4 => Some(8),
        _ => None,
    }
}

impl Resampler {
    /// From the source's format to `out_channels` at `out_rate`; `None` when swresample can't convert.
    pub fn open(input: &AudioProperties, out_channels: i32, out_rate: i32) -> Option<Resampler> {
        let in_frame_bytes = sample_bytes(input.sample_format)?
            .checked_mul(usize::try_from(input.channels).ok()?)?;
        let out_count = usize::try_from(out_channels)
            .ok()
            .filter(|count| *count > 0)?;
        // SAFETY: plain integers; C returns a new context or null.
        let swr = unsafe {
            sys::hk_media_resampler_open(
                input.channel_layout,
                input.channels,
                input.sample_format,
                input.sample_rate,
                out_channels,
                out_rate,
            )
        };
        NonNull::new(swr).map(|swr| Resampler {
            swr,
            in_frame_bytes,
            out_channels: out_count,
        })
    }

    /// Converts whole input frames, or flushes for `None`, into whole output frames. Returns the frames written.
    pub fn convert(&mut self, out: &mut [f32], input: Option<&[u8]>) -> Result<usize, MediaError> {
        let out_frames = i32::try_from(out.len() / self.out_channels).unwrap_or(i32::MAX);
        let (pointer, in_frames) = match input {
            Some(input) if self.in_frame_bytes > 0 => (
                input.as_ptr(),
                i32::try_from(input.len() / self.in_frame_bytes).unwrap_or(i32::MAX),
            ),
            Some(_) => return Err(MediaError::mismatch("the input format has no sample size")),
            None => (std::ptr::null(), 0),
        };
        // SAFETY: out holds out_frames whole frames and input in_frames whole frames, both computed above.
        let written = unsafe {
            sys::hk_media_resampler_convert(
                self.swr.as_ptr(),
                out.as_mut_ptr(),
                out_frames,
                pointer,
                in_frames,
            )
        };
        usize::try_from(written).map_err(|_| MediaError::mismatch("resampling failed"))
    }
}

impl Drop for Resampler {
    fn drop(&mut self) {
        // SAFETY: self holds a live context, freed once.
        unsafe { sys::hk_media_resampler_free(self.swr.as_ptr()) }
    }
}

/// libavformat couldn't open the file, or it has no such stream.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CannotOpen;

/// Calls `each` with every chapter's start and end in microseconds and its title; false stops.
pub fn chapters<F: FnMut(i64, i64, &[u8]) -> bool>(path: &[u8], each: F) -> Result<(), CannotOpen> {
    init();
    let mut relay = Relay::new(each);
    // SAFETY: path is valid for the call; relay lives for it.
    let failed = unsafe {
        sys::hk_media_chapters(
            path.as_ptr(),
            path.len(),
            chapter_relay::<F>,
            relay.context(),
        )
    };
    relay.finish();
    if failed == 0 { Ok(()) } else { Err(CannotOpen) }
}

unsafe extern "C" fn chapter_relay<F: FnMut(i64, i64, &[u8]) -> bool>(
    context: *mut c_void,
    start_us: i64,
    end_us: i64,
    title: *const u8,
    title_len: usize,
) -> i32 {
    // SAFETY: context is the Relay<F> that chapters passed for this call.
    let relay = unsafe { &mut *context.cast::<Relay<F>>() };
    // SAFETY: C passes the title's bytes, valid until this callback returns.
    let title = unsafe { bytes(title, title_len) };
    relay.call(|each| each(start_us, end_us, title))
}

/// One subtitle packet: start and duration in milliseconds, the track's total (`i64::MIN` when unknown), and the
/// packet's bytes up to its first NUL.
pub struct SubtitlePacket<'a> {
    pub start_ms: i64,
    pub duration_ms: i64,
    pub total_ms: i64,
    pub line: &'a [u8],
}

/// Calls `each` with every packet of `track` from the file's start; false stops.
pub fn subtitles<F: FnMut(&SubtitlePacket<'_>) -> bool>(
    path: &[u8],
    track: i32,
    each: F,
) -> Result<(), CannotOpen> {
    init();
    let mut relay = Relay::new(each);
    // SAFETY: path is valid for the call; relay lives for it.
    let failed = unsafe {
        sys::hk_media_subtitles(
            path.as_ptr(),
            path.len(),
            track,
            subtitle_relay::<F>,
            relay.context(),
        )
    };
    relay.finish();
    if failed == 0 { Ok(()) } else { Err(CannotOpen) }
}

unsafe extern "C" fn subtitle_relay<F: FnMut(&SubtitlePacket<'_>) -> bool>(
    context: *mut c_void,
    start_ms: i64,
    duration_ms: i64,
    total_ms: i64,
    line: *const u8,
    line_len: usize,
) -> i32 {
    // SAFETY: context is the Relay<F> that subtitles passed for this call.
    let relay = unsafe { &mut *context.cast::<Relay<F>>() };
    // SAFETY: C passes the packet's bytes, valid until this callback returns.
    let line = unsafe { bytes(line, line_len) };
    let packet = SubtitlePacket {
        start_ms,
        duration_ms,
        total_ms,
        line,
    };
    relay.call(|each| each(&packet))
}
