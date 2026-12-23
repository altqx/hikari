use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, App, Bounds, Context, Corners, ElementId, IntoElement, Pixels, RenderImage, Size,
    Styled as _, Subscription, Window, canvas, px,
};
use hikari_seams::{
    FontEnvironment, MemoryFont, SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus,
    SubtitleRenderer, SubtitleRendererFactory, SubtitleSurface,
};
use hikari_subtitle::{StyleValues, style_raw_fields};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::seams_adapters::{MediaSessionChanged, MediaSessionHandle, ServiceRegistryGlobal};

const CHECKER_DARK: [u8; 3] = [0x43, 0x43, 0x43];
const CHECKER_LIGHT: [u8; 3] = [0x62, 0x62, 0x62];
const CHECKER_SQUARE: f32 = 10.0;
const PREVIEW_TIME_MS: i64 = 1000;

/// Builds the one-line ASS script qt-final's `renderStylePreview` draws: the style centred
/// (`\an5`) on a `width`×`height` canvas, with `WrapStyle: 2` so the sample never wraps.
fn style_preview_script(style: &StyleValues, text: &str, width: u32, height: u32) -> Vec<u8> {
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
fn composite_on_checker(rgba_premul: &[u8], width: u32, height: u32, scale: f32) -> Vec<u8> {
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

/// Text drawn in a style by [`style_preview`].
#[derive(Clone, Debug, PartialEq)]
pub struct StyleSample {
    pub style: StyleValues,
    /// ASS text, so a caller with plain text escapes it first.
    pub text: String,
    /// Shrinks text wider than the preview without this much room at each side.
    pub fit_margin: Option<u32>,
}

/// `sample` over a checkerboard, filling its parent, drawn by the subtitle renderer with the fonts
/// the active window's video uses. Drawing runs in the background and the last picture stays until
/// the next one is ready.
pub fn style_preview(
    id: impl Into<ElementId>,
    sample: StyleSample,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(id, cx, |_, cx| PreviewState::new(cx));
    let shown = state.clone();
    canvas(
        move |bounds, window, cx| {
            let scale = window.scale_factor();
            state.update(cx, |state, cx| {
                state.request(sample, bounds.size, scale, cx)
            });
        },
        move |bounds, _, window, cx| {
            let Some((image, size)) = shown.read(cx).picture.clone() else {
                return;
            };
            let image_bounds = Bounds::centered_at(bounds.center(), size);
            let _ = window.paint_image(bounds, image_bounds, Corners::default(), image, 0, false);
        },
    )
    .absolute()
    .inset_0()
    .into_any_element()
}

#[derive(Clone, Debug, PartialEq)]
struct Request {
    sample: StyleSample,
    width: u32,
    height: u32,
    scale: f32,
    fonts_generation: u64,
}

type SharedRenderer = Arc<Mutex<Option<Box<dyn SubtitleRenderer>>>>;

struct PreviewState {
    wanted: Option<Request>,
    drawn: Option<Request>,
    drawing: bool,
    picture: Option<(Arc<RenderImage>, Size<Pixels>)>,
    renderer: SharedRenderer,
    _fonts: Option<Subscription>,
}

impl PreviewState {
    fn new(cx: &mut Context<Self>) -> Self {
        let media = cx.try_global::<MediaSessionHandle>().map(|m| m.0.clone());
        Self {
            wanted: None,
            drawn: None,
            drawing: false,
            picture: None,
            renderer: SharedRenderer::default(),
            _fonts: media.map(|media| {
                cx.subscribe(&media, |_, _, change: &MediaSessionChanged, cx| {
                    if change.fonts_changed {
                        cx.notify();
                    }
                })
            }),
        }
    }

    fn request(
        &mut self,
        sample: StyleSample,
        size: Size<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let (width, height) = (f32::from(size.width) as u32, f32::from(size.height) as u32);
        if width == 0 || height == 0 {
            return;
        }
        self.wanted = Some(Request {
            sample,
            width,
            height,
            scale: scale.max(1.0),
            fonts_generation: font_environment(cx).generation,
        });
        self.draw_wanted(cx);
    }

    fn draw_wanted(&mut self, cx: &mut Context<Self>) {
        if self.drawing || self.wanted == self.drawn {
            return;
        }
        let Some(request) = self.wanted.clone() else {
            return;
        };
        let Some(factory) = cx
            .try_global::<ServiceRegistryGlobal>()
            .map(|services| Arc::clone(services.subtitle_renderer()))
        else {
            return;
        };
        self.drawing = true;
        self.drawn = Some(request.clone());
        let renderer = Arc::clone(&self.renderer);
        let fonts = font_environment(cx).memory_fonts;
        let size = gpui::size(px(request.width as f32), px(request.height as f32));
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move { draw(&request, &fonts, factory.as_ref(), &renderer) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.drawing = false;
                let next = image.map(|image| (image, size));
                if let Some((old, _)) = std::mem::replace(&mut this.picture, next) {
                    cx.drop_image(old, None);
                }
                this.draw_wanted(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

fn font_environment(cx: &App) -> FontEnvironment {
    cx.try_global::<MediaSessionHandle>()
        .map(|media| media.0.read(cx).font_environment().clone())
        .unwrap_or_default()
}

fn draw(
    request: &Request,
    fonts: &[MemoryFont],
    factory: &dyn SubtitleRendererFactory,
    renderer: &SharedRenderer,
) -> Option<Arc<RenderImage>> {
    let to_pixels = |logical: u32| ((logical as f32 * request.scale).round() as u32).max(1);
    let (width, height) = (to_pixels(request.width), to_pixels(request.height));
    let mut pixels = vec![0u8; width as usize * height as usize * 4];
    if !factory.is_noop() {
        let mut slot = renderer.lock().ok()?;
        if slot.is_none() {
            *slot = factory.create().ok();
        }
        if let Some(renderer) = slot.as_mut() {
            renderer.clear_memory_fonts();
            for font in fonts {
                renderer.add_memory_font(&font.name, &font.bytes);
            }
            let cfg = SubtitleRenderConfig {
                frame_width: request.width,
                frame_height: request.height,
                storage_width: width,
                storage_height: height,
                ..SubtitleRenderConfig::default()
            };
            if renderer.configure(&cfg).is_ok() {
                let mut draw_at = |percent: u32| {
                    pixels.fill(0);
                    let mut surface = SubtitleSurface {
                        width,
                        height,
                        stride_bytes: width as usize * 4,
                        rgba8_premul: &mut pixels,
                    };
                    draw_text(renderer.as_mut(), request, percent, &mut surface)
                };
                let margin = request.sample.fit_margin.map(|m| to_pixels(m * 2));
                match margin.and_then(|margin| width.checked_sub(margin)) {
                    Some(room) if room > 0 => draw_fitting(room, width, &mut draw_at),
                    _ => {
                        draw_at(100);
                    }
                }
            }
        }
    }
    let bgra = composite_on_checker(&pixels, width, height, request.scale);
    let buffer = RgbaImage::from_raw(width, height, bgra)?;
    Some(Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])))
}

/// Draws at 100 %, or smaller so that the drawn text is at most `room` wide.
fn draw_fitting(room: u32, width: u32, draw_at: &mut dyn FnMut(u32) -> Option<SubtitleDirtyRect>) {
    let mut percent = 100;
    while let Some(drawn) = draw_at(percent) {
        let cut_off = drawn.x == 0 || drawn.x + drawn.width >= width;
        if cut_off && percent > 4 {
            percent /= 4;
            continue;
        }
        let fitting = (percent * room / drawn.width.max(1)).clamp(1, 100);
        if fitting != percent {
            draw_at(fitting);
        }
        return;
    }
}

fn draw_text(
    renderer: &mut dyn SubtitleRenderer,
    request: &Request,
    percent: u32,
    surface: &mut SubtitleSurface<'_>,
) -> Option<SubtitleDirtyRect> {
    let StyleSample { style, text, .. } = &request.sample;
    let script = if percent == 100 {
        style_preview_script(style, text, request.width, request.height)
    } else {
        let scaled = StyleValues {
            scale_x: percent.to_string().into_bytes(),
            scale_y: percent.to_string().into_bytes(),
            ..style.clone()
        };
        style_preview_script(&scaled, text, request.width, request.height)
    };
    renderer.set_script(&script).ok()?;
    match renderer.render_into(PREVIEW_TIME_MS, None, surface).ok()? {
        SubtitleRenderStatus::Rendered { drawn_bounds, .. } => Some(drawn_bounds),
        _ => None,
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

    #[test]
    fn a_wide_sample_shrinks_until_it_fits_and_a_narrow_one_stays() {
        let fit = |natural_width: u32| {
            let mut drawn = Vec::new();
            draw_fitting(300, 500, &mut |percent| {
                drawn.push(percent);
                let width = (natural_width * percent / 100).min(500);
                Some(SubtitleDirtyRect {
                    x: (500 - width) / 2,
                    y: 0,
                    width,
                    height: 10,
                })
            });
            drawn
        };
        assert_eq!(fit(200), [100]);
        assert_eq!(fit(400), [100, 75]);
        assert_eq!(fit(1200), [100, 25]);
        assert_eq!(fit(1600), [100, 25, 18]);
    }
}
