mod commands;
mod hosted;
mod ids;
mod layout;
mod menu;
mod status;

use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    AnyWindowHandle, App, AppContext as _, BorrowAppContext as _, Entity, Focusable as _, Global,
    Task, WeakEntity, Window, px,
};
use hikari_dock::{
    DockArea, DockEvent, DockLabels, DockLayout, DockPanelEntry, DockPlacement, DockWorkspace,
    DockWorkspaceEvent, FloatingWindowConfig, InsertTarget, PanelCatalog, PanelHeaderDescriptor,
    Placement, SideBarEdge, SideBarFrameState, SideBarSlot, WorkspaceEnvelope, dock_panel_right_of,
    find_panel_placement,
};
use hikari_i18n::I18n;
use hikari_mkv_panel::{ChaptersPanelRegistration, MuxQueuePanelRegistration};
use hikari_node_panel::NodePanelRegistration;
use hikari_panel_explorer::{ExplorerPanelController, ExplorerPanelView};
use hikari_panel_tabs::{ReferenceComparisonController, ReferencePanelView};
use hikari_panel_workspace::HistoryPanelView;
use hikari_settings::{MemoryStorage, Settings};
use hikari_shell::{
    ContextMenuEvent, ContextMenuHost, I18nEntity, PanelAction, PanelHost, PanelRegistrationStore,
    SettingsHandle, WorkspaceHandle,
};
use hikari_theme::{BuiltinTheme, ThemeMetrics};
use hikari_vcs_panel::{PullRequestsPanelRegistration, SourceControlPanelRegistration};

use hosted::HostedRegistration;
use layout::{Area, NODE_EFFECTS, PRESET_EDITING, preset_layout, preset_panels};

const LAYOUT_FILE: &str = "layout.json";
const LAYOUT_BACKUP_FILE: &str = "layout-previous.json";
const SIDE_BARS_FILE: &str = "side-bars.json";
const SETTLED_SAVE_DELAY: Duration = Duration::from_millis(2000);
const EDITOR_NATURAL_HEIGHT: f32 = 231.0;
const LAYOUT_LEAST_WIDTH: f32 = 480.0;
const REFERENCE_HEIGHT: f32 = 160.0;
const SPELLCHECKER_HEIGHT: f32 = 200.0;
const BOTTOM_DOCK_HEIGHT: f32 = 180.0;

pub(crate) struct Panels {
    dock: WeakEntity<DockWorkspace>,
    window: AnyWindowHandle,
    context_menu: WeakEntity<ContextMenuHost>,
    i18n: Entity<I18nEntity>,
    folder: Option<PathBuf>,
    preset: String,
    before_node_effects: Option<(String, SideBarFrameState)>,
    menu_target: Option<String>,
    pending_save: Option<Task<()>>,
}

impl Global for Panels {}

fn register_hosted_panels(cx: &mut App) {
    if !cx.has_global::<PanelRegistrationStore>() {
        return;
    }
    cx.update_global::<PanelRegistrationStore, _>(|store, _| {
        store.register(NodePanelRegistration);
        store.register(SourceControlPanelRegistration);
        store.register(PullRequestsPanelRegistration);
        store.register(MuxQueuePanelRegistration);
        store.register(ChaptersPanelRegistration);
        store.register(HostedRegistration::new(
            ids::EXPLORER,
            "explorer-explorer",
            Some("explorer"),
            |i18n, _, cx| {
                let locale = i18n.read(cx).runtime().language().to_owned();
                let mut runtime = I18n::bundled();
                runtime.set_language(&locale);
                let controller =
                    ExplorerPanelController::new(Settings::new(MemoryStorage::default()), runtime);
                let view =
                    cx.new(|cx| ExplorerPanelView::new(controller, BuiltinTheme::default(), cx));
                (view.clone().into(), view.read(cx).focus_handle(cx))
            },
        ));
        store.register(HostedRegistration::new(
            ids::HISTORY,
            "main-window-history-ad218f7e",
            Some("history"),
            |i18n, _, cx| {
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                let i18n = i18n.clone();
                let view = cx.new(|cx| HistoryPanelView::new(workspace, i18n, cx));
                (view.clone().into(), view.read(cx).focus_handle(cx))
            },
        ));
        store.register(
            HostedRegistration::new(
                ids::REFERENCE,
                "reference-reference-3926c12a",
                Some("reference"),
                |i18n, _, cx| {
                    let locale = i18n.read(cx).runtime().language().to_owned();
                    let mut runtime = I18n::bundled();
                    runtime.set_language(&locale);
                    let controller = ReferenceComparisonController::new(runtime);
                    let view = cx.new(|cx| ReferencePanelView::new(controller, cx));
                    (view.clone().into(), view.read(cx).focus_handle(cx))
                },
            )
            .middle_only(DockPlacement::Bottom),
        );
    });
}

