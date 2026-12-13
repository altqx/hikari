use hikari_seams::{SubtitleRenderConfig, SubtitleRenderer, SubtitleSurface};
use hikari_subtitle::{Colour, StyleValues};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PreviewFrame {
    pub width: u32,
    pub height: u32,
    pub stride: u32,
    pub bgra: Vec<u8>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PreviewRect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}

impl PreviewRect {
    pub fn is_empty(&self) -> bool {
        self.width <= 0.0 || self.height <= 0.0
    }

    pub fn right(&self) -> f32 {
        self.x + self.width
    }

    pub fn bottom(&self) -> f32 {
        self.y + self.height
    }

    pub fn contains_rect(&self, other: &PreviewRect) -> bool {
        other.x >= self.x
            && other.y >= self.y
            && other.right() <= self.right()
            && other.bottom() <= self.bottom()
    }

    pub fn intersects(&self, other: &PreviewRect) -> bool {
        !self.is_empty()
            && !other.is_empty()
            && self.x < other.right()
            && other.x < self.right()
            && self.y < other.bottom()
            && other.y < self.bottom()
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PreviewTarget {
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RenderedStylePreview {
    pub width: u32,
    pub height: u32,
    pub device_pixel_ratio: f32,
    pub bgra: Vec<u8>,
    pub text_box: PreviewRect,
}

impl RenderedStylePreview {
    pub fn pixel_rgb(&self, x: u32, y: u32) -> (u8, u8, u8) {
        let idx = ((y * self.width + x) * 4) as usize;
        (self.bgra[idx + 2], self.bgra[idx + 1], self.bgra[idx])
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct PreviewChipLayout {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub over_text: bool,
}

fn format_ass_colour(c: Colour) -> String {
    format!("&H{:02X}{:02X}{:02X}{:02X}", c.a, c.b, c.g, c.r)
}

fn build_preview_script(
    style: &StyleValues,
    script_info: &[(&str, &str)],
    sample_text: &str,
) -> Vec<u8> {
    let mut script = String::from("[Script Info]\r\nScriptType: v4.00+\r\n");
    for &(k, v) in script_info {
        script.push_str(k);
        script.push_str(": ");
        script.push_str(v);
        script.push_str("\r\n");
    }
    script.push_str(
        "\r\n[V4+ Styles]\r\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n",
    );
    let font = String::from_utf8_lossy(&style.fontname);
    let fontsize = String::from_utf8_lossy(&style.fontsize);
    let scale_x = String::from_utf8_lossy(&style.scale_x);
    let scale_y = String::from_utf8_lossy(&style.scale_y);
    let spacing = String::from_utf8_lossy(&style.spacing);
    let angle = String::from_utf8_lossy(&style.angle);
    let outline_width = String::from_utf8_lossy(&style.outline_width);
    let shadow = String::from_utf8_lossy(&style.shadow);
    let alignment = String::from_utf8_lossy(&style.alignment);
    let margin_l = String::from_utf8_lossy(&style.margin_left);
    let margin_r = String::from_utf8_lossy(&style.margin_right);
    let margin_v = String::from_utf8_lossy(&style.margin_vertical);
    let encoding = String::from_utf8_lossy(&style.encoding);
    script.push_str(&format!(
        "Style: Preview,{font},{fontsize},{},{},{},{},{},{},{},{},{scale_x},{scale_y},{spacing},{angle},{},{outline_width},{shadow},{alignment},{margin_l},{margin_r},{margin_v},{encoding}\r\n",
        format_ass_colour(style.primary),
        format_ass_colour(style.secondary),
        format_ass_colour(style.outline),
        format_ass_colour(style.back),
        -i32::from(style.bold),
        -i32::from(style.italic),
        -i32::from(style.underline),
        -i32::from(style.strike_out),
        style.border_style,
    ));
    script.push_str(
        "\r\n[Events]\r\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
    );
    if !sample_text.is_empty() {
        script.push_str(&format!(
            "Dialogue: 0,0:00:00.00,0:00:02.00,Preview,,0,0,0,,{sample_text}\r\n"
        ));
    }
    script.into_bytes()
}

pub fn render_style_on_frame(
    renderer: &mut dyn SubtitleRenderer,
    style: &StyleValues,
    frame: &PreviewFrame,
    script_info: &[(&str, &str)],
    target: PreviewTarget,
    sample_text: &str,
) -> RenderedStylePreview {
    let PreviewTarget {
        width,
        height,
        scale,
    } = target;
    let s = if scale.is_finite() && scale > 1.0 {
        scale.min(8.0)
    } else {
        1.0
    };
    let box_w_u32 = ((width as f32) * s).round().clamp(1.0, 8192.0) as u32;
    let box_h_u32 = ((height as f32) * s).round().clamp(1.0, 8192.0) as u32;
    let out_bytes = (box_w_u32 as usize)
        .checked_mul(box_h_u32 as usize)
        .and_then(|px| px.checked_mul(4))
        .unwrap_or(0);
    if out_bytes == 0 {
        return RenderedStylePreview {
            width: 0,
            height: 0,
            device_pixel_ratio: s,
            bgra: Vec::new(),
            text_box: PreviewRect::default(),
        };
    }

    let fw = frame.width;
    let fh = frame.height;
    let stride = (fw as usize).checked_mul(4).unwrap_or(0);
    let pic_bytes = stride.checked_mul(fh as usize).unwrap_or(0);
    let needed_src = (frame.stride as usize)
        .checked_mul(fh as usize)
        .unwrap_or(0);
    let has_valid_frame = fw > 0
        && fh > 0
        && stride > 0
        && (frame.stride as usize) >= stride
        && pic_bytes > 0
        && needed_src <= frame.bgra.len();
    let mut picture = vec![0u8; if has_valid_frame { pic_bytes } else { 0 }];
    if has_valid_frame {
        for y in 0..fh as usize {
            let src_row = y * frame.stride as usize;
            let dst_row = y * stride;
            for x in 0..fw as usize {
                let src = src_row + x * 4;
                let dst = dst_row + x * 4;
                for c in 0..3 {
                    picture[dst + c] = ((u16::from(frame.bgra[src + c]) * 4 + 2) / 5) as u8;
                }
                picture[dst + 3] = 255;
            }
        }
    }

    let mut drawn: Option<(i32, i32, i32, i32)> = None;
    if has_valid_frame && !sample_text.is_empty() {
        let script = build_preview_script(style, script_info, sample_text);
        let cfg = SubtitleRenderConfig {
            frame_width: fw,
            frame_height: fh,
            storage_width: fw,
            storage_height: fh,
            ..SubtitleRenderConfig::default()
        };
        if renderer.configure(&cfg).is_ok() && renderer.set_script(&script).is_ok() {
            let mut overlay = vec![0u8; pic_bytes];
            let mut surface = SubtitleSurface {
                width: fw,
                height: fh,
                stride_bytes: stride,
                rgba8_premul: &mut overlay,
            };
            if renderer.render_into(1000, None, &mut surface).is_ok() {
                let mut min_x = fw as i32;
                let mut min_y = fh as i32;
                let mut max_x = -1i32;
                let mut max_y = -1i32;
                for y in 0..fh as usize {
                    for x in 0..fw as usize {
                        let idx = y * stride + x * 4;
                        let a = u16::from(overlay[idx + 3]);
                        if a == 0 {
                            continue;
                        }
                        min_x = min_x.min(x as i32);
                        min_y = min_y.min(y as i32);
                        max_x = max_x.max(x as i32);
                        max_y = max_y.max(y as i32);
                        let inv = 255 - a;
                        let src_r = u16::from(overlay[idx]);
                        let src_g = u16::from(overlay[idx + 1]);
                        let src_b = u16::from(overlay[idx + 2]);
                        picture[idx] =
                            (src_b + ((u16::from(picture[idx]) * inv + 127) / 255)).min(255) as u8;
                        picture[idx + 1] = (src_g
                            + ((u16::from(picture[idx + 1]) * inv + 127) / 255))
                            .min(255) as u8;
                        picture[idx + 2] = (src_r
                            + ((u16::from(picture[idx + 2]) * inv + 127) / 255))
                            .min(255) as u8;
                    }
                }
                if max_x >= min_x && max_y >= min_y {
                    drawn = Some((min_x, min_y, max_x - min_x + 1, max_y - min_y + 1));
                }
            }
        }
    }

    let box_w = box_w_u32 as i32;
    let box_h = box_h_u32 as i32;
    let out_stride = (box_w_u32 as usize) * 4;
    let mut out = vec![0u8; out_bytes];
    for px_chunk in out.as_chunks_mut::<4>().0 {
        px_chunk[3] = 255;
    }

    let text_box = if has_valid_frame {
        let (centre_x, centre_y) = match drawn {
            Some((dx, dy, dw, dh)) => (dx + dw / 2, dy + dh / 2),
            None => (fw as i32 / 2, fh as i32 / 2),
        };
        let win_x = (centre_x - box_w / 2).clamp(0, (fw as i32 - box_w).max(0));
        let win_y = (centre_y - box_h / 2).clamp(0, (fh as i32 - box_h).max(0));
        let win_w = box_w.min(fw as i32);
        let win_h = box_h.min(fh as i32);
        let placed_x = (box_w - win_w) / 2;
        let placed_y = (box_h - win_h) / 2;
        for row in 0..win_h {
            let src_start = ((win_y + row) as usize) * stride + (win_x as usize) * 4;
            let dst_start = ((placed_y + row) as usize) * out_stride + (placed_x as usize) * 4;
            let len = (win_w as usize) * 4;
            out[dst_start..dst_start + len].copy_from_slice(&picture[src_start..src_start + len]);
        }
        match drawn {
            Some((dx, dy, dw, dh)) => {
                let x0 = (dx - win_x + placed_x).max(0);
                let y0 = (dy - win_y + placed_y).max(0);
                let x1 = (dx - win_x + placed_x + dw).min(box_w);
                let y1 = (dy - win_y + placed_y + dh).min(box_h);
                if x1 > x0 && y1 > y0 {
                    PreviewRect {
                        x: x0 as f32 / s,
                        y: y0 as f32 / s,
                        width: (x1 - x0) as f32 / s,
                        height: (y1 - y0) as f32 / s,
                    }
                } else {
                    PreviewRect::default()
                }
            }
            None => PreviewRect::default(),
        }
    } else {
        PreviewRect::default()
    };

    RenderedStylePreview {
        width: box_w_u32,
        height: box_h_u32,
        device_pixel_ratio: s,
        bgra: out,
        text_box,
    }
}

pub fn format_ass_clock_ms(ms: i64) -> String {
    let total_cs = (ms.max(0) / 10) as u64;
    let cs = total_cs % 100;
    let total_sec = total_cs / 100;
    let sec = total_sec % 60;
    let total_min = total_sec / 60;
    let min = total_min % 60;
    let hour = total_min / 60;
    format!("{hour}:{min:02}:{sec:02}.{cs:02}")
}

pub fn format_preview_chip(line_number: usize, frame_start_ms: i64) -> String {
    format!(
        "Line {line_number} · {}",
        format_ass_clock_ms(frame_start_ms)
    )
}

pub fn place_preview_chip(
    preview_width: f32,
    preview_height: f32,
    chip_width: f32,
    chip_height: f32,
    text_box: PreviewRect,
) -> PreviewChipLayout {
    const MARGIN: f32 = 6.0;
    let x = (preview_width - MARGIN - chip_width).max(MARGIN);
    let bottom_y = (preview_height - MARGIN - chip_height).max(MARGIN);
    let bottom_rect = PreviewRect {
        x,
        y: bottom_y,
        width: chip_width,
        height: chip_height,
    };
    let over_text = bottom_rect.intersects(&text_box);
    let y = if over_text { MARGIN } else { bottom_y };
    PreviewChipLayout {
        x,
        y,
        width: chip_width,
        height: chip_height,
        over_text,
    }
}
