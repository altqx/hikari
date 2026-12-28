use hikari_seams::{Point2D, Rect2D, VideoViewport};

const MIN_CONTENT_ZOOM: f64 = 0.125;
const MAX_CONTENT_ZOOM: f64 = 10.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct IntRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl IntRect {
    pub const fn new(left: i32, top: i32, right: i32, bottom: i32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }

    pub const fn width(self) -> i32 {
        self.right - self.left
    }

    pub const fn height(self) -> i32 {
        self.bottom - self.top
    }

    pub const fn contains(self, x: i32, y: i32) -> bool {
        !(y < self.top || x < self.left || y > self.bottom || x > self.right)
    }
}

// MUST KILL: EdgeRect's width and height are its right and bottom edges
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl EdgeRect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

impl PointF {
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointD {
    pub x: f64,
    pub y: f64,
}

impl PointD {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RectD {
    pub left: f64,
    pub top: f64,
    pub width: f64,
    pub height: f64,
}

impl RectD {
    pub const fn new(left: f64, top: f64, width: f64, height: f64) -> Self {
        Self {
            left,
            top,
            width,
            height,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZoomModel {
    Aegisub35 = 0,
    #[default]
    Legacy = 1,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAction {
    #[default]
    Zoom = 0,
    ZoomReversed = 1,
    Pan = 2,
    PanSwapped = 3,
    Nothing = 4,
    ResizeBox = 5,
    ResizeBoxReversed = 6,
}

impl ScrollAction {
    pub const fn from_setting(value: i64) -> Self {
        match value {
            0 => Self::Zoom,
            1 => Self::ZoomReversed,
            2 => Self::Pan,
            3 => Self::PanSwapped,
            4 => Self::Nothing,
            5 => Self::ResizeBox,
            6 => Self::ResizeBoxReversed,
            _ => Self::Nothing,
        }
    }

    pub const fn is_resize(self) -> bool {
        matches!(self, Self::ResizeBox | Self::ResizeBoxReversed)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceGeometry {
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
}

impl SourceGeometry {
    pub const fn new(width: i32, height: i32, sar_num: i32, sar_den: i32) -> Self {
        Self {
            width,
            height,
            sar_num,
            sar_den,
        }
    }

    pub const fn valid(self) -> bool {
        self.width > 0 && self.height > 0
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AspectPair {
    pub width: i32,
    pub height: i32,
}

pub fn source_aspect(source: SourceGeometry) -> AspectPair {
    let mut arwidth = if source.sar_num <= 0 || source.sar_den <= 0 {
        source.width
    } else {
        ((source.width as f32) * ((source.sar_num as f32) / (source.sar_den as f32))) as i32
    };
    let mut arheight = source.height;
    if arwidth <= 0 || arheight <= 0 {
        return AspectPair::default();
    }
    loop {
        let mut divided = false;
        for i in (2..=10).rev() {
            if arwidth % i == 0 && arheight % i == 0 {
                arwidth /= i;
                arheight /= i;
                divided = true;
                break;
            }
        }
        if !divided {
            break;
        }
    }
    AspectPair {
        width: arwidth,
        height: arheight,
    }
}

pub fn source_aspect_ratio(source: SourceGeometry) -> f32 {
    let a = source_aspect(source);
    if a.height == 0 || a.width == 0 {
        0.0
    } else {
        (a.height as f32) / (a.width as f32)
    }
}

pub fn wheel_zoom_percent(zoom_percent: f32, steps: i32) -> f32 {
    let wanted = zoom_percent + (steps as f32 / 10.0);
    let lowest = if wanted < 10.0 { wanted } else { 10.0 };
    if 1.0 > lowest { 1.0 } else { lowest }
}

fn mid(a: f32, b: f32, c: f32) -> f32 {
    let lowest = if b < c { b } else { c };
    if a > lowest { a } else { lowest }
}

/// Device-pixel video coordinate frame matching legacy `VideoView` arithmetic.
#[derive(Clone, Debug)]
pub struct VideoView {
    open: bool,
    client_width: i32,
    client_height: i32,
    panel_height: i32,
    width: i32,
    height: i32,
    aspect: f32,
    source_aspect: f32,
    script_width: i32,
    script_height: i32,
    window_rect: IntRect,
    video_rect: IntRect,
    source_rect: IntRect,
    zoom_rect: EdgeRect,
    zoom_percent: f32,
    has_zoom: bool,
    grabbed: i8,
    zoom_diff_x: i32,
    zoom_diff_y: i32,
    zoom_move: PointF,
    zoom_scale: PointF,
    dpr: f64,
    model: ZoomModel,
    content_zoom: f64,
    pan: PointD,
    zoomed: bool,
    pinch_start_zoom: f64,
    pinch_anchor: PointD,
    content_height: i32,
}

impl Default for VideoView {
    fn default() -> Self {
        Self {
            open: false,
            client_width: 0,
            client_height: 0,
            panel_height: 0,
            width: 0,
            height: 0,
            aspect: 0.0,
            source_aspect: 0.0,
            script_width: 0,
            script_height: 0,
            window_rect: IntRect::default(),
            video_rect: IntRect::default(),
            source_rect: IntRect::default(),
            zoom_rect: EdgeRect::default(),
            zoom_percent: 1.0,
            has_zoom: false,
            grabbed: -1,
            zoom_diff_x: 0,
            zoom_diff_y: 0,
            zoom_move: PointF::new(0.0, 0.0),
            zoom_scale: PointF::new(1.0, 1.0),
            dpr: 1.0,
            model: ZoomModel::Legacy,
            content_zoom: 1.0,
            pan: PointD::default(),
            zoomed: false,
            pinch_start_zoom: 1.0,
            pinch_anchor: PointD::default(),
            content_height: 0,
        }
    }
}

impl VideoView {
    pub fn open(&mut self, source: SourceGeometry) {
        self.open = true;
        self.width = source.width;
        self.height = source.height;
        if self.width % 2 != 0 {
            self.width += 1;
        }
        self.aspect = source_aspect_ratio(source);
        self.source_aspect = self.aspect;
        self.source_rect = IntRect::new(0, 0, self.width, self.height);
        self.update_rects(true);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.content_zoom = 1.0;
        self.pan = PointD::default();
        self.zoomed = false;
    }

    pub const fn has_video(&self) -> bool {
        self.open
    }

    pub const fn is_zoomed(&self) -> bool {
        match self.model {
            ZoomModel::Aegisub35 => self.zoomed,
            ZoomModel::Legacy => self.zoom_percent != 1.0,
        }
    }

    pub fn set_client(&mut self, width: i32, height: i32, panel_height: i32) {
        self.client_width = width;
        self.client_height = height;
        self.panel_height = panel_height;
        if !self.open {
            return;
        }
        let before = self.content_height;
        if !self.update_rects(true) {
            return;
        }
        let after = self.video_rect.height();
        if self.model == ZoomModel::Aegisub35
            && before > 0
            && after > 0
            && before != after
            && self.zoomed
        {
            self.content_zoom *= f64::from(before) / f64::from(after);
            self.clamp_pan();
            self.refresh_tool_transform();
        }
    }

    pub const fn client_width(&self) -> i32 {
        self.client_width
    }

    pub const fn client_height(&self) -> i32 {
        self.client_height
    }

    pub const fn panel_height(&self) -> i32 {
        self.panel_height
    }

    pub fn set_aspect_ratio(&mut self, ratio: f32) {
        if !self.open {
            return;
        }
        self.aspect = ratio;
        self.update_rects(true);
    }

    pub const fn aspect_ratio(&self) -> f32 {
        self.aspect
    }

    pub const fn own_aspect_ratio(&self) -> f32 {
        self.source_aspect
    }

    pub fn set_script(&mut self, width: i32, height: i32) {
        self.script_width = width;
        self.script_height = height;
    }

    pub const fn script_width(&self) -> i32 {
        self.script_width
    }

    pub const fn script_height(&self) -> i32 {
        self.script_height
    }

    pub fn set_zoom_model(&mut self, model: ZoomModel) {
        if model == self.model {
            return;
        }
        self.model = model;
        self.has_zoom = false;
        self.reset_zoom();
    }

    pub const fn zoom_model(&self) -> ZoomModel {
        self.model
    }

    pub const fn content_zoom(&self) -> f64 {
        self.content_zoom
    }

    pub const fn pan(&self) -> PointD {
        self.pan
    }

    fn picture_centre(&self) -> PointD {
        PointD::new(
            f64::from(self.video_rect.left) + f64::from(self.video_rect.width()) / 2.0,
            f64::from(self.video_rect.top) + f64::from(self.video_rect.height()) / 2.0,
        )
    }

    fn clamp_pan(&mut self) {
        let max_x = 0.5 * f64::from(self.video_rect.width()) * self.content_zoom
            + 0.4 * f64::from(self.window_rect.width());
        let max_y = 0.5 * f64::from(self.video_rect.height()) * self.content_zoom
            + 0.4 * f64::from(self.window_rect.height());
        self.pan = PointD::new(
            self.pan.x.clamp(-max_x, max_x),
            self.pan.y.clamp(-max_y, max_y),
        );
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        if !self.open || self.model != ZoomModel::Aegisub35 {
            return;
        }
        self.pan = PointD::new(self.pan.x + dx, self.pan.y + dy);
        self.clamp_pan();
        self.zoomed |= self.pan != PointD::default();
        self.refresh_tool_transform();
    }

    /// Shows the picture at `zoom`, `pan` device pixels away from the fitted place.
    pub fn show_at(&mut self, zoom: f64, pan: PointD) {
        self.set_zoom_model(ZoomModel::Aegisub35);
        self.content_zoom = zoom;
        self.pan = pan;
        self.zoomed = (self.content_zoom - 1.0).abs() > 1e-9 || self.pan != PointD::default();
        self.refresh_tool_transform();
    }

    pub fn zoom_anchor(&self, x: f64, y: f64) -> PointD {
        let centre = self.picture_centre();
        PointD::new(
            (x - centre.x - self.pan.x) / self.content_zoom,
            (y - centre.y - self.pan.y) / self.content_zoom,
        )
    }

    pub fn zoom_and_pan(&mut self, zoom: f64, anchor: PointD, x: f64, y: f64) {
        if !self.open || self.model != ZoomModel::Aegisub35 || !zoom.is_finite() {
            return;
        }
        self.content_zoom = zoom.clamp(MIN_CONTENT_ZOOM, MAX_CONTENT_ZOOM);
        let centre = self.picture_centre();
        self.pan = PointD::new(
            x - centre.x - anchor.x * self.content_zoom,
            y - centre.y - anchor.y * self.content_zoom,
        );
        self.clamp_pan();
        self.zoomed = (self.content_zoom - 1.0).abs() > 1e-9 || self.pan != PointD::default();
        self.refresh_tool_transform();
    }

    pub fn wheel_zoom(&mut self, notches: f64, x: f64, y: f64) {
        let anchor = self.zoom_anchor(x, y);
        self.zoom_and_pan(self.content_zoom * (1.0 + 0.125 * notches), anchor, x, y);
    }

    pub fn scroll(
        &mut self,
        action: ScrollAction,
        notches_x: f64,
        notches_y: f64,
        x: f64,
        y: f64,
    ) -> bool {
        if !self.open || self.model != ZoomModel::Aegisub35 {
            return false;
        }
        match action {
            ScrollAction::Zoom | ScrollAction::ZoomReversed => {
                let notches = if notches_y != 0.0 {
                    notches_y
                } else {
                    notches_x
                };
                self.wheel_zoom(
                    if action == ScrollAction::Zoom {
                        notches
                    } else {
                        -notches
                    },
                    x,
                    y,
                );
                true
            }
            ScrollAction::Pan => {
                self.pan_by(5.0 * self.dpr * notches_x, 5.0 * self.dpr * notches_y);
                true
            }
            ScrollAction::PanSwapped => {
                self.pan_by(5.0 * self.dpr * notches_y, 5.0 * self.dpr * notches_x);
                true
            }
            ScrollAction::Nothing | ScrollAction::ResizeBox | ScrollAction::ResizeBoxReversed => {
                false
            }
        }
    }

    pub fn begin_pinch(&mut self, x: f64, y: f64) {
        self.pinch_start_zoom = self.content_zoom;
        self.pinch_anchor = self.zoom_anchor(x, y);
    }

    pub fn pinch(&mut self, factor: f64, x: f64, y: f64) {
        self.zoom_and_pan(self.pinch_start_zoom * factor, self.pinch_anchor, x, y);
    }

    pub fn frame_rect(&self) -> RectD {
        let width = f64::from(self.video_rect.width());
        let height = f64::from(self.video_rect.height());
        if self.model == ZoomModel::Legacy {
            return RectD::new(
                f64::from(self.video_rect.left),
                f64::from(self.video_rect.top),
                width,
                height,
            );
        }
        let centre = self.picture_centre();
        RectD::new(
            centre.x + self.pan.x - width * self.content_zoom / 2.0,
            centre.y + self.pan.y - height * self.content_zoom / 2.0,
            width * self.content_zoom,
            height * self.content_zoom,
        )
    }

    fn update_rects(&mut self, change_zoom: bool) -> bool {
        let rt_width = self.client_width;
        let rt_height = self.client_height - self.panel_height;
        if rt_height == 0 || rt_width == 0 {
            return false;
        }
        self.window_rect = IntRect::new(0, 0, rt_width, rt_height);
        if self.aspect == 0.0 {
            self.video_rect = self.window_rect;
        } else {
            let arwidth = ((rt_height as f32) / self.aspect) as i32;
            let arheight = ((rt_width as f32) * self.aspect) as i32;
            if arwidth > rt_width {
                let onebar = (rt_height - arheight) / 2;
                self.video_rect = IntRect::new(0, onebar, rt_width, arheight + onebar);
            } else if arheight > rt_height {
                let onebar = (rt_width - arwidth) / 2;
                self.video_rect = IntRect::new(onebar, 0, arwidth + onebar, rt_height);
            } else {
                self.video_rect = self.window_rect;
            }
        }
        self.content_height = self.video_rect.height();
        if change_zoom {
            // MUST KILL: scales by the rect's right and bottom edges, not its size
            let video_to_screen_x = (self.video_rect.right as f32) / (self.width as f32);
            let video_to_screen_y = (self.video_rect.bottom as f32) / (self.height as f32);
            self.zoom_rect.x =
                (self.source_rect.left as f32 * video_to_screen_x) + self.video_rect.left as f32;
            self.zoom_rect.y =
                (self.source_rect.top as f32 * video_to_screen_y) + self.video_rect.top as f32;
            self.zoom_rect.height = self.source_rect.bottom as f32 * video_to_screen_y;
            self.zoom_rect.width = self.source_rect.right as f32 * video_to_screen_x;
            self.refresh_tool_transform();
        }
        true
    }

    fn source_from_zoom_rect(&mut self, screen_width: f32, screen_height: f32) {
        let video_to_screen_xx = screen_width / (self.width as f32);
        let video_to_screen_yy = screen_height / (self.height as f32);
        self.source_rect.left =
            ((self.zoom_rect.x - self.video_rect.left as f32) / video_to_screen_xx) as i32;
        self.source_rect.top =
            ((self.zoom_rect.y - self.video_rect.top as f32) / video_to_screen_yy) as i32;
        self.source_rect.right =
            ((self.zoom_rect.width - self.video_rect.left as f32) / video_to_screen_xx) as i32;
        self.source_rect.bottom =
            ((self.zoom_rect.height - self.video_rect.top as f32) / video_to_screen_yy) as i32;
    }

    pub fn zoom_at(&mut self, percent: f32, mouse_x: i32, mouse_y: i32) {
        if !self.open {
            return;
        }
        self.zoom_percent = percent;
        let x = (self.video_rect.right - self.video_rect.left) as f32;
        let y = (self.video_rect.bottom - self.video_rect.top) as f32;
        let xpar = x / percent;
        let ypar = y / percent;
        let mut left = (self.video_rect.left + mouse_x) as f32 - (xpar / 2.0);
        let mut top = (self.video_rect.top + mouse_y) as f32 - (ypar / 2.0);
        if left + xpar > x {
            left = self.video_rect.left as f32 + (x - xpar);
        } else if left < self.video_rect.left as f32 {
            left = self.video_rect.left as f32;
        }
        if top + ypar > y {
            top = self.video_rect.top as f32 + (y - ypar);
        } else if top < self.video_rect.top as f32 {
            top = self.video_rect.top as f32;
        }
        self.zoom_rect = EdgeRect::new(left, top, xpar + left, ypar + top);
        self.source_from_zoom_rect(x, y);
        self.zoom_percent = x / (self.zoom_rect.width - self.zoom_rect.x);
        self.refresh_tool_transform();
    }

    pub fn toggle_zoom(&mut self, zoom_percent_option: i32) {
        if !self.open {
            return;
        }
        if self.model == ZoomModel::Aegisub35 {
            if self.zoomed || self.content_zoom != 1.0 || self.pan != PointD::default() {
                self.reset_zoom();
                return;
            }
            let percent = f64::from(zoom_percent_option) / 100.0;
            self.content_zoom = if !(1.0..=11.0).contains(&percent) {
                2.0
            } else {
                percent.min(MAX_CONTENT_ZOOM)
            };
            self.zoomed = (self.content_zoom - 1.0).abs() > 1e-9;
            self.refresh_tool_transform();
            return;
        }
        self.has_zoom = !self.has_zoom;
        if (self.zoom_percent == 1.0 && self.has_zoom) || self.zoom_rect.width < 1.0 {
            let mut npercent = zoom_percent_option as f32 / 100.0;
            if !(1.0..=11.0).contains(&npercent) {
                npercent = 2.0;
            }
            let x = (self.video_rect.right - self.video_rect.left) as f32;
            let y = (self.video_rect.bottom - self.video_rect.top) as f32;
            let xpar = x / npercent;
            let ypar = y / npercent;
            let left = self.video_rect.left as f32 + ((x - xpar) / 2.0);
            let top = self.video_rect.top as f32 + ((y - ypar) / 2.0);
            self.zoom_rect = EdgeRect::new(left, top, xpar + left, ypar + top);
            self.source_from_zoom_rect(x, y);
            self.zoom_percent = x / (self.zoom_rect.width - self.zoom_rect.x);
            self.refresh_tool_transform();
        }
    }

    pub fn reset_zoom(&mut self) {
        if !self.open {
            return;
        }
        self.zoom_rect = EdgeRect::new(
            self.video_rect.left as f32,
            self.video_rect.top as f32,
            self.video_rect.right as f32,
            self.video_rect.bottom as f32,
        );
        let size_x = (self.video_rect.right - self.video_rect.left) as f32;
        self.source_rect = IntRect::new(0, 0, self.width, self.height);
        self.zoom_percent = size_x / (self.zoom_rect.width - self.zoom_rect.x);
        self.content_zoom = 1.0;
        self.pan = PointD::default();
        self.zoomed = false;
        self.refresh_tool_transform();
    }

    fn zoom_crop_about_its_centre(&mut self, crop: f32) {
        if crop <= 1.0 {
            self.reset_zoom();
            return;
        }
        let centre_x =
            (self.zoom_rect.x + self.zoom_rect.width) / 2.0 - self.video_rect.left as f32;
        let centre_y =
            (self.zoom_rect.y + self.zoom_rect.height) / 2.0 - self.video_rect.top as f32;
        self.zoom_at(crop, centre_x as i32, centre_y as i32);
    }

    fn zoom_content_about_the_window_centre(&mut self, zoom: f64) {
        let x = f64::from(self.window_rect.left) + f64::from(self.window_rect.width()) / 2.0;
        let y = f64::from(self.window_rect.top) + f64::from(self.window_rect.height()) / 2.0;
        let anchor = self.zoom_anchor(x, y);
        self.zoom_and_pan(zoom, anchor, x, y);
    }

    pub fn zoom_to_percent(&mut self, percent: f64) {
        if !self.open || self.video_rect.width() <= 0 || !percent.is_finite() {
            return;
        }
        if self.model == ZoomModel::Legacy {
            self.zoom_crop_about_its_centre((percent / 100.0) as f32);
            return;
        }
        self.zoom_content_about_the_window_centre(
            percent / 100.0 * f64::from(self.width)
                / self.to_logical(f64::from(self.video_rect.width())),
        );
    }

    pub fn zoom_to_device_pixels(&mut self) {
        if !self.open || self.video_rect.width() <= 0 {
            return;
        }
        let zoom = f64::from(self.width) / f64::from(self.video_rect.width());
        if self.model == ZoomModel::Legacy {
            self.zoom_crop_about_its_centre(zoom as f32);
        } else {
            self.zoom_content_about_the_window_centre(zoom);
        }
    }

    pub fn zoom_step(&mut self, direction: i32) {
        if !self.open || direction == 0 {
            return;
        }
        if self.model == ZoomModel::Legacy {
            let next = wheel_zoom_percent(self.zoom_percent, if direction > 0 { 1 } else { -1 });
            self.zoom_crop_about_its_centre(next);
        } else {
            let factor = if direction > 0 { 1.125 } else { 0.875 };
            self.zoom_content_about_the_window_centre(self.content_zoom * factor);
        }
    }

    pub fn readout_percent(&self) -> i32 {
        let percent = if self.model == ZoomModel::Legacy {
            f64::from(self.zoom_percent) * 100.0
        } else {
            self.display_scale() * 100.0
        };
        percent.round() as i32
    }

    pub fn zoom_press(&mut self, x: i32, y: i32) {
        self.grabbed = -1;
        let grab = 5.0 * self.dpr;
        if (f64::from(x) - f64::from(self.zoom_rect.x)).abs() < grab {
            self.zoom_diff_x = (self.zoom_rect.x - x as f32) as i32;
            self.grabbed = 0;
        } else if (f64::from(y) - f64::from(self.zoom_rect.y)).abs() < grab {
            self.zoom_diff_y = (self.zoom_rect.y - y as f32) as i32;
            self.grabbed = 1;
        } else if (f64::from(x) - f64::from(self.zoom_rect.width)).abs() < grab {
            self.zoom_diff_x = (self.zoom_rect.width - x as f32) as i32;
            self.grabbed = 2;
        } else if (f64::from(y) - f64::from(self.zoom_rect.height)).abs() < grab {
            self.zoom_diff_y = (self.zoom_rect.height - y as f32) as i32;
            self.grabbed = 3;
        } else {
            self.zoom_diff_x = (x as f32 - self.zoom_rect.x) as i32;
            self.zoom_diff_y = (y as f32 - self.zoom_rect.y) as i32;
        }
    }

    pub fn zoom_drag(&mut self, x: i32, y: i32) {
        if !self.open {
            return;
        }
        let sx = self.video_rect.right;
        let sy = self.video_rect.bottom;
        let s1x = self.video_rect.right - self.video_rect.left;
        let s1y = self.video_rect.bottom - self.video_rect.top;
        let ar = (s1x as f32) / (s1y as f32);
        let before = self.zoom_rect;
        let minx = self.video_rect.left;
        let miny = self.video_rect.top;
        if self.grabbed < 0 {
            let oldzx = self.zoom_rect.x;
            let oldzy = self.zoom_rect.y;
            if (self.zoom_rect.x >= minx as f32 && self.zoom_rect.width < sx as f32)
                || (self.zoom_rect.width == sx as f32
                    && self.zoom_rect.x > (x - self.zoom_diff_x) as f32)
            {
                let zoomwidth = self.zoom_rect.width - self.zoom_rect.x;
                self.zoom_rect.x = (x - self.zoom_diff_x) as f32;
                self.zoom_rect.x = mid(minx as f32, self.zoom_rect.x, sx as f32 - zoomwidth);
                self.zoom_rect.width += self.zoom_rect.x - oldzx;
            }
            if (self.zoom_rect.y >= miny as f32 && self.zoom_rect.height < sy as f32)
                || (self.zoom_rect.height == sy as f32
                    && self.zoom_rect.y > (y - self.zoom_diff_y) as f32)
            {
                let zoomheight = self.zoom_rect.height - self.zoom_rect.y;
                self.zoom_rect.y = (y - self.zoom_diff_y) as f32;
                self.zoom_rect.y = mid(miny as f32, self.zoom_rect.y, sy as f32 - zoomheight);
                self.zoom_rect.height += self.zoom_rect.y - oldzy;
            }
            if self.zoom_rect.x != oldzx || self.zoom_rect.y != oldzy {
                self.zoom();
            }
            return;
        }
        if self.grabbed < 2 {
            if self.grabbed == 0 {
                let oldzx = self.zoom_rect.x;
                self.zoom_rect.x = (x - self.zoom_diff_x) as f32;
                self.zoom_rect.y += (self.zoom_rect.x - oldzx) / ar;
                self.zoom_rect.width -= self.zoom_rect.x - oldzx;
                self.zoom_rect.height -= (self.zoom_rect.x - oldzx) / ar;
            } else {
                let oldzy = self.zoom_rect.y;
                self.zoom_rect.y = (y - self.zoom_diff_y) as f32;
                self.zoom_rect.x += (self.zoom_rect.y - oldzy) * ar;
                self.zoom_rect.height -= self.zoom_rect.y - oldzy;
                self.zoom_rect.width -= (self.zoom_rect.y - oldzy) * ar;
            }
        } else if self.grabbed == 2 {
            let oldzw = self.zoom_rect.width;
            self.zoom_rect.width = (x - self.zoom_diff_x) as f32;
            self.zoom_rect.height += (self.zoom_rect.width - oldzw) / ar;
        } else {
            let oldzh = self.zoom_rect.height;
            self.zoom_rect.height = (y - self.zoom_diff_y) as f32;
            self.zoom_rect.width += (self.zoom_rect.height - oldzh) * ar;
        }
        self.clamp_zoom_rect(before);
    }

    pub fn zoom_wheel(&mut self, steps: i32) {
        if !self.open || steps == 0 {
            return;
        }
        let s1x = self.video_rect.right - self.video_rect.left;
        let s1y = self.video_rect.bottom - self.video_rect.top;
        let ar = (s1x as f32) / (s1y as f32);
        let before = self.zoom_rect;
        let step = (5 * steps) as f32;
        self.zoom_rect.x -= step;
        self.zoom_rect.y -= step / ar;
        self.zoom_rect.width += step;
        self.zoom_rect.height += step / ar;
        self.clamp_zoom_rect(before);
    }

    fn clamp_zoom_rect(&mut self, before: EdgeRect) {
        let sx = self.video_rect.right as f32;
        let sy = self.video_rect.bottom as f32;
        let minx = self.video_rect.left as f32;
        let miny = self.video_rect.top as f32;
        if self.zoom_rect.width > sx {
            self.zoom_rect.x -= self.zoom_rect.width - sx;
            self.zoom_rect.width = sx;
        }
        if self.zoom_rect.height > sy {
            self.zoom_rect.y -= self.zoom_rect.height - sy;
            self.zoom_rect.height = sy;
        }
        if self.zoom_rect.x < minx {
            self.zoom_rect.width -= self.zoom_rect.x - minx;
            self.zoom_rect.x = minx;
        }
        if self.zoom_rect.y < miny {
            self.zoom_rect.height -= self.zoom_rect.y - miny;
            self.zoom_rect.y = miny;
        }
        self.zoom_rect.width = if self.zoom_rect.width < sx {
            self.zoom_rect.width
        } else {
            sx
        };
        self.zoom_rect.height = if self.zoom_rect.height < sy {
            self.zoom_rect.height
        } else {
            sy
        };
        self.zoom_rect.x = mid(minx, self.zoom_rect.x, sx);
        self.zoom_rect.y = mid(miny, self.zoom_rect.y, sy);
        if self.zoom_rect.width - self.zoom_rect.x < 100.0
            || self.zoom_rect.height - self.zoom_rect.y < 56.0
        {
            self.zoom_rect = before;
        }
        self.zoom();
    }

    fn zoom(&mut self) {
        let s1x = self.video_rect.right - self.video_rect.left;
        let s1y = self.video_rect.bottom - self.video_rect.top;
        self.has_zoom = true;
        self.source_from_zoom_rect(s1x as f32, s1y as f32);
        self.zoom_percent = (s1x as f32) / (self.zoom_rect.width - self.zoom_rect.x);
        self.refresh_tool_transform();
    }

    pub fn refresh_tool_transform(&mut self) {
        if !self.open || self.width == 0 || self.height == 0 {
            return;
        }
        if self.model == ZoomModel::Aegisub35 {
            let centre = self.picture_centre();
            let zoom = self.content_zoom as f32;
            self.zoom_scale = PointF::new(zoom, zoom);
            self.zoom_move = PointF::new(
                (f64::from(self.video_rect.width()) / 2.0
                    - (centre.x + self.pan.x) / self.content_zoom) as f32,
                (f64::from(self.video_rect.height()) / 2.0
                    - (centre.y + self.pan.y) / self.content_zoom) as f32,
            );
            return;
        }
        let video_to_screen_x =
            (self.video_rect.right - self.video_rect.left) as f32 / (self.width as f32);
        let video_to_screen_y =
            (self.video_rect.bottom - self.video_rect.top) as f32 / (self.height as f32);
        let zoom_x = self.source_rect.left as f32 * video_to_screen_x;
        let zoom_y = self.source_rect.top as f32 * video_to_screen_y;
        self.zoom_scale = PointF::new(
            (self.width as f32) / ((self.source_rect.right - self.source_rect.left) as f32),
            (self.height as f32) / ((self.source_rect.bottom - self.source_rect.top) as f32),
        );
        self.zoom_move = PointF::new(
            zoom_x - (self.video_rect.left as f32 / self.zoom_scale.x),
            zoom_y - (self.video_rect.top as f32 / self.zoom_scale.y),
        );
    }

    pub const fn zoom_mode(&self) -> bool {
        self.has_zoom
    }

    pub const fn frame_width(&self) -> i32 {
        self.width
    }

    pub const fn frame_height(&self) -> i32 {
        self.height
    }

    pub const fn window_rect(&self) -> IntRect {
        self.window_rect
    }

    pub const fn video_rect(&self) -> IntRect {
        self.video_rect
    }

    pub const fn on_picture(&self, x: i32, y: i32) -> bool {
        self.open
            && x >= self.video_rect.left
            && x < self.video_rect.right
            && y >= self.video_rect.top
            && y < self.video_rect.bottom
    }

    pub const fn source_rect(&self) -> IntRect {
        self.source_rect
    }

    pub const fn zoom_rect(&self) -> EdgeRect {
        self.zoom_rect
    }

    pub fn zoom_percent(&self) -> f32 {
        if self.model == ZoomModel::Aegisub35 {
            self.content_zoom as f32
        } else {
            self.zoom_percent
        }
    }

    pub fn display_scale(&self) -> f64 {
        if self.model == ZoomModel::Aegisub35 {
            if self.open && self.width > 0 {
                self.to_logical(f64::from(self.video_rect.width()) * self.content_zoom)
                    / f64::from(self.width)
            } else {
                1.0
            }
        } else {
            let shown = self.source_rect.right - self.source_rect.left;
            if !self.open || shown <= 0 {
                1.0
            } else {
                self.to_logical(f64::from(self.video_rect.right - self.video_rect.left))
                    / f64::from(shown)
            }
        }
    }

    #[inline]
    pub fn coeff_wh(&self) -> (f32, f32) {
        let video_width = self.video_rect.right - self.video_rect.left;
        let video_height = self.video_rect.bottom - self.video_rect.top;
        if video_width <= 0
            || video_height <= 0
            || self.script_width <= 0
            || self.script_height <= 0
        {
            (1.0, 1.0)
        } else {
            (
                if self.script_width == video_width {
                    1.0
                } else {
                    (self.script_width as f32) / (video_width as f32)
                },
                if self.script_height == video_height {
                    1.0
                } else {
                    (self.script_height as f32) / (video_height as f32)
                },
            )
        }
    }

    #[inline]
    pub fn coeff_w(&self) -> f32 {
        self.coeff_wh().0
    }

    #[inline]
    pub fn coeff_h(&self) -> f32 {
        self.coeff_wh().1
    }

    pub const fn zoom_move(&self) -> PointF {
        self.zoom_move
    }

    pub const fn zoom_scale(&self) -> PointF {
        self.zoom_scale
    }

    pub fn script_to_view(&self, script: PointF) -> PointF {
        PointF::new(
            ((script.x / self.coeff_w()) - self.zoom_move.x) * self.zoom_scale.x,
            ((script.y / self.coeff_h()) - self.zoom_move.y) * self.zoom_scale.y,
        )
    }

    pub fn view_to_script(&self, view: PointF) -> PointF {
        PointF::new(
            ((view.x / self.zoom_scale.x) + self.zoom_move.x) * self.coeff_w(),
            ((view.y / self.zoom_scale.y) + self.zoom_move.y) * self.coeff_h(),
        )
    }

    /// This view with every script point `by` script pixels further.
    pub fn moved_by(&self, by: PointF) -> Self {
        let mut view = self.clone();
        if by != PointF::default() {
            view.zoom_move.x -= by.x / self.coeff_w();
            view.zoom_move.y -= by.y / self.coeff_h();
        }
        view
    }

    pub fn set_device_pixel_ratio(&mut self, ratio: f64) {
        self.dpr = if ratio > 0.0 { ratio } else { 1.0 };
    }

    pub const fn device_pixel_ratio(&self) -> f64 {
        self.dpr
    }

    pub fn to_device(&self, logical: f64) -> i32 {
        (logical * self.dpr).round() as i32
    }

    pub fn to_logical(&self, device: f64) -> f64 {
        device / self.dpr
    }

    /// Exports the current view state as a [`VideoViewport`] in logical panel coordinates.
    pub fn to_viewport(&self, frame: Option<i64>, pts_ms: i64, generation: u64) -> VideoViewport {
        let frame_rect = self.frame_rect();
        VideoViewport {
            script_width: f64::from(self.script_width.max(1)),
            script_height: f64::from(self.script_height.max(1)),
            video_width: self.width,
            video_height: self.height,
            sar_num: 1,
            sar_den: 1,
            stage_rect: Rect2D::new(
                self.to_logical(f64::from(self.window_rect.left)),
                self.to_logical(f64::from(self.window_rect.top)),
                self.to_logical(f64::from(self.window_rect.width())),
                self.to_logical(f64::from(self.window_rect.height())),
            ),
            image_rect: Rect2D::new(
                self.to_logical(frame_rect.left),
                self.to_logical(frame_rect.top),
                self.to_logical(frame_rect.width),
                self.to_logical(frame_rect.height),
            ),
            zoom: f64::from(self.zoom_percent()),
            pan: Point2D::new(self.to_logical(self.pan.x), self.to_logical(self.pan.y)),
            scale_factor: self.dpr as f32,
            frame,
            pts_ms,
            generation,
        }
    }
}
