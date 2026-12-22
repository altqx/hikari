use std::sync::Arc;

use gpui::{App, Entity, Global, Modifiers, Pixels, Size, WeakEntity, Window, px, size};
use hikari_dock::{DockPlacement, DockWorkspace, ScreenRect, find_panel_placement, resize_frame};
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsEntity;
use hikari_video_panel_fit::{
    Bounds as FitBounds, Size as FitSize, SnapAxis, snap_size, wheel_step_size,
};
use hikari_visual_tools::{ScrollAction, ZoomModel};

/// Logical height of the Video panel's seek bar and transport row below the stage.
pub const CHROME_HEIGHT: i32 = 56;

/// Logical width of the visual tool rail beside the stage.
pub const CHROME_WIDTH: i32 = 32;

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
    fn resize_context(&self, panel_name: &str, window: &Window, cx: &App) -> Option<ResizeContext>;

    fn apply_panel_size(
        &self,
        panel_name: &str,
        panel_size: FitSize,
        window: &mut Window,
        cx: &mut App,
    ) -> bool;

    /// Reports the smallest body (inside the panel margins and header) the panel can lay out in.
    fn set_min_body_size(
        &self,
        _panel_name: &str,
        _body: Size<Pixels>,
        _window: &mut Window,
        _cx: &mut App,
    ) {
    }
}

/// GPUI global supplying the active [`VideoResizeSink`].
pub struct VideoResizeSinkHandle(pub Arc<dyn VideoResizeSink>);

impl Global for VideoResizeSinkHandle {}

/// Installs `sink` as the global [`VideoResizeSinkHandle`].
pub fn install_video_resize_sink(sink: Arc<dyn VideoResizeSink>, cx: &mut App) {
    cx.set_global(VideoResizeSinkHandle(sink));
}

const DEFAULT_MIN_PANEL_WIDTH: i32 = 240;
const DEFAULT_MIN_PANEL_HEIGHT: i32 = 180;
const DEFAULT_MAX_PANEL_EXTENT: i32 = 4096;

/// [`VideoResizeSink`] backed by a live [`DockWorkspace`] (handling both docked edge splits via
/// `resize_dock_clamped` and floating windows via `FloatingHost::set_floating_bounds`).
pub struct DockVideoResizeSink {
    dock: WeakEntity<DockWorkspace>,
}

impl DockVideoResizeSink {
    pub fn new(dock: &Entity<DockWorkspace>) -> Self {
        Self {
            dock: dock.downgrade(),
        }
    }
}

impl VideoResizeSink for DockVideoResizeSink {
    fn set_min_body_size(
        &self,
        panel_name: &str,
        body: Size<Pixels>,
        window: &mut Window,
        cx: &mut App,
    ) {
        if let Some(dock) = self.dock.upgrade() {
            dock.update(cx, |dock, cx| {
                dock.set_panel_min_size(panel_name, Some(body), window, cx);
            });
        }
    }

