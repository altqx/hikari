use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    App, Bounds, Corners, FontWeight, Hsla, PathBuilder, Pixels, Point, RenderImage, SharedString,
    TextAlign, TextRun, Window, fill, point, px, size,
};
use hikari_audio_core::{
    AudioDisplayOptions, AudioShape, AudioShapeAlign, AudioShapeFont, AudioShapeKind,
};
use hikari_theme::{Colour, ResolvedTheme, ThemeRole};

pub fn apply_theme_audio_colours(theme: &ResolvedTheme, out: &mut AudioDisplayOptions) {
    let audio = &theme.content.audio;
    out.background = audio.background.0;
    out.line_start = audio.line_start.0;
    out.line_end = audio.line_end.0;
    out.inactive_boundary = audio.inactive_boundary.0;
    out.cursor = audio.cursor.0;
    out.second_boundaries = audio.second_boundaries.0;
    out.keyframe = audio.keyframe.0;
    if let Some(sel) = audio.selection_background {
        out.selection_background = sel.0;
    }
    if let Some(sel_mod) = audio.selection_modified {
        out.selection_modified = sel_mod.0;
    }
    out.inactive_background = audio.inactive_background.0;
    out.waveform = audio.waveform.0;
    out.waveform_inactive = audio.waveform_inactive.0;
    out.waveform_modified = audio.waveform_modified.0;
    if let Some(sel_wave) = audio.waveform_selected {
        out.waveform_selected = sel_wave.0;
    }
    out.timescale_background = audio.timescale_background.0;
    out.timescale_text = audio.timescale_text.0;
    out.spectrum_background = audio.spectrum_background.0;
    out.spectrum_echo = audio.spectrum_echo.0;
    out.spectrum_inner = audio.spectrum_inner.0;
    out.line_boundary_mark = audio.line_boundary_mark.0;
    out.syllable_boundaries = audio.syllable_boundaries.0;
    out.syllable_text = audio.syllable_text.0;
    out.syllable_box = theme.roles.get(ThemeRole::Panel).0;
    out.syllable_label = theme.roles.get(ThemeRole::Text).0;
    out.syllable_done = theme.roles.get(ThemeRole::Muted).0;
    out.current_syllable = theme.roles.get(ThemeRole::Select).0;
    out.current_syllable_edge = theme.roles.get(ThemeRole::Accent).0;
}

pub fn paint_spectrum_tiles(
    window: &mut Window,
    bounds: Bounds<Pixels>,
    top_offset: f32,
    band_height: f32,
    tiles: &[(f32, f32, Arc<RenderImage>)],
) {
    if !band_height.is_finite() || band_height <= 0.0 || !top_offset.is_finite() || tiles.is_empty()
    {
        return;
    }
    let origin = bounds.origin;
    let clip = Bounds::new(
        point(origin.x, origin.y + px(top_offset)),
        size(bounds.size.width, px(band_height)),
    );
    for (rel_x, tile_w, img) in tiles {
        let tile_bounds = Bounds::new(
            point(origin.x + px(*rel_x), origin.y + px(top_offset)),
            size(px(*tile_w), px(band_height)),
        );
        let _ = window.paint_image(
            clip,
            tile_bounds,
            Corners::all(px(0.0)),
            Arc::clone(img),
            0,
            false,
        );
    }
}

const BASE_FONT_PT: f32 = 9.0;
const LINE_HEIGHT_FACTOR: f32 = 1.25;

fn points_to_px(points: f32) -> f32 {
    points * 4.0 / 3.0
}

fn shape_font(font: AudioShapeFont) -> (f32, FontWeight) {
    match font {
        AudioShapeFont::Scale => (points_to_px(BASE_FONT_PT - 1.0), FontWeight::NORMAL),
        AudioShapeFont::Cursor => (points_to_px(BASE_FONT_PT + 3.0), FontWeight::BOLD),
        AudioShapeFont::Label => (points_to_px(BASE_FONT_PT + 1.0), FontWeight::BOLD),
        AudioShapeFont::Syllable => (12.0, FontWeight::NORMAL),
        AudioShapeFont::CurrentSyllable => (12.0, FontWeight::SEMIBOLD),
    }
}

pub(crate) type TextWidth = Rc<dyn Fn(AudioShapeFont, &str) -> i32>;

pub(crate) fn audio_text_width(window: &Window) -> TextWidth {
    let text_system = Arc::clone(window.text_system());
    let base = window.text_style().font();
    Rc::new(move |role, text| {
        let (size, weight) = shape_font(role);
        let mut font = base.clone();
        font.weight = weight;
        let run = TextRun {
            len: text.len(),
            font,
            ..TextRun::default()
        };
        let text = SharedString::from(text.to_owned());
        let line = text_system.shape_line(text, px(size), &[run], None);
        f32::from(line.width).round() as i32
    })
}

