use crate::format::float_text;
use crate::tools::{
    Family, Overlay, OverlayLine, OverlayText, Pointer, PointerButton, PointerKind, ToolValue,
    VisualHost, VisualTool, family_info, translation_mode, unit_of,
};
use crate::view::{IntRect, PointF, VideoView};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct CrossCoefficients {
    pub x: f32,
    pub y: f32,
    pub diff_x: i32,
    pub diff_y: i32,
}

pub fn cross_coefficients(view: &VideoView) -> CrossCoefficients {
    let mut out = CrossCoefficients::default();
    // MUST KILL: a side without a bar divides by one pixel less
    let mut diff_w = 1;
    let mut diff_h = 1;
    let (w, h) = if view.has_video() {
        let video_rect = view.video_rect();
        out.diff_x = video_rect.left;
        out.diff_y = video_rect.top;
        if out.diff_x != 0 {
            diff_w = 0;
        }
        if out.diff_y != 0 {
            diff_h = 0;
        }
        (
            video_rect.right - out.diff_x,
            video_rect.bottom - out.diff_y,
        )
    } else {
        (
            view.client_width(),
            view.client_height() - view.panel_height(),
        )
    };
    out.x = view.script_width() as f32 / (w - diff_w) as f32;
    out.y = view.script_height() as f32 / (h - diff_h) as f32;
    out
}

pub fn cross_script_point(view: &VideoView, coeff_x: f32, coeff_y: f32, x: i32, y: i32) -> PointF {
    let zx = (x as f32 / view.zoom_scale().x) + view.zoom_move().x;
    let zy = (y as f32 / view.zoom_scale().y) + view.zoom_move().y;
    PointF::new(zx * coeff_x, zy * coeff_y)
}

pub fn copy_coordinates_text(view: &VideoView, x: i32, y: i32) -> String {
    let coeff = cross_coefficients(view);
    let script = cross_script_point(view, coeff.x, coeff.y, x, y);
    format!("{},{}", script.x as i32, script.y as i32)
}

/// Strips every `\(pos|move)[^\}]+` match matching legacy `CrosshairTool::putPosition`.
fn strip_pos_move(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut i = 0usize;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            let tag_len = if bytes[i + 1..].starts_with(b"pos") {
                Some(3)
            } else if bytes[i + 1..].starts_with(b"move") {
                Some(4)
            } else {
                None
            };
            if let Some(len) = tag_len {
                let start_after = i + 1 + len;
                let mut end = start_after;
                while end < bytes.len() && bytes[end] != b'\\' && bytes[end] != b'}' {
                    end += 1;
                }
                if end > start_after {
                    i = end;
                    continue;
                }
            }
        }
        let ch = text[i..].chars().next().unwrap();
        out.push(ch);
        i += ch.len_utf8();
    }
    out
}

#[derive(Clone, Debug, Default)]
pub struct CrosshairTool {
    coeff_x: f32,
    coeff_y: f32,
    diff_x: i32,
    diff_y: i32,
    vectors: [PointF; 4],
    cross_rect: IntRect,
    coords: String,
    x_text: String,
    y_text: String,
    cross: bool,
    on_video: bool,
}

impl CrosshairTool {
    pub fn new() -> Self {
        Self::default()
    }

    pub const fn shown(&self) -> bool {
        self.cross && self.on_video
    }

    pub const fn cross_on(&self) -> bool {
        self.cross
    }

    pub const fn on_video(&self) -> bool {
        self.on_video
    }

    pub fn label(&self) -> &str {
        &self.coords
    }

    pub const fn label_rect(&self) -> IntRect {
        self.cross_rect
    }

    pub const fn lines(&self) -> &[PointF; 4] {
        &self.vectors
    }

    pub const fn coefficients(&self) -> PointF {
        PointF::new(self.coeff_x, self.coeff_y)
    }

    fn compute_coefficients(&mut self, host: &dyn VisualHost) {
        let coeff = cross_coefficients(host.view());
        self.coeff_x = coeff.x;
        self.coeff_y = coeff.y;
        self.diff_x = coeff.diff_x;
        self.diff_y = coeff.diff_y;
    }

    fn draw_lines(&mut self, x: i32, y: i32, host: &dyn VisualHost) {
        let view = host.view();
        if !view.has_video() {
            return;
        }
        let video_rect = view.video_rect();
        if !view.on_picture(x, y) {
            self.on_video = false;
            return;
        }
        self.on_video = true;
        // MUST KILL: the label's side uses the whole client, panel included
        let w = view.client_width() / 2;
        let h = view.client_height() / 2;
        let (fw, fh) = host.measure_label(&self.coords);
        let margin = (fh as f32 * 0.25) as i32;
        self.cross_rect.top = if h > y {
            y - (margin * 2) - 2
        } else {
            y - (margin * 2) - 2 - fh
        };
        self.cross_rect.bottom = if h > y { y + fh } else { y - margin };
        self.cross_rect.left = if w < x { x - fw - margin } else { x + margin };
        self.cross_rect.right = if w < x { x - margin } else { x + fw + margin };
        self.vectors[0] = PointF::new(x as f32, video_rect.top as f32);
        self.vectors[1] = PointF::new(x as f32, video_rect.bottom as f32);
        self.vectors[2] = PointF::new(video_rect.left as f32, y as f32);
        self.vectors[3] = PointF::new(video_rect.right as f32, y as f32);
        self.cross = true;
    }

