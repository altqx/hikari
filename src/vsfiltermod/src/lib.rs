//! VSFilterMod subtitle renderer for HikariSub, loaded at run time from the altqx fork's CSRI
//! library and driven through [`hikari_seams::SubtitleRenderer`].

#![forbid(unsafe_code)]

use hikari_seams::{
    FontDiagnostic, ServiceError, SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderCost,
    SubtitleRenderStatus, SubtitleRenderer, SubtitleRendererFactory, SubtitleSurface,
};
use hikari_vsfiltermod_sys::{Instance, NativeRect, VsFilterMod};
pub use hikari_vsfiltermod_sys::{LIBRARY_FILENAME, LoadError};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

pub const PROVIDER: &str = "vsfiltermod_textsub";
pub const LIBRARY_ENV: &str = "HIKARI_VSFILTERMOD";

const UTF8_BOM: &[u8] = b"\xEF\xBB\xBF";
const NATIVE_CLEAR: [u8; 4] = [0, 0, 0, 255];

pub const CSRI_DIR: &str = "Csri";

/// `HIKARI_VSFILTERMOD` when set, then `<exe dir>/Csri/` (the installed layout), then `<exe dir>`.
pub fn library_candidates() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(path) = std::env::var_os(LIBRARY_ENV).filter(|p| !p.is_empty()) {
        out.push(PathBuf::from(path));
    }
    if let Some(dir) = std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
    {
        out.push(dir.join(CSRI_DIR).join(LIBRARY_FILENAME));
        out.push(dir.join(LIBRARY_FILENAME));
    }
    out
}

#[derive(Clone)]
pub struct VsFilterModRendererFactory {
    library: Arc<VsFilterMod>,
}

impl VsFilterModRendererFactory {
    pub fn load(path: &Path) -> Result<Self, LoadError> {
        VsFilterMod::load(path).map(|library| Self { library })
    }

    /// Loads the first of [`library_candidates`] that loads; `None` when none of them exists.
    pub fn discover() -> Option<Result<Self, LoadError>> {
        let mut last = None;
        for path in library_candidates().into_iter().filter(|p| p.is_file()) {
            match Self::load(&path) {
                Ok(factory) => return Some(Ok(factory)),
                Err(err) => last = Some(Err(err)),
            }
        }
        last
    }

    pub fn renderer(&self) -> VsFilterModRenderer {
        VsFilterModRenderer::new(Arc::clone(&self.library))
    }
}

impl SubtitleRendererFactory for VsFilterModRendererFactory {
    fn create(&self) -> Result<Box<dyn SubtitleRenderer>, ServiceError> {
        Ok(Box::new(self.renderer()))
    }
}

pub struct VsFilterModRenderer {
    library: Arc<VsFilterMod>,
    config: SubtitleRenderConfig,
    script: Vec<u8>,
    instance: Option<Instance>,
    reopen: bool,
    native: Vec<u8>,
}

impl VsFilterModRenderer {
    fn new(library: Arc<VsFilterMod>) -> Self {
        Self {
            library,
            config: SubtitleRenderConfig::default(),
            script: Vec::new(),
            instance: None,
            reopen: false,
            native: Vec::new(),
        }
    }

    fn frame_size(&self, surface: &SubtitleSurface<'_>) -> (u32, u32) {
        let pick = |configured: u32, fallback: u32| {
            if configured > 0 { configured } else { fallback }
        };
        (
            pick(self.config.frame_width, surface.width),
            pick(self.config.frame_height, surface.height),
        )
    }

    fn ensure_instance(&mut self, width: u32, height: u32) -> Result<(), ServiceError> {
        let native_len = width as usize * height as usize * 4;
        if self.native.len() != native_len {
            self.native.clear();
            self.native.resize(native_len, 0);
            fill_native_clear(&mut self.native);
        }
        let resized = self
            .instance
            .as_ref()
            .is_some_and(|i| (i.width(), i.height()) != (width, height));
        if !self.reopen && !resized {
            return Ok(());
        }
        self.reopen = false;
        self.instance = None;
        if self.script.len() > UTF8_BOM.len() {
            let instance = self
                .library
                .open(&self.script, width, height)
                .map_err(|err| ServiceError::new(err.to_string()))?;
            self.instance = Some(instance);
        }
        Ok(())
    }
}

