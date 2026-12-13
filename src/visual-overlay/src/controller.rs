use std::collections::BTreeSet;
use std::sync::Arc;

use gpui::{
    App, BorrowAppContext as _, ClipboardItem, Context, CursorStyle, Entity, EventEmitter, Global,
    Keystroke, Modifiers, MouseButton, Window,
};
use hikari_seams::{Point2D, VideoViewport};
use hikari_shell::{
    CommandRegistry, HotkeyWindow, Keymap, MediaSessionHandle, VideoOverlayOutcome,
    VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, text_field_owns_key,
};
use hikari_subtitle::{Line, LineId, SubtitleFormat};
use hikari_visual_tools::{
    AllTagsSetting, Family, Key, LastChange, LineWarning, Overlay, PointF, Pointer, PointerButton,
    PointerKind, PointerShape, Segment, SegmentEdit, ShapePreset, ToolNotice, ToolOption,
    ToolValue, ValueEdit, VideoView, VisualHost as _, VisualTool as LogicVisualTool,
    default_all_tags, default_shape_presets, family_info, keys, line_warning, make_visual_tool,
    rail_order,
};
use serde_json::Value;

use crate::host::{
    VisualHostBridge, VisualHostState, editable_session_entity, session_format,
    session_supports_visual_tools,
};
use crate::paint::{paint_overlay, pointer_shape_to_cursor, sync_video_view};

/// Returns the canonical `VideoOverlayRegistry` tool id for a visual tool [`Family`].
pub const fn family_tool_id(family: Family) -> &'static str {
    match family {
        Family::Crosshair => "visual.crosshair",
        Family::Position => "visual.position",
        Family::Move => "visual.move",
        Family::Scale => "visual.scale",
        Family::RotationZ => "visual.rotation_z",
        Family::RotationXY => "visual.rotation_xy",
        Family::RectangleClip => "visual.rectangle_clip",
        Family::VectorClip => "visual.vector_clip",
        Family::Drawing => "visual.drawing",
        Family::PositionShifter => "visual.position_shifter",
        Family::Hydra => "visual.hydra",
        Family::Perspective => "visual.perspective",
        Family::Gradient => "visual.gradient",
        Family::TextOnPath => "visual.text_on_path",
    }
}

/// Event emitted by [`VisualToolsController`] when the active tool, options, values, or overlay change.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VisualToolsChanged {
    pub family: Family,
}

/// Global handle to the active [`VisualToolsController`] entity.
#[derive(Clone)]
pub struct VisualToolsHandle(pub Entity<VisualToolsController>);

impl Global for VisualToolsHandle {}

/// Stateful GPUI controller bridging `hikari-visual-tools` to `hikari-shell` and the video canvas.
pub struct VisualToolsController {
    family: Family,
    tool: Box<dyn LogicVisualTool>,
    host: VisualHostState,
    viewport_generation: u64,
    viewport_valid: bool,
    viewport_needs_reset: bool,
    left_down: bool,
    right_down: bool,
    middle_down: bool,
    pointer_in_picture: bool,
    last_pointer: Option<(i32, i32)>,
    last_copied_coords: Option<String>,
    last_active_line: Option<LineId>,
    last_video_time_ms: i64,
    was_blocked: bool,
    cached_overlay: Overlay,
}

impl EventEmitter<VisualToolsChanged> for VisualToolsController {}

impl VisualToolsController {
    pub fn new() -> Self {
        let family = Family::Crosshair;
        let tool = make_visual_tool(family).expect("Crosshair family is always constructed");
        Self {
            family,
            tool,
            host: VisualHostState::default(),
            viewport_generation: 0,
            viewport_valid: false,
            viewport_needs_reset: false,
            left_down: false,
            right_down: false,
            middle_down: false,
            pointer_in_picture: false,
            last_pointer: None,
            last_copied_coords: None,
            last_active_line: None,
            last_video_time_ms: 0,
            was_blocked: false,
            cached_overlay: Overlay::default(),
        }
    }

    pub const fn active_family(&self) -> Family {
        self.family
    }