    fn put_position(&mut self, x: i32, y: i32, host: &mut dyn VisualHost) {
        let Some(active) = host.active_line() else {
            return;
        };
        let Some(istl_mode) = host.session().map(translation_mode) else {
            return;
        };
        if host
            .begin_gesture(
                vec![active],
                family_info(Family::Crosshair).history.to_owned(),
            )
            .is_err()
        {
            return;
        }
        let (istl, raw) = {
            let Some(gesture) = host.gesture() else {
                return;
            };
            let Some(line) = gesture.before(active) else {
                return;
            };
            let istl = istl_mode && !line.translation().is_empty();
            let raw = String::from_utf8_lossy(if istl { line.translation() } else { &line.text })
                .into_owned();
            (istl, raw)
        };
        let mut ltext = strip_pos_move(&raw);
        let script = cross_script_point(host.view(), self.coeff_x, self.coeff_y, x, y);
        let postxt = format!("\\pos({},{})", float_text(script.x), float_text(script.y));
        if ltext.starts_with('{') {
            ltext.insert_str(1, &postxt);
        } else {
            ltext = format!("{{{postxt}}}{ltext}");
        }
        if let Some(gesture) = host.gesture_mut() {
            gesture.stage(active, ltext.into_bytes(), istl);
        }
        let _ = host.commit_gesture();
    }
}

impl VisualTool for CrosshairTool {
    fn family(&self) -> Family {
        Family::Crosshair
    }

    fn reset(&mut self, host: &mut dyn VisualHost) {
        self.cross = false;
        self.x_text.clear();
        self.y_text.clear();
        self.coords.clear();
        self.compute_coefficients(host);
        host.tool_changed();
    }

    fn pointer(&mut self, event: &Pointer, host: &mut dyn VisualHost) {
        if event.kind == PointerKind::Release && event.button == PointerButton::Right {
            if self.cross {
                self.cross = false;
                host.tool_changed();
            }
            return;
        }
        let x = event.x;
        let y = event.y;
        if event.kind == PointerKind::Leave {
            if self.cross {
                self.cross = false;
                host.tool_changed();
            }
            return;
        }
        if event.kind == PointerKind::Enter {
            self.cross = true;
            self.compute_coefficients(host);
        }
        let script = cross_script_point(host.view(), self.coeff_x, self.coeff_y, x, y);
        let posx = script.x as i32;
        let posy = script.y as i32;
        self.x_text = posx.to_string();
        self.y_text = posy.to_string();
        self.coords = format!("{}, {}", self.x_text, self.y_text);
        self.draw_lines(x, y, host);
        host.tool_changed();

        if event.kind == PointerKind::Press
            && (event.button == PointerButton::Middle
                || (event.button == PointerButton::Left && event.control))
        {
            self.put_position(x, y, host);
        }
    }

    fn overlay(&self, host: &dyn VisualHost) -> Overlay {
        let mut out = Overlay::with_handles(host.handle_colours());
        if !self.shown() || !host.view().has_video() {
            return out;
        }
        out.unit = unit_of(host);
        let half = 0.5 * out.unit;
        out.lines.push(OverlayLine {
            from: self.vectors[0],
            to: self.vectors[1],
            width: 3.0,
            argb: 0xFF00_0000,
        });
        out.lines.push(OverlayLine {
            from: self.vectors[2],
            to: self.vectors[3],
            width: 3.0,
            argb: 0xFF00_0000,
        });
        out.lines.push(OverlayLine {
            from: PointF::new(self.vectors[0].x + half, self.vectors[0].y),
            to: PointF::new(self.vectors[1].x + half, self.vectors[1].y),
            width: 1.0,
            argb: 0xFFFF_FFFF,
        });
        out.lines.push(OverlayLine {
            from: PointF::new(self.vectors[2].x, self.vectors[2].y + half),
            to: PointF::new(self.vectors[3].x, self.vectors[3].y + half),
            width: 1.0,
            argb: 0xFFFF_FFFF,
        });
        out.texts.push(OverlayText {
            rect: self.cross_rect,
            text: self.coords.clone(),
            argb: 0xFFFF_FFFF,
            outline: true,
            pixel_size: 0,
        });
        out
    }

    fn values(&self, _host: &dyn VisualHost) -> Vec<ToolValue> {
        vec![
            ToolValue {
                name: "x".to_owned(),
                label: "X".to_owned(),
                text: self.x_text.clone(),
                editable: false,
                ..ToolValue::default()
            },
            ToolValue {
                name: "y".to_owned(),
                label: "Y".to_owned(),
                text: self.y_text.clone(),
                editable: false,
                ..ToolValue::default()
            },
        ]
    }
}