fn paint_text(window: &mut Window, cx: &mut App, origin: Point<Pixels>, shape: &AudioShape) {
    if shape.text.is_empty() {
        return;
    }
    let (font_px, weight) = shape_font(shape.font);
    let mut font = window.text_style().font();
    font.weight = weight;
    let text = SharedString::from(shape.text.clone());
    let shaped = |window: &mut Window, color: Hsla| {
        window.text_system().shape_line(
            text.clone(),
            px(font_px),
            &[TextRun {
                len: text.len(),
                font: font.clone(),
                color,
                ..Default::default()
            }],
            None,
        )
    };
    let line = shaped(window, Colour(shape.colour).to_gpui_rgba().into());
    let width = f32::from(line.width);
    let height = font_px * LINE_HEIGHT_FACTOR;
    let mut x = shape.x1;
    let mut y = shape.y1;
    if shape.align != AudioShapeAlign::TopLeft {
        x = shape.x1 + (shape.x2 - shape.x1 - width) / 2.0;
    }
    if shape.font == AudioShapeFont::Scale && shape.align == AudioShapeAlign::TopCenter {
        x = x.max(0.0);
    }
    if shape.align == AudioShapeAlign::Center {
        y = shape.y1 + (shape.y2 - shape.y1 - height) / 2.0;
    }
    let at = point(origin.x + px(x.round()), origin.y + px(y.round()));
    if shape.outlined {
        let outline = shaped(window, gpui::black());
        for dy in -1..=1 {
            for dx in -1..=1 {
                if dx != 0 || dy != 0 {
                    let offset = point(at.x + px(dx as f32), at.y + px(dy as f32));
                    let _ = outline.paint(offset, px(height), TextAlign::Left, None, window, cx);
                }
            }
        }
    }
    let _ = line.paint(at, px(height), TextAlign::Left, None, window, cx);
}

pub fn paint_audio_shapes(
    window: &mut Window,
    cx: &mut App,
    bounds: Bounds<Pixels>,
    shapes: &[AudioShape],
) {
    let origin = bounds.origin;
    for shape in shapes {
        if !shape.x1.is_finite()
            || !shape.y1.is_finite()
            || !shape.x2.is_finite()
            || !shape.y2.is_finite()
        {
            continue;
        }
        let colour = Colour(shape.colour).to_gpui_rgba();
        match shape.kind {
            AudioShapeKind::Fill => {
                let left = shape.x1.min(shape.x2);
                let top = shape.y1.min(shape.y2);
                let w = (shape.x2 - shape.x1).abs().max(1.0);
                let h = (shape.y2 - shape.y1).abs().max(1.0);
                let rect = Bounds::new(
                    point(origin.x + px(left), origin.y + px(top)),
                    size(px(w), px(h)),
                );
                window.paint_quad(fill(rect, colour));
            }
            AudioShapeKind::Line => {
                let stroke = shape.width.max(1.0);
                if (shape.x1 - shape.x2).abs() < 0.01 {
                    let top = shape.y1.min(shape.y2);
                    let h = (shape.y2 - shape.y1).abs().max(1.0);
                    let rect = Bounds::new(
                        point(origin.x + px(shape.x1 - stroke * 0.5), origin.y + px(top)),
                        size(px(stroke), px(h)),
                    );
                    window.paint_quad(fill(rect, colour));
                } else if (shape.y1 - shape.y2).abs() < 0.01 {
                    let left = shape.x1.min(shape.x2);
                    let w = (shape.x2 - shape.x1).abs().max(1.0);
                    let rect = Bounds::new(
                        point(origin.x + px(left), origin.y + px(shape.y1 - stroke * 0.5)),
                        size(px(w), px(stroke)),
                    );
                    window.paint_quad(fill(rect, colour));
                } else {
                    let mut builder = PathBuilder::stroke(px(stroke));
                    builder.move_to(point(origin.x + px(shape.x1), origin.y + px(shape.y1)));
                    builder.line_to(point(origin.x + px(shape.x2), origin.y + px(shape.y2)));
                    if let Ok(path) = builder.build() {
                        window.paint_path(path, colour);
                    }
                }
            }
            AudioShapeKind::Triangle => {
                if !shape.x3.is_finite() || !shape.y3.is_finite() {
                    continue;
                }
                let mut builder = PathBuilder::fill();
                builder.add_polygon(
                    &[
                        point(origin.x + px(shape.x1), origin.y + px(shape.y1)),
                        point(origin.x + px(shape.x2), origin.y + px(shape.y2)),
                        point(origin.x + px(shape.x3), origin.y + px(shape.y3)),
                    ],
                    true,
                );
                if let Ok(path) = builder.build() {
                    window.paint_path(path, colour);
                }
            }
            AudioShapeKind::Text => paint_text(window, cx, origin, shape),
            AudioShapeKind::Image => {}
        }
    }
}
