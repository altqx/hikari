use gpui::{AnyElement, App, ListAlignment, ListState, Window, px};
use hikari_shell::controls::{LazyRows, follow_rows, reveal_row};

use crate::style_row::ROW_MIN_HEIGHT;

pub(crate) struct StyleRows {
    list: ListState,
    names: Vec<Vec<u8>>,
    reveal: Option<Reveal>,
}

const REVEAL_FRAMES: u8 = 5;

#[derive(Clone, Copy)]
struct Reveal {
    row: usize,
    frames_left: u8,
}

impl Default for StyleRows {
    fn default() -> Self {
        Self {
            list: ListState::new(0, ListAlignment::Top, px(0.0)),
            names: Vec::new(),
            reveal: None,
        }
    }
}

impl StyleRows {
    pub fn list(&self) -> &ListState {
        &self.list
    }

    /// Scrolls to `row` when the list is drawn next.
    pub fn reveal(&mut self, row: usize) {
        self.reveal = Some(Reveal {
            row,
            frames_left: REVEAL_FRAMES,
        });
    }

    fn is_in_view(&self, row: usize) -> bool {
        let view = self.list.viewport_bounds();
        self.list
            .bounds_for_item(row)
            .is_some_and(|place| place.top() >= view.top() && place.bottom() <= view.bottom())
    }

    /// Call while the view that owns the list renders.
    pub fn draw(
        &mut self,
        names: Vec<Vec<u8>>,
        window: &mut Window,
        render_row: impl FnMut(usize, &mut Window, &mut App) -> AnyElement + 'static,
    ) -> LazyRows {
        let height = px(ROW_MIN_HEIGHT);
        follow_rows(&self.list, &mut self.names, &names, height);
        if let Some(reveal) = self.reveal.take()
            && reveal.row < names.len()
            && reveal.frames_left > 0
            && !(reveal.frames_left < REVEAL_FRAMES && self.is_in_view(reveal.row))
        {
            reveal_row(&self.list, reveal.row);
            // gpui's list guesses the height of rows it hasn't drawn, so one scroll can stop short.
            self.reveal = Some(Reveal {
                frames_left: reveal.frames_left - 1,
                ..reveal
            });
            window.request_animation_frame();
        }
        LazyRows::new(&self.list, height, render_row)
    }
}
