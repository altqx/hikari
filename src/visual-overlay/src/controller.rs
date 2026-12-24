use std::collections::BTreeMap;
use std::sync::Arc;

use gpui::{
    App, ClipboardItem, Context, CursorStyle, Entity, EntityId, EventEmitter, Keystroke, Modifiers,
    MouseButton, Subscription, Window,
};
use hikari_seams::{Point2D, VideoViewport};
use hikari_settings::{WindowId, ids};
use hikari_shell::{
    CommandRegistry, HotkeyWindow, Keymap, SettingsChanged, SettingsEntity, VideoOverlayOutcome,
    VideoOverlayRegistry, VideoPointerEvent, VideoPointerKind, VideoWheelEvent, command_window,
    text_field_owns_key,
};
use hikari_subtitle::{Line, LineId, SubtitleFormat};
use hikari_visual_tools::{
    AllTagsSetting, Family, Key, LastChange, LineWarning, Overlay, PointF, Pointer, PointerButton,
    PointerKind, PointerShape, Renamed, Segment, SegmentEdit, ShapePreset, ToolOption, ToolValue,
    ValueEdit, VideoView, VisualHost as _, VisualTool as LogicVisualTool, copy_coordinates_text,
    default_all_tags, family_info, keys, line_warning, make_visual_tool, rail_order,
};
use hikari_workspace::list_files::ListFile;
use serde_json::Value;

use crate::host::{
    VisualHostBridge, VisualHostState, editable_session_entity, session_format,
    session_supports_visual_tools,
};
use crate::paint::{paint_overlay, pointer_shape_to_cursor, sync_video_view};
use crate::preset_lists::PresetList;
use crate::window_tools::{reload_lists_except, tools_in, tools_of, visual_tools};

/// The id of a visual tool [`Family`] in command results.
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

/// Tools that are not active, kept so each still has its options when it is chosen again.
#[derive(Default)]
struct ToolShelf(BTreeMap<Family, Box<dyn LogicVisualTool>>);

impl ToolShelf {
    fn take(&mut self, family: Family) -> Option<Box<dyn LogicVisualTool>> {
        self.0.remove(&family).or_else(|| make_visual_tool(family))
    }

    fn find_mut<'a>(
        &'a mut self,
        wanted: Family,
        active: Family,
        tool: &'a mut Box<dyn LogicVisualTool>,
    ) -> Option<&'a mut Box<dyn LogicVisualTool>> {
        if wanted == active {
            Some(tool)
        } else {
            self.0.get_mut(&wanted)
        }
    }
}

fn shape_row(drawing: &dyn LogicVisualTool, bridge: &VisualHostBridge<'_>) -> i32 {
    drawing
        .options(bridge)
        .iter()
        .find(|o| o.name == "shape")
        .map_or(0, |o| o.index.max(0))
}

fn new_name(name: &str, renamed: &[Renamed]) -> String {
    renamed.iter().fold(name.to_owned(), |name, r| {
        if name == r.from { r.to.clone() } else { name }
    })
}

/// What the active tool last read, so it reads again when any of it changes.
#[derive(Default, PartialEq, Eq)]
struct SeenLine {
    session: Option<EntityId>,
    revision: u64,
    active: Option<LineId>,
    draft: Option<(Vec<u8>, Vec<u8>)>,
}

impl SeenLine {
    fn now(shell: WindowId, cx: &App) -> Self {
        let Some(entity) = editable_session_entity(shell, cx) else {
            return Self::default();
        };
        let session = entity.read(cx).session();
        let active = session.selection().active;
        Self {
            session: Some(entity.entity_id()),
            revision: session.revision(),
            active,
            draft: session
                .draft_record()
                .filter(|line| Some(line.id) == active)
                .map(|line| (line.text, line.translation)),
        }
    }
}

/// Stateful GPUI controller bridging `hikari-visual-tools` to `hikari-shell` and the video canvas.
pub struct VisualToolsController {
    family: Family,
    tool: Box<dyn LogicVisualTool>,
    shelf: ToolShelf,
    host: VisualHostState,
    viewport: VideoViewport,
    tool_needs_reset: bool,
    tool_fonts: u64,
    tool_motion: PointF,
    left_down: bool,
    right_down: bool,
    middle_down: bool,
    pointer_in_picture: bool,
    last_pointer: Option<(i32, i32)>,
    last_copied_coords: Option<String>,
    seen: SeenLine,
    last_video_time_ms: i64,
    was_blocked: bool,
    cached_overlay: Overlay,
    settings_subscription: Option<Subscription>,
}

impl EventEmitter<VisualToolsChanged> for VisualToolsController {}

impl VisualToolsController {
    /// The visual tools of the shell window `shell`, which act on that window's current document.
    pub fn new(shell: WindowId) -> Self {
        let family = Family::Crosshair;
        let tool = make_visual_tool(family).expect("Crosshair family is always constructed");
        Self {
            family,
            tool,
            shelf: ToolShelf::default(),
            host: VisualHostState::new(shell),
            viewport: VideoViewport::default(),
            tool_needs_reset: false,
            tool_fonts: 0,
            tool_motion: PointF::default(),
            left_down: false,
            right_down: false,
            middle_down: false,
            pointer_in_picture: false,
            last_pointer: None,
            last_copied_coords: None,
            seen: SeenLine::default(),
            last_video_time_ms: 0,
            was_blocked: false,
            cached_overlay: Overlay::default(),
            settings_subscription: None,
        }
    }

    pub fn shell(&self) -> WindowId {
        self.host.shell
    }

    pub fn handle_scale(&self) -> f32 {
        self.host.handle_scale
    }

    pub fn warnings_off(&self) -> bool {
        self.host.warnings_off
    }

