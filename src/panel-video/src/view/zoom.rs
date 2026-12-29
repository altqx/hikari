use gpui::{
    App, Context, MouseButton, MouseDownEvent, MouseMoveEvent, PinchEvent, Pixels, Point,
    SharedString, TouchPhase, Window,
};
use hikari_seams::Point2D;
use hikari_settings::{WindowId, ids};
use hikari_shell::SettingsHandle;
use hikari_visual_tools::{ScrollAction, VideoView, ZoomModel, wheel_zoom_percent};

use super::{VideoPanelView, whole_notches};

const DEFAULT_ZOOM_PERCENT: i64 = 200;

impl VideoPanelView {
    fn change_view(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut VideoView)) {
        change(&mut self.stage.borrow_mut().view);
        cx.notify();
    }

    pub fn zoom(&self) -> f64 {
        f64::from(self.stage.borrow().view.zoom_percent())
    }

    pub fn is_zoomed_or_panned(&self) -> bool {
        let stage = self.stage.borrow();
        let pan = stage.view.pan();
        stage.view.has_video()
            && (stage.view.is_zoomed()
                || stage.view.zoom_percent() != 1.0
                || pan.x != 0.0
                || pan.y != 0.0)
    }

    /// Height over width of the picture on the stage, or of the last one when no video is open.
    pub fn stage_aspect_ratio(&self) -> f32 {
        self.stage.borrow().view.aspect_ratio()
    }

    pub fn zoom_readout_percent(&self) -> i32 {
        self.stage.borrow().view.readout_percent()
    }

    pub fn is_at_zoom_level(&self, percent: i32) -> bool {
        self.is_zoomed_or_panned() && self.zoom_readout_percent() == percent
    }

    pub(super) fn zoom_label(&self, cx: &App) -> SharedString {
        if self.is_zoomed_or_panned() {
            let percent = self.zoom_readout_percent().to_string();
            self.t1("video-text-19116db0", &percent, cx)
        } else {
            self.t("video-fit", cx)
        }
    }

    /// Zooms so that `percent` / 100 logical pixels show one pixel of the video.
    pub fn zoom_to_percent(&mut self, percent: f64, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.zoom_to_percent(percent));
    }

    pub fn zoom_to_device_pixels(&mut self, cx: &mut Context<Self>) {
        self.change_view(cx, VideoView::zoom_to_device_pixels);
    }

    pub fn zoom_step(&mut self, direction: i32, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.zoom_step(direction));
    }

    /// Zooms the fitted picture by `zoom` about its centre.
    pub fn set_zoom(&mut self, zoom: f64, cx: &mut Context<Self>) {
        self.change_view(cx, |view| {
            let picture = view.video_rect();
            let x = f64::from(picture.left) + f64::from(picture.width()) / 2.0;
            let y = f64::from(picture.top) + f64::from(picture.height()) / 2.0;
            let anchor = view.zoom_anchor(x, y);
            view.zoom_and_pan(zoom, anchor, x, y);
        });
    }

    pub fn reset_zoom_and_pan(&mut self, cx: &mut Context<Self>) {
        self.change_view(cx, VideoView::reset_zoom);
    }

    /// Whether the zoom frame of the legacy model is shown.
    pub fn is_zoom_mode(&self, cx: &App) -> bool {
        self.has_video(cx) && self.stage.borrow().zoom_frame_shown()
    }

    /// `GLOBAL_VIDEO_ZOOM`: with the Aegisub 3.5 model, zooms to `video.zoomPercent` or resets an
    /// existing zoom; with the legacy model, shows or hides the zoom frame.
    pub fn toggle_zoom_mode(&mut self, cx: &mut Context<Self>) -> bool {
        if !self.has_video(cx) {
            return false;
        }
        let percent = cx
            .try_global::<SettingsHandle>()
            .map_or(DEFAULT_ZOOM_PERCENT, |settings| {
                let settings = settings.0.read(cx);
                settings.integer(ids::VIDEO_ZOOM_PERCENT, WindowId(0))
            });
        self.stage.borrow_mut().zoom_cursor = None;
        self.change_view(cx, |view| {
            view.toggle_zoom(i32::try_from(percent).unwrap_or_default());
        });
        true
    }

    /// `position`, given in the window, in device pixels from the stage's corner.
    fn on_stage(&self, position: Point2D) -> Point2D {
        let stage = self.stage.borrow();
        let scale = stage.view.device_pixel_ratio();
        let corner = stage.viewport.stage_rect;
        Point2D::new(
            (position.x - corner.x) * scale,
            (position.y - corner.y) * scale,
        )
    }

    fn pointer_on_stage(&self, position: Point<Pixels>) -> (i32, i32) {
        let at = self.on_stage(Point2D::new(f64::from(position.x), f64::from(position.y)));
        (at.x.round() as i32, at.y.round() as i32)
    }

    pub(super) fn wheel_zoom_or_pan(
        &mut self,
        action: ScrollAction,
        position: Point2D,
        control: bool,
        (notches_x, notches_y): (f64, f64),
        cx: &mut Context<Self>,
    ) -> bool {
        let at = self.on_stage(position);
        let model = self.stage.borrow().view.zoom_model();
        let handled = if model == ZoomModel::Aegisub35 {
            let view = &mut self.stage.borrow_mut().view;
            view.scroll(action, notches_x, notches_y, at.x, at.y)
        } else if control || notches_y == 0.0 {
            false
        } else {
            let steps = whole_notches(&mut self.wheel_rest, notches_y);
            let view = &mut self.stage.borrow_mut().view;
            let current = view.zoom_percent();
            let next = wheel_zoom_percent(current, steps);
            if next != current {
                view.zoom_at(next, at.x.round() as i32, at.y.round() as i32);
            }
            steps == 0 || next != current
        };
        if handled {
            cx.notify();
        }
        handled
    }

    pub(super) fn drag_picture(&mut self, dx: f64, dy: f64, cx: &mut Context<Self>) {
        self.change_view(cx, |view| {
            let scale = view.device_pixel_ratio();
            view.pan_by(dx * scale, dy * scale);
        });
    }

    pub(super) fn handle_pinch(
        &mut self,
        event: &PinchEvent,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let at = self.on_stage(Point2D::new(
            f64::from(event.position.x),
            f64::from(event.position.y),
        ));
        if event.phase == TouchPhase::Started {
            self.pinch_scale = 1.0;
            self.stage.borrow_mut().view.begin_pinch(at.x, at.y);
        } else if event.phase == TouchPhase::Moved && self.has_video(cx) {
            self.pinch_scale += f64::from(event.delta);
            let scale = self.pinch_scale;
            self.change_view(cx, |view| view.pinch(scale, at.x, at.y));
        }
    }

    pub(super) fn zoom_frame_wheel(&mut self, steps: i32, cx: &mut Context<Self>) {
        self.change_view(cx, |view| view.zoom_wheel(steps));
    }

    pub(super) fn press_zoom_frame(&mut self, event: &MouseDownEvent) {
        if event.button == MouseButton::Left && event.click_count == 1 {
            let (x, y) = self.pointer_on_stage(event.position);
            self.stage.borrow_mut().view.zoom_press(x, y);
        }
    }

    pub(super) fn move_over_zoom_frame(&mut self, event: &MouseMoveEvent, cx: &mut Context<Self>) {
        let (x, y) = self.pointer_on_stage(event.position);
        if event.pressed_button == Some(MouseButton::Left) {
            self.change_view(cx, |view| view.zoom_drag(x, y));
            return;
        }
        if self.stage.borrow_mut().point_at_zoom_frame(x, y) {
            cx.notify();
        }
    }
}
