use std::collections::HashSet;

use gpui::{Bounds, Pixels, point, px, size};
use hikari_grid_core::{
    LineFilterModel, LineTableModel, MinimapBucket, MinimapExternalMarks, MinimapProjection,
    SourceControlMark, overlapping_rows,
};
use hikari_subtitle::LineId;
use hikari_theme::Colour;

use crate::colors::GridPalette;
use crate::geometry::{
    ColumnLayout, MINIMAP_MIN_PANEL_HEIGHT, MINIMAP_MIN_PANEL_WIDTH, MINIMAP_WIDTH, SCROLLBAR_ROOM,
};

/// Vertical scrollbar presentation mode (#1667, defaults to Minimap).
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
pub enum ScrollbarMode {
    #[default]
    Minimap,
    Standard,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ShownLinesKey {
    structure_gen: u64,
    marks_gen: u64,
    filter_gen: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MinimapLinesKey {
    lines: ShownLinesKey,
    external_gen: u64,
    bucket_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MinimapCacheKey {
    lines: MinimapLinesKey,
    selection_gen: u64,
    frame_gen: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MinimapStripsKey {
    cache_key: Option<MinimapCacheKey>,
    theme_gen: u64,
    track_h_bits: u32,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MinimapStrip {
    pub y_offset: f32,
    pub height: f32,
    pub colour: Colour,
}

#[derive(Debug, Default)]
pub(crate) struct MinimapStrips {
    pub search_hits: Vec<(f32, f32)>,
    pub overlaps: Vec<(f32, f32)>,
    pub body: Vec<MinimapStrip>,
}

/// Cached bucket projection for the Grid minimap scrollbar (#1667).
///
/// Updates lazily only when model generations or height change, avoiding row-by-row scans during repaint.
#[derive(Debug, Default)]
pub struct MinimapState {
    pub mode: ScrollbarMode,
    key: Option<MinimapCacheKey>,
    overlaps: Vec<bool>,
    without_current: MinimapProjection,
    projection: MinimapProjection,
    strips_key: Option<MinimapStripsKey>,
    strips: MinimapStrips,
    external_gen: u64,
    external: MinimapExternalMarks,
    dragging: bool,
    rebuild_count: u64,
}

impl MinimapState {
    pub fn new() -> Self {
        Self::default()
    }

    /// Returns whether the minimap is active at the current panel dimensions; falls back to standard
    /// scrollbar automatically when the panel is too narrow or too short.
    pub fn effective_mode(&self, panel_width: f32, panel_height: f32) -> ScrollbarMode {
        if self.mode == ScrollbarMode::Minimap
            && panel_width >= MINIMAP_MIN_PANEL_WIDTH
            && panel_height >= MINIMAP_MIN_PANEL_HEIGHT
        {
            ScrollbarMode::Minimap
        } else {
            ScrollbarMode::Standard
        }
    }

    pub fn scrollbar_room(&self, panel_width: f32, panel_height: f32) -> f32 {
        match self.effective_mode(panel_width, panel_height) {
            ScrollbarMode::Minimap => MINIMAP_WIDTH,
            ScrollbarMode::Standard => SCROLLBAR_ROOM,
        }
    }

    /// Replaces the marks other panels publish, but keeps the search's.
    pub fn set_external_marks(&mut self, external: MinimapExternalMarks) {
        let search_hits = std::mem::take(&mut self.external.search_hits);
        self.external = MinimapExternalMarks {
            search_hits,
            ..external
        };
        self.external_gen = self.external_gen.wrapping_add(1);
    }

    pub fn set_search_hits(&mut self, lines: HashSet<LineId>) {
        if self.external.search_hits != lines {
            self.external.search_hits = lines;
            self.external_gen = self.external_gen.wrapping_add(1);
        }
    }

    pub fn projection(&self) -> &MinimapProjection {
        &self.projection
    }

    pub fn rebuild_count(&self) -> u64 {
        self.rebuild_count
    }

    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn set_dragging(&mut self, dragging: bool) {
        self.dragging = dragging;
    }

    /// Refreshes the cached bucket projection only if generations or bucket count changed.
    pub fn ensure_synced(
        &mut self,
        model: &LineTableModel,
        filter: &LineFilterModel,
        frame_gen: u64,
        track_height_px: f32,
    ) -> bool {
        let bucket_count = (track_height_px.floor() as usize).clamp(1, 512);
        let lines = ShownLinesKey {
            structure_gen: model.structure_generation(),
            marks_gen: model.minimap_marks_generation(),
            filter_gen: filter.refilter_count(),
        };
        let key = MinimapCacheKey {
            lines: MinimapLinesKey {
                lines,
                external_gen: self.external_gen,
                bucket_count,
            },
            selection_gen: model.selection_generation(),
            frame_gen,
        };
        if self.key == Some(key) {
            return false;
        }
        if self.key.map(|key| key.lines.lines) != Some(lines) {
            self.overlaps = overlapping_rows(model, filter);
        }
        if self.key.map(|key| key.lines) != Some(key.lines) {
            let (external, overlaps) = (&self.external, &self.overlaps);
            self.without_current =
                MinimapProjection::build(model, filter, bucket_count, external, overlaps);
            self.rebuild_count += 1;
        }
        self.projection.clone_from(&self.without_current);
        self.projection.mark_current(model, filter);
        self.key = Some(key);
        self.strips_key = None;
        true
    }

    pub(crate) fn cached_strips(&self) -> &MinimapStrips {
        &self.strips
    }

    pub(crate) fn ensure_strips(
        &mut self,
        palette: &GridPalette,
        theme_gen: u64,
        track_height_px: f32,
    ) {
        let key = MinimapStripsKey {
            cache_key: self.key,
            theme_gen,
            track_h_bits: track_height_px.to_bits(),
        };
        if self.strips_key == Some(key) {
            return;
        }
        self.strips.search_hits.clear();
        self.strips.overlaps.clear();
        self.strips.body.clear();
        let buckets = &self.projection.buckets;
        if !buckets.is_empty() {
            let bh = (track_height_px / (buckets.len() as f32)).max(1.0);
            let edge_h = bh.ceil().max(2.0);
            let body_h = bh.ceil();
            let push_edge = |runs: &mut Vec<(f32, f32)>, y: f32| {
                let end = y + edge_h;
                if let Some(last) = runs.last_mut()
                    && y <= last.0 + last.1 + 0.01
                {
                    last.1 = (end - last.0).max(last.1);
                } else {
                    runs.push((y, edge_h));
                }
            };
            for (idx, bucket) in buckets.iter().enumerate() {
                let y = (idx as f32) * bh;
                if bucket.has_search_hit {
                    push_edge(&mut self.strips.search_hits, y);
                }
                if bucket.has_overlap {
                    push_edge(&mut self.strips.overlaps, y);
                }
                if let Some(colour) = Self::bucket_colour(bucket, palette) {
                    let end = y + body_h;
                    if let Some(last) = self.strips.body.last_mut()
                        && last.colour == colour
                        && y <= last.y_offset + last.height + 0.01
                    {
                        last.height = (end - last.y_offset).max(last.height);
                    } else {
                        self.strips.body.push(MinimapStrip {
                            y_offset: y,
                            height: body_h,
                            colour,
                        });
                    }
                }
            }
        }
        self.strips_key = Some(key);
    }

    /// Maps a local y coordinate inside the vertical track to the target proxy row and scroll offset.
    pub fn scroll_y_for_track_y(
        y: f32,
        track_top: f32,
        track_height: f32,
        layout: &ColumnLayout,
        row_count: usize,
    ) -> (Option<usize>, f32) {
        if track_height <= 0.0 || row_count == 0 {
            return (None, 0.0);
        }
        let frac = ((y - track_top) / track_height).clamp(0.0, 1.0);
        let row = ((frac * (row_count.saturating_sub(1) as f32)).round() as usize)
            .min(row_count.saturating_sub(1));
        let max_scroll = layout.max_scroll_y(row_count);
        let body_h = (layout.viewport_height() - layout.geometry.header_height).max(0.0);
        let centered =
            ((row as f32) * layout.geometry.row_height - body_h * 0.5).clamp(0.0, max_scroll);
        (Some(row), centered)
    }

    /// Returns the slider thumb rectangle inside the vertical minimap/scrollbar track.
    pub fn slider_bounds(
        track_x: f32,
        track_top: f32,
        track_width: f32,
        track_height: f32,
        layout: &ColumnLayout,
        row_count: usize,
    ) -> Bounds<Pixels> {
        let content_h = layout.content_height(row_count).max(1.0);
        let viewport_h = layout.viewport_height().max(1.0);
        let max_scroll = layout.max_scroll_y(row_count).max(1.0);
        let thumb_h = ((viewport_h / content_h) * track_height).clamp(20.0, track_height.max(20.0));
        let frac = (layout.content_y / max_scroll).clamp(0.0, 1.0);
        let thumb_y = track_top + frac * (track_height - thumb_h).max(0.0);
        Bounds {
            origin: point(px(track_x), px(thumb_y)),
            size: size(px(track_width), px(thumb_h)),
        }
    }

    /// Resolves the primary paint colour for a minimap bucket (using solid marks in High Contrast).
    pub fn bucket_colour(bucket: &MinimapBucket, palette: &GridPalette) -> Option<Colour> {
        if bucket.has_active {
            return Some(palette.focus);
        }
        if bucket.has_playing_frame {
            return Some(palette.accent);
        }
        if bucket.worst_problem >= 2 {
            return Some(palette.danger);
        }
        if bucket.worst_problem == 1 {
            return Some(palette.warning);
        }
        if bucket.has_selected {
            return Some(if palette.is_high_contrast {
                palette.accent
            } else {
                palette.accent.with_alpha(190)
            });
        }
        if bucket.source_control != SourceControlMark::None {
            return Some(match bucket.source_control {
                SourceControlMark::Added => palette.success,
                SourceControlMark::Changed | SourceControlMark::ReviewThread => palette.accent,
                SourceControlMark::Removed => palette.danger,
                SourceControlMark::None => palette.muted,
            });
        }
        if bucket.has_qc_note || bucket.has_plugin_mark || bucket.has_bookmark {
            return Some(palette.warning);
        }
        if bucket.has_group_header || bucket.has_folded_run || bucket.has_karaoke_block {
            return Some(palette.tag_ink);
        }
        if bucket.has_comment {
            return Some(if palette.is_high_contrast {
                palette.muted
            } else {
                palette.comment_ink.with_alpha(160)
            });
        }
        if bucket.has_dialogue || bucket.has_generated || bucket.has_included {
            return Some(if palette.is_high_contrast {
                palette.text
            } else {
                palette.muted.with_alpha(96)
            });
        }
        None
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use hikari_ass::load_ass;
    use hikari_document::{DocumentSession, DraftChange, Selection, SubtitleDocument};
    use hikari_grid_core::{LineFilterModel, LineTableModel};
    use hikari_subtitle::DocumentTime;

    use super::{MinimapBucket, MinimapState};

    #[test]
    fn draft_text_keystroke_does_not_rebuild_minimap_projection() {
        let script = concat!(
            "[V4+ Styles]\n",
            "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
            "Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
            "[Events]\n",
            "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
            "Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,hello\n",
        );
        let doc = SubtitleDocument::new(load_ass(script.as_bytes()).document);
        let id = doc.lines().next().unwrap().id;
        let mut model = LineTableModel::new();
        model.set_document(&doc, None);
        let mut filter = LineFilterModel::new();
        filter.sync(&model);

        let mut minimap = MinimapState::new();
        assert!(minimap.ensure_synced(&model, &filter, 0, 200.0));
        assert_eq!(minimap.rebuild_count(), 1);

        let mut draft = (**doc.line(id).unwrap()).clone();
        draft.text = b"hello world".to_vec();
        model.set_draft(Some(draft.clone()));
        filter.sync(&model);
        assert!(!minimap.ensure_synced(&model, &filter, 0, 200.0));
        assert_eq!(minimap.rebuild_count(), 1);

        draft.comment = true;
        model.set_draft(Some(draft));
        filter.sync(&model);
        assert!(minimap.ensure_synced(&model, &filter, 0, 200.0));
        assert_eq!(minimap.rebuild_count(), 2);
    }

    #[test]
    fn the_minimap_rebuilds_for_new_times_and_notes_but_not_for_text() {
        let script = "[Events]\n\
            Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,second\n";
        let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
        let mut session = DocumentSession::new(document, false);
        let second = session.document().lines().nth(1).unwrap().id;
        let mut model = LineTableModel::new();
        model.set_document(session.document(), None);
        let mut filter = LineFilterModel::new();
        filter.sync(&model);
        let mut minimap = MinimapState::new();
        assert!(minimap.ensure_synced(&model, &filter, 0, 200.0));

        for (edit, rebuilds) in [
            (
                DraftChange {
                    text: Some(b"typed".to_vec()),
                    ..DraftChange::default()
                },
                false,
            ),
            (
                DraftChange {
                    start: Some(DocumentTime::from_microseconds(500_000)),
                    ..DraftChange::default()
                },
                true,
            ),
        ] {
            assert!(session.edit_draft(second, &edit) && session.commit_draft());
            model.set_document(session.document(), None);
            filter.sync(&model);
            assert_eq!(minimap.ensure_synced(&model, &filter, 0, 200.0), rebuilds);
        }
        assert!(minimap.projection().buckets.iter().any(|b| b.has_overlap));

        for rebuilds in [true, false] {
            model.set_qc_marks(HashMap::from([(second, vec!["note".to_owned()])]), None);
            assert_eq!(minimap.ensure_synced(&model, &filter, 0, 200.0), rebuilds);
        }
        assert!(minimap.projection().buckets.iter().any(|b| b.has_qc_note));

        let passes = minimap.rebuild_count();
        let first = session.document().lines().next().unwrap().id;
        let active = [first, second].map(|line| {
            model.set_selection(Selection::single(line), None);
            minimap.ensure_synced(&model, &filter, 0, 200.0);
            let buckets = &minimap.projection().buckets;
            let at = |has: fn(&MinimapBucket) -> bool| buckets.iter().position(has);
            assert_eq!(at(|b| b.has_active), at(|b| b.has_selected));
            assert_eq!(buckets.iter().filter(|b| b.has_active).count(), 1);
            at(|b| b.has_active).unwrap()
        });
        assert!(active[0] < active[1]);
        assert_eq!(minimap.rebuild_count(), passes, "a step reads no Lines");
    }
}
