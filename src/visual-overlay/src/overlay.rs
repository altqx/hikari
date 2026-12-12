use std::sync::{Arc, RwLock};

use gpui::{App, CursorStyle, Modifiers, Window};
use hikari_seams::{Point2D, VideoViewport};
use hikari_shell::{
    VideoOverlay, VideoOverlayOutcome, VideoOverlayRegistry, VideoPointerEvent,
    VisualTool as ShellVisualTool,
};
use hikari_visual_tools::Family;

use crate::controller::{VisualToolsHandle, family_tool_id};

/// Thin `hikari_shell::VisualTool` + `VideoOverlay` adapter for one visual-tool [`Family`].
pub struct VisualToolAdapter {
    family: Family,
    id: &'static str,
    last_cursor: Arc<RwLock<CursorStyle>>,
}

impl VisualToolAdapter {
    pub fn new(family: Family) -> Self {
        Self {
            family,
            id: family_tool_id(family),
            last_cursor: Arc::new(RwLock::new(CursorStyle::Arrow)),
        }
    }

    pub const fn family(&self) -> Family {
        self.family
    }

    fn sync_cursor(&self, cursor: CursorStyle) {
        if let Ok(mut slot) = self.last_cursor.write() {
            *slot = cursor;
        }
    }
}

impl VideoOverlay for VisualToolAdapter {
    fn id(&self) -> &str {
        self.id
    }

    fn z_order(&self) -> i32 {
        10
    }

    fn hit_test(&self, pos: Point2D, viewport: &VideoViewport) -> bool {
        viewport.is_valid() && viewport.stage_rect.contains(pos)
    }

    fn takes_wheel(&self, viewport: &VideoViewport, pos: Point2D, mods: Modifiers) -> bool {
        if mods.control || !viewport.is_valid() || !viewport.stage_rect.contains(pos) {
            return false;
        }
        matches!(
            self.family,
            Family::VectorClip | Family::Drawing | Family::TextOnPath | Family::Perspective
        )
    }

    fn handle_pointer(
        &mut self,
        event: &VideoPointerEvent,
        viewport: &VideoViewport,
        _window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if cx
            .try_global::<VideoOverlayRegistry>()
            .is_some_and(VideoOverlayRegistry::is_point_pick_active)
        {
            return VideoOverlayOutcome::Ignored;
        }
        let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
            return VideoOverlayOutcome::Ignored;
        };
        let (outcome, cursor) = handle.0.update(cx, |ctrl, ctrl_cx| {
            if ctrl.active_family() != self.family {
                ctrl.select_family(self.family, ctrl_cx);
            }
            let outcome = ctrl.handle_pointer(event, viewport, ctrl_cx);
            (outcome, ctrl.cursor())
        });
        self.sync_cursor(cursor);
        outcome
    }

    fn paint(&mut self, viewport: &VideoViewport, window: &mut Window, cx: &mut App) {
        if cx
            .try_global::<VideoOverlayRegistry>()
            .is_some_and(VideoOverlayRegistry::is_point_pick_active)
        {
            return;
        }
        let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
            return;
        };
        handle.0.update(cx, |ctrl, ctrl_cx| {
            if ctrl.active_family() == self.family {
                ctrl.paint(viewport, window, ctrl_cx);
            }
        });
    }
}

impl ShellVisualTool for VisualToolAdapter {
    fn tool_id(&self) -> &str {
        self.id
    }

    fn cursor(&self, _pos: Point2D, _viewport: &VideoViewport) -> CursorStyle {
        self.last_cursor
            .read()
            .map(|guard| *guard)
            .unwrap_or(CursorStyle::Arrow)
    }

    fn activate(&mut self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let cursor = handle.0.update(cx, |ctrl, ctrl_cx| {
                if ctrl.active_family() != self.family {
                    ctrl.select_family(self.family, ctrl_cx);
                }
                ctrl.cursor()
            });
            self.sync_cursor(cursor);
        }
    }

    fn deactivate(&mut self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            handle.0.update(cx, |ctrl, ctrl_cx| {
                if ctrl.active_family() == self.family {
                    ctrl.cancel(ctrl_cx);
                }
            });
        }
        self.sync_cursor(CursorStyle::Arrow);
    }

    fn cancel(&mut self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let cursor = handle.0.update(cx, |ctrl, ctrl_cx| {
                ctrl.cancel(ctrl_cx);
                ctrl.cursor()
            });
            self.sync_cursor(cursor);
        }
    }
}
