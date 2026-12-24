use gpui::{
    App, CursorStyle, Entity, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, Window,
    WindowId as GpuiWindowId, point, px,
};
use hikari_seams::{Point2D, VideoViewport};
use hikari_shell::{
    ContextMenuSpec, Keymap, MenuItem, VideoOverlay, VideoOverlayOutcome, VideoOverlayRegistry,
    VideoPointerEvent, VideoPointerKind, VideoWheelEvent, VisualTool as ShellVisualTool,
    show_context_menu,
};
use hikari_visual_tools::{Family, SegmentEdit};

use crate::controller::{
    VisualKeyContext, VisualKeyOutcome, VisualToolsController, dispatch_visual_key_press,
    dispatch_visual_key_release,
};
use crate::views::translate;
use crate::window_tools::tools_of;

/// Hands a video stage's pointer, keys and painting to the visual tools of the stage's own window.
#[derive(Default)]
pub struct VisualToolAdapter {
    middle_held_in: Option<GpuiWindowId>,
    segment_press_in: Option<GpuiWindowId>,
}

impl VisualToolAdapter {
    pub const ID: &str = "visual.tools";

    fn tools_on(
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> Option<Entity<VisualToolsController>> {
        viewport.is_valid().then(|| tools_of(window, cx))?
    }
}

fn point_pick_active(cx: &App) -> bool {
    cx.try_global::<VideoOverlayRegistry>()
        .is_some_and(VideoOverlayRegistry::is_point_pick_active)
}

const SEGMENT_MENU: [(&str, SegmentEdit, &str, &str); 4] = [
    (
        "segment.make_curve",
        SegmentEdit::MakeCurve,
        "vector-bezier",
        "visual-tools-make-curve",
    ),
    (
        "segment.make_straight",
        SegmentEdit::MakeStraight,
        "vector-line",
        "visual-tools-make-straight",
    ),
    (
        "segment.insert_point",
        SegmentEdit::InsertPoint,
        "add",
        "visual-tools-insert-point-here",
    ),
    (
        "segment.delete",
        SegmentEdit::Delete,
        "delete",
        "visual-tools-delete-segment",
    ),
];

fn open_segment_menu(
    event: &VideoPointerEvent,
    viewport: &VideoViewport,
    tools: &Entity<VisualToolsController>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let at = event.position;
    let Some(segment) = tools.update(cx, |tools, cx| tools.segment_at(at, viewport, cx)) else {
        return false;
    };
    let items = SEGMENT_MENU
        .iter()
        .map(|&(id, edit, icon, text)| {
            let enabled = match edit {
                SegmentEdit::MakeCurve => !segment.curve,
                SegmentEdit::MakeStraight => segment.curve,
                SegmentEdit::InsertPoint | SegmentEdit::Delete => true,
            };
            MenuItem::literal(id, translate(cx, text))
                .icon(icon)
                .enabled(enabled)
                .into()
        })
        .collect();
    let (tools, viewport) = (tools.clone(), *viewport);
    let spec = ContextMenuSpec::new(point(px(at.x as f32), px(at.y as f32)), items).on_activate(
        move |id, _args, _window, cx| {
            let Some(&(_, edit, ..)) = SEGMENT_MENU.iter().find(|row| row.0 == id) else {
                return false;
            };
            tools.update(cx, |tools, cx| {
                tools.edit_segment(segment, edit, at, &viewport, cx)
            })
        },
    );
    show_context_menu(window, cx, spec)
}

impl VideoOverlay for VisualToolAdapter {
    fn id(&self) -> &str {
        Self::ID
    }

    fn z_order(&self) -> i32 {
        10
    }

    fn hit_test(&self, pos: Point2D, viewport: &VideoViewport) -> bool {
        viewport.is_valid() && viewport.stage_rect.contains(pos)
    }

    fn takes_wheel(
        &self,
        viewport: &VideoViewport,
        _pos: Point2D,
        mods: Modifiers,
        window: &Window,
        cx: &App,
    ) -> bool {
        Self::tools_on(viewport, window, cx).is_some_and(|tools| tools.read(cx).takes_wheel(mods))
    }

    fn handle_wheel(
        &mut self,
        event: &VideoWheelEvent,
        viewport: &VideoViewport,
        window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        match Self::tools_on(viewport, window, cx) {
            Some(tools) => tools.update(cx, |tools, cx| tools.handle_wheel(event, viewport, cx)),
            None => VideoOverlayOutcome::Ignored,
        }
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
        if event.button == Some(MouseButton::Right) {
            match event.kind {
                VideoPointerKind::Down => {
                    let opened = open_segment_menu(event, viewport, &tools, window, cx);
                    self.segment_press_in = opened.then_some(stage);
                    if opened {
                        return VideoOverlayOutcome::Consumed;
                    }
                }
                VideoPointerKind::Up if self.segment_press_in.take() == Some(stage) => {
                    return VideoOverlayOutcome::Consumed;
                }
                _ => {}
            }
        }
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
            let is_press = !matches!(event.kind, VideoPointerKind::Move | VideoPointerKind::Leave);
            if tools.active_family() == Family::Crosshair {
                outcome.unclaimed()
            } else if is_press && !outcome.is_consumed() {
                VideoOverlayOutcome::Consumed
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
        _pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> CursorStyle {
        Self::tools_on(viewport, window, cx)
            .map_or(CursorStyle::Arrow, |tools| tools.read(cx).cursor())
    }

    fn hides_cursor(
        &self,
        _pos: Point2D,
        viewport: &VideoViewport,
        window: &Window,
        cx: &App,
    ) -> bool {
        Self::tools_on(viewport, window, cx).is_some_and(|tools| tools.read(cx).hide_cursor())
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
                in_text_field: hikari_shell::key_dispatch_context(&window.context_stack(), cx)
                    .in_text_field,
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
