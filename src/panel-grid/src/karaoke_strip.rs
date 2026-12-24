use std::collections::HashMap;
use std::sync::Arc;

use gpui::{
    App, Bounds, ContentMask, Corners, Pixels, ShapedLine, TextAlign, Window, point, px, size,
};
use hikari_grid_core::StripSyllable;
use hikari_subtitle::LineId;
use hikari_theme::{Colour, IconBridge};

use crate::colors::{GridPalette, colour_to_hsla};

pub(crate) const KARAOKE_GUTTER: f32 = 16.0;
const PIXELS_PER_SECOND: f32 = 100.0;
const BOX_GAP: f32 = 1.0;
const WORD_GAP: f32 = 4.0;
const TEXT_PAD: f32 = 3.0;
const MIN_BOX_WIDTH: f32 = 4.0;
const BOX_MARGIN_Y: f32 = 3.0;
const MAX_KEPT_ROWS: usize = 512;

/// Offset and width of each syllable's box: its share of the time, but never less than its text needs.
fn strip_boxes(syllables: &[StripSyllable], text_widths: &[f32], room: f32) -> Vec<(f32, f32)> {
    let least: Vec<f32> = text_widths
        .iter()
        .map(|&width| {
            if width > 0.0 {
                width.ceil() + 2.0 * TEXT_PAD
            } else {
                MIN_BOX_WIDTH
            }
        })
        .collect();
    let gap_after = |syllable: &StripSyllable| {
        if syllable.word_break_after {
            WORD_GAP
        } else {
            BOX_GAP
        }
    };
    let gaps: f32 = syllables.iter().map(gap_after).sum();
    let least_total: f32 = least.iter().sum();
    let time_total: f32 = syllables.iter().map(|s| s.duration_ms as f32).sum();
    let total = (time_total / 1000.0 * PIXELS_PER_SECOND)
        .min(room - gaps)
        .max(least_total);

    let mut at_least = vec![false; syllables.len()];
    let scale = loop {
        let (mut left, mut time) = (total, time_total);
        for (i, syllable) in syllables.iter().enumerate() {
            if at_least[i] {
                left -= least[i];
                time -= syllable.duration_ms as f32;
            }
        }
        let scale = if time > 0.0 { left / time } else { 0.0 };
        let mut settled = true;
        for (i, syllable) in syllables.iter().enumerate() {
            if !at_least[i] && syllable.duration_ms as f32 * scale < least[i] {
                at_least[i] = true;
                settled = false;
            }
        }
        if settled {
            break scale;
        }
    };

    let mut x = 0.0;
    syllables
        .iter()
        .enumerate()
        .map(|(i, syllable)| {
            let width = if at_least[i] {
                least[i]
            } else {
                syllable.duration_ms as f32 * scale
            };
            let left = x;
            x += width + gap_after(syllable);
            (left, width)
        })
        .collect()
}

/// The shaped syllables of the karaoke rows shown so far.
#[derive(Default)]
pub(crate) struct StripCache {
    look: u64,
    rows: HashMap<LineId, (Vec<StripSyllable>, Arc<Vec<ShapedLine>>)>,
}

impl StripCache {
    pub(crate) fn clear(&mut self) {
        self.rows.clear();
    }

    pub(crate) fn strip(
        &mut self,
        line: LineId,
        syllables: &[StripSyllable],
        look: u64,
        room: f32,
        shape: impl Fn(&str) -> ShapedLine,
    ) -> KaraokeStrip {
        if self.look != look || self.rows.len() >= MAX_KEPT_ROWS {
            self.rows.clear();
            self.look = look;
        }
        let is_known = |(known, _): &(Vec<StripSyllable>, _)| known == syllables;
        if !self.rows.get(&line).is_some_and(is_known) {
            let shaped = syllables.iter().map(|syllable| match syllable.text.trim() {
                "" => ShapedLine::default(),
                text => shape(text),
            });
            let texts = Arc::new(shaped.collect());
            self.rows.insert(line, (syllables.to_vec(), texts));
        }
        let texts = &self.rows[&line].1;
        let widths: Vec<f32> = texts.iter().map(|text| f32::from(text.width)).collect();
        KaraokeStrip {
            boxes: strip_boxes(syllables, &widths, room),
            texts: Arc::clone(texts),
        }
    }
}