    pub fn video_view(&self) -> &VideoView {
        &self.host.view
    }

    pub fn last_copied_coords(&self) -> Option<&str> {
        self.last_copied_coords.as_deref()
    }

    pub fn rail_enabled(&self, cx: &App) -> bool {
        session_supports_visual_tools(cx)
    }

    pub fn has_editable_session(&self, cx: &App) -> bool {
        editable_session_entity(cx).is_some()
    }

    pub fn hide_cursor(&self) -> bool {
        self.family == Family::Crosshair
            && self.pointer_in_picture
            && !self.cached_overlay.is_empty()
    }

    pub fn cursor(&self) -> CursorStyle {
        if !self.pointer_in_picture && !self.gesture_active() {
            return CursorStyle::Arrow;
        }
        pointer_shape_to_cursor(self.host.pointer_shape)
    }

    pub fn pointer_in_picture(&self) -> bool {
        self.pointer_in_picture
    }

    pub fn picked_lines(&self) -> &[LineId] {
        self.host.picker.picked()
    }

    pub fn batch_count(&self) -> usize {
        self.host.picker.picked().len()
    }

    pub fn pick_lines(&mut self, lines: Vec<LineId>, cx: &mut Context<Self>) {
        self.host.picker.pick(lines);
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.targets_changed(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn pick_selected(&mut self, cx: &mut Context<Self>) -> usize {
        let selected: Vec<LineId> = editable_session_entity(cx)
            .map(|ent| {
                let s = ent.read(cx).session();
                s.document()
                    .lines()
                    .filter(|l| s.selection().selected.contains(&l.id))
                    .map(|l| l.id)
                    .collect()
            })
            .unwrap_or_default();
        let count = selected.len();
        self.pick_lines(selected, cx);
        count
    }

    pub fn clear_picked_lines(&mut self, cx: &mut Context<Self>) {
        self.host.picker.clear();
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.targets_changed(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn freehand_smoothing(&self, family: Family) -> Option<i32> {
        self.host.freehand_smoothing.get(&family).copied()
    }

    pub fn set_freehand_smoothing(&mut self, family: Family, smoothing: i32) {
        self.host.freehand_smoothing.insert(family, smoothing);
    }

    pub fn shape_presets(&self) -> Vec<ShapePreset> {
        self.host
            .shape_presets
            .clone()
            .unwrap_or_else(default_shape_presets)
    }

    pub fn set_shape_presets(&mut self, presets: Vec<ShapePreset>, cx: &mut Context<Self>) {
        self.host.shape_presets = Some(presets);
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.reset(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn all_tags_settings(&self) -> Vec<AllTagsSetting> {
        self.host
            .all_tags_settings
            .clone()
            .unwrap_or_else(default_all_tags)
    }

    pub fn set_all_tags_settings(&mut self, settings: Vec<AllTagsSetting>, cx: &mut Context<Self>) {
        self.host.all_tags_settings = Some(settings);
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.reset(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn set_hidden_lines(&mut self, hidden: BTreeSet<LineId>, cx: &mut Context<Self>) {
        self.host.hidden_lines_filter = if hidden.is_empty() {
            None
        } else {
            Some(hidden)
        };
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.targets_changed(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn set_ignore_filtered(&mut self, ignore: bool, cx: &mut Context<Self>) {
        self.host.ignore_filtered = ignore;
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.targets_changed(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn set_editor_selection(&mut self, from: usize, to: usize) {
        self.host.editor_selection = (from, to);
    }

    pub fn editor_selection(&self) -> (usize, usize) {
        self.host.editor_selection
    }

    pub fn video_time_ms(&mut self, cx: &mut Context<Self>) -> i64 {
        self.host.sync_from_app(cx);
        self.host.video_time_ms
    }

    pub fn take_notices(&mut self) -> Vec<ToolNotice> {
        std::mem::take(&mut self.host.pending_notices)
    }

    pub fn last_notice(&self) -> Option<&ToolNotice> {
        self.host.pending_notices.last()
    }

    pub fn preview_lines(&mut self, cx: &mut Context<Self>) -> Vec<Line> {
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.preview_lines(&bridge)
    }

    pub fn preview_ass_bytes(&self, cx: &App) -> Option<Arc<[u8]>> {
        let media = cx.try_global::<MediaSessionHandle>()?.0.read(cx);
        let ov = media.preview_override();
        ov.active.then(|| ov.ass_bytes.clone())
    }

    pub fn warning(&mut self, cx: &mut Context<Self>) -> LineWarning {
        self.sync_session(cx);
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        compute_warning(self.family, self.tool.as_ref(), &bridge)
    }

    /// Synchronizes controller state with active session format, selection, and video time.
    pub fn sync_session(&mut self, cx: &mut Context<Self>) {
        if !self.rail_enabled(cx) && self.family != Family::Crosshair {
            {
                let mut bridge = VisualHostBridge::new(&mut self.host, cx);
                bridge.cancel_gesture();
                bridge.flush_preview(None);
            }
            if let Some(crosshair) = make_visual_tool(Family::Crosshair) {
                self.family = Family::Crosshair;
                self.tool = crosshair;
                self.host.pointer_shape = PointerShape::Arrow;
                self.host.dirty_overlay = true;
                self.cached_overlay = Overlay::default();
            }
        }

        let active_line = editable_session_entity(cx).and_then(|e| e.read(cx).selection().active);
        let line_changed = active_line != self.last_active_line;
        if line_changed {
            self.last_active_line = active_line;
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            if bridge.gesture().is_some() {
                bridge.cancel_gesture();
            }
            self.tool.reset(&mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            self.host.dirty_overlay = true;
        }

        if self.viewport_needs_reset && !self.gesture_active() {
            self.viewport_needs_reset = false;
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            self.tool.reset(&mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            self.host.dirty_overlay = true;
        }

        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        if bridge.state.video_time_ms != self.last_video_time_ms {
            self.last_video_time_ms = bridge.state.video_time_ms;
            bridge.state.dirty_overlay = true;
        }
        let blocked =
            compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None;
        if blocked && !self.was_blocked {
            self.was_blocked = true;
            if bridge.gesture().is_some() {
                bridge.cancel_gesture();
            }
            self.tool.blocked(&mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            self.host.dirty_overlay = true;
        } else if !blocked && self.was_blocked {
            self.was_blocked = false;
            bridge.state.dirty_overlay = true;
            bridge.flush_preview(Some(self.tool.as_ref()));
        }
    }

    pub fn sync_viewport(&mut self, viewport: &VideoViewport) {
        let valid = viewport.is_valid();
        if viewport.generation != self.viewport_generation || valid != self.viewport_valid {
            sync_video_view(&mut self.host.view, viewport);
            self.viewport_generation = viewport.generation;
            self.viewport_valid = valid;
            self.viewport_needs_reset = true;
            self.host.dirty_overlay = true;
        }
    }

    pub fn select_family(&mut self, family: Family, cx: &mut Context<Self>) {
        if family != Family::Crosshair && !self.rail_enabled(cx) {
            self.sync_session(cx);
            return;
        }
        self.last_active_line =
            editable_session_entity(cx).and_then(|e| e.read(cx).selection().active);
        if self.family == family {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            self.tool.selected(&mut bridge);
            self.tool.reset(&mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
            return;
        }
        {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            bridge.cancel_gesture();
            bridge.flush_preview(None);
        }
        if let Some(next) = make_visual_tool(family) {
            self.family = family;
            self.tool = next;
            self.host.pointer_shape = PointerShape::Arrow;
            self.was_blocked = false;
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            self.tool.selected(&mut bridge);
            self.tool.reset(&mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
    }

    /// Toggles `family`: clicking the active non-Crosshair tool returns to `Family::Crosshair`.
    pub fn toggle_family(&mut self, family: Family, cx: &mut Context<Self>) -> Family {
        let next = if self.family == family && family != Family::Crosshair {
            Family::Crosshair
        } else {
            family
        };
        self.select_family(next, cx);
        self.family
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) {
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.reset(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn cancel(&mut self, cx: &mut Context<Self>) {
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        bridge.cancel_gesture();
        self.tool.reset(&mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.left_down = false;
        self.right_down = false;
        self.middle_down = false;
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    /// Handles Escape: cancels an active gesture or pending multi-step tool state without creating a history step.
    pub fn escape(&mut self, cx: &mut Context<Self>) -> bool {
        let had_gesture = self.host.gesture.is_some();
        let handled = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            if had_gesture {
                bridge.cancel_gesture();
                self.tool.reset(&mut bridge);
                bridge.flush_preview(Some(self.tool.as_ref()));
                true
            } else if self.tool.has_pending() {
                let ok = self.tool.cancel_pending(&mut bridge);
                bridge.flush_preview(Some(self.tool.as_ref()));
                ok
            } else {
                false
            }
        };
        if handled {
            self.left_down = false;
            self.right_down = false;
            self.middle_down = false;
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        handled
    }

    pub fn options(&mut self, cx: &mut Context<Self>) -> Vec<ToolOption> {
        self.sync_session(cx);
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.options(&bridge)
    }

    pub fn set_option(&mut self, name: &str, value: i32, cx: &mut Context<Self>) -> bool {
        self.sync_session(cx);
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.set_option(name, value, &mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            ok
        };
        if changed {
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        changed
    }

    pub fn preview_option(&mut self, name: &str, index: i32, cx: &mut Context<Self>) {
        self.sync_session(cx);
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.preview_option(name, index, &mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn values(&mut self, cx: &mut Context<Self>) -> Vec<ToolValue> {
        self.sync_session(cx);
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.values(&bridge)
    }

    pub fn set_value(
        &mut self,
        name: &str,
        text: &str,
        edit: ValueEdit,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_session(cx);
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.set_value(name, text, &mut bridge, edit);
            bridge.flush_preview(Some(self.tool.as_ref()));
            ok
        };
        if changed {
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        changed
    }

    pub fn mark_value(&mut self, name: &str, cx: &mut Context<Self>) -> bool {
        self.sync_session(cx);
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.mark_value(name, &mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            ok
        };
        if changed {
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        changed
    }

    pub fn last_change(&mut self, cx: &mut Context<Self>) -> Option<LastChange> {
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.last_change(&bridge)
    }

    pub fn edit_last_change(&mut self, name: &str, text: &str, cx: &mut Context<Self>) -> bool {
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.edit_last_change(name, text, &mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            ok
        };
        if changed {
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        changed
    }

    pub fn dismiss_last_change(&mut self, cx: &mut Context<Self>) {
        self.tool.dismiss_last_change();
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn segment_at(
        &mut self,
        pos: Point2D,
        viewport: &VideoViewport,
        cx: &mut Context<Self>,
    ) -> Option<Segment> {
        self.sync_viewport(viewport);
        self.sync_session(cx);
        let dpr = f64::from(viewport.scale_factor).max(1.0);
        let dev = PointF::new(
            ((pos.x - viewport.stage_rect.x) * dpr) as f32,
            ((pos.y - viewport.stage_rect.y) * dpr) as f32,
        );
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.segment_at(dev, &bridge)
    }

    pub fn edit_segment(
        &mut self,
        segment: Segment,
        edit: SegmentEdit,
        pos: Point2D,
        viewport: &VideoViewport,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_viewport(viewport);
        self.sync_session(cx);
        let dpr = f64::from(viewport.scale_factor).max(1.0);
        let dev = PointF::new(
            ((pos.x - viewport.stage_rect.x) * dpr) as f32,
            ((pos.y - viewport.stage_rect.y) * dpr) as f32,
        );
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.edit_segment(segment, edit, dev, &mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            ok
        };
        if changed {
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        changed
    }

    pub fn takes_wheel(&self, mods: Modifiers) -> bool {
        if mods.control {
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

    pub fn handle_wheel(
        &mut self,
        steps: i32,
        mods: Modifiers,
        viewport: &VideoViewport,
        cx: &mut Context<Self>,
    ) -> bool {
        if steps == 0 || !self.takes_wheel(mods) || !self.rail_enabled(cx) {
            return false;
        }
        self.sync_viewport(viewport);
        self.sync_session(cx);
        let (x, y) = self.last_pointer.unwrap_or((0, 0));
        let ptr = Pointer {
            kind: PointerKind::Wheel,
            x,
            y,
            wheel_steps: steps,
            shift: mods.shift,
            control: mods.control,
            alt: mods.alt,
            left_down: self.left_down,
            right_down: self.right_down,
            middle_down: self.middle_down,
            ..Pointer::default()
        };
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        if compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None
            || !self.tool.takes_wheel(&ptr, &bridge)
        {
            return false;
        }
        self.tool.pointer(&ptr, &mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
        true
    }

    pub fn handle_pointer(
        &mut self,
        event: &VideoPointerEvent,
        viewport: &VideoViewport,
        cx: &mut Context<Self>,
    ) -> VideoOverlayOutcome {
        self.sync_viewport(viewport);
        self.sync_session(cx);

        if !self.has_editable_session(cx) {
            self.left_down = false;
            self.right_down = false;
            self.middle_down = false;
            self.pointer_in_picture = false;
            self.cached_overlay = Overlay::default();
            return VideoOverlayOutcome::Ignored;
        }

        let was_in_picture = self.pointer_in_picture;
        let in_picture = viewport.contains_video(event.position);
        let dragging =
            self.left_down || self.right_down || self.middle_down || self.gesture_active();

        if !in_picture && !dragging {
            if self.pointer_in_picture {
                self.pointer_in_picture = false;
                self.last_pointer = None;
                self.host.pointer_shape = PointerShape::Arrow;
                let leave = Pointer {
                    kind: PointerKind::Leave,
                    ..Pointer::default()
                };
                let mut bridge = VisualHostBridge::new(&mut self.host, cx);
                self.tool.pointer(&leave, &mut bridge);
                bridge.flush_preview(Some(self.tool.as_ref()));
                self.host.dirty_overlay = true;
                let bridge = VisualHostBridge::new(&mut self.host, cx);
                self.cached_overlay = self.tool.overlay(&bridge);
                self.host.dirty_overlay = false;
                cx.emit(VisualToolsChanged {
                    family: self.family,
                });
                cx.notify();
            }
            return VideoOverlayOutcome::Ignored;
        }

        let dpr = f64::from(viewport.scale_factor).max(1.0);
        let dev_x = ((event.position.x - viewport.stage_rect.x) * dpr).round() as i32;
        let dev_y = ((event.position.y - viewport.stage_rect.y) * dpr).round() as i32;

        let button = match event.button {
            Some(MouseButton::Left) => PointerButton::Left,
            Some(MouseButton::Right) => PointerButton::Right,
            Some(MouseButton::Middle) => PointerButton::Middle,
            _ => PointerButton::None,
        };
        let kind = match event.kind {
            VideoPointerKind::Down => {
                self.pointer_in_picture = in_picture;
                match button {
                    PointerButton::Left => self.left_down = true,
                    PointerButton::Right => self.right_down = true,
                    PointerButton::Middle => self.middle_down = true,
                    PointerButton::None => {}
                }
                PointerKind::Press
            }
            VideoPointerKind::Up => {
                match button {
                    PointerButton::Left => self.left_down = false,
                    PointerButton::Right => self.right_down = false,
                    PointerButton::Middle => self.middle_down = false,
                    PointerButton::None => {}
                }
                self.pointer_in_picture = in_picture;
                PointerKind::Release
            }
            VideoPointerKind::Move => {
                self.pointer_in_picture = in_picture;
                PointerKind::Move
            }
            VideoPointerKind::Leave => {
                self.pointer_in_picture = false;
                self.left_down = false;
                self.right_down = false;
                self.middle_down = false;
                self.last_pointer = None;
                self.host.pointer_shape = PointerShape::Arrow;
                PointerKind::Leave
            }
            VideoPointerKind::DoubleClick => {
                self.pointer_in_picture = in_picture;
                PointerKind::DoubleClick
            }
        };

        if kind != PointerKind::Leave {
            self.last_pointer = Some((dev_x, dev_y));
        }

        let non_ass = session_format(cx) != Some(SubtitleFormat::Ass);
        if non_ass
            && matches!(
                kind,
                PointerKind::Press | PointerKind::Release | PointerKind::DoubleClick
            )
        {
            return VideoOverlayOutcome::Consumed;
        }

        let ptr = Pointer {
            kind,
            x: dev_x,
            y: dev_y,
            button,
            left_down: self.left_down,
            right_down: self.right_down,
            middle_down: self.middle_down,
            shift: event.modifiers.shift,
            control: event.modifiers.control,
            alt: event.modifiers.alt,
            wheel_steps: 0,
        };

        let blocked = {
            let bridge = VisualHostBridge::new(&mut self.host, cx);
            compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None
        };
        if blocked {
            if !self.was_blocked {
                self.was_blocked = true;
                let mut bridge = VisualHostBridge::new(&mut self.host, cx);
                bridge.cancel_gesture();
                self.tool.blocked(&mut bridge);
                bridge.flush_preview(Some(self.tool.as_ref()));
            }
            return VideoOverlayOutcome::Ignored;
        }

        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        if !was_in_picture && in_picture && kind != PointerKind::Leave {
            let enter = Pointer {
                kind: PointerKind::Enter,
                x: dev_x,
                y: dev_y,
                shift: event.modifiers.shift,
                control: event.modifiers.control,
                alt: event.modifiers.alt,
                ..Pointer::default()
            };
            self.tool.pointer(&enter, &mut bridge);
        }
        self.tool.pointer(&ptr, &mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        let repaint = self.host.dirty_overlay;
        if repaint {
            let bridge = VisualHostBridge::new(&mut self.host, cx);
            self.cached_overlay = self.tool.overlay(&bridge);
            self.host.dirty_overlay = false;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
            VideoOverlayOutcome::ConsumedAndNeedsRepaint
        } else {
            VideoOverlayOutcome::Consumed
        }
    }

    pub fn gesture_active(&self) -> bool {
        self.host.gesture.is_some()
    }

    pub fn takes_key(&self, key: &Key) -> bool {
        self.tool.takes_key(key)
    }

    pub fn handle_key(&mut self, key: &Key, cx: &mut Context<Self>) -> bool {
        self.sync_session(cx);
        let used = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            if compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None {
                return false;
            }
            let ok = self.tool.key(key, &mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            ok
        };
        if used {
            self.host.dirty_overlay = true;
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
        used
    }

    /// Copies the current video pointer's script coordinates (`x,y`) to the clipboard.
    pub fn copy_coords(&mut self, cx: &mut Context<Self>) -> Option<String> {
        let vals = self.values(cx);
        let x = vals.iter().find(|v| v.name == "x").map(|v| v.text.as_str());
        let y = vals.iter().find(|v| v.name == "y").map(|v| v.text.as_str());
        let formatted = if let (Some(x), Some(y)) = (x, y)
            && !x.is_empty()
            && !y.is_empty()
        {
            format!("{x},{y}")
        } else if let Some((px, py)) = self.last_pointer {
            let script = self
                .host
                .view
                .view_to_script(PointF::new(px as f32, py as f32));
            format!("{},{}", script.x.round() as i32, script.y.round() as i32)
        } else {
            return None;
        };
        cx.write_to_clipboard(ClipboardItem::new_string(formatted.clone()));
        self.last_copied_coords = Some(formatted.clone());
        Some(formatted)
    }

    pub fn active_overlay(&mut self, viewport: &VideoViewport, cx: &mut Context<Self>) -> &Overlay {
        self.sync_viewport(viewport);
        self.sync_session(cx);
        if !self.has_editable_session(cx) {
            self.cached_overlay = Overlay::default();
            self.host.dirty_overlay = false;
            return &self.cached_overlay;
        }
        if self.host.dirty_overlay {
            let bridge = VisualHostBridge::new(&mut self.host, cx);
            if compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None {
                self.cached_overlay = Overlay::default();
            } else {
                self.cached_overlay = self.tool.overlay(&bridge);
            }
            self.host.dirty_overlay = false;
        }
        &self.cached_overlay
    }

    pub fn paint(&mut self, viewport: &VideoViewport, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_viewport(viewport);
        self.sync_session(cx);
        if !self.has_editable_session(cx) {
            return;
        }
        if self.host.dirty_overlay {
            let bridge = VisualHostBridge::new(&mut self.host, cx);
            if compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None {
                self.cached_overlay = Overlay::default();
            } else {
                self.cached_overlay = self.tool.overlay(&bridge);
            }
            self.host.dirty_overlay = false;
        }
        paint_overlay(&self.cached_overlay, viewport, window, cx);
    }
}

fn compute_warning(
    family: Family,
    tool: &dyn LogicVisualTool,
    bridge: &VisualHostBridge<'_>,
) -> LineWarning {
    if family == Family::Crosshair || !tool.warns_outside_line() || !bridge.state.has_video {
        return LineWarning::None;
    }
    if let Some(w) = tool.warning(bridge) {
        return w;
    }
    let Some(session) = bridge.session() else {
        return LineWarning::None;
    };
    let Some(active) = bridge.active_line() else {
        return LineWarning::None;
    };
    let Some(line) = session.document().line(active) else {
        return LineWarning::None;
    };
    line_warning(family, line, bridge.video_time_ms())
}

impl Default for VisualToolsController {
    fn default() -> Self {
        Self::new()
    }
}

/// Switches the active visual tool on both [`VisualToolsController`] and [`VideoOverlayRegistry`].
pub fn activate_family(family: Family, cx: &mut App) {
    let actual = if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
        handle.0.update(cx, |ctrl, ctrl_cx| {
            ctrl.select_family(family, ctrl_cx);
            ctrl.active_family()
        })
    } else {
        family
    };
    if cx.has_global::<VideoOverlayRegistry>() {
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            reg.set_active_tool(Some(family_tool_id(actual)), cx);
        });
    } else {
        cx.defer(move |cx| {
            if cx.has_global::<VideoOverlayRegistry>() {
                cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                    reg.set_active_tool(Some(family_tool_id(actual)), cx);
                });
            }
        });
    }
}

/// Toggles `family` on both [`VisualToolsController`] and [`VideoOverlayRegistry`].
pub fn toggle_family(family: Family, cx: &mut App) -> Family {
    let next = if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
        handle
            .0
            .update(cx, |ctrl, ctrl_cx| ctrl.toggle_family(family, ctrl_cx))
    } else {
        family
    };
    if cx.has_global::<VideoOverlayRegistry>() {
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            reg.set_active_tool(Some(family_tool_id(next)), cx);
        });
    } else {
        cx.defer(move |cx| {
            if cx.has_global::<VideoOverlayRegistry>() {
                cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
                    reg.set_active_tool(Some(family_tool_id(next)), cx);
                });
            }
        });
    }
    next
}

/// Focus and hover context supplied when routing a keystroke to visual tool hotkeys and arrow nudge.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VisualKeyContext {
    pub video_focused: bool,
    pub video_hovered: bool,
    pub in_text_field: bool,
    pub allow_numpad_hotkeys: bool,
}

/// Outcome of routing a key press through visual tool arrow nudge and `HotkeyWindow::Video` tool hotkeys.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum VisualKeyOutcome {
    Ignored,
    Consumed,
    ConsumedAndFocusVideo,
}

fn is_plain_text_key(ks: &Keystroke) -> bool {
    !ks.modifiers.control
        && !ks.modifiers.alt
        && !ks.modifiers.platform
        && ks.key.len() == 1
        && (32..127).contains(&ks.key.as_bytes()[0])
}

fn gpui_keystroke_to_visual_key(ks: &Keystroke, release: bool) -> Option<Key> {
    let code = match ks.key.to_ascii_lowercase().as_str() {
        "left" => keys::LEFT,
        "up" => keys::UP,
        "right" => keys::RIGHT,
        "down" => keys::DOWN,
        "enter" | "return" => keys::RETURN,
        "numpadenter" => keys::ENTER,
        "delete" => keys::DELETE,
        "a" if ks.modifiers.control => keys::A,
        _ => return None,
    };
    Some(Key {
        key: code,
        release,
        auto_repeat: false,
        control: ks.modifiers.control,
        shift: ks.modifiers.shift,
        alt: ks.modifiers.alt,
    })
}

fn is_visual_tool_hotkey(action: &str) -> bool {
    rail_order()
        .iter()
        .any(|&family| family_info(family).hotkey == action)
        || matches!(
            action,
            "VIDEO_VECTOR_CLIP_DRAG"
                | "VIDEO_VECTOR_CLIP_LINE"
                | "VIDEO_VECTOR_CLIP_BEZIER"
                | "VIDEO_VECTOR_CLIP_BSPLINE"
                | "VIDEO_VECTOR_CLIP_POINT"
                | "VIDEO_VECTOR_CLIP_DELETE"
                | "VIDEO_VECTOR_CLIP_FREEHAND"
                | "VIDEO_VECTOR_CLIP_INVERT"
                | "VIDEO_COPY_COORDS"
        )
}

/// Routes a key press to active visual-tool Escape, arrow nudge, or `VIDEO_TOOL_*` hotkeys in video scope.
pub fn dispatch_visual_key_press(
    keymap: &Keymap,
    ks: &Keystroke,
    ctx: VisualKeyContext,
    viewport: &VideoViewport,
    window: Option<&mut Window>,
    cx: &mut App,
) -> VisualKeyOutcome {
    if ks.key.eq_ignore_ascii_case("escape") {
        if VideoOverlayRegistry::cancel_point_pick_global(cx) {
            return VisualKeyOutcome::Consumed;
        }
        if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
            let cancelled = handle.0.update(cx, |ctrl, ctrl_cx| ctrl.escape(ctrl_cx));
            if cancelled {
                return VisualKeyOutcome::Consumed;
            }
        }
        return VisualKeyOutcome::Ignored;
    }

    if ctx.in_text_field
        && (is_plain_text_key(ks) || text_field_owns_key(ks, ctx.allow_numpad_hotkeys))
    {
        return VisualKeyOutcome::Ignored;
    }
    if !ctx.video_focused && !ctx.video_hovered {
        return VisualKeyOutcome::Ignored;
    }

    if let Some(vkey) = gpui_keystroke_to_visual_key(ks, false)
        && let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned()
    {
        let consumed = handle.0.update(cx, |ctrl, ctrl_cx| {
            ctrl.sync_viewport(viewport);
            ctrl.takes_key(&vkey) && ctrl.handle_key(&vkey, ctrl_cx)
        });
        if consumed {
            return VisualKeyOutcome::Consumed;
        }
    }

    let Some(action) = keymap.resolve_keystroke(
        HotkeyWindow::Video,
        ks,
        ctx.in_text_field,
        ctx.allow_numpad_hotkeys,
    ) else {
        return VisualKeyOutcome::Ignored;
    };
    if !is_visual_tool_hotkey(action) {
        return VisualKeyOutcome::Ignored;
    }
    let result = CommandRegistry::dispatch_global(action, &Value::Null, window, cx);
    if result.is_ok() {
        if ctx.video_focused {
            VisualKeyOutcome::Consumed
        } else {
            VisualKeyOutcome::ConsumedAndFocusVideo
        }
    } else {
        VisualKeyOutcome::Ignored
    }
}

/// Delivers a key release to the active visual tool even if hover left the video panel mid-nudge.
pub fn dispatch_visual_key_release(ks: &Keystroke, viewport: &VideoViewport, cx: &mut App) -> bool {
    let Some(vkey) = gpui_keystroke_to_visual_key(ks, true) else {
        return false;
    };
    let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() else {
        return false;
    };
    handle.0.update(cx, |ctrl, ctrl_cx| {
        if !ctrl.gesture_active() && !ctrl.takes_key(&vkey) {
            return false;
        }
        ctrl.sync_viewport(viewport);
        ctrl.handle_key(&vkey, ctrl_cx)
    })
}
