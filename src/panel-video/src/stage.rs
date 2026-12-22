use std::cell::RefCell;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, BorrowAppContext as _, Bounds, CursorStyle, Element, ElementId, GlobalElementId, Hitbox,
    HitboxBehavior, InspectorElementId, LayoutId, Pixels, Rgba, Style, VideoFrameData, Window,
    fill, point, px, relative, size,
};
use hikari_seams::{Point2D, Rect2D, VideoViewport};
use hikari_settings::WindowId;
use hikari_shell::{VideoOverlayRegistry, WorkspaceHandle};
use hikari_video_panel_fit::Size as FitSize;
use hikari_visual_tools::{Resolution, script_resolution};

use crate::source::{SUBTITLE_SURFACE_ID, VIDEO_SURFACE_ID, VideoFrameSource, VideoSourceMeta};

/// Paint and routing counters recorded by [`VideoStageElement`] for deterministic tests.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct StagePaintStats {
    pub video_paints: usize,
    pub subtitle_paints: usize,
    pub subtitle_skipped: usize,
    pub overlay_paints: usize,
    pub last_video_generation: Option<u64>,
    pub last_subtitle_generation: Option<u64>,
    pub last_subtitle_dirty_rect: Option<[u32; 4]>,
    pub last_cursor: Option<CursorStyle>,
    pub cursor_hidden: bool,
}

/// Mutable stage state shared between [`crate::VideoPanelView`] and [`VideoStageElement`].
#[derive(Debug, Default)]
pub(crate) struct StageShared {
    pub viewport: VideoViewport,
    pub last_pointer: Point2D,
    pub last_stage_size: Option<FitSize>,
    pub pending_snap_stage: Option<FitSize>,
    pub suppress_next_snap: bool,
    pub stats: StagePaintStats,
}

/// Computes the fitted picture rectangle inside `stage` for `aspect_height_over_width`,
/// applying `zoom` around the stage center and logical `pan` offset.
pub fn compute_fitted_image_rect(
    stage: Rect2D,
    aspect_height_over_width: f64,
    zoom: f64,
    pan: Point2D,
) -> Rect2D {
    if !stage.is_valid() || !aspect_height_over_width.is_finite() || aspect_height_over_width <= 0.0
    {
        return Rect2D::default();
    }
    let ratio = aspect_height_over_width as f32;
    let stage_w = stage.width as f32;
    let stage_h = stage.height as f32;
    let fit_h_from_w = stage_w * ratio;
    let (base_w, base_h) = if fit_h_from_w <= stage_h {
        (f64::from(stage_w), f64::from(fit_h_from_w))
    } else {
        (f64::from(stage_h / ratio), f64::from(stage_h))
    };
    let z = if zoom.is_finite() && zoom > 0.0 {
        zoom
    } else {
        1.0
    };
    let width = base_w * z;
    let height = base_h * z;
    let x = stage.x + (stage.width - width) * 0.5 + pan.x;
    let y = stage.y + (stage.height - height) * 0.5 + pan.y;
    Rect2D::new(x, y, width, height)
}

fn shown_script_resolution(shell: WindowId, cx: &App) -> Option<Resolution> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
    let session = workspace.active_session_in(shell)?;
    Some(script_resolution(session.read(cx).document()))
}

pub(crate) struct StagePaintInput {
    pub shell: WindowId,
    pub shared: Rc<RefCell<StageShared>>,
    pub matte: Rgba,
    pub meta: Option<VideoSourceMeta>,
    pub aspect_override: Option<f64>,
    pub zoom: f64,
    pub pan: Point2D,
    pub frame: Option<i64>,
    pub pts_ms: i64,
    pub video_frame: Option<Arc<VideoFrameData>>,
    pub subtitle_frame: Option<Arc<VideoFrameData>>,
    pub source: Option<Arc<dyn VideoFrameSource>>,
    pub force_hide_cursor: bool,
}

/// Custom GPUI [`Element`] painting GPU video (`VideoSurfaceId(1)`), subtitle overlay
/// (`VideoSurfaceId(2)`), and `VideoOverlayRegistry` layers above surface 2.
pub(crate) struct VideoStageElement {
    input: StagePaintInput,
}

impl VideoStageElement {
    pub fn new(input: StagePaintInput) -> Self {
        Self { input }
    }