fn user_folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<SettingsHandle>().and_then(|handle| {
        handle
            .0
            .read(cx)
            .file_store()
            .map(|s| s.files().folder().to_path_buf())
    })
}

fn registered(name: &str, cx: &App) -> bool {
    cx.try_global::<PanelRegistrationStore>()
        .is_some_and(|store| store.get(name).is_some())
}

fn build_entry(
    name: &str,
    catalog: &PanelCatalog,
    i18n: &Entity<I18nEntity>,
    window: &mut Window,
    cx: &mut App,
) -> Option<DockPanelEntry> {
    if let Some(existing) = catalog.get(name) {
        return Some(existing);
    }
    let factory = cx
        .try_global::<PanelRegistrationStore>()?
        .get(name)
        .cloned()?;
    let mut entry = factory.build_entry(i18n, window, cx);
    if entry.icon().is_none() || ids::icon(name) != "panels" {
        entry = entry.with_icon(ids::icon(name));
    }
    catalog.insert(entry.clone());
    Some(entry)
}

fn default_side_bars(project: bool, window_width: f32, cx: &App) -> SideBarFrameState {
    let ai: Vec<&str> = ids::AI_SIDE_BAR
        .into_iter()
        .filter(|name| registered(name, cx))
        .collect();
    let tools: Vec<&str> = ids::TOOLS_SIDE_BAR
        .into_iter()
        .filter(|name| registered(name, cx))
        .collect();
    let mut state = SideBarFrameState::with_defaults(&ai, &tools, window_width);
    let shown = if project { ids::EXPLORER } else { ids::SEARCH };
    if state.right.panels.iter().any(|p| p == shown) {
        state.right.active = Some(shown.to_owned());
    }
    state
}

fn middle_area(window: &Window, sidebars: &SideBarFrameState, middle_min: f32) -> Area {
    let size = window.bounds().size;
    let (left, _, right) = sidebars.resolved_widths(f32::from(size.width), middle_min);
    Area {
        width: (f32::from(size.width) - left - right).max(320.0),
        height: (f32::from(size.height)
            - ThemeMetrics::TITLE_BAR_HEIGHT
            - ThemeMetrics::STATUS_BAR_HEIGHT)
            .max(240.0),
        editor_natural: EDITOR_NATURAL_HEIGHT,
    }
}

fn read_layout(folder: Option<&Path>) -> Option<(String, WorkspaceEnvelope)> {
    let raw = fs::read_to_string(folder?.join(LAYOUT_FILE)).ok()?;
    let envelope: WorkspaceEnvelope = serde_json::from_str(&raw).ok()?;
    Some((raw, envelope))
}

