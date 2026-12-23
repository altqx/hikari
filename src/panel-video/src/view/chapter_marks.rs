use std::collections::HashMap;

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
struct ChapterMarks(HashMap<WindowId, Rc<[ChapterMark]>>);

impl Global for ChapterMarks {}

/// Marks `chapters` on the seek bar of `window`'s video, in place of the ones before.
pub fn mark_chapters(window: WindowId, chapters: Vec<ChapterMark>, cx: &mut App) {
    let marks = &mut cx.default_global::<ChapterMarks>().0;
    if marks.get(&window).map_or(&[][..], |marks| &marks[..]) == chapters.as_slice() {
        return;
    }
    if chapters.is_empty() {
        marks.remove(&window);
    } else {
        marks.insert(window, chapters.into());
    }
    if let Some(panel) = video_panel_in(window, cx) {
        panel.update(cx, |_, cx| cx.notify());
    }
}

impl VideoPanelView {
    pub(super) fn chapter_marks(
        &self,
        frame_count: i64,
        dir: LayoutDirection,
        pal: &TransportPalette,
        cx: &App,
    ) -> Option<Div> {
        let chapters = cx.try_global::<ChapterMarks>()?.0.get(&self.shell)?;
        let last = frame_count - 1;
        let end = self.frame_pts_ms(last, cx).filter(|_| last > 0)?;
        let marks = chapters
            .iter()
            .filter(|chapter| chapter.start_ms <= end)
            .map(|chapter| {
                let frame = self.first_frame_at_ms(chapter.start_ms, cx);
                let number = || {
                    self.t1(
                        "matroska-mux-chapter-number",
                        &chapter.number.to_string(),
                        cx,
                    )
                };
                SliderMark {
                    ratio: frame as f32 / last as f32,
                    name: chapter.name.clone().unwrap_or_else(number),
                }
            });
        Some(slider_marks(marks, dir, pal))
    }
}
