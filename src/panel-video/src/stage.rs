use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Weak};

use gpui::{
    App, BorderStyle, BorrowAppContext as _, Bounds, ContentMask, CursorStyle, Element, ElementId,
    GlobalElementId, Hitbox, HitboxBehavior, InspectorElementId, LayoutId, Pixels, Rgba, Style,
    VideoFrameData, WeakEntity, Window, fill, outline, point, px, relative, size,
};
use hikari_seams::{Point2D, Rect2D, VideoViewport};
use hikari_settings::WindowId;
use hikari_shell::{VideoOverlayRegistry, shown_session};
use hikari_video_panel_fit::Size as FitSize;
use hikari_visual_tools::{Resolution, SourceGeometry, VideoView, ZoomModel, script_resolution};

use crate::source::{SUBTITLE_SURFACE_ID, VIDEO_SURFACE_ID, VideoFrameSource, VideoSourceMeta};
use crate::view::VideoPanelView;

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

const ZOOM_FRAME_DIM: Rgba = Rgba {
    r: 0.0,
    g: 0.0,
    b: 0.0,
    a: 136.0 / 255.0,
};
const ZOOM_EDGE_REACH: f32 = 5.0;

#[derive(Default)]
struct NotifiedSource(Option<Weak<dyn VideoFrameSource>>);

impl std::fmt::Debug for NotifiedSource {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_tuple("NotifiedSource")
            .field(&self.0.is_some())
            .finish()
    }
}

impl NotifiedSource {
    fn matches(&self, source: &Arc<dyn VideoFrameSource>) -> bool {
        self.0.as_ref().is_some_and(|prev| {
            prev.strong_count() > 0 && Weak::ptr_eq(prev, &Arc::downgrade(source))
        })
    }

    fn record(&mut self, source: &Arc<dyn VideoFrameSource>) {
        self.0 = Some(Arc::downgrade(source));
    }