pub(crate) fn build_dock(
    i18n: &Entity<I18nEntity>,
    context_menu: &Entity<ContextMenuHost>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DockWorkspace> {
    register_hosted_panels(cx);
    let catalog = PanelCatalog::new();
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, cx| {
            store.bind_to_dock_registry(&catalog, i18n.clone(), cx);
        });
    }
    let metas: Vec<_> = cx
        .try_global::<PanelRegistrationStore>()
        .map(|store| {
            let runtime = i18n.read(cx).runtime();
            store
                .list()
                .into_iter()
                .map(|desc| {
                    let mut meta = desc.to_dock_meta(runtime);
                    if meta.icon.is_none() || ids::icon(&meta.name) != "panels" {
                        meta.icon = Some(ids::icon(&meta.name).into());
                    }
                    meta
                })
                .collect()
        })
        .unwrap_or_default();

    let folder = user_folder(cx);
    let window_width = f32::from(window.bounds().size.width);
    let (labels, rtl) = {
        let entity = i18n.read(cx);
        (
            DockLabels::from_i18n(entity.runtime()),
            entity.right_to_left(),
        )
    };
    let mut sidebars = folder
        .as_deref()
        .and_then(|f| fs::read_to_string(f.join(SIDE_BARS_FILE)).ok())
        .and_then(|raw| SideBarFrameState::from_json(&raw).ok())
        .unwrap_or_else(|| default_side_bars(false, window_width, cx));
    sidebars.rtl = rtl;
    let area = middle_area(window, &sidebars, LAYOUT_LEAST_WIDTH);
    let saved = read_layout(folder.as_deref());
    let preset = saved
        .as_ref()
        .map(|(_, env)| env.preset.clone())
        .filter(|p| layout::PRESETS.contains(&p.as_str()))
        .unwrap_or_else(|| PRESET_EDITING.to_owned());

    for name in preset_panels(PRESET_EDITING) {
        build_entry(name, &catalog, i18n, window, cx);
    }
    let catalog_for_init = catalog.clone();
    let dock = cx.new(|cx| {
        DockWorkspace::new(
            "hikari-main-dock",
            catalog.clone(),
            1,
            move |dock_area, window, cx| {
                let panel = |name: &str| catalog_for_init.get(name).map(|e| e.panel_view());
                if let Some(tree) = preset_layout(PRESET_EDITING, area, &panel, cx) {
                    dock_area.update(cx, |area, cx| area.set_center(tree, window, cx));
                }
                WorkspaceEnvelope::new(PRESET_EDITING, dock_area.read(cx).dump(cx))
            },
            WorkspaceEnvelope::new(layout::PRESET_TRANSLATION, Default::default()),
            sidebars,
            FloatingWindowConfig {
                labels,
                decorations: None,
                rtl,
            },
            window,
            cx,
        )
    });

    let builder_catalog = catalog.clone();
    let builder_i18n = i18n.clone();
    dock.update(cx, |dock, cx| {
        dock.set_panel_builder(
            Rc::new(move |name, window, cx| {
                build_entry(name, &builder_catalog, &builder_i18n, window, cx)
            }),
            metas,
        );
        dock.set_middle_min_width(LAYOUT_LEAST_WIDTH);
        for name in ids::TAB_HEADER_PANELS {
            dock.set_panel_header(
                name,
                PanelHeaderDescriptor {
                    prefer_tab_header: true,
                    toolbar: None,
                },
                cx,
            );
        }
    });

    cx.set_global(Panels {
        dock: dock.downgrade(),
        window: window.window_handle(),
        context_menu: context_menu.downgrade(),
        i18n: i18n.clone(),
        folder,
        preset: preset.clone(),
        before_node_effects: None,
        menu_target: None,
        pending_save: None,
    });

    match saved {
        Some((raw, _)) => {
            dock.update(cx, |dock, cx| {
                dock.restore_layout_json(&raw, true, None, window, cx)
                    .detach();
            });
        }
        None if preset != PRESET_EDITING => apply_preset(&preset, window, cx),
        None => {}
    }

    PanelHost::install(window.window_handle(), run_panel_action, cx);
    commands::register(cx);
    status::install(cx);
    subscribe(&dock, context_menu, cx);
    dock
}

fn subscribe(dock: &Entity<DockWorkspace>, context_menu: &Entity<ContextMenuHost>, cx: &mut App) {
    let dock_for_menu = dock.downgrade();
    cx.subscribe(context_menu, move |_, event: &ContextMenuEvent, cx| {
        if matches!(event, ContextMenuEvent::Closed) {
            let _ = dock_for_menu.update(cx, |dock, cx| dock.close_panel_menu(cx));
        }
    })
    .detach();
    cx.subscribe(dock, |_, event: &DockWorkspaceEvent, cx| match event {
        DockWorkspaceEvent::MenuRequested {
            panel_name, anchor, ..
        } => menu::open_panel_menu(panel_name, *anchor, cx),
        DockWorkspaceEvent::SideBarsChanged => schedule_save(cx),
        DockWorkspaceEvent::LayoutChangeRefused { .. } => {}
    })
    .detach();
    let area = dock.read(cx).dock_area().clone();
    cx.subscribe(&area, |_, event: &DockEvent, cx| {
        if matches!(event, DockEvent::LayoutChanged) {
            schedule_save(cx);
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        save_now(cx);
        async {}
    })
    .detach();
}

pub(crate) fn dock(cx: &App) -> Option<Entity<DockWorkspace>> {
    cx.try_global::<Panels>()?.dock.upgrade()
}

pub(crate) fn is_locked(cx: &App) -> bool {
    dock(cx).is_some_and(|dock| dock.read(cx).is_locked(cx))
}

pub(crate) fn current_preset(cx: &App) -> Option<String> {
    let panels = cx.try_global::<Panels>()?;
    panels
        .before_node_effects
        .is_none()
        .then(|| panels.preset.clone())
}

pub(crate) fn in_node_effects(cx: &App) -> bool {
    cx.try_global::<Panels>()
        .is_some_and(|p| p.before_node_effects.is_some())
}

pub(crate) fn in_main_window(
    cx: &mut App,
    f: impl FnOnce(&Entity<DockWorkspace>, &mut Window, &mut App) + 'static,
) {
    let Some(panels) = cx.try_global::<Panels>() else {
        return;
    };
    let window = panels.window;
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            if let Some(dock) = dock(cx) {
                f(&dock, window, cx);
            }
        });
    });
}