    /// Subscribes to `settings` so `video.handleSize`, `video.vectorClipSmoothing`,
    /// `video.drawingSmoothing` and `video.visualWarningsOff` apply live.
    pub fn attach_settings(&mut self, settings: Entity<SettingsEntity>, cx: &mut Context<Self>) {
        self.sync_from_settings(&settings, cx);
        self.settings_subscription = Some(cx.subscribe(
            &settings,
            |this, entity, _event: &SettingsChanged, cx| {
                this.sync_from_settings(&entity, cx);
            },
        ));
    }

    pub fn sync_from_settings(
        &mut self,
        settings: &Entity<SettingsEntity>,
        cx: &mut Context<Self>,
    ) {
        let (next_scale, next_vc, next_dr, next_warnings_off) = {
            let settings = settings.read(cx);
            let win = WindowId(0);
            (
                (settings.integer(ids::VIDEO_HANDLE_SIZE, win).clamp(50, 400) as f32) / 100.0,
                settings
                    .integer(ids::VIDEO_VECTOR_CLIP_SMOOTHING, win)
                    .clamp(0, 100) as i32,
                settings
                    .integer(ids::VIDEO_DRAWING_SMOOTHING, win)
                    .clamp(0, 100) as i32,
                settings.boolean(ids::VIDEO_VISUAL_WARNINGS_OFF, win),
            )
        };

        let scale_changed = (self.host.handle_scale - next_scale).abs() > f32::EPSILON;
        let vc_changed = self
            .host
            .freehand_smoothing
            .get(&Family::VectorClip)
            .copied()
            != Some(next_vc);
        let dr_changed =
            self.host.freehand_smoothing.get(&Family::Drawing).copied() != Some(next_dr);
        let warnings_off_changed = self.host.warnings_off != next_warnings_off;

        self.host.handle_scale = next_scale;
        self.host
            .freehand_smoothing
            .insert(Family::VectorClip, next_vc);
        self.host
            .freehand_smoothing
            .insert(Family::Drawing, next_dr);
        self.host.warnings_off = next_warnings_off;

        let mut changed = scale_changed || vc_changed || dr_changed || warnings_off_changed;
        if scale_changed || warnings_off_changed {
            self.host.dirty_overlay = true;
        }
        if (vc_changed || dr_changed)
            && self.host.gesture.is_none()
            && matches!(self.family, Family::VectorClip | Family::Drawing)
            && let Some(smoothing) = self.host.freehand_smoothing.get(&self.family).copied()
        {
            let target_text = smoothing.to_string();
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            let needs_update = self
                .tool
                .values(&bridge)
                .into_iter()
                .any(|v| v.name == "smoothing" && v.text != target_text);
            if needs_update {
                let _ =
                    self.tool
                        .set_value("smoothing", &target_text, &mut bridge, ValueEdit::Commit);
                bridge.flush_preview(Some(self.tool.as_ref()));
                self.host.dirty_overlay = true;
                changed = true;
            }
        }
        if changed {
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
        }
    }

    /// Whether the active tool uses middle-button drags, which otherwise pan the video.
    pub fn takes_middle_button(&self) -> bool {
        self.tool.takes_middle_button()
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
        session_supports_visual_tools(self.shell(), cx)
    }

