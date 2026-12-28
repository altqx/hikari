use std::sync::Arc;

use gpui::{App, Entity, Global, Modifiers, Pixels, Size, WeakEntity, Window, px, size};
use hikari_dock::{DockWorkspace, Reach, frame_size, resize_frame};
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsEntity;
use hikari_video_panel_fit::{
    Bounds as FitBounds, Size as FitSize, SnapAxis, has_no_bars, snap_size, wheel_step_size,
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

/// Geometry constraints for resizing the Video panel (docked split or floating window). A side the
/// panel can't change has its current size as both limits.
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

    pub fn stage_size_in_panel(self, panel: FitSize) -> FitSize {
        FitSize {
            width: panel.width.saturating_sub(self.chrome_width),
            height: panel.height.saturating_sub(self.chrome_height),
        }
    }
}

/// Hook connecting the L3 Video panel to dock split / floating window resizing (`#1672`).
pub trait VideoResizeSink: Send + Sync + 'static {
    /// The limits for `panel_name`, which now shows a picture stage of size `stage`.
    fn resize_context(
        &self,
        panel_name: &str,
        stage: FitSize,
        window: &Window,
        cx: &App,
    ) -> Option<ResizeContext>;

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

    fn resize_context(
        &self,
        panel_name: &str,
        stage: FitSize,
        window: &Window,
        cx: &App,
    ) -> Option<ResizeContext> {
        let dock = self.dock.upgrade()?;
        let ws = dock.read(cx);
        let floating_host = ws.floating_host().read(cx);
        let floating = floating_host.is_floating(panel_name);
        let (panel, width, height) = if floating {
            let shown_in = floating_host.floating_window(panel_name)?;
            if shown_in.window_id() != window.window_handle().window_id()
                || floating_host.is_growing(panel_name)
            {
                return None;
            }
            let least = ws.panel_least_size(panel_name)?;
            let free = |least: Pixels| Some((whole(least), DEFAULT_MAX_PANEL_EXTENT));
            (frame_size(window), free(least.width), free(least.height))
        } else {
            let room = ws.panel_room(panel_name, cx)?;
            let limits = |reach: Reach| (reach.least.ceil() as i32, reach.most.floor() as i32);
            (room.size, room.width.map(limits), room.height.map(limits))
        };
        let axis = match (width, height) {
            (Some(_), Some(_)) => SnapAxis::Both,
            (Some(_), None) => SnapAxis::Width,
            (None, Some(_)) => SnapAxis::Height,
            (None, None) => return None,
        };
        let panel = FitSize {
            width: whole(panel.width),
            height: whole(panel.height),
        };
        let (min_width, max_width) = width.unwrap_or((panel.width, panel.width));
        let (min_height, max_height) = height.unwrap_or((panel.height, panel.height));
        Some(ResizeContext {
            axis,
            panel_bounds: FitBounds {
                min_width,
                min_height,
                max_width: max_width.max(min_width),
                max_height: max_height.max(min_height),
            },
            chrome_width: (panel.width - stage.width).max(0),
            chrome_height: (panel.height - stage.height).max(0),
            floating,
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
        let target = size(px(panel_size.width as f32), px(panel_size.height as f32));
        let floating_host = dock.read(cx).floating_host().clone();
        let Some(shown_in) = floating_host.read(cx).floating_window(panel_name) else {
            return dock.update(cx, |ws, cx| {
                ws.resize_docked_panel(panel_name, target, window, cx)
            });
        };
        if shown_in.window_id() == window.window_handle().window_id() {
            resize_frame(window, target);
            return true;
        }
        shown_in
            .update(cx, |_, window, _| resize_frame(window, target))
            .is_ok()
    }
}

fn whole(length: Pixels) -> i32 {
    f32::from(length).round() as i32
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

/// Computes the bar-less snapped panel size (including chrome) for `stage`. A side the user just
/// changed since `before` keeps its size when the other side can follow it. Otherwise the picture
/// covers as much area as the stage, so going back and forth between two shapes ends where it began.
pub fn compute_snapped_panel_size(
    stage: FitSize,
    before: Option<FitSize>,
    aspect_height_over_width: f64,
    ctx: ResizeContext,
) -> FitSize {
    let snapped =
        |stage, axis| snap_size(stage, aspect_height_over_width, axis, ctx.stage_bounds());
    let follower = before
        .filter(|_| ctx.axis == SnapAxis::Both)
        .and_then(|before| {
            let wider = (stage.width - before.width).abs() > 1;
            let taller = (stage.height - before.height).abs() > 1;
            match (wider, taller) {
                (true, false) => Some(SnapAxis::Height),
                (false, true) => Some(SnapAxis::Width),
                _ => None,
            }
        });
    let target = follower
        .map(|axis| snapped(stage, axis))
        .filter(|&stage| has_no_bars(stage, aspect_height_over_width))
        .unwrap_or_else(|| match ctx.axis {
            SnapAxis::Both => snapped(
                same_area_in_shape(stage, aspect_height_over_width),
                SnapAxis::Both,
            ),
            axis => snapped(stage, axis),
        });
    ctx.panel_size_from_stage(target)
}

fn same_area_in_shape(stage: FitSize, aspect_height_over_width: f64) -> FitSize {
    let width =
        (f64::from(stage.width) * f64::from(stage.height) / aspect_height_over_width).sqrt();
    FitSize {
        width: width.round() as i32,
        height: (width * aspect_height_over_width).round() as i32,
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, Context, EventEmitter, FocusHandle, Focusable, IntoElement, Render,
        TestAppContext, VisualTestContext, div,
    };
    use hikari_dock::{
        BasePanel, DockLayout, DockPanelEntry, DockPanelMeta, DockPlacement, FloatingWindowConfig,
        Panel, PanelCatalog, PanelEvent, SideBarFrameState, WorkspaceEnvelope,
    };
    use hikari_seams::Point2D;
    use hikari_settings::Defaults;
    use hikari_shell::{I18nEntity, I18nHandle, SettingsHandle, install_shell_globals};

    use super::*;
    use crate::source::{DummyVideoFrameSource, VideoSourceMeta, install_video_frame_source};
    use crate::view::{AspectChoice, PANEL_VIDEO, VideoPanelView};

    const WIDE: f64 = 9.0 / 16.0;

    fn context(axis: SnapAxis, max_width: i32, max_height: i32) -> ResizeContext {
        ResizeContext {
            axis,
            panel_bounds: FitBounds {
                min_width: 360,
                min_height: 280,
                max_width,
                max_height,
            },
            chrome_width: 40,
            chrome_height: 100,
            floating: false,
        }
    }

    #[test]
    fn the_side_the_user_changed_stays_and_the_other_follows() {
        let size = |width, height| FitSize { width, height };
        let roomy = context(SnapAxis::Both, 2000, 2000);
        let before = Some(size(640, 360));
        for (stage, before, ctx, expected) in [
            (size(800, 360), before, roomy, size(840, 550)),
            (size(640, 450), before, roomy, size(840, 550)),
            (size(480, 360), before, roomy, size(520, 370)),
            (size(640, 450), None, roomy, size(756, 502)),
            (
                size(800, 360),
                before,
                context(SnapAxis::Both, 2000, 460),
                size(680, 460),
            ),
        ] {
            let snapped = compute_snapped_panel_size(stage, before, WIDE, ctx);
            assert_eq!(snapped, expected, "{stage:?} {before:?}");
        }
    }

    #[test]
    fn going_back_and_forth_between_two_shapes_does_not_shrink_the_panel() {
        let ctx = context(SnapAxis::Both, 2000, 2000);
        let stage = |panel: FitSize| FitSize {
            width: panel.width - ctx.chrome_width,
            height: panel.height - ctx.chrome_height,
        };
        let start = FitSize {
            width: 640,
            height: 360,
        };
        let mut shown = start;
        for aspect in [0.75, WIDE, 0.75, WIDE] {
            shown = stage(compute_snapped_panel_size(shown, Some(shown), aspect, ctx));
            assert!(has_no_bars(shown, aspect), "{shown:?}");
        }
        assert!((shown.width - start.width).abs() <= 2, "{shown:?}");
    }

    struct Neighbour {
        name: &'static str,
        focus: FocusHandle,
    }

    impl EventEmitter<PanelEvent> for Neighbour {}

    impl Focusable for Neighbour {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for Neighbour {
        fn panel_name(&self) -> &'static str {
            self.name
        }
    }

    impl Panel for Neighbour {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            self.name
        }
    }

    impl Render for Neighbour {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    fn docked_video(
        video_at: DockPlacement,
        grid_at: DockPlacement,
        cx: &mut TestAppContext,
    ) -> (
        Entity<DockWorkspace>,
        Entity<VideoPanelView>,
        &mut VisualTestContext,
    ) {
        let i18n = cx.update(|cx| {
            install_shell_globals(cx);
            let settings = cx.new(|_| SettingsEntity::in_memory(Defaults::default()));
            let i18n = cx.new(|_| I18nEntity::bundled());
            cx.set_global(SettingsHandle(settings));
            cx.set_global(I18nHandle(i18n.clone()));
            i18n
        });
        let mut video = None;
        let (dock, vcx) = cx.add_window_view(|window, cx| {
            let catalog = PanelCatalog::new();
            let view = cx.new(|cx| VideoPanelView::new(WindowId(0), i18n, cx));
            video = Some(view.clone());
            catalog.insert(DockPanelEntry::new(
                DockPanelMeta::new(PANEL_VIDEO, PANEL_VIDEO),
                view,
            ));
            for name in ["editor", "grid"] {
                let panel = cx.new(|cx| Neighbour {
                    name,
                    focus: cx.focus_handle(),
                });
                catalog.insert(DockPanelEntry::new(DockPanelMeta::new(name, name), panel));
            }
            let panels = catalog.clone();
            DockWorkspace::new(
                "test-dock",
                catalog,
                move |area, window, cx| {
                    area.update(cx, |area, cx| {
                        let view = |name| panels.get(name).unwrap().panel_view();
                        let group = |name| DockLayout::tabs().panel_view(view(name), cx);
                        if video_at == grid_at {
                            let top = DockLayout::h_split()
                                .child(group(PANEL_VIDEO), Some(px(500.0)))
                                .child(group("editor"), Some(px(899.0)));
                            let layout = DockLayout::v_split()
                                .child(top, Some(px(500.0)))
                                .child(group("grid"), Some(px(399.0)));
                            area.set_center(layout, window, cx);
                        } else {
                            let (middle, side, at) = if grid_at == DockPlacement::Center {
                                ("grid", PANEL_VIDEO, video_at)
                            } else {
                                (PANEL_VIDEO, "grid", grid_at)
                            };
                            area.set_center(group(middle), window, cx);
                            let size = Some(px(420.0));
                            area.add_panel_view(view(side), at, size, window, cx);
                        }
                    });
                    WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx))
                },
                SideBarFrameState::with_defaults(&[], &[], 2400.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            )
        });
        vcx.update(|_, cx| {
            install_video_resize_sink(Arc::new(DockVideoResizeSink::new(&dock)), cx);
        });
        vcx.simulate_resize(size(px(1400.0), px(900.0)));
        vcx.run_until_parked();
        (dock, video.unwrap(), vcx)
    }

    fn shown_stage(video: &Entity<VideoPanelView>, vcx: &mut VisualTestContext) -> FitSize {
        vcx.run_until_parked();
        let stage = video.read_with(vcx, |video, _| video.viewport().stage_rect);
        FitSize {
            width: stage.width.round() as i32,
            height: stage.height.round() as i32,
        }
    }

    #[gpui::test]
    fn the_default_layout_leaves_no_bars_and_only_when_asked(cx: &mut TestAppContext) {
        let (_dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        let empty = shown_stage(&video, vcx);
        let anamorphic = VideoSourceMeta {
            sar_num: 32,
            sar_den: 27,
            ..VideoSourceMeta::dummy(720, 480)
        };
        let source = Arc::new(DummyVideoFrameSource::empty());
        vcx.update(|_, cx| install_video_frame_source(source.clone(), cx));
        let open = |meta, vcx: &mut VisualTestContext| {
            source.set_solid_video(meta, 0, 128, 128);
            video.update(vcx, |_, cx| cx.notify());
        };
        open(VideoSourceMeta::dummy(1280, 720), vcx);
        assert_eq!(shown_stage(&video, vcx), empty);

        video.update(vcx, |video, cx| {
            let settings = VideoScrollSettings {
                always_fit: true,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let fits = |shape: f64, what: &str, vcx: &mut VisualTestContext| {
            let stage = shown_stage(&video, vcx);
            assert!(has_no_bars(stage, 1.0 / shape), "{what}: {stage:?}");
        };
        fits(16.0 / 9.0, "turned on", vcx);
        open(VideoSourceMeta::dummy(640, 480), vcx);
        fits(4.0 / 3.0, "4:3", vcx);
        open(anamorphic, vcx);
        fits(720.0 * 32.0 / 27.0 / 480.0, "anamorphic", vcx);
        video.update(vcx, |video, cx| {
            video.set_aspect_choice(AspectChoice::Standard4x3, cx);
        });
        fits(4.0 / 3.0, "aspect override", vcx);
        vcx.simulate_resize(size(px(1700.0), px(820.0)));
        fits(4.0 / 3.0, "window resize", vcx);
    }

    fn turn_wheel(video: &Entity<VideoPanelView>, notches: f64, vcx: &mut VisualTestContext) {
        video.update_in(vcx, |video, window, cx| {
            let over = video.viewport().image_rect;
            let at = Point2D::new(over.x + 20.0, over.y + 20.0);
            assert!(video.handle_wheel_notches(at, Modifiers::default(), 0.0, notches, window, cx));
        });
    }

    #[gpui::test]
    fn the_wheel_resizes_beside_a_panel_that_leaves_no_room_without_bars(cx: &mut TestAppContext) {
        let (dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        dock.update_in(vcx, |dock, window, cx| {
            let tall = Some(size(px(700.0), px(600.0)));
            dock.set_panel_min_size("editor", tall, window, cx);
        });
        video.update(vcx, |video, cx| {
            video.set_dummy_video(1280, 720, cx);
            let settings = VideoScrollSettings {
                wheel: ScrollAction::ResizeBox,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let widest = shown_stage(&video, vcx);
        assert!(!has_no_bars(widest, WIDE), "{widest:?}");
        turn_wheel(&video, -1.0, vcx);
        let smaller = shown_stage(&video, vcx);
        assert!(smaller.width < widest.width, "{widest:?} {smaller:?}");
        dock.update_in(vcx, |dock, window, cx| {
            let less_tall = Some(size(px(700.0), px(560.0)));
            dock.set_panel_min_size("editor", less_tall, window, cx);
        });
        turn_wheel(&video, -1.0, vcx);
        let smallest = shown_stage(&video, vcx);
        assert!(smallest.width < smaller.width, "{smaller:?} {smallest:?}");
        dock.update_in(vcx, |dock, window, cx| {
            let tall = Some(size(px(700.0), px(600.0)));
            dock.set_panel_min_size("editor", tall, window, cx);
        });
        assert_eq!(shown_stage(&video, vcx).width, smallest.width);
        turn_wheel(&video, 1.0, vcx);
        let wider = shown_stage(&video, vcx);
        assert!(wider.width > smallest.width, "{smallest:?} {wider:?}");
    }

    #[gpui::test]
    fn quick_wheel_steps_end_at_one_size_without_bars(cx: &mut TestAppContext) {
        let (_dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        video.update(vcx, |video, cx| {
            video.set_dummy_video(1280, 720, cx);
            let settings = VideoScrollSettings {
                wheel: ScrollAction::ResizeBox,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let before = shown_stage(&video, vcx);
        for _ in 0..3 {
            turn_wheel(&video, -1.0, vcx);
        }
        let after = shown_stage(&video, vcx);
        assert!(after.width < before.width, "{before:?} {after:?}");
        assert!(has_no_bars(after, WIDE), "{after:?}");
        for _ in 0..3 {
            video.update(vcx, |_, cx| cx.notify());
            assert_eq!(shown_stage(&video, vcx), after);
        }
    }

    #[gpui::test]
    fn a_video_opened_before_its_window_is_active_is_fitted_later(cx: &mut TestAppContext) {
        let (dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        vcx.update(|_, cx| cx.remove_global::<VideoResizeSinkHandle>());
        video.update(vcx, |video, cx| {
            video.set_dummy_video(640, 480, cx);
            let settings = VideoScrollSettings {
                always_fit: true,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        assert!(!has_no_bars(shown_stage(&video, vcx), 3.0 / 4.0));
        vcx.update(|window, cx| {
            install_video_resize_sink(Arc::new(DockVideoResizeSink::new(&dock)), cx);
            window.refresh();
        });
        assert!(has_no_bars(shown_stage(&video, vcx), 3.0 / 4.0));
    }

    #[gpui::test]
    fn a_panel_that_starts_to_float_is_fitted(cx: &mut TestAppContext) {
        let (dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        video.update(vcx, |video, cx| {
            video.set_dummy_video(640, 480, cx);
            let settings = VideoScrollSettings {
                always_fit: true,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        shown_stage(&video, vcx);
        vcx.update(|window, cx| {
            DockWorkspace::toggle_floating(&dock, PANEL_VIDEO, window, cx).detach();
        });
        shown_stage(&video, vcx);
        let floating = dock.read_with(vcx, |dock, cx| {
            let host = dock.floating_host().read(cx);
            host.floating_window(PANEL_VIDEO).unwrap()
        });
        let asked_for = vcx
            .update_window(floating, |_, window, _| window.bounds().size)
            .unwrap();
        let floating = &mut VisualTestContext::from_window(floating, vcx);
        floating.simulate_resize(asked_for);
        let stage = shown_stage(&video, floating);
        assert!(has_no_bars(stage, 3.0 / 4.0), "{stage:?}");
    }

    #[gpui::test]
    fn a_fitted_panel_leaves_the_grid_its_least_size(cx: &mut TestAppContext) {
        for (video_at, grid_at) in [
            (DockPlacement::Right, DockPlacement::Center),
            (DockPlacement::Bottom, DockPlacement::Center),
            (DockPlacement::Center, DockPlacement::Bottom),
        ] {
            let (dock, video, vcx) = docked_video(video_at, grid_at, cx);
            let least = vcx.update(|window, cx| {
                dock.update(cx, |dock, cx| {
                    let body = size(px(400.0), px(300.0));
                    dock.set_panel_min_size("grid", Some(body), window, cx);
                    dock.panel_least_size("grid").unwrap()
                })
            });
            video.update(vcx, |video, cx| {
                video.set_dummy_video(1280, 720, cx);
                let settings = VideoScrollSettings {
                    always_fit: true,
                    ..video.scroll_settings()
                };
                video.set_scroll_settings(settings, cx);
            });
            vcx.run_until_parked();
            let grid = dock.read_with(vcx, |dock, cx| dock.panel_room("grid", cx).unwrap().size);
            assert!(grid.width >= least.width, "{video_at:?}: {grid:?}");
            assert!(grid.height >= least.height, "{video_at:?}: {grid:?}");
        }
    }

    #[gpui::test]
    fn a_video_alone_in_the_middle_moves_the_dock_next_to_it(cx: &mut TestAppContext) {
        for (grid_at, room) in [
            (DockPlacement::Right, size(px(1400.0), px(700.0))),
            (DockPlacement::Left, size(px(1400.0), px(700.0))),
            (DockPlacement::Bottom, size(px(900.0), px(900.0))),
        ] {
            let (_dock, video, vcx) = docked_video(DockPlacement::Center, grid_at, cx);
            vcx.simulate_resize(room);
            video.update(vcx, |video, cx| {
                video.set_dummy_video(1280, 720, cx);
                let settings = VideoScrollSettings {
                    always_fit: true,
                    ..video.scroll_settings()
                };
                video.set_scroll_settings(settings, cx);
            });
            let stage = shown_stage(&video, vcx);
            assert!(has_no_bars(stage, WIDE), "{grid_at:?}: {stage:?}");
        }
    }

    #[gpui::test]
    fn a_video_above_the_grid_leaves_the_side_dock_alone(cx: &mut TestAppContext) {
        let (dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        let side_width = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            dock.read_with(vcx, |dock, cx| {
                dock.dock_area().read(cx).dock_size(DockPlacement::Right)
            })
        };
        vcx.update(|window, cx| {
            let editor = dock.read(cx).catalog().get("editor").unwrap();
            let area = dock.read(cx).dock_area().clone();
            area.update(cx, |area, cx| {
                editor.remove_from_dock(area, window, cx);
                let size = Some(px(300.0));
                area.add_panel_view(editor.panel_view(), DockPlacement::Right, size, window, cx);
            });
        });
        let before = side_width(vcx);
        video.update(vcx, |video, cx| {
            video.set_dummy_video(640, 480, cx);
            let settings = VideoScrollSettings {
                always_fit: true,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        assert_eq!(side_width(vcx), before);
        assert!(before.is_some());
        vcx.simulate_resize(size(px(1400.0), px(1000.0)));
        assert_eq!(side_width(vcx), before);
    }

    #[gpui::test]
    fn window_resize_and_maximize_restore_do_not_ratchet_or_mutate_dock_splits(
        cx: &mut TestAppContext,
    ) {
        let (dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        let panel_size = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            dock.read_with(vcx, |dock, cx| {
                dock.panel_room(PANEL_VIDEO, cx).unwrap().size
            })
        };
        video.update(vcx, |video, cx| {
            video.set_dummy_video(1280, 720, cx);
            let settings = VideoScrollSettings {
                model: ZoomModel::Aegisub35,
                wheel: ScrollAction::ResizeBox,
                always_fit: false,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let initial_panel = panel_size(vcx);
        let initial_stage = shown_stage(&video, vcx);
        assert!(has_no_bars(initial_stage, WIDE), "{initial_stage:?}");
        let initial_h_ratio = f32::from(initial_panel.width) / 1400.0;
        let initial_v_ratio = f32::from(initial_panel.height) / 900.0;

        for (w, h) in [
            (1500.0, 900.0),
            (1600.0, 900.0),
            (1600.0, 820.0),
            (1920.0, 1080.0),
            (1150.0, 720.0),
            (1400.0, 900.0),
        ] {
            vcx.simulate_resize(size(px(w), px(h)));
            let p = panel_size(vcx);
            let h_ratio = f32::from(p.width) / w;
            let v_ratio = f32::from(p.height) / h;
            assert!(
                (h_ratio - initial_h_ratio).abs() < 0.01
                    && (v_ratio - initial_v_ratio).abs() < 0.01,
                "wheel-resize mode mutated dock ratios at ({w},{h}): expected ({initial_h_ratio:.3},{initial_v_ratio:.3}) got ({h_ratio:.3},{v_ratio:.3})"
            );
        }
        let restored = panel_size(vcx);
        assert!(
            (f32::from(restored.width) - f32::from(initial_panel.width)).abs() <= 1.0
                && (f32::from(restored.height) - f32::from(initial_panel.height)).abs() <= 1.0,
            "returning to 1400x900 drifted panel: before={initial_panel:?} after={restored:?}"
        );

        vcx.update(|window, cx| {
            dock.update(cx, |dock, cx| {
                dock.resize_docked_panel(
                    PANEL_VIDEO,
                    size(px(720.0), initial_panel.height),
                    window,
                    cx,
                );
            });
        });
        let after_divider_stage = shown_stage(&video, vcx);
        assert!(
            has_no_bars(after_divider_stage, WIDE)
                && after_divider_stage.width > initial_stage.width,
            "explicit dock divider resize must still snap: {initial_stage:?} -> {after_divider_stage:?}"
        );

        dock.update_in(vcx, |dock, window, cx| {
            dock.set_panel_min_size("editor", Some(size(px(500.0), px(300.0))), window, cx);
            dock.set_panel_min_size("grid", Some(size(px(400.0), px(300.0))), window, cx);
        });
        video.update(vcx, |video, cx| {
            let settings = VideoScrollSettings {
                always_fit: true,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let fit_initial = panel_size(vcx);
        assert!(has_no_bars(shown_stage(&video, vcx), WIDE));

        for _ in 0..3 {
            for (w, h) in [
                (1920.0, 1080.0),
                (1400.0, 900.0),
                (1700.0, 900.0),
                (1700.0, 700.0),
                (1000.0, 700.0),
                (1400.0, 900.0),
            ] {
                vcx.simulate_resize(size(px(w), px(h)));
                let stage = shown_stage(&video, vcx);
                assert!(
                    has_no_bars(stage, WIDE),
                    "always_fit at ({w},{h}): {stage:?}"
                );
            }
        }
        let fit_after = panel_size(vcx);
        assert!(
            (f32::from(fit_after.width) - f32::from(fit_initial.width)).abs() <= 1.0
                && (f32::from(fit_after.height) - f32::from(fit_initial.height)).abs() <= 1.0,
            "always_fit ratcheted panel size across repeated window resizes: before={fit_initial:?} after={fit_after:?}"
        );

        video.update(vcx, |video, cx| {
            let settings = VideoScrollSettings {
                always_fit: false,
                wheel: ScrollAction::Nothing,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
            video.set_zoom(2.0, cx);
        });
        vcx.run_until_parked();
        let stage_base = shown_stage(&video, vcx);
        let zoom_base = video.read_with(vcx, |v, _| v.viewport().zoom);
        let double_height = (f32::from(panel_size(vcx).height) + stage_base.height as f32)
            / (f32::from(panel_size(vcx).height) / 900.0);
        vcx.simulate_resize(size(px(2800.0), px(double_height)));
        let _ = shown_stage(&video, vcx);
        vcx.simulate_resize(size(px(1400.0), px(900.0)));
        let _ = shown_stage(&video, vcx);
        let zoom_after = video.read_with(vcx, |v, _| v.viewport().zoom);
        assert!(
            (zoom_after - zoom_base).abs() < 0.05,
            "Aegisub35 zoom lost across 2x window resize roundtrip: before={zoom_base} after={zoom_after}"
        );
    }

    #[gpui::test]
    fn entering_and_exiting_fullscreen_preserves_docked_panel_size_and_zoom(
        cx: &mut TestAppContext,
    ) {
        use crate::view::{install_video_fullscreen_opener, video_fullscreen_root};
        use gpui::{Bounds, WindowBounds, WindowOptions, point};

        let (dock, video, vcx) = docked_video(DockPlacement::Center, DockPlacement::Center, cx);
        let fs_size_cell = std::rc::Rc::new(std::cell::Cell::new(size(px(1920.0), px(1080.0))));
        let fs_size_for_opener = std::rc::Rc::clone(&fs_size_cell);
        vcx.update(|_, cx| {
            install_video_fullscreen_opener(
                std::rc::Rc::new(move |_monitor, panel, _main, cx| {
                    let fs_size = fs_size_for_opener.get();
                    let options = WindowOptions {
                        window_bounds: Some(WindowBounds::Fullscreen(Bounds::new(
                            point(px(0.0), px(0.0)),
                            fs_size,
                        ))),
                        titlebar: None,
                        ..Default::default()
                    };
                    let root = panel.clone();
                    let opening = cx
                        .open_window(options, move |win, cx| video_fullscreen_root(root, win, cx));
                    cx.spawn(async move |cx| {
                        if let Ok(handle) = opening.await {
                            cx.update(|cx| {
                                panel.update(cx, |p, _| p.set_fullscreen_window(handle.into()));
                            });
                        }
                    })
                    .detach();
                }),
                cx,
            );
        });

        let panel_size = |vcx: &mut VisualTestContext| {
            vcx.run_until_parked();
            dock.read_with(vcx, |dock, cx| {
                dock.panel_room(PANEL_VIDEO, cx).unwrap().size
            })
        };

        video.update(vcx, |video, cx| {
            video.set_dummy_video(1280, 720, cx);
            let settings = VideoScrollSettings {
                model: ZoomModel::Aegisub35,
                wheel: ScrollAction::ResizeBox,
                always_fit: false,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let _ = shown_stage(&video, vcx);
        vcx.simulate_resize(size(px(1600.0), px(900.0)));
        let stage_before = shown_stage(&video, vcx);
        let panel_before = panel_size(vcx);
        assert!(!has_no_bars(stage_before, WIDE), "{stage_before:?}");

        video.update(vcx, |video, cx| {
            video.set_zoom(2.0, cx);
        });
        vcx.run_until_parked();
        let zoom_before = video.read_with(vcx, |v, _| {
            let vp = v.viewport();
            (v.zoom_readout_percent(), vp.zoom, vp.pan)
        });

        let fs_exact_2x = size(
            px((stage_before.height * 2 * 16 / 9 + 16) as f32),
            px((stage_before.height * 2) as f32),
        );
        fs_size_cell.set(fs_exact_2x);

        video.update(vcx, |video, cx| {
            video.enter_fullscreen_in_window(None, cx);
            video.set_fullscreen_bar_awake(false, cx);
        });
        vcx.run_until_parked();
        let fs = video
            .read_with(vcx, |v, _| v.fullscreen_window())
            .expect("fullscreen window opened");
        {
            let mut fs_vcx = VisualTestContext::from_window(fs, vcx);
            fs_vcx.simulate_resize(fs_exact_2x);
            fs_vcx.run_until_parked();
            fs_vcx.update(|win, cx| {
                video.update(cx, |v, cx| v.exit_fullscreen_in_window(Some(win), cx));
            });
            fs_vcx.run_until_parked();
        }
        vcx.run_until_parked();

        assert_eq!(
            panel_size(vcx),
            panel_before,
            "panel changed after fullscreen window close"
        );
        assert_eq!(
            shown_stage(&video, vcx),
            stage_before,
            "stage changed after fullscreen window close"
        );
        let zoom_after_1 = video.read_with(vcx, |v, _| {
            let vp = v.viewport();
            (v.zoom_readout_percent(), vp.zoom, vp.pan)
        });
        assert_eq!(
            zoom_after_1.0, zoom_before.0,
            "zoom readout changed: {zoom_before:?} -> {zoom_after_1:?}"
        );
        assert!(
            (zoom_after_1.1 - zoom_before.1).abs() < 1e-3 && zoom_after_1.2 == zoom_before.2,
            "zoom/pan changed after fullscreen close: {zoom_before:?} -> {zoom_after_1:?}"
        );

        fs_size_cell.set(size(px(1920.0), px(1080.0)));
        video.update(vcx, |video, cx| video.enter_fullscreen_in_window(None, cx));
        vcx.run_until_parked();
        let fs2 = video
            .read_with(vcx, |v, _| v.fullscreen_window())
            .expect("second fullscreen window opened");
        {
            let fs_vcx = VisualTestContext::from_window(fs2, vcx);
            fs_vcx.simulate_resize(size(px(1920.0), px(1080.0)));
            fs_vcx.run_until_parked();
        }
        video.update(vcx, |video, cx| video.exit_fullscreen_in_window(None, cx));
        let _ = fs2.update(vcx, |_, win, cx| {
            win.draw(cx).clear(cx);
        });
        vcx.run_until_parked();

        assert_eq!(
            panel_size(vcx),
            panel_before,
            "panel changed after main-window fullscreen exit"
        );
        assert_eq!(
            shown_stage(&video, vcx),
            stage_before,
            "stage changed after main-window fullscreen exit"
        );
        let zoom_after_2 = video.read_with(vcx, |v, _| {
            let vp = v.viewport();
            (v.zoom_readout_percent(), vp.zoom, vp.pan)
        });
        assert_eq!(
            zoom_after_2.0, zoom_before.0,
            "zoom readout changed on path 2"
        );
        assert!(
            (zoom_after_2.1 - zoom_before.1).abs() < 1e-3 && zoom_after_2.2 == zoom_before.2,
            "zoom/pan changed on path 2: {zoom_before:?} -> {zoom_after_2:?}"
        );

        video.update(vcx, |video, cx| {
            let settings = VideoScrollSettings {
                always_fit: true,
                ..video.scroll_settings()
            };
            video.set_scroll_settings(settings, cx);
        });
        let fit_stage_before = shown_stage(&video, vcx);
        assert!(
            has_no_bars(fit_stage_before, WIDE),
            "enabling always_fit while wheel-resize is active must snap: {fit_stage_before:?}"
        );
        let fit_panel_before = panel_size(vcx);
        video.update(vcx, |video, cx| video.enter_fullscreen_in_window(None, cx));
        vcx.run_until_parked();
        let fs3 = video
            .read_with(vcx, |v, _| v.fullscreen_window())
            .expect("third fullscreen window opened");
        {
            let fs_vcx = VisualTestContext::from_window(fs3, vcx);
            fs_vcx.simulate_resize(size(px(1920.0), px(1080.0)));
            fs_vcx.run_until_parked();
        }
        video.update(vcx, |video, cx| video.exit_fullscreen_in_window(None, cx));
        vcx.run_until_parked();
        assert_eq!(
            panel_size(vcx),
            fit_panel_before,
            "always_fit panel changed after fullscreen exit"
        );
        assert_eq!(
            shown_stage(&video, vcx),
            fit_stage_before,
            "always_fit stage changed after fullscreen exit"
        );

        video.update(vcx, |video, cx| video.enter_fullscreen_in_window(None, cx));
        vcx.run_until_parked();
        vcx.simulate_resize(size(px(1500.0), px(900.0)));
        vcx.run_until_parked();
        video.update(vcx, |video, cx| video.exit_fullscreen_in_window(None, cx));
        vcx.run_until_parked();
        let post_fs_panel = panel_size(vcx);
        let post_fs_stage = shown_stage(&video, vcx);
        assert!(
            has_no_bars(post_fs_stage, WIDE),
            "always_fit after main-window resize in fullscreen: {post_fs_stage:?}"
        );
        let widened_target = size(post_fs_panel.width + px(140.0), post_fs_panel.height);
        vcx.update(|window, cx| {
            dock.update(cx, |dock, cx| {
                dock.resize_docked_panel(PANEL_VIDEO, widened_target, window, cx);
            });
        });
        let after_dock_panel = panel_size(vcx);
        let after_dock_stage = shown_stage(&video, vcx);
        assert!(
            has_no_bars(after_dock_stage, WIDE)
                && after_dock_stage.width > post_fs_stage.width + 80,
            "non-drag dock resize after fullscreen window resize must snap explicitly: {post_fs_stage:?} -> {after_dock_stage:?}"
        );
        vcx.simulate_resize(size(px(1700.0), px(900.0)));
        let _ = shown_stage(&video, vcx);
        vcx.simulate_resize(size(px(1500.0), px(900.0)));
        let roundtrip_panel = panel_size(vcx);
        assert!(
            (f32::from(roundtrip_panel.width) - f32::from(after_dock_panel.width)).abs() <= 1.0
                && (f32::from(roundtrip_panel.height) - f32::from(after_dock_panel.height)).abs()
                    <= 1.0,
            "baseline_panel_share was not updated after post-fullscreen dock resize: expected {after_dock_panel:?} got {roundtrip_panel:?}"
        );
    }
}
