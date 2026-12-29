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

    #[inline]
    pub fn contains_video(&self, p: Point2D) -> bool {
        self.image_rect.is_valid() && self.image_rect.contains(p)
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
}
