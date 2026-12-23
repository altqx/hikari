use std::ffi::c_void;
use std::fmt;
use std::mem::{align_of, size_of};
use std::slice;

/// Four-byte magic `"HKWV"` guarding the add-on ABI entry table.
pub const HIKARI_WEBVIEW_ABI_MAGIC: u32 = 0x484B_5756;

/// Current C ABI version checked before any function pointer is invoked.
pub const HIKARI_WEBVIEW_ABI_VERSION: u32 = 3;

/// Exported C symbol name looked up in `libhikari_webview.so`.
pub const HIKARI_WEBVIEW_ABI_SYMBOL: &[u8] = b"hikari_webview_abi_v1\0";

/// Default file name of the optional Linux web view add-on placed beside `hikarisub`.
pub const ADDON_LIBRARY_FILENAME: &str = "libhikari_webview.so";

/// Borrowed byte slice passed across the C ABI boundary without transferring ownership.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HikariSlice {
    pub ptr: *const u8,
    pub len: usize,
}

impl HikariSlice {
    pub const fn empty() -> Self {
        Self {
            ptr: std::ptr::null(),
            len: 0,
        }
    }

    pub const fn from_bytes(bytes: &[u8]) -> Self {
        Self {
            ptr: bytes.as_ptr(),
            len: bytes.len(),
        }
    }

    pub const fn from_str(text: &str) -> Self {
        Self::from_bytes(text.as_bytes())
    }

    /// Reconstructs a borrowed byte slice; returns `None` when `len > 0` with a null pointer.
    ///
    /// # Safety
    /// When `len > 0`, `ptr` must point to `len` readable bytes valid for lifetime `'a`.
    pub unsafe fn as_bytes<'a>(self) -> Option<&'a [u8]> {
        if self.len == 0 {
            return Some(&[]);
        }
        if self.ptr.is_null() {
            return None;
        }
        // SAFETY: Caller guarantees `self.ptr` is valid for `self.len` bytes for `'a`.
        Some(unsafe { slice::from_raw_parts(self.ptr, self.len) })
    }
}

/// Logical panel rectangle passed across the C ABI.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HikariRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

/// Narrow configuration passed to `create_child`.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct HikariCreateConfigV1 {
    pub parent_xid: u64,
    pub plugin_id: HikariSlice,
    pub plugin_root: HikariSlice,
    pub init_script: HikariSlice,
    pub initial_url: HikariSlice,
    pub initial_bounds: HikariRect,
    pub https_scheme: u8,
    pub _reserved: [u8; 7],
    pub data_folder: HikariSlice,
}

/// A page's request for the host's text menu. `at_x` and `at_y` are parts of the page's width and height.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HikariTextMenu {
    pub at_x: f32,
    pub at_y: f32,
    pub can_undo: u8,
    pub can_redo: u8,
    pub can_copy: u8,
    pub can_paste: u8,
}

/// Host-owned error callback sink; the add-on borrows bytes during the call so no cross-allocator free occurs.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariErrSink {
    pub ctx: *mut c_void,
    pub write: Option<extern "C" fn(ctx: *mut c_void, ptr: *const u8, len: usize)>,
}

/// Host-owned callback table for a live child web view.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariCallbacksV1 {
    pub ctx: *mut c_void,
    pub on_ipc: Option<extern "C" fn(ctx: *mut c_void, ptr: *const u8, len: usize)>,
    pub on_blocked_navigation: Option<extern "C" fn(ctx: *mut c_void, ptr: *const u8, len: usize)>,
    pub on_blocked_popup: Option<extern "C" fn(ctx: *mut c_void, ptr: *const u8, len: usize)>,
    pub drop_ctx: Option<extern "C" fn(ctx: *mut c_void)>,
    pub on_text_menu: Option<extern "C" fn(ctx: *mut c_void, menu: HikariTextMenu)>,
}

