use gpui::{
    App, BorrowAppContext as _, ClipboardItem, Context, CursorStyle, Entity, EventEmitter, Global,
    Keystroke, Modifiers, MouseButton, Window,
};
use hikari_seams::VideoViewport;
use hikari_shell::{
    CommandRegistry, HotkeyWindow, Keymap, VideoOverlayOutcome, VideoOverlayRegistry,
    VideoPointerEvent, VideoPointerKind, text_field_owns_key,
};
use hikari_subtitle::LineId;
use hikari_visual_tools::{
    Family, Key, Overlay, Pointer, PointerButton, PointerKind, ToolOption, ToolValue, ValueEdit,
    VideoView, VisualHost as _, VisualTool as LogicVisualTool, family_info, keys, make_visual_tool,
    rail_order,
};
use serde_json::Value;

use crate::host::{VisualHostBridge, VisualHostState};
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
    left_down: bool,
    right_down: bool,
    middle_down: bool,
    last_pointer: Option<(i32, i32)>,
    last_copied_coords: Option<String>,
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
            left_down: false,
            right_down: false,
            middle_down: false,
            last_pointer: None,
            last_copied_coords: None,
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

    pub fn cursor(&self) -> CursorStyle {
        pointer_shape_to_cursor(self.host.pointer_shape)
    }

    pub fn picked_lines(&self) -> &[LineId] {
        self.host.picker.picked()
    }

    pub fn pick_lines(&mut self, lines: Vec<LineId>, cx: &mut Context<Self>) {
        self.host.picker.pick(lines);
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.targets_changed(&mut bridge);
        bridge.flush_preview();
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn clear_picked_lines(&mut self, cx: &mut Context<Self>) {
        self.host.picker.clear();
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.targets_changed(&mut bridge);
        bridge.flush_preview();
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn sync_viewport(&mut self, viewport: &VideoViewport) {
        let valid = viewport.is_valid();
        if viewport.generation != self.viewport_generation || valid != self.viewport_valid {
            sync_video_view(&mut self.host.view, viewport);
            self.viewport_generation = viewport.generation;
            self.viewport_valid = valid;
            self.host.dirty_overlay = true;
        }
    }

    pub fn select_family(&mut self, family: Family, cx: &mut Context<Self>) {
        if self.family == family {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            self.tool.selected(&mut bridge);
            self.tool.reset(&mut bridge);
            bridge.flush_preview();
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
            bridge.flush_preview();
        }
        if let Some(next) = make_visual_tool(family) {
            self.family = family;
            self.tool = next;
            self.host.pointer_shape = hikari_visual_tools::PointerShape::Arrow;
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            self.tool.selected(&mut bridge);
            self.tool.reset(&mut bridge);
            bridge.flush_preview();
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
        next
    }

    pub fn reset(&mut self, cx: &mut Context<Self>) {
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.reset(&mut bridge);
        bridge.flush_preview();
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
        bridge.flush_preview();
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    pub fn options(&mut self, cx: &mut Context<Self>) -> Vec<ToolOption> {
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.options(&bridge)
    }

    pub fn set_option(&mut self, name: &str, value: i32, cx: &mut Context<Self>) -> bool {
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.set_option(name, value, &mut bridge);
            bridge.flush_preview();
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

    pub fn values(&mut self, cx: &mut Context<Self>) -> Vec<ToolValue> {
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
        let changed = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.set_value(name, text, &mut bridge, edit);
            bridge.flush_preview();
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
            Family::VectorClip | Family::Drawing | Family::TextOnPath | Family::Perspective
        )
    }

    pub fn handle_wheel(
        &mut self,
        steps: i32,
        mods: Modifiers,
        viewport: &VideoViewport,
        cx: &mut Context<Self>,
    ) -> bool {
        if steps == 0 || !self.takes_wheel(mods) {
            return false;
        }
        self.sync_viewport(viewport);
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
        if !self.tool.takes_wheel(&ptr, &bridge) {
            return false;
        }
        self.tool.pointer(&ptr, &mut bridge);
        bridge.flush_preview();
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
        let dpr = f64::from(viewport.scale_factor).max(1.0);
        let dev_x = ((event.position.x - viewport.stage_rect.x) * dpr).round() as i32;
        let dev_y = ((event.position.y - viewport.stage_rect.y) * dpr).round() as i32;
        self.last_pointer = Some((dev_x, dev_y));

        let button = match event.button {
            Some(MouseButton::Left) => PointerButton::Left,
            Some(MouseButton::Right) => PointerButton::Right,
            Some(MouseButton::Middle) => PointerButton::Middle,
            _ => PointerButton::None,
        };
        let kind = match event.kind {
            VideoPointerKind::Down => {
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
                PointerKind::Release
            }
            VideoPointerKind::Move => PointerKind::Move,
            VideoPointerKind::Leave => {
                self.left_down = false;
                self.right_down = false;
                self.middle_down = false;
                PointerKind::Leave
            }
            VideoPointerKind::DoubleClick => PointerKind::DoubleClick,
        };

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

        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.pointer(&ptr, &mut bridge);
        bridge.flush_preview();
        let repaint = self.host.dirty_overlay;
        if repaint {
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
        let used = {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let ok = self.tool.key(key, &mut bridge);
            bridge.flush_preview();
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
                .view_to_script(hikari_visual_tools::PointF::new(px as f32, py as f32));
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
        if self.host.dirty_overlay {
            let bridge = VisualHostBridge::new(&mut self.host, cx);
            self.cached_overlay = self.tool.overlay(&bridge);
            self.host.dirty_overlay = false;
        }
        &self.cached_overlay
    }

    pub fn paint(&mut self, viewport: &VideoViewport, window: &mut Window, cx: &mut Context<Self>) {
        self.sync_viewport(viewport);
        if self.host.dirty_overlay {
            let bridge = VisualHostBridge::new(&mut self.host, cx);
            self.cached_overlay = self.tool.overlay(&bridge);
            self.host.dirty_overlay = false;
        }
        paint_overlay(&self.cached_overlay, viewport, window, cx);
    }
}

impl Default for VisualToolsController {
    fn default() -> Self {
        Self::new()
    }
}

/// Switches the active visual tool on both [`VisualToolsController`] and [`VideoOverlayRegistry`].
pub fn activate_family(family: Family, cx: &mut App) {
    if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
        handle.0.update(cx, |ctrl, ctrl_cx| {
            ctrl.select_family(family, ctrl_cx);
        });
    }
    if cx.has_global::<VideoOverlayRegistry>() {
        cx.update_global::<VideoOverlayRegistry, _>(|reg, cx| {
            reg.set_active_tool(Some(family_tool_id(family)), cx);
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
}

/// Routes a key press to active visual-tool arrow nudge or `VIDEO_TOOL_*` hotkeys in video scope.
pub fn dispatch_visual_key_press(
    keymap: &Keymap,
    ks: &Keystroke,
    ctx: VisualKeyContext,
    viewport: &VideoViewport,
    window: Option<&mut Window>,
    cx: &mut App,
) -> VisualKeyOutcome {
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
