use crate::overlay::{OverlayFrame, OverlaySize, PixelRect, RenderError, RenderSnapshot};

pub use hikari_seams::{
    FontDiagnostic, ServiceError, SubtitleAtlas, SubtitleAtlasQuad, SubtitleAtlasStatus,
    SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderCost, SubtitleRenderStatus,
    SubtitleRenderer, SubtitleRendererFactory, SubtitleSurface,
};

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

pub const fn dirty_rect_is_empty(rect: SubtitleDirtyRect) -> bool {
    rect.width == 0 || rect.height == 0
}

pub fn dirty_rect_unite(a: SubtitleDirtyRect, b: SubtitleDirtyRect) -> SubtitleDirtyRect {
    if dirty_rect_is_empty(a) {
        return b;
    }
    if dirty_rect_is_empty(b) {
        return a;
    }
    let x0 = a.x.min(b.x);
    let y0 = a.y.min(b.y);
    let x1 = (a.x.saturating_add(a.width)).max(b.x.saturating_add(b.width));
    let y1 = (a.y.saturating_add(a.height)).max(b.y.saturating_add(b.height));
    SubtitleDirtyRect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    }
}
