use std::collections::HashSet;

use gpui::{App, Global};
use hikari_subtitle::LineId;

/// How the tools and commands here learn what the Grid's filter does.
#[derive(Clone, Copy)]
pub struct GridFilterSource {
    /// The lines that pass the filter; `None` when there is no Grid.
    pub shown: fn(&App) -> Option<HashSet<LineId>>,
    /// Whether "Ignore filtering in actions" is on.
    pub ignored_in_actions: fn(&App) -> bool,
}

impl Global for GridFilterSource {}

pub(crate) struct ShownLines(Option<HashSet<LineId>>);

impl ShownLines {
    pub fn now(cx: &App) -> Self {
        Self(
            cx.try_global::<GridFilterSource>()
                .and_then(|grid| (grid.shown)(cx)),
        )
    }

    pub fn contains(&self, id: LineId) -> bool {
        self.0.as_ref().is_none_or(|shown| shown.contains(&id))
    }
}

pub(crate) fn filter_ignored_in_actions(cx: &App) -> bool {
    cx.try_global::<GridFilterSource>()
        .is_some_and(|grid| (grid.ignored_in_actions)(cx))
}