    pub fn has_editable_session(&self, cx: &App) -> bool {
        editable_session_entity(self.shell(), cx).is_some()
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
        self.follow_document(cx);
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
        let selected: Vec<LineId> = editable_session_entity(self.shell(), cx)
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

    /// The named handle rows the active tool draws on the frame now, in row order.
    pub fn handle_rows(&self) -> Vec<i32> {
        let mut rows: Vec<i32> = self.cached_overlay.named.iter().map(|h| h.name).collect();
        rows.sort_unstable();
        rows.dedup();
        rows
    }

    /// The named handle under the pointer and the pointer's logical stage position, for the handle tip.
    pub fn hovered_handle(&self) -> Option<(i32, f32, f32)> {
        if self.gesture_active() || !self.pointer_in_picture {
            return None;
        }
        let (x, y) = self.last_pointer?;
        let row = hikari_visual_tools::named_handle_at(
            &self.cached_overlay,
            PointF::new(x as f32, y as f32),
        )?;
        let v = &self.host.view;
        Some((
            row,
            v.to_logical(f64::from(x)) as f32,
            v.to_logical(f64::from(y)) as f32,
        ))
    }

    pub fn video_rect_logical(&self) -> Option<(f32, f32, f32, f32)> {
        if !self.viewport.is_valid() {
            return None;
        }
        let r = self.host.view.frame_rect();
        let v = &self.host.view;
        Some((
            v.to_logical(r.left) as f32,
            v.to_logical(r.top) as f32,
            v.to_logical(r.width) as f32,
            v.to_logical(r.height) as f32,
        ))
    }

    pub fn target_count(&mut self, cx: &mut Context<Self>) -> usize {
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        let targets = bridge.batch_targets();
        if !hikari_visual_tools::transform::several_lines(&targets, bridge.active_line()) {
            return targets.len();
        }
        match bridge.shown_lines() {
            Some(shown) => targets.iter().filter(|&&id| shown(id)).count(),
            None => targets.len(),
        }
    }

    pub fn freehand_smoothing(&self, family: Family) -> Option<i32> {
        self.host.freehand_smoothing.get(&family).copied()
    }

    pub fn set_freehand_smoothing(&mut self, family: Family, smoothing: i32) {
        self.host.freehand_smoothing.insert(family, smoothing);
    }

    /// Every shape preset, including the user's own that a project preset of the same name hides.
    pub fn shape_presets(&self) -> &[ShapePreset] {
        self.host.shape_presets.tiered()
    }

    pub(crate) fn has_project_shapes(&self) -> bool {
        self.host.shape_presets.has_project()
    }

    pub(crate) fn has_project_tags(&self) -> bool {
        self.host.all_tags_settings.has_project()
    }

    /// Every tag definition, including the user's own that a project tag of the same name hides.
    pub fn all_tags_settings(&self) -> &[AllTagsSetting] {
        self.host.all_tags_settings.tiered()
    }

    pub(crate) fn set_user_list_files(
        &mut self,
        shapes: Option<Arc<ListFile>>,
        tags: Option<Arc<ListFile>>,
        cx: &mut Context<Self>,
    ) {
        self.host.shape_presets.set_user_file(shapes);
        self.host.all_tags_settings.set_user_file(tags);
        self.options_changed(cx);
    }

    pub(crate) fn set_project_list_files(
        &mut self,
        shapes: Option<Arc<ListFile>>,
        tags: Option<Arc<ListFile>>,
        cx: &mut Context<Self>,
    ) {
        self.host.shape_presets.set_project_file(shapes);
        self.host.all_tags_settings.set_project_file(tags);
        self.options_changed(cx);
    }

    /// Writes list changes that are still waiting for their file.
    pub fn flush_list_files(&self) {
        self.host.shape_presets.flush();
        self.host.all_tags_settings.flush();
    }

    fn options_changed(&mut self, cx: &mut Context<Self>) {
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
    }

    /// The Drawing tool's shape choice: 0 for free drawing, 1..=n a preset.
    pub fn shape_choice(&mut self, cx: &mut Context<Self>) -> i32 {
        if self.family != Family::Drawing {
            return 0;
        }
        self.options(cx)
            .iter()
            .find(|o| o.name == "shape")
            .map_or(0, |o| o.index.max(0))
    }

    /// The row of the Shapes editor that shows the Drawing tool's chosen shape.
    pub(crate) fn shape_editor_row(&mut self, cx: &mut Context<Self>) -> i32 {
        match usize::try_from(self.shape_choice(cx) - 1) {
            Ok(shown) => self.host.shape_presets.tiered_index(shown) as i32,
            Err(_) => -1,
        }
    }

    /// The row of the Tags editor that shows the All tags tool's chosen tag.
    pub(crate) fn tags_editor_row(&mut self, cx: &mut Context<Self>) -> i32 {
        let shown = self
            .options(cx)
            .iter()
            .find(|o| o.name == "tag")
            .and_then(|o| usize::try_from(o.index).ok())
            .unwrap_or(0);
        self.host.all_tags_settings.tiered_index(shown) as i32
    }

    /// Saves a Shapes editor change, keeping the Drawing tool's chosen shape across renames.
    pub fn apply_shape_edition(
        &mut self,
        presets: Vec<ShapePreset>,
        renamed: &[Renamed],
        cx: &mut Context<Self>,
    ) {
        self.change_shapes(|list| list.replace(presets), renamed, cx);
        self.share_lists(cx);
    }

    fn share_lists(&self, cx: &mut Context<Self>) {
        let shell = self.shell();
        cx.defer(move |cx| reload_lists_except(shell, cx));
    }

    /// Takes in list changes another window has saved.
    pub(crate) fn reload_lists(&mut self, cx: &mut Context<Self>) {
        self.change_shapes(PresetList::load, &[], cx);
        self.change_tags(PresetList::load, &[], cx);
    }

    fn change_shapes(
        &mut self,
        change: impl FnOnce(&mut PresetList<ShapePreset>),
        renamed: &[Renamed],
        cx: &mut Context<Self>,
    ) {
        let shown = self.family == Family::Drawing;
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        let drawing = self
            .shelf
            .find_mut(Family::Drawing, self.family, &mut self.tool);
        let mut selection = drawing
            .as_deref()
            .map_or(0, |tool| shape_row(tool.as_ref(), &bridge));
        let chosen = usize::try_from(selection - 1)
            .ok()
            .and_then(|at| bridge.state.shape_presets.visible().get(at))
            .map(|preset| new_name(&preset.name, renamed));
        change(&mut bridge.state.shape_presets);
        let visible = bridge.state.shape_presets.visible();
        if let Some(at) = chosen.and_then(|name| visible.iter().position(|p| p.name == name)) {
            selection = at as i32 + 1;
        }
        selection = selection.min(visible.len() as i32);
        if let Some(tool) = drawing {
            tool.presets_changed(selection, &mut bridge, shown);
        }
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.options_changed(cx);
    }

    /// Saves a Tags editor change, keeping the All tags tool's chosen tag across renames.
    pub fn apply_tags_edition(
        &mut self,
        mut tags: Vec<AllTagsSetting>,
        renamed: &[Renamed],
        cx: &mut Context<Self>,
    ) {
        if tags.is_empty() {
            tags = default_all_tags();
        }
        self.change_tags(|list| list.replace(tags), renamed, cx);
        self.share_lists(cx);
    }

    fn change_tags(
        &mut self,
        change: impl FnOnce(&mut PresetList<AllTagsSetting>),
        renamed: &[Renamed],
        cx: &mut Context<Self>,
    ) {
        let old_names: Vec<String> = self
            .host
            .all_tags_settings
            .visible()
            .iter()
            .map(|tag| new_name(&tag.name, renamed))
            .collect();
        change(&mut self.host.all_tags_settings);
        let shown = self.family == Family::Hydra;
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        if let Some(tool) = self
            .shelf
            .find_mut(Family::Hydra, self.family, &mut self.tool)
        {
            tool.definitions_changed(&old_names, &mut bridge, shown);
        }
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.options_changed(cx);
    }

    fn save_placing(&mut self, placing: i32, cx: &mut Context<Self>) {
        let Some(tag) = self.tool.placing_tag() else {
            return;
        };
        if !(0..=2).contains(&placing) {
            return;
        }
        let Some(name) = self
            .host
            .all_tags_settings
            .visible()
            .get(tag)
            .map(|shown| shown.name.clone())
        else {
            return;
        };
        if let Some(editor) = crate::all_tags_window::open_editor(self.shell(), cx) {
            cx.defer(move |cx| {
                editor.update(cx, |editor, cx| editor.set_placing_of(&name, placing, cx));
            });
        } else {
            self.host
                .all_tags_settings
                .edit_visible(tag, |shown| shown.mode = placing as u8);
            self.share_lists(cx);
        }
    }

    pub fn video_time_ms(&mut self, cx: &mut Context<Self>) -> i64 {
        self.host.sync_from_app(cx);
        self.host.video_time_ms
    }

    pub fn preview_lines(&mut self, cx: &mut Context<Self>) -> Vec<Line> {
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        self.tool.preview_lines(&bridge)
    }

    pub fn warning(&mut self, cx: &mut Context<Self>) -> LineWarning {
        self.sync_session(cx);
        if self.host.warnings_off {
            return LineWarning::None;
        }
        let bridge = VisualHostBridge::new(&mut self.host, cx);
        compute_warning(self.family, self.tool.as_ref(), &bridge)
    }

    /// Synchronizes controller state with active session format, selection, and video time.
    pub fn sync_session(&mut self, cx: &mut Context<Self>) {
        if !self.rail_enabled(cx)
            && self.family != Family::Crosshair
            && self.switch_tool(Family::Crosshair, cx)
        {
            self.host.pointer_shape = PointerShape::Arrow;
            self.host.dirty_overlay = true;
            self.cached_overlay = Overlay::default();
        }

        self.follow_document(cx);

        self.host.sync_from_app(cx);
        let fonts = self.host.fonts.generation;
        self.tool_needs_reset |= std::mem::replace(&mut self.tool_fonts, fonts) != fonts
            && self.family == Family::Perspective;
        let motion = self.host.motion;
        self.tool_needs_reset |= std::mem::replace(&mut self.tool_motion, motion) != motion;

        if self.tool_needs_reset && !self.gesture_active() {
            self.tool_needs_reset = false;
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

    fn follow_document(&mut self, cx: &mut Context<Self>) {
        let now = SeenLine::now(self.shell(), cx);
        let kept_revision = self
            .host
            .committed_revision
            .take()
            .filter(|_| self.tool.keeps_state_after_commit());
        if now == self.seen {
            return;
        }
        let before = std::mem::replace(&mut self.seen, now);
        let other_document = before.session != self.seen.session;
        let other_line = other_document || before.active != self.seen.active;
        let edited =
            before.revision != self.seen.revision && kept_revision != Some(self.seen.revision);
        let typed = before.draft != self.seen.draft && !self.gesture_active();
        if other_line {
            self.escape(cx);
        }
        if other_document {
            self.host.picker.clear();
        }
        if other_line || edited || typed {
            let mut bridge = VisualHostBridge::new(&mut self.host, cx);
            self.tool.reset(&mut bridge);
            bridge.flush_preview(Some(self.tool.as_ref()));
            self.host.dirty_overlay = true;
        }
    }

    pub fn sync_viewport(&mut self, viewport: &VideoViewport) {
        let before = std::mem::replace(&mut self.viewport, *viewport);
        if before == *viewport {
            return;
        }
        sync_video_view(&mut self.host.view, viewport);
        self.tool_needs_reset |= picture_changed(&before, viewport)
            || zoom_changed(&before, viewport) && !keeps_its_work_while_zooming(self.family);
        self.host.dirty_overlay = true;
    }

    fn switch_tool(&mut self, family: Family, cx: &mut Context<Self>) -> bool {
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        bridge.cancel_gesture();
        if self.tool.has_pending() {
            self.tool.cancel_pending(&mut bridge);
        }
        bridge.flush_preview(None);
        let Some(next) = self.shelf.take(family) else {
            return false;
        };
        let left = std::mem::replace(&mut self.tool, next);
        self.shelf.0.insert(self.family, left);
        self.family = family;
        self.host.family = family;
        true
    }

    pub fn select_family(&mut self, family: Family, cx: &mut Context<Self>) {
        if family != Family::Crosshair && !self.rail_enabled(cx) {
            self.sync_session(cx);
            return;
        }
        self.follow_document(cx);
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
        if self.switch_tool(family, cx) {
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
        self.set_option_in(name, value, None, cx)
    }

    pub(crate) fn set_option_in(
        &mut self,
        name: &str,
        value: i32,
        window: Option<&mut Window>,
        cx: &mut Context<Self>,
    ) -> bool {
        self.sync_session(cx);
        if self.family == Family::Drawing
            && name == "shape"
            && value > self.host.shape_presets.visible().len() as i32
        {
            if let Some(window) = window {
                window.defer(cx, |window, cx| {
                    crate::shapes_window::open_shapes_editor(window, cx);
                });
            } else if crate::fullscreen_typesetting::is_active(self.shell(), cx) {
                let shell = self.shell();
                cx.defer(move |cx| {
                    crate::fullscreen_typesetting::open_tool(
                        shell,
                        crate::fullscreen_typesetting::FullscreenToolKind::Shapes,
                        cx,
                    );
                });
            }
            cx.emit(VisualToolsChanged {
                family: self.family,
            });
            cx.notify();
            return true;
        }
        if self.family == Family::Hydra && name == "edit" {
            if let Some(window) = window {
                window.defer(cx, |window, cx| {
                    crate::all_tags_window::open_all_tags_editor(window, cx);
                });
            } else if crate::fullscreen_typesetting::is_active(self.shell(), cx) {
                let shell = self.shell();
                cx.defer(move |cx| {
                    crate::fullscreen_typesetting::open_tool(
                        shell,
                        crate::fullscreen_typesetting::FullscreenToolKind::Tags,
                        cx,
                    );
                });
            }
            return true;
        }
        if name == "variant" {
            self.save_placing(value, cx);
        }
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
        self.tool.takes_wheel(mods.shift, mods.control)
    }

    pub fn handle_wheel(
        &mut self,
        event: &VideoWheelEvent,
        viewport: &VideoViewport,
        cx: &mut Context<Self>,
    ) -> VideoOverlayOutcome {
        if event.steps == 0 || !self.rail_enabled(cx) {
            return VideoOverlayOutcome::Ignored;
        }
        self.sync_viewport(viewport);
        self.sync_session(cx);
        let (x, y) = device_point(event.position, viewport);
        self.last_pointer = Some((x, y));
        let ptr = Pointer {
            kind: PointerKind::Wheel,
            x,
            y,
            wheel_steps: event.steps,
            shift: event.modifiers.shift,
            control: event.modifiers.control,
            alt: event.modifiers.alt,
            left_down: self.left_down,
            right_down: self.right_down,
            middle_down: self.middle_down,
            ..Pointer::default()
        };
        let mut bridge = VisualHostBridge::new(&mut self.host, cx);
        if compute_warning(self.family, self.tool.as_ref(), &bridge) != LineWarning::None {
            return VideoOverlayOutcome::Ignored;
        }
        self.tool.pointer(&ptr, &mut bridge);
        bridge.flush_preview(Some(self.tool.as_ref()));
        self.host.dirty_overlay = true;
        cx.emit(VisualToolsChanged {
            family: self.family,
        });
        cx.notify();
        VideoOverlayOutcome::ConsumedAndNeedsRepaint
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

        let (dev_x, dev_y) = device_point(event.position, viewport);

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

        let non_ass = session_format(self.shell(), cx) != Some(SubtitleFormat::Ass);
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

    /// Copies the script position of the window point `at`, else of the pointer over the picture,
    /// else of `cursor`.
    pub fn copy_coords(
        &mut self,
        at: Option<Point2D>,
        cursor: Option<Point2D>,
        cx: &mut Context<Self>,
    ) -> Option<String> {
        self.sync_session(cx);
        let view = &self.host.view;
        if !self.host.has_video || !view.has_video() {
            return None;
        }
        let stage = self.viewport.stage_rect;
        let on_stage = |p: Point2D| (view.to_device(p.x - stage.x), view.to_device(p.y - stage.y));
        let (x, y) = at
            .map(on_stage)
            .or(self.last_pointer)
            .or(cursor.map(on_stage))?;
        let copied = copy_coordinates_text(view, x, y);
        cx.write_to_clipboard(ClipboardItem::new_string(copied.clone()));
        self.last_copied_coords = Some(copied.clone());
        Some(copied)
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

fn device_point(at: Point2D, viewport: &VideoViewport) -> (i32, i32) {
    let dpr = f64::from(viewport.scale_factor).max(1.0);
    (
        ((at.x - viewport.stage_rect.x) * dpr).round() as i32,
        ((at.y - viewport.stage_rect.y) * dpr).round() as i32,
    )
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
    let draft = session.draft_record().filter(|draft| draft.id == active);
    let saved = session.document().line(active).map(|line| &**line);
    let Some(line) = draft.as_ref().or(saved) else {
        return LineWarning::None;
    };
    line_warning(family, line, bridge.video_time_ms())
}

fn picture_changed(before: &VideoViewport, now: &VideoViewport) -> bool {
    let layout = |v: &VideoViewport| {
        (
            v.is_valid(),
            (v.stage_rect.width, v.stage_rect.height, v.scale_factor),
            (v.video_width, v.video_height, v.sar_num, v.sar_den),
            (v.script_width, v.script_height),
        )
    };
    layout(before) != layout(now)
}

fn zoom_changed(before: &VideoViewport, now: &VideoViewport) -> bool {
    let shown = |v: &VideoViewport| (v.zoom, v.pan, v.image_rect.width, v.image_rect.height);
    shown(before) != shown(now)
}

fn keeps_its_work_while_zooming(family: Family) -> bool {
    matches!(
        family,
        Family::RectangleClip | Family::VectorClip | Family::Drawing
    )
}

/// Makes `family` the active visual tool of the shell window `shell`.
pub fn activate_family(shell: WindowId, family: Family, cx: &mut App) {
    visual_tools(shell, cx).update(cx, |tools, cx| tools.select_family(family, cx));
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
        let tools = command_window(window.as_deref(), cx).and_then(|shell| tools_in(shell, cx));
        if tools.is_some_and(|tools| tools.update(cx, |tools, cx| tools.escape(cx))) {
            return VisualKeyOutcome::Consumed;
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

    if !ctx.in_text_field
        && let Some(vkey) = gpui_keystroke_to_visual_key(ks, false)
        && let Some(shell) = command_window(window.as_deref(), cx)
        && let Some(tools) = tools_in(shell, cx)
    {
        let consumed = tools.update(cx, |ctrl, ctrl_cx| {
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
pub fn dispatch_visual_key_release(
    ks: &Keystroke,
    viewport: &VideoViewport,
    window: &Window,
    cx: &mut App,
) -> bool {
    let Some(vkey) = gpui_keystroke_to_visual_key(ks, true) else {
        return false;
    };
    let Some(tools) = tools_of(window, cx) else {
        return false;
    };
    tools.update(cx, |ctrl, ctrl_cx| {
        if !ctrl.gesture_active() && !ctrl.takes_key(&vkey) {
            return false;
        }
        ctrl.sync_viewport(viewport);
        ctrl.handle_key(&vkey, ctrl_cx)
    })
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;
    use std::path::PathBuf;
    use std::sync::Arc;
    use std::time::{Duration, Instant};

    use gpui::{App, AppContext as _};
    use hikari_ass::load_ass;
    use hikari_document::{Selection, StagedOpen, SubtitleDocument};
    use hikari_settings::{Defaults, SettingValue, WindowId, ids};
    use hikari_shell::{
        MediaSessionEntity, MediaSessionHandle, SettingsEntity, SettingsHandle,
        VideoOverlayRegistry, WorkspaceEntity, WorkspaceHandle, document_on_video,
        install_shell_globals,
    };
    use hikari_subtitle::LineId;
    use hikari_visual_tools::{
        AllTagsSetting, Family, Renamed, ShapePreset, Tier, TierMark, ValueEdit,
    };
    use hikari_workspace::list_files::{
        ListFile, ListFormat, ListReport, SHAPES_FORMAT, TAGS_FORMAT,
    };

    use super::{VisualToolsController, activate_family, visual_tools};
    use crate::grid_lines::GridFilterSource;

    const TL_SCRIPT: &str = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 640
PlayResY: 480
TLMode: Yes
TLMode Style: O

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1
Style: O,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:02.00,O,,0,0,0,,Gate
Dialogue: 0,0:00:00.00,0:00:02.00,Default,,0,0,0,,Brama
";

    #[test]
    fn settings_live_apply_handle_size_and_smoothing() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
                let workspace = cx.new(|_| WorkspaceEntity::new());
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(SettingsHandle(settings.clone()));
                cx.set_global(WorkspaceHandle(workspace.clone()));
                cx.set_global(MediaSessionHandle(media.clone()));
                cx.set_global(VideoOverlayRegistry::new());
                crate::register(cx);

                let bytes = TL_SCRIPT.as_bytes().to_vec();
                let loaded = load_ass(&bytes);
                let doc_id = workspace
                    .update(cx, |ws, cx| {
                        ws.activate_staged(
                            StagedOpen {
                                path: PathBuf::from("tl.ass"),
                                loaded,
                                file_bytes: bytes,
                                replaces: None,
                            },
                            cx,
                        )
                    })
                    .expect("open tl script");
                let session_ent = workspace
                    .read(cx)
                    .session_entity(doc_id)
                    .expect("session entity");
                let first_id = session_ent
                    .read(cx)
                    .document()
                    .lines()
                    .next()
                    .expect("first line")
                    .id;
                session_ent.update(cx, |ent, cx| {
                    ent.update_session(cx, |s| s.set_selection(Selection::single(first_id)));
                });

                let ctrl = visual_tools(WindowId(0), cx);
                assert!((ctrl.read(cx).handle_scale() - 1.0).abs() < f32::EPSILON);
                assert_eq!(
                    ctrl.read(cx).freehand_smoothing(Family::VectorClip),
                    Some(45)
                );
                assert_eq!(ctrl.read(cx).freehand_smoothing(Family::Drawing), Some(45));

                settings.update(cx, |s, cx| {
                    s.set(ids::VIDEO_HANDLE_SIZE, SettingValue::Int(250), cx)
                        .expect("set handle size");
                    s.set(ids::VIDEO_VECTOR_CLIP_SMOOTHING, SettingValue::Int(72), cx)
                        .expect("set vector clip smoothing");
                    s.set(ids::VIDEO_DRAWING_SMOOTHING, SettingValue::Int(18), cx)
                        .expect("set drawing smoothing");
                });
            });

            session.update(|cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                let ctrl = visual_tools(WindowId(0), cx);
                assert!((ctrl.read(cx).handle_scale() - 2.5).abs() < f32::EPSILON);
                assert_eq!(
                    ctrl.read(cx).freehand_smoothing(Family::VectorClip),
                    Some(72)
                );
                assert_eq!(ctrl.read(cx).freehand_smoothing(Family::Drawing), Some(18));

                activate_family(WindowId(0), Family::VectorClip, cx);
                let vc_val = ctrl.update(cx, |c, cx| {
                    c.set_option("freehand", 1, cx);
                    c.values(cx)
                        .into_iter()
                        .find(|v| v.name == "smoothing")
                        .map(|v| v.text)
                });
                assert_eq!(vc_val.as_deref(), Some("72"));

                settings.update(cx, |s, cx| {
                    s.set(ids::VIDEO_VECTOR_CLIP_SMOOTHING, SettingValue::Int(33), cx)
                        .expect("update vector clip smoothing");
                });
            });

            session.update(|cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                let ctrl = visual_tools(WindowId(0), cx);
                let vc_after = ctrl.update(cx, |c, cx| {
                    c.values(cx)
                        .into_iter()
                        .find(|v| v.name == "smoothing")
                        .map(|v| v.text)
                });
                assert_eq!(vc_after.as_deref(), Some("33"));

                activate_family(WindowId(0), Family::Drawing, cx);
                let dr_val = ctrl.update(cx, |c, cx| {
                    c.set_option("freehand", 1, cx);
                    c.values(cx)
                        .into_iter()
                        .find(|v| v.name == "smoothing")
                        .map(|v| v.text)
                });
                assert_eq!(dr_val.as_deref(), Some("18"));

                ctrl.update(cx, |c, cx| {
                    assert!(c.set_value("smoothing", "64", ValueEdit::Commit, cx));
                });
                assert_eq!(
                    settings
                        .read(cx)
                        .integer(ids::VIDEO_DRAWING_SMOOTHING, WindowId(0)),
                    64
                );

                let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
                let doc_id = workspace.active_document().expect("open document");
                let session = workspace.active_session_entity().expect("session");
                let document = session.read(cx).document().clone();
                let first_id = document.lines().next().expect("first line").id;
                ctrl.update(cx, |c, cx| {
                    use hikari_visual_tools::VisualHost as _;
                    let mut bridge = crate::host::VisualHostBridge::new(&mut c.host, cx);
                    bridge
                        .begin_gesture(vec![first_id], "Position".to_owned())
                        .expect("begin gesture");
                    bridge.gesture_mut().expect("gesture").stage(
                        first_id,
                        b"{\\pos(100,200)}Brama".to_vec(),
                        true,
                    );
                    bridge.flush_preview(Some(c.tool.as_ref()));
                });
                let shown = document_on_video(doc_id, document, cx);
                let line = shown.lines().next().expect("line on the video");
                assert_eq!(line.translation, b"{\\pos(100,200)}Brama");

                settings.update(cx, |s, cx| {
                    s.set(ids::VIDEO_HANDLE_SIZE, SettingValue::Int(10), cx)
                        .expect("set low handle size");
                });
            });

            session.update(|cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                let ctrl = visual_tools(WindowId(0), cx);
                assert!((ctrl.read(cx).handle_scale() - 0.5).abs() < f32::EPSILON);
                assert!(!ctrl.read(cx).warnings_off());
                let media_handle = cx.global::<MediaSessionHandle>().0.clone();
                media_handle.update(cx, |m, cx| {
                    m.set_video(
                        None,
                        hikari_seams::VideoMetadata {
                            width: 640,
                            height: 480,
                            frame_count: 250,
                            duration_ms: 10_000,
                            ..hikari_seams::VideoMetadata::default()
                        },
                        hikari_seams::Timecodes::default(),
                        Vec::new(),
                        cx,
                    );
                    m.seek_ms(5_000, Instant::now(), cx);
                });
                activate_family(WindowId(0), Family::Position, cx);
                assert_eq!(
                    ctrl.update(cx, |c, cx| c.warning(cx)),
                    super::LineWarning::NotVisible
                );
                media_handle.update(cx, |m, cx| {
                    let shown_at = Instant::now().checked_sub(Duration::from_secs(5));
                    m.play_ms(1_000, shown_at.expect("five seconds of uptime"), cx);
                });
                assert_eq!(ctrl.update(cx, |c, cx| c.video_time_ms(cx)), 1_000);
                assert_eq!(
                    ctrl.update(cx, |c, cx| c.warning(cx)),
                    super::LineWarning::None
                );
                media_handle.update(cx, |m, cx| {
                    m.seek_ms(5_000, Instant::now(), cx);
                    m.pause(Instant::now(), cx);
                });

                settings.update(cx, |s, cx| {
                    s.set(ids::VIDEO_VISUAL_WARNINGS_OFF, SettingValue::Bool(true), cx)
                        .expect("set visualWarningsOff");
                });
            });

            session.update(|cx| {
                let ctrl = visual_tools(WindowId(0), cx);
                assert!(ctrl.read(cx).warnings_off());
                assert_eq!(
                    ctrl.update(cx, |c, cx| c.warning(cx)),
                    super::LineWarning::None
                );
                let press = super::VideoPointerEvent {
                    kind: super::VideoPointerKind::Down,
                    position: super::Point2D::new(100.0, 200.0),
                    button: Some(gpui::MouseButton::Left),
                    modifiers: gpui::Modifiers::none(),
                };
                assert_eq!(
                    ctrl.update(cx, |c, cx| c.handle_pointer(&press, &shown(), cx)),
                    super::VideoOverlayOutcome::Ignored
                );
            });
            Ok(())
        })
        .expect("headless visual overlay settings test");
    }

    fn shown() -> super::VideoViewport {
        let picture = hikari_seams::Rect2D::new(0.0, 0.0, 640.0, 480.0);
        super::VideoViewport {
            script_width: 640.0,
            script_height: 480.0,
            video_width: 640,
            video_height: 480,
            stage_rect: picture,
            image_rect: picture,
            ..super::VideoViewport::default()
        }
    }

    #[test]
    fn a_new_frame_keeps_the_tools_unapplied_work() {
        let next_frame = super::VideoViewport {
            frame: Some(1),
            pts_ms: 42,
            generation: 2,
            ..shown()
        };
        let zoomed = super::VideoViewport {
            zoom: 2.0,
            image_rect: hikari_seams::Rect2D::new(-320.0, -240.0, 1280.0, 960.0),
            generation: 2,
            ..shown()
        };
        let hd = super::VideoViewport {
            script_width: 1920.0,
            script_height: 1080.0,
            generation: 2,
            ..shown()
        };
        for (family, now, resets) in [
            (Family::Position, next_frame, false),
            (Family::Position, zoomed, true),
            (Family::Drawing, zoomed, false),
            (Family::Drawing, hd, true),
        ] {
            let mut tools = VisualToolsController::new(WindowId(0));
            tools.sync_viewport(&shown());
            tools.tool_needs_reset = false;
            tools.family = family;
            tools.sync_viewport(&now);
            assert_eq!(tools.tool_needs_reset, resets, "{family:?}");
        }
    }

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            let path =
                std::env::temp_dir().join(format!("hikari-preset-lists-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&path);
            std::fs::create_dir_all(&path).expect("create folder");
            Self(path)
        }

        fn file(&self, name: &str, format: &'static ListFormat) -> Arc<ListFile> {
            ListFile::new(self.0.join(name), None, format, None, ListReport::default())
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn preset_lists_reload_whole_and_keep_user_items_hidden_by_the_project() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let folder = Folder::new();
                let open = |cx: &mut gpui::App| {
                    cx.new(|cx| {
                        let mut tools = VisualToolsController::new(WindowId(0));
                        tools.set_user_list_files(
                            Some(folder.file("shapes.toml", &SHAPES_FORMAT)),
                            Some(folder.file("tags.toml", &TAGS_FORMAT)),
                            cx,
                        );
                        tools.set_project_list_files(
                            Some(folder.file("project-shapes.toml", &SHAPES_FORMAT)),
                            Some(folder.file("project-tags.toml", &TAGS_FORMAT)),
                            cx,
                        );
                        tools
                    })
                };
                let shape = |name: &str, shape: &str, tier, hidden| ShapePreset {
                    name: name.to_owned(),
                    shape: shape.to_owned(),
                    mode: ShapePreset::ONLY_SCALE_X,
                    scaling_mode: ShapePreset::CHANGE_SCALE,
                    mark: TierMark { tier, hidden },
                };
                let shapes = vec![
                    shape("Star", "m 0 0 l 9 0 9 9", Tier::Project, false),
                    shape("star", "m 0 0 l 5 0 5 5", Tier::Mine, true),
                    shape("Kwadrat ąę", "m 0 0 l 1 0 1 1", Tier::Mine, false),
                ];
                let tags = vec![AllTagsSetting {
                    name: "fade".to_owned(),
                    tag: "fad".to_owned(),
                    range_min: -0.1,
                    range_max: 2000.5,
                    step: 0.05,
                    values: [1.25, 300.0, 0.0, 0.0],
                    mode: 2,
                    digits_after_dot: 3,
                    num_of_values: 2,
                    tag_mode: 6,
                    mark: TierMark::default(),
                }];

                let tools = open(cx);
                tools.update(cx, |tools, cx| {
                    tools.apply_shape_edition(shapes.clone(), &[], cx);
                    tools.apply_tags_edition(tags.clone(), &[], cx);
                    tools.flush_list_files();
                });
                assert!(!folder.0.join("project-tags.toml").exists());

                let reopened = open(cx);
                assert_eq!(reopened.read(cx).shape_presets(), shapes);
                assert_eq!(reopened.read(cx).all_tags_settings(), tags);
                assert_eq!(
                    reopened.read(cx).host.shape_presets.visible(),
                    [shapes[0].clone(), shapes[2].clone()]
                );

                reopened.update(cx, |tools, cx| {
                    tools.set_project_list_files(None, None, cx);
                    tools.apply_shape_edition(tools.shape_presets().to_vec(), &[], cx);
                });
                assert_eq!(
                    reopened.read(cx).shape_presets(),
                    [
                        shape("star", "m 0 0 l 5 0 5 5", Tier::Mine, false),
                        shapes[2].clone()
                    ]
                );
                assert_eq!(open(cx).read(cx).shape_presets(), shapes);
            });
            Ok(())
        })
        .expect("headless test");
    }

    #[test]
    fn drawing_tool_keeps_its_shape_while_another_tool_is_active() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));
                crate::register(cx);
                let document = SubtitleDocument::new(load_ass(TL_SCRIPT.as_bytes()).document);
                workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));

                let tools = visual_tools(WindowId(0), cx);
                tools.update(cx, |tools, cx| {
                    tools.select_family(Family::Drawing, cx);
                    tools.set_option("shape", 2, cx);
                    tools.select_family(Family::Position, cx);

                    let mut presets = tools.shape_presets().to_vec();
                    presets.swap(0, 1);
                    presets[0].name = "ring".to_owned();
                    let renamed = Renamed {
                        from: "circle".to_owned(),
                        to: "ring".to_owned(),
                    };
                    tools.apply_shape_edition(presets, &[renamed], cx);

                    tools.select_family(Family::Drawing, cx);
                    assert_eq!(tools.shape_choice(cx), 1);
                });
            });
            Ok(())
        })
        .expect("headless test");
    }

    #[test]
    fn the_tool_follows_undo_typing_and_the_shown_document() {
        fn first_tab_line(text: &str) -> SubtitleDocument {
            let script = TL_SCRIPT
                .replace("TLMode: Yes\nTLMode Style: O\n", "")
                .replace("Gate", text);
            SubtitleDocument::new(load_ass(script.as_bytes()).document)
        }

        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));
                crate::register(cx);
                let tools = visual_tools(WindowId(0), cx);

                let open = |text: &str, cx: &mut App| {
                    let document = first_tab_line(text);
                    let line = document.lines().next().expect("line").id;
                    let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                    let entity = workspace.read(cx).session_entity(id).expect("session");
                    entity.update(cx, |ent, cx| ent.set_selection(Selection::single(line), cx));
                    (entity, line)
                };
                let x = |cx: &mut App| {
                    tools.update(cx, |tools, cx| {
                        let values = tools.values(cx);
                        values.into_iter().find(|v| v.name == "x").map(|v| v.text)
                    })
                };

                let (first, line) = open("{\\pos(100,100)}Gate", cx);
                tools.update(cx, |tools, cx| tools.select_family(Family::Position, cx));
                let placed = x(cx).expect("x value");

                first.update(cx, |ent, cx| {
                    ent.edit_draft_text(line, b"{\\pos(300,100)}Gate".to_vec(), cx)
                });
                let typed = x(cx).expect("x value");
                assert_ne!(typed, placed);
                first.update(cx, |ent, cx| ent.commit_draft(cx));
                assert_eq!(x(cx).as_ref(), Some(&typed));
                first.update(cx, |ent, cx| ent.undo(cx));
                assert_eq!(x(cx), Some(placed));

                tools.update(cx, |tools, cx| tools.pick_lines(vec![line], cx));
                let (_, other) = open("{\\pos(300,100)}Gate", cx);
                assert_eq!(other, line);
                assert_eq!(x(cx), Some(typed));
                assert_eq!(tools.read(cx).batch_count(), 0);
            });
            Ok(())
        })
        .expect("headless test");
    }

    #[test]
    fn tools_leave_out_the_picked_lines_the_grid_hides() {
        fn lines_without_gate(shell: WindowId, cx: &App) -> Option<HashSet<LineId>> {
            let session = cx
                .global::<WorkspaceHandle>()
                .0
                .read(cx)
                .active_session_in(shell)?;
            let lines = session.read(cx).document().lines();
            Some(lines.filter(|l| l.text != b"Gate").map(|l| l.id).collect())
        }

        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                install_shell_globals(cx);
                let workspace = cx.new(|_| WorkspaceEntity::new());
                cx.set_global(WorkspaceHandle(workspace.clone()));
                let media = cx.new(|_| MediaSessionEntity::new());
                cx.set_global(MediaSessionHandle(media));
                cx.set_global(GridFilterSource {
                    shown: lines_without_gate,
                    ignored_in_actions: |_| false,
                });
                crate::register(cx);
                let script = TL_SCRIPT.replace("TLMode: Yes\nTLMode Style: O\n", "");
                let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
                let lines: Vec<LineId> = document.lines().map(|l| l.id).collect();
                let id = workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx));
                let entity = workspace.read(cx).session_entity(id).expect("session");
                entity.update(cx, |ent, cx| {
                    ent.set_selection(Selection::single(lines[1]), cx)
                });

                let tools = visual_tools(WindowId(0), cx);
                tools.update(cx, |tools, cx| {
                    tools.pick_lines(lines.clone(), cx);
                    assert_eq!(tools.target_count(cx), 1);
                });
                entity.update(cx, |ent, cx| {
                    ent.edit_draft_text(lines[0], b"Open gate".to_vec(), cx);
                    ent.commit_draft(cx)
                });
                tools.update(cx, |tools, cx| assert_eq!(tools.target_count(cx), 2));
            });
            Ok(())
        })
        .expect("headless test");
    }
}
