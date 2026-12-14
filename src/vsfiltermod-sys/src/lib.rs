//! Loads the altqx VSFilterMod CSRI library at run time and wraps its Hikari extensions
//! (`vsfm_hikari_abi`, `vsfm_render_native`, `vsfm_add_memory_font`).

use libloading::Library;
use std::ffi::{c_int, c_uint, c_void};
use std::fmt;
use std::path::{Path, PathBuf};
use std::ptr::NonNull;
use std::sync::Arc;

#[cfg(windows)]
pub const LIBRARY_FILENAME: &str = "vsfiltermod.dll";
#[cfg(target_os = "macos")]
pub const LIBRARY_FILENAME: &str = "vsfiltermod.dylib";
#[cfg(not(any(windows, target_os = "macos")))]
pub const LIBRARY_FILENAME: &str = "vsfiltermod.so";

pub const HIKARI_ABI: c_int = 1;

const CSRI_F_BGRA: c_int = 2;

#[repr(C)]
struct CsriFmt {
    pixfmt: c_int,
    width: c_uint,
    height: c_uint,
}

type RendererDefaultFn = unsafe extern "C" fn() -> *mut c_void;
type OpenMemFn =
    unsafe extern "C" fn(*mut c_void, *const c_void, usize, *mut c_void) -> *mut c_void;
type RequestFmtFn = unsafe extern "C" fn(*mut c_void, *const CsriFmt) -> c_int;
type CloseFn = unsafe extern "C" fn(*mut c_void);
type HikariAbiFn = unsafe extern "C" fn() -> c_int;
type RenderNativeFn = unsafe extern "C" fn(*mut c_void, *mut u8, isize, i64, *mut c_int) -> c_int;
type AddMemoryFontFn = unsafe extern "C" fn(*const c_void, usize) -> c_int;

#[derive(Debug)]
pub enum LoadError {
    Open {
        path: PathBuf,
        source: libloading::Error,
    },
    MissingSymbol {
        path: PathBuf,
        symbol: &'static str,
    },
    AbiTooOld {
        path: PathBuf,
        found: i32,
    },
    NoRenderer {
        path: PathBuf,
    },
}

impl fmt::Display for LoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Open { path, source } => write!(f, "cannot load {}: {source}", path.display()),
            Self::MissingSymbol { path, symbol } => {
                write!(f, "{} has no {symbol}", path.display())
            }
            Self::AbiTooOld { path, found } => write!(
                f,
                "{} has Hikari ABI {found}, {HIKARI_ABI} is needed",
                path.display()
            ),
            Self::NoRenderer { path } => write!(f, "{} has no CSRI renderer", path.display()),
        }
    }
}

impl std::error::Error for LoadError {}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OpenError {
    EmptyScript,
    Rejected,
    FormatRefused,
    InvalidSize,
}

impl fmt::Display for OpenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::EmptyScript => "the script is empty",
            Self::Rejected => "VSFilterMod could not parse the script",
            Self::FormatRefused => "VSFilterMod refused the frame size",
            Self::InvalidSize => "the frame size is out of range",
        })
    }
}

impl std::error::Error for OpenError {}

/// Rectangle in frame pixels, `right` and `bottom` exclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NativeRect {
    pub left: u32,
    pub top: u32,
    pub right: u32,
    pub bottom: u32,
}

pub struct VsFilterMod {
    renderer: NonNull<c_void>,
    open_mem: OpenMemFn,
    request_fmt: RequestFmtFn,
    close: CloseFn,
    render_native: RenderNativeFn,
    add_memory_font: AddMemoryFontFn,
    _library: Library,
}

// SAFETY: the function pointers and the renderer handle are immutable and stay valid while `_library` is loaded; the library locks per instance and around its font registry.
unsafe impl Send for VsFilterMod {}
// SAFETY: see `Send`; `&self` methods only call the library's thread-safe entry points.
unsafe impl Sync for VsFilterMod {}

fn symbol<T: Copy>(library: &Library, path: &Path, name: &'static str) -> Result<T, LoadError> {
    let mut nul_terminated = Vec::with_capacity(name.len() + 1);
    nul_terminated.extend_from_slice(name.as_bytes());
    nul_terminated.push(0);
    // SAFETY: `T` is the C signature the fork exports under `name`; the copied pointer is only used while the library stays loaded.
    unsafe { library.get::<T>(&nul_terminated) }
        .map(|s| *s)
        .map_err(|_| LoadError::MissingSymbol {
            path: path.to_owned(),
            symbol: name,
        })
}

