use crate::media::{ERROR_LEN, MediaError};
use std::ffi::c_char;
use std::io::Write as _;
use std::path::PathBuf;
use std::ptr::NonNull;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Device {
    Software,
    Nvdec,
    Vaapi(PathBuf),
    D3d11va,
}

impl Device {
    fn kind(&self) -> i32 {
        match self {
            Device::Software => 0,
            Device::Nvdec => 1,
            Device::Vaapi(_) => 2,
            Device::D3d11va => 3,
        }
    }
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Picture {
    pub pts: i64,
    pub width: i32,
    pub height: i32,
    pub format_kind: i32,
    reserved: i32,
}

impl Picture {
    pub const NV12: i32 = crate::sys::PIX_NV12;

    pub const fn new(pts: i64, width: i32, height: i32, format_kind: i32) -> Self {
        Self {
            pts,
            width,
            height,
            format_kind,
            reserved: 0,
        }
    }
}

#[repr(C)]
struct Plane {
    data: *mut u8,
    len: usize,
    stride: i64,
}

const _: () = {
    use std::mem::{offset_of, size_of};
    assert!(size_of::<Picture>() == 24);
    assert!(offset_of!(Picture, format_kind) == 16);
    assert!(size_of::<Plane>() == 24);
    assert!(offset_of!(Plane, stride) == 16);
};

unsafe extern "C" {
    fn _exit(status: std::ffi::c_int) -> !;

    fn hk_playback_open(
        path: *const u8,
        path_len: usize,
        stream: i32,
        device: i32,
        node: *const u8,
        node_len: usize,
        error: *mut c_char,
        error_len: usize,
    ) -> *mut std::ffi::c_void;
    fn hk_playback_close(playback: *mut std::ffi::c_void);
    fn hk_playback_seek(
        playback: *mut std::ffi::c_void,
        pts: i64,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    fn hk_playback_next(
        playback: *mut std::ffi::c_void,
        out: *mut Picture,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
    fn hk_playback_copy(
        playback: *mut std::ffi::c_void,
        planes: *const Plane,
        error: *mut c_char,
        error_len: usize,
    ) -> i32;
}

pub(crate) static DRIVER_USED: AtomicBool = AtomicBool::new(false);

/// One track of a file, decoded in order.
pub struct Stream(NonNull<std::ffi::c_void>);

// SAFETY: FFmpeg's contexts have no thread affinity; &mut self keeps calls from overlapping.
unsafe impl Send for Stream {}

impl Stream {
    pub fn open(path: &[u8], track: i32, device: &Device) -> Result<Self, MediaError> {
        let node = match device {
            Device::Vaapi(node) => node.as_os_str().as_encoded_bytes(),
            _ => &[],
        };
        let mut error = [0; ERROR_LEN];
        DRIVER_USED.store(true, Ordering::Relaxed);
        // SAFETY: both byte ranges and the error buffer are valid for the call.
        let raw = unsafe {
            hk_playback_open(
                path.as_ptr(),
                path.len(),
                track,
                device.kind(),
                node.as_ptr(),
                node.len(),
                error.as_mut_ptr(),
                ERROR_LEN,
            )
        };
        NonNull::new(raw)
            .map(Self)
            .ok_or_else(|| MediaError::from_buffer(&error))
    }

    pub fn seek(&mut self, pts: i64) -> Result<(), MediaError> {
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live stream; error is valid for the call.
        let failed =
            unsafe { hk_playback_seek(self.0.as_ptr(), pts, error.as_mut_ptr(), ERROR_LEN) };
        if failed == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }

    pub fn next_picture(&mut self) -> Result<Option<Picture>, MediaError> {
        let mut out = Picture::default();
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live stream; out and error are valid for the call.
        match unsafe { hk_playback_next(self.0.as_ptr(), &mut out, error.as_mut_ptr(), ERROR_LEN) }
        {
            1 => Ok(Some(out)),
            0 => Ok(None),
            _ => Err(MediaError::from_buffer(&error)),
        }
    }

    /// Copies the last picture of [`Self::next_picture`] into `planes`, each with its stride.
    pub fn copy_picture(&mut self, planes: &mut [(&mut [u8], usize)]) -> Result<(), MediaError> {
        let mut raw = [const {
            Plane {
                data: std::ptr::null_mut(),
                len: 0,
                stride: 0,
            }
        }; 3];
        for (slot, (bytes, stride)) in raw.iter_mut().zip(planes) {
            *slot = Plane {
                data: bytes.as_mut_ptr(),
                len: bytes.len(),
                stride: *stride as i64,
            };
        }
        let mut error = [0; ERROR_LEN];
        // SAFETY: self holds a live stream; C checks each plane's length and stride before writing into it.
        let failed = unsafe {
            hk_playback_copy(self.0.as_ptr(), raw.as_ptr(), error.as_mut_ptr(), ERROR_LEN)
        };
        if failed == 0 {
            Ok(())
        } else {
            Err(MediaError::from_buffer(&error))
        }
    }
}

impl Drop for Stream {
    fn drop(&mut self) {
        // SAFETY: self holds a live stream, closed once.
        unsafe { hk_playback_close(self.0.as_ptr()) }
    }
}

pub(crate) fn exit_at_once(status: i32) -> ! {
    let _ = std::io::stdout().flush();
    // SAFETY: `_exit` only takes the status and does not return.
    unsafe { _exit(status) }
}
