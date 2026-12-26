use std::collections::HashMap;
use std::sync::Weak;

use gpui::Global;

use super::*;
use crate::transport::{SliderMark, slider_marks};

/// A chapter on the seek bar.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChapterMark {
    pub start_ms: i64,
    /// Its place among the chapters, shown for one without a name.
    pub number: usize,
    pub name: Option<SharedString>,
}

#[derive(Default)]
struct ChapterMarks {
    entries: HashMap<WindowId, (u64, Rc<[ChapterMark]>)>,
    next_gen: u64,
}

impl Global for ChapterMarks {}

/// Marks `chapters` on the seek bar of `window`'s video, in place of the ones before.
pub fn mark_chapters(window: WindowId, chapters: Vec<ChapterMark>, cx: &mut App) {
    let state = cx.default_global::<ChapterMarks>();
    if state
        .entries
        .get(&window)
        .map_or(&[][..], |(_, marks)| &marks[..])
        == chapters.as_slice()
    {
        return;
    }
    state.next_gen = state.next_gen.wrapping_add(1).max(1);
    let generation = state.next_gen;
    if chapters.is_empty() {
        state.entries.remove(&window);
    } else {
        state.entries.insert(window, (generation, chapters.into()));
    }
    if let Some(panel) = video_panel_in(window, cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

#[derive(Default)]
pub(super) struct ChapterMarksCache {
    chapters_gen: u64,
    frame_count: i64,
    locale_gen: u64,
    timeline_gen: u64,
    fps_bits: u64,
    end_ms: i64,
    source: Option<Weak<dyn VideoFrameSource>>,
    marks: Vec<(f32, SharedString)>,
}

impl ChapterMarksCache {
    #[cfg(test)]
    pub(super) fn ratios(&self) -> Vec<f32> {
        self.marks.iter().map(|(ratio, _)| *ratio).collect()
    }
}

impl VideoPanelView {
    pub(super) fn chapter_marks(
        &mut self,
        frame_count: i64,
        dir: LayoutDirection,
        pal: &TransportPalette,
        cx: &App,
    ) -> Option<Div> {
        let (chapters_gen, chapters) = cx.try_global::<ChapterMarks>()?.entries.get(&self.shell)?;
        let last = frame_count - 1;
        if last <= 0 {
            return None;
        }
        let chapters_gen = *chapters_gen;
        let locale_gen = self.i18n.read(cx).generation();
        let timeline_gen = media_session_in(self.shell, cx)
            .map_or(0, |media| media.read(cx).timeline().generation());
        let fps_bits = self.active_meta(cx).map_or(0, |meta| meta.fps.to_bits());
        let end_ms = self.frame_pts_ms(last, cx)?;
        let source = self.active_source(cx);
        let same_source = match (&self.chapter_marks_cache.source, &source) {
            (Some(prev), Some(curr)) => {
                prev.strong_count() > 0 && Weak::ptr_eq(prev, &Arc::downgrade(curr))
            }
            (None, None) => true,
            _ => false,
        };
        if self.chapter_marks_cache.chapters_gen != chapters_gen
            || self.chapter_marks_cache.frame_count != frame_count
            || self.chapter_marks_cache.locale_gen != locale_gen
            || self.chapter_marks_cache.timeline_gen != timeline_gen
            || self.chapter_marks_cache.fps_bits != fps_bits
            || self.chapter_marks_cache.end_ms != end_ms
            || !same_source
        {
            let chapters = Rc::clone(chapters);
            let marks = chapters
                .iter()
                .filter(|chapter| chapter.start_ms <= end_ms)
                .map(|chapter| {
                    let frame = self.first_frame_at_ms(chapter.start_ms, cx);
                    let number = || {
                        self.t1(
                            "matroska-mux-chapter-number",
                            &chapter.number.to_string(),
                            cx,
                        )
                    };
                    (
                        frame as f32 / last as f32,
                        chapter.name.clone().unwrap_or_else(number),
                    )
                })
                .collect();
            self.chapter_marks_cache = ChapterMarksCache {
                chapters_gen,
                frame_count,
                locale_gen,
                timeline_gen,
                fps_bits,
                end_ms,
                source: source.as_ref().map(Arc::downgrade),
                marks,
            };
        }
        let marks = self
            .chapter_marks_cache
            .marks
            .iter()
            .map(|(ratio, name)| SliderMark {
                ratio: *ratio,
                name: name.clone(),
            });
        Some(slider_marks(marks, dir, pal))
    }
}
