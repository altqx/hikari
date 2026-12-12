use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

const MAX_OVERLAY_WIDTH: f64 = 7680.0;
const MAX_OVERLAY_HEIGHT: f64 = 4320.0;
const PAN_MARGIN: i32 = 128;
const RECENT_MERGE_WINDOW: usize = 4;
const KEPT_BUFFERS: usize = 4;

static FONT_RELOADS: AtomicU64 = AtomicU64::new(0);

/// Increments the global font-reload counter so renderers rebuild their font config on next prepare.
pub fn reload_subtitle_fonts() {
    FONT_RELOADS.fetch_add(1, Ordering::Relaxed);
}

/// Returns the current global font-reload generation.
pub fn subtitle_fonts_reloads() -> u64 {
    FONT_RELOADS.load(Ordering::Relaxed)
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PixelRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

impl PixelRect {
    pub const EMPTY: Self = Self {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    pub const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub const fn area(self) -> i64 {
        if self.is_empty() {
            0
        } else {
            self.width as i64 * self.height as i64
        }
    }

    pub fn unite(self, other: Self) -> Self {
        if self.is_empty() {
            return other;
        }
        if other.is_empty() {
            return self;
        }
        let x0 = self.x.min(other.x);
        let y0 = self.y.min(other.y);
        let x1 = (self.x + self.width).max(other.x + other.width);
        let y1 = (self.y + self.height).max(other.y + other.height);
        Self::new(x0, y0, x1 - x0, y1 - y0)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelOrder {
    Bgra,
    Rgba,
}

/// Shared, immutable premultiplied pixel buffer with value equality and buffer-identity inspection.
#[derive(Clone, Debug, Default)]
pub struct OverlayPixels {
    bytes: Option<Arc<Vec<u8>>>,
}

impl OverlayPixels {
    pub fn from_arc(bytes: Arc<Vec<u8>>) -> Self {
        Self { bytes: Some(bytes) }
    }

    pub fn from_vec(bytes: Vec<u8>) -> Self {
        Self {
            bytes: Some(Arc::new(bytes)),
        }
    }

    pub fn as_slice(&self) -> &[u8] {
        self.bytes.as_deref().map_or(&[], Vec::as_slice)
    }

    pub fn len(&self) -> usize {
        self.as_slice().len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn as_ptr(&self) -> *const u8 {
        self.as_slice().as_ptr()
    }

    /// True when both values share the same backing allocation.
    pub fn same_buffer(&self, other: &Self) -> bool {
        match (&self.bytes, &other.bytes) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            _ => false,
        }
    }

    pub fn assign(&mut self, count: usize, value: u8) {
        self.bytes = Some(Arc::new(vec![value; count]));
    }

    pub fn resize(&mut self, count: usize) {
        let src = self.as_slice();
        let keep = count.min(src.len());
        let mut next = vec![0u8; count];
        next[..keep].copy_from_slice(&src[..keep]);
        self.bytes = Some(Arc::new(next));
    }
}

impl PartialEq for OverlayPixels {
    fn eq(&self, other: &Self) -> bool {
        self.as_slice() == other.as_slice()
    }
}

impl Eq for OverlayPixels {}

impl From<Vec<u8>> for OverlayPixels {
    fn from(bytes: Vec<u8>) -> Self {
        Self::from_vec(bytes)
    }
}

impl From<&[u8]> for OverlayPixels {
    fn from(bytes: &[u8]) -> Self {
        Self::from_vec(bytes.to_vec())
    }
}

/// Tracks drawn rectangles in a pooled overlay buffer and zeros only those areas on reuse.
#[derive(Clone, Debug, Default)]
pub struct DrawnBoxes {
    boxes: Vec<PixelRect>,
}

impl DrawnBoxes {
    pub fn add(&mut self, rect: PixelRect) {
        if rect.is_empty() {
            return;
        }
        let from = self.boxes.len().saturating_sub(RECENT_MERGE_WINDOW);
        for i in (from..self.boxes.len()).rev() {
            let merged = self.boxes[i].unite(rect);
            if merged.area() <= self.boxes[i].area() + rect.area() {
                self.boxes[i] = merged;
                return;
            }
        }
        self.boxes.push(rect);
    }

    pub fn clear(&mut self) {
        self.boxes.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.boxes.is_empty()
    }

    pub fn boxes(&self) -> &[PixelRect] {
        &self.boxes
    }

    pub fn zero(&self, pixels: &mut [u8], stride: usize) {
        for &rect in &self.boxes {
            if rect.is_empty() || rect.x < 0 || rect.y < 0 {
                continue;
            }
            let x_byte = rect.x as usize * 4;
            let row_bytes = rect.width as usize * 4;
            for y in rect.y..(rect.y + rect.height) {
                let start = y as usize * stride + x_byte;
                let end = start + row_bytes;
                if end <= pixels.len() {
                    pixels[start..end].fill(0);
                }
            }
        }
    }
}

pub struct PooledOverlayBuffer {
    pub bytes: Arc<Vec<u8>>,
    pub drawn: DrawnBoxes,
    pub width: i32,
    pub height: i32,
}

impl PooledOverlayBuffer {
    /// Returns a mutable slice of the backing pixels; only valid when uniquely owned.
    pub fn pixels_mut(&mut self) -> &mut [u8] {
        Arc::get_mut(&mut self.bytes)
            .expect("pooled overlay buffer must be uniquely owned when acquired")
            .as_mut_slice()
    }
}

/// Pool of up to 4 reusable overlay pixel buffers rounded to 64-pixel blocks.
#[derive(Default)]
pub struct OverlayBuffers {
    buffers: Vec<PooledOverlayBuffer>,
    width: i32,
    height: i32,
    shown_valid: bool,
    fresh: u64,
}

impl OverlayBuffers {
    pub fn set_size(&mut self, width: i32, height: i32) -> bool {
        if width == self.width && height == self.height {
            return false;
        }
        self.width = width;
        self.height = height;
        self.shown_valid = false;
        let bytes = self.stride() * height.max(0) as usize;
        self.buffers.retain(|b| b.bytes.capacity() / 4 <= bytes);
        true
    }

    pub fn acquire(&mut self) -> &mut PooledOverlayBuffer {
        let stride = self.stride();
        let (buf, needs_clear) = self.acquire_raw();
        if needs_clear {
            let vec = Arc::get_mut(&mut buf.bytes).expect("uniquely owned pooled buffer");
            buf.drawn.zero(vec.as_mut_slice(), stride);
            buf.drawn.clear();
        }
        buf
    }

    /// Acquires a pooled buffer, returning `(buffer, has_dirty_boxes)`.
    /// When `has_dirty_boxes` is true, the caller must clear `buffer.drawn.boxes()` before
    /// reusing the buffer and then clear `buffer.drawn` for the new frame.
    pub fn acquire_raw(&mut self) -> (&mut PooledOverlayBuffer, bool) {
        self.shown_valid = true;
        let stride = self.stride();
        let bytes = stride * self.height.max(0) as usize;
        if let Some(pos) = self
            .buffers
            .iter()
            .position(|b| Arc::strong_count(&b.bytes) == 1 && b.bytes.capacity() >= bytes)
        {
            self.buffers[pos..].rotate_left(1);
            let buf = self.buffers.last_mut().expect("non-empty buffer pool");
            let same_dims = buf.width == self.width && buf.height == self.height;
            if !same_dims {
                let vec = Arc::get_mut(&mut buf.bytes).expect("uniquely owned pooled buffer");
                vec.resize(bytes, 0);
                vec.fill(0);
                buf.width = self.width;
                buf.height = self.height;
                buf.drawn.clear();
                return (buf, false);
            }
            let has_dirty = !buf.drawn.is_empty();
            return (buf, has_dirty);
        }

        if self.buffers.len() >= KEPT_BUFFERS {
            let evict = self
                .buffers
                .iter()
                .position(|b| Arc::strong_count(&b.bytes) == 1)
                .unwrap_or(0);
            self.buffers.remove(evict);
        }

        let round_blocks = |n: i32| ((n.max(0) as usize).div_ceil(64)) * 64;
        let cap = round_blocks(self.width) * 4 * round_blocks(self.height);
        let mut vec = Vec::with_capacity(cap.max(bytes));
        vec.resize(bytes, 0);
        self.fresh += 1;
        self.buffers.push(PooledOverlayBuffer {
            bytes: Arc::new(vec),
            drawn: DrawnBoxes::default(),
            width: self.width,
            height: self.height,
        });
        (self.buffers.last_mut().expect("pushed buffer"), false)
    }

    pub fn shown(&self) -> Option<&PooledOverlayBuffer> {
        if self.shown_valid {
            self.buffers.last()
        } else {
            None
        }
    }

    pub fn count(&self) -> usize {
        self.buffers.len()
    }

    pub fn stride(&self) -> usize {
        self.width.max(0) as usize * 4
    }

    pub fn fresh(&self) -> u64 {
        self.fresh
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScreenView {
    pub width: i32,
    pub height: i32,
    pub visible: PixelRect,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct OverlaySize {
    pub width: i32,
    pub height: i32,
    pub video_width: i32,
    pub video_height: i32,
    pub window: PixelRect,
}

impl OverlaySize {
    pub const fn scaled(self) -> bool {
        self.width != self.video_width || self.height != self.video_height
    }
}

/// Computes the overlay raster size and optional zoomed pan window for `video_width` x `video_height`.
pub fn overlay_size_for(
    video_width: i32,
    video_height: i32,
    screen: Option<ScreenView>,
) -> OverlaySize {
    let mut size = OverlaySize {
        width: video_width,
        height: video_height,
        video_width,
        video_height,
        window: PixelRect::EMPTY,
    };
    let Some(screen) = screen else {
        return size;
    };
    if screen.width <= 0 || screen.height <= 0 || video_width <= 0 || video_height <= 0 {
        return size;
    }
    let fit = 1.0_f64
        .min(MAX_OVERLAY_WIDTH / screen.width as f64)
        .min(MAX_OVERLAY_HEIGHT / screen.height as f64);
    size.width = ((screen.width as f64 * fit + 0.5) as i32).max(1);
    size.height = ((screen.height as f64 * fit + 0.5) as i32).max(1);
    let v = screen.visible;
    if v.is_empty() {
        return size;
    }
    let x0 = ((v.x as f64 * fit).floor() as i32 - PAN_MARGIN).max(0);
    let y0 = ((v.y as f64 * fit).floor() as i32 - PAN_MARGIN).max(0);
    let x1 = (((v.x + v.width) as f64 * fit).ceil() as i32 + PAN_MARGIN).min(size.width);
    let y1 = (((v.y + v.height) as f64 * fit).ceil() as i32 + PAN_MARGIN).min(size.height);
    if x1 <= x0 || y1 <= y0 || (x0 == 0 && y0 == 0 && x1 == size.width && y1 == size.height) {
        return size;
    }
    size.window = PixelRect::new(x0, y0, x1 - x0, y1 - y0);
    size
}

#[derive(Clone, Debug)]
pub struct FontLease {
    pub family: String,
    pub bytes: Arc<Vec<u8>>,
}

#[derive(Clone, Debug)]
pub struct RenderSnapshot {
    pub script: Vec<u8>,
    pub fonts: Vec<FontLease>,
    pub default_family: String,
    pub system_fonts: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderCost {
    pub milliseconds: f64,
    pub count_milliseconds: f64,
    pub counted: bool,
    pub events: i32,
    pub images: i32,
    pub area: i64,
    pub blurred: i32,
    pub vector_clips: i32,
}

#[derive(Clone, Debug, Default)]
pub struct OverlayFrame {
    pub width: i32,
    pub height: i32,
    pub stride: usize,
    pub pixels: OverlayPixels,
    pub x: i32,
    pub y: i32,
    pub whole_width: i32,
    pub whole_height: i32,
    pub changed: Vec<PixelRect>,
    pub bounds: Option<PixelRect>,
    pub empty: bool,
    pub generation: u64,
    pub cost: RenderCost,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RenderError {
    NoSnapshot,
    InvalidInput,
    InvalidSize,
    BackendFailure,
}

/// Returns the non-transparent bounding box of `overlay`, preferring renderer-supplied bounds.
pub fn overlay_bounds(overlay: &OverlayFrame) -> Option<PixelRect> {
    if overlay.empty || overlay.width <= 0 || overlay.height <= 0 {
        return None;
    }
    if let Some(b) = overlay.bounds {
        let x0 = b.x.clamp(0, overlay.width);
        let y0 = b.y.clamp(0, overlay.height);
        let x1 = (b.x + b.width).clamp(x0, overlay.width);
        let y1 = (b.y + b.height).clamp(y0, overlay.height);
        let clamped = PixelRect::new(x0, y0, x1 - x0, y1 - y0);
        return (!clamped.is_empty()).then_some(clamped);
    }
    let pixels = overlay.pixels.as_slice();
    if pixels.is_empty() {
        return None;
    }
    let mut x0 = overlay.width;
    let mut y0 = overlay.height;
    let mut x1 = 0;
    let mut y1 = 0;
    for y in 0..overlay.height {
        let row = &pixels[y as usize * overlay.stride..];
        let mut row_x0 = overlay.width;
        let mut row_x1 = 0;
        for x in 0..overlay.width {
            if row[x as usize * 4 + 3] != 0 {
                if row_x0 == overlay.width {
                    row_x0 = x;
                }
                row_x1 = x + 1;
            }
        }
        if row_x1 > row_x0 {
            x0 = x0.min(row_x0);
            x1 = x1.max(row_x1);
            y0 = y0.min(y);
            y1 = y + 1;
        }
    }
    (x1 > x0).then_some(PixelRect::new(x0, y0, x1 - x0, y1 - y0))
}

#[inline]
pub const fn div255_round(x: u32) -> u32 {
    let v = x + 128;
    (v + (v >> 8)) >> 8
}

/// Pure-Rust reference implementation of libass coverage blending into premultiplied pixels.
#[allow(clippy::too_many_arguments)]
pub fn blend_ass_bitmap_plain(
    dst: &mut [u8],
    dst_stride: usize,
    src: &[u8],
    src_stride: usize,
    width: usize,
    height: usize,
    color: u32,
    order: PixelOrder,
) {
    let opacity = 255 - (color & 0xff);
    if width == 0 || height == 0 || opacity == 0 {
        return;
    }
    let r = color >> 24;
    let g = (color >> 16) & 0xff;
    let b = (color >> 8) & 0xff;
    let channels = match order {
        PixelOrder::Bgra => [b, g, r, 255],
        PixelOrder::Rgba => [r, g, b, 255],
    };
    for y in 0..height {
        let row = &mut dst[y * dst_stride..y * dst_stride + width * 4];
        let cover = &src[y * src_stride..y * src_stride + width];
        for (x, &cov) in cover.iter().enumerate() {
            let alpha = div255_round(opacity * cov as u32);
            if alpha == 0 {
                continue;
            }
            let inv = 255 - alpha;
            let px = &mut row[x * 4..x * 4 + 4];
            for c in 0..4 {
                px[c] = div255_round(channels[c] * alpha + px[c] as u32 * inv) as u8;
            }
        }
    }
}

/// Pure-Rust reference implementation of in-place straight-alpha premultiplication and bounds scan.
pub fn premultiply_straight_alpha_plain(
    pixels: &mut [u8],
    width: usize,
    height: usize,
    stride: usize,
) -> PixelRect {
    let mut x0 = width;
    let mut y0 = height;
    let mut x1 = 0usize;
    let mut y1 = 0usize;
    for y in 0..height {
        let row = &mut pixels[y * stride..y * stride + width * 4];
        let mut row_x0 = width;
        let mut row_x1 = 0usize;
        for x in 0..width {
            let px = &mut row[x * 4..x * 4 + 4];
            let a = px[3] as u32;
            if a == 0 {
                px[0] = 0;
                px[1] = 0;
                px[2] = 0;
                continue;
            }
            if row_x0 == width {
                row_x0 = x;
            }
            row_x1 = x + 1;
            if a != 255 {
                for c in &mut px[..3] {
                    *c = ((*c as u32 * a + 127) / 255) as u8;
                }
            }
        }
        if row_x1 > row_x0 {
            x0 = x0.min(row_x0);
            x1 = x1.max(row_x1);
            y0 = y0.min(y);
            y1 = y + 1;
        }
    }
    if x1 <= x0 {
        PixelRect::EMPTY
    } else {
        PixelRect::new(x0 as i32, y0 as i32, (x1 - x0) as i32, (y1 - y0) as i32)
    }
}

/// Pure-Rust reference source-over composite of a premultiplied overlay onto an opaque picture.
pub fn composite_overlay_plain(
    overlay: &OverlayFrame,
    bgra: &mut [u8],
    width: usize,
    height: usize,
    stride: usize,
) {
    if overlay.empty
        || overlay.width as usize != width
        || overlay.height as usize != height
        || overlay.pixels.is_empty()
    {
        return;
    }
    let src_all = overlay.pixels.as_slice();
    for y in 0..height {
        let dst = &mut bgra[y * stride..y * stride + width * 4];
        let src = &src_all[y * overlay.stride..y * overlay.stride + width * 4];
        for x in (0..width * 4).step_by(4) {
            if src[x] == 0 && src[x + 1] == 0 && src[x + 2] == 0 && src[x + 3] == 0 {
                continue;
            }
            let inv = 255u32 - src[x + 3] as u32;
            for c in 0..3 {
                let v = src[x + c] as u32 + (dst[x + c] as u32 * inv + 127) / 255;
                dst[x + c] = v.min(255) as u8;
            }
        }
    }
}
