use gpui::{
    App, CursorStyle, Entity, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, Window,
    WindowId as GpuiWindowId,
};
use hikari_seams::{Point2D, VideoViewport};
use hikari_shell::{
    Keymap, VideoOverlay, VideoOverlayOutcome, VideoOverlayRegistry, VideoPointerEvent,
    VideoPointerKind, VisualTool as ShellVisualTool,
};
use hikari_visual_tools::Family;

use crate::controller::{
    VisualKeyContext, VisualKeyOutcome, VisualToolsController, dispatch_visual_key_press,
    dispatch_visual_key_release,
};
use crate::window_tools::tools_of;

/// Hands a video stage's pointer, keys and painting to the visual tools of the stage's own window.
#[derive(Default)]
pub struct VisualToolAdapter {
    middle_held_in: Option<GpuiWindowId>,
}

impl VisualToolAdapter {
    pub const ID: &str = "visual.tools";

    fn tools_at(
        pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<VisualToolsController>> {
        (viewport.is_valid() && viewport.contains_video(pos)).then(|| tools_of(window, cx))?
    }
}

fn point_pick_active(cx: &App) -> bool {
    cx.try_global::<VideoOverlayRegistry>()
        .is_some_and(VideoOverlayRegistry::is_point_pick_active)
}

impl VideoOverlay for VisualToolAdapter {
    fn id(&self) -> &str {
        Self::ID
    }

    fn z_order(&self) -> i32 {
        10
    }

    fn hit_test(&self, pos: Point2D, viewport: &VideoViewport) -> bool {
        viewport.is_valid() && viewport.contains_video(pos)
    }

    fn takes_wheel(
        &self,
        viewport: &VideoViewport,
        pos: Point2D,
        mods: Modifiers,
        window: &Window,
        cx: &App,
    ) -> bool {
        !mods.control
            && Self::tools_at(pos, viewport, window, cx).is_some_and(|tools| {
                matches!(
                    tools.read(cx).active_family(),
                    Family::VectorClip
                        | Family::Drawing
                        | Family::TextOnPath
                        | Family::Perspective
                        | Family::Hydra
                )
            })
    }

    fn handle_pointer(
        &mut self,
        event: &VideoPointerEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if point_pick_active(cx) {
            return VideoOverlayOutcome::Ignored;
        }
        let Some(tools) = tools_of(window, cx) else {
            return VideoOverlayOutcome::Ignored;
        };
        let stage = window.window_handle().window_id();
        tools.update(cx, |tools, cx| {
            if event.button == Some(MouseButton::Middle) && !tools.takes_middle_button() {
                match event.kind {
                    VideoPointerKind::Down | VideoPointerKind::DoubleClick => {
                        self.middle_held_in = Some(stage);
                        return VideoOverlayOutcome::Ignored;
                    }
                    VideoPointerKind::Up if self.middle_held_in.take() == Some(stage) => {
                        let press = VideoPointerEvent {
                            kind: VideoPointerKind::Down,
                            ..*event
                        };
                        tools.handle_pointer(&press, viewport, cx);
                    }
                    _ => {}
                }
            }
            let outcome = tools.handle_pointer(event, viewport, cx);
            if tools.active_family() == Family::Crosshair {
                outcome.unclaimed()
            } else {
                outcome
            }
        })
    }

    fn paint(&mut self, viewport: &VideoViewport, window: &mut Window, cx: &mut App) {
        if point_pick_active(cx) {
            return;
        }
        if let Some(tools) = tools_of(window, cx) {
            tools.update(cx, |tools, cx| tools.paint(viewport, window, cx));
        }
    }
}

impl ShellVisualTool for VisualToolAdapter {
    fn tool_id(&self) -> &str {
        Self::ID
    }

    fn cursor(
        &self,
        pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> CursorStyle {
        Self::tools_at(pos, viewport, window, cx)
            .map_or(CursorStyle::Arrow, |tools| tools.read(cx).cursor())
    }

    fn hides_cursor(
        &self,
        pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> bool {
        Self::tools_at(pos, viewport, window, cx).is_some_and(|tools| tools.read(cx).hide_cursor())
    }

    fn handle_key_down(
        &mut self,
        event: &KeyDownEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        let keymap = cx
            .try_global::<hikari_shell::KeymapHandle>()
            .map(|h| h.0.read(cx).keymap().clone())
            .unwrap_or_else(Keymap::with_defaults);
        match dispatch_visual_key_press(
            &keymap,
            &event.keystroke,
            VisualKeyContext {
                video_focused: true,
                video_hovered: true,
                in_text_field: false,
                allow_numpad_hotkeys: false,
            },
            viewport,
            Some(window),
            cx,
        ) {
            VisualKeyOutcome::Ignored => VideoOverlayOutcome::Ignored,
            VisualKeyOutcome::Consumed | VisualKeyOutcome::ConsumedAndFocusVideo => {
                VideoOverlayOutcome::ConsumedAndNeedsRepaint
            }
        }
    }

    fn handle_key_up(
        &mut self,
        event: &KeyUpEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if dispatch_visual_key_release(&event.keystroke, viewport, window, cx) {
            VideoOverlayOutcome::ConsumedAndNeedsRepaint
        } else {
            VideoOverlayOutcome::Ignored
        }
    }
}