    fn resize_context(&self, panel_name: &str, window: &Window, cx: &App) -> Option<ResizeContext> {
        let dock = self.dock.upgrade()?;
        let ws = dock.read(cx);
        let (min_w, min_h) = ws.panel_min_size(panel_name).map_or(
            (DEFAULT_MIN_PANEL_WIDTH, DEFAULT_MIN_PANEL_HEIGHT),
            |s| {
                (
                    (f32::from(s.width).round() as i32).max(DEFAULT_MIN_PANEL_WIDTH),
                    (f32::from(s.height).round() as i32).max(DEFAULT_MIN_PANEL_HEIGHT),
                )
            },
        );
        let chrome_height = CHROME_HEIGHT;

        if ws.floating_host().read(cx).is_floating(panel_name) {
            return Some(ResizeContext {
                axis: SnapAxis::Both,
                panel_bounds: FitBounds {
                    min_width: min_w,
                    min_height: min_h,
                    max_width: DEFAULT_MAX_PANEL_EXTENT,
                    max_height: DEFAULT_MAX_PANEL_EXTENT,
                },
                chrome_width: CHROME_WIDTH,
                chrome_height,
                floating: true,
            });
        }

        let entry = ws.catalog().get(panel_name)?;
        let placement = find_panel_placement(ws.dock_area().read(cx), entry.panel_id(cx))?;
        let dock_min = f32::from(ws.dock_min_extent(placement, cx)).round() as i32;
        let win_size = window.bounds().size;
        let win_w = f32::from(win_size.width);
        let win_h = f32::from(win_size.height);
        let (axis, min_width, min_height, max_width, max_height) = match placement {
            DockPlacement::Left | DockPlacement::Right => {
                let min_width = min_w.max(dock_min);
                let max_width = if win_w > 0.0 {
                    (win_w * 0.85).round() as i32
                } else {
                    DEFAULT_MAX_PANEL_EXTENT
                }
                .max(min_width);
                let max_height = if win_h > 0.0 {
                    win_h.round() as i32
                } else {
                    DEFAULT_MAX_PANEL_EXTENT
                }
                .max(min_h);
                (SnapAxis::Width, min_width, min_h, max_width, max_height)
            }
            DockPlacement::Bottom => {
                let min_height = min_h.max(dock_min);
                let max_width = if win_w > 0.0 {
                    win_w.round() as i32
                } else {
                    DEFAULT_MAX_PANEL_EXTENT
                }
                .max(min_w);
                let max_height = if win_h > 0.0 {
                    (win_h * 0.85).round() as i32
                } else {
                    DEFAULT_MAX_PANEL_EXTENT
                }
                .max(min_height);
                (SnapAxis::Height, min_w, min_height, max_width, max_height)
            }
            DockPlacement::Center => return None,
        };
        Some(ResizeContext {
            axis,
            panel_bounds: FitBounds {
                min_width,
                min_height,
                max_width,
                max_height,
            },
            chrome_width: CHROME_WIDTH,
            chrome_height,
            floating: false,
        })
    }

    fn apply_panel_size(
        &self,
        panel_name: &str,
        panel_size: FitSize,
        window: &mut Window,
        cx: &mut App,
    ) -> bool {
        let Some(dock) = self.dock.upgrade() else {
            return false;
        };
        let floating_host = dock.read(cx).floating_host().clone();
        if floating_host.read(cx).is_floating(panel_name) {
            let current = floating_host
                .read(cx)
                .floating_bounds(panel_name)
                .unwrap_or_else(|| ScreenRect::new(0, 0, panel_size.width, panel_size.height));
            let target = ScreenRect::new(
                current.x,
                current.y,
                panel_size.width.max(DEFAULT_MIN_PANEL_WIDTH),
                panel_size.height.max(DEFAULT_MIN_PANEL_HEIGHT),
            );
            let floating_win = floating_host.read(cx).floating_window(panel_name);
            let applied = floating_host
                .update(cx, |fh, cx| fh.set_floating_bounds(panel_name, target, cx))
                .is_ok();
            if applied && let Some(win_handle) = floating_win {
                let target_size = size(px(target.width as f32), px(target.height as f32));
                if win_handle.window_id() == window.window_handle().window_id() {
                    resize_frame(window, target_size);
                } else {
                    let _ = win_handle.update(cx, |_, win, _| resize_frame(win, target_size));
                }
            }
            return applied;
        }

        let placement = {
            let ws = dock.read(cx);
            let Some(entry) = ws.catalog().get(panel_name) else {
                return false;
            };
            find_panel_placement(ws.dock_area().read(cx), entry.panel_id(cx))
        };
        let Some(placement) = placement else {
            return false;
        };

        let win_size = window.bounds().size;
        let requested = match placement {
            DockPlacement::Left | DockPlacement::Right => {
                let max_w = (f32::from(win_size.width) * 0.85).max(DEFAULT_MIN_PANEL_WIDTH as f32);
                px((panel_size.width as f32).min(max_w))
            }
            DockPlacement::Bottom => {
                let max_h =
                    (f32::from(win_size.height) * 0.85).max(DEFAULT_MIN_PANEL_HEIGHT as f32);
                px((panel_size.height as f32).min(max_h))
            }
            DockPlacement::Center => return false,
        };
        dock.update(cx, |ws, cx| {
            let _ = ws.resize_dock_clamped(placement, requested, window, cx);
        });
        true
    }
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