fn run_panel_action(name: &str, action: PanelAction, window: &mut Window, cx: &mut App) {
    let Some(dock) = dock(cx) else {
        return;
    };
    match action {
        PanelAction::Show => show_panel(&dock, name, window, cx),
        PanelAction::Toggle => {
            if dock.read(cx).is_panel_shown(name, cx) {
                hide_panel(&dock, name, window, cx);
            } else {
                show_panel(&dock, name, window, cx);
            }
        }
        PanelAction::Float => {
            if !dock.read(cx).is_panel_shown(name, cx) {
                show_panel(&dock, name, window, cx);
            }
            DockWorkspace::toggle_floating(&dock, name, window, cx).detach();
        }
        PanelAction::Close => close_panel(&dock, name, window, cx),
    }
}

pub(crate) fn show_panel(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let Ok(entry) = dock.update(cx, |dock, cx| dock.ensure_entry(name, window, cx)) else {
        return;
    };
    let in_side_bar = dock.read(cx).sidebars().contains_panel(name).is_some();
    let area = dock.read(cx).dock_area().clone();
    let placed = find_panel_placement(area.read(cx), entry.panel_id(cx)).is_some()
        || dock.read(cx).floating_host().read(cx).is_floating(name);
    if !in_side_bar && !placed {
        open_at_first_place(dock, &entry, window, cx);
    }
    dock.update(cx, |dock, cx| {
        let _ = dock.show_panel(name, window, cx);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
    });
}

fn open_at_first_place(
    dock: &Entity<DockWorkspace>,
    entry: &DockPanelEntry,
    window: &mut Window,
    cx: &mut App,
) {
    let catalog = dock.read(cx).catalog().clone();
    let area = dock.read(cx).dock_area().clone();
    let anchor_of = |name: &str, cx: &App| catalog.get(name).map(|e| e.panel_id(cx));
    let name = entry.name().to_owned();
    let editor = anchor_of(ids::EDITOR, cx);
    let grid = anchor_of(ids::GRID, cx);
    let bottom_row: Vec<_> = ids::BOTTOM_DOCKS
        .into_iter()
        .filter(|other| *other != name)
        .filter_map(|other| anchor_of(other, cx))
        .collect();
    area.update(cx, |area, cx| {
        let node_of = |id, area: &DockArea| {
            area.layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(id))
        };
        let editor_node = editor.and_then(|id| node_of(id, area));
        let grid_node = grid.and_then(|id| node_of(id, area));
        let row_node = bottom_row.iter().find_map(|id| node_of(*id, area));
        let root_node = area
            .layout(DockPlacement::Center)
            .map(|tree| tree.root().id());
        let panel_id = entry.panel_id(cx);
        let target = if matches!(name.as_str(), ids::STYLES | ids::TEMPLATE)
            && let Some(node) = editor_node
        {
            Some(InsertTarget::Tabs {
                node,
                ix: None,
                activate: true,
            })
        } else if ids::BOTTOM_DOCKS.contains(&name.as_str()) {
            match (row_node, grid_node, root_node) {
                (Some(node), _, _) => Some(InsertTarget::Tabs {
                    node,
                    ix: None,
                    activate: true,
                }),
                (None, Some(node), _) if name == ids::REFERENCE => Some(InsertTarget::Split {
                    node,
                    placement: Placement::Bottom,
                    size: Some(px(REFERENCE_HEIGHT)),
                }),
                (None, _, Some(node)) => Some(InsertTarget::Split {
                    node,
                    placement: Placement::Bottom,
                    size: Some(px(if name == ids::SPELLCHECKER {
                        SPELLCHECKER_HEIGHT
                    } else {
                        BOTTOM_DOCK_HEIGHT
                    })),
                }),
                _ => None,
            }
        } else {
            None
        };
        match target {
            Some(target) => {
                area.add_panel_view(entry.panel_view(), DockPlacement::Center, None, window, cx);
                area.move_panel(panel_id, target, window, cx);
            }
            None => dock_panel_right_of(area, grid, entry, None, window, cx),
        }
    });
}

