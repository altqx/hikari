use gpui::{
    AnyView, Bounds, Context, EventEmitter, Pixels, Point, Render, SharedString, Size, Window,
    WindowId, div, prelude::*, px,
};
use hikari_document::LineId;
use hikari_theme::ThemeMetrics;

use crate::occlusion::{
    OcclusionId, OcclusionRegion, acquire_global_occlusion, release_global_occlusion,
    update_global_occlusion,
};
use crate::theme_bridge::{active_theme, colour_to_rgba};

/// Target anchor for an inline floating overlay (such as InlineAiBar, spell suggestions, or quick fixes).
#[derive(Debug, Clone, PartialEq)]
pub enum InlineAnchorTarget {
    EditBox {
        line: LineId,
        byte_offset: usize,
        rect: Bounds<Pixels>,
    },
    GridRow {
        line: LineId,
        column: Option<SharedString>,
        rect: Bounds<Pixels>,
    },
    ViewportRect(Bounds<Pixels>),
}

impl InlineAnchorTarget {
    pub fn rect(&self) -> Bounds<Pixels> {
        match self {
            Self::EditBox { rect, .. } | Self::GridRow { rect, .. } | Self::ViewportRect(rect) => {
                *rect
            }
        }
    }
}

/// Preferred side of the anchor rectangle where an inline overlay is placed.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum InlineOverlayPlacement {
    Below,
    Above,
    #[default]
    Auto,
}

/// Specification for opening an inline overlay inside [`InlineOverlayHost`].
pub struct InlineOverlaySpec {
    pub id: String,
    pub anchor: InlineAnchorTarget,
    pub placement: InlineOverlayPlacement,
    pub preferred_size: Size<Pixels>,
    pub dismissible_with_escape: bool,
    pub body: AnyView,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InlineOverlayEvent {
    Opened(String),
    AnchorUpdated(String),
    Closed(String),
}

/// Computes viewport-clamped bounds for an inline overlay anchored to `anchor_rect`.
pub fn compute_inline_overlay_bounds(
    anchor_rect: Bounds<Pixels>,
    preferred_size: Size<Pixels>,
    placement: InlineOverlayPlacement,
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

    let raw_y = match placement {
        InlineOverlayPlacement::Below => below_y,
        InlineOverlayPlacement::Above => above_y,
        InlineOverlayPlacement::Auto => {
            if fits_below || !fits_above {
                below_y
            } else {
                above_y
            }
        }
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

impl EventEmitter<InlineOverlayEvent> for InlineOverlayHost {}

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

    pub fn active_anchor(&self) -> Option<&InlineAnchorTarget> {
        self.active.as_ref().map(|spec| &spec.anchor)
    }

    pub fn active_bounds(&self) -> Option<Bounds<Pixels>> {
        self.last_bounds
    }

    pub fn open(&mut self, spec: InlineOverlaySpec, cx: &mut Context<Self>) {
        if let Some(prev) = self.active.take() {
            release_global_occlusion(&mut self.occlusion_id, cx);
            cx.emit(InlineOverlayEvent::Closed(prev.id));
        }
        let id = spec.id.clone();
        let initial_bounds = Bounds {
            origin: spec.anchor.rect().origin,
            size: spec.preferred_size,
        };
        self.last_bounds = Some(initial_bounds);
        self.occlusion_id =
            acquire_global_occlusion(self.window_id, OcclusionRegion::Rect(initial_bounds), cx);
        self.active = Some(spec);
        cx.emit(InlineOverlayEvent::Opened(id));
        cx.notify();
    }

    pub fn update_anchor(
        &mut self,
        id: &str,
        anchor: InlineAnchorTarget,
        cx: &mut Context<Self>,
    ) -> bool {
        let Some(spec) = self.active.as_mut() else {
            return false;
        };
        if spec.id != id {
            return false;
        }
        spec.anchor = anchor;
        let approx = Bounds {
            origin: spec.anchor.rect().origin,
            size: spec.preferred_size,
        };
        self.last_bounds = Some(approx);
        update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(approx), cx);
        cx.emit(InlineOverlayEvent::AnchorUpdated(spec.id.clone()));
        cx.notify();
        true
    }

    pub fn close(&mut self, cx: &mut Context<Self>) -> bool {
        let Some(prev) = self.active.take() else {
            return false;
        };
        self.last_bounds = None;
        release_global_occlusion(&mut self.occlusion_id, cx);
        cx.emit(InlineOverlayEvent::Closed(prev.id));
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

    pub fn dismiss_escape(&mut self, cx: &mut Context<Self>) -> bool {
        if self
            .active
            .as_ref()
            .is_some_and(|spec| spec.dismissible_with_escape)
        {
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

        let bounds = compute_inline_overlay_bounds(
            spec.anchor.rect(),
            spec.preferred_size,
            spec.placement,
            window.viewport_size(),
        );
        if self.occlusion_id.is_none() {
            self.occlusion_id =
                acquire_global_occlusion(Some(win_id), OcclusionRegion::Rect(bounds), cx);
        } else if self.last_bounds != Some(bounds) {
            update_global_occlusion(self.occlusion_id, OcclusionRegion::Rect(bounds), cx);
        }
        self.last_bounds = Some(bounds);

        let theme = active_theme(cx);
        let roles = theme.roles;
        let raised = colour_to_rgba(roles.raised());
        let border = colour_to_rgba(roles.line());
        let text = colour_to_rgba(roles.text());

        div()
            .absolute()
            .left(bounds.origin.x)
            .top(bounds.origin.y)
            .w(bounds.size.width)
            .min_h(bounds.size.height)
            .bg(raised)
            .border_1()
            .border_color(border)
            .rounded(px(ThemeMetrics::POPUP_RADIUS))
            .text_color(text)
            .child(spec.body.clone())
    }
}
