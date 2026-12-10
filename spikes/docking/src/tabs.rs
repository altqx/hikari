use anyhow::Result;
use gpui::{App, Entity, Task, Window};
use gpui_component::dock::{DockArea, DockLayout, DockPlacement, panel_handle};

use crate::envelope::{ENVELOPE_VERSION, WorkspaceEnvelope};
use crate::floating::FloatingHost;
use crate::panel::{
    PANEL_AUDIO, PANEL_EDITOR, PANEL_GRID, PANEL_QC_NOTES, PANEL_STYLES, PANEL_TIMING, PANEL_VIDEO,
    PanelStore,
};

#[derive(Clone, Debug)]
pub struct DocumentTab {
    pub id: usize,
    pub title: String,
    pub tl_mode: bool,
    pub arrangement: WorkspaceEnvelope,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TabSwitchOutcome {
    SameIndex,
    SkippedIdenticalArrangement,
    SwappedLayout,
}

pub struct DocumentTabWorkspace {
    tabs: Vec<DocumentTab>,
    active_index: usize,
    next_id: usize,
    translation_preset: WorkspaceEnvelope,
}

impl DocumentTabWorkspace {
    pub fn new(
        initial_title: impl Into<String>,
        initial_envelope: WorkspaceEnvelope,
        translation_preset: WorkspaceEnvelope,
    ) -> Self {
        Self {
            tabs: vec![DocumentTab {
                id: 1,
                title: initial_title.into(),
                tl_mode: false,
                arrangement: initial_envelope,
            }],
            active_index: 0,
            next_id: 2,
            translation_preset,
        }
    }

    pub fn tabs(&self) -> &[DocumentTab] {
        &self.tabs
    }

    pub fn active_index(&self) -> usize {
        self.active_index
    }

    pub fn active_tab(&self) -> &DocumentTab {
        &self.tabs[self.active_index]
    }

    pub fn open_tab(
        &mut self,
        title: impl Into<String>,
        tl_mode: bool,
        current_live: WorkspaceEnvelope,
    ) -> usize {
        self.tabs[self.active_index].arrangement = current_live.clone();
        let arrangement = if tl_mode {
            self.translation_preset.clone()
        } else {
            current_live
        };
        let id = self.next_id;
        self.next_id += 1;
        self.tabs.push(DocumentTab {
            id,
            title: title.into(),
            tl_mode,
            arrangement,
        });
        self.tabs.len() - 1
    }

    pub fn save_current_arrangement(&mut self, live: WorkspaceEnvelope) {
        self.tabs[self.active_index].arrangement = live;
    }