impl SubtitleRenderer for VsFilterModRenderer {
    fn configure(&mut self, cfg: &SubtitleRenderConfig) -> Result<(), ServiceError> {
        self.config = cfg.clone();
        Ok(())
    }

    fn add_memory_font(&mut self, _name: &str, bytes: &Arc<[u8]>) {
        if self.library.add_memory_font(bytes) {
            self.reopen = true;
        }
    }

    // The fork's memory fonts are process-wide and other renderers may still use them.
    fn clear_memory_fonts(&mut self) {}

    fn set_script(&mut self, ass_bytes: &[u8]) -> Result<(), ServiceError> {
        self.script.clear();
        if !ass_bytes.starts_with(UTF8_BOM) {
            self.script.extend_from_slice(UTF8_BOM);
        }
        self.script.extend_from_slice(ass_bytes);
        self.reopen = true;
        let (width, height) = (self.config.frame_width, self.config.frame_height);
        if width > 0 && height > 0 {
            self.ensure_instance(width, height)?;
        }
        Ok(())
    }

    fn render_into(
        &mut self,
        pts_ms: i64,
        prev_dirty: Option<SubtitleDirtyRect>,
        surface: &mut SubtitleSurface<'_>,
    ) -> Result<SubtitleRenderStatus, ServiceError> {
        let started = Instant::now();
        let (width, height) = self.frame_size(surface);
        let window = window_rect(self.config.window, width, height);
        if width == 0 || height == 0 || !surface_fits(surface, &window) {
            return Err(ServiceError::new(format!(
                "subtitle surface {}x{} does not fit a {width}x{height} frame",
                surface.width, surface.height
            )));
        }
        self.ensure_instance(width, height)?;
        let cleared_rect = prev_dirty.and_then(|r| clip_to_surface(r, surface));
        let native_stride = width as usize * 4;
        let drawn = match &mut self.instance {
            Some(instance) => instance.render_native(&mut self.native, native_stride, pts_ms),
            None => None,
        };
        let visible = drawn.and_then(|d| intersect(d, &window));
        let unchanged = match visible {
            Some(v) if cleared_rect == Some(to_surface(&v, &window)) => {
                !convert(&self.native, native_stride, &v, &window, surface)
            }
            _ => {
                if let Some(rect) = cleared_rect {
                    clear(surface, &rect);
                }
                if let Some(v) = visible {
                    convert(&self.native, native_stride, &v, &window, surface);
                }
                false
            }
        };
        if let Some(d) = drawn {
            clear_native(&mut self.native, native_stride, &d);
        }
        let Some(visible) = visible else {
            return Ok(SubtitleRenderStatus::Empty { cleared_rect });
        };
        if unchanged {
            return Ok(SubtitleRenderStatus::Unchanged);
        }
        let drawn_bounds = to_surface(&visible, &window);
        let upload_rect = cleared_rect.map_or(drawn_bounds, |c| unite(c, drawn_bounds));
        let cost = self.config.count_cost.then(|| SubtitleRenderCost {
            images: 1,
            area: u64::from(drawn_bounds.width) * u64::from(drawn_bounds.height),
            render_ms: started.elapsed().as_secs_f64() * 1000.0,
            ..SubtitleRenderCost::default()
        });
        Ok(SubtitleRenderStatus::Rendered {
            drawn_bounds,
            upload_rect,
            image_count: 1,
            cost,
        })
    }

    fn font_diagnostics(&self, _out: &mut Vec<FontDiagnostic>) {}
}

fn window_rect(window: Option<SubtitleDirtyRect>, width: u32, height: u32) -> NativeRect {
    match window.filter(|w| w.width > 0 && w.height > 0) {
        Some(w) => {
            let left = w.x.min(width);
            let top = w.y.min(height);
            NativeRect {
                left,
                top,
                right: w.x.saturating_add(w.width).clamp(left, width),
                bottom: w.y.saturating_add(w.height).clamp(top, height),
            }
        }
        None => NativeRect {
            left: 0,
            top: 0,
            right: width,
            bottom: height,
        },
    }
}

fn surface_fits(surface: &SubtitleSurface<'_>, window: &NativeRect) -> bool {
    let (w, h) = (window.right - window.left, window.bottom - window.top);
    let row = surface.width as usize * 4;
    surface.width >= w
        && surface.height >= h
        && surface.stride_bytes >= row
        && surface.height > 0
        && surface.rgba8_premul.len() >= surface.stride_bytes * (surface.height as usize - 1) + row
}

