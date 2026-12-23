use std::sync::{Arc, Mutex};

use gpui::{
    AnyElement, App, Bounds, Context, Corners, Div, ElementId, Entity, IntoElement,
    ParentElement as _, Pixels, RenderImage, Size, Styled as _, Subscription, Window, canvas, div,
    point, px, size,
};
use hikari_seams::{
    FontEnvironment, MemoryFont, SubtitleDirtyRect, SubtitleRenderConfig, SubtitleRenderStatus,
    SubtitleRenderer, SubtitleRendererFactory, SubtitleSurface,
};
use hikari_settings::{WindowId, ids};
use hikari_subtitle::{StyleValues, style_raw_fields};
use image::{Frame, RgbaImage};
use smallvec::smallvec;

use crate::seams_adapters::{MediaSessionChanged, MediaSessionHandle, ServiceRegistryGlobal};
use crate::video_still::StillPicture;
use crate::{LocaleDirectionExt as _, SettingsHandle, program_direction};

const CHECKER_DARK: [u8; 3] = [0x43, 0x43, 0x43];
const CHECKER_LIGHT: [u8; 3] = [0x62, 0x62, 0x62];
const CHECKER_SQUARE: f32 = 10.0;
const PREVIEW_TIME_MS: i64 = 1000;

/// Builds the one-line ASS script qt-final's `renderStylePreview` draws: the style centred
/// (`\an5`) on a `width`×`height` canvas, with `WrapStyle: 2` so the sample never wraps.
fn style_preview_script(style: &StyleValues, text: &str, width: u32, height: u32) -> Vec<u8> {
    let mut centred = style.clone();
    centred.alignment = b"5".to_vec();
    let mut out = format!(
        "[Script Info]\r\nPlayResX: {width}\r\nPlayResY: {height}\r\nScaledBorderAndShadow: Yes\r\n\
         ScriptType: v4.00+\r\nWrapStyle: 2\r\n"
    )
    .into_bytes();
    push_style_and_line(&mut out, &centred, text);
    out
}

/// qt-final's `renderStyleOnFrame` script: the style where it is in the file's own coordinates.
fn style_on_video_script(style: &StyleValues, text: &str, backdrop: &VideoBackdrop) -> Vec<u8> {
    let mut out = b"[Script Info]\r\nScriptType: v4.00+\r\n".to_vec();
    for (key, value) in &backdrop.script_info {
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(b": ");
        out.extend_from_slice(value);
        out.extend_from_slice(b"\r\n");
    }
    push_style_and_line(&mut out, style, text);
    out
}

fn push_style_and_line(out: &mut Vec<u8>, style: &StyleValues, text: &str) {
    let fields = style_raw_fields(style);
    out.extend_from_slice(
        b"[V4+ Styles]\r\nFormat: Name, Fontname, Fontsize, \
          PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, \
          ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, \
          MarginV, Encoding\r\nStyle: ",
    );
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
    out.extend_from_slice(&style.name);
    out.extend_from_slice(b",,0000,0000,0000,,");
    out.extend_from_slice(text.as_bytes());
    out.extend_from_slice(b"\r\n");
}

/// Where a box of `size` starts so that it has `centre` in its middle, or as near as `whole` allows.
fn box_start(centre: u32, size: u32, whole: u32) -> u32 {
    centre
        .saturating_sub(size / 2)
        .min(whole.saturating_sub(size))
}