    pub fn switch_to(
        &mut self,
        target_index: usize,
        window: &mut Window,
        dock_area: Entity<DockArea>,
        floating_host: Entity<FloatingHost>,
        cx: &mut App,
    ) -> Task<Result<TabSwitchOutcome>> {
        if target_index >= self.tabs.len() || target_index == self.active_index {
            return Task::ready(Ok(TabSwitchOutcome::SameIndex));
        }

        let live_dock = dock_area.read(cx).dump(cx);
        let live_floating = FloatingHost::dump_floating(&floating_host, cx);
        let live_envelope = WorkspaceEnvelope {
            version: ENVELOPE_VERSION,
            preset: self.tabs[self.active_index].arrangement.preset.clone(),
            dock: live_dock,
            floating: live_floating,
        };
        self.tabs[self.active_index].arrangement = live_envelope.clone();
        self.active_index = target_index;

        let target = self.tabs[target_index].arrangement.clone();
        if target.dock == live_envelope.dock && target.floating == live_envelope.floating {
            return Task::ready(Ok(TabSwitchOutcome::SkippedIdenticalArrangement));
        }

        if let Err(err) =
            dock_area.update(cx, |area, cx| area.load(target.dock.clone(), window, cx))
        {
            return Task::ready(Err(err));
        }

        let restore_floating = FloatingHost::restore_floating(floating_host, target.floating, cx);
        cx.spawn(async move |_| {
            restore_floating.await?;
            Ok(TabSwitchOutcome::SwappedLayout)
        })
    }
}

pub fn build_editing_preset(
    dock_area: &Entity<DockArea>,
    window: &mut gpui::Window,
    cx: &mut App,
) -> WorkspaceEnvelope {
    let grid = PanelStore::get_or_create(PANEL_GRID, None, window, cx);
    let video = PanelStore::get_or_create(PANEL_VIDEO, None, window, cx);
    let audio = PanelStore::get_or_create(PANEL_AUDIO, None, window, cx);
    let editor = PanelStore::get_or_create(PANEL_EDITOR, None, window, cx);
    let styles = PanelStore::get_or_create(PANEL_STYLES, None, window, cx);
    let qc = PanelStore::get_or_create(PANEL_QC_NOTES, None, window, cx);

    dock_area.update(cx, |area, cx| {
        area.set_center(
            DockLayout::v_split()
                .child(
                    DockLayout::h_split()
                        .child(
                            DockLayout::tabs().panel_view(panel_handle(video), cx),
                            Some(gpui::px(420.)),
                        )
                        .child(DockLayout::tabs().panel_view(panel_handle(audio), cx), None),
                    Some(gpui::px(260.)),
                )
                .child(DockLayout::tabs().panel_view(panel_handle(grid), cx), None),
            window,
            cx,
        );
        area.set_dock(
            DockPlacement::Left,
            DockLayout::tabs().panel_view(panel_handle(styles), cx),
            window,
            cx,
        );
        area.set_dock_size(DockPlacement::Left, gpui::px(220.), window, cx);
        area.set_dock_collapsible(DockPlacement::Left, true, window, cx);

        area.set_dock(
            DockPlacement::Right,
            DockLayout::tabs().panel_view(panel_handle(qc), cx),
            window,
            cx,
        );
        area.set_dock_size(DockPlacement::Right, gpui::px(240.), window, cx);
        area.set_dock_collapsible(DockPlacement::Right, true, window, cx);

        area.set_dock(
            DockPlacement::Bottom,
            DockLayout::tabs().panel_view(panel_handle(editor), cx),
            window,
            cx,
        );
        area.set_dock_size(DockPlacement::Bottom, gpui::px(160.), window, cx);
        area.set_dock_collapsible(DockPlacement::Bottom, true, window, cx);
    });

    WorkspaceEnvelope {
        version: ENVELOPE_VERSION,
        preset: "editing".to_string(),
        dock: dock_area.read(cx).dump(cx),
        floating: Vec::new(),
    }
}

pub fn build_translation_preset(
    dock_area: &Entity<DockArea>,
    window: &mut gpui::Window,
    cx: &mut App,
) -> WorkspaceEnvelope {
    let grid = PanelStore::get_or_create(PANEL_GRID, None, window, cx);
    let editor = PanelStore::get_or_create(PANEL_EDITOR, None, window, cx);
    let timing = PanelStore::get_or_create(PANEL_TIMING, None, window, cx);

    dock_area.update(cx, |area, cx| {
        area.remove_dock(DockPlacement::Left, window, cx);
        area.set_center(
            DockLayout::tabs().panel_view(panel_handle(grid), cx),
            window,
            cx,
        );
        area.set_dock(
            DockPlacement::Right,
            DockLayout::tabs().panel_view(panel_handle(timing), cx),
            window,
            cx,
        );
        area.set_dock_size(DockPlacement::Right, gpui::px(260.), window, cx);
        area.set_dock(
            DockPlacement::Bottom,
            DockLayout::tabs().panel_view(panel_handle(editor), cx),
            window,
            cx,
        );
        area.set_dock_size(DockPlacement::Bottom, gpui::px(200.), window, cx);
    });

    WorkspaceEnvelope {
        version: ENVELOPE_VERSION,
        preset: "translation".to_string(),
        dock: dock_area.read(cx).dump(cx),
        floating: Vec::new(),
    }
}