/// Host-owned async snapshot completion sink paired with a guaranteed `drop_ctx` cleanup callback.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariSnapshotSink {
    pub ctx: *mut c_void,
    pub on_done: Option<
        extern "C" fn(
            ctx: *mut c_void,
            has_snapshot: u8,
            width: u32,
            height: u32,
            bgra_ptr: *const u8,
            bgra_len: usize,
            elapsed_us: u64,
        ),
    >,
    pub drop_ctx: Option<extern "C" fn(ctx: *mut c_void)>,
}

pub type AbiEntryFn = unsafe extern "C" fn() -> *const HikariWebViewAbiV1;
pub type CreateChildFn = unsafe extern "C" fn(
    config: *const HikariCreateConfigV1,
    callbacks: *const HikariCallbacksV1,
    err: HikariErrSink,
) -> *mut c_void;
pub type DestroyChildFn = unsafe extern "C" fn(handle: *mut c_void);
pub type SetBoundsFn =
    unsafe extern "C" fn(handle: *mut c_void, rect: HikariRect, err: HikariErrSink) -> u8;
pub type SetVisibleFn =
    unsafe extern "C" fn(handle: *mut c_void, visible: u8, err: HikariErrSink) -> u8;
pub type ParkOffscreenFn =
    unsafe extern "C" fn(handle: *mut c_void, rect: HikariRect, err: HikariErrSink) -> u8;
pub type CutOutFn = unsafe extern "C" fn(
    handle: *mut c_void,
    places: *const HikariRect,
    len: usize,
    err: HikariErrSink,
) -> u8;
pub type SetScaleFn =
    unsafe extern "C" fn(handle: *mut c_void, scale: f32, err: HikariErrSink) -> u8;
/// `chosen` is 0 for a closed menu, else the place of the command in `PageTextCommand::ALL`, from 1.
pub type FinishTextMenuFn =
    unsafe extern "C" fn(handle: *mut c_void, chosen: u32, err: HikariErrSink) -> u8;
pub type StringOpFn =
    unsafe extern "C" fn(handle: *mut c_void, text: HikariSlice, err: HikariErrSink) -> u8;
pub type UnitOpFn = unsafe extern "C" fn(handle: *mut c_void, err: HikariErrSink) -> u8;
pub type CaptureSnapshotFn =
    unsafe extern "C" fn(handle: *mut c_void, scale_factor: f32, sink: HikariSnapshotSink);
pub type CloseFn = unsafe extern "C" fn(handle: *mut c_void);
pub type PumpEventsFn = unsafe extern "C" fn();

/// Single versioned C entry table exported by `libhikari_webview.so`.
#[repr(C)]
#[derive(Clone, Copy)]
pub struct HikariWebViewAbiV1 {
    pub magic: u32,
    pub abi_version: u32,
    pub struct_size: u32,
    pub uses_https_scheme: u8,
    pub _reserved: [u8; 3],
    pub backend_name: HikariSlice,
    pub create_child: Option<CreateChildFn>,
    pub destroy_child: Option<DestroyChildFn>,
    pub set_bounds: Option<SetBoundsFn>,
    pub set_visible: Option<SetVisibleFn>,
    pub park_offscreen: Option<ParkOffscreenFn>,
    pub evaluate_script: Option<StringOpFn>,
    pub load_url: Option<StringOpFn>,
    pub focus: Option<UnitOpFn>,
    pub focus_parent: Option<UnitOpFn>,
    pub capture_snapshot: Option<CaptureSnapshotFn>,
    pub close: Option<CloseFn>,
    pub pump_events: Option<PumpEventsFn>,
    pub cut_out: Option<CutOutFn>,
    pub set_scale: Option<SetScaleFn>,
    pub finish_text_menu: Option<FinishTextMenuFn>,
}