pub(crate) fn hide_panel(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    dock.update(cx, |dock, cx| {
        let _ = dock.hide_panel(name, window, cx);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
    });
}

pub(crate) fn close_panel(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    if dock.read(cx).floating_host().read(cx).is_floating(name) {
        hide_panel(dock, name, window, cx);
        return;
    }
    dock.update(cx, |dock, cx| {
        let _ = dock.close_panel(name, window, cx);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
    });
}

fn clear_edge_docks(area: &mut DockArea, window: &mut Window, cx: &mut gpui::Context<DockArea>) {
    for placement in [
        DockPlacement::Left,
        DockPlacement::Right,
        DockPlacement::Bottom,
    ] {
        if area.has_dock(placement) {
            area.remove_dock(placement, window, cx);
        }
    }
}

fn install_tree(dock: &Entity<DockWorkspace>, tree_for: &str, window: &mut Window, cx: &mut App) {
    let catalog = dock.read(cx).catalog().clone();
    let i18n = cx.global::<Panels>().i18n.clone();
    for name in preset_panels(tree_for) {
        build_entry(name, &catalog, &i18n, window, cx);
    }
    let sidebars = dock.read(cx).sidebars().clone();
    let middle_min = dock.read(cx).middle_min_width();
    let area_size = middle_area(window, &sidebars, middle_min);
    let panel = |name: &str| catalog.get(name).map(|e| e.panel_view());
    let Some(tree) = preset_layout(tree_for, area_size, &panel, cx) else {
        return;
    };
    let tree: DockLayout = tree;
    let area = dock.read(cx).dock_area().clone();
    area.update(cx, |area, cx| {
        area.set_locked(false, window, cx);
        clear_edge_docks(area, window, cx);
        area.set_center(tree, window, cx);
    });
}

pub(crate) fn apply_preset(preset: &str, window: &mut Window, cx: &mut App) {
    let Some(dock) = dock(cx) else {
        return;
    };
    if cx.global::<Panels>().before_node_effects.is_some() {
        cx.global_mut::<Panels>().before_node_effects = None;
    }
    install_tree(&dock, preset, window, cx);
    cx.global_mut::<Panels>().preset = preset.to_owned();
    schedule_save(cx);
}

pub(crate) fn set_node_effects(on: bool, window: &mut Window, cx: &mut App) {
    let Some(dock) = dock(cx) else {
        return;
    };
    if on == in_node_effects(cx) {
        return;
    }
    if on {
        let Ok(before) = DockWorkspace::save_layout_json(&dock, cx) else {
            return;
        };
        let sidebars = dock.read(cx).sidebars().clone();
        cx.global_mut::<Panels>().before_node_effects = Some((before, sidebars.clone()));
        let mut hidden = sidebars;
        hidden.left.open = false;
        hidden.right.open = false;
        dock.update(cx, |dock, cx| dock.set_sidebars(hidden, cx));
        install_tree(&dock, NODE_EFFECTS, window, cx);
        if let Some(entry) = dock.read(cx).catalog().get(ids::NODE_EFFECTS) {
            let handle = entry.focus_handle(cx);
            window.focus(&handle, cx);
        }
    } else if let Some((before, sidebars)) = cx.global_mut::<Panels>().before_node_effects.take() {
        let mut restored = dock.read(cx).sidebars().clone();
        restored.left.open = sidebars.left.open;
        restored.right.open = sidebars.right.open;
        dock.update(cx, |dock, cx| {
            dock.set_sidebars(restored, cx);
            dock.restore_layout_json(&before, true, None, window, cx)
                .detach();
        });
    }
    schedule_save(cx);
}

pub(crate) fn reset_layout(window: &mut Window, cx: &mut App) {
    if in_node_effects(cx) {
        if let Some(dock) = dock(cx) {
            install_tree(&dock, NODE_EFFECTS, window, cx);
        }
        return;
    }
    let preset = cx.global::<Panels>().preset.clone();
    apply_preset(&preset, window, cx);
}

pub(crate) fn has_backup(cx: &App) -> bool {
    cx.try_global::<Panels>()
        .and_then(|p| p.folder.as_ref())
        .is_some_and(|f| f.join(LAYOUT_BACKUP_FILE).is_file())
}