/// The part of the darkened video around the drawn text as BGRA bytes, and where the text is in it.
fn composite_on_video(
    rgba_premul: &[u8],
    drawn: Option<SubtitleDirtyRect>,
    video: &StillPicture,
    width: u32,
    height: u32,
) -> (Vec<u8>, Option<SubtitleDirtyRect>) {
    let (centre_x, centre_y) = drawn.map_or((video.width / 2, video.height / 2), |d| {
        (d.x + d.width / 2, d.y + d.height / 2)
    });
    let left = box_start(centre_x, width, video.width);
    let top = box_start(centre_y, height, video.height);
    let (shown_width, shown_height) = (width.min(video.width), height.min(video.height));
    let (inset_x, inset_y) = ((width - shown_width) / 2, (height - shown_height) / 2);

    let mut out = [0, 0, 0, 255].repeat(width as usize * height as usize);
    for y in 0..shown_height {
        for x in 0..shown_width {
            let from = (top + y) as usize * video.width as usize + (left + x) as usize;
            let to = ((inset_y + y) as usize * width as usize + (inset_x + x) as usize) * 4;
            let (over, below) = (&rgba_premul[from * 4..][..4], &video.rgb[from * 3..][..3]);
            let shows_through = 255 - u32::from(over[3]);
            for channel in 0..3 {
                let dark = (u32::from(below[channel]) * 4 + 2) / 5;
                let mixed = u32::from(over[channel]) + (dark * shows_through + 127) / 255;
                out[to + 2 - channel] = mixed.min(255) as u8;
            }
        }
    }
    let text = drawn.and_then(|drawn| {
        let clip = |from: u32, length: u32, start: u32, shown: u32| {
            let first = from.max(start);
            let last = (from + length).min(start + shown);
            (last > first).then(|| (first - start, last - first))
        };
        let (x, text_width) = clip(drawn.x, drawn.width, left, shown_width)?;
        let (y, text_height) = clip(drawn.y, drawn.height, top, shown_height)?;
        Some(SubtitleDirtyRect {
            x: inset_x + x,
            y: inset_y + y,
            width: text_width,
            height: text_height,
        })
    });
    (out, text)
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

/// The video picture a style is shown on, with the file's own script size and layout.
#[derive(Clone)]
pub struct VideoBackdrop {
    pub picture: Arc<StillPicture>,
    pub script_info: Vec<(&'static str, Vec<u8>)>,
}

impl PartialEq for VideoBackdrop {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.picture, &other.picture) && self.script_info == other.script_info
    }
}

/// A label for [`style_preview_on_video`] and the size it has.
pub struct PreviewChip {
    pub label: Div,
    pub size: Size<Pixels>,
}

const CHIP_MARGIN: Pixels = px(6.0);

/// `sample` where it is on the video, one video pixel a pixel. `chip` is in the bottom corner, or
/// in the top one when the text is there.
pub fn style_preview_on_video(
    id: impl Into<ElementId>,
    sample: StyleSample,
    backdrop: VideoBackdrop,
    chip: PreviewChip,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let state = window.use_keyed_state(id, cx, |_, cx| PreviewState::new(cx));
    let covered = state.read(cx).picture.as_ref().is_some_and(|picture| {
        picture.text.is_some_and(|text| {
            text.right() > picture.size.width - chip.size.width - CHIP_MARGIN
                && text.bottom() > picture.size.height - chip.size.height - CHIP_MARGIN
        })
    });
    let chip = chip
        .label
        .absolute()
        .end_for(program_direction(cx), CHIP_MARGIN);
    let chip = if covered {
        chip.top(CHIP_MARGIN)
    } else {
        chip.bottom(CHIP_MARGIN)
    };
    div()
        .absolute()
        .inset_0()
        .child(preview_canvas(state, sample, Some(backdrop)))
        .child(chip)
        .into_any_element()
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
    preview_canvas(state, sample, None)
}

