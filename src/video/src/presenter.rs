use std::sync::Arc;

use crate::frame::{IndexedFrame, PixelFormat, VideoFrame, YuvMatrix, YuvSpace};
use crate::overlay::{OverlayFrame, PixelRect, RenderCost, overlay_bounds};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectF {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl RectF {
    pub const EMPTY: Self = Self {
        x: 0.0,
        y: 0.0,
        width: 0.0,
        height: 0.0,
    };

    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_empty(self) -> bool {
        !self.x.is_finite()
            || !self.y.is_finite()
            || !self.width.is_finite()
            || !self.height.is_finite()
            || self.width <= 0.0
            || self.height <= 0.0
    }

    pub fn right(self) -> f64 {
        self.x + self.width
    }

    pub fn bottom(self) -> f64 {
        self.y + self.height
    }

    pub fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::EMPTY;
        }
        let x0 = self.x.max(other.x);
        let y0 = self.y.max(other.y);
        let x1 = self.right().min(other.right());
        let y1 = self.bottom().min(other.bottom());
        if x1 <= x0 || y1 <= y0 {
            Self::EMPTY
        } else {
            Self::new(x0, y0, x1 - x0, y1 - y0)
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SizeI {
    pub width: i32,
    pub height: i32,
}

impl SizeI {
    pub const EMPTY: Self = Self {
        width: 0,
        height: 0,
    };

    pub const fn new(width: i32, height: i32) -> Self {
        Self { width, height }
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PlanarKind {
    Nv12,
    Yuv420p,
    Yuv422p,
}

impl PlanarKind {
    pub const fn is_interleaved(self) -> bool {
        matches!(self, Self::Nv12)
    }

    pub const fn full_height_chroma(self) -> bool {
        matches!(self, Self::Yuv422p)
    }
}

/// Byte offsets, strides, and color matrix describing packed planar Y'CbCr planes in one buffer.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PlanarLayout {
    pub kind: PlanarKind,
    pub width: u32,
    pub height: u32,
    pub chroma_width: u32,
    pub chroma_height: u32,
    pub offsets: [usize; 3],
    pub strides: [usize; 3],
    pub matrix: YuvMatrix,
}

/// Computes a tightly packed planar Y'CbCr layout using checked arithmetic.
pub fn ycbcr_layout(
    width: u32,
    height: u32,
    kind: PlanarKind,
    matrix: YuvMatrix,
) -> Option<PlanarLayout> {
    if width == 0 || height == 0 {
        return None;
    }
    let w = usize::try_from(width).ok()?;
    let h = usize::try_from(height).ok()?;
    let chroma_w_u32 = width.div_ceil(2);
    let chroma_h_u32 = if kind.full_height_chroma() {
        height
    } else {
        height.div_ceil(2)
    };
    let cw = usize::try_from(chroma_w_u32).ok()?;
    let ch = usize::try_from(chroma_h_u32).ok()?;
    let y_bytes = w.checked_mul(h)?;
    if kind.is_interleaved() {
        let uv_stride = cw.checked_mul(2)?;
        let uv_bytes = uv_stride.checked_mul(ch)?;
        let _total = y_bytes.checked_add(uv_bytes)?;
        Some(PlanarLayout {
            kind,
            width,
            height,
            chroma_width: chroma_w_u32,
            chroma_height: chroma_h_u32,
            offsets: [0, y_bytes, 0],
            strides: [w, uv_stride, 0],
            matrix,
        })
    } else {
        let plane_bytes = cw.checked_mul(ch)?;
        let v_offset = y_bytes.checked_add(plane_bytes)?;
        let _total = v_offset.checked_add(plane_bytes)?;
        Some(PlanarLayout {
            kind,
            width,
            height,
            chroma_width: chroma_w_u32,
            chroma_height: chroma_h_u32,
            offsets: [0, y_bytes, v_offset],
            strides: [w, cw, cw],
            matrix,
        })
    }
}

/// Returns the minimum byte size required to store all planes of `layout`.
pub fn ycbcr_bytes(layout: &PlanarLayout) -> Option<usize> {
    if layout.width == 0
        || layout.height == 0
        || layout.chroma_width == 0
        || layout.chroma_height == 0
    {
        return None;
    }
    let h = usize::try_from(layout.height).ok()?;
    let ch = usize::try_from(layout.chroma_height).ok()?;
    let y_end = layout.offsets[0].checked_add(layout.strides[0].checked_mul(h)?)?;
    let c1_end = layout.offsets[1].checked_add(layout.strides[1].checked_mul(ch)?)?;
    let end = if layout.kind.is_interleaved() {
        y_end.max(c1_end)
    } else {
        let c2_end = layout.offsets[2].checked_add(layout.strides[2].checked_mul(ch)?)?;
        y_end.max(c1_end).max(c2_end)
    };
    Some(end)
}

/// Video frame submitted to [`VideoPresenter`], carrying either BGRA8 or planar Y'CbCr bytes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PresenterFrame {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub data: Arc<Vec<u8>>,
    pub ycbcr: Option<PlanarLayout>,
}

impl PresenterFrame {
    pub fn from_bgra(width: u32, height: u32, stride: usize, bgra: Vec<u8>) -> Self {
        Self {
            width,
            height,
            stride,
            data: Arc::new(bgra),
            ycbcr: None,
        }
    }

    pub fn from_planar(layout: PlanarLayout, data: Vec<u8>) -> Self {
        Self {
            width: layout.width,
            height: layout.height,
            stride: 0,
            data: Arc::new(data),
            ycbcr: Some(layout),
        }
    }

    pub fn from_indexed(frame: &IndexedFrame) -> Option<Self> {
        if let Some(planes) = &frame.ycbcr {
            let kind = if planes.chroma_height == planes.height {
                PlanarKind::Yuv422p
            } else {
                PlanarKind::Yuv420p
            };
            let matrix = YuvMatrix::from_ffms(
                planes.color_space.to_ffms(),
                planes.color_range.to_ffms(),
                planes.width as i32,
                planes.height as i32,
            );
            let layout = ycbcr_layout(planes.width, planes.height, kind, matrix)?;
            let total = ycbcr_bytes(&layout)?;
            let mut packed = vec![0u8; total];
            let w = usize::try_from(planes.width).ok()?;
            let h = usize::try_from(planes.height).ok()?;
            let cw = usize::try_from(layout.chroma_width).ok()?;
            let ch = usize::try_from(layout.chroma_height).ok()?;
            for y in 0..h {
                let src = y.checked_mul(planes.y_stride)?;
                let dst = layout.offsets[0].checked_add(y.checked_mul(layout.strides[0])?)?;
                packed[dst..dst.checked_add(w)?]
                    .copy_from_slice(&planes.y[src..src.checked_add(w)?]);
            }
            for y in 0..ch {
                let src_u = y.checked_mul(planes.u_stride)?;
                let src_v = y.checked_mul(planes.v_stride)?;
                let dst_u = layout.offsets[1].checked_add(y.checked_mul(layout.strides[1])?)?;
                let dst_v = layout.offsets[2].checked_add(y.checked_mul(layout.strides[2])?)?;
                packed[dst_u..dst_u.checked_add(cw)?]
                    .copy_from_slice(&planes.u[src_u..src_u.checked_add(cw)?]);
                packed[dst_v..dst_v.checked_add(cw)?]
                    .copy_from_slice(&planes.v[src_v..src_v.checked_add(cw)?]);
            }
            return Some(Self::from_planar(layout, packed));
        }
        Some(Self {
            width: frame.width,
            height: frame.height,
            stride: frame.stride,
            data: Arc::clone(&frame.bgra),
            ycbcr: None,
        })
    }

    pub fn from_video_frame(
        frame: &VideoFrame,
        matrix_override: Option<YuvMatrix>,
    ) -> Option<Self> {
        let cpu = frame.as_cpu_planes()?;
        match frame.format {
            PixelFormat::Bgra8 => {
                let p0 = cpu.planes[0].as_ref()?;
                Some(Self {
                    width: frame.width,
                    height: frame.height,
                    stride: p0.stride,
                    data: Arc::clone(&p0.bytes),
                    ycbcr: None,
                })
            }
            PixelFormat::Yuv420p8 | PixelFormat::Yv12 | PixelFormat::Yuv422p8 => {
                let p0 = cpu.planes[0].as_ref()?;
                let p1 = cpu.planes[1].as_ref()?;
                let p2 = cpu.planes[2].as_ref()?;
                let kind = if matches!(frame.format, PixelFormat::Yuv422p8) {
                    PlanarKind::Yuv422p
                } else {
                    PlanarKind::Yuv420p
                };
                let matrix = matrix_override.unwrap_or_else(|| {
                    YuvMatrix::from_ffms(
                        frame.color_space.to_ffms(),
                        frame.color_range.to_ffms(),
                        frame.width as i32,
                        frame.height as i32,
                    )
                });
                let layout = ycbcr_layout(frame.width, frame.height, kind, matrix)?;
                let total = ycbcr_bytes(&layout)?;
                let mut packed = vec![0u8; total];
                let w = usize::try_from(frame.width).ok()?;
                let h = usize::try_from(frame.height).ok()?;
                let cw = usize::try_from(layout.chroma_width).ok()?;
                let ch = usize::try_from(layout.chroma_height).ok()?;
                let (u_plane, v_plane) = if matches!(frame.format, PixelFormat::Yv12) {
                    (p2, p1)
                } else {
                    (p1, p2)
                };
                for y in 0..h {
                    let src = y.checked_mul(p0.stride)?;
                    let dst = layout.offsets[0].checked_add(y.checked_mul(layout.strides[0])?)?;
                    packed[dst..dst.checked_add(w)?]
                        .copy_from_slice(&p0.bytes[src..src.checked_add(w)?]);
                }
                for y in 0..ch {
                    let su = y.checked_mul(u_plane.stride)?;
                    let sv = y.checked_mul(v_plane.stride)?;
                    let du = layout.offsets[1].checked_add(y.checked_mul(layout.strides[1])?)?;
                    let dv = layout.offsets[2].checked_add(y.checked_mul(layout.strides[2])?)?;
                    packed[du..du.checked_add(cw)?]
                        .copy_from_slice(&u_plane.bytes[su..su.checked_add(cw)?]);
                    packed[dv..dv.checked_add(cw)?]
                        .copy_from_slice(&v_plane.bytes[sv..sv.checked_add(cw)?]);
                }
                Some(Self::from_planar(layout, packed))
            }
            PixelFormat::Nv12 => {
                let p0 = cpu.planes[0].as_ref()?;
                let p1 = cpu.planes[1].as_ref()?;
                let matrix = matrix_override.unwrap_or_else(|| {
                    YuvMatrix::from_ffms(
                        frame.color_space.to_ffms(),
                        frame.color_range.to_ffms(),
                        frame.width as i32,
                        frame.height as i32,
                    )
                });
                let layout = ycbcr_layout(frame.width, frame.height, PlanarKind::Nv12, matrix)?;
                let total = ycbcr_bytes(&layout)?;
                let mut packed = vec![0u8; total];
                let w = usize::try_from(frame.width).ok()?;
                let h = usize::try_from(frame.height).ok()?;
                let uv_row = usize::try_from(layout.chroma_width).ok()?.checked_mul(2)?;
                let ch = usize::try_from(layout.chroma_height).ok()?;
                for y in 0..h {
                    let src = y.checked_mul(p0.stride)?;
                    let dst = layout.offsets[0].checked_add(y.checked_mul(layout.strides[0])?)?;
                    packed[dst..dst.checked_add(w)?]
                        .copy_from_slice(&p0.bytes[src..src.checked_add(w)?]);
                }
                for y in 0..ch {
                    let src = y.checked_mul(p1.stride)?;
                    let dst = layout.offsets[1].checked_add(y.checked_mul(layout.strides[1])?)?;
                    packed[dst..dst.checked_add(uv_row)?]
                        .copy_from_slice(&p1.bytes[src..src.checked_add(uv_row)?]);
                }
                Some(Self::from_planar(layout, packed))
            }
            _ => None,
        }
    }

    pub fn same_backing(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.data, &other.data)
            && self.width == other.width
            && self.height == other.height
            && self.stride == other.stride
            && self.ycbcr == other.ycbcr
    }
}

/// Validates a planar Y'CbCr frame's dimensions, strides, and buffer length.
pub fn ycbcr_layout_error(frame: &PresenterFrame) -> Option<&'static str> {
    let layout = frame.ycbcr.as_ref()?;
    if frame.width == 0
        || frame.height == 0
        || layout.width != frame.width
        || layout.height != frame.height
    {
        return Some("frame layout does not match its buffer");
    }
    let expected_cw = frame.width.div_ceil(2);
    let expected_ch = if layout.kind.full_height_chroma() {
        frame.height
    } else {
        frame.height.div_ceil(2)
    };
    if layout.chroma_width != expected_cw || layout.chroma_height != expected_ch {
        return Some("frame layout does not match its buffer");
    }
    let Ok(w) = usize::try_from(frame.width) else {
        return Some("frame layout does not match its buffer");
    };
    let Ok(cw) = usize::try_from(layout.chroma_width) else {
        return Some("frame layout does not match its buffer");
    };
    if layout.strides[0] < w {
        return Some("frame layout does not match its buffer");
    }
    if layout.kind.is_interleaved() {
        let Some(min_uv) = cw.checked_mul(2) else {
            return Some("frame layout does not match its buffer");
        };
        if layout.strides[1] < min_uv {
            return Some("frame layout does not match its buffer");
        }
    } else if layout.strides[1] < cw || layout.strides[2] < cw {
        return Some("frame layout does not match its buffer");
    }
    let Some(min_bytes) = ycbcr_bytes(layout) else {
        return Some("frame layout does not match its buffer");
    };
    if frame.data.len() < min_bytes {
        return Some("frame layout does not match its buffer");
    }
    None
}