pub(crate) fn restore_backup(window: &mut Window, cx: &mut App) {
    let Some(dock) = dock(cx) else {
        return;
    };
    let Some(folder) = cx.global::<Panels>().folder.clone() else {
        return;
    };
    let Ok(raw) = fs::read_to_string(folder.join(LAYOUT_BACKUP_FILE)) else {
        return;
    };
    if let Ok(envelope) = serde_json::from_str::<WorkspaceEnvelope>(&raw)
        && layout::PRESETS.contains(&envelope.preset.as_str())
    {
        cx.global_mut::<Panels>().preset = envelope.preset;
    }
    cx.global_mut::<Panels>().before_node_effects = None;
    dock.update(cx, |dock, cx| {
        dock.restore_layout_json(&raw, false, None, window, cx)
            .detach();
    });
    schedule_save(cx);
}

pub(crate) fn set_locked(locked: bool, window: &mut Window, cx: &mut App) {
    if let Some(dock) = dock(cx) {
        dock.update(cx, |dock, cx| {
            let _ = dock.set_locked(locked, window, cx);
        });
        schedule_save(cx);
    }
}

pub(crate) fn update_side_bars(
    cx: &mut App,
    change: impl FnOnce(&mut SideBarFrameState, f32) + 'static,
) {
    in_main_window(cx, move |dock, window, cx| {
        let width = f32::from(window.bounds().size.width);
        let mut state = dock.read(cx).sidebars().clone();
        change(&mut state, width);
        dock.update(cx, |dock, cx| dock.set_sidebars(state, cx));
    });
}

pub(crate) fn reset_side_bars(cx: &mut App) {
    in_main_window(cx, |dock, window, cx| {
        let width = f32::from(window.bounds().size.width);
        let rtl = dock.read(cx).sidebars().rtl;
        let mut state = default_side_bars(false, width, cx);
        state.rtl = rtl;
        for name in state.left.panels.iter().chain(state.right.panels.iter()) {
            if dock.read(cx).floating_host().read(cx).is_floating(name) {
                let _ = DockWorkspace::dock_back_panel(dock, name, window, cx);
            }
        }
        dock.update(cx, |dock, cx| dock.set_sidebars(state, cx));
    });
}

pub(crate) fn edge_slot(state: &SideBarFrameState, left: bool) -> &SideBarSlot {
    state.slot(if left {
        state.visual_left_edge()
    } else {
        state.visual_right_edge()
    })
}

pub(crate) fn visual_edge(state: &SideBarFrameState, left: bool) -> SideBarEdge {
    if left {
        state.visual_left_edge()
    } else {
        state.visual_right_edge()
    }
}

fn schedule_save(cx: &mut App) {
    let Some(panels) = cx.try_global::<Panels>() else {
        return;
    };
    if panels.folder.is_none() {
        return;
    }
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLED_SAVE_DELAY).await;
        cx.update(save_now);
    });
    cx.global_mut::<Panels>().pending_save = Some(task);
}

fn save_now(cx: &mut App) {
    let Some(panels) = cx.try_global::<Panels>() else {
        return;
    };
    let Some(folder) = panels.folder.clone() else {
        return;
    };
    let Some(dock) = panels.dock.upgrade() else {
        return;
    };
    let preset = panels.preset.clone();
    let before = panels.before_node_effects.clone();
    let sidebars = before
        .as_ref()
        .map(|(_, s)| s.clone())
        .unwrap_or_else(|| dock.read(cx).sidebars().clone());
    let layout_json = match before {
        Some((json, _)) => Some(json),
        None => {
            let mut envelope = DockWorkspace::capture_envelope(&dock, cx);
            envelope.preset = preset;
            envelope.to_json().ok()
        }
    };
    if let Some(json) = layout_json {
        let path = folder.join(LAYOUT_FILE);
        let old = fs::read_to_string(&path).ok();
        if old.as_deref() != Some(json.as_str()) {
            if let Some(old) = old.filter(|o| serde_json::from_str::<WorkspaceEnvelope>(o).is_ok())
            {
                let _ = fs::write(folder.join(LAYOUT_BACKUP_FILE), old);
            }
            let _ = fs::write(path, json);
        }
    }
    if let Ok(json) = sidebars.to_json() {
        let _ = fs::write(folder.join(SIDE_BARS_FILE), json);
    }
}