fn preview_canvas(
    state: Entity<PreviewState>,
    sample: StyleSample,
    backdrop: Option<VideoBackdrop>,
) -> AnyElement {
    let shown = state.clone();
    canvas(
        move |bounds, window, cx| {
            let scale = window.scale_factor();
            state.update(cx, |state, cx| {
                state.request(sample, backdrop, bounds.size, scale, cx)
            });
        },
        move |bounds, _, window, cx| {
            let Some(picture) = shown.read(cx).picture.as_ref() else {
                return;
            };
            let image_bounds = Bounds::centered_at(bounds.center(), picture.size);
            let image = picture.image.clone();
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
    backdrop: Option<VideoBackdrop>,
    width: u32,
    height: u32,
    scale: f32,
    fonts_generation: u64,
}

type SharedRenderer = Arc<Mutex<Option<Box<dyn SubtitleRenderer>>>>;

struct DrawnPreview {
    image: Arc<RenderImage>,
    size: Size<Pixels>,
    text: Option<Bounds<Pixels>>,
}

struct PreviewState {
    wanted: Option<Request>,
    drawn: Option<Request>,
    drawing: bool,
    picture: Option<DrawnPreview>,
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
        backdrop: Option<VideoBackdrop>,
        size: Size<Pixels>,
        scale: f32,
        cx: &mut Context<Self>,
    ) {
        let (width, height) = (f32::from(size.width) as u32, f32::from(size.height) as u32);
        if width == 0 || height == 0 {
            return;
        }
        let scale = if backdrop.is_none() || draws_at_screen_size(cx) {
            scale.max(1.0)
        } else {
            1.0
        };
        self.wanted = Some(Request {
            sample,
            backdrop,
            width,
            height,
            scale,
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
        cx.spawn(async move |this, cx| {
            let image = cx
                .background_executor()
                .spawn(async move { draw(&request, &fonts, factory.as_ref(), &renderer) })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.drawing = false;
                if let Some(old) = std::mem::replace(&mut this.picture, image) {
                    cx.drop_image(old.image, None);
                }
                this.draw_wanted(cx);
                cx.notify();
            });
        })
        .detach();
    }
}

fn draws_at_screen_size(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        let settings = settings.0.read(cx);
        settings.integer(ids::VIDEO_PREVIEW_SUBTITLES_AT, WindowId(0)) != 0
    })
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
) -> Option<DrawnPreview> {
    let to_pixels = |logical: u32| ((logical as f32 * request.scale).round() as u32).max(1);
    let (width, height) = (to_pixels(request.width), to_pixels(request.height));
    let video = request.backdrop.as_ref().map(|b| b.picture.as_ref());
    let video_size = video.map(|video| (video.width, video.height));
    let (canvas_width, canvas_height) = video_size.unwrap_or((width, height));
    let (frame_width, frame_height) = video_size.unwrap_or((request.width, request.height));
    let mut drawn = None;
    let mut pixels = vec![0u8; canvas_width as usize * canvas_height as usize * 4];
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
                frame_width,
                frame_height,
                storage_width: canvas_width,
                storage_height: canvas_height,
                ..SubtitleRenderConfig::default()
            };
            if renderer.configure(&cfg).is_ok() {
                let mut draw_at = |percent: u32| {
                    pixels.fill(0);
                    let mut surface = SubtitleSurface {
                        width: canvas_width,
                        height: canvas_height,
                        stride_bytes: canvas_width as usize * 4,
                        rgba8_premul: &mut pixels,
                    };
                    draw_text(renderer.as_mut(), request, percent, &mut surface)
                };
                let margin = request.sample.fit_margin.map(|m| to_pixels(m * 2));
                match margin.and_then(|margin| width.checked_sub(margin)) {
                    Some(room) if room > 0 => draw_fitting(room, width, &mut draw_at),
                    _ => drawn = draw_at(100),
                }
            }
        }
    }
    let (bgra, text) = match video {
        Some(video) => composite_on_video(&pixels, drawn, video, width, height),
        None => {
            let bgra = composite_on_checker(&pixels, width, height, request.scale);
            (bgra, None)
        }
    };
    let buffer = RgbaImage::from_raw(width, height, bgra)?;
    let logical = |pixels: u32| px(pixels as f32 / request.scale);
    Some(DrawnPreview {
        image: Arc::new(RenderImage::new(smallvec![Frame::new(buffer)])),
        size: size(px(request.width as f32), px(request.height as f32)),
        text: text.map(|text| {
            Bounds::new(
                point(logical(text.x), logical(text.y)),
                size(logical(text.width), logical(text.height)),
            )
        }),
    })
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
    let script = if let Some(backdrop) = &request.backdrop {
        style_on_video_script(style, text, backdrop)
    } else if percent == 100 {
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
    fn the_box_follows_the_text_and_stays_inside_the_video() {
        let video = StillPicture {
            width: 40,
            height: 20,
            rgb: vec![100; 40 * 20 * 3],
        };
        let mut over = vec![0; 40 * 20 * 4];
        let last = over.len() - 4;
        over[last..].fill(255);
        let corner = SubtitleDirtyRect {
            x: 38,
            y: 18,
            width: 2,
            height: 2,
        };
        let (picture, text) = composite_on_video(&over, Some(corner), &video, 10, 6);
        assert_eq!(picture[..4], [80, 80, 80, 255], "the darkened video");
        assert_eq!(picture[picture.len() - 4..], [255; 4], "the text");
        assert_eq!(
            text,
            Some(SubtitleDirtyRect {
                x: 8,
                y: 4,
                ..corner
            })
        );

        let (wide, _) = composite_on_video(&over, None, &video, 60, 6);
        assert_eq!(wide[..4], [0, 0, 0, 255], "black beside a narrow video");
        assert_eq!(wide[10 * 4..][..4], [80, 80, 80, 255]);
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
