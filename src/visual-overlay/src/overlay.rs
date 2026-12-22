use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, RwLock};

use gpui::{App, CursorStyle, KeyDownEvent, KeyUpEvent, Modifiers, MouseButton, Window, point, px};
use hikari_seams::{Point2D, VideoViewport};
use hikari_shell::{
    ContextMenuSpec, Keymap, MenuItem, VideoOverlay, VideoOverlayOutcome, VideoOverlayRegistry,
    VideoPointerEvent, VideoPointerKind, VisualTool as ShellVisualTool, show_context_menu,
};
use hikari_visual_tools::{Family, SegmentEdit};

use crate::controller::{
    VisualKeyContext, VisualKeyOutcome, VisualToolsHandle, dispatch_visual_key_press,
    dispatch_visual_key_release, family_tool_id,
};
use crate::views::translate;

/// Thin `hikari_shell::VisualTool` + `VideoOverlay` adapter for one visual-tool [`Family`].
pub struct VisualToolAdapter {
    family: Family,
    id: &'static str,
    last_cursor: Arc<RwLock<CursorStyle>>,
    last_hide_cursor: Arc<AtomicBool>,
    middle_held: bool,
    segment_press: bool,
}

impl VisualToolAdapter {
    pub fn new(family: Family) -> Self {
        Self {
            family,
            id: family_tool_id(family),
            last_cursor: Arc::new(RwLock::new(CursorStyle::Arrow)),
            last_hide_cursor: Arc::new(AtomicBool::new(false)),
            middle_held: false,
            segment_press: false,
        }
    }

    pub const fn family(&self) -> Family {
        self.family
    }

    fn sync_cursor(&self, cursor: CursorStyle, hide: bool) {
        if let Ok(mut slot) = self.last_cursor.write() {
            *slot = cursor;
        }
        self.last_hide_cursor.store(hide, Ordering::Relaxed);
    }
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
    tools: &VisualToolsHandle,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let at = event.position;
    let Some(segment) = tools
        .0
        .update(cx, |tools, cx| tools.segment_at(at, viewport, cx))
    else {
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
            tools.0.update(cx, |tools, cx| {
                tools.edit_segment(segment, edit, at, &viewport, cx)
            })
        },
    );
    show_context_menu(window, cx, spec)
}

impl VideoOverlay for VisualToolAdapter {
    fn id(&self) -> &str {
        self.id
    }

    fn z_order(&self) -> i32 {
        10
    }

    fn hit_test(&self, pos: Point2D, viewport: &VideoViewport) -> bool {
        viewport.is_valid() && viewport.contains_video(pos)
    }

    fn takes_wheel(&self, viewport: &VideoViewport, pos: Point2D, mods: Modifiers) -> bool {
        if mods.control || !viewport.is_valid() || !viewport.contains_video(pos) {
            return false;
        }
        matches!(
            self.family,
            Family::VectorClip
                | Family::Drawing
                | Family::TextOnPath
                | Family::Perspective
                | Family::Hydra
        )
    }

    fn handle_pointer(
        &mut self,
        event: &VideoPointerEvent,
        viewport: &VideoViewport,
        window: &mut Window,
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
        if event.button == Some(MouseButton::Right) {
            match event.kind {
                VideoPointerKind::Down => {
                    self.segment_press = open_segment_menu(event, viewport, &handle, window, cx);
                    if self.segment_press {
                        return VideoOverlayOutcome::Consumed;
                    }
                }
                VideoPointerKind::Up if std::mem::take(&mut self.segment_press) => {
                    return VideoOverlayOutcome::Consumed;
                }
                _ => {}
            }
        }
        let (outcome, cursor, hide) = handle.0.update(cx, |ctrl, ctrl_cx| {
            if ctrl.active_family() != self.family {
                ctrl.select_family(self.family, ctrl_cx);
            }
            if event.button == Some(MouseButton::Middle) && !ctrl.takes_middle_button() {
                match event.kind {
                    VideoPointerKind::Down | VideoPointerKind::DoubleClick => {
                        self.middle_held = true;
                        return (
                            VideoOverlayOutcome::Ignored,
                            ctrl.cursor(),
                            ctrl.hide_cursor(),
                        );
                    }
                    VideoPointerKind::Up if std::mem::take(&mut self.middle_held) => {
                        let press = VideoPointerEvent {
                            kind: VideoPointerKind::Down,
                            ..*event
                        };
                        ctrl.handle_pointer(&press, viewport, ctrl_cx);
                    }
                    _ => {}
                }
            }
            let outcome = ctrl.handle_pointer(event, viewport, ctrl_cx);
            (outcome, ctrl.cursor(), ctrl.hide_cursor())
        });
        self.sync_cursor(cursor, hide);
        if self.family == Family::Crosshair {
            outcome.unclaimed()
        } else {
            outcome
        }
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

    fn cursor(&self, pos: Point2D, viewport: &VideoViewport) -> CursorStyle {
        if !viewport.is_valid() || !viewport.contains_video(pos) {
            return CursorStyle::Arrow;
        }
        self.last_cursor
            .read()
            .map(|guard| *guard)
            .unwrap_or(CursorStyle::Arrow)
    }

    fn hides_cursor(&self, pos: Point2D, viewport: &VideoViewport) -> bool {
        viewport.is_valid()
            && viewport.contains_video(pos)
            && self.last_hide_cursor.load(Ordering::Relaxed)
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
        _window: &mut Window,
        cx: &mut App,
    ) -> VideoOverlayOutcome {
        if dispatch_visual_key_release(&event.keystroke, viewport, cx) {
            VideoOverlayOutcome::ConsumedAndNeedsRepaint
        } else {
            VideoOverlayOutcome::Ignored
        }
    }

    fn activate(&mut self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let (cursor, hide) = handle.0.update(cx, |ctrl, ctrl_cx| {
                if ctrl.active_family() != self.family {
                    ctrl.select_family(self.family, ctrl_cx);
                }
                (ctrl.cursor(), ctrl.hide_cursor())
            });
            self.sync_cursor(cursor, hide);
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
        self.sync_cursor(CursorStyle::Arrow, false);
    }

    fn cancel(&mut self, cx: &mut App) {
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let (cursor, hide) = handle.0.update(cx, |ctrl, ctrl_cx| {
                ctrl.cancel(ctrl_cx);
                (ctrl.cursor(), ctrl.hide_cursor())
            });
            self.sync_cursor(cursor, hide);
        }
    }
}