    fn clear(&mut self) {
        self.0 = None;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum FitTrigger {
    Explicit,
    WindowResize { from_window_event: bool },
}

/// Mutable stage state shared between [`crate::VideoPanelView`] and [`VideoStageElement`].
#[derive(Debug, Default)]
pub(crate) struct StageShared {
    pub viewport: VideoViewport,
    pub last_pointer: Point2D,
    pub last_stage_size: Option<FitSize>,
    pub last_window_size: Option<FitSize>,
    pub last_window_id: Option<gpui::WindowId>,
    pub window_resize_settling: bool,
    pub fit_trigger: Option<FitTrigger>,
    pub wanted_notches: f64,
    pub suppress_next_snap: bool,
    pub wheel_size_with_bars: bool,
    pub fitted_stage: Option<FitSize>,
    pub baseline_panel_share: Option<(f64, f64)>,
    pub docked_view: Option<VideoView>,
    pub stats: StagePaintStats,
    pub view: VideoView,
    pub zoom_cursor: Option<CursorStyle>,
    geometry: Option<SourceGeometry>,
    level_stale: bool,
    notified_source: NotifiedSource,
}

impl StageShared {
    pub fn wants_resize(&self) -> bool {
        self.fit_trigger.is_some() || self.wanted_notches != 0.0
    }

    pub fn request_fit(&mut self, trigger: FitTrigger) {
        self.fit_trigger = match (self.fit_trigger, trigger) {
            (Some(FitTrigger::Explicit), FitTrigger::WindowResize { .. }) => {
                Some(FitTrigger::Explicit)
            }
            (
                Some(FitTrigger::WindowResize {
                    from_window_event: true,
                }),
                FitTrigger::WindowResize {
                    from_window_event: false,
                },
            ) => Some(FitTrigger::WindowResize {
                from_window_event: true,
            }),
            _ => Some(trigger),
        };
    }

    pub fn clear_fit(&mut self) {
        self.fit_trigger = None;
    }

    fn follow_layout(
        &mut self,
        geometry: Option<SourceGeometry>,
        aspect: f64,
        stage: Rect2D,
        scale_factor: f32,
        model: ZoomModel,
    ) {
        let view = &mut self.view;
        view.set_zoom_model(model);
        view.set_device_pixel_ratio(f64::from(scale_factor));
        if geometry != self.geometry {
            self.geometry = geometry;
            match geometry {
                Some(geometry) => view.open(geometry),
                None => view.close(),
            }
        }
        if view.aspect_ratio() != aspect as f32 {
            view.set_aspect_ratio(aspect as f32);
        }
        let (width, height) = (view.to_device(stage.width), view.to_device(stage.height));
        if (width, height) != (view.client_width(), view.client_height()) {
            view.set_client(width, height, 0);
        }
    }

    /// The zoom and the logical offset that take the fitted picture to where the view shows it.
    fn zoom_and_pan(&self) -> (f64, Point2D) {
        let view = &self.view;
        if view.zoom_model() == ZoomModel::Aegisub35 {
            let pan = view.pan();
            let pan = Point2D::new(view.to_logical(pan.x), view.to_logical(pan.y));
            return (view.content_zoom(), pan);
        }
        let (crop, picture) = (view.source_rect(), view.video_rect());
        if crop.width() <= 0 || !view.has_video() {
            return (1.0, Point2D::default());
        }
        let zoom = f64::from(view.frame_width()) / f64::from(crop.width());
        let offset = |frame: i32, crop_ends: i32, shown: i32| {
            let scale = f64::from(shown) / f64::from(frame) * zoom;
            view.to_logical(f64::from(frame - crop_ends) / 2.0 * scale)
        };
        let pan = Point2D::new(
            offset(view.frame_width(), crop.left + crop.right, picture.width()),
            offset(
                view.frame_height(),
                crop.top + crop.bottom,
                picture.height(),
            ),
        );
        (zoom, pan)
    }

    pub fn zoom_frame_shown(&self) -> bool {
        self.view.has_video() && self.view.zoom_mode()
    }

    /// Whether the pointer's shape changes at device pixel (`x`, `y`).
    pub fn point_at_zoom_frame(&mut self, x: i32, y: i32) -> bool {
        let edges = self.view.zoom_rect();
        let near = |at: i32, edge: f32| (at as f32 - edge).abs() < ZOOM_EDGE_REACH;
        // MUST KILL: at a corner the bottom edge wins over the right, the right over the top
        let cursor = if near(y, edges.height) {
            Some(CursorStyle::ResizeUpDown)
        } else if near(x, edges.width) {
            Some(CursorStyle::ResizeLeftRight)
        } else if near(y, edges.y) {
            Some(CursorStyle::ResizeUpDown)
        } else if near(x, edges.x) {
            Some(CursorStyle::ResizeLeftRight)
        } else {
            None
        };
        std::mem::replace(&mut self.zoom_cursor, cursor) != cursor
    }

    /// Where the legacy model crops the zoomed picture, relative to the stage.
    fn picture_clip(&self) -> Option<Rect2D> {
        let view = &self.view;
        (view.zoom_model() == ZoomModel::Legacy).then(|| {
            let picture = view.video_rect();
            let logical = |device: i32| view.to_logical(f64::from(device));
            Rect2D::new(
                logical(picture.left),
                logical(picture.top),
                logical(picture.width()),
                logical(picture.height()),
            )
        })
    }

    /// The dimmed parts around the zoom frame and the frame itself, relative to the stage.
    fn zoom_frame(&self) -> ([Rect2D; 4], Rect2D) {
        let view = &self.view;
        let (edges, picture) = (view.zoom_rect(), view.video_rect());
        let logical = |device: f32| view.to_logical(f64::from(device));
        let (left, top) = (logical(edges.x), logical(edges.y));
        let (right, bottom) = (logical(edges.width - 1.0), logical(edges.height - 1.0));
        let full_width = logical(picture.right as f32);
        let full_height = logical(picture.bottom as f32);
        let hole_height = bottom - top;
        (
            [
                Rect2D::new(0.0, 0.0, full_width, top.max(0.0)),
                Rect2D::new(0.0, bottom, full_width, (full_height - bottom).max(0.0)),
                Rect2D::new(0.0, top, left.max(0.0), hole_height),
                Rect2D::new(right, top, (full_width - right).max(0.0), hole_height),
            ],
            Rect2D::new(left, top, right - left + 1.0, hole_height + 1.0),
        )
    }
}

fn bounds_of(rect: Rect2D) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.x as f32), px(rect.y as f32)),
        size(px(rect.width as f32), px(rect.height as f32)),
    )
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
    let session = shown_session(shell, cx)?.read(cx).session();
    Some(script_resolution(session.document()))
}