impl VsFilterMod {
    pub fn load(path: &Path) -> Result<Arc<Self>, LoadError> {
        // SAFETY: loading runs the fork's static initialisers, which only set up its own globals.
        let library = unsafe { Library::new(path) }.map_err(|source| LoadError::Open {
            path: path.to_owned(),
            source,
        })?;
        let abi: HikariAbiFn = symbol(&library, path, "vsfm_hikari_abi")?;
        // SAFETY: `vsfm_hikari_abi` takes no arguments and returns a constant.
        let found = unsafe { abi() };
        if found < HIKARI_ABI {
            return Err(LoadError::AbiTooOld {
                path: path.to_owned(),
                found,
            });
        }
        let renderer_default: RendererDefaultFn = symbol(&library, path, "csri_renderer_default")?;
        // SAFETY: `csri_renderer_default` takes no arguments and returns a static handle.
        let renderer =
            NonNull::new(unsafe { renderer_default() }).ok_or_else(|| LoadError::NoRenderer {
                path: path.to_owned(),
            })?;
        Ok(Arc::new(Self {
            renderer,
            open_mem: symbol(&library, path, "csri_open_mem")?,
            request_fmt: symbol(&library, path, "csri_request_fmt")?,
            close: symbol(&library, path, "csri_close")?,
            render_native: symbol(&library, path, "vsfm_render_native")?,
            add_memory_font: symbol(&library, path, "vsfm_add_memory_font")?,
            _library: library,
        }))
    }

    /// Registers a font for every instance in the process; the same bytes again are ignored.
    pub fn add_memory_font(&self, bytes: &[u8]) -> bool {
        if bytes.is_empty() {
            return false;
        }
        // SAFETY: the fork copies `bytes.len()` bytes from a live slice before returning.
        unsafe { (self.add_memory_font)(bytes.as_ptr().cast(), bytes.len()) == 1 }
    }

    pub fn open(
        self: &Arc<Self>,
        script: &[u8],
        width: u32,
        height: u32,
    ) -> Result<Instance, OpenError> {
        if script.is_empty() {
            return Err(OpenError::EmptyScript);
        }
        if width == 0 || height == 0 || width > i32::MAX as u32 / 4 || height > i32::MAX as u32 {
            return Err(OpenError::InvalidSize);
        }
        // SAFETY: the fork parses `script.len()` bytes from a live slice and keeps no pointer into it.
        let raw = unsafe {
            (self.open_mem)(
                self.renderer.as_ptr(),
                script.as_ptr().cast(),
                script.len(),
                std::ptr::null_mut(),
            )
        };
        let handle = NonNull::new(raw).ok_or(OpenError::Rejected)?;
        let instance = Instance {
            library: Arc::clone(self),
            handle,
            width,
            height,
        };
        let fmt = CsriFmt {
            pixfmt: CSRI_F_BGRA,
            width,
            height,
        };
        // SAFETY: `handle` is a live instance and `fmt` outlives the call.
        if unsafe { (self.request_fmt)(handle.as_ptr(), &fmt) } != 0 {
            return Err(OpenError::FormatRefused);
        }
        Ok(instance)
    }
}

/// One parsed script at one frame size.
pub struct Instance {
    library: Arc<VsFilterMod>,
    handle: NonNull<c_void>,
    width: u32,
    height: u32,
}

// SAFETY: the instance is used through `&mut self` only, and the fork guards each instance with its own lock.
unsafe impl Send for Instance {}

impl Instance {
    pub fn width(&self) -> u32 {
        self.width
    }

    pub fn height(&self) -> u32 {
        self.height
    }

    /// Draws onto VSFilter's native surface: premultiplied B, G, R, then how much of what lies
    /// below shows through (255: nothing drawn). The caller keeps every pixel outside the last
    /// returned rectangle at `[0, 0, 0, 255]`. Returns the drawn rectangle, `None` when nothing
    /// was drawn or the surface is too small for the instance's frame size.
    pub fn render_native(
        &mut self,
        surface: &mut [u8],
        stride: usize,
        time_ms: i64,
    ) -> Option<NativeRect> {
        let row = self.width as usize * 4;
        let needed = stride
            .checked_mul(self.height as usize - 1)?
            .checked_add(row)?;
        if stride < row || surface.len() < needed || stride > isize::MAX as usize {
            return None;
        }
        let mut bbox: [c_int; 4] = [0; 4];
        // SAFETY: `surface` holds `height` rows of `stride` bytes with `width * 4` writable bytes each, and `bbox` has room for four ints.
        let status = unsafe {
            (self.library.render_native)(
                self.handle.as_ptr(),
                surface.as_mut_ptr(),
                stride as isize,
                time_ms,
                bbox.as_mut_ptr(),
            )
        };
        let [left, top, right, bottom] = bbox.map(|v| v.max(0) as u32);
        let (right, bottom) = (right.min(self.width), bottom.min(self.height));
        (status == 0 && left < right && top < bottom).then_some(NativeRect {
            left,
            top,
            right,
            bottom,
        })
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        // SAFETY: `handle` came from `csri_open_mem` and is closed exactly once.
        unsafe { (self.library.close)(self.handle.as_ptr()) }
    }
}
