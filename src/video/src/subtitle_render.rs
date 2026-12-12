use crate::overlay::{OverlayFrame, OverlaySize, PixelRect, RenderError, RenderSnapshot};
use std::path::PathBuf;

/// Subtitle renderer interface supporting full-frame, viewport-scaled, and zoomed-window renders.
pub trait SubtitleRendererPort: Send {
    fn prepare(&mut self, snapshot: RenderSnapshot) -> Result<u64, RenderError>;

    fn render(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
    ) -> Result<OverlayFrame, RenderError>;

    fn render_scaled(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
    ) -> Result<OverlayFrame, RenderError> {
        let _ = (width, height);
        self.render(time_us, video_width, video_height)
    }

    fn render_window(
        &mut self,
        time_us: i64,
        width: i32,
        height: i32,
        video_width: i32,
        video_height: i32,
        window: PixelRect,
    ) -> Result<OverlayFrame, RenderError> {
        let _ = window;
        if width == video_width && height == video_height {
            self.render(time_us, width, height)
        } else {
            self.render_scaled(time_us, width, height, video_width, video_height)
        }
    }
}

pub fn render_overlay<R: SubtitleRendererPort + ?Sized>(
    renderer: &mut R,
    time_us: i64,
    size: OverlaySize,
) -> Result<OverlayFrame, RenderError> {
    if !size.window.is_empty() {
        renderer.render_window(
            time_us,
            size.width,
            size.height,
            size.video_width,
            size.video_height,
            size.window,
        )
    } else if !size.scaled() {
        renderer.render(time_us, size.video_width, size.video_height)
    } else {
        renderer.render_scaled(
            time_us,
            size.width,
            size.height,
            size.video_width,
            size.video_height,
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubtitleDirtyRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

impl SubtitleDirtyRect {
    pub const EMPTY: Self = Self {
        x: 0,
        y: 0,
        width: 0,
        height: 0,
    };

    pub const fn is_empty(self) -> bool {
        self.width == 0 || self.height == 0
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
        Self {
            x: x0,
            y: y0,
            width: x1 - x0,
            height: y1 - y0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SubtitleRenderCost {
    pub events: u32,
    pub images: u32,
    pub area: u64,
    pub blurred: u32,
    pub vector_clips: u32,
    pub render_ms: f64,
    pub count_ms: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum SubtitleRenderStatus {
    Unchanged,
    Empty {
        cleared_rect: Option<SubtitleDirtyRect>,
    },
    Rendered {
        drawn_bounds: SubtitleDirtyRect,
        upload_rect: SubtitleDirtyRect,
        image_count: usize,
        cost: Option<SubtitleRenderCost>,
    },
}

#[derive(Clone, Debug)]
pub struct SubtitleRenderConfig {
    pub frame_width: u32,
    pub frame_height: u32,
    pub storage_width: u32,
    pub storage_height: u32,
    pub par: f64,
    pub bitmap_cache_mib: u32,
    pub glyph_cache_max: u32,
    pub fonts_dir: Option<PathBuf>,
    pub extra_font_dirs: Vec<PathBuf>,
    pub window: Option<SubtitleDirtyRect>,
    pub system_fonts: bool,
    pub default_family: Option<String>,
    pub count_cost: bool,
}

impl Default for SubtitleRenderConfig {
    fn default() -> Self {
        Self {
            frame_width: 0,
            frame_height: 0,
            storage_width: 0,
            storage_height: 0,
            par: 1.0,
            bitmap_cache_mib: 128,
            glyph_cache_max: 0,
            fonts_dir: None,
            extra_font_dirs: Vec::new(),
            window: None,
            system_fonts: true,
            default_family: None,
            count_cost: false,
        }
    }
}

pub struct SubtitleSurface<'a> {
    pub width: u32,
    pub height: u32,
    pub stride_bytes: usize,
    pub rgba8_premul: &'a mut [u8],
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SubtitleAtlasQuad {
    pub dst_x: i32,
    pub dst_y: i32,
    pub width: i32,
    pub height: i32,
    pub atlas_x: i32,
    pub atlas_y: i32,
    pub page: i32,
    pub color: u32,
}

#[derive(Clone, Debug, Default)]
pub struct SubtitleAtlas {
    pub page_width: u32,
    pub page_height: u32,
    pub page_count: u32,
    pub r8_coverage: Vec<u8>,
    pub quads: Vec<SubtitleAtlasQuad>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SubtitleAtlasStatus {
    Unchanged,
    Empty,
    Packed {
        pixels_changed: bool,
        instances_changed: bool,
        quad_count: usize,
    },
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontDiagnostic {
    pub requested_family: String,
    pub selected_family: String,
    pub selected_path: Option<PathBuf>,
    pub selected_index: i32,
    pub weight: i32,
    pub italic: bool,
    pub from_memory: bool,
    pub simulated_bold: bool,
    pub simulated_italic: bool,
    pub missing_glyphs: u32,
}