#[inline]
fn yuv_pixel_to_bgra(m: YuvMatrix, y: u8, u: u8, v: u8) -> [u8; 4] {
    let round = 1i32 << m.shift.saturating_sub(1);
    let c = m.cy * (i32::from(y) - m.y_offset);
    let d = i32::from(u) - 128;
    let e = i32::from(v) - 128;
    let b = ((c + m.bu * d + round) >> m.shift).clamp(0, 255) as u8;
    let g = ((c + m.gu * d + m.gv * e + round) >> m.shift).clamp(0, 255) as u8;
    let r = ((c + m.rv * e + round) >> m.shift).clamp(0, 255) as u8;
    [b, g, r, 255]
}

/// Converts a planar Y'CbCr [`PresenterFrame`] into opaque BGRA8 in `dst`, reusing `dst`'s buffer.
pub fn ycbcr_to_bgra_into(frame: &PresenterFrame, dst: &mut Vec<u8>) -> Option<(u32, u32, usize)> {
    let layout = frame.ycbcr.as_ref()?;
    if ycbcr_layout_error(frame).is_some() {
        return None;
    }
    let w = usize::try_from(frame.width).ok()?;
    let h = usize::try_from(frame.height).ok()?;
    let stride = w.checked_mul(4)?;
    let out_bytes = stride.checked_mul(h)?;
    dst.resize(out_bytes, 0);

    let src = frame.data.as_slice();
    let m = layout.matrix;
    let full_h = layout.kind.full_height_chroma();
    let interleaved = layout.kind.is_interleaved();

    for y in 0..h {
        let y_row_off = layout.offsets[0].checked_add(y.checked_mul(layout.strides[0])?)?;
        let cy = if full_h { y } else { y / 2 };
        let c1_row_off = layout.offsets[1].checked_add(cy.checked_mul(layout.strides[1])?)?;
        let c2_row_off = if interleaved {
            0
        } else {
            layout.offsets[2].checked_add(cy.checked_mul(layout.strides[2])?)?
        };
        let dst_row_off = y.checked_mul(stride)?;
        for x in 0..w {
            let luma = src[y_row_off + x];
            let cx = x / 2;
            let (u, v) = if interleaved {
                let pair = c1_row_off + cx * 2;
                (src[pair], src[pair + 1])
            } else {
                (src[c1_row_off + cx], src[c2_row_off + cx])
            };
            let px = yuv_pixel_to_bgra(m, luma, u, v);
            let at = dst_row_off + x * 4;
            dst[at..at + 4].copy_from_slice(&px);
        }
    }
    Some((frame.width, frame.height, stride))
}