// SAFETY: `HikariWebViewAbiV1` contains only immutable POD metadata and static function pointers.
unsafe impl Sync for HikariWebViewAbiV1 {}
// SAFETY: `HikariWebViewAbiV1` contains only immutable POD metadata and static function pointers.
unsafe impl Send for HikariWebViewAbiV1 {}

/// Typed load and ABI validation errors returned when the optional add-on cannot be activated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AddonLoadError {
    RelativePath,
    ExecutablePathUnavailable(String),
    LibraryOpenFailed(String),
    MissingEntrySymbol(String),
    NullAbiTable,
    MisalignedAbiTable,
    BadMagic { found: u32 },
    UnsupportedAbiVersion { expected: u32, found: u32 },
    StructTooSmall { expected: u32, found: u32 },
    InvalidBackendName,
    MissingFunction(&'static str),
}

impl fmt::Display for AddonLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::RelativePath => write!(f, "add-on library path must be absolute"),
            Self::ExecutablePathUnavailable(err) => {
                write!(f, "could not resolve executable directory: {err}")
            }
            Self::LibraryOpenFailed(err) => write!(f, "failed to load web view add-on: {err}"),
            Self::MissingEntrySymbol(err) => {
                write!(f, "web view add-on lacks entry symbol: {err}")
            }
            Self::NullAbiTable => write!(f, "web view add-on returned a null ABI table"),
            Self::MisalignedAbiTable => {
                write!(f, "web view add-on returned a misaligned ABI table")
            }
            Self::BadMagic { found } => write!(
                f,
                "web view add-on ABI magic mismatch: expected {HIKARI_WEBVIEW_ABI_MAGIC:#010x}, got {found:#010x}"
            ),
            Self::UnsupportedAbiVersion { expected, found } => write!(
                f,
                "web view add-on ABI version mismatch: expected {expected}, got {found}"
            ),
            Self::StructTooSmall { expected, found } => write!(
                f,
                "web view add-on ABI struct too small: expected at least {expected} bytes, got {found}"
            ),
            Self::InvalidBackendName => {
                write!(f, "web view add-on reported an invalid backend name")
            }
            Self::MissingFunction(name) => {
                write!(
                    f,
                    "web view add-on ABI table is missing required function `{name}`"
                )
            }
        }
    }
}

impl std::error::Error for AddonLoadError {}

/// Verified non-null function table constructed before any call crosses into the add-on.
#[derive(Clone)]
pub(crate) struct ValidatedVTable {
    pub(crate) addon_name: String,
    pub(crate) uses_https_scheme: bool,
    pub(crate) create_child: CreateChildFn,
    pub(crate) destroy_child: DestroyChildFn,
    pub(crate) set_bounds: SetBoundsFn,
    pub(crate) set_visible: SetVisibleFn,
    pub(crate) park_offscreen: ParkOffscreenFn,
    pub(crate) evaluate_script: StringOpFn,
    pub(crate) load_url: StringOpFn,
    pub(crate) focus: UnitOpFn,
    pub(crate) focus_parent: UnitOpFn,
    pub(crate) capture_snapshot: CaptureSnapshotFn,
    pub(crate) close: CloseFn,
    pub(crate) pump_events: PumpEventsFn,
    pub(crate) cut_out: CutOutFn,
    pub(crate) set_scale: SetScaleFn,
    pub(crate) finish_text_menu: FinishTextMenuFn,
}

