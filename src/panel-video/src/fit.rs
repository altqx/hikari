use std::sync::Arc;

use gpui::{App, Global, Modifiers, Window};
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsEntity;
use hikari_video_panel_fit::{
    Bounds as FitBounds, Size as FitSize, SnapAxis, snap_size, wheel_step_size,
};
use hikari_visual_tools::{ScrollAction, ZoomModel};

/// Logical height of the Video panel's top tool/zoom strip.
pub const CHROME_TOP_HEIGHT: i32 = 28;

/// Logical height of the Video panel's bottom transport/seek strip.
pub const CHROME_BOTTOM_HEIGHT: i32 = 36;

/// Scroll-wheel and bar-less snap settings for the Video panel (`#1672`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct VideoScrollSettings {
    pub model: ZoomModel,
    pub wheel: ScrollAction,
    pub ctrl_wheel: ScrollAction,
    pub shift_wheel: ScrollAction,
    pub always_fit: bool,
}

impl Default for VideoScrollSettings {
    fn default() -> Self {
        Self {
            model: ZoomModel::Legacy,
            wheel: ScrollAction::Nothing,
            ctrl_wheel: ScrollAction::Zoom,
            shift_wheel: ScrollAction::Pan,
            always_fit: false,
        }
    }
}

impl VideoScrollSettings {
    pub fn from_settings(settings: &SettingsEntity) -> Self {
        let win = WindowId(0);
        let model = match settings.integer(ids::VIDEO_ZOOM_MODEL, win) {
            0 => ZoomModel::Aegisub35,
            _ => ZoomModel::Legacy,
        };
        let wheel = ScrollAction::from_setting(settings.integer(ids::VIDEO_SCROLL_ACTION, win));
        let ctrl_wheel =
            ScrollAction::from_setting(settings.integer(ids::VIDEO_CTRL_SCROLL_ACTION, win));
        let shift_wheel =
            ScrollAction::from_setting(settings.integer(ids::VIDEO_SHIFT_SCROLL_ACTION, win));
        let always_fit = settings.boolean(ids::VIDEO_FIT_PANEL_TO_VIDEO, win);
        Self {
            model,
            wheel,
            ctrl_wheel,
            shift_wheel,
            always_fit,
        }
    }

    pub const fn any_resize_enabled(self) -> bool {
        self.wheel.is_resize() || self.ctrl_wheel.is_resize() || self.shift_wheel.is_resize()
    }

    pub const fn snap_enabled(self) -> bool {
        self.any_resize_enabled() || self.always_fit
    }

    pub const fn action_for_modifiers(self, modifiers: Modifiers) -> ScrollAction {
        if modifiers.control || modifiers.platform {
            self.ctrl_wheel
        } else if modifiers.shift {
            self.shift_wheel
        } else {
            self.wheel
        }
    }
}

/// Geometry constraints for resizing the Video panel (docked split or floating window).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ResizeContext {
    pub axis: SnapAxis,
    pub panel_bounds: FitBounds,
    pub chrome_width: i32,
    pub chrome_height: i32,
    pub floating: bool,
}

impl ResizeContext {
    pub fn stage_bounds(self) -> FitBounds {
        let min_w = (self.panel_bounds.min_width - self.chrome_width).max(1);
        let min_h = (self.panel_bounds.min_height - self.chrome_height).max(1);
        let max_w = (self.panel_bounds.max_width - self.chrome_width).max(min_w);
        let max_h = (self.panel_bounds.max_height - self.chrome_height).max(min_h);
        FitBounds {
            min_width: min_w,
            min_height: min_h,
            max_width: max_w,
            max_height: max_h,
        }
    }

    pub fn panel_size_from_stage(self, stage: FitSize) -> FitSize {
        FitSize {
            width: stage
                .width
                .saturating_add(self.chrome_width)
                .clamp(self.panel_bounds.min_width, self.panel_bounds.max_width),
            height: stage
                .height
                .saturating_add(self.chrome_height)
                .clamp(self.panel_bounds.min_height, self.panel_bounds.max_height),
        }
    }
}

/// Hook connecting the L3 Video panel to dock split / floating window resizing (`#1672`).
pub trait VideoResizeSink: Send + Sync + 'static {
    fn resize_context(&self, panel_name: &str, cx: &App) -> Option<ResizeContext>;

    fn apply_panel_size(
        &self,
        panel_name: &str,
        panel_size: FitSize,
        window: &mut Window,
        cx: &mut App,
    ) -> bool;
}

/// GPUI global supplying the active [`VideoResizeSink`].
pub struct VideoResizeSinkHandle(pub Arc<dyn VideoResizeSink>);

impl Global for VideoResizeSinkHandle {}

/// Installs `sink` as the global [`VideoResizeSinkHandle`].
pub fn install_video_resize_sink(sink: Arc<dyn VideoResizeSink>, cx: &mut App) {
    cx.set_global(VideoResizeSinkHandle(sink));
}

/// Computes the target panel size (including chrome) after `notches` wheel steps so only the
/// picture stage is fitted without letterbox/pillarbox bars.
pub fn compute_wheel_panel_size(
    displayed_stage: FitSize,
    aspect_height_over_width: f64,
    notches: f64,
    ctx: ResizeContext,
) -> FitSize {
    let target_stage = wheel_step_size(
        displayed_stage,
        aspect_height_over_width,
        notches,
        ctx.axis,
        ctx.stage_bounds(),
    );
    ctx.panel_size_from_stage(target_stage)
}

/// Computes the bar-less snapped panel size (including chrome) for `current_stage`.
pub fn compute_snapped_panel_size(
    current_stage: FitSize,
    aspect_height_over_width: f64,
    ctx: ResizeContext,
) -> FitSize {
    let target_stage = snap_size(
        current_stage,
        aspect_height_over_width,
        ctx.axis,
        ctx.stage_bounds(),
    );
    ctx.panel_size_from_stage(target_stage)
}