pub(crate) struct KaraokeStrip {
    boxes: Vec<(f32, f32)>,
    texts: Arc<Vec<ShapedLine>>,
}

impl KaraokeStrip {
    pub(crate) fn paint(
        &self,
        area: Bounds<Pixels>,
        palette: &GridPalette,
        window: &mut Window,
        cx: &mut App,
    ) {
        let edge = px(if palette.is_high_contrast { 1.0 } else { 0.0 });
        let height = area.size.height - px(2.0 * BOX_MARGIN_Y);
        window.with_content_mask(Some(ContentMask { bounds: area }), |window| {
            for (&(x, width), text) in self.boxes.iter().zip(self.texts.iter()) {
                let left = area.origin.x + px(x);
                if left > area.right() {
                    break;
                }
                window.paint_quad(gpui::quad(
                    Bounds::new(
                        point(left, area.origin.y + px(BOX_MARGIN_Y)),
                        size(px(width), height),
                    ),
                    px(2.0),
                    colour_to_hsla(palette.raised),
                    edge,
                    colour_to_hsla(palette.line),
                    gpui::BorderStyle::Solid,
                ));
                let inset = (px(width) - text.width) / 2.0;
                let _ = text.paint(
                    point(left + inset, area.origin.y),
                    area.size.height,
                    TextAlign::Left,
                    None,
                    window,
                    cx,
                );
            }
        });
    }
}

pub(crate) const KARAOKE_ICON: &str = "karaoke";

pub(crate) fn source_glyph_box(cell: Bounds<Pixels>, right_inset: f32) -> Bounds<Pixels> {
    let side = px(12.0);
    Bounds::new(
        point(
            cell.right() - px(right_inset) - side,
            cell.origin.y + ((cell.size.height - side) / 2.0).round(),
        ),
        size(side, side),
    )
}

pub(crate) fn paint_source_glyph(
    window: &mut Window,
    cell: Bounds<Pixels>,
    right_inset: f32,
    role: &str,
    ink: Colour,
    cx: &App,
) {
    let bounds = source_glyph_box(cell, right_inset);
    let side = bounds.size.width;
    let icon = IconBridge::try_global(cx)
        .and_then(|icons| icons.render_image_for_window(role, side, ink, ink, false, window));
    if let Some(icon) = icon {
        let _ = window.paint_image(bounds, bounds, Corners::default(), icon, 0, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn syllable(duration_ms: u64, word_break_after: bool) -> StripSyllable {
        StripSyllable {
            text: "la".to_owned(),
            duration_ms,
            word_break_after,
        }
    }

    #[test]
    fn syllable_boxes_share_the_time_but_always_fit_their_text() {
        let syllables = [
            syllable(100, false),
            syllable(900, true),
            syllable(1000, false),
        ];
        let widths = [14.0, 14.0, 14.0];

        let boxes = strip_boxes(&syllables, &widths, 500.0);
        assert_eq!(boxes[0], (0.0, 20.0));
        assert_eq!(boxes[1].0, 20.0 + BOX_GAP);
        assert!((boxes[1].1 / boxes[2].1 - 0.9).abs() < 0.001);
        assert_eq!(boxes[2].0, boxes[1].0 + boxes[1].1 + WORD_GAP);
        let shown: f32 = boxes.iter().map(|(_, width)| width).sum();
        assert!((shown - 200.0).abs() < 0.01);

        let narrow = strip_boxes(&syllables, &widths, 100.0);
        assert!(narrow[2].0 + narrow[2].1 <= 100.0);
        let too_narrow = strip_boxes(&syllables, &widths, 30.0);
        assert!(too_narrow.iter().all(|&(_, width)| width >= 20.0));
    }
}
