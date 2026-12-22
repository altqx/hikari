use gpui::{App, Bounds, Entity, Pixels, Task, Window};

use crate::envelope::{ENVELOPE_SCHEMA_VERSION, WorkspaceEnvelope};
use crate::error::DockError;
use crate::floating::FloatingHost;
use crate::panel::DockArea;

/// Per-document-tab arrangement stored by [`TabLayoutController`] (ADR 0020).
#[derive(Clone, Debug, PartialEq)]
pub struct TabLayoutEntry {
    pub id: u64,
    pub arrangement: WorkspaceEnvelope,
}

/// Result of switching between two document tabs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabSwitchOutcome {
    SameIndex,
    SkippedIdenticalArrangement,
    SwappedLayout,
}

/// Tracks one [`WorkspaceEnvelope`] per open Document tab and swaps `DockArea` + floating windows
/// in place on tab switch without changing the main window's geometry (ADR 0020).
pub struct TabLayoutController {
    tabs: Vec<TabLayoutEntry>,
    active_index: usize,
    translation_preset: WorkspaceEnvelope,
}

impl TabLayoutController {
    pub fn new(
        initial_id: u64,
        initial_arrangement: WorkspaceEnvelope,
        translation_preset: WorkspaceEnvelope,
    ) -> Self {
        Self {
            tabs: vec![TabLayoutEntry {
                id: initial_id,
                arrangement: initial_arrangement,
            }],
            active_index: 0,
            translation_preset,
        }
    }

    pub fn tabs(&self) -> &[TabLayoutEntry] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active_tab(&self) -> &TabLayoutEntry {
        &self.tabs[self.active_index]
    }

    pub fn set_active_arrangement(&mut self, arrangement: WorkspaceEnvelope) {
        self.tabs[self.active_index].arrangement = arrangement;
    }

    /// Appends a new tab following ADR 0020: Translation preset when `tl_mode` is true,
    /// otherwise a copy of the current tab's live arrangement.
    pub fn open_tab(&mut self, id: u64, tl_mode: bool, current_live: WorkspaceEnvelope) -> usize {
        self.tabs[self.active_index].arrangement = current_live.clone();
        let arrangement = if tl_mode {
            self.translation_preset.clone()
        } else {
            current_live
        };
        self.tabs.push(TabLayoutEntry { id, arrangement });
        self.tabs.len() - 1
    }

    /// Removes the tab at `index`, keeping `active_index` valid when at least one tab remains.
    pub fn close_tab(&mut self, index: usize) -> Option<TabLayoutEntry> {
        if self.tabs.len() <= 1 || index >= self.tabs.len() {
            return None;
        }
        let removed = self.tabs.remove(index);
        if self.active_index >= self.tabs.len() {
            self.active_index = self.tabs.len() - 1;
        } else if index < self.active_index {
            self.active_index -= 1;
        }
        Some(removed)
    }

    /// Switches to `target_index`, skipping `DockArea::load` and floating window churn
    /// when both tabs share an identical arrangement.
    pub fn switch_to(
        &mut self,
        target_index: usize,
        window: &mut Window,
        dock_area: Entity<DockArea>,
        floating_host: Entity<FloatingHost>,
        available: Option<Bounds<Pixels>>,
        cx: &mut App,
    ) -> Task<Result<TabSwitchOutcome, DockError>> {
        if target_index >= self.tabs.len() || target_index == self.active_index {
            return Task::ready(Ok(TabSwitchOutcome::SameIndex));
        }

        let live_dock = dock_area.read(cx).dump(cx);
        let live_locked = dock_area.read(cx).is_locked();
        let live_floating = FloatingHost::dump_floating(&floating_host, cx);
        let live_envelope = WorkspaceEnvelope {
            version: ENVELOPE_SCHEMA_VERSION,
            preset: self.tabs[self.active_index].arrangement.preset.clone(),
            saved_layout: self.tabs[self.active_index]
                .arrangement
                .saved_layout
                .clone(),
            locked: live_locked,
            dock: live_dock,
            floating: Vec::new(),
            floating_windows: live_floating,
            places: Default::default(),
            float_bounds: Default::default(),
            closed_floating: Default::default(),
        };
        self.tabs[self.active_index].arrangement = live_envelope.clone();
        self.active_index = target_index;

        let mut target = self.tabs[target_index].arrangement.clone();
        target.normalize();
        if target.structural_eq(&live_envelope) {
            return Task::ready(Ok(TabSwitchOutcome::SkippedIdenticalArrangement));
        }

        let load_res = dock_area.update(cx, |area, cx| {
            let was_locked = area.is_locked();
            area.set_locked(false, window, cx);
            let res = area.load(target.dock.clone(), window, cx);
            let next_locked = if res.is_ok() {
                target.locked
            } else {
                was_locked
            };
            area.set_locked(next_locked, window, cx);
            res
        });
        if let Err(err) = load_res {
            return Task::ready(Err(DockError::Engine(err.to_string())));
        }

        let restore_floating = FloatingHost::restore_floating(
            floating_host,
            target.resolved_floating_windows(),
            available,
            cx,
        );
        cx.spawn(async move |_| {
            restore_floating.await?;
            Ok(TabSwitchOutcome::SwappedLayout)
        })
    }
}
