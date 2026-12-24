use gpui::{AnyElement, App, ListAlignment, ListState, Window, prelude::*, px};
use hikari_shell::controls::{LazyRows, follow_rows, reveal_row};

use crate::style_row::ROW_MIN_HEIGHT;

pub(crate) struct StyleRows {
    list: ListState,
    names: Vec<Vec<u8>>,
    reveal: Option<Reveal>,
}

#[derive(Clone, Copy)]
struct Reveal {
    row: usize,
    measured: bool,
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
            measured: false,
        });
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
        {
            reveal_row(&self.list, reveal.row);
            // The list knows how tall a row is only once it was drawn, so the next frame shows all of it.
            if !reveal.measured {
                self.reveal = Some(Reveal {
                    measured: true,
                    ..reveal
                });
                window.request_animation_frame();
            }
        }
        LazyRows::new(&self.list, height, render_row)
    }
}
