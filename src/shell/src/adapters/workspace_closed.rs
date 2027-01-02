use std::path::PathBuf;

use gpui::{App, Context};
use hikari_document::DocumentId;
use hikari_settings::WindowId;

use super::{TabId, WorkspaceEntity};

const REMEMBERED_PER_WINDOW: usize = 20;

/// A closed document tab, with what it takes to open its file there again.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClosedTab {
    pub window: WindowId,
    pub path: PathBuf,
    /// Its place among the tabs of its window.
    pub index: usize,
    pub active_row: Option<usize>,
}

impl WorkspaceEntity {
    pub(super) fn remember_closed(&mut self, id: DocumentId, cx: &Context<Self>) {
        let tab = TabId::from(id);
        if self.is_loading(id) || !self.tab_order.contains(&tab) {
            return;
        }
        let (Some(window), Some(path)) = (self.window_of(id), self.source_file(id)) else {
            return;
        };
        let closed = ClosedTab {
            window,
            path: path.to_path_buf(),
            index: self.tab_index(tab),
            active_row: self.active_row(id, cx),
        };
        self.closed
            .retain(|old| old.window != window || old.path != closed.path);
        self.closed.push(closed);
        let in_window = |tab: &ClosedTab| tab.window == window;
        if self.closed.iter().filter(|tab| in_window(tab)).count() > REMEMBERED_PER_WINDOW
            && let Some(oldest) = self.closed.iter().position(in_window)
        {
            self.closed.remove(oldest);
        }
    }

    /// The position of the active line of `id` among its lines.
    pub fn active_row(&self, id: DocumentId, cx: &App) -> Option<usize> {
        let session = self.session(id, cx)?;
        let active = session.selection().active?;
        session
            .document()
            .lines()
            .position(|line| line.id == active)
    }

    fn last_closed(&self, window: WindowId) -> Option<usize> {
        let is_open = |tab: &ClosedTab| {
            self.open_order
                .iter()
                .any(|&id| self.source_file(id) == Some(&tab.path))
        };
        self.closed
            .iter()
            .rposition(|tab| tab.window == window && !is_open(tab))
    }

    /// Whether `window` has closed a tab whose file isn't open now.
    pub fn has_closed_tab(&self, window: WindowId) -> bool {
        self.last_closed(window).is_some()
    }

    /// Takes the last tab `window` closed off the list, passing over files that are open again.
    pub fn take_closed_tab(&mut self, window: WindowId) -> Option<ClosedTab> {
        let last = self.last_closed(window)?;
        Some(self.closed.remove(last))
    }
}
