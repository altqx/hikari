use crate::frame::IndexedFrame;
use crate::overlay::OverlayFrame;
use hikari_seams::{Point2D, Rect2D, VideoViewport};
use hikari_video_panel_fit::{Bounds, Size, SnapAxis, snap_size, wheel_step_size};

pub fn video_volume_key_step(volume: i32, up: bool) -> Option<i32> {
    let pos = volume + if up { 2 } else { -2 };
    let ok = if up { pos < 1 } else { pos > -91 };
    ok.then_some(pos)
}

pub fn video_volume_wheel_step(volume: i32, steps: i32) -> Option<i32> {
    let mut pos = volume + steps * 3;
    if pos + 3 > 0 {
        pos = 0;
    }
    if pos - 3 < -86 {
        pos = -86;
    }
    (-86..=0).contains(&pos).then_some(pos)
}

pub fn video_volume_gain(volume: i32) -> f64 {
    let db = -f64::from(volume * volume) / 100.0;
    10.0_f64.powf(db / 20.0)
}

pub fn aspect_slider_value(aspect_ratio: f32) -> i32 {
    (aspect_ratio * 700_000.0) as i32
}

pub fn aspect_from_slider(value: i32) -> f32 {
    value as f32 / 700_000.0
}

pub fn aspect_label_number(aspect_ratio: f32) -> String {
    format!("{:5.3}", 1.0_f32 / aspect_ratio)
}