fn clip_to_surface(
    r: SubtitleDirtyRect,
    surface: &SubtitleSurface<'_>,
) -> Option<SubtitleDirtyRect> {
    let x1 = r.x.saturating_add(r.width).min(surface.width);
    let y1 = r.y.saturating_add(r.height).min(surface.height);
    (r.x < x1 && r.y < y1).then(|| SubtitleDirtyRect {
        x: r.x,
        y: r.y,
        width: x1 - r.x,
        height: y1 - r.y,
    })
}

fn intersect(a: NativeRect, b: &NativeRect) -> Option<NativeRect> {
    let r = NativeRect {
        left: a.left.max(b.left),
        top: a.top.max(b.top),
        right: a.right.min(b.right),
        bottom: a.bottom.min(b.bottom),
    };
    (r.left < r.right && r.top < r.bottom).then_some(r)
}

fn to_surface(r: &NativeRect, window: &NativeRect) -> SubtitleDirtyRect {
    SubtitleDirtyRect {
        x: r.left - window.left,
        y: r.top - window.top,
        width: r.right - r.left,
        height: r.bottom - r.top,
    }
}

fn unite(a: SubtitleDirtyRect, b: SubtitleDirtyRect) -> SubtitleDirtyRect {
    let x = a.x.min(b.x);
    let y = a.y.min(b.y);
    SubtitleDirtyRect {
        x,
        y,
        width: (a.x + a.width).max(b.x + b.width) - x,
        height: (a.y + a.height).max(b.y + b.height) - y,
    }
}

fn clear(surface: &mut SubtitleSurface<'_>, r: &SubtitleDirtyRect) {
    let stride = surface.stride_bytes;
    for y in r.y..r.y + r.height {
        let start = y as usize * stride + r.x as usize * 4;
        surface.rgba8_premul[start..start + r.width as usize * 4].fill(0);
    }
}

fn clear_native(native: &mut [u8], stride: usize, r: &NativeRect) {
    for y in r.top..r.bottom {
        let start = y as usize * stride + r.left as usize * 4;
        fill_native_clear(&mut native[start..start + (r.right - r.left) as usize * 4]);
    }
}

fn fill_native_clear(pixels: &mut [u8]) {
    pixels.as_chunks_mut::<4>().0.fill(NATIVE_CLEAR);
}

#[inline]
fn native_to_rgba(p: u32) -> u32 {
    ((p >> 16) & 0xff) | (p & 0xff00) | ((p & 0xff) << 16) | (!p & 0xff00_0000)
}

fn convert(
    native: &[u8],
    native_stride: usize,
    r: &NativeRect,
    window: &NativeRect,
    surface: &mut SubtitleSurface<'_>,
) -> bool {
    let row_bytes = (r.right - r.left) as usize * 4;
    let mut changed = 0u32;
    for y in r.top..r.bottom {
        let src = y as usize * native_stride + r.left as usize * 4;
        let dst =
            (y - window.top) as usize * surface.stride_bytes + (r.left - window.left) as usize * 4;
        let src = &native[src..src + row_bytes];
        let dst = &mut surface.rgba8_premul[dst..dst + row_bytes];
        for (s, d) in src
            .as_chunks::<4>()
            .0
            .iter()
            .zip(dst.as_chunks_mut::<4>().0)
        {
            let rgba = native_to_rgba(u32::from_le_bytes(*s));
            changed |= rgba ^ u32::from_le_bytes(*d);
            *d = rgba.to_le_bytes();
        }
    }
    changed != 0
}

#[cfg(test)]
mod tests {
    use super::native_to_rgba;

    #[test]
    fn native_pixels_become_premultiplied_rgba() {
        let cases = [
            ([0u8, 0, 0, 255], [0u8, 0, 0, 0]),
            ([0x10, 0x20, 0x30, 0], [0x30, 0x20, 0x10, 255]),
            ([0, 0, 0x80, 0x7f], [0x80, 0, 0, 0x80]),
        ];
        for (native, rgba) in cases {
            let out = native_to_rgba(u32::from_le_bytes(native)).to_le_bytes();
            assert_eq!(out, rgba, "native {native:?}");
        }
    }
}
