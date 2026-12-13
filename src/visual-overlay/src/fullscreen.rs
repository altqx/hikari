use gpui::{App, Keystroke, Window};
use hikari_seams::{Point2D, Rect2D, VideoViewport};
use hikari_shell::{Keymap, VideoOverlayRegistry};
use hikari_visual_tools::Family;

use crate::controller::{
    VisualKeyContext, VisualKeyOutcome, VisualToolsHandle, dispatch_visual_key_press,
};
use crate::dialogs::{
    AllTagsEditorState, PerspectiveTrackingDialogState, ShapesEditorState, VisualToolGuideState,
};
use crate::views::{family_short_ftl, translate};

/// Presentation mode of the full-screen video overlay host.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FullscreenVisualMode {
    #[default]
    Playback = 0,
    Typesetting = 1,
}

/// Full-screen video host coordinating the typesetting rail, inspector, tool dialogs, guide, and key routing.
pub struct FullscreenVisualHost {
    active: bool,
    mode: FullscreenVisualMode,
    window_width: f32,
    window_height: f32,
    menu_open: bool,
    guide_open: bool,
    shapes_editor: Option<ShapesEditorState>,
    all_tags_editor: Option<AllTagsEditorState>,
    perspective_tracking: PerspectiveTrackingDialogState,
}

impl Default for FullscreenVisualHost {
    fn default() -> Self {
        Self::new(1440.0, 900.0)
    }
}

impl FullscreenVisualHost {
    pub const TOP_BAR_HEIGHT: f32 = 40.0;
    pub const STATUS_ROW_HEIGHT: f32 = 28.0;

    pub fn new(window_width: f32, window_height: f32) -> Self {
        Self {
            active: false,
            mode: FullscreenVisualMode::Playback,
            window_width,
            window_height,
            menu_open: false,
            guide_open: false,
            shapes_editor: None,
            all_tags_editor: None,
            perspective_tracking: PerspectiveTrackingDialogState::default(),
        }
    }

    pub const fn active(&self) -> bool {
        self.active
    }

    pub const fn mode(&self) -> FullscreenVisualMode {
        self.mode
    }

    pub fn set_window_size(&mut self, width: f32, height: f32) {
        self.window_width = width;
        self.window_height = height;
    }

    pub fn enter(&mut self, mode: FullscreenVisualMode) {
        self.active = true;
        self.mode = mode;
    }

    pub fn leave(&mut self) -> bool {
        if !self.active {
            return false;
        }
        self.active = false;
        self.menu_open = false;
        self.guide_open = false;
        self.shapes_editor = None;
        self.all_tags_editor = None;
        self.perspective_tracking.close();
        true
    }

    pub fn toggle(&mut self, mode: FullscreenVisualMode) -> bool {
        if self.active {
            self.leave();
        } else {
            self.enter(mode);
        }
        self.active
    }

    pub fn set_mode(&mut self, mode: FullscreenVisualMode) {
        self.mode = mode;
        if mode == FullscreenVisualMode::Playback {
            self.guide_open = false;
            self.shapes_editor = None;
            self.all_tags_editor = None;
        }
    }

    pub const fn rail_width(&self) -> f32 {
        if self.window_width < 1400.0 {
            160.0
        } else {
            188.0
        }
    }

    pub const fn inspector_width(&self) -> f32 {
        if self.window_width < 1400.0 {
            288.0
        } else {
            320.0
        }
    }

    pub const fn top_bar_height(&self) -> f32 {
        Self::TOP_BAR_HEIGHT
    }

    pub const fn status_row_height(&self) -> f32 {
        Self::STATUS_ROW_HEIGHT
    }

    /// Returns the video stage rectangle inside the full-screen window.
    pub fn stage_rect(&self) -> Rect2D {
        match self.mode {
            FullscreenVisualMode::Playback => Rect2D::new(
                0.0,
                0.0,
                f64::from(self.window_width),
                f64::from(self.window_height),
            ),
            FullscreenVisualMode::Typesetting => {
                let x = f64::from(self.rail_width());
                let y = f64::from(Self::TOP_BAR_HEIGHT);
                let w = (f64::from(self.window_width)
                    - f64::from(self.rail_width())
                    - f64::from(self.inspector_width()))
                .max(1.0);
                let h = (f64::from(self.window_height)
                    - f64::from(Self::TOP_BAR_HEIGHT)
                    - f64::from(Self::STATUS_ROW_HEIGHT))
                .max(1.0);
                Rect2D::new(x, y, w, h)
            }
        }
    }

    /// Computes a fitted [`VideoViewport`] inside [`Self::stage_rect`] preserving the video aspect ratio.
    pub fn viewport(
        &self,
        script_w: f64,
        script_h: f64,
        video_w: i32,
        video_h: i32,
        generation: u64,
    ) -> VideoViewport {
        let stage = self.stage_rect();
        let vw = f64::from(video_w.max(1));
        let vh = f64::from(video_h.max(1));
        let scale = (stage.width / vw).min(stage.height / vh);
        let img_w = vw * scale;
        let img_h = vh * scale;
        let img_x = stage.x + (stage.width - img_w) * 0.5;
        let img_y = stage.y + (stage.height - img_h) * 0.5;
        VideoViewport {
            script_width: script_w,
            script_height: script_h,
            video_width: video_w,
            video_height: video_h,
            sar_num: 1,
            sar_den: 1,
            stage_rect: stage,
            image_rect: Rect2D::new(img_x, img_y, img_w, img_h),
            zoom: scale,
            pan: Point2D::new(0.0, 0.0),
            scale_factor: 1.0,
            frame: Some(0),
            pts_ms: 0,
            generation,
        }
    }

    pub const fn rail_visible(&self) -> bool {
        self.active && matches!(self.mode, FullscreenVisualMode::Typesetting)
    }