pub(crate) struct StagePaintInput {
    pub shell: WindowId,
    pub view: WeakEntity<VideoPanelView>,
    pub shared: Rc<RefCell<StageShared>>,
    pub matte: Rgba,
    pub meta: Option<VideoSourceMeta>,
    pub aspect_override: Option<f64>,
    pub zoom_model: ZoomModel,
    pub zoom_frame_ink: Rgba,
    pub frame: Option<i64>,
    pub pts_ms: i64,
    pub video_frame: Option<Arc<VideoFrameData>>,
    pub subtitle_frame: Option<Arc<VideoFrameData>>,
    pub source: Option<Arc<dyn VideoFrameSource>>,
    pub force_hide_cursor: bool,
    pub fullscreen: bool,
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
        window_id: gpui::WindowId,
        window_size: FitSize,
        has_active_drag: bool,
    ) -> (VideoViewport, bool, bool) {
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

        let meta = self.input.meta.as_ref();
        let aspect = meta
            .and_then(|meta| meta.fit_aspect_height_over_width(self.input.aspect_override))
            .unwrap_or(9.0 / 16.0);
        let scale_factor = scale_factor.max(f32::EPSILON);

        let mut shared = self.input.shared.borrow_mut();
        let level = shared.view.readout_percent();
        shared.follow_layout(
            meta.map(|m| SourceGeometry::new(m.width, m.height, m.sar_num, m.sar_den)),
            aspect,
            stage_rect,
            scale_factor,
            self.input.zoom_model,
        );
        shared.level_stale |= shared.view.readout_percent() != level;
        let (zoom, pan) = shared.zoom_and_pan();
        let (video_width, video_height, sar_num, sar_den, image_rect) = match meta {
            Some(meta) => (
                meta.width,
                meta.height,
                meta.sar_num,
                meta.sar_den,
                compute_fitted_image_rect(stage_rect, aspect, zoom, pan),
            ),
            None => (0, 0, 1, 1, Rect2D::default()),
        };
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
            zoom,
            pan,
            scale_factor,
            frame: self.input.frame,
            pts_ms: self.input.pts_ms,
            generation: prev.generation,
        };
        let changed = next_without_gen != prev;
        let geometry_changed = next_without_gen.script_width != prev.script_width
            || next_without_gen.script_height != prev.script_height
            || next_without_gen.video_width != prev.video_width
            || next_without_gen.video_height != prev.video_height
            || next_without_gen.sar_num != prev.sar_num
            || next_without_gen.sar_den != prev.sar_den
            || next_without_gen.stage_rect != prev.stage_rect
            || next_without_gen.image_rect != prev.image_rect
            || next_without_gen.zoom != prev.zoom
            || next_without_gen.pan != prev.pan
            || next_without_gen.scale_factor != prev.scale_factor;
        let viewport = if changed {
            VideoViewport {
                generation: prev.generation.saturating_add(1),
                ..next_without_gen
            }
        } else {
            prev
        };
        shared.viewport = viewport;

        let mut needs_settle_redraw = false;
        if !self.input.fullscreen {
            let window_changed = shared.last_window_id.is_some_and(|prev| prev != window_id);
            shared.last_window_id = Some(window_id);
            let window_resized = !window_changed
                && shared
                    .last_window_size
                    .is_some_and(|prev| prev != window_size);
            shared.last_window_size = Some(window_size);
            if window_changed || has_active_drag {
                if window_changed {
                    shared.baseline_panel_share = None;
                }
                shared.window_resize_settling = false;
            } else if window_resized {
                shared.window_resize_settling = true;
                needs_settle_redraw = true;
            }

            let stage_resized = stage_size != shared.last_stage_size;
            if stage_resized {
                shared.last_stage_size = stage_size;
                if shared.suppress_next_snap {
                    shared.suppress_next_snap = false;
                } else if window_resized || shared.window_resize_settling {
                    shared.request_fit(FitTrigger::WindowResize {
                        from_window_event: window_resized,
                    });
                } else {
                    shared.request_fit(FitTrigger::Explicit);
                }
            } else if !window_resized {
                shared.window_resize_settling = false;
            }
        }
        (viewport, geometry_changed, needs_settle_redraw)
    }
}

