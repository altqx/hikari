/// Two-dimensional point in logical pixels, video pixels, or ASS script coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Point2D {
    pub x: f64,
    pub y: f64,
}

impl Point2D {
    pub const fn new(x: f64, y: f64) -> Self {
        Self { x, y }
    }
}

/// Axis-aligned rectangle in logical panel coordinates.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Rect2D {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl Rect2D {
    pub const fn new(x: f64, y: f64, width: f64, height: f64) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub fn is_valid(self) -> bool {
        self.x.is_finite()
            && self.y.is_finite()
            && self.width.is_finite()
            && self.height.is_finite()
            && self.width > 0.0
            && self.height > 0.0
    }

    pub fn contains(self, p: Point2D) -> bool {
        p.x >= self.x && p.x <= self.x + self.width && p.y >= self.y && p.y <= self.y + self.height
    }
}

/// Coordinate frame shared between the video panel (B3) and visual-tool overlays (B4).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VideoViewport {
    pub script_width: f64,
    pub script_height: f64,
    pub video_width: i32,
    pub video_height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
    pub stage_rect: Rect2D,
    pub image_rect: Rect2D,
    pub zoom: f64,
    pub pan: Point2D,
    pub scale_factor: f32,
    pub frame: Option<i64>,
    pub pts_ms: i64,
    pub generation: u64,
}

impl Default for VideoViewport {
    fn default() -> Self {
        Self {
            script_width: 1280.0,
            script_height: 720.0,
            video_width: 0,
            video_height: 0,
            sar_num: 1,
            sar_den: 1,
            stage_rect: Rect2D::default(),
            image_rect: Rect2D::default(),
            zoom: 1.0,
            pan: Point2D::default(),
            scale_factor: 1.0,
            frame: None,
            pts_ms: 0,
            generation: 1,
        }
    }
}

impl VideoViewport {
    pub fn is_valid(&self) -> bool {
        self.video_width > 0
            && self.video_height > 0
            && self.script_width.is_finite()
            && self.script_height.is_finite()
            && self.script_width > 0.0
            && self.script_height > 0.0
            && self.image_rect.is_valid()
            && self.scale_factor.is_finite()
            && self.scale_factor > 0.0
    }

    pub fn pixel_aspect_ratio(&self) -> f64 {
        if self.sar_num > 0 && self.sar_den > 0 {
            f64::from(self.sar_num) / f64::from(self.sar_den)
        } else {
            1.0
        }
    }

    /// Scale from script X units to logical view pixels.
    #[inline]
    pub fn coeff_w(&self) -> f64 {
        if self.is_valid() {
            self.image_rect.width / self.script_width
        } else {
            0.0
        }
    }

    /// Scale from script Y units to logical view pixels.
    #[inline]
    pub fn coeff_h(&self) -> f64 {
        if self.is_valid() {
            self.image_rect.height / self.script_height
        } else {
            0.0
        }
    }

    #[inline]
    pub fn zoom_percent(&self) -> f64 {
        self.zoom * 100.0
    }

    #[inline]
    pub fn display_scale(&self) -> f64 {
        if self.video_width > 0 && self.image_rect.is_valid() {
            self.image_rect.width / f64::from(self.video_width)
        } else {
            0.0
        }
    }

    #[inline]
    pub fn contains_video(&self, p: Point2D) -> bool {
        self.image_rect.is_valid() && self.image_rect.contains(p)
    }

    #[inline]
    pub fn script_to_video(&self, p: Point2D) -> Option<Point2D> {
        if !self.is_valid() {
            return None;
        }
        Some(Point2D::new(
            p.x * f64::from(self.video_width) / self.script_width,
            p.y * f64::from(self.video_height) / self.script_height,
        ))
    }

    #[inline]
    pub fn video_to_script(&self, p: Point2D) -> Option<Point2D> {
        if !self.is_valid() {
            return None;
        }
        Some(Point2D::new(
            p.x * self.script_width / f64::from(self.video_width),
            p.y * self.script_height / f64::from(self.video_height),
        ))
    }

    #[inline]
    pub fn video_to_screen(&self, p: Point2D) -> Option<Point2D> {
        if !self.is_valid() {
            return None;
        }
        let sx = self.image_rect.x + p.x * self.image_rect.width / f64::from(self.video_width);
        let sy = self.image_rect.y + p.y * self.image_rect.height / f64::from(self.video_height);
        Some(Point2D::new(sx, sy))
    }

    #[inline]
    pub fn screen_to_video(&self, p: Point2D) -> Option<Point2D> {
        if !self.is_valid() {
            return None;
        }
        let vx = (p.x - self.image_rect.x) * f64::from(self.video_width) / self.image_rect.width;
        let vy = (p.y - self.image_rect.y) * f64::from(self.video_height) / self.image_rect.height;
        Some(Point2D::new(vx, vy))
    }

    #[inline]
    pub fn script_to_screen(&self, p: Point2D) -> Option<Point2D> {
        if !self.is_valid() {
            return None;
        }
        let sx = self.image_rect.x + p.x * self.image_rect.width / self.script_width;
        let sy = self.image_rect.y + p.y * self.image_rect.height / self.script_height;
        Some(Point2D::new(sx, sy))
    }

    #[inline]
    pub fn screen_to_script(&self, p: Point2D) -> Option<Point2D> {
        if !self.is_valid() {
            return None;
        }
        let sx = (p.x - self.image_rect.x) * self.script_width / self.image_rect.width;
        let sy = (p.y - self.image_rect.y) * self.script_height / self.image_rect.height;
        Some(Point2D::new(sx, sy))
    }

    #[inline]
    pub fn script_to_view(&self, p: Point2D) -> Option<Point2D> {
        self.script_to_screen(p)
    }

    #[inline]
    pub fn view_to_script(&self, p: Point2D) -> Option<Point2D> {
        self.screen_to_script(p)
    }

    #[inline]
    pub fn script_to_stage(&self, p: Point2D) -> Option<Point2D> {
        let s = self.script_to_screen(p)?;
        Some(Point2D::new(
            s.x - self.stage_rect.x,
            s.y - self.stage_rect.y,
        ))
    }

    #[inline]
    pub fn stage_to_script(&self, p: Point2D) -> Option<Point2D> {
        self.screen_to_script(Point2D::new(
            p.x + self.stage_rect.x,
            p.y + self.stage_rect.y,
        ))
    }

    #[inline]
    pub fn screen_to_device(&self, p: Point2D) -> Point2D {
        let dpr = f64::from(self.scale_factor.max(f32::EPSILON));
        Point2D::new(p.x * dpr, p.y * dpr)
    }

    #[inline]
    pub fn device_to_screen(&self, p: Point2D) -> Point2D {
        let dpr = f64::from(self.scale_factor.max(f32::EPSILON));
        Point2D::new(p.x / dpr, p.y / dpr)
    }
}
