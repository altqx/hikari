use std::sync::{Arc, Mutex};

use gpui::RenderImage;
use hikari_seams::{
    SubtitleRenderConfig, SubtitleRenderer, SubtitleRendererFactory, SubtitleSurface,
};
use hikari_subtitle::{StyleValues, style_raw_fields};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

const CHECKER_DARK: [u8; 3] = [0x43, 0x43, 0x43];
const CHECKER_LIGHT: [u8; 3] = [0x62, 0x62, 0x62];
const CHECKER_SQUARE: f32 = 10.0;
const PREVIEW_TIME_MS: i64 = 1000;

/// Builds the one-line ASS script qt-final's `renderStylePreview` draws: the style centred
/// (`\an5`) on a `width`×`height` canvas, with `WrapStyle: 2` so the sample never wraps.
pub fn style_preview_script(style: &StyleValues, text: &str, width: u32, height: u32) -> Vec<u8> {
    let mut centred = style.clone();
    centred.alignment = b"5".to_vec();
    let fields = style_raw_fields(&centred);
    let mut out = format!(
        "[Script Info]\r\nPlayResX: {width}\r\nPlayResY: {height}\r\nScaledBorderAndShadow: Yes\r\n\
         ScriptType: v4.00+\r\nWrapStyle: 2\r\n[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, \
         PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, \
         ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
         MarginV, Encoding\r\nStyle: "
    )
    .into_bytes();
    for (i, field) in fields.iter().enumerate() {
        if i > 0 {
            out.push(b',');
        }
        out.extend_from_slice(field);
    }
    out.extend_from_slice(
        b"\r\n \r\n[Events]\r\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, \
          Effect, Text\r\nDialogue: 0,0:00:00.00,1:01:26.00,",
    );
    out.extend_from_slice(&centred.name);
    out.extend_from_slice(b",,0000,0000,0000,,");
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\r\n");
    out
}

/// Composites premultiplied RGBA subtitles over the Qt preview checkerboard and returns BGRA bytes.
pub fn composite_on_checker(rgba_premul: &[u8], width: u32, height: u32, scale: f32) -> Vec<u8> {
    let mut out = vec![0u8; width as usize * height as usize * 4];
    let square = |pixel: u32| ((pixel as f32 / scale) / CHECKER_SQUARE) as u32;
    for y in 0..height {
        let row_phase = square(y) % 2 == 0;
        for x in 0..width {
            let i = (y as usize * width as usize + x as usize) * 4;
            let bg = if (square(x) % 2 == 0) == row_phase {
                CHECKER_DARK
            } else {
                CHECKER_LIGHT
            };
            let a = u32::from(rgba_premul[i + 3]);
            let mix = |src: u8, dst: u8| {
                (u32::from(src) + u32::from(dst) * (255 - a) / 255).min(255) as u8
            };
            out[i] = mix(rgba_premul[i + 2], bg[2]);
            out[i + 1] = mix(rgba_premul[i + 1], bg[1]);
            out[i + 2] = mix(rgba_premul[i], bg[0]);
            out[i + 3] = 255;
        }
    }
    out
}

/// Renders style previews with a dedicated libass instance off the UI thread.
#[derive(Clone)]
pub struct StylePreviewer {
    factory: Arc<dyn SubtitleRendererFactory>,
    renderer: Arc<Mutex<Option<Box<dyn SubtitleRenderer>>>>,
}

impl StylePreviewer {
    pub fn new(factory: Arc<dyn SubtitleRendererFactory>) -> Self {
        Self {
            factory,
            renderer: Arc::new(Mutex::new(None)),
        }
    }

    /// Renders `style` showing `text` into a `width`×`height` logical box at `scale` device pixels.
    pub fn render(
        &self,
        style: &StyleValues,
        text: &str,
        width: u32,
        height: u32,
        scale: f32,
    ) -> Option<Arc<RenderImage>> {
        if width == 0 || height == 0 {
            return None;
        }
        let scale = scale.max(1.0);
        let pixel_width = ((width as f32 * scale).round() as u32).max(1);
        let pixel_height = ((height as f32 * scale).round() as u32).max(1);
        let mut pixels = vec![0u8; pixel_width as usize * pixel_height as usize * 4];
        if !self.factory.is_noop() {
            let mut slot = self.renderer.lock().ok()?;
            if slot.is_none() {
                *slot = self.factory.create().ok();
            }
            if let Some(renderer) = slot.as_mut() {
                let cfg = SubtitleRenderConfig {
                    frame_width: width,
                    frame_height: height,
                    storage_width: pixel_width,
                    storage_height: pixel_height,
                    ..SubtitleRenderConfig::default()
                };
                let script = style_preview_script(style, text, width, height);
                if renderer.configure(&cfg).is_ok() && renderer.set_script(&script).is_ok() {
                    let mut surface = SubtitleSurface {
                        width: pixel_width,
                        height: pixel_height,
                        stride_bytes: pixel_width as usize * 4,
                        rgba8_premul: &mut pixels,
                    };
                    let _ = renderer.render_into(PREVIEW_TIME_MS, None, &mut surface);
                }
            }
        }
        let bgra = composite_on_checker(&pixels, pixel_width, pixel_height, scale);
        let buffer = RgbaImage::from_raw(pixel_width, pixel_height, bgra)?;
        Some(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preview_script_centres_the_style_and_keeps_its_fields() {
        let style = StyleValues {
            name: b"Sign".to_vec(),
            fontname: b"Noto Sans".to_vec(),
            fontsize: b"40".to_vec(),
            alignment: b"8".to_vec(),
            ..StyleValues::default()
        };
        let script =
            String::from_utf8(style_preview_script(&style, "光 Hikari", 640, 116)).unwrap();
        assert!(script.contains("PlayResX: 640\r\nPlayResY: 116\r\n"));
        assert!(script.contains("WrapStyle: 2\r\n"));
        let style_line = script.lines().find(|l| l.starts_with("Style: ")).unwrap();
        let fields: Vec<&str> = style_line["Style: ".len()..].split(',').collect();
        assert_eq!(fields.len(), 23);
        assert_eq!(&fields[..3], ["Sign", "Noto Sans", "40"]);
        assert_eq!(fields[18], "5");
        assert!(
            script
                .ends_with("Dialogue: 0,0:00:00.00,1:01:26.00,Sign,,0000,0000,0000,,光 Hikari\r\n")
        );
    }
}