pub(crate) struct StagePrepaint {
    hitbox: Hitbox,
    viewport: VideoViewport,
    geometry_changed: bool,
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
        let window_viewport = window.viewport_size();
        let window_size = FitSize {
            width: f32::from(window_viewport.width).round().max(1.0) as i32,
            height: f32::from(window_viewport.height).round().max(1.0) as i32,
        };
        let (viewport, geometry_changed, needs_settle) = self.update_viewport(
            bounds,
            window.scale_factor(),
            shown_script_resolution(self.input.shell, cx),
            window.window_handle().window_id(),
            window_size,
            cx.has_active_drag(),
        );
        if !self.input.fullscreen && (needs_settle || self.input.shared.borrow().wants_resize()) {
            let view = self.input.view.clone();
            window.defer(cx, move |window, cx| {
                let _ = view.update(cx, |view, cx| view.resize_from_drawn_stage(window, cx));
            });
        }

        VideoOverlayRegistry::track_invalidation(cx);
        let pointer = self.input.shared.borrow().last_pointer;
        let (cursor, hides_cursor) = if let Some(reg) = cx.try_global::<VideoOverlayRegistry>() {
            (
                reg.cursor(pointer, &viewport, window, cx),
                reg.hides_cursor(pointer, &viewport, window, cx),
            )
        } else {
            (CursorStyle::Arrow, false)
        };
        let (cursor, hides_cursor) = {
            let shared = self.input.shared.borrow();
            if shared.zoom_frame_shown() {
                (shared.zoom_cursor.unwrap_or(CursorStyle::Arrow), false)
            } else {
                (cursor, hides_cursor)
            }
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
            geometry_changed,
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
        let cursor = if prepaint.cursor_hidden {
            CursorStyle::None
        } else {
            prepaint.cursor
        };
        window.set_cursor_style(cursor, &prepaint.hitbox);
        if self.input.force_hide_cursor
            && window.is_window_active()
            && prepaint.hitbox.is_hovered(window)
        {
            cx.hide_cursor_until_mouse_moves();
        }
        window.paint_quad(fill(bounds, self.input.matte));

        let viewport = prepaint.viewport;
        if viewport.image_rect.is_valid() {
            let image_bounds = bounds_of(viewport.image_rect);
            let clip = self.input.shared.borrow().picture_clip();
            let mask = clip.map(|clip| ContentMask {
                bounds: bounds_of(clip) + bounds.origin,
            });

            if let Some(video_frame) = self.input.video_frame.clone() {
                let generation = video_frame.generation;
                window.with_content_mask(mask, |window| {
                    window.paint_video_frame(image_bounds, VIDEO_SURFACE_ID, video_frame);
                });
                let mut shared = self.input.shared.borrow_mut();
                shared.stats.video_paints += 1;
                shared.stats.last_video_generation = Some(generation);
            }

            if let Some(subtitle_frame) = self.input.subtitle_frame.clone() {
                let generation = subtitle_frame.generation;
                let dirty = subtitle_frame.dirty_rect;
                window.with_content_mask(mask, |window| {
                    window.paint_video_frame(image_bounds, SUBTITLE_SURFACE_ID, subtitle_frame);
                });
                if let Some(source) = &self.input.source {
                    source.on_subtitle_overlay_painted(generation);
                }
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

        if std::mem::take(&mut self.input.shared.borrow_mut().level_stale) {
            let view = self.input.view.clone();
            window.on_next_frame(move |_, cx| {
                let _ = view.update(cx, |_, cx| cx.notify());
            });
        }
        let zoom_frame = {
            let shared = self.input.shared.borrow();
            shared.zoom_frame_shown().then(|| shared.zoom_frame())
        };
        if let Some((dimmed, frame)) = zoom_frame {
            for part in dimmed {
                window.paint_quad(fill(bounds_of(part) + bounds.origin, ZOOM_FRAME_DIM));
            }
            window.paint_quad(outline(
                bounds_of(frame) + bounds.origin,
                self.input.zoom_frame_ink,
                BorderStyle::Solid,
            ));
        }

        if let Some(source) = &self.input.source {
            let should_notify = {
                let mut shared = self.input.shared.borrow_mut();
                let source_changed = !shared.notified_source.matches(source);
                if prepaint.geometry_changed || source_changed {
                    shared.notified_source.record(source);
                    true
                } else {
                    false
                }
            };
            if should_notify {
                source.on_viewport_changed(&viewport);
            }
        } else {
            self.input.shared.borrow_mut().notified_source.clear();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shown_picture(stage: &StageShared, area: Rect2D) -> Rect2D {
        let (zoom, pan) = stage.zoom_and_pan();
        compute_fitted_image_rect(area, 9.0 / 16.0, zoom, pan)
    }

    #[test]
    fn zooming_keeps_the_point_under_the_pointer_and_the_legacy_crop_fills_the_picture() {
        let area = Rect2D::new(40.0, 30.0, 800.0, 600.0);
        let geometry = Some(SourceGeometry::new(1920, 1080, 1, 1));
        let scale = 1.5;
        let mut stage = StageShared::default();
        stage.follow_layout(
            geometry,
            9.0 / 16.0,
            area,
            scale as f32,
            ZoomModel::Aegisub35,
        );

        let pointer = Point2D::new(240.0, 210.0);
        let under_pointer = |picture: Rect2D| {
            Point2D::new(
                (pointer.x - picture.x) / picture.width,
                (pointer.y - picture.y) / picture.height,
            )
        };
        let before = under_pointer(shown_picture(&stage, area));
        for _ in 0..3 {
            let at = ((pointer.x - area.x) * scale, (pointer.y - area.y) * scale);
            stage.view.wheel_zoom(1.0, at.0, at.1);
        }
        let zoomed = shown_picture(&stage, area);
        let after = under_pointer(zoomed);
        assert!(zoomed.width > 1.4 * area.width);
        assert!((after.x - before.x).abs() < 2e-3 && (after.y - before.y).abs() < 2e-3);

        stage.follow_layout(geometry, 9.0 / 16.0, area, scale as f32, ZoomModel::Legacy);
        stage.view.zoom_at(2.0, 0, 0);
        let picture = shown_picture(&stage, area);
        let clip = stage.picture_clip().expect("the legacy model crops");
        assert!((picture.x - area.x - clip.x).abs() < 1.0);
        assert!((picture.y - area.y - clip.y).abs() < 1.0);
        assert!((picture.width - 2.0 * clip.width).abs() < 2.0);
    }

    #[gpui::test]
    fn level_stale_notifies_only_video_view_without_refreshing_cached_sibling(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::Cell;

        use gpui::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
            StyleRefinement, Styled as _, div,
        };
        use hikari_settings::Defaults;
        use hikari_shell::{
            I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, install_shell_globals,
        };

        struct CachedSibling {
            renders: Rc<Cell<usize>>,
        }

        impl Render for CachedSibling {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                div().size_full()
            }
        }

        struct StageHost {
            video: Entity<VideoPanelView>,
            shared: Rc<RefCell<StageShared>>,
            sibling: Entity<CachedSibling>,
            meta: Option<VideoSourceMeta>,
        }

        impl Render for StageHost {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                let stage = VideoStageElement::new(StagePaintInput {
                    shell: WindowId(0),
                    view: self.video.downgrade(),
                    shared: Rc::clone(&self.shared),
                    matte: Rgba::default(),
                    meta: self.meta.clone(),
                    aspect_override: None,
                    zoom_model: ZoomModel::Aegisub35,
                    zoom_frame_ink: Rgba::default(),
                    frame: Some(0),
                    pts_ms: 0,
                    video_frame: None,
                    subtitle_frame: None,
                    source: None,
                    force_hide_cursor: false,
                    fullscreen: false,
                });
                div()
                    .flex()
                    .size_full()
                    .child(div().flex_1().h_full().child(stage))
                    .child(
                        div().flex_1().h_full().child(
                            self.video
                                .clone()
                                .cached(StyleRefinement::default().size_full()),
                        ),
                    )
                    .child(
                        div().flex_1().h_full().child(
                            self.sibling
                                .clone()
                                .cached(StyleRefinement::default().size_full()),
                        ),
                    )
            }
        }

        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings));
            cx.set_global(I18nHandle(i18n.clone()));
            i18n
        });

        let sibling_renders = Rc::new(Cell::new(0usize));
        let shared = Rc::new(RefCell::new(StageShared::default()));
        let video_notified = Rc::new(Cell::new(0usize));

        let (host, vcx) = cx.add_window_view(|_window, cx| {
            let video = cx.new(|cx| VideoPanelView::new(WindowId(0), i18n, cx));
            let notified = Rc::clone(&video_notified);
            cx.observe(&video, move |_, _, _| {
                notified.set(notified.get() + 1);
            })
            .detach();
            let sibling = cx.new(|_| CachedSibling {
                renders: Rc::clone(&sibling_renders),
            });
            StageHost {
                video,
                shared: Rc::clone(&shared),
                sibling,
                meta: None,
            }
        });

        vcx.simulate_resize(size(px(900.0), px(400.0)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let initial_sibling = sibling_renders.get();
        let initial_notified = video_notified.get();
        assert!(initial_sibling >= 1);

        shared.borrow_mut().level_stale = true;
        vcx.update(|_, cx| host.update(cx, |_, cx| cx.notify()));
        let fired = vcx.update(|window, cx| window.simulate_next_frame(cx));
        assert!(
            fired >= 1,
            "level_stale must schedule a next-frame callback"
        );
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        assert!(
            video_notified.get() > initial_notified,
            "level_stale must notify the owning VideoPanelView on the next frame"
        );
        assert_eq!(
            sibling_renders.get(),
            initial_sibling,
            "level_stale must not call window.refresh() or invalidate cached siblings"
        );
    }

    #[gpui::test]
    fn cached_video_panel_invalidates_on_overlay_registry_mutations_without_busting_sibling(
        cx: &mut gpui::TestAppContext,
    ) {
        use std::cell::Cell;
        use std::sync::atomic::{AtomicUsize, Ordering};

        use gpui::{
            AppContext as _, Context, Entity, IntoElement, ParentElement as _, Render,
            StyleRefinement, Styled as _, div,
        };
        use hikari_settings::Defaults;
        use hikari_shell::{
            I18nEntity, I18nHandle, SettingsEntity, SettingsHandle, VideoOverlay, VisualTool,
            install_shell_globals,
        };

        struct CountingOverlay {
            id: &'static str,
            paints: Arc<AtomicUsize>,
        }

        impl VideoOverlay for CountingOverlay {
            fn id(&self) -> &str {
                self.id
            }

            fn paint(&mut self, _viewport: &VideoViewport, _window: &mut Window, _cx: &mut App) {
                self.paints.fetch_add(1, Ordering::SeqCst);
            }
        }

        struct CountingTool {
            paints: Arc<AtomicUsize>,
        }

        impl VideoOverlay for CountingTool {
            fn id(&self) -> &str {
                "counting-tool"
            }

            fn paint(&mut self, _viewport: &VideoViewport, _window: &mut Window, _cx: &mut App) {
                self.paints.fetch_add(1, Ordering::SeqCst);
            }
        }

        impl VisualTool for CountingTool {
            fn tool_id(&self) -> &str {
                "counting-tool"
            }

            fn cursor(
                &self,
                _pos: Point2D,
                _viewport: &VideoViewport,
                _window: &Window,
                _cx: &App,
            ) -> CursorStyle {
                CursorStyle::PointingHand
            }
        }

        struct CachedSibling {
            renders: Rc<Cell<usize>>,
        }

        impl Render for CachedSibling {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                self.renders.set(self.renders.get() + 1);
                div().size_full()
            }
        }

        struct SplitHost {
            video: Entity<VideoPanelView>,
            sibling: Entity<CachedSibling>,
        }

        impl Render for SplitHost {
            fn render(
                &mut self,
                _window: &mut Window,
                _cx: &mut Context<Self>,
            ) -> impl IntoElement {
                div()
                    .flex()
                    .size_full()
                    .child(
                        div().flex_1().h_full().child(
                            self.video
                                .clone()
                                .cached(StyleRefinement::default().size_full()),
                        ),
                    )
                    .child(
                        div().flex_1().h_full().child(
                            self.sibling
                                .clone()
                                .cached(StyleRefinement::default().size_full()),
                        ),
                    )
            }
        }

        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings));
            cx.set_global(I18nHandle(i18n.clone()));
            i18n
        });

        let tool_paints = Arc::new(AtomicUsize::new(0));
        let extra_overlay_paints = Arc::new(AtomicUsize::new(0));
        let sibling_renders = Rc::new(Cell::new(0usize));
        let mut video_slot = None;

        cx.update(|cx| {
            cx.update_global::<VideoOverlayRegistry, _>(|reg, _| {
                reg.register_tool(Box::new(CountingTool {
                    paints: Arc::clone(&tool_paints),
                }));
            });
        });

        let (_host, vcx) = cx.add_window_view(|_window, cx| {
            let video = cx.new(|cx| VideoPanelView::new(WindowId(0), i18n, cx));
            let sibling = cx.new(|_| CachedSibling {
                renders: Rc::clone(&sibling_renders),
            });
            video_slot = Some(video.clone());
            SplitHost { video, sibling }
        });
        let video = video_slot.expect("video panel");

        vcx.simulate_resize(size(px(900.0), px(400.0)));
        vcx.update(|window, cx| window.draw(cx).clear(cx));

        let initial_sibling = sibling_renders.get();
        let initial_overlay_paints = video.read_with(vcx, |v, _| v.paint_stats().overlay_paints);
        assert!(initial_sibling >= 1);
        assert_eq!(
            video.read_with(vcx, |v, _| v.paint_stats().last_cursor),
            Some(CursorStyle::Arrow)
        );

        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            video.read_with(vcx, |v, _| v.paint_stats().overlay_paints),
            initial_overlay_paints,
            "paint_all must not self-invalidate cached VideoPanelView"
        );

        vcx.update(|_, cx| {
            VideoOverlayRegistry::begin_point_pick_global(None, Box::new(|_, _| {}), cx);
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            video.read_with(vcx, |v, _| v.paint_stats().last_cursor),
            Some(CursorStyle::Crosshair)
        );
        assert_eq!(sibling_renders.get(), initial_sibling);

        vcx.update(|_, cx| {
            assert!(VideoOverlayRegistry::cancel_point_pick_global(cx));
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            video.read_with(vcx, |v, _| v.paint_stats().last_cursor),
            Some(CursorStyle::Arrow)
        );
        assert_eq!(sibling_renders.get(), initial_sibling);

        vcx.update(|_, cx| {
            cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                assert!(reg.set_active_tool(Some("counting-tool"), cx));
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert_eq!(
            video.read_with(vcx, |v, _| v.paint_stats().last_cursor),
            Some(CursorStyle::PointingHand)
        );
        assert!(tool_paints.load(Ordering::SeqCst) >= 1);
        assert_eq!(sibling_renders.get(), initial_sibling);

        let paints_for_overlay = Arc::clone(&extra_overlay_paints);
        vcx.update(|_, cx| {
            cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                reg.register_overlay(
                    Box::new(CountingOverlay {
                        id: "extra-overlay",
                        paints: paints_for_overlay,
                    }),
                    cx,
                );
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        let painted_with_extra = extra_overlay_paints.load(Ordering::SeqCst);
        assert!(painted_with_extra >= 1);
        assert_eq!(sibling_renders.get(), initial_sibling);

        let before_unregister = video.read_with(vcx, |v, _| v.paint_stats().overlay_paints);
        vcx.update(|_, cx| {
            cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                assert!(reg.unregister_overlay("extra-overlay", cx));
            });
        });
        vcx.update(|window, cx| window.draw(cx).clear(cx));
        assert!(
            video.read_with(vcx, |v, _| v.paint_stats().overlay_paints) > before_unregister,
            "unregister_overlay must invalidate cached VideoPanelView"
        );
        assert_eq!(
            extra_overlay_paints.load(Ordering::SeqCst),
            painted_with_extra
        );
        assert_eq!(sibling_renders.get(), initial_sibling);
    }
}