    pub fn inspector_visible(&self) -> bool {
        self.rail_visible() && !self.tool_dialog_visible()
    }

    pub fn tool_dialog_visible(&self) -> bool {
        self.rail_visible() && (self.shapes_editor.is_some() || self.all_tags_editor.is_some())
    }

    pub fn tool_dialog_title(&self, cx: &App) -> Option<String> {
        if self.shapes_editor.is_some() {
            Some(ShapesEditorState::title(cx))
        } else if self.all_tags_editor.is_some() {
            Some(AllTagsEditorState::title(cx))
        } else {
            None
        }
    }

    pub fn rail_row_label(family: Family, cx: &App) -> String {
        translate(cx, family_short_ftl(family)).to_string()
    }

    pub const fn menu_open(&self) -> bool {
        self.menu_open
    }

    pub fn close_menu(&mut self) {
        self.menu_open = false;
    }

    pub const fn guide_open(&self) -> bool {
        self.guide_open
    }

    pub fn open_guide(&mut self) {
        if self.rail_visible() {
            self.guide_open = true;
        }
    }

    pub fn close_guide(&mut self) {
        self.guide_open = false;
    }

    pub fn active_guide(&self, cx: &App) -> Option<VisualToolGuideState> {
        if !self.guide_open {
            return None;
        }
        let family = cx
            .try_global::<VisualToolsHandle>()
            .map(|h| h.0.read(cx).active_family())
            .unwrap_or(Family::Crosshair);
        Some(VisualToolGuideState::for_family(family, cx))
    }

    pub fn open_shapes_editor(&mut self, cx: &App) {
        if self.rail_visible() {
            self.all_tags_editor = None;
            self.guide_open = false;
            self.shapes_editor = Some(ShapesEditorState::open(cx));
        }
    }

    pub fn shapes_editor(&self) -> Option<&ShapesEditorState> {
        self.shapes_editor.as_ref()
    }

    pub fn shapes_editor_mut(&mut self) -> Option<&mut ShapesEditorState> {
        self.shapes_editor.as_mut()
    }

    pub fn close_shapes_editor(&mut self) {
        self.shapes_editor = None;
    }

    pub fn open_all_tags_editor(&mut self, cx: &App) {
        if self.rail_visible() {
            self.shapes_editor = None;
            self.guide_open = false;
            self.all_tags_editor = Some(AllTagsEditorState::open(cx));
        }
    }

    pub fn all_tags_editor(&self) -> Option<&AllTagsEditorState> {
        self.all_tags_editor.as_ref()
    }

    pub fn all_tags_editor_mut(&mut self) -> Option<&mut AllTagsEditorState> {
        self.all_tags_editor.as_mut()
    }

    pub fn close_all_tags_editor(&mut self) {
        self.all_tags_editor = None;
    }

    pub fn perspective_tracking(&self) -> &PerspectiveTrackingDialogState {
        &self.perspective_tracking
    }

    pub fn perspective_tracking_mut(&mut self) -> &mut PerspectiveTrackingDialogState {
        &mut self.perspective_tracking
    }

    /// Routes key presses in full-screen mode with legacy precedence:
    /// point-pick / popover / hosted tool dialog / active gesture close before full-screen exits.
    pub fn handle_key_press(
        &mut self,
        keymap: &Keymap,
        ks: &Keystroke,
        viewport: &VideoViewport,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> VisualKeyOutcome {
        if !self.active {
            return VisualKeyOutcome::Ignored;
        }

        if ks.key.eq_ignore_ascii_case("escape") {
            if VideoOverlayRegistry::cancel_point_pick_global(cx) {
                return VisualKeyOutcome::Consumed;
            }
            if self.guide_open {
                self.guide_open = false;
                return VisualKeyOutcome::Consumed;
            }
            if self.menu_open {
                self.menu_open = false;
                return VisualKeyOutcome::Consumed;
            }
            if self.shapes_editor.take().is_some() {
                return VisualKeyOutcome::Consumed;
            }
            if self.all_tags_editor.take().is_some() {
                return VisualKeyOutcome::Consumed;
            }
            if self.perspective_tracking.visible {
                self.perspective_tracking.close();
                return VisualKeyOutcome::Consumed;
            }
            if let Some(handle) = cx.try_global::<VisualToolsHandle>().cloned() {
                let cancelled = handle.0.update(cx, |ctrl, ctrl_cx| ctrl.escape(ctrl_cx));
                if cancelled {
                    return VisualKeyOutcome::Consumed;
                }
            }
            self.leave();
            return VisualKeyOutcome::Consumed;
        }

        if ks.key.eq_ignore_ascii_case("menu") || ks.key.eq_ignore_ascii_case("contextmenu") {
            self.menu_open = true;
            return VisualKeyOutcome::Consumed;
        }

        if self.guide_open && (ks.key == " " || ks.key.eq_ignore_ascii_case("space")) {
            if let Some(guide) = self.active_guide(cx) {
                guide.open_online_guide(cx);
            }
            self.guide_open = false;
            return VisualKeyOutcome::Consumed;
        }

        if ks.modifiers.control && ks.key.eq_ignore_ascii_case("z") {
            if let Some(editor) = self.shapes_editor.as_mut() {
                editor.undo(cx);
                return VisualKeyOutcome::Consumed;
            }
            if let Some(editor) = self.all_tags_editor.as_mut() {
                editor.undo(cx);
                return VisualKeyOutcome::Consumed;
            }
        }

        dispatch_visual_key_press(
            keymap,
            ks,
            VisualKeyContext {
                video_focused: true,
                video_hovered: true,
                in_text_field: false,
                allow_numpad_hotkeys: false,
            },
            viewport,
            window,
            cx,
        )
    }
}