/// Validates a raw ABI table pointer before any function pointer in the table may be called.
///
/// # Safety
/// If `ptr` is non-null and aligned, it must point to at least the header fields (`magic`, `abi_version`,
/// `struct_size`), and if `struct_size >= size_of::<HikariWebViewAbiV1>()`, to a readable `HikariWebViewAbiV1`
/// whose `backend_name` slice remains readable during this call.
pub(crate) unsafe fn validate_abi_v1(
    ptr: *const HikariWebViewAbiV1,
) -> Result<ValidatedVTable, AddonLoadError> {
    if ptr.is_null() {
        return Err(AddonLoadError::NullAbiTable);
    }
    if !(ptr as usize).is_multiple_of(align_of::<HikariWebViewAbiV1>()) {
        return Err(AddonLoadError::MisalignedAbiTable);
    }
    let header_ptr = ptr.cast::<u32>();
    // SAFETY: Caller guarantees the 3-word header is readable when `ptr` is non-null and aligned.
    let magic = unsafe { *header_ptr };
    if magic != HIKARI_WEBVIEW_ABI_MAGIC {
        return Err(AddonLoadError::BadMagic { found: magic });
    }
    // SAFETY: Second `u32` word of the `#[repr(C)]` header is readable.
    let abi_version = unsafe { *header_ptr.add(1) };
    if abi_version != HIKARI_WEBVIEW_ABI_VERSION {
        return Err(AddonLoadError::UnsupportedAbiVersion {
            expected: HIKARI_WEBVIEW_ABI_VERSION,
            found: abi_version,
        });
    }
    // SAFETY: Third `u32` word of the `#[repr(C)]` header is readable.
    let struct_size = unsafe { *header_ptr.add(2) };
    let expected = size_of::<HikariWebViewAbiV1>() as u32;
    if struct_size < expected {
        return Err(AddonLoadError::StructTooSmall {
            expected,
            found: struct_size,
        });
    }
    // SAFETY: `struct_size >= size_of::<HikariWebViewAbiV1>()` is verified above and `ptr` is aligned.
    let raw = unsafe { *ptr };
    // SAFETY: Caller guarantees `raw.backend_name` points to readable bytes during validation.
    let name_bytes =
        unsafe { raw.backend_name.as_bytes() }.ok_or(AddonLoadError::InvalidBackendName)?;
    let addon_name = std::str::from_utf8(name_bytes)
        .map_err(|_| AddonLoadError::InvalidBackendName)?
        .trim()
        .to_owned();
    if addon_name.is_empty() {
        return Err(AddonLoadError::InvalidBackendName);
    }

    Ok(ValidatedVTable {
        addon_name,
        uses_https_scheme: raw.uses_https_scheme != 0,
        create_child: raw
            .create_child
            .ok_or(AddonLoadError::MissingFunction("create_child"))?,
        destroy_child: raw
            .destroy_child
            .ok_or(AddonLoadError::MissingFunction("destroy_child"))?,
        set_bounds: raw
            .set_bounds
            .ok_or(AddonLoadError::MissingFunction("set_bounds"))?,
        set_visible: raw
            .set_visible
            .ok_or(AddonLoadError::MissingFunction("set_visible"))?,
        park_offscreen: raw
            .park_offscreen
            .ok_or(AddonLoadError::MissingFunction("park_offscreen"))?,
        evaluate_script: raw
            .evaluate_script
            .ok_or(AddonLoadError::MissingFunction("evaluate_script"))?,
        load_url: raw
            .load_url
            .ok_or(AddonLoadError::MissingFunction("load_url"))?,
        focus: raw.focus.ok_or(AddonLoadError::MissingFunction("focus"))?,
        focus_parent: raw
            .focus_parent
            .ok_or(AddonLoadError::MissingFunction("focus_parent"))?,
        capture_snapshot: raw
            .capture_snapshot
            .ok_or(AddonLoadError::MissingFunction("capture_snapshot"))?,
        close: raw.close.ok_or(AddonLoadError::MissingFunction("close"))?,
        pump_events: raw
            .pump_events
            .ok_or(AddonLoadError::MissingFunction("pump_events"))?,
        cut_out: raw
            .cut_out
            .ok_or(AddonLoadError::MissingFunction("cut_out"))?,
        set_scale: raw
            .set_scale
            .ok_or(AddonLoadError::MissingFunction("set_scale"))?,
        finish_text_menu: raw
            .finish_text_menu
            .ok_or(AddonLoadError::MissingFunction("finish_text_menu"))?,
    })
}