/// Converts a planar Y'CbCr [`PresenterFrame`] into a new opaque BGRA8 [`PresenterFrame`].
pub fn ycbcr_to_bgra(frame: &PresenterFrame) -> Option<PresenterFrame> {
    let mut buf = Vec::new();
    let (w, h, stride) = ycbcr_to_bgra_into(frame, &mut buf)?;
    Some(PresenterFrame::from_bgra(w, h, stride, buf))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PresentationTransform {
    pub pixel_aspect: f64,
}

impl Default for PresentationTransform {
    fn default() -> Self {
        Self { pixel_aspect: 1.0 }
    }
}

#[derive(Clone, Debug, Default)]
pub struct Presentation {
    pub generation: u64,
    pub frame: Option<Arc<PresenterFrame>>,
    pub overlay: Option<Arc<OverlayFrame>>,
    pub transform: PresentationTransform,
    pub overlay_bounds_known: bool,
    pub overlay_bounds: Option<PixelRect>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentOutcome {
    Accepted,
    Superseded,
    Error,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PresentStage {
    Submitted,
    Uploaded,
    Rendered,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentResult {
    pub generation: u64,
    pub outcome: PresentOutcome,
    pub stage: PresentStage,
    pub message: String,
}

/// Backend-neutral frame presentation port implemented by [`VideoPresenter`].
pub trait PresenterPort {
    fn present(&mut self, presentation: Presentation, done: Box<dyn FnOnce(PresentResult) + Send>);

    fn converts_ycbcr(&self) -> bool {
        false
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct UploadStats {
    pub frame_uploads: u64,
    pub overlay_uploads: u64,
    pub last_overlay_upload: PixelRect,
    pub planar_frame_uploads: u64,
    pub cpu_converted_frames: u64,
    pub last_frame_bytes: usize,
    pub cpu_conversion_buffers: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BackendCaps {
    pub supports_in_place_bgra: bool,
    pub supports_ycbcr_planes: bool,
    pub max_texture_size: u32,
}

impl BackendCaps {
    pub const fn gpu(max_texture_size: u32) -> Self {
        Self {
            supports_in_place_bgra: true,
            supports_ycbcr_planes: true,
            max_texture_size,
        }
    }

    pub const fn gpu_bgra_only(max_texture_size: u32) -> Self {
        Self {
            supports_in_place_bgra: true,
            supports_ycbcr_planes: false,
            max_texture_size,
        }
    }

    pub const fn software() -> Self {
        Self {
            supports_in_place_bgra: false,
            supports_ycbcr_planes: false,
            max_texture_size: u32::MAX,
        }
    }
}

impl Default for BackendCaps {
    fn default() -> Self {
        Self::gpu(16_384)
    }
}

/// Captured opaque BGRA8 framebuffer emitted by [`VideoPresenter`] and reference helpers.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PresentedImage {
    pub width: u32,
    pub height: u32,
    pub stride: usize,
    pub bgra: Vec<u8>,
}

impl PresentedImage {
    pub fn pixel_rgb(&self, x: u32, y: u32) -> [u8; 3] {
        let off = y as usize * self.stride + x as usize * 4;
        [self.bgra[off + 2], self.bgra[off + 1], self.bgra[off]]
    }

    pub fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> Option<Self> {
        let x_end = x.checked_add(width)?;
        let y_end = y.checked_add(height)?;
        if x_end > self.width || y_end > self.height {
            return None;
        }
        let w = usize::try_from(width).ok()?;
        let h = usize::try_from(height).ok()?;
        let out_stride = w.checked_mul(4)?;
        let mut out = vec![0u8; out_stride.checked_mul(h)?];
        let x_off = usize::try_from(x).ok()?.checked_mul(4)?;
        for row in 0..h {
            let src_start = (usize::try_from(y).ok()?.checked_add(row)?)
                .checked_mul(self.stride)?
                .checked_add(x_off)?;
            let dst_start = row.checked_mul(out_stride)?;
            out[dst_start..dst_start.checked_add(out_stride)?]
                .copy_from_slice(&self.bgra[src_start..src_start.checked_add(out_stride)?]);
        }
        Some(Self {
            width,
            height,
            stride: out_stride,
            bgra: out,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImageComparison {
    pub within_tolerance: bool,
    pub differing_pixels: usize,
    pub max_channel_delta: u8,
}

pub fn compare_images(
    actual: &PresentedImage,
    expected: &PresentedImage,
    max_channel_delta: u8,
    max_differing_pixels: usize,
) -> ImageComparison {
    if actual.width != expected.width || actual.height != expected.height {
        return ImageComparison {
            within_tolerance: false,
            differing_pixels: usize::MAX,
            max_channel_delta: u8::MAX,
        };
    }
    let w = actual.width as usize;
    let h = actual.height as usize;
    let mut differing_pixels = 0usize;
    let mut worst = 0u8;
    for y in 0..h {
        let a_row = y * actual.stride;
        let e_row = y * expected.stride;
        for x in 0..w {
            let ao = a_row + x * 4;
            let eo = e_row + x * 4;
            let db = actual.bgra[ao].abs_diff(expected.bgra[eo]);
            let dg = actual.bgra[ao + 1].abs_diff(expected.bgra[eo + 1]);
            let dr = actual.bgra[ao + 2].abs_diff(expected.bgra[eo + 2]);
            let d = db.max(dg).max(dr);
            if d > worst {
                worst = d;
            }
            if d > max_channel_delta {
                differing_pixels += 1;
            }
        }
    }
    ImageComparison {
        within_tolerance: differing_pixels <= max_differing_pixels,
        differing_pixels,
        max_channel_delta: worst,
    }
}

/// CPU reference composite of an opaque BGRA8 frame with an optional premultiplied overlay.
pub fn cpu_reference(
    frame: &PresenterFrame,
    overlay: Option<&OverlayFrame>,
) -> Option<PresentedImage> {
    let owned_bgra;
    let src_frame = if frame.ycbcr.is_some() {
        owned_bgra = ycbcr_to_bgra(frame)?;
        &owned_bgra
    } else {
        frame
    };
    let w = usize::try_from(src_frame.width).ok()?;
    let h = usize::try_from(src_frame.height).ok()?;
    let out_stride = w.checked_mul(4)?;
    let mut out = vec![0u8; out_stride.checked_mul(h)?];
    let f_bytes = src_frame.data.as_slice();
    let overlay_active = overlay.filter(|o| !o.empty && o.width > 0 && o.height > 0);
    for y in 0..h {
        let f_off = y.checked_mul(src_frame.stride)?;
        let d_off = y.checked_mul(out_stride)?;
        for x in 0..w {
            let fo = f_off + x * 4;
            let mut b = u32::from(f_bytes[fo]);
            let mut g = u32::from(f_bytes[fo + 1]);
            let mut r = u32::from(f_bytes[fo + 2]);
            if let Some(o) = overlay_active {
                let o_bytes = o.pixels.as_slice();
                let oo = y.checked_mul(o.stride)?.checked_add(x.checked_mul(4)?)?;
                if oo + 4 <= o_bytes.len() {
                    let inv = 255 - u32::from(o_bytes[oo + 3]);
                    b = (u32::from(o_bytes[oo]) + (b * inv + 127) / 255).min(255);
                    g = (u32::from(o_bytes[oo + 1]) + (g * inv + 127) / 255).min(255);
                    r = (u32::from(o_bytes[oo + 2]) + (r * inv + 127) / 255).min(255);
                }
            }
            let at = d_off + x * 4;
            out[at] = b as u8;
            out[at + 1] = g as u8;
            out[at + 2] = r as u8;
            out[at + 3] = 255;
        }
    }
    Some(PresentedImage {
        width: src_frame.width,
        height: src_frame.height,
        stride: out_stride,
        bgra: out,
    })
}

fn padded_rect(bounds: PixelRect, width: i32, height: i32) -> PixelRect {
    if bounds.is_empty() || width <= 0 || height <= 0 {
        return PixelRect::EMPTY;
    }
    let x0 = bounds.x.saturating_sub(2).clamp(0, width);
    let y0 = bounds.y.saturating_sub(2).clamp(0, height);
    let x1 = bounds
        .x
        .saturating_add(bounds.width)
        .saturating_add(2)
        .clamp(x0, width);
    let y1 = bounds
        .y
        .saturating_add(bounds.height)
        .saturating_add(2)
        .clamp(y0, height);
    PixelRect::new(x0, y0, x1 - x0, y1 - y0)
}

fn layout_error(p: &Presentation) -> Option<&'static str> {
    let Some(frame) = p.frame.as_deref() else {
        return Some("no frame");
    };
    if frame.ycbcr.is_some() {
        if let Some(err) = ycbcr_layout_error(frame) {
            return Some(err);
        }
    } else {
        let Some(w) = usize::try_from(frame.width).ok().filter(|&v| v > 0) else {
            return Some("frame layout does not match its buffer");
        };
        let Some(h) = usize::try_from(frame.height).ok().filter(|&v| v > 0) else {
            return Some("frame layout does not match its buffer");
        };
        let Some(min_stride) = w.checked_mul(4) else {
            return Some("frame layout does not match its buffer");
        };
        let Some(required) = frame.stride.checked_mul(h) else {
            return Some("frame layout does not match its buffer");
        };
        if frame.stride < min_stride || frame.data.len() < required {
            return Some("frame layout does not match its buffer");
        }
    }
    if let Some(o) = p.overlay.as_deref()
        && !o.empty
    {
        let Some(w) = usize::try_from(o.width).ok().filter(|&v| v > 0) else {
            return Some("overlay layout does not match its buffer");
        };
        let Some(h) = usize::try_from(o.height).ok().filter(|&v| v > 0) else {
            return Some("overlay layout does not match its buffer");
        };
        let Some(min_stride) = w.checked_mul(4) else {
            return Some("overlay layout does not match its buffer");
        };
        let Some(required) = o.stride.checked_mul(h) else {
            return Some("overlay layout does not match its buffer");
        };
        if o.stride < min_stride || o.pixels.len() < required {
            return Some("overlay layout does not match its buffer");
        }
        let x_end = o.x.checked_add(o.width);
        let y_end = o.y.checked_add(o.height);
        if o.x < 0
            || o.y < 0
            || x_end.is_none()
            || y_end.is_none()
            || (o.whole_width > 0 && x_end.unwrap_or(i32::MAX) > o.whole_width)
            || (o.whole_height > 0 && y_end.unwrap_or(i32::MAX) > o.whole_height)
        {
            return Some("overlay part lies outside the whole overlay");
        }
    }
    if !(p.transform.pixel_aspect.is_finite() && p.transform.pixel_aspect > 0.0) {
        return Some("pixel aspect must be positive");
    }
    None
}

struct Submission {
    presentation: Presentation,
    done: Box<dyn FnOnce(PresentResult) + Send>,
    surface_epoch: u64,
}

enum UploadedFrame {
    Bgra {
        width: u32,
        height: u32,
        stride: usize,
        bytes: Vec<u8>,
    },
    Planar {
        layout: PlanarLayout,
        bytes: Vec<u8>,
    },
}

struct UploadedOverlay {
    width: i32,
    height: i32,
    stride: usize,
    bytes: Vec<u8>,
    region: PixelRect,
    scale_x: f64,
    scale_y: f64,
    content_bounds: PixelRect,
    attached: bool,
}

/// L0 frame & subtitle-overlay presenter state machine matching HikariSub's presentation contract.
pub struct VideoPresenter {
    viewport: SizeI,
    dpr: f64,
    caps: BackendCaps,
    surface_epoch: u64,
    pending: Option<Submission>,
    shown: Presentation,
    presented_generation: u64,
    rejected_submissions: u64,
    video_rect: RectF,
    source_rect: RectF,
    frame_size: SizeI,
    pixel_aspect: f64,
    screen_size: SizeI,
    visible_screen: PixelRect,
    screen_size_changes: u64,
    render_cost: Option<RenderCost>,
    stats: UploadStats,
    frame_lease: Option<Arc<PresenterFrame>>,
    frame_texture: Option<UploadedFrame>,
    frame_upload_failed: bool,
    cpu_conversion_buf: Option<Vec<u8>>,
    overlay_texture: Option<UploadedOverlay>,
    output: Option<PresentedImage>,
}

impl VideoPresenter {
    pub fn new(width: i32, height: i32, caps: BackendCaps) -> Self {
        Self {
            viewport: SizeI::new(width.max(0), height.max(0)),
            dpr: 1.0,
            caps,
            surface_epoch: 1,
            pending: None,
            shown: Presentation::default(),
            presented_generation: 0,
            rejected_submissions: 0,
            video_rect: RectF::EMPTY,
            source_rect: RectF::EMPTY,
            frame_size: SizeI::EMPTY,
            pixel_aspect: 1.0,
            screen_size: SizeI::EMPTY,
            visible_screen: PixelRect::EMPTY,
            screen_size_changes: 0,
            render_cost: None,
            stats: UploadStats::default(),
            frame_lease: None,
            frame_texture: None,
            frame_upload_failed: false,
            cpu_conversion_buf: None,
            overlay_texture: None,
            output: None,
        }
    }

    pub fn backend_caps(&self) -> BackendCaps {
        self.caps
    }

    pub fn presented_generation(&self) -> u64 {
        self.presented_generation
    }

    pub fn rejected_submissions(&self) -> u64 {
        self.rejected_submissions
    }

    pub fn upload_stats(&self) -> UploadStats {
        self.stats
    }

    pub fn render_cost(&self) -> Option<RenderCost> {
        self.render_cost
    }

    pub fn screen_size(&self) -> SizeI {
        self.screen_size
    }

    pub fn visible_screen_rect(&self) -> PixelRect {
        self.visible_screen
    }

    pub fn screen_size_changes(&self) -> u64 {
        self.screen_size_changes
    }

    pub fn video_rect(&self) -> RectF {
        self.video_rect
    }

    pub fn source_rect(&self) -> RectF {
        self.source_rect
    }

    pub fn dpr(&self) -> f64 {
        self.dpr
    }

    pub fn set_dpr(&mut self, dpr: f64) {
        if dpr.is_finite() && dpr > 0.0 && (dpr - self.dpr).abs() > f64::EPSILON {
            self.dpr = dpr;
            self.update_screen_size();
        }
    }

    pub fn resize(&mut self, width: i32, height: i32) {
        let next = SizeI::new(width.max(0), height.max(0));
        if next == self.viewport {
            return;
        }
        self.viewport = next;
        self.update_screen_size();
        self.composite_current();
    }

    pub fn set_video_rect(&mut self, rect: RectF) {
        if rect == self.video_rect {
            return;
        }
        self.video_rect = rect;
        self.update_screen_size();
        self.composite_current();
    }

    pub fn set_source_rect(&mut self, rect: RectF) {
        if rect == self.source_rect {
            return;
        }
        self.source_rect = rect;
        self.update_screen_size();
        self.composite_current();
    }

    pub fn on_surface_changed(&mut self) {
        self.surface_epoch = self.surface_epoch.saturating_add(1);
    }

    pub fn frame_rect(&self) -> RectF {
        let Some(frame) = self.shown.frame.as_deref() else {
            return RectF::EMPTY;
        };
        self.placement(
            frame.width as f64,
            frame.height as f64,
            self.shown.transform.pixel_aspect,
        )
    }

    pub fn output_image(&self) -> Option<&PresentedImage> {
        self.output.as_ref()
    }

    fn placement(&self, frame_w: f64, frame_h: f64, pixel_aspect: f64) -> RectF {
        if !self.video_rect.is_empty() {
            return self.video_rect;
        }
        if frame_w <= 0.0
            || frame_h <= 0.0
            || self.viewport.is_empty()
            || !(pixel_aspect.is_finite() && pixel_aspect > 0.0)
        {
            return RectF::EMPTY;
        }
        let display_w = frame_w * pixel_aspect;
        let display_h = frame_h;
        let vw = self.viewport.width as f64;
        let vh = self.viewport.height as f64;
        let scale = (vw / display_w).min(vh / display_h);
        let sw = display_w * scale;
        let sh = display_h * scale;
        RectF::new((vw - sw) * 0.5, (vh - sh) * 0.5, sw, sh)
    }

    fn update_screen_size(&mut self) {
        let mut size = SizeI::EMPTY;
        let mut visible = PixelRect::EMPTY;
        if !self.frame_size.is_empty() {
            let fw = self.frame_size.width as f64;
            let fh = self.frame_size.height as f64;
            let whole = RectF::new(0.0, 0.0, fw, fh);
            let target = self.placement(fw, fh, self.pixel_aspect);
            let source = if self.source_rect.is_empty() {
                whole
            } else {
                self.source_rect
            };
            if !target.is_empty() && !source.is_empty() {
                size = SizeI::new(
                    (target.width * fw / source.width * self.dpr).round() as i32,
                    (target.height * fh / source.height * self.dpr).round() as i32,
                );
                let bounds = RectF::new(
                    0.0,
                    0.0,
                    self.viewport.width as f64,
                    self.viewport.height as f64,
                );
                let shown = target.intersect(bounds);
                if !shown.is_empty() {
                    let kx = source.width / target.width;
                    let ky = source.height / target.height;
                    let part = RectF::new(
                        source.x + (shown.x - target.x) * kx,
                        source.y + (shown.y - target.y) * ky,
                        shown.width * kx,
                        shown.height * ky,
                    )
                    .intersect(whole);
                    if !part.is_empty() && size.width > 0 && size.height > 0 {
                        let sx = size.width as f64 / whole.width;
                        let sy = size.height as f64 / whole.height;
                        let x0 = (part.x * sx).floor() as i32;
                        let y0 = (part.y * sy).floor() as i32;
                        let x1 = (part.right() * sx).ceil() as i32;
                        let y1 = (part.bottom() * sy).ceil() as i32;
                        visible = PixelRect::new(x0, y0, (x1 - x0).max(0), (y1 - y0).max(0));
                    }
                }
            }
        }
        if size == self.screen_size && visible == self.visible_screen {
            return;
        }
        self.screen_size = size;
        self.visible_screen = visible;
        self.screen_size_changes = self.screen_size_changes.saturating_add(1);
    }

    /// Processes any queued submission, uploads changed textures, and renders the output frame.
    pub fn flush_frame(&mut self) {
        let Some(sub) = self.pending.take() else {
            self.composite_current();
            return;
        };
        if sub.surface_epoch != self.surface_epoch {
            self.rejected_submissions = self.rejected_submissions.saturating_add(1);
            (sub.done)(PresentResult {
                generation: sub.presentation.generation,
                outcome: PresentOutcome::Error,
                stage: PresentStage::Submitted,
                message: "the surface changed before upload".to_owned(),
            });
            return;
        }
        let next = sub.presentation;
        let generation = next.generation;
        let Some(frame) = next.frame.as_ref().map(Arc::clone) else {
            (sub.done)(PresentResult {
                generation,
                outcome: PresentOutcome::Error,
                stage: PresentStage::Submitted,
                message: "no frame".to_owned(),
            });
            return;
        };

        let gpu_planes = frame.ycbcr.is_some() && self.caps.supports_ycbcr_planes;
        let same_frame = self
            .frame_lease
            .as_ref()
            .is_some_and(|prev| prev.same_backing(&frame))
            && !self.frame_upload_failed
            && matches!(
                (&self.frame_texture, gpu_planes),
                (Some(UploadedFrame::Planar { .. }), true)
                    | (Some(UploadedFrame::Bgra { .. }), false)
            );

        if !same_frame {
            if let Err(err) = self.upload_frame(&frame, gpu_planes) {
                self.frame_upload_failed = true;
                (sub.done)(PresentResult {
                    generation,
                    outcome: PresentOutcome::Error,
                    stage: PresentStage::Submitted,
                    message: err.to_owned(),
                });
                return;
            }
            self.frame_upload_failed = false;
            self.frame_lease = Some(Arc::clone(&frame));
        }

        if let Err(err) = self.upload_overlay(&next, &frame) {
            (sub.done)(PresentResult {
                generation,
                outcome: PresentOutcome::Error,
                stage: PresentStage::Submitted,
                message: err.to_owned(),
            });
            return;
        }

        self.shown = next;
        self.composite_current();
        self.presented_generation = generation;
        (sub.done)(PresentResult {
            generation,
            outcome: PresentOutcome::Accepted,
            stage: PresentStage::Rendered,
            message: String::new(),
        });
    }

    /// Submits `presentation` and immediately flushes a single frame, returning the result.
    pub fn present_and_flush(&mut self, presentation: Presentation) -> PresentResult {
        let out = Arc::new(std::sync::Mutex::new(None));
        let out_cb = Arc::clone(&out);
        self.present(
            presentation,
            Box::new(move |res| {
                *out_cb.lock().expect("present result") = Some(res);
            }),
        );
        if out.lock().expect("present result").is_none() {
            self.flush_frame();
        }
        out.lock()
            .expect("present result")
            .take()
            .expect("present must resolve")
    }

    fn upload_frame(
        &mut self,
        frame: &PresenterFrame,
        gpu_planes: bool,
    ) -> Result<(), &'static str> {
        if gpu_planes {
            let layout = frame.ycbcr.ok_or("texture upload failed")?;
            if frame.width > self.caps.max_texture_size
                || frame.height > self.caps.max_texture_size
                || layout.chroma_width > self.caps.max_texture_size
                || layout.chroma_height > self.caps.max_texture_size
            {
                return Err("texture upload failed");
            }
            let bytes_len = ycbcr_bytes(&layout).ok_or("texture upload failed")?;
            let uploaded_bytes = frame
                .data
                .get(..bytes_len)
                .ok_or("texture upload failed")?
                .to_vec();
            self.frame_texture = Some(UploadedFrame::Planar {
                layout,
                bytes: uploaded_bytes,
            });
            self.stats.frame_uploads += 1;
            self.stats.planar_frame_uploads += 1;
            self.stats.last_frame_bytes = bytes_len;
            return Ok(());
        }

        if self.caps.supports_in_place_bgra
            && (frame.width > self.caps.max_texture_size
                || frame.height > self.caps.max_texture_size)
        {
            return Err("texture upload failed");
        }

        let w = usize::try_from(frame.width).map_err(|_| "texture upload failed")?;
        let h = usize::try_from(frame.height).map_err(|_| "texture upload failed")?;
        let tight_stride = w.checked_mul(4).ok_or("texture upload failed")?;
        let tight_bytes = tight_stride.checked_mul(h).ok_or("texture upload failed")?;

        if frame.ycbcr.is_some() {
            let fresh = self.cpu_conversion_buf.is_none();
            let buf = self.cpu_conversion_buf.get_or_insert_with(Vec::new);
            let Some((cw, ch, cstride)) = ycbcr_to_bgra_into(frame, buf) else {
                return Err("texture upload failed");
            };
            self.stats.cpu_converted_frames += 1;
            if fresh {
                self.stats.cpu_conversion_buffers += 1;
            }
            self.frame_texture = Some(UploadedFrame::Bgra {
                width: cw,
                height: ch,
                stride: cstride,
                bytes: buf.clone(),
            });
        } else {
            let mut copied = vec![0u8; tight_bytes];
            for y in 0..h {
                let src_off = y.checked_mul(frame.stride).ok_or("texture upload failed")?;
                let src_end = src_off
                    .checked_add(tight_stride)
                    .ok_or("texture upload failed")?;
                let dst_off = y.checked_mul(tight_stride).ok_or("texture upload failed")?;
                let src_slice = frame
                    .data
                    .get(src_off..src_end)
                    .ok_or("texture upload failed")?;
                copied[dst_off..dst_off + tight_stride].copy_from_slice(src_slice);
            }
            self.frame_texture = Some(UploadedFrame::Bgra {
                width: frame.width,
                height: frame.height,
                stride: tight_stride,
                bytes: copied,
            });
        }

        self.stats.frame_uploads += 1;
        self.stats.last_frame_bytes = tight_bytes;
        Ok(())
    }

    fn upload_overlay(
        &mut self,
        presentation: &Presentation,
        frame: &PresenterFrame,
    ) -> Result<(), &'static str> {
        let overlay = presentation
            .overlay
            .as_deref()
            .filter(|o| !o.empty && o.width > 0 && o.height > 0);
        let Some(o) = overlay else {
            if let Some(tex) = &mut self.overlay_texture {
                tex.attached = false;
            }
            return Ok(());
        };
        let visible = if presentation.overlay_bounds_known {
            presentation.overlay_bounds
        } else {
            overlay_bounds(o)
        };
        let Some(visible) = visible.filter(|b| !b.is_empty()) else {
            if let Some(tex) = &mut self.overlay_texture {
                tex.attached = false;
            }
            return Ok(());
        };

        let ow = usize::try_from(o.width).map_err(|_| "texture upload failed")?;
        let oh = usize::try_from(o.height).map_err(|_| "texture upload failed")?;
        let whole_w = if o.whole_width > 0 {
            o.whole_width
        } else {
            o.width
        };
        let whole_h = if o.whole_height > 0 {
            o.whole_height
        } else {
            o.height
        };
        let scale_x = frame.width as f64 / whole_w as f64;
        let scale_y = frame.height as f64 / whole_h as f64;

        if self.caps.supports_in_place_bgra {
            if o.width as u32 > self.caps.max_texture_size
                || o.height as u32 > self.caps.max_texture_size
            {
                return Err("texture upload failed");
            }
            let tight_stride = ow.checked_mul(4).ok_or("texture upload failed")?;
            let total = tight_stride
                .checked_mul(oh)
                .ok_or("texture upload failed")?;
            let needs_alloc = self
                .overlay_texture
                .as_ref()
                .is_none_or(|t| t.width != o.width || t.height != o.height);
            let region = if needs_alloc {
                let mut bytes = vec![0u8; total];
                let src = o.pixels.as_slice();
                for y in 0..oh {
                    let s0 = y.checked_mul(o.stride).ok_or("texture upload failed")?;
                    let s1 = s0
                        .checked_add(tight_stride)
                        .ok_or("texture upload failed")?;
                    let d0 = y.checked_mul(tight_stride).ok_or("texture upload failed")?;
                    bytes[d0..d0 + tight_stride]
                        .copy_from_slice(src.get(s0..s1).ok_or("texture upload failed")?);
                }
                self.overlay_texture = Some(UploadedOverlay {
                    width: o.width,
                    height: o.height,
                    stride: tight_stride,
                    bytes,
                    region: PixelRect::new(o.x, o.y, o.width, o.height),
                    scale_x,
                    scale_y,
                    content_bounds: visible,
                    attached: true,
                });
                PixelRect::new(0, 0, o.width, o.height)
            } else {
                let tex = self.overlay_texture.as_mut().expect("overlay texture");
                let dirty = visible.unite(tex.content_bounds);
                let x0 = dirty.x.clamp(0, o.width);
                let y0 = dirty.y.clamp(0, o.height);
                let x1 = dirty.x.saturating_add(dirty.width).clamp(x0, o.width);
                let y1 = dirty.y.saturating_add(dirty.height).clamp(y0, o.height);
                let clamped = PixelRect::new(x0, y0, x1 - x0, y1 - y0);
                let src = o.pixels.as_slice();
                if !clamped.is_empty() {
                    let x_bytes = (x0 as usize)
                        .checked_mul(4)
                        .ok_or("texture upload failed")?;
                    let row_bytes = ((x1 - x0) as usize)
                        .checked_mul(4)
                        .ok_or("texture upload failed")?;
                    for y in y0..y1 {
                        let yu = y as usize;
                        let s0 = yu
                            .checked_mul(o.stride)
                            .and_then(|v| v.checked_add(x_bytes))
                            .ok_or("texture upload failed")?;
                        let s1 = s0.checked_add(row_bytes).ok_or("texture upload failed")?;
                        let d0 = yu
                            .checked_mul(tex.stride)
                            .and_then(|v| v.checked_add(x_bytes))
                            .ok_or("texture upload failed")?;
                        tex.bytes[d0..d0 + row_bytes]
                            .copy_from_slice(src.get(s0..s1).ok_or("texture upload failed")?);
                    }
                }
                tex.region = PixelRect::new(o.x, o.y, o.width, o.height);
                tex.scale_x = scale_x;
                tex.scale_y = scale_y;
                tex.content_bounds = visible;
                tex.attached = true;
                clamped
            };
            self.stats.overlay_uploads += 1;
            self.stats.last_overlay_upload = region;
        } else {
            let region = padded_rect(visible, o.width, o.height);
            let rw = usize::try_from(region.width).map_err(|_| "texture upload failed")?;
            let rh = usize::try_from(region.height).map_err(|_| "texture upload failed")?;
            let tight_stride = rw.checked_mul(4).ok_or("texture upload failed")?;
            let total = tight_stride
                .checked_mul(rh)
                .ok_or("texture upload failed")?;
            let mut bytes = vec![0u8; total];
            let src = o.pixels.as_slice();
            let x_bytes = usize::try_from(region.x)
                .ok()
                .and_then(|x| x.checked_mul(4))
                .ok_or("texture upload failed")?;
            for row in 0..rh {
                let sy = usize::try_from(region.y)
                    .ok()
                    .and_then(|y| y.checked_add(row))
                    .ok_or("texture upload failed")?;
                let s0 = sy
                    .checked_mul(o.stride)
                    .and_then(|v| v.checked_add(x_bytes))
                    .ok_or("texture upload failed")?;
                let s1 = s0
                    .checked_add(tight_stride)
                    .ok_or("texture upload failed")?;
                let d0 = row
                    .checked_mul(tight_stride)
                    .ok_or("texture upload failed")?;
                bytes[d0..d0 + tight_stride]
                    .copy_from_slice(src.get(s0..s1).ok_or("texture upload failed")?);
            }
            self.overlay_texture = Some(UploadedOverlay {
                width: region.width,
                height: region.height,
                stride: tight_stride,
                bytes,
                region: PixelRect::new(
                    o.x.saturating_add(region.x),
                    o.y.saturating_add(region.y),
                    region.width,
                    region.height,
                ),
                scale_x,
                scale_y,
                content_bounds: visible,
                attached: true,
            });
            self.stats.overlay_uploads += 1;
            self.stats.last_overlay_upload = region;
        }

        Ok(())
    }

    fn composite_current(&mut self) {
        if self.viewport.is_empty() {
            self.output = None;
            return;
        }
        let Some(frame_tex) = self.frame_texture.as_ref() else {
            self.output = None;
            return;
        };
        let Some(shown_frame) = self.shown.frame.as_deref() else {
            self.output = None;
            return;
        };

        let vw = self.viewport.width as usize;
        let vh = self.viewport.height as usize;
        let Some(out_stride) = vw.checked_mul(4) else {
            return;
        };
        let Some(out_bytes) = out_stride.checked_mul(vh) else {
            return;
        };
        let mut bgra = vec![0u8; out_bytes];
        for px in bgra.as_chunks_mut::<4>().0 {
            px[3] = 255;
        }

        let target = self.frame_rect();
        let whole = RectF::new(
            0.0,
            0.0,
            shown_frame.width as f64,
            shown_frame.height as f64,
        );
        let source = if self.source_rect.is_empty() {
            whole
        } else {
            self.source_rect
        };

        if !target.is_empty() && !source.is_empty() {
            let tx0 = (target.x.floor() as isize).clamp(0, vw as isize) as usize;
            let ty0 = (target.y.floor() as isize).clamp(0, vh as isize) as usize;
            let tx1 = (target.right().ceil() as isize).clamp(tx0 as isize, vw as isize) as usize;
            let ty1 = (target.bottom().ceil() as isize).clamp(ty0 as isize, vh as isize) as usize;

            for py in ty0..ty1 {
                let fy = (py as f64 + 0.5 - target.y) / target.height;
                if !(0.0..1.0).contains(&fy) {
                    continue;
                }
                let sy = source.y + fy * source.height;
                let row_off = py * out_stride;
                for px in tx0..tx1 {
                    let fx = (px as f64 + 0.5 - target.x) / target.width;
                    if !(0.0..1.0).contains(&fx) {
                        continue;
                    }
                    let sx = source.x + fx * source.width;
                    let sample = sample_frame_texel(frame_tex, sx, sy);
                    let at = row_off + px * 4;
                    bgra[at..at + 4].copy_from_slice(&sample);
                }
            }

            if let Some(ov) = self.overlay_texture.as_ref().filter(|o| o.attached) {
                let r = ov.region;
                let region_f = RectF::new(
                    r.x as f64 * ov.scale_x,
                    r.y as f64 * ov.scale_y,
                    r.width as f64 * ov.scale_x,
                    r.height as f64 * ov.scale_y,
                );
                let visible = region_f.intersect(source);
                if !visible.is_empty() {
                    let scale_tx = target.width / source.width;
                    let scale_ty = target.height / source.height;
                    let dst_rect = RectF::new(
                        target.x + (visible.x - source.x) * scale_tx,
                        target.y + (visible.y - source.y) * scale_ty,
                        visible.width * scale_tx,
                        visible.height * scale_ty,
                    );
                    let src_rect = RectF::new(
                        (visible.x - region_f.x) / ov.scale_x,
                        (visible.y - region_f.y) / ov.scale_y,
                        visible.width / ov.scale_x,
                        visible.height / ov.scale_y,
                    );
                    let ox0 = (dst_rect.x.floor() as isize).clamp(0, vw as isize) as usize;
                    let oy0 = (dst_rect.y.floor() as isize).clamp(0, vh as isize) as usize;
                    let ox1 = (dst_rect.right().ceil() as isize).clamp(ox0 as isize, vw as isize)
                        as usize;
                    let oy1 = (dst_rect.bottom().ceil() as isize).clamp(oy0 as isize, vh as isize)
                        as usize;

                    for py in oy0..oy1 {
                        let v = (py as f64 + 0.5 - dst_rect.y) / dst_rect.height;
                        if !(0.0..1.0).contains(&v) {
                            continue;
                        }
                        let sy = src_rect.y + v * src_rect.height;
                        let row_off = py * out_stride;
                        for px in ox0..ox1 {
                            let u = (px as f64 + 0.5 - dst_rect.x) / dst_rect.width;
                            if !(0.0..1.0).contains(&u) {
                                continue;
                            }
                            let sx = src_rect.x + u * src_rect.width;
                            let opx = sample_overlay_bilinear(ov, sx, sy);
                            if opx[3] == 0 && opx[0] == 0 && opx[1] == 0 && opx[2] == 0 {
                                continue;
                            }
                            let at = row_off + px * 4;
                            let inv = 255 - u32::from(opx[3]);
                            for c in 0..3 {
                                let dst = u32::from(bgra[at + c]);
                                bgra[at + c] =
                                    (u32::from(opx[c]) + (dst * inv + 127) / 255).min(255) as u8;
                            }
                        }
                    }
                }
            }
        }

        self.output = Some(PresentedImage {
            width: self.viewport.width as u32,
            height: self.viewport.height as u32,
            stride: out_stride,
            bgra,
        });
    }
}

impl Drop for VideoPresenter {
    fn drop(&mut self) {
        if let Some(sub) = self.pending.take() {
            (sub.done)(PresentResult {
                generation: sub.presentation.generation,
                outcome: PresentOutcome::Error,
                stage: PresentStage::Submitted,
                message: "the presenter was destroyed".to_owned(),
            });
        }
    }
}

impl PresenterPort for VideoPresenter {
    fn present(&mut self, presentation: Presentation, done: Box<dyn FnOnce(PresentResult) + Send>) {
        if let Some(err) = layout_error(&presentation) {
            done(PresentResult {
                generation: presentation.generation,
                outcome: PresentOutcome::Error,
                stage: PresentStage::Submitted,
                message: err.to_owned(),
            });
            return;
        }
        if let Some(prev) = self.pending.take() {
            (prev.done)(PresentResult {
                generation: prev.presentation.generation,
                outcome: PresentOutcome::Superseded,
                stage: PresentStage::Submitted,
                message: String::new(),
            });
        }
        self.render_cost = presentation.overlay.as_ref().map(|o| o.cost);
        if let Some(frame) = presentation.frame.as_deref() {
            self.frame_size = SizeI::new(frame.width as i32, frame.height as i32);
        }
        self.pixel_aspect = presentation.transform.pixel_aspect;
        self.pending = Some(Submission {
            presentation,
            done,
            surface_epoch: self.surface_epoch,
        });
        self.update_screen_size();
    }

    fn converts_ycbcr(&self) -> bool {
        self.caps.supports_ycbcr_planes
    }
}

fn sample_frame_texel(tex: &UploadedFrame, sx: f64, sy: f64) -> [u8; 4] {
    match tex {
        UploadedFrame::Bgra {
            width,
            height,
            stride,
            bytes,
        } => {
            let x = (sx.floor() as isize).clamp(0, *width as isize - 1) as usize;
            let y = (sy.floor() as isize).clamp(0, *height as isize - 1) as usize;
            let off = y * *stride + x * 4;
            [bytes[off], bytes[off + 1], bytes[off + 2], 255]
        }
        UploadedFrame::Planar { layout, bytes } => {
            let x = (sx.floor() as isize).clamp(0, layout.width as isize - 1) as usize;
            let y = (sy.floor() as isize).clamp(0, layout.height as isize - 1) as usize;
            let luma = bytes[layout.offsets[0] + y * layout.strides[0] + x];
            let cx = x / 2;
            let cy = if layout.kind.full_height_chroma() {
                y
            } else {
                y / 2
            };
            let (u, v) = if layout.kind.is_interleaved() {
                let pair = layout.offsets[1] + cy * layout.strides[1] + cx * 2;
                (bytes[pair], bytes[pair + 1])
            } else {
                let u = bytes[layout.offsets[1] + cy * layout.strides[1] + cx];
                let v = bytes[layout.offsets[2] + cy * layout.strides[2] + cx];
                (u, v)
            };
            yuv_pixel_to_bgra(layout.matrix, luma, u, v)
        }
    }
}

fn sample_overlay_bilinear(ov: &UploadedOverlay, sx: f64, sy: f64) -> [u8; 4] {
    if ov.width <= 0 || ov.height <= 0 {
        return [0; 4];
    }
    let gx = (sx - 0.5).clamp(0.0, (ov.width - 1) as f64);
    let gy = (sy - 0.5).clamp(0.0, (ov.height - 1) as f64);
    let x0 = gx.floor() as usize;
    let y0 = gy.floor() as usize;
    let x1 = (x0 + 1).min(ov.width as usize - 1);
    let y1 = (y0 + 1).min(ov.height as usize - 1);
    let fx = gx - x0 as f64;
    let fy = gy - y0 as f64;

    let p00 = y0 * ov.stride + x0 * 4;
    let p10 = y0 * ov.stride + x1 * 4;
    let p01 = y1 * ov.stride + x0 * 4;
    let p11 = y1 * ov.stride + x1 * 4;

    let mut out = [0u8; 4];
    for c in 0..4 {
        let top = f64::from(ov.bytes[p00 + c]) * (1.0 - fx) + f64::from(ov.bytes[p10 + c]) * fx;
        let bot = f64::from(ov.bytes[p01 + c]) * (1.0 - fx) + f64::from(ov.bytes[p11 + c]) * fx;
        let val = top * (1.0 - fy) + bot * fy;
        out[c] = val.round().clamp(0.0, 255.0) as u8;
    }
    out
}

/// Convenience helper returning the standard YUV matrix for a color space and range.
pub fn yuv_matrix(space: YuvSpace, full_range: bool) -> YuvMatrix {
    YuvMatrix::for_space(space, full_range)
}
