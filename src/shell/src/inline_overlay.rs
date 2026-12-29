use gpui::{
    AnyView, Bounds, Context, Pixels, Point, Render, Size, Window, WindowId, anchored, deferred,
    div, prelude::*, px,
};

use crate::controls::{ControlColours, popover_surface, rgba};
use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};

/// Specification for opening an inline overlay inside [`InlineOverlayHost`].
pub struct InlineOverlaySpec {
    pub id: String,
    pub anchor: Bounds<Pixels>,
    pub preferred_size: Size<Pixels>,
    pub body: AnyView,
}

/// Computes viewport-clamped bounds for an inline overlay anchored to `anchor_rect`.
pub fn compute_inline_overlay_bounds(
    anchor_rect: Bounds<Pixels>,
    preferred_size: Size<Pixels>,
    viewport: Size<Pixels>,
) -> Bounds<Pixels> {
    let margin = px(4.0);
    let gap = px(4.0);
    let width = preferred_size
        .width
        .min((viewport.width - margin * 2.0).max(px(1.0)));
    let height = preferred_size
        .height
        .min((viewport.height - margin * 2.0).max(px(1.0)));

    let below_y = anchor_rect.origin.y + anchor_rect.size.height + gap;
    let above_y = anchor_rect.origin.y - height - gap;
    let fits_below = below_y + height + margin <= viewport.height;
    let fits_above = above_y >= margin;

    let raw_y = if fits_below || !fits_above {
        below_y
    } else {
        above_y
    };

    let max_x = (viewport.width - width - margin).max(margin);
    let max_y = (viewport.height - height - margin).max(margin);
    Bounds {
        origin: Point {
            x: anchor_rect.origin.x.clamp(margin, max_x),
            y: raw_y.clamp(margin, max_y),
        },
        size: Size { width, height },
    }
}

/// Per-window host for one active inline overlay anchored to the edit box, Grid, or viewport.
pub struct InlineOverlayHost {
    active: Option<InlineOverlaySpec>,
    window_id: Option<WindowId>,
    occlusion_id: Option<OcclusionId>,
    last_bounds: Option<Bounds<Pixels>>,
}

impl Default for InlineOverlayHost {
    fn default() -> Self {
        Self::new()
    }
}

impl InlineOverlayHost {
    pub fn new() -> Self {
        Self {
            active: None,
            window_id: None,
            occlusion_id: None,
            last_bounds: None,
        }
    }

    pub fn bind_window(&mut self, window_id: WindowId) {
        self.window_id = Some(window_id);
    }

    pub fn is_open(&self) -> bool {
        self.active.is_some()
    }

    pub fn active_id(&self) -> Option<&str> {
        self.active.as_ref().map(|spec| spec.id.as_str())
    }

    pub fn open(&mut self, spec: InlineOverlaySpec, cx: &mut Context<Self>) {
        if self.active.is_some() {
            release_global_occlusion(&mut self.occlusion_id, cx);
        }
        let initial_bounds = Bounds {
            origin: spec.anchor.origin,
            size: spec.preferred_size,
        };
        self.last_bounds = Some(initial_bounds);
        self.occlusion_id =
            acquire_global_occlusion(self.window_id, OcclusionRegion::Rect(initial_bounds), cx);
        self.active = Some(spec);
        cx.notify();
    }

    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        if self.active.take().is_none() {
            return false;
        }
        self.last_bounds = None;
        release_global_occlusion(&mut self.occlusion_id, cx);
        cx.notify();
        true
    }

    pub fn close_by_id(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        if self.active_id() == Some(id) {
            self.close(cx)
        } else {
            false
        }
    }
}

impl Render for InlineOverlayHost {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let win_id = window.window_handle().window_id();
        if self.window_id.is_none() {
            self.window_id = Some(win_id);
        }
        let Some(spec) = &self.active else {
            return div();
        };

        let bounds =
            compute_inline_overlay_bounds(spec.anchor, spec.preferred_size, window.viewport_size());
        if self.occlusion_id.is_none() {
            self.occlusion_id =
                acquire_global_occlusion(Some(win_id), OcclusionRegion::Rect(bounds), cx);
        } else if self.last_bounds != Some(bounds) {
            update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(bounds), cx);
        }
        self.last_bounds = Some(bounds);

        let colours = ControlColours::active(cx);
        div().child(
            deferred(
                anchored().position(bounds.origin).child(
                    popover_surface(&colours)
                        .occlude()
                        .w(bounds.size.width)
                        .min_h(bounds.size.height)
                        .text_color(rgba(colours.text))
                        .child(spec.body.clone()),
                ),
            )
            .with_priority(1),
        )
    }
}