    fn update_viewport(
        &self,
        bounds: Bounds<Pixels>,
        scale_factor: f32,
        script: Option<Resolution>,
    ) -> (VideoViewport, bool, Option<FitSize>) {
        let stage_rect = Rect2D::new(
            f64::from(bounds.origin.x),
            f64::from(bounds.origin.y),
            f64::from(bounds.size.width),
            f64::from(bounds.size.height),
        );
        let stage_size = if stage_rect.is_valid() {
            Some(FitSize {
                width: stage_rect.width.round().max(1.0) as i32,
                height: stage_rect.height.round().max(1.0) as i32,
            })
        } else {
            None
        };

        let (video_width, video_height, sar_num, sar_den, image_rect) =
            if let Some(meta) = &self.input.meta {
                let aspect = meta
                    .fit_aspect_height_over_width(self.input.aspect_override)
                    .unwrap_or(9.0 / 16.0);
                let img =
                    compute_fitted_image_rect(stage_rect, aspect, self.input.zoom, self.input.pan);
                (meta.width, meta.height, meta.sar_num, meta.sar_den, img)
            } else {
                (0, 0, 1, 1, Rect2D::default())
            };

        let mut shared = self.input.shared.borrow_mut();
        let prev = shared.viewport;
        let next_without_gen = VideoViewport {
            script_width: script.map_or(prev.script_width, |r| f64::from(r.width)),
            script_height: script.map_or(prev.script_height, |r| f64::from(r.height)),
            video_width,
            video_height,
            sar_num,
            sar_den,
            stage_rect,
            image_rect,
            zoom: self.input.zoom,
            pan: self.input.pan,
            scale_factor: scale_factor.max(f32::EPSILON),
            frame: self.input.frame,
            pts_ms: self.input.pts_ms,
            generation: prev.generation,
        };
        let changed = next_without_gen != prev;
        let viewport = if changed {
            VideoViewport {
                generation: prev.generation.saturating_add(1),
                ..next_without_gen
            }
        } else {
            prev
        };
        shared.viewport = viewport;

        let stage_resized = stage_size != shared.last_stage_size;
        if stage_resized {
            shared.last_stage_size = stage_size;
            if shared.suppress_next_snap {
                shared.suppress_next_snap = false;
            } else {
                shared.pending_snap_stage = stage_size;
            }
        }
        (viewport, changed, stage_size)
    }
}

pub(crate) struct StagePrepaint {
    hitbox: Hitbox,
    viewport: VideoViewport,
    viewport_changed: bool,
    cursor: CursorStyle,
    cursor_hidden: bool,
}

impl Element for VideoStageElement {
    type RequestLayoutState = ();
    type PrepaintState = StagePrepaint;

    fn id(&self) -> Option<ElementId> {
        Some(ElementId::Name("video-stage".into()))
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, Self::RequestLayoutState) {
        let style = Style {
            size: size(relative(1.0).into(), relative(1.0).into()),
            ..Default::default()
        };
        (window.request_layout(style, [], cx), ())
    }

    fn prepaint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        window: &mut Window,
        cx: &mut App,
    ) -> Self::PrepaintState {
        let hitbox = window.insert_hitbox(bounds, HitboxBehavior::Normal);
        let (viewport, viewport_changed, _) = self.update_viewport(
            bounds,
            window.scale_factor(),
            shown_script_resolution(self.input.shell, cx),
        );

        let pointer = self.input.shared.borrow().last_pointer;
        let (cursor, hides_cursor) = if let Some(reg) = cx.try_global::<VideoOverlayRegistry>() {
            (
                reg.cursor(pointer, &viewport, window, cx),
                reg.hides_cursor(pointer, &viewport, window, cx),
            )
        } else {
            (CursorStyle::Arrow, false)
        };
        let cursor_hidden = hides_cursor || self.input.force_hide_cursor;
        {
            let mut shared = self.input.shared.borrow_mut();
            shared.stats.last_cursor = Some(cursor);
            shared.stats.cursor_hidden = cursor_hidden;
        }

        StagePrepaint {
            hitbox,
            viewport,
            viewport_changed,
            cursor,
            cursor_hidden,
        }
    }

    fn paint(
        &mut self,
        _id: Option<&GlobalElementId>,
        _inspector_id: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _request_layout: &mut Self::RequestLayoutState,
        prepaint: &mut Self::PrepaintState,
        window: &mut Window,
        cx: &mut App,
    ) {
        if !prepaint.cursor_hidden {
            window.set_cursor_style(prepaint.cursor, &prepaint.hitbox);
        } else {
            // MUST KILL: gpui 0.3.0 has no CursorStyle::None or Window::hide_cursor yet
        }
        window.paint_quad(fill(bounds, self.input.matte));

        let viewport = prepaint.viewport;
        if viewport.image_rect.is_valid() {
            let image_bounds = Bounds::new(
                point(
                    px(viewport.image_rect.x as f32),
                    px(viewport.image_rect.y as f32),
                ),
                size(
                    px(viewport.image_rect.width as f32),
                    px(viewport.image_rect.height as f32),
                ),
            );

            if let Some(video_frame) = self.input.video_frame.clone() {
                let generation = video_frame.generation;
                window.paint_video_frame(image_bounds, VIDEO_SURFACE_ID, video_frame);
                let mut shared = self.input.shared.borrow_mut();
                shared.stats.video_paints += 1;
                shared.stats.last_video_generation = Some(generation);
            }

            if let Some(subtitle_frame) = self.input.subtitle_frame.clone() {
                let generation = subtitle_frame.generation;
                let dirty = subtitle_frame.dirty_rect;
                window.paint_video_frame(image_bounds, SUBTITLE_SURFACE_ID, subtitle_frame);
                let mut shared = self.input.shared.borrow_mut();
                shared.stats.subtitle_paints += 1;
                shared.stats.last_subtitle_generation = Some(generation);
                shared.stats.last_subtitle_dirty_rect = dirty;
            } else {
                self.input.shared.borrow_mut().stats.subtitle_skipped += 1;
            }
        }

        if cx.has_global::<VideoOverlayRegistry>() {
            cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                reg.paint_all(&viewport, window, cx);
            });
            self.input.shared.borrow_mut().stats.overlay_paints += 1;
        }

        if prepaint.viewport_changed
            && let Some(source) = &self.input.source
        {
            source.on_viewport_changed(&viewport);
        }
    }
}