pub fn wheel_zoom_percent(zoom_percent: f32, steps: i32) -> f32 {
    let wanted = zoom_percent + (steps as f32 / 10.0);
    let lowest = wanted.min(10.0);
    lowest.max(1.0)
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SnapshotImage {
    pub width: u32,
    pub height: u32,
    pub rgb: Vec<u8>,
}

pub fn snapshot_image(frame: &IndexedFrame, overlay: Option<&OverlayFrame>) -> SnapshotImage {
    let w = frame.width as usize;
    let h = frame.height as usize;
    let mut rgb = Vec::with_capacity(w * h * 3);
    let blend = overlay
        .filter(|o| !o.empty && o.width == frame.width as i32 && o.height == frame.height as i32);
    for y in 0..h {
        let src = &frame.bgra[y * frame.stride..];
        let over = blend.map(|o| &o.pixels.as_slice()[y * o.stride..]);
        for x in 0..w {
            let mut b = i32::from(src[x * 4]);
            let mut g = i32::from(src[x * 4 + 1]);
            let mut r = i32::from(src[x * 4 + 2]);
            if let Some(ov) = over {
                let q = &ov[x * 4..x * 4 + 4];
                let inv = 255 - i32::from(q[3]);
                b = i32::from(q[0]) + (b * inv + 127) / 255;
                g = i32::from(q[1]) + (g * inv + 127) / 255;
                r = i32::from(q[2]) + (r * inv + 127) / 255;
            }
            rgb.push(r.min(255) as u8);
            rgb.push(g.min(255) as u8);
            rgb.push(b.min(255) as u8);
        }
    }
    SnapshotImage {
        width: frame.width,
        height: frame.height,
        rgb,
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct SubtitlesImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

pub fn subtitles_image(overlay: &OverlayFrame) -> SubtitlesImage {
    let w = overlay.width.max(0) as usize;
    let h = overlay.height.max(0) as usize;
    let mut rgba = vec![0u8; w * h * 4];
    if overlay.empty {
        return SubtitlesImage {
            width: w as u32,
            height: h as u32,
            rgba,
        };
    }
    let src_all = overlay.pixels.as_slice();
    for y in 0..h {
        let src = &src_all[y * overlay.stride..];
        let dst = &mut rgba[y * w * 4..(y + 1) * w * 4];
        for x in 0..w {
            let q = &src[x * 4..x * 4 + 4];
            let alpha = i32::from(q[3]);
            if alpha == 0 {
                continue;
            }
            let straight = |c: u8| ((i32::from(c) * 255 + alpha / 2) / alpha).min(255) as u8;
            dst[x * 4] = straight(q[2]);
            dst[x * 4 + 1] = straight(q[1]);
            dst[x * 4 + 2] = straight(q[0]);
            dst[x * 4 + 3] = q[3];
        }
    }
    SubtitlesImage {
        width: w as u32,
        height: h as u32,
        rgba,
    }
}

fn file_name(path: &str) -> &str {
    path.rfind(['/', '\\']).map_or(path, |i| &path[i + 1..])
}

fn without_extension(path: &str) -> &str {
    match file_name(path).rsplit_once('.') {
        Some((stem, extension)) if !stem.is_empty() => &path[..path.len() - extension.len() - 1],
        _ => path,
    }
}

fn snapshot_number_of(name: &str, stem: &str) -> i32 {
    if name.len() <= stem.len() + 1
        || !name.starts_with(stem)
        || name.as_bytes()[stem.len()] != b'_'
    {
        return 0;
    }
    let rest = &name[stem.len() + 1..];
    let end = rest
        .bytes()
        .position(|b| !b.is_ascii_digit())
        .unwrap_or(rest.len());
    if end == 0 || end >= rest.len() || rest.as_bytes()[end] != b'_' {
        return 0;
    }
    rest[..end].parse::<i32>().unwrap_or(0)
}

pub fn next_snapshot_number(video_path: &str, paths: &[String]) -> i32 {
    let stem = without_extension(file_name(video_path));
    let mut nums: Vec<i32> = paths
        .iter()
        .filter_map(|p| {
            let n = snapshot_number_of(file_name(p), stem);
            (n > 0).then_some(n)
        })
        .collect();
    nums.sort_unstable();
    let mut num = 1;
    for n in nums {
        if num == n {
            num += 1;
        } else if num < n {
            break;
        }
    }
    num
}

pub fn snapshot_path(video_path: &str, number: i32, ms: i32) -> String {
    let sec = ms / 1000;
    let min = ms / 60_000;
    let hours = ms / 3_600_000;
    let base = without_extension(video_path);
    format!(
        "{base}_{number}_{hours:02};{:02};{:02},{:03}.png",
        min % 60,
        sec % 60,
        ms % 1000
    )
}

pub fn snapshot_pattern(video_path: &str) -> String {
    format!("{}_*_*.png", without_extension(file_name(video_path)))
}

pub fn next_snapshot_path(
    video_path: &str,
    paths: &[String],
    ms: i32,
    exists: impl Fn(&str) -> bool,
) -> String {
    let mut number = next_snapshot_number(video_path, paths);
    loop {
        let candidate = snapshot_path(video_path, number, ms);
        if !exists(&candidate) {
            return candidate;
        }
        number += 1;
    }
}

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
        x >= self.left && x <= self.right && y >= self.top && y <= self.bottom
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct EdgeRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PointF {
    pub x: f32,
    pub y: f32,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ZoomModel {
    #[default]
    Aegisub35 = 0,
    Legacy = 1,
}

/// Wheel scroll actions on the video stage; resize actions append at the end for settings compat (#1672).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ScrollAction {
    #[default]
    Zoom = 0,
    ZoomReversed = 1,
    Pan = 2,
    PanSwapped = 3,
    Nothing = 4,
    ResizePanel = 5,
    ResizePanelReverse = 6,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScrollOutcome {
    Ignored,
    ViewportUpdated,
    ResizePanel { target_stage: Size },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SourceGeometry {
    pub width: i32,
    pub height: i32,
    pub sar_num: i32,
    pub sar_den: i32,
}

impl SourceGeometry {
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
    let mut ar_w = if source.sar_num > 0 && source.sar_den > 0 {
        ((i64::from(source.width) * i64::from(source.sar_num)) / i64::from(source.sar_den)) as i32
    } else {
        source.width
    };
    let mut ar_h = source.height;
    if ar_w <= 0 || ar_h <= 0 {
        return AspectPair::default();
    }
    loop {
        let mut divided = false;
        for d in (2..=10).rev() {
            if ar_w % d == 0 && ar_h % d == 0 {
                ar_w /= d;
                ar_h /= d;
                divided = true;
                break;
            }
        }
        if !divided {
            break;
        }
    }
    AspectPair {
        width: ar_w,
        height: ar_h,
    }
}

pub fn source_aspect_ratio(source: SourceGeometry) -> f32 {
    let a = source_aspect(source);
    if a.width == 0 || a.height == 0 {
        0.0
    } else {
        a.height as f32 / a.width as f32
    }
}

const MIN_CONTENT_ZOOM: f64 = 0.125;
const MAX_CONTENT_ZOOM: f64 = 10.0;

#[derive(Clone, Debug)]
pub struct VideoView {
    open: bool,
    width: i32,
    height: i32,
    sar_num: i32,
    sar_den: i32,
    client_width: i32,
    client_height: i32,
    panel_height: i32,
    aspect: f32,
    source_aspect: f32,
    script_width: i32,
    script_height: i32,
    dpr: f64,
    model: ZoomModel,
    content_zoom: f64,
    pan: Point2D,
    pinch_start_zoom: f64,
    pinch_anchor: Point2D,
    window_rect: IntRect,
    video_rect: IntRect,
    source_rect: IntRect,
    zoom_rect: EdgeRect,
    content_height: i32,
    zoom_percent: f32,
    has_zoom: bool,
    zoom_scale: PointF,
    zoom_move: PointF,
    grabbed: i32,
    zoom_diff_x: i32,
    zoom_diff_y: i32,
}

impl Default for VideoView {
    fn default() -> Self {
        Self {
            open: false,
            width: 0,
            height: 0,
            sar_num: 1,
            sar_den: 1,
            client_width: 0,
            client_height: 0,
            panel_height: 0,
            aspect: 0.0,
            source_aspect: 0.0,
            script_width: 0,
            script_height: 0,
            dpr: 1.0,
            model: ZoomModel::Aegisub35,
            content_zoom: 1.0,
            pan: Point2D::default(),
            pinch_start_zoom: 1.0,
            pinch_anchor: Point2D::default(),
            window_rect: IntRect::default(),
            video_rect: IntRect::default(),
            source_rect: IntRect::default(),
            zoom_rect: EdgeRect::default(),
            content_height: 0,
            zoom_percent: 1.0,
            has_zoom: false,
            zoom_scale: PointF { x: 1.0, y: 1.0 },
            zoom_move: PointF::default(),
            grabbed: -1,
            zoom_diff_x: 0,
            zoom_diff_y: 0,
        }
    }
}

impl VideoView {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn open(&mut self, source: SourceGeometry) {
        self.open = true;
        self.width = source.width + (source.width & 1);
        self.height = source.height;
        self.sar_num = if source.sar_num > 0 {
            source.sar_num
        } else {
            1
        };
        self.sar_den = if source.sar_den > 0 {
            source.sar_den
        } else {
            1
        };
        self.aspect = source_aspect_ratio(source);
        self.source_aspect = self.aspect;
        self.source_rect = IntRect::new(0, 0, self.width, self.height);
        self.update_rects(true);
    }

    pub fn close(&mut self) {
        self.open = false;
        self.content_zoom = 1.0;
        self.pan = Point2D::default();
    }

    pub const fn has_video(&self) -> bool {
        self.open
    }

    pub fn set_dpr(&mut self, dpr: f64) {
        if dpr.is_finite() && dpr > 0.0 {
            self.dpr = dpr;
        }
    }

    pub fn dpr(&self) -> f64 {
        self.dpr
    }

    pub fn to_device(&self, logical: f64) -> i32 {
        (logical * self.dpr).round() as i32
    }

    pub fn to_logical(&self, device: f64) -> f64 {
        device / self.dpr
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
            && (self.content_zoom != 1.0 || self.pan != Point2D::default())
        {
            self.content_zoom *= f64::from(before) / f64::from(after);
            self.clamp_pan();
            self.refresh_tool_transform();
        }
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

    pub const fn pan(&self) -> Point2D {
        self.pan
    }

    pub const fn zoom_percent(&self) -> f32 {
        self.zoom_percent
    }

    pub const fn zoom_mode(&self) -> bool {
        self.has_zoom
    }

    pub const fn window_rect(&self) -> IntRect {
        self.window_rect
    }

    pub const fn video_rect(&self) -> IntRect {
        self.video_rect
    }

    pub const fn source_rect(&self) -> IntRect {
        self.source_rect
    }

    pub const fn zoom_rect(&self) -> EdgeRect {
        self.zoom_rect
    }

    fn picture_centre(&self) -> Point2D {
        Point2D::new(
            f64::from(self.video_rect.left) + f64::from(self.video_rect.width()) / 2.0,
            f64::from(self.video_rect.top) + f64::from(self.video_rect.height()) / 2.0,
        )
    }

    fn clamp_pan(&mut self) {
        let max_x = 0.5 * f64::from(self.video_rect.width()) * self.content_zoom
            + 0.4 * f64::from(self.window_rect.width());
        let max_y = 0.5 * f64::from(self.video_rect.height()) * self.content_zoom
            + 0.4 * f64::from(self.window_rect.height());
        self.pan = Point2D::new(
            self.pan.x.clamp(-max_x, max_x),
            self.pan.y.clamp(-max_y, max_y),
        );
    }

    pub fn pan_by(&mut self, dx: f64, dy: f64) {
        if !self.open || self.model != ZoomModel::Aegisub35 {
            return;
        }
        self.pan = Point2D::new(self.pan.x + dx, self.pan.y + dy);
        self.clamp_pan();
        self.refresh_tool_transform();
    }

    pub fn zoom_anchor(&self, x: f64, y: f64) -> Point2D {
        let centre = self.picture_centre();
        Point2D::new(
            (x - centre.x - self.pan.x) / self.content_zoom,
            (y - centre.y - self.pan.y) / self.content_zoom,
        )
    }

    pub fn zoom_and_pan(&mut self, zoom: f64, anchor: Point2D, x: f64, y: f64) {
        if !self.open || self.model != ZoomModel::Aegisub35 || !zoom.is_finite() {
            return;
        }
        self.content_zoom = zoom.clamp(MIN_CONTENT_ZOOM, MAX_CONTENT_ZOOM);
        let centre = self.picture_centre();
        self.pan = Point2D::new(
            x - centre.x - anchor.x * self.content_zoom,
            y - centre.y - anchor.y * self.content_zoom,
        );
        self.clamp_pan();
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
            ScrollAction::Nothing
            | ScrollAction::ResizePanel
            | ScrollAction::ResizePanelReverse => false,
        }
    }

    /// Handles a wheel event including `#1672` panel resize actions, returning target stage dimensions when resizing.
    #[allow(clippy::too_many_arguments)]
    pub fn scroll_with_panel_fit(
        &mut self,
        action: ScrollAction,
        notches_x: f64,
        notches_y: f64,
        x: f64,
        y: f64,
        stage_size: Size,
        bounds: Bounds,
        axis: SnapAxis,
    ) -> ScrollOutcome {
        if matches!(
            action,
            ScrollAction::ResizePanel | ScrollAction::ResizePanelReverse
        ) {
            if !self.open || self.aspect <= 0.0 {
                return ScrollOutcome::Ignored;
            }
            let notches = if notches_y != 0.0 {
                notches_y
            } else {
                notches_x
            };
            if notches == 0.0 {
                return ScrollOutcome::Ignored;
            }
            let signed = if action == ScrollAction::ResizePanel {
                notches
            } else {
                -notches
            };
            let target_stage =
                wheel_step_size(stage_size, f64::from(self.aspect), signed, axis, bounds);
            return if target_stage != stage_size {
                ScrollOutcome::ResizePanel { target_stage }
            } else {
                ScrollOutcome::Ignored
            };
        }
        if self.scroll(action, notches_x, notches_y, x, y) {
            ScrollOutcome::ViewportUpdated
        } else {
            ScrollOutcome::Ignored
        }
    }

    /// Computes the bar-less snapped panel stage size for `#1672` ("Fit video panel to video").
    pub fn snap_panel_stage(&self, stage: Size, bounds: Bounds, axis: SnapAxis) -> Option<Size> {
        if !self.open || self.aspect <= 0.0 {
            return None;
        }
        Some(snap_size(stage, f64::from(self.aspect), axis, bounds))
    }

    pub fn begin_pinch(&mut self, x: f64, y: f64) {
        self.pinch_start_zoom = self.content_zoom;
        self.pinch_anchor = self.zoom_anchor(x, y);
    }

    pub fn pinch(&mut self, factor: f64, x: f64, y: f64) {
        self.zoom_and_pan(self.pinch_start_zoom * factor, self.pinch_anchor, x, y);
    }

    pub fn frame_rect(&self) -> Rect2D {
        let w = f64::from(self.video_rect.width());
        let h = f64::from(self.video_rect.height());
        if self.model == ZoomModel::Legacy {
            return Rect2D::new(
                f64::from(self.video_rect.left),
                f64::from(self.video_rect.top),
                w,
                h,
            );
        }
        let centre = self.picture_centre();
        Rect2D::new(
            centre.x + self.pan.x - w * self.content_zoom / 2.0,
            centre.y + self.pan.y - h * self.content_zoom / 2.0,
            w * self.content_zoom,
            h * self.content_zoom,
        )
    }

    fn update_rects(&mut self, change_zoom: bool) -> bool {
        let rt_w = self.client_width;
        let rt_h = self.client_height - self.panel_height;
        if rt_w <= 0 || rt_h <= 0 {
            return false;
        }
        self.window_rect = IntRect::new(0, 0, rt_w, rt_h);
        if self.aspect == 0.0 {
            self.video_rect = self.window_rect;
        } else {
            let ar_w = (rt_h as f32 / self.aspect) as i32;
            let ar_h = (rt_w as f32 * self.aspect) as i32;
            if ar_w > rt_w {
                let bar = (rt_h - ar_h) / 2;
                self.video_rect = IntRect::new(0, bar, rt_w, ar_h + bar);
            } else if ar_h > rt_h {
                let bar = (rt_w - ar_w) / 2;
                self.video_rect = IntRect::new(bar, 0, ar_w + bar, rt_h);
            } else {
                self.video_rect = self.window_rect;
            }
        }
        self.content_height = self.video_rect.height();
        if change_zoom && self.width > 0 && self.height > 0 {
            let v2sx = self.video_rect.right as f32 / self.width as f32;
            let v2sy = self.video_rect.bottom as f32 / self.height as f32;
            self.zoom_rect.x = (self.source_rect.left as f32 * v2sx) + self.video_rect.left as f32;
            self.zoom_rect.y = (self.source_rect.top as f32 * v2sy) + self.video_rect.top as f32;
            self.zoom_rect.height = self.source_rect.bottom as f32 * v2sy;
            self.zoom_rect.width = self.source_rect.right as f32 * v2sx;
            self.refresh_tool_transform();
        }
        true
    }

    fn source_from_zoom_rect(&mut self, screen_w: f32, screen_h: f32) {
        let xx = screen_w / self.width as f32;
        let yy = screen_h / self.height as f32;
        self.source_rect.left = ((self.zoom_rect.x - self.video_rect.left as f32) / xx) as i32;
        self.source_rect.top = ((self.zoom_rect.y - self.video_rect.top as f32) / yy) as i32;
        self.source_rect.right = ((self.zoom_rect.width - self.video_rect.left as f32) / xx) as i32;
        self.source_rect.bottom =
            ((self.zoom_rect.height - self.video_rect.top as f32) / yy) as i32;
    }

    pub fn zoom_at(&mut self, percent: f32, mouse_x: i32, mouse_y: i32) {
        if !self.open {
            return;
        }
        self.zoom_percent = percent;
        let x = self.video_rect.width() as f32;
        let y = self.video_rect.height() as f32;
        let xpar = x / percent;
        let ypar = y / percent;
        let mut left = self.video_rect.left as f32 + mouse_x as f32 - (xpar / 2.0);
        let mut top = self.video_rect.top as f32 + mouse_y as f32 - (ypar / 2.0);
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
        self.zoom_rect = EdgeRect {
            x: left,
            y: top,
            width: xpar + left,
            height: ypar + top,
        };
        self.source_from_zoom_rect(x, y);
        self.zoom_percent = x / (self.zoom_rect.width - self.zoom_rect.x);
        self.refresh_tool_transform();
    }

    pub fn toggle_zoom(&mut self, zoom_percent_option: i32) {
        if !self.open {
            return;
        }
        if self.model == ZoomModel::Aegisub35 {
            if self.content_zoom != 1.0 || self.pan != Point2D::default() {
                self.reset_zoom();
                return;
            }
            let pct = f64::from(zoom_percent_option) / 100.0;
            self.content_zoom = if !(1.0..=11.0).contains(&pct) {
                2.0
            } else {
                pct.min(MAX_CONTENT_ZOOM)
            };
            self.refresh_tool_transform();
            return;
        }
        self.has_zoom = !self.has_zoom;
        if (self.zoom_percent == 1.0 && self.has_zoom) || self.zoom_rect.width < 1.0 {
            let mut npercent = zoom_percent_option as f32 / 100.0;
            if !(1.0..=11.0).contains(&npercent) {
                npercent = 2.0;
            }
            let x = self.video_rect.width() as f32;
            let y = self.video_rect.height() as f32;
            let xpar = x / npercent;
            let ypar = y / npercent;
            let left = self.video_rect.left as f32 + (x - xpar) / 2.0;
            let top = self.video_rect.top as f32 + (y - ypar) / 2.0;
            self.zoom_rect = EdgeRect {
                x: left,
                y: top,
                width: xpar + left,
                height: ypar + top,
            };
            self.source_from_zoom_rect(x, y);
            self.zoom_percent = x / (self.zoom_rect.width - self.zoom_rect.x);
            self.refresh_tool_transform();
        }
    }

    pub fn reset_zoom(&mut self) {
        if !self.open {
            return;
        }
        self.zoom_rect = EdgeRect {
            x: self.video_rect.left as f32,
            y: self.video_rect.top as f32,
            width: self.video_rect.right as f32,
            height: self.video_rect.bottom as f32,
        };
        let size_x = self.video_rect.width() as f32;
        self.source_rect = IntRect::new(0, 0, self.width, self.height);
        self.zoom_percent = size_x / (self.zoom_rect.width - self.zoom_rect.x);
        self.content_zoom = 1.0;
        self.pan = Point2D::default();
        self.refresh_tool_transform();
    }

    fn zoom_crop_about_centre(&mut self, crop: f32) {
        if crop <= 1.0 {
            self.reset_zoom();
            return;
        }
        let cx = (self.zoom_rect.x + self.zoom_rect.width) / 2.0 - self.video_rect.left as f32;
        let cy = (self.zoom_rect.y + self.zoom_rect.height) / 2.0 - self.video_rect.top as f32;
        self.zoom_at(crop, cx as i32, cy as i32);
    }

    fn zoom_content_about_centre(&mut self, zoom: f64) {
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
            self.zoom_crop_about_centre((percent / 100.0) as f32);
            return;
        }
        let target = percent / 100.0 * f64::from(self.width)
            / self.to_logical(f64::from(self.video_rect.width()));
        self.zoom_content_about_centre(target);
    }

    pub fn zoom_to_device_pixels(&mut self) {
        if !self.open || self.video_rect.width() <= 0 {
            return;
        }
        let zoom = f64::from(self.width) / f64::from(self.video_rect.width());
        if self.model == ZoomModel::Legacy {
            self.zoom_crop_about_centre(zoom as f32);
        } else {
            self.zoom_content_about_centre(zoom);
        }
    }

    pub fn zoom_step(&mut self, direction: i32) {
        if !self.open || direction == 0 {
            return;
        }
        if self.model == ZoomModel::Legacy {
            self.zoom_crop_about_centre(wheel_zoom_percent(
                self.zoom_percent,
                if direction > 0 { 1 } else { -1 },
            ));
        } else {
            self.zoom_content_about_centre(
                self.content_zoom * if direction > 0 { 1.125 } else { 0.875 },
            );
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
            let shown = self.source_rect.width();
            if !self.open || shown <= 0 {
                1.0
            } else {
                self.to_logical(f64::from(self.video_rect.width())) / f64::from(shown)
            }
        }
    }

    pub fn readout_percent(&self) -> i32 {
        let pct = if self.model == ZoomModel::Legacy {
            f64::from(self.zoom_percent) * 100.0
        } else {
            self.display_scale() * 100.0
        };
        pct.round() as i32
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
        let sx = self.video_rect.right as f32;
        let sy = self.video_rect.bottom as f32;
        let s1x = self.video_rect.width() as f32;
        let s1y = self.video_rect.height() as f32;
        let ar = s1x / s1y;
        let before = self.zoom_rect;
        let minx = self.video_rect.left as f32;
        let miny = self.video_rect.top as f32;
        if self.grabbed < 0 {
            let old_x = self.zoom_rect.x;
            let old_y = self.zoom_rect.y;
            if (self.zoom_rect.x >= minx && self.zoom_rect.width < sx)
                || (self.zoom_rect.width == sx && self.zoom_rect.x > (x - self.zoom_diff_x) as f32)
            {
                let zw = self.zoom_rect.width - self.zoom_rect.x;
                self.zoom_rect.x = ((x - self.zoom_diff_x) as f32).clamp(minx, sx - zw);
                self.zoom_rect.width += self.zoom_rect.x - old_x;
            }
            if (self.zoom_rect.y >= miny && self.zoom_rect.height < sy)
                || (self.zoom_rect.height == sy && self.zoom_rect.y > (y - self.zoom_diff_y) as f32)
            {
                let zh = self.zoom_rect.height - self.zoom_rect.y;
                self.zoom_rect.y = ((y - self.zoom_diff_y) as f32).clamp(miny, sy - zh);
                self.zoom_rect.height += self.zoom_rect.y - old_y;
            }
            if self.zoom_rect.x != old_x || self.zoom_rect.y != old_y {
                self.apply_zoom_rect();
            }
            return;
        }
        match self.grabbed {
            0 => {
                self.zoom_rect.x = (x + self.zoom_diff_x) as f32;
                let w = self.zoom_rect.width - self.zoom_rect.x;
                self.zoom_rect.y = self.zoom_rect.height - w / ar;
            }
            1 => {
                self.zoom_rect.y = (y + self.zoom_diff_y) as f32;
                let h = self.zoom_rect.height - self.zoom_rect.y;
                self.zoom_rect.x = self.zoom_rect.width - h * ar;
            }
            2 => {
                self.zoom_rect.width = (x + self.zoom_diff_x) as f32;
                let w = self.zoom_rect.width - self.zoom_rect.x;
                self.zoom_rect.height = self.zoom_rect.y + w / ar;
            }
            _ => {
                self.zoom_rect.height = (y + self.zoom_diff_y) as f32;
                let h = self.zoom_rect.height - self.zoom_rect.y;
                self.zoom_rect.width = self.zoom_rect.x + h * ar;
            }
        }
        self.clamp_zoom_rect(before);
    }

    pub fn zoom_wheel(&mut self, steps: i32) {
        if !self.open {
            return;
        }
        let s1x = self.video_rect.width() as f32;
        let s1y = self.video_rect.height() as f32;
        let ar = s1x / s1y;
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
        self.zoom_rect.width = self.zoom_rect.width.min(sx);
        self.zoom_rect.height = self.zoom_rect.height.min(sy);
        self.zoom_rect.x = self.zoom_rect.x.clamp(minx, sx);
        self.zoom_rect.y = self.zoom_rect.y.clamp(miny, sy);
        if self.zoom_rect.width - self.zoom_rect.x < 100.0
            || self.zoom_rect.height - self.zoom_rect.y < 56.0
        {
            self.zoom_rect = before;
        }
        self.apply_zoom_rect();
    }

    fn apply_zoom_rect(&mut self) {
        let s1x = self.video_rect.width() as f32;
        let s1y = self.video_rect.height() as f32;
        self.has_zoom = true;
        self.source_from_zoom_rect(s1x, s1y);
        self.zoom_percent = s1x / (self.zoom_rect.width - self.zoom_rect.x);
        self.refresh_tool_transform();
    }

    fn refresh_tool_transform(&mut self) {
        if !self.open || self.width == 0 || self.height == 0 {
            return;
        }
        if self.model == ZoomModel::Aegisub35 {
            let centre = self.picture_centre();
            let zoom = self.content_zoom as f32;
            self.zoom_scale = PointF { x: zoom, y: zoom };
            self.zoom_move = PointF {
                x: (f64::from(self.video_rect.width()) / 2.0
                    - (centre.x + self.pan.x) / self.content_zoom) as f32,
                y: (f64::from(self.video_rect.height()) / 2.0
                    - (centre.y + self.pan.y) / self.content_zoom) as f32,
            };
            return;
        }
        let v2sx = self.video_rect.width() as f32 / self.width as f32;
        let v2sy = self.video_rect.height() as f32 / self.height as f32;
        let zoom_x = self.source_rect.left as f32 * v2sx;
        let zoom_y = self.source_rect.top as f32 * v2sy;
        self.zoom_scale = PointF {
            x: self.width as f32 / self.source_rect.width().max(1) as f32,
            y: self.height as f32 / self.source_rect.height().max(1) as f32,
        };
        self.zoom_move = PointF {
            x: zoom_x - (self.video_rect.left as f32 / self.zoom_scale.x),
            y: zoom_y - (self.video_rect.top as f32 / self.zoom_scale.y),
        };
    }

    pub fn coeff_w(&self) -> f32 {
        let vw = self.video_rect.width();
        let vh = self.video_rect.height();
        if vw <= 0 || vh <= 0 || self.script_width <= 0 || self.script_height <= 0 {
            1.0
        } else {
            self.script_width as f32 / vw as f32
        }
    }

    pub fn coeff_h(&self) -> f32 {
        let vw = self.video_rect.width();
        let vh = self.video_rect.height();
        if vw <= 0 || vh <= 0 || self.script_width <= 0 || self.script_height <= 0 {
            1.0
        } else {
            self.script_height as f32 / vh as f32
        }
    }

    pub fn script_to_view(&self, script: PointF) -> PointF {
        PointF {
            x: ((script.x / self.coeff_w()) - self.zoom_move.x) * self.zoom_scale.x,
            y: ((script.y / self.coeff_h()) - self.zoom_move.y) * self.zoom_scale.y,
        }
    }

    pub fn view_to_script(&self, view: PointF) -> PointF {
        PointF {
            x: ((view.x / self.zoom_scale.x) + self.zoom_move.x) * self.coeff_w(),
            y: ((view.y / self.zoom_scale.y) + self.zoom_move.y) * self.coeff_h(),
        }
    }

    /// Exports the current stage/image geometry as a `hikari_seams::VideoViewport` for L2/L3 visual tools.
    pub fn to_seams_viewport(
        &self,
        stage_rect: Rect2D,
        frame: Option<i64>,
        pts_ms: i64,
        generation: u64,
    ) -> VideoViewport {
        let fr = self.frame_rect();
        let inv = 1.0 / self.dpr.max(f64::EPSILON);
        let image_rect = Rect2D::new(
            stage_rect.x + fr.x * inv,
            stage_rect.y + fr.y * inv,
            fr.width * inv,
            fr.height * inv,
        );
        VideoViewport {
            script_width: f64::from(if self.script_width > 0 {
                self.script_width
            } else {
                self.width.max(1)
            }),
            script_height: f64::from(if self.script_height > 0 {
                self.script_height
            } else {
                self.height.max(1)
            }),
            video_width: self.width,
            video_height: self.height,
            sar_num: self.sar_num,
            sar_den: self.sar_den,
            stage_rect,
            image_rect,
            zoom: if self.model == ZoomModel::Aegisub35 {
                self.content_zoom
            } else {
                f64::from(self.zoom_percent)
            },
            pan: self.pan,
            scale_factor: self.dpr as f32,
            frame,
            pts_ms,
            generation,
        }
    }
}
