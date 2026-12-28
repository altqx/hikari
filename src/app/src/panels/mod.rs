mod api;
mod commands;
mod guide;
mod ids;
mod layout;
mod layout_dialogs;
mod layout_files;
mod menu;
mod notices;
mod plugin_panels;
mod saved;
mod side_bars;
mod status;
pub(crate) mod tab_layouts;
mod timing_tools;
mod view_menu;

pub(crate) use guide::focused_guide_page;
pub(crate) use view_menu::layout_rows;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fs;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    Along as _, AnyWindowHandle, App, AppContext as _, Axis, BorrowAppContext as _, Bounds,
    Context, Entity, Global, IntoElement, ParentElement as _, Pixels, Point, Render, SharedString,
    Size, Styled as _, Subscription, Task, Window, div, px, size,
};
use gpui_component::dock::{PaneNode, PaneRef};
use hikari_dock::{
    DockArea, DockError, DockEvent, DockLabels, DockLayout, DockPanelEntry, DockPlacement,
    DockWorkspace, DockWorkspaceEvent, FloatingHost, FloatingOverlay, FloatingWindowConfig,
    InsertTarget, MenuTrigger, NodeId, PaneTree, PanelCatalog, PanelHeaderDescriptor, PanelId,
    Placement, RestoreOutcome, SavedWindowBounds, ScreenRect, SideBarEdge, SideBarFrameState,
    SideBarSlot, WorkspaceEnvelope, find_panel_placement, groups_by_nearness, is_plugin_panel,
    layout_least, shown_sizes,
};
use hikari_node_panel::NodeEffects;
use hikari_panel_video::active_video_panel;
use hikari_settings::{ClashChoice, Tier, WindowId};
use hikari_shell::{
    ContextMenuEvent, ContextMenuHost, DialogHost, I18nEntity, I18nHandle, Keymap, KeymapHandle,
    LocaleChanged, PanelAction, PanelHost, PanelRegistrationStore, PluginContent, ProjectChanged,
    ProjectsHandle, SettingsHandle, active_shell_window, dispatch_floating_shortcut,
    install_pointer_focus, resize_edges, shell_window_of, watch_pointer, window_project,
};
use hikari_theme::ThemeMetrics;
use hikari_tools_ui::{ProblemsPanelView, qc_notes_panel};

use crate::assistant_wiring::{arrangement_swapped, preset_chosen};
use crate::layout_modes::{choose_mode_of, forget_mode_of};
use layout::{
    AUDIO_ABOVE_EDITOR, Area, EDITOR_SHARE, NODE_EFFECTS, PANEL_HEADER, preset_layout,
    preset_panels, typesetting_editor_width,
};
pub(crate) use layout::{
    PRESET_EDITING, PRESET_KARAOKE, PRESET_TIMING, PRESET_TRANSLATION, PRESET_TYPESETTING,
};
use layout_files::LayoutSave;
use saved::{Arrangement, LayoutNotice, QtFloat, QtNode, SavedLayoutRow, SavedLayouts};

const LAYOUT_FILE: &str = "layout.json";
const LAYOUT_BACKUP_FILE: &str = "layout-previous.json";
const NODE_EFFECTS_FILE: &str = "layout-node-effects.json";
const SETTLED_SAVE_DELAY: Duration = Duration::from_millis(2000);
const EDITOR_NATURAL_HEIGHT: f32 = 231.0;
const AUDIO_ABOVE_LOW_EDITOR: f32 = 200.0;
const PLUGIN_PANEL_WIDTH: f32 = 300.0;
const REFERENCE_HEIGHT: f32 = 160.0;
const SPELLCHECKER_HEIGHT: f32 = 200.0;
const BOTTOM_DOCK_HEIGHT: f32 = 180.0;
const TAB_GROUP_LEAST: f32 = 100.0;

const PANEL_ORDER: &[&str] = &[
    ids::VIDEO,
    ids::AUDIO,
    ids::GRID,
    ids::EDITOR,
    ids::ORIGINAL,
    ids::REFERENCE,
    ids::TIMING,
    ids::POSTPROCESSOR,
    ids::HISTORY,
    ids::SEARCH,
    ids::AUTOMATION,
    ids::SPELLCHECKER,
    ids::LOG,
    ids::STYLES,
    ids::TEMPLATE,
    ids::QC_NOTES,
    ids::REVIEW,
    ids::AGENT,
    ids::NODE_GRAPH,
    ids::NODE_INSPECTOR,
    ids::NODE_SOURCES,
    ids::EXPLORER,
    ids::SOURCE_CONTROL,
    ids::PULL_REQUESTS,
    ids::CHAPTERS,
    ids::MUX_QUEUE,
    ids::PLUGINS,
];

/// The dock and the layout of one shell window.
pub(crate) struct Panels {
    dock: Entity<DockWorkspace>,
    window: AnyWindowHandle,
    preset: String,
    saved_layout: Option<String>,
    /// A layout name that nothing goes by yet: the plugin it comes with may still be loading.
    awaited_layout: Option<String>,
    saved: SavedLayouts,
    panel_notices: Vec<LayoutNotice>,
    lock_refusal_shown: bool,
    before_node_effects: Option<(String, SideBarFrameState)>,
    menu_target: Option<String>,
    pending_save: Option<Task<()>>,
    saved_side_bars: Option<SideBarFrameState>,
    tabs: tab_layouts::WindowTabs,
    subscriptions: Vec<Subscription>,
}

pub(crate) struct ShellPanels {
    i18n: Entity<I18nEntity>,
    folder: Option<PathBuf>,
    layout_locked: bool,
    node_effects_layout: Option<String>,
    windows: BTreeMap<WindowId, Panels>,
    tabs: tab_layouts::TabStore,
}

impl Global for ShellPanels {}

impl ShellPanels {
    pub(crate) fn new(i18n: Entity<I18nEntity>, folder: Option<PathBuf>) -> Self {
        Self {
            i18n,
            folder,
            layout_locked: false,
            node_effects_layout: None,
            windows: BTreeMap::new(),
            tabs: tab_layouts::TabStore::default(),
        }
    }
}

fn panels(window: WindowId, cx: &App) -> Option<&Panels> {
    cx.try_global::<ShellPanels>()?.windows.get(&window)
}

fn panels_mut(window: WindowId, cx: &mut App) -> Option<&mut Panels> {
    if !cx.has_global::<ShellPanels>() {
        return None;
    }
    cx.global_mut::<ShellPanels>().windows.get_mut(&window)
}

fn keep_while_open(window: WindowId, subscriptions: Vec<Subscription>, cx: &mut App) {
    if let Some(panels) = panels_mut(window, cx) {
        panels.subscriptions.extend(subscriptions);
    }
}

pub(crate) fn windows(cx: &App) -> Vec<WindowId> {
    cx.try_global::<ShellPanels>()
        .map(|shell| shell.windows.keys().copied().collect())
        .unwrap_or_default()
}

fn i18n(cx: &App) -> Option<Entity<I18nEntity>> {
    cx.try_global::<ShellPanels>()
        .map(|shell| shell.i18n.clone())
}

fn folder(cx: &App) -> Option<PathBuf> {
    cx.try_global::<ShellPanels>()?.folder.clone()
}

fn shell_of(window: &Window, cx: &App) -> Option<WindowId> {
    shell_window_of(window.window_handle().window_id(), cx).filter(|id| panels(*id, cx).is_some())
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
    catalog.insert(entry);
    if is_plugin_panel(name) {
        plugin_panels::name_in(catalog, i18n, cx);
    }
    catalog.get(name)
}

/// What each floating window draws over its panels: the edges that resize it, its menus and its
/// dialogs.
struct FloatOverlay {
    menu: Entity<ContextMenuHost>,
    dialogs: Entity<DialogHost>,
}

impl Render for FloatOverlay {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .absolute()
            .inset_0()
            .children(resize_edges(window, cx))
            .child(self.menu.clone())
            .child(self.dialogs.clone())
    }
}

fn float_overlay(i18n: &Entity<I18nEntity>) -> FloatingOverlay {
    let i18n = i18n.clone();
    FloatingOverlay(Rc::new(move |window, cx| {
        let keymap = cx
            .try_global::<KeymapHandle>()
            .map(|handle| handle.0.read(cx).keymap().clone())
            .unwrap_or_else(Keymap::with_defaults);
        let win_id = window.window_handle().window_id();
        let menu = cx.new(|_| {
            let mut host = ContextMenuHost::new(i18n.clone(), keymap);
            host.bind_window(win_id);
            host
        });
        let dialogs = cx.new(|_| {
            let mut host = DialogHost::new(i18n.clone());
            host.bind_window(win_id);
            host
        });
        cx.new(|_| FloatOverlay { menu, dialogs }).into()
    }))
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

fn middle_area(window: &Window, sidebars: &SideBarFrameState, middle_min: f32, cx: &App) -> Area {
    let size = window.bounds().size;
    let (left, _, right) = sidebars.resolved_widths(f32::from(size.width), middle_min);
    Area {
        width: (f32::from(size.width) - left - right).max(320.0),
        height: (f32::from(size.height)
            - ThemeMetrics::TITLE_BAR_HEIGHT
            - hikari_shell::status_bar::status_bar_height(cx))
        .max(240.0),
        editor_natural: EDITOR_NATURAL_HEIGHT,
        typesetting_editor: None,
    }
}

#[derive(Default)]
struct LayoutRead {
    arrangement: Option<(Arrangement, serde_json::Value)>,
    notices: Vec<LayoutNotice>,
    locked: bool,
}

fn read_layout(folder: Option<&Path>) -> LayoutRead {
    let mut read = LayoutRead::default();
    let Some(path) = folder.map(|f| f.join(LAYOUT_FILE)) else {
        return read;
    };
    let raw = match fs::read(&path) {
        Ok(raw) => raw,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return read,
        Err(_) => {
            read.locked = true;
            read.notices.push(LayoutNotice::PanelLayoutLocked { path });
            return read;
        }
    };
    read.arrangement = (raw.len() <= saved::MAX_LAYOUT_BYTES)
        .then(|| serde_json::from_slice::<serde_json::Value>(&raw).ok())
        .flatten()
        .and_then(|value| Some((saved::parse_arrangement(&value)?, value)));
    if read.arrangement.is_none() {
        let notice = set_aside_layout(&path, "workspace-its-format-is-not-known");
        read.locked = matches!(notice, LayoutNotice::PanelLayoutLocked { .. });
        read.notices.push(notice);
    }
    read
}

pub(crate) fn layout_main_window_bounds(cx: &App) -> Option<gpui::WindowBounds> {
    let raw = fs::read(user_folder(cx)?.join(LAYOUT_FILE)).ok()?;
    let value = serde_json::from_slice::<serde_json::Value>(&raw).ok()?;
    saved::qt_main_window_bounds(&value)
}

fn arrangement_name(value: &serde_json::Value) -> Option<String> {
    ["saved_layout", "layout"]
        .iter()
        .find_map(|key| value.get(*key).and_then(|v| v.as_str()))
        .filter(|name| !name.is_empty())
        .map(str::to_owned)
}

fn set_aside_layout(path: &Path, problem: &'static str) -> LayoutNotice {
    match saved::keep_aside(path) {
        Some(kept) => LayoutNotice::PanelLayoutKept { problem, kept },
        None => LayoutNotice::PanelLayoutLocked {
            path: path.to_path_buf(),
        },
    }
}

fn add_panel_notice(window: WindowId, notice: LayoutNotice, cx: &mut App) {
    if let Some(panels) = panels_mut(window, cx)
        && !panels.panel_notices.contains(&notice)
    {
        panels.panel_notices.push(notice);
    }
    cx.refresh_windows();
}

fn startup_restore_rejected(window: WindowId, refused: &serde_json::Value, cx: &mut App) {
    let Some(folder) = folder(cx) else {
        return;
    };
    let notice = set_aside_layout(
        &folder.join(LAYOUT_FILE),
        "workspace-the-docking-engine-could-not",
    );
    cx.global_mut::<ShellPanels>().layout_locked |=
        matches!(notice, LayoutNotice::PanelLayoutLocked { .. });
    if let Some(panels) = panels_mut(window, cx) {
        panels.preset = PRESET_EDITING.to_owned();
        panels.name_layout(None);
    }
    tab_layouts::replace_refused(window, refused, cx);
    add_panel_notice(window, notice, cx);
}

pub(crate) fn dismiss_layout_notice(window: WindowId, cx: &mut App) {
    if let Some(panels) = panels_mut(window, cx) {
        panels.panel_notices.clear();
        panels.saved.dismiss_notices();
    }
    cx.refresh_windows();
}

pub(crate) fn build_dock(
    i18n: &Entity<I18nEntity>,
    context_menu: &Entity<ContextMenuHost>,
    window: &mut Window,
    cx: &mut App,
) -> Entity<DockWorkspace> {
    let first = !cx.has_global::<ShellPanels>();
    if first {
        install_shared(i18n, cx);
    }
    let shell = shell_window_of(window.window_handle().window_id(), cx).unwrap_or(WindowId(0));
    let catalog = PanelCatalog::new();
    let mut metas: Vec<_> = cx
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
    plugin_panels::apply_meta(&mut metas, cx);

    let folder = folder(cx);
    let window_width = f32::from(window.bounds().size.width);
    let (labels, rtl) = {
        let entity = i18n.read(cx);
        (
            DockLabels::from_i18n(entity.runtime()),
            entity.right_to_left(),
        )
    };
    let LayoutRead {
        arrangement: saved,
        notices: panel_notices,
        locked: layout_locked,
    } = read_layout(folder.as_deref().filter(|_| first));
    let docked = |panel: &str| match &saved {
        Some((Arrangement::Envelope(layout), _)) => layout.contains(&format!("\"{panel}\"")),
        _ => false,
    };
    let default_side_bars = default_side_bars(false, window_width, cx);
    let (mut sidebars, outdated) = side_bars::read(default_side_bars, docked, cx);
    sidebars.rtl = rtl;
    let area = middle_area(window, &sidebars, 0.0, cx);
    let saved_side_bars = (!first || !outdated).then(|| sidebars.clone());
    let preset = saved
        .as_ref()
        .and_then(|(arrangement, _)| arrangement.preset())
        .unwrap_or_else(|| PRESET_EDITING.to_owned());
    let saved_layouts = SavedLayouts::read(folder.as_deref(), None, i18n.read(cx).runtime());

    for name in preset_panels(PRESET_EDITING) {
        build_entry(name, &catalog, i18n, window, cx);
    }
    let catalog_for_init = catalog.clone();
    let dock = cx.new(|cx| {
        DockWorkspace::new(
            "hikari-main-dock",
            catalog.clone(),
            move |dock_area, window, cx| {
                let panel = |name: &str| catalog_for_init.get(name).map(|e| e.panel_view());
                if let Some(tree) = preset_layout(PRESET_EDITING, area, &panel, cx) {
                    dock_area.update(cx, |area, cx| area.set_center(tree, window, cx));
                }
                WorkspaceEnvelope::new(PRESET_EDITING, dock_area.read(cx).dump(cx))
            },
            sidebars,
            FloatingWindowConfig {
                labels,
                rtl,
                overlay: Some(float_overlay(i18n)),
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
        dock.set_dock_at_first_place(open_at_first_place);
        dock.set_floating_key_handler(
            Some(Arc::new(|_, event, main_window, window, cx| {
                dispatch_floating_shortcut(event, main_window, window, cx)
            })),
            cx,
        );
        for (name, width, height) in ids::MINIMUM_BODIES {
            dock.set_panel_min_size(name, Some(size(px(width), px(height))), window, cx);
        }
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

    let shell_panels = cx.global_mut::<ShellPanels>();
    shell_panels.layout_locked |= layout_locked;
    shell_panels.windows.insert(
        shell,
        Panels {
            saved_side_bars,
            dock: dock.clone(),
            window: window.window_handle(),
            preset: preset.clone(),
            saved_layout: saved
                .as_ref()
                .and_then(|(_, value)| arrangement_name(value)),
            awaited_layout: None,
            saved: saved_layouts,
            panel_notices,
            lock_refusal_shown: false,
            before_node_effects: None,
            menu_target: None,
            pending_save: None,
            tabs: tab_layouts::WindowTabs::default(),
            subscriptions: Vec::new(),
        },
    );
    cx.global_mut::<PanelHost>()
        .add_window(shell, window.window_handle());

    let restoring = saved.map(|(arrangement, value)| {
        let restored = install_arrangement(arrangement, window, cx);
        let refused = value.clone();
        let told = cx.spawn(async move |cx| {
            if !restored.await {
                cx.update(|cx| startup_restore_rejected(shell, &refused, cx));
            }
        });
        (value, told)
    });

    read_project_layouts(shell, cx);
    read_plugin_layouts(cx);
    watch_pointer(&dock, cx);
    status::follow(shell, cx);
    subscribe(shell, &dock, context_menu, cx);
    tab_layouts::open(shell, &dock, restoring, window, cx);
    api::follow(&dock, cx);
    crate::reference_wiring::follow_layout(cx);
    if window_project(shell, cx).is_some() {
        crate::secondary_panels::explorer_follows_project(shell, cx);
    }
    dock
}

fn follow_restored_layout(
    shell: WindowId,
    restore: Task<Result<RestoreOutcome, DockError>>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let _ = restore.await;
        cx.update(crate::reference_wiring::follow_layout);
        cx.update(|cx| arrangement_swapped(shell, cx));
        cx.update(|cx| stop_check_without_panel(shell, cx));
    })
    .detach();
}

/// What the windows share. It is installed with the first one.
fn install_shared(i18n: &Entity<I18nEntity>, cx: &mut App) {
    let shared = ShellPanels::new(i18n.clone(), user_folder(cx));
    cx.set_global(shared);
    hikari_dock::set_space_sharing(ids::shares_space_with, cx);
    if cx.has_global::<PanelRegistrationStore>() {
        cx.update_global::<PanelRegistrationStore, _>(|store, cx| {
            store.bind_to_dock_registry(i18n, cx);
        });
    }
    PanelHost::install(run_panel_action, cx);
    commands::register(cx);
    view_menu::register(cx);
    plugin_panels::register(cx);
    notices::register_layout_bar(cx);
    notices::open_log_from_toasts(cx);
    side_bars::follow_setting(cx);
    cx.observe_global::<PluginContent>(read_plugin_layouts)
        .detach();
    follow_projects(cx);
    install_pointer_focus(ids::shortcut_scope, cx);
    status::register_toggle_item(cx);
    tab_layouts::follow_workspace(cx);
    api::install(cx);
    cx.subscribe(i18n, |i18n, _: &LocaleChanged, cx| {
        let titles: Vec<(String, SharedString)> = cx
            .try_global::<PanelRegistrationStore>()
            .map(|store| {
                let runtime = i18n.read(cx).runtime();
                store
                    .list()
                    .into_iter()
                    .map(|desc| {
                        (
                            desc.name.into_owned(),
                            SharedString::from(runtime.get(&desc.title_ftl).into_owned()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default();
        let docks: Vec<_> = cx
            .global::<ShellPanels>()
            .windows
            .values()
            .map(|panels| panels.dock.clone())
            .collect();
        for dock in docks {
            let titles = titles.clone();
            dock.update(cx, |dock, cx| {
                dock.set_panel_titles(titles, cx);
                plugin_panels::name_in(dock.catalog(), &i18n, cx);
            });
        }
    })
    .detach();
    cx.on_window_closed(|cx, closed| {
        let shell = windows(cx).into_iter().find(|&shell| {
            panels(shell, cx).is_some_and(|panels| panels.window.window_id() == closed)
        });
        if let Some(shell) = shell {
            forget_window(shell, cx);
        }
    })
    .detach();
    cx.on_app_quit(|cx| {
        save_for_quit(cx);
        async {}
    })
    .detach();
}

/// Saves the layout of `window`, which is about to close.
pub(crate) fn save_closing(window: WindowId, cx: &mut App) {
    if windows(cx) == [window] {
        save_for_quit(cx);
    } else {
        save_now(window, cx);
    }
}

/// Saves the layout of a window that closed, then lets go of it. Its floating windows go with it.
fn forget_window(window: WindowId, cx: &mut App) {
    save_closing(window, cx);
    tab_layouts::keep_shown(window, cx);
    forget_mode_of(window, cx);
    let Some(dock) = dock(window, cx) else {
        return;
    };
    let host = dock.read(cx).floating_host().clone();
    host.update(cx, |host, cx| host.close_all_without_docking(cx));
    cx.global_mut::<ShellPanels>().windows.remove(&window);
    cx.global_mut::<PanelHost>().remove_window(window);
}

fn follow_projects(cx: &mut App) {
    let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe(&projects, |_, event: &ProjectChanged, cx| {
        read_project_layouts(event.window, cx);
    })
    .detach();
}

fn read_project_layouts(window: WindowId, cx: &mut App) {
    let root = cx
        .try_global::<ProjectsHandle>()
        .and_then(|projects| projects.0.read(cx).root(window).map(Path::to_path_buf));
    cx.update_global::<ShellPanels, _>(|shell, cx| {
        if let Some(panels) = shell.windows.get_mut(&window) {
            let i18n = shell.i18n.read(cx).runtime();
            panels.saved.set_project_root(root.as_deref(), i18n);
            panels.keep_known_layout();
        }
    });
    cx.refresh_windows();
}

fn read_plugin_layouts(cx: &mut App) {
    cx.update_global::<ShellPanels, _>(|shell, cx| {
        let Some(content) = cx.try_global::<PluginContent>() else {
            return;
        };
        let i18n = shell.i18n.read(cx).runtime();
        for panels in shell.windows.values_mut() {
            panels.saved.set_plugin_layouts(&content.layouts, i18n);
            panels.saved_layout = panels.saved_layout.take().or(panels.awaited_layout.take());
            panels.keep_known_layout();
        }
    });
    cx.refresh_windows();
}

/// Reads the saved layouts again in every window but `writer`, which just wrote them.
fn saved_layouts_written(writer: WindowId, cx: &mut App) {
    cx.update_global::<ShellPanels, _>(|shell, cx| {
        let i18n = shell.i18n.read(cx).runtime();
        for (_, panels) in shell.windows.iter_mut().filter(|(id, _)| **id != writer) {
            panels.saved.read_again(i18n);
            panels.keep_known_layout();
        }
    });
    cx.refresh_windows();
}

impl Panels {
    /// Names the layout that was just put in place.
    fn name_layout(&mut self, name: Option<String>) {
        self.awaited_layout = None;
        self.saved_layout = name;
        self.keep_known_layout();
    }

    fn keep_known_layout(&mut self) {
        let Some(name) = self.saved_layout.take() else {
            return;
        };
        self.saved_layout = self.saved.named(&name).map(str::to_owned);
        self.awaited_layout = self.saved_layout.is_none().then_some(name);
    }
}

fn move_out_of_side_bar(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    dock.update(cx, |dock, cx| {
        dock.sidebars_mut().remove_panel(name);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
    });
    if let Some(entry) = dock.read(cx).catalog().get(name)
        && !timing_tools::has_place(dock, name, cx)
    {
        DockWorkspace::dock_in_place(dock, &entry, window, cx);
    }
    show_panel(dock, name, window, cx);
}

fn subscribe(
    shell: WindowId,
    dock: &Entity<DockWorkspace>,
    context_menu: &Entity<ContextMenuHost>,
    cx: &mut App,
) {
    let dock_for_menu = dock.downgrade();
    cx.subscribe(context_menu, move |_, event: &ContextMenuEvent, cx| {
        if matches!(event, ContextMenuEvent::Closed) {
            let _ = dock_for_menu.update(cx, |dock, cx| dock.close_panel_menu(cx));
        }
    })
    .detach();
    cx.subscribe(dock, move |_, event: &DockWorkspaceEvent, cx| match event {
        DockWorkspaceEvent::MenuRequested {
            panel_name,
            trigger,
            anchor,
            button,
            window,
            ..
        } => menu::open_panel_menu(
            shell,
            panel_name,
            *trigger == MenuTrigger::FloatingWindowMenu,
            *anchor,
            *button,
            *window,
            cx,
        ),
        DockWorkspaceEvent::SideBarsChanged | DockWorkspaceEvent::PanelsDropped => {
            schedule_save(shell, cx)
        }
        DockWorkspaceEvent::FloatingPanelsClosed => stop_check_without_panel(shell, cx),
        DockWorkspaceEvent::LayoutChangeRefused { .. } => notices::say_layout_is_locked(shell, cx),
        DockWorkspaceEvent::DraggedOutOfSideBar { panel_name } => {
            let name = panel_name.clone();
            in_shell_window(shell, cx, move |dock, window, cx| {
                move_out_of_side_bar(dock, &name, window, cx);
            });
        }
        DockWorkspaceEvent::PanelShown { .. }
        | DockWorkspaceEvent::PanelHovered { .. }
        | DockWorkspaceEvent::ClickMovedFocus { .. } => {}
    })
    .detach();
    let area = dock.read(cx).dock_area().clone();
    cx.subscribe(&area, move |_, event: &DockEvent, cx| {
        if matches!(event, DockEvent::LayoutChanged) {
            schedule_save(shell, cx);
        }
    })
    .detach();
    crate::assistant_wiring::follow_original_panel(dock, cx);
    crate::ai_review::follow_original_panel(dock, cx);
    follow_notes_title(dock, cx);
}

/// The notes panel of a `.hss` has another title than that of the other formats.
fn follow_notes_title(dock: &Entity<DockWorkspace>, cx: &mut App) {
    let Some(notes) = qc_notes_panel(cx) else {
        return;
    };
    let retitle =
        |dock: &Entity<DockWorkspace>, notes: &Entity<ProblemsPanelView>, cx: &mut App| {
            let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
                return;
            };
            let title = i18n.read(cx).get(notes.read(cx).title_id()).into_owned();
            let title = SharedString::from(title);
            let entry = dock.read(cx).catalog().get(ids::QC_NOTES);
            if entry.is_some_and(|entry| entry.title() != title) {
                dock.update(cx, |dock, cx| {
                    dock.set_panel_title(ids::QC_NOTES, title, cx)
                });
            }
        };
    retitle(dock, &notes, cx);
    let weak = dock.downgrade();
    cx.observe(&notes, move |notes, cx| {
        if let Some(dock) = weak.upgrade() {
            retitle(&dock, &notes, cx);
        }
    })
    .detach();
    cx.observe(dock, move |dock, cx| retitle(&dock, &notes, cx))
        .detach();
}

pub(crate) fn dock(window: WindowId, cx: &App) -> Option<Entity<DockWorkspace>> {
    panels(window, cx).map(|panels| panels.dock.clone())
}

pub(crate) fn is_locked(window: WindowId, cx: &App) -> bool {
    panels(window, cx).is_some_and(|panels| panels.dock.read(cx).is_locked(cx))
}

pub(crate) fn current_preset(window: WindowId, cx: &App) -> Option<String> {
    panels(window, cx).map(|p| p.preset.clone())
}

/// The preset the active main window is in or started from.
pub(crate) fn base_preset(cx: &App) -> String {
    current_preset(active_shell_window(cx), cx).unwrap_or_else(|| PRESET_EDITING.to_owned())
}

pub(crate) fn in_karaoke_layout(cx: &App) -> bool {
    current_preset(active_shell_window(cx), cx).as_deref() == Some(PRESET_KARAOKE)
}

pub(crate) fn in_node_effects(window: WindowId, cx: &App) -> bool {
    panels(window, cx).is_some_and(|p| p.before_node_effects.is_some())
}

/// Runs `f` with the dock of `shell` after the current update, unless that window closed.
pub(crate) fn in_shell_window(
    shell: WindowId,
    cx: &mut App,
    f: impl FnOnce(&Entity<DockWorkspace>, &mut Window, &mut App) + 'static,
) {
    let Some(window) = panels(shell, cx).map(|panels| panels.window) else {
        return;
    };
    cx.defer(move |cx| {
        let _ = window.update(cx, |_, window, cx| {
            if let Some(dock) = dock(shell, cx) {
                f(&dock, window, cx);
            }
        });
    });
}

fn run_panel_action(name: &str, action: PanelAction, window: &mut Window, cx: &mut App) {
    let Some(dock) = shell_of(window, cx).and_then(|shell| dock(shell, cx)) else {
        return;
    };
    match action {
        PanelAction::Show => show_uncovered(&dock, name, window, cx),
        PanelAction::Toggle => {
            let shown = dock.read(cx);
            if shown.is_panel_shown(name, cx) && !shown.is_covered(name, cx) {
                hide_panel(&dock, name, window, cx);
            } else {
                show_uncovered(&dock, name, window, cx);
            }
        }
        PanelAction::Float => {
            if !dock.read(cx).is_panel_shown(name, cx) {
                show_panel(&dock, name, window, cx);
            }
            DockWorkspace::toggle_floating(&dock, name, window, cx).detach();
        }
        PanelAction::Close => {
            if name == ids::REFERENCE {
                crate::reference_wiring::close_reference(cx);
            }
            close_panel(&dock, name, window, cx);
        }
    }
}

fn show_uncovered(dock: &Entity<DockWorkspace>, name: &str, window: &mut Window, cx: &mut App) {
    show_panel(dock, name, window, cx);
    dock.update(cx, |dock, cx| dock.uncover_panel(name, cx));
}

pub(crate) fn show_panel_without_focus(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    let focused = window.focused(cx);
    show_panel(dock, name, window, cx);
    match focused {
        Some(focused) => window.focus(&focused, cx),
        None => window.blur(cx),
    }
}

pub(crate) fn show_panel(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    place_panel(dock, name, window, cx);
    if let Some(panel) = guide::spellchecker(dock.read(cx), name) {
        hikari_spelling_ui::check_shown_panel(&panel, cx);
    }
}

fn place_panel(dock: &Entity<DockWorkspace>, name: &str, window: &mut Window, cx: &mut App) {
    let Ok(entry) = dock.update(cx, |dock, cx| dock.ensure_entry(name, window, cx)) else {
        return;
    };
    if !timing_tools::has_place(dock, name, cx) {
        if DockWorkspace::reopen_floating(dock, name, window, cx) {
            schedule_save_of(window, cx);
            return;
        }
        let first_side_bar = plugin_side_bar(&entry, dock.read(cx).sidebars())
            .filter(|_| !dock.read(cx).remembers_place(name));
        if let Some(edge) = first_side_bar {
            dock.update(cx, |dock, cx| {
                let _ = dock.move_panel_to_sidebar(name, edge, window, cx);
            });
        } else {
            DockWorkspace::dock_in_place(dock, &entry, window, cx);
        }
    }
    dock.update(cx, |dock, cx| {
        let _ = dock.show_panel(name, window, cx);
        cx.emit(DockWorkspaceEvent::SideBarsChanged);
        dock.floating_host()
            .clone()
            .update(cx, |host, cx| host.keep_on_screen(cx));
    });
}

/// The side bar a plugin's panel first opens in; one that belongs at the bottom opens in no side bar.
fn plugin_side_bar(entry: &DockPanelEntry, bars: &SideBarFrameState) -> Option<SideBarEdge> {
    if !is_plugin_panel(entry.name()) {
        return None;
    }
    match entry.meta().preferred_placement {
        DockPlacement::Left => Some(visual_edge(bars, true)),
        DockPlacement::Right => Some(visual_edge(bars, false)),
        _ => None,
    }
}

fn open_at_first_place(
    dock: &Entity<DockWorkspace>,
    entry: &DockPanelEntry,
    window: &mut Window,
    cx: &mut App,
) {
    let catalog = dock.read(cx).catalog().clone();
    let area = dock.read(cx).dock_area().clone();
    let least = panel_least_map(dock.read(cx), cx);
    let anchor_of = |name: &str, cx: &App| catalog.get(name).map(|e| e.panel_id(cx));
    let name = entry.name().to_owned();
    let plugin_area = is_plugin_panel(&name).then(|| entry.meta().preferred_placement);
    let editor = anchor_of(ids::EDITOR, cx);
    let grid = anchor_of(ids::GRID, cx);
    let audio = anchor_of(ids::AUDIO, cx);
    let original = anchor_of(ids::ORIGINAL, cx);
    let bottom_row: Vec<_> = ids::BOTTOM_DOCKS
        .into_iter()
        .filter(|other| *other != name)
        .filter_map(|other| anchor_of(other, cx))
        .collect();
    area.update(cx, |area, cx| {
        let container = placement_container_size(area, DockPlacement::Center);
        let panel_id = entry.panel_id(cx);
        if name == ids::AUDIO
            && let Some(editor) = editor
        {
            make_room_above_low_editor(area, editor, original, &least, window, cx);
        }
        let Some(place) = area.layout(DockPlacement::Center).map(|tree| {
            let node_of = |id| tree.find_panel_node(id);
            let grid_node = grid.and_then(node_of);
            if matches!(name.as_str(), ids::STYLES | ids::TEMPLATE)
                && let Some(node) = editor.and_then(node_of)
            {
                FirstPlace::TabOf(node)
            } else if name == ids::AUDIO
                && let Some(node) = editor.and_then(node_of)
            {
                let height = node_size_in_tree(tree.root(), node, container)
                    .map_or(0.0, |size| f32::from(size.height));
                let above = groups_above(tree, node, &[original]);
                FirstPlace::Beside(Slot {
                    node: above.last().copied().unwrap_or(node),
                    side: Placement::Top,
                    wanted: AUDIO_ABOVE_EDITOR
                        .min(height - EDITOR_NATURAL_HEIGHT)
                        .max(PANEL_HEADER * 2.0),
                    giver: Some(node),
                })
            } else if name == ids::VIDEO
                && let Some(node) = editor.and_then(node_of)
            {
                let mut column = groups_above(tree, node, &[audio, original]);
                column.reverse();
                column.push(node);
                FirstPlace::LeftOfColumn(column)
            } else if ids::BOTTOM_DOCKS.contains(&name.as_str())
                || plugin_area == Some(DockPlacement::Bottom)
            {
                let row = bottom_row.iter().find_map(|id| node_of(*id));
                match (row, grid_node) {
                    (Some(node), _) => FirstPlace::TabOf(node),
                    (None, Some(node)) if name == ids::REFERENCE => FirstPlace::Beside(Slot {
                        node,
                        side: Placement::Bottom,
                        wanted: REFERENCE_HEIGHT,
                        giver: None,
                    }),
                    _ => FirstPlace::Beside(Slot {
                        node: tree.root().id(),
                        side: Placement::Bottom,
                        wanted: if name == ids::SPELLCHECKER {
                            SPELLCHECKER_HEIGHT
                        } else {
                            BOTTOM_DOCK_HEIGHT
                        },
                        giver: None,
                    }),
                }
            } else if plugin_area == Some(DockPlacement::Left) {
                FirstPlace::Beside(Slot {
                    node: tree.root().id(),
                    side: Placement::Left,
                    wanted: PLUGIN_PANEL_WIDTH,
                    giver: None,
                })
            } else if name != ids::EXPLORER
                && let Some(column) = grid_node.and_then(|node| column_right_of(tree, node))
            {
                FirstPlace::TabOf(column)
            } else {
                let node = grid_node.unwrap_or_else(|| tree.root().id());
                let room = node_size_in_tree(tree.root(), node, container)
                    .map_or(container.width, |size| size.width);
                let own = least
                    .get(&panel_id)
                    .map_or(TAB_GROUP_LEAST, |size| f32::from(size.width));
                let own = plugin_area.map_or(own, |_| own.max(PLUGIN_PANEL_WIDTH));
                let room = f32::from(room);
                let (side, wanted) = if name == ids::EXPLORER {
                    (Placement::Left, own.max((room / 5.0).round()))
                } else {
                    (Placement::Right, own.min((room / 3.0).round()))
                };
                FirstPlace::Beside(Slot {
                    node,
                    side,
                    wanted,
                    giver: None,
                })
            }
        }) else {
            return;
        };
        area.add_panel_view(entry.panel_view(), DockPlacement::Center, None, window, cx);
        match place {
            FirstPlace::TabOf(node) => area.move_panel(
                panel_id,
                InsertTarget::Tabs {
                    node,
                    ix: None,
                    activate: true,
                },
                window,
                cx,
            ),
            FirstPlace::LeftOfColumn(column) => {
                split_left_of_column(area, panel_id, &column, &least, window, cx);
                tab_when_too_tight(area, panel_id, &least, window, cx);
            }
            FirstPlace::Beside(slot) => {
                let before = split_beside(area, panel_id, slot, &least, window, cx);
                if tab_when_too_tight(area, panel_id, &least, window, cx)
                    && let Some((split, sizes)) = before
                {
                    area.set_split_sizes(split, sizes, window, cx);
                }
            }
        }
    });
}

struct Slot {
    node: NodeId,
    side: Placement,
    wanted: f32,
    giver: Option<NodeId>,
}

enum FirstPlace {
    TabOf(NodeId),
    Beside(Slot),
    LeftOfColumn(Vec<NodeId>),
}

fn make_room_above_low_editor(
    area: &mut DockArea,
    editor: PanelId,
    original: Option<PanelId>,
    least: &HashMap<PanelId, Size<Pixels>>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let container = placement_container_size(area, DockPlacement::Center);
    let grown = area.layout(DockPlacement::Center).and_then(|tree| {
        let node = tree.find_panel_node(editor)?;
        let height = f32::from(node_size_in_tree(tree.root(), node, container)?.height);
        let alone = groups_above(tree, node, &[original]).is_empty();
        (alone && height < EDITOR_NATURAL_HEIGHT).then_some(())?;
        let wanted = EDITOR_NATURAL_HEIGHT + AUDIO_ABOVE_LOW_EDITOR;
        resize_in_tree(tree, node, Axis::Vertical, wanted, container, least)
    });
    if let Some((split, sizes)) = grown {
        area.set_split_sizes(split, sizes, window, cx);
    }
}

/// The groups directly above `node` that hold one of `panels`, nearest first.
fn groups_above(tree: &PaneTree, node: NodeId, panels: &[Option<PanelId>]) -> Vec<NodeId> {
    let holds = |child: &PaneNode| match child.kind() {
        PaneRef::Tabs { panels: held, .. } => held.iter().any(|id| panels.contains(&Some(*id))),
        PaneRef::Split { .. } => false,
    };
    let mut found = None;
    find_deepest_split(
        tree.root(),
        node,
        Axis::Vertical,
        Size::default(),
        &mut found,
    );
    let children = found.and_then(|(split, ix, _)| match tree.find_node(split)?.kind() {
        PaneRef::Split { children, .. } if children[ix].id() == node => Some(&children[..ix]),
        _ => None,
    });
    children
        .into_iter()
        .flat_map(|above| above.iter().rev())
        .take_while(|child| holds(child))
        .map(PaneNode::id)
        .collect()
}

/// Puts `panel` left of a whole column of groups, which are neighbours in one split, top to bottom.
fn split_left_of_column(
    area: &mut DockArea,
    panel: PanelId,
    column: &[NodeId],
    least: &HashMap<PanelId, Size<Pixels>>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) {
    let container = placement_container_size(area, DockPlacement::Center);
    let Some((width, heights, rows, groups)) =
        area.layout(DockPlacement::Center).and_then(|tree| {
            let (top, rest) = column.split_first()?;
            let width = node_size_in_tree(tree.root(), *top, container)?.width;
            let heights: Vec<f32> = column
                .iter()
                .filter_map(|node| node_size_in_tree(tree.root(), *node, container))
                .map(|size| f32::from(size.height))
                .collect();
            let rows =
                joined_slots(tree, *top, Placement::Top, container).map(|(_, ix, mut rows)| {
                    rows.splice(ix..ix + column.len(), [heights.iter().sum()]);
                    rows
                });
            let groups: Vec<(Vec<PanelId>, usize)> = rest
                .iter()
                .filter_map(|node| match tree.find_node(*node)?.kind() {
                    PaneRef::Tabs { panels, active_ix } => Some((panels.to_vec(), active_ix)),
                    PaneRef::Split { .. } => None,
                })
                .collect();
            Some((f32::from(width), heights, rows, groups))
        })
    else {
        return;
    };
    let beside = Slot {
        node: column[0],
        side: Placement::Left,
        wanted: (width * (1.0 - EDITOR_SHARE)).round(),
        giver: None,
    };
    split_beside(area, panel, beside, least, window, cx);
    let mut above = column[0];
    for ((panels, active), height) in groups.iter().zip(&heights[1..]) {
        for (ix, moved) in panels.iter().enumerate() {
            let target = if ix == 0 {
                InsertTarget::Split {
                    node: above,
                    placement: Placement::Bottom,
                    size: Some(px(*height)),
                }
            } else {
                InsertTarget::Tabs {
                    node: above,
                    ix: None,
                    activate: ix == *active,
                }
            };
            area.move_panel(*moved, target, window, cx);
            if let Some(node) = area
                .layout(DockPlacement::Center)
                .and_then(|tree| tree.find_panel_node(*moved))
            {
                above = node;
            }
        }
    }
    if groups.is_empty() {
        return;
    }
    for (member, sizes) in [(Some(above), Some(heights)), (None, rows)] {
        let split = area.layout(DockPlacement::Center).and_then(|tree| {
            let node = member.or_else(|| tree.find_panel_node(panel))?;
            let mut found = None;
            find_deepest_split(tree.root(), node, Axis::Vertical, container, &mut found);
            found
        });
        if let (Some((split, ..)), Some(sizes)) = (split, sizes) {
            area.set_split_sizes(split, sizes.into_iter().map(px).collect(), window, cx);
        }
    }
}

fn column_right_of(tree: &PaneTree, node: NodeId) -> Option<NodeId> {
    let mut found = None;
    find_deepest_split(
        tree.root(),
        node,
        Axis::Horizontal,
        Size::default(),
        &mut found,
    );
    let (split, ix, _) = found?;
    let PaneRef::Split { children, .. } = tree.find_node(split)?.kind() else {
        return None;
    };
    let next = children.get(ix + 1)?;
    (children[ix].id() == node && matches!(next.kind(), PaneRef::Tabs { .. })).then(|| next.id())
}

fn joined_slots(
    tree: &PaneTree,
    node: NodeId,
    side: Placement,
    container: Size<Pixels>,
) -> Option<(NodeId, usize, Vec<f32>)> {
    let wanted_axis = side.axis();
    let root = tree.root();
    let (split, ix, total) = if root.id() == node {
        let PaneRef::Split { children, .. } = root.kind() else {
            return None;
        };
        let total = container.along(wanted_axis);
        let ix = match side {
            Placement::Left | Placement::Top => 0,
            _ => children.len().checked_sub(1)?,
        };
        (root, ix, f32::from(total))
    } else {
        let mut found = None;
        find_deepest_split(root, node, wanted_axis, container, &mut found);
        let (id, ix, total) = found?;
        (tree.find_node(id)?, ix, total)
    };
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = split.kind()
    else {
        return None;
    };
    let joins = axis == wanted_axis && (root.id() == node || children[ix].id() == node);
    joins.then(|| (split.id(), ix, shown_sizes(sizes, total)))
}

fn split_beside(
    area: &mut DockArea,
    panel: PanelId,
    slot: Slot,
    least: &HashMap<PanelId, Size<Pixels>>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> Option<(NodeId, Vec<Pixels>)> {
    let Slot {
        node,
        side,
        wanted,
        giver,
    } = slot;
    let axis = side.axis();
    let before = matches!(side, Placement::Left | Placement::Top);
    let container = placement_container_size(area, DockPlacement::Center);
    let (joined, room) = area.layout(DockPlacement::Center).map(|tree| {
        let room = node_size_in_tree(tree.root(), node, container);
        (joined_slots(tree, node, side, container), room)
    })?;
    area.move_panel(
        panel,
        InsertTarget::Split {
            node,
            placement: side,
            size: Some(px(wanted)),
        },
        window,
        cx,
    );
    let (ix, mut slots) = match &joined {
        Some((_, ix, slots)) => (*ix, slots.clone()),
        None => (0, vec![f32::from(room?.along(axis))]),
    };
    let at = if before { ix } else { ix + 1 };
    slots.insert(at, 0.0);
    let edit = area.layout(DockPlacement::Center).and_then(|tree| {
        let own = tree.find_panel_node(panel)?;
        let mut found = None;
        find_deepest_split(tree.root(), own, axis, container, &mut found);
        let (split, own_ix, _) = found?;
        let PaneRef::Split { children, .. } = tree.find_node(split)?.kind() else {
            return None;
        };
        if own_ix != at || children.len() != slots.len() {
            return None;
        }
        let mins: Vec<f32> = children
            .iter()
            .map(|child| layout_least(child, axis, least))
            .collect();
        let mut given = slots.clone();
        if let Some(giver) = children.iter().position(|child| Some(child.id()) == giver) {
            let gift = wanted
                .max(mins[at])
                .min(slots[giver] - mins[giver])
                .max(0.0);
            given[giver] -= gift;
            given[at] += gift;
        }
        let sizes = resize_split_slots(&given, &mins, at, wanted)
            .or_else(|| (given[at] > 0.0).then_some(given))?;
        Some((split, sizes))
    });
    if let Some((split, sizes)) = edit {
        area.set_split_sizes(split, sizes.into_iter().map(px).collect(), window, cx);
    }
    joined.map(|(split, _, sizes)| (split, sizes.into_iter().map(px).collect()))
}

fn tab_when_too_tight(
    area: &mut DockArea,
    panel: PanelId,
    least: &HashMap<PanelId, Size<Pixels>>,
    window: &mut Window,
    cx: &mut Context<DockArea>,
) -> bool {
    let container = placement_container_size(area, DockPlacement::Center);
    let nearest = area.layout(DockPlacement::Center).and_then(|tree| {
        let root = tree.root();
        let fits = [Axis::Horizontal, Axis::Vertical]
            .into_iter()
            .all(|axis| layout_least(root, axis, least) <= f32::from(container.along(axis)));
        if fits {
            return None;
        }
        let own = tree.find_panel_node(panel)?;
        let mut places = Vec::new();
        group_places(root, Bounds::new(Point::default(), container), &mut places);
        let own_place = places.iter().find(|(id, _)| *id == own)?.1;
        places.retain(|(id, _)| *id != own);
        let rects: Vec<_> = places.iter().map(|(_, rect)| *rect).collect();
        let first = *groups_by_nearness(own_place, &rects).first()?;
        Some(places[first].0)
    });
    let Some(node) = nearest else {
        return false;
    };
    area.move_panel(
        panel,
        InsertTarget::Tabs {
            node,
            ix: None,
            activate: true,
        },
        window,
        cx,
    );
    true
}

fn group_places(node: &PaneNode, bounds: Bounds<Pixels>, out: &mut Vec<(NodeId, ScreenRect)>) {
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        out.push((node.id(), ScreenRect::from_gpui(bounds)));
        return;
    };
    let mut origin = bounds.origin;
    let resolved = shown_sizes(sizes, f32::from(bounds.size.along(axis)));
    for (child, extent) in children.iter().zip(resolved) {
        let mut child_size = bounds.size;
        match axis {
            Axis::Horizontal => child_size.width = px(extent),
            Axis::Vertical => child_size.height = px(extent),
        }
        group_places(child, Bounds::new(origin, child_size), out);
        match axis {
            Axis::Horizontal => origin.x += px(extent),
            Axis::Vertical => origin.y += px(extent),
        }
    }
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
    stop_closed_check(dock, name, cx);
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
    stop_closed_check(dock, name, cx);
}

pub(crate) fn sync_plugin_panels_in_windows(
    known: &BTreeSet<String>,
    removed: Vec<String>,
    cx: &mut App,
) {
    if !cx.has_global::<ShellPanels>() {
        cx.refresh_windows();
        return;
    }
    if let Some(i18n) = i18n(cx)
        && cx.has_global::<PanelRegistrationStore>()
    {
        cx.update_global::<PanelRegistrationStore, _>(|store, cx| {
            store.bind_to_dock_registry(&i18n, cx);
        });
    }
    let shared_i18n = i18n(cx);
    for shell in windows(cx) {
        let mut window_removed: BTreeSet<String> = removed.iter().cloned().collect();
        if let Some(dock) = dock(shell, cx) {
            let dock = dock.read(cx);
            for name in dock.catalog().names() {
                if is_plugin_panel(&name) && !known.contains(&name) {
                    window_removed.insert(name);
                }
            }
            for name in dock
                .sidebars()
                .left
                .panels
                .iter()
                .chain(&dock.sidebars().right.panels)
            {
                if is_plugin_panel(name) && !known.contains(name) {
                    window_removed.insert(name.clone());
                }
            }
            if let Some(i18n) = &shared_i18n {
                plugin_panels::name_in(dock.catalog(), i18n, cx);
            }
        }
        if let Some(panels) = panels_mut(shell, cx) {
            for name in &window_removed {
                if let Some((_, before)) = &mut panels.before_node_effects {
                    before.remove_panel(name);
                }
                if let Some(saved) = &mut panels.saved_side_bars {
                    saved.remove_panel(name);
                }
            }
        }
        if !window_removed.is_empty() {
            in_shell_window(shell, cx, move |dock, window, cx| {
                for name in window_removed {
                    if registered(&name, cx) {
                        continue;
                    }
                    close_unregistered_plugin_panel(dock, &name, window, cx);
                }
            });
        }
    }
    cx.refresh_windows();
}

fn close_unregistered_plugin_panel(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    if dock.read(cx).floating_host().read(cx).is_floating(name) {
        let host = dock.read(cx).floating_host().clone();
        host.update(cx, |host, cx| {
            host.close_panel_without_docking(name, cx);
        });
    }
    if dock.read(cx).sidebars().contains_panel(name).is_some() {
        dock.update(cx, |dock, cx| {
            dock.sidebars_mut().remove_panel(name);
            cx.emit(DockWorkspaceEvent::SideBarsChanged);
        });
    }
    if let Some(entry) = dock.read(cx).catalog().get(name) {
        let area = dock.read(cx).dock_area().clone();
        let panel_id = entry.panel_id(cx);
        if find_panel_placement(area.read(cx), panel_id).is_some() {
            area.update(cx, |area, cx| {
                entry.remove_from_dock(area, window, cx);
            });
        }
        dock.read(cx).catalog().remove(name);
    }
    dock.update(cx, |_, cx| cx.notify());
}

/// Closes a docked or floating panel. One in a side bar keeps its icon, as in qt-final.
pub(crate) fn close_unless_in_side_bar(
    dock: &Entity<DockWorkspace>,
    name: &str,
    window: &mut Window,
    cx: &mut App,
) {
    if dock.read(cx).sidebars().contains_panel(name).is_none() {
        close_panel(dock, name, window, cx);
    }
}

fn stop_check_without_panel(shell: WindowId, cx: &mut App) {
    if let Some(dock) = dock(shell, cx)
        && !timing_tools::has_place(&dock, ids::SPELLCHECKER, cx)
    {
        stop_closed_check(&dock, ids::SPELLCHECKER, cx);
    }
}

fn stop_closed_check(dock: &Entity<DockWorkspace>, name: &str, cx: &mut App) {
    if let Some(panel) = guide::spellchecker(dock.read(cx), name) {
        panel.update(cx, |panel, cx| panel.stop(cx));
    }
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
    let i18n = cx.global::<ShellPanels>().i18n.clone();
    let sidebars = dock.read(cx).sidebars().clone();
    let in_the_middle = |name: &&&str| sidebars.contains_panel(name).is_none();
    for name in preset_panels(tree_for).iter().filter(in_the_middle) {
        build_entry(name, &catalog, &i18n, window, cx);
    }
    let middle_min = dock.read(cx).middle_least_width(cx);
    let mut area_size = middle_area(window, &sidebars, middle_min, cx);
    if let Some(editor) = crate::assistant_wiring::line_editor(dock, cx) {
        let editor = editor.read(cx);
        let width = typesetting_editor_width(area_size.width, editor.wide_width());
        let height = PANEL_HEADER + editor.least_height_at(width, window);
        area_size.typesetting_editor = Some((width, height));
    }
    let panel = |name: &str| {
        catalog
            .get(name)
            .filter(|_| in_the_middle(&&name))
            .map(|e| e.panel_view())
    };
    let Some(tree) = preset_layout(tree_for, area_size, &panel, cx) else {
        return;
    };
    set_center(dock, tree, window, cx);
}

fn set_center(dock: &Entity<DockWorkspace>, tree: DockLayout, window: &mut Window, cx: &mut App) {
    let area = dock.update(cx, |dock, cx| {
        dock.clear_floats_and_places(cx);
        dock.dock_area().clone()
    });
    area.update(cx, |area, cx| {
        area.set_locked(false, window, cx);
        clear_edge_docks(area, window, cx);
        area.set_center(tree, window, cx);
    });
}

fn install_qt_floats(
    dock: &Entity<DockWorkspace>,
    main: &QtNode,
    floats: &[QtFloat],
    window: &mut Window,
    cx: &mut App,
) -> Vec<Task<Result<AnyWindowHandle, DockError>>> {
    let host = dock.read(cx).floating_host().clone();
    host.update(cx, |host, cx| host.close_all_without_docking(cx));
    let catalog = dock.read(cx).catalog().clone();
    let i18n = cx.global::<ShellPanels>().i18n.clone();
    let sidebars = dock.read(cx).sidebars().clone();
    let mut opening = Vec::new();
    let mut taken: Vec<String> = main.panels().into_iter().map(str::to_owned).collect();
    for (index, float) in floats.iter().enumerate() {
        let names: Vec<String> = float
            .tree
            .panels()
            .into_iter()
            .filter(|name| sidebars.contains_panel(name).is_none())
            .filter(|name| !taken.iter().any(|t| t == name))
            .map(str::to_owned)
            .collect();
        for name in &names {
            build_entry(name, &catalog, &i18n, window, cx);
        }
        let panels: Vec<_> = names
            .iter()
            .filter_map(|name| catalog.get(name))
            .map(|entry| {
                let placement = entry.meta().preferred_placement;
                (entry, placement)
            })
            .collect();
        let panel = |name: &str| {
            names
                .iter()
                .any(|n| n == name)
                .then(|| catalog.get(name).map(|e| e.panel_view()))
                .flatten()
        };
        let Some(layout) = float.tree.to_layout(&panel, cx) else {
            continue;
        };
        taken.extend(names.iter().cloned());
        let bounds = float
            .bounds
            .map(SavedWindowBounds::from_gpui)
            .unwrap_or_else(|| SavedWindowBounds::default_floating(index));
        opening.push(FloatingHost::open_floating_layout(
            host.clone(),
            layout,
            panels,
            bounds,
            cx,
        ));
    }
    opening
}

fn install_qt_tree(
    dock: &Entity<DockWorkspace>,
    tree: &QtNode,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let catalog = dock.read(cx).catalog().clone();
    let i18n = cx.global::<ShellPanels>().i18n.clone();
    let sidebars = dock.read(cx).sidebars().clone();
    let docked: Vec<&str> = tree
        .panels()
        .into_iter()
        .filter(|name| sidebars.contains_panel(name).is_none())
        .collect();
    for name in &docked {
        build_entry(name, &catalog, &i18n, window, cx);
    }
    let panel = |name: &str| {
        docked
            .contains(&name)
            .then(|| catalog.get(name).map(|e| e.panel_view()))
            .flatten()
    };
    let Some(layout) = tree.to_layout(&panel, cx) else {
        return false;
    };
    set_center(dock, layout, window, cx);
    true
}

/// Shows `arrangement`. The task ends when its floating windows are open; `false` when it could
/// not be shown.
fn install_arrangement(arrangement: Arrangement, window: &mut Window, cx: &mut App) -> Task<bool> {
    let Some(shell) = shell_of(window, cx) else {
        return Task::ready(false);
    };
    let Some(panels) = panels_mut(shell, cx) else {
        return Task::ready(false);
    };
    let dock = panels.dock.clone();
    if let Some(preset) = arrangement.preset() {
        panels.preset = preset;
    }
    if let Some((_, before)) = drop_node_effects(shell, cx) {
        let mut restored = dock.read(cx).sidebars().clone();
        restored.left.open = before.left.open;
        restored.right.open = before.right.open;
        dock.update(cx, |dock, cx| dock.set_sidebars(restored, cx));
    }
    match arrangement {
        Arrangement::Envelope(raw) => {
            let restored = dock.update(cx, |dock, cx| {
                dock.restore_layout_json(&raw, false, None, window, cx)
            });
            cx.spawn(async move |cx| {
                let restored = restored.await;
                cx.update(|cx| arrangement_shown(shell, cx));
                cx.update(|cx| stop_check_without_panel(shell, cx));
                matches!(restored, Ok(RestoreOutcome::Restored(_)))
            })
        }
        Arrangement::Qt {
            locked,
            tree,
            floats,
            ..
        } => {
            if !install_qt_tree(&dock, &tree, window, cx) {
                return Task::ready(false);
            }
            let opening = install_qt_floats(&dock, &tree, &floats, window, cx);
            lock(&dock, locked && floats.is_empty(), window, cx);
            arrangement_shown(shell, cx);
            cx.spawn(async move |cx| {
                for window in opening {
                    let _ = window.await;
                }
                cx.update(|cx| stop_check_without_panel(shell, cx));
                true
            })
        }
        Arrangement::Preset { preset, locked } => {
            let host = dock.read(cx).floating_host().clone();
            host.update(cx, |host, cx| host.close_all_without_docking(cx));
            install_tree(&dock, &preset, window, cx);
            lock(&dock, locked, window, cx);
            arrangement_shown(shell, cx);
            stop_check_without_panel(shell, cx);
            Task::ready(true)
        }
    }
}

fn arrangement_shown(shell: WindowId, cx: &mut App) {
    crate::reference_wiring::follow_layout(cx);
    pause_video_without_panel(shell, cx);
    arrangement_swapped(shell, cx);
}

fn pause_video_without_panel(shell: WindowId, cx: &mut App) {
    let shown = dock(shell, cx).is_none_or(|dock| dock.read(cx).is_panel_shown(ids::VIDEO, cx));
    if shown || shell != active_shell_window(cx) {
        return;
    }
    if let Some(video) = active_video_panel(cx) {
        video.update(cx, |video, cx| {
            if video.is_playing() {
                video.toggle_play_pause_opt(None, cx);
            }
        });
    }
}

fn lock(dock: &Entity<DockWorkspace>, locked: bool, window: &mut Window, cx: &mut App) {
    dock.update(cx, |dock, cx| {
        let _ = dock.set_locked(locked, window, cx);
    });
}

pub(crate) fn apply_preset(preset: &str, window: &mut Window, cx: &mut App) {
    let Some(shell) = shell_of(window, cx) else {
        return;
    };
    arrange_preset(preset, window, cx);
    preset_chosen(preset, shell, cx);
}

fn arrange_preset(preset: &str, window: &mut Window, cx: &mut App) {
    let Some((shell, dock)) = shell_and_dock(window, cx) else {
        return;
    };
    drop_node_effects(shell, cx);
    install_tree(&dock, preset, window, cx);
    if preset == PRESET_TIMING {
        timing_tools::show_timing_tools(&dock, window, cx);
    }
    if let Some(panels) = panels_mut(shell, cx) {
        panels.preset = preset.to_owned();
        panels.name_layout(None);
    }
    arrangement_shown(shell, cx);
    stop_check_without_panel(shell, cx);
    schedule_save(shell, cx);
}

fn shell_and_dock(window: &Window, cx: &App) -> Option<(WindowId, Entity<DockWorkspace>)> {
    let shell = shell_of(window, cx)?;
    Some((shell, dock(shell, cx)?))
}

pub(crate) fn set_node_effects(on: bool, window: &mut Window, cx: &mut App) {
    let Some((shell, dock)) = shell_and_dock(window, cx) else {
        return;
    };
    if on == in_node_effects(shell, cx) {
        return;
    }
    if on {
        let effects = NodeEffects::of(window, cx);
        if !effects.read(cx).can_enter() {
            return;
        }
        let Ok(before) = DockWorkspace::save_layout_json(&dock, cx) else {
            return;
        };
        effects.update(cx, |effects, cx| effects.set_mode(true, cx));
        let sidebars = dock.read(cx).sidebars().clone();
        if let Some(panels) = panels_mut(shell, cx) {
            panels.before_node_effects = Some((before, sidebars.clone()));
        }
        let mut hidden = sidebars;
        hidden.left.open = false;
        hidden.right.open = false;
        dock.update(cx, |dock, cx| dock.set_sidebars(hidden, cx));
        enter_node_effects_tree(shell, &dock, window, cx);
        if let Some(entry) = dock.read(cx).catalog().get(ids::NODE_GRAPH) {
            let handle = entry.focus_handle(cx);
            window.focus(&handle, cx);
        }
    } else if let Some((before, sidebars)) = drop_node_effects(shell, cx) {
        let mut restored = dock.read(cx).sidebars().clone();
        restored.left.open = sidebars.left.open;
        restored.right.open = sidebars.right.open;
        let restore = dock.update(cx, |dock, cx| {
            dock.set_sidebars(restored, cx);
            dock.restore_layout_json(&before, true, None, window, cx)
        });
        follow_restored_layout(shell, restore, cx);
    }
    schedule_save(shell, cx);
}

fn enter_node_effects_tree(
    shell: WindowId,
    dock: &Entity<DockWorkspace>,
    window: &mut Window,
    cx: &mut App,
) {
    let catalog = dock.read(cx).catalog().clone();
    let i18n = cx.global::<ShellPanels>().i18n.clone();
    for name in preset_panels(NODE_EFFECTS) {
        build_entry(name, &catalog, &i18n, window, cx);
    }
    let last_used = cx.global::<ShellPanels>().node_effects_layout.clone();
    let saved = last_used.or_else(|| fs::read_to_string(folder(cx)?.join(NODE_EFFECTS_FILE)).ok());
    let Some(raw) = saved else {
        install_tree(dock, NODE_EFFECTS, window, cx);
        stop_check_without_panel(shell, cx);
        return;
    };
    let restore = dock.update(cx, |dock, cx| {
        dock.restore_layout_json(&raw, false, None, window, cx)
    });
    cx.spawn(async move |cx| {
        if !matches!(restore.await, Ok(RestoreOutcome::Restored(_))) {
            cx.update(|cx| {
                in_shell_window(shell, cx, |dock, window, cx| {
                    install_tree(dock, NODE_EFFECTS, window, cx);
                });
            });
        }
        cx.update(|cx| stop_check_without_panel(shell, cx));
    })
    .detach();
}

fn drop_node_effects(shell: WindowId, cx: &mut App) -> Option<(String, SideBarFrameState)> {
    if !in_node_effects(shell, cx) {
        return None;
    }
    write_node_effects_layout(shell, When::InBackground, cx);
    let before = panels_mut(shell, cx)?.before_node_effects.take();
    if let Some(effects) = NodeEffects::in_window(shell, cx) {
        effects.update(cx, |effects, cx| effects.set_mode(false, cx));
    }
    before
}

fn write_node_effects_layout(shell: WindowId, when: When, cx: &mut App) {
    let Some((folder, dock)) = folder(cx).zip(dock(shell, cx)) else {
        return;
    };
    if let Ok(json) = DockWorkspace::save_layout_json(&dock, cx) {
        cx.global_mut::<ShellPanels>().node_effects_layout = Some(json.clone());
        let save = LayoutSave::new(folder.join(NODE_EFFECTS_FILE), json);
        run_save(save, when, |_, _| {}, cx);
    }
}

pub(crate) fn reset_layout(window: &mut Window, cx: &mut App) {
    let Some((shell, dock)) = shell_and_dock(window, cx) else {
        return;
    };
    if in_node_effects(shell, cx) {
        install_tree(&dock, NODE_EFFECTS, window, cx);
        return;
    }
    if current_saved_layout(shell, cx).is_some_and(|name| apply_saved_layout(&name, window, cx)) {
        return;
    }
    if let Some(preset) = current_preset(shell, cx) {
        arrange_preset(&preset, window, cx);
    }
}

pub(crate) fn has_backup(cx: &App) -> bool {
    folder(cx).is_some_and(|f| f.join(LAYOUT_BACKUP_FILE).is_file())
}

pub(crate) fn restore_backup(window: &mut Window, cx: &mut App) {
    let Some((folder, shell)) = folder(cx).zip(shell_of(window, cx)) else {
        return;
    };
    let Some(value) = fs::read(folder.join(LAYOUT_BACKUP_FILE))
        .ok()
        .and_then(|raw| serde_json::from_slice::<serde_json::Value>(&raw).ok())
    else {
        return;
    };
    let Some(arrangement) = saved::parse_arrangement(&value) else {
        return;
    };
    if let Some(panels) = panels_mut(shell, cx) {
        panels.name_layout(arrangement_name(&value));
        panels.panel_notices.clear();
    }
    install_arrangement(arrangement, window, cx).detach();
    schedule_save(shell, cx);
}

pub(crate) fn saved_layout_rows(window: WindowId, cx: &App) -> (Vec<SavedLayoutRow>, bool) {
    panels(window, cx)
        .map(|p| (p.saved.rows(), p.saved.has_project()))
        .unwrap_or_default()
}

pub(crate) fn current_saved_layout(window: WindowId, cx: &App) -> Option<String> {
    panels(window, cx)?.saved_layout.clone()
}

pub(crate) fn saved_layout_problem(
    window: WindowId,
    name: &str,
    renaming: &str,
    cx: &App,
) -> Option<String> {
    let i18n = i18n(cx)?;
    let saved = &panels(window, cx)?.saved;
    saved.name_problem(name, renaming, i18n.read(cx).runtime())
}

pub(crate) fn saved_layout_in(
    window: WindowId,
    tier: Tier,
    name: &str,
    cx: &App,
) -> Option<String> {
    let saved = &panels(window, cx)?.saved;
    saved
        .named_in(saved.save_tier(tier), name)
        .map(str::to_owned)
}

pub(crate) fn save_layout_as(window: WindowId, name: &str, tier: Tier, cx: &mut App) -> bool {
    if saved_layout_problem(window, name, "", cx).is_some() {
        return false;
    }
    let Some(dock) = dock(window, cx) else {
        return false;
    };
    let name = name.trim().to_owned();
    let mut envelope = DockWorkspace::capture_envelope(&dock, cx);
    let Some(panels) = panels_mut(window, cx) else {
        return false;
    };
    envelope.preset = panels.preset.clone();
    envelope.saved_layout = Some(name.clone());
    if !panels.saved.put(tier, &name, &envelope) {
        return false;
    }
    panels.saved_layout = Some(name);
    saved_layouts_written(window, cx);
    schedule_save(window, cx);
    true
}

pub(crate) fn apply_saved_layout(name: &str, window: &mut Window, cx: &mut App) -> bool {
    let Some(shell) = shell_of(window, cx) else {
        return false;
    };
    let found = panels(shell, cx).and_then(|panels| {
        let arrangement = panels.saved.arrangement(name)?;
        Some((arrangement, panels.saved.named(name)?.to_owned()))
    });
    let Some((arrangement, name)) = found else {
        return false;
    };
    install_arrangement(arrangement, window, cx).detach();
    let preset = panels_mut(shell, cx).map(|panels| {
        panels.saved_layout = Some(name);
        panels.preset.clone()
    });
    schedule_save(shell, cx);
    if let Some(preset) = preset {
        choose_mode_of(&preset, shell, cx);
    }
    true
}

pub(crate) fn rename_saved_layout(
    window: WindowId,
    tier: Tier,
    from: &str,
    to: &str,
    cx: &mut App,
) -> bool {
    if saved_layout_problem(window, to, from, cx).is_some() {
        return false;
    }
    let Some(panels) = panels_mut(window, cx) else {
        return false;
    };
    if !panels.saved.rename(tier, from, to) {
        return false;
    }
    if panels
        .saved_layout
        .as_deref()
        .is_some_and(|current| saved::same_name(current, from))
    {
        panels.saved_layout = Some(to.trim().to_owned());
    }
    saved_layouts_written(window, cx);
    schedule_save(window, cx);
    true
}

pub(crate) fn delete_saved_layout(window: WindowId, tier: Tier, name: &str, cx: &mut App) -> bool {
    let Some(panels) = panels_mut(window, cx) else {
        return false;
    };
    if !panels.saved.remove(tier, name) {
        return false;
    }
    panels.keep_known_layout();
    saved_layouts_written(window, cx);
    schedule_save(window, cx);
    true
}

pub(crate) fn saved_layout_clash(
    window: WindowId,
    tier: Tier,
    name: &str,
    cx: &App,
) -> Option<String> {
    panels(window, cx)?.saved.clash(name, tier)
}

pub(crate) fn transfer_saved_layout(
    window: WindowId,
    tier: Tier,
    name: &str,
    moves: bool,
    choice: &ClashChoice,
    cx: &mut App,
) -> Option<String> {
    let i18n = i18n(cx)?;
    let landed = cx.update_global::<ShellPanels, _>(|shell, cx| {
        let saved = &mut shell.windows.get_mut(&window)?.saved;
        saved.transfer(name, tier, moves, choice, i18n.read(cx).runtime())
    })?;
    saved_layouts_written(window, cx);
    Some(landed)
}

pub(crate) fn set_locked(locked: bool, window: &mut Window, cx: &mut App) {
    if let Some((shell, dock)) = shell_and_dock(window, cx) {
        lock(&dock, locked, window, cx);
        schedule_save(shell, cx);
    }
}

pub(crate) fn update_side_bars(
    shell: WindowId,
    cx: &mut App,
    change: impl FnOnce(&mut SideBarFrameState, bool) + 'static,
) {
    in_shell_window(shell, cx, move |dock, window, cx| {
        let both_fit = dock.read(cx).both_side_bars_fit(window, cx);
        let mut state = dock.read(cx).sidebars().clone();
        change(&mut state, both_fit);
        dock.update(cx, |dock, cx| dock.set_sidebars(state, cx));
    });
}

pub(crate) fn reset_side_bars(shell: WindowId, cx: &mut App) {
    let project = window_project(shell, cx).is_some();
    in_shell_window(shell, cx, move |dock, window, cx| {
        let width = f32::from(window.bounds().size.width);
        let rtl = dock.read(cx).sidebars().rtl;
        let mut state = default_side_bars(project, width, cx);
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

pub(crate) fn panel_entries(window: WindowId, cx: &App) -> Vec<(String, SharedString)> {
    let Some(dock) = dock(window, cx) else {
        return Vec::new();
    };
    let dock = dock.read(cx);
    let mut names = dock.known_panel_names();
    names.sort_by(|a, b| {
        let rank = |name: &str| {
            PANEL_ORDER
                .iter()
                .position(|known| *known == name)
                .unwrap_or(usize::MAX)
        };
        rank(a).cmp(&rank(b)).then_with(|| a.cmp(b))
    });
    names
        .into_iter()
        .map(|name| {
            let title = dock
                .panel_meta(&name)
                .map(|m| m.title)
                .unwrap_or_else(|| SharedString::from(name.clone()));
            (name, title)
        })
        .collect()
}

pub(crate) fn panel_size(dock: &Entity<DockWorkspace>, name: &str, cx: &App) -> (i64, i64) {
    let ws = dock.read(cx);
    if ws.floating_host().read(cx).is_floating(name) {
        return (0, 0);
    }
    if let Some(edge) = ws.sidebars().contains_panel(name) {
        let slot = ws.sidebars().slot(edge);
        if !slot.open || slot.active.as_deref() != Some(name) {
            return (0, 0);
        }
        let area_h = f32::from(ws.dock_area().read(cx).bounds().size.height);
        return (slot.width.round() as i64, area_h.round() as i64);
    }
    let Some(entry) = ws.catalog().get(name) else {
        return (0, 0);
    };
    let panel_id = entry.panel_id(cx);
    let area = ws.dock_area().read(cx);
    let Some(placement) = find_panel_placement(area, panel_id) else {
        return (0, 0);
    };
    let Some(tree) = area.layout(placement) else {
        return (0, 0);
    };
    let Some(node) = tree.find_panel_node(panel_id) else {
        return (0, 0);
    };
    let container = placement_container_size(area, placement);
    node_size_in_tree(tree.root(), node, container)
        .map(|s| {
            (
                f32::from(s.width).round() as i64,
                f32::from(s.height).round() as i64,
            )
        })
        .unwrap_or((0, 0))
}

pub(crate) fn move_panel_to_placement(
    dock: &Entity<DockWorkspace>,
    name: &str,
    kind: usize,
    target: Option<&str>,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if dock.read(cx).is_locked(cx) {
        return false;
    }
    match kind {
        6 | 7 => {
            let holdable = ids::side_bar_may_hold(name)
                && dock
                    .read(cx)
                    .panel_meta(name)
                    .is_none_or(|m| m.allowed_in_sidebar);
            if !holdable {
                return false;
            }
            if dock
                .update(cx, |d, cx| d.ensure_entry(name, window, cx))
                .is_err()
            {
                return false;
            }
            if dock.read(cx).floating_host().read(cx).is_floating(name) {
                let _ = DockWorkspace::dock_back_panel(dock, name, window, cx);
            }
            let moved = dock.update(cx, |d, cx| {
                let edge = visual_edge(d.sidebars(), kind == 6);
                let ok = d.move_panel_to_sidebar(name, edge, window, cx).is_ok();
                if ok {
                    cx.emit(DockWorkspaceEvent::SideBarsChanged);
                }
                ok
            });
            if moved {
                schedule_save_of(window, cx);
            }
            moved
        }
        5 => {
            if dock
                .update(cx, |d, cx| d.ensure_entry(name, window, cx))
                .is_err()
            {
                return false;
            }
            if dock.read(cx).floating_host().read(cx).is_floating(name) {
                return true;
            }
            DockWorkspace::tear_out_panel(dock, name, window, cx).detach();
            schedule_save_of(window, cx);
            true
        }
        0..=4 => {
            let Some(target) = target else {
                return false;
            };
            if target == name {
                return false;
            }
            let Some(target_entry) = dock.read(cx).catalog().get(target) else {
                return false;
            };
            let target_id = target_entry.panel_id(cx);
            let area = dock.read(cx).dock_area().clone();
            let Some(target_placement) = find_panel_placement(area.read(cx), target_id) else {
                return false;
            };
            let Ok(entry) = dock.update(cx, |d, cx| d.ensure_entry(name, window, cx)) else {
                return false;
            };
            let panel_id = entry.panel_id(cx);
            if dock.read(cx).floating_host().read(cx).is_floating(name) {
                let host = dock.read(cx).floating_host().clone();
                host.update(cx, |host, cx| {
                    host.close_panel_without_docking(name, cx);
                });
            }
            if dock.read(cx).sidebars().contains_panel(name).is_some() {
                dock.update(cx, |d, cx| {
                    let _ = d.move_panel_to_dock(name, target_placement, window, cx);
                    cx.emit(DockWorkspaceEvent::SideBarsChanged);
                });
            } else if find_panel_placement(area.read(cx), panel_id).is_none() {
                area.update(cx, |area, cx| {
                    area.add_panel_view(entry.panel_view(), target_placement, None, window, cx);
                });
            }
            let Some(target_placement) = find_panel_placement(area.read(cx), target_id) else {
                return false;
            };
            let Some(target_node) = area
                .read(cx)
                .layout(target_placement)
                .and_then(|tree| tree.find_panel_node(target_id))
            else {
                return false;
            };
            let insert = match kind {
                0 => InsertTarget::Tabs {
                    node: target_node,
                    ix: None,
                    activate: true,
                },
                1 => InsertTarget::Split {
                    node: target_node,
                    placement: Placement::Left,
                    size: None,
                },
                2 => InsertTarget::Split {
                    node: target_node,
                    placement: Placement::Top,
                    size: None,
                },
                3 => InsertTarget::Split {
                    node: target_node,
                    placement: Placement::Right,
                    size: None,
                },
                _ => InsertTarget::Split {
                    node: target_node,
                    placement: Placement::Bottom,
                    size: None,
                },
            };
            area.update(cx, |area, cx| {
                area.move_panel(panel_id, insert, window, cx);
                area.select_panel(panel_id, window, cx);
            });
            schedule_save_of(window, cx);
            true
        }
        _ => false,
    }
}

pub(crate) fn resize_panel_to(
    dock: &Entity<DockWorkspace>,
    name: &str,
    width: i64,
    height: i64,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    if width <= 0 || height <= 0 {
        return false;
    }
    if dock.read(cx).floating_host().read(cx).is_floating(name) {
        return false;
    }
    if let Some(edge) = dock.read(cx).sidebars().contains_panel(name) {
        let slot = dock.read(cx).sidebars().slot(edge);
        if !slot.open || slot.active.as_deref() != Some(name) {
            return false;
        }
        let delta = width as f32 - slot.width;
        dock.update(cx, |d, cx| {
            d.resize_sidebar_by(edge, delta, window, cx);
            cx.emit(DockWorkspaceEvent::SideBarsChanged);
        });
        schedule_save_of(window, cx);
        return true;
    }
    let Some(entry) = dock.read(cx).catalog().get(name) else {
        return false;
    };
    let panel_id = entry.panel_id(cx);
    let area = dock.read(cx).dock_area().clone();
    let Some(placement) = find_panel_placement(area.read(cx), panel_id) else {
        return false;
    };
    let mut changed = false;
    match placement {
        DockPlacement::Left | DockPlacement::Right => {
            dock.update(cx, |d, cx| {
                d.resize_dock_clamped(placement, px(width as f32), window, cx);
            });
            changed = true;
        }
        DockPlacement::Bottom => {
            dock.update(cx, |d, cx| {
                d.resize_dock_clamped(placement, px(height as f32), window, cx);
            });
            changed = true;
        }
        DockPlacement::Center => {}
    }
    let least = panel_least_map(dock.read(cx), cx);
    let container = placement_container_size(area.read(cx), placement);
    let edits: Vec<(NodeId, Vec<Pixels>)> = area
        .read(cx)
        .layout(placement)
        .and_then(|tree| {
            let node = tree.find_panel_node(panel_id)?;
            let mut out = Vec::new();
            if placement != DockPlacement::Left
                && placement != DockPlacement::Right
                && let Some(edit) = resize_in_tree(
                    tree,
                    node,
                    Axis::Horizontal,
                    width as f32,
                    container,
                    &least,
                )
            {
                out.push(edit);
            }
            if placement != DockPlacement::Bottom
                && let Some(edit) =
                    resize_in_tree(tree, node, Axis::Vertical, height as f32, container, &least)
            {
                out.push(edit);
            }
            Some(out)
        })
        .unwrap_or_default();
    if !edits.is_empty() {
        area.update(cx, |area, cx| {
            for (split_node, sizes) in edits {
                area.set_split_sizes(split_node, sizes, window, cx);
            }
        });
        changed = true;
    }
    if changed {
        schedule_save_of(window, cx);
    }
    changed
}

fn placement_container_size(area: &DockArea, placement: DockPlacement) -> Size<Pixels> {
    let total = area.bounds().size;
    match placement {
        DockPlacement::Left | DockPlacement::Right => {
            size(area.dock_size(placement).unwrap_or(px(0.0)), total.height)
        }
        DockPlacement::Bottom => size(total.width, area.dock_size(placement).unwrap_or(px(0.0))),
        DockPlacement::Center => {
            let left = area
                .is_dock_open(DockPlacement::Left)
                .then(|| area.dock_size(DockPlacement::Left))
                .flatten()
                .unwrap_or(px(0.0));
            let right = area
                .is_dock_open(DockPlacement::Right)
                .then(|| area.dock_size(DockPlacement::Right))
                .flatten()
                .unwrap_or(px(0.0));
            let bottom = area
                .is_dock_open(DockPlacement::Bottom)
                .then(|| area.dock_size(DockPlacement::Bottom))
                .flatten()
                .unwrap_or(px(0.0));
            size(
                (total.width - left - right).max(px(0.0)),
                (total.height - bottom).max(px(0.0)),
            )
        }
    }
}

fn panel_least_map(ws: &DockWorkspace, cx: &App) -> HashMap<PanelId, Size<Pixels>> {
    ws.catalog()
        .names()
        .into_iter()
        .filter_map(|name| {
            let entry = ws.catalog().get(&name)?;
            Some((entry.panel_id(cx), ws.panel_least_size(&name)?))
        })
        .collect()
}

fn node_size_in_tree(
    node: &PaneNode,
    target: NodeId,
    available: Size<Pixels>,
) -> Option<Size<Pixels>> {
    if node.id() == target {
        return Some(available);
    }
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        return None;
    };
    let total = match axis {
        Axis::Horizontal => f32::from(available.width),
        Axis::Vertical => f32::from(available.height),
    };
    let resolved = shown_sizes(sizes, total);
    for (child, extent) in children.iter().zip(resolved) {
        let child_available = match axis {
            Axis::Horizontal => size(px(extent), available.height),
            Axis::Vertical => size(available.width, px(extent)),
        };
        if let Some(found) = node_size_in_tree(child, target, child_available) {
            return Some(found);
        }
    }
    None
}

fn resize_in_tree(
    tree: &PaneTree,
    target: NodeId,
    axis: Axis,
    wanted: f32,
    container: Size<Pixels>,
    least: &HashMap<PanelId, Size<Pixels>>,
) -> Option<(NodeId, Vec<Pixels>)> {
    let mut found = None;
    find_deepest_split(tree.root(), target, axis, container, &mut found);
    let (split_id, child_ix, split_total) = found?;
    let split = tree.find_node(split_id)?;
    let PaneRef::Split {
        children, sizes, ..
    } = split.kind()
    else {
        return None;
    };
    let current = shown_sizes(sizes, split_total);
    let mins: Vec<f32> = children
        .iter()
        .map(|c| layout_least(c, axis, least))
        .collect();
    let resized = resize_split_slots(&current, &mins, child_ix, wanted)?;
    Some((split_id, resized.into_iter().map(px).collect()))
}

fn find_deepest_split(
    node: &PaneNode,
    target: NodeId,
    wanted_axis: Axis,
    available: Size<Pixels>,
    best: &mut Option<(NodeId, usize, f32)>,
) -> bool {
    if node.id() == target {
        return true;
    }
    let PaneRef::Split {
        axis,
        children,
        sizes,
    } = node.kind()
    else {
        return false;
    };
    let total = match axis {
        Axis::Horizontal => f32::from(available.width),
        Axis::Vertical => f32::from(available.height),
    };
    let resolved = shown_sizes(sizes, total);
    for (ix, (child, extent)) in children.iter().zip(resolved).enumerate() {
        let child_available = match axis {
            Axis::Horizontal => size(px(extent), available.height),
            Axis::Vertical => size(available.width, px(extent)),
        };
        if find_deepest_split(child, target, wanted_axis, child_available, best) {
            if axis == wanted_axis && best.is_none() {
                *best = Some((node.id(), ix, total));
            }
            return true;
        }
    }
    false
}

fn resize_split_slots(sizes: &[f32], mins: &[f32], index: usize, wanted: f32) -> Option<Vec<f32>> {
    if sizes.len() < 2 || index >= sizes.len() {
        return None;
    }
    let mut next = sizes.to_vec();
    let clamped = wanted.max(mins[index]);
    let delta = clamped - next[index];
    if delta.abs() < 0.5 {
        return None;
    }
    if delta > 0.0 {
        let mut need = delta;
        for distance in 1..sizes.len() {
            for donor in [index.checked_add(distance), index.checked_sub(distance)]
                .into_iter()
                .flatten()
                .filter(|&donor| donor < sizes.len())
            {
                if need < 0.5 {
                    break;
                }
                let take = (next[donor] - mins[donor]).max(0.0).min(need);
                if take > 0.0 {
                    next[donor] -= take;
                    next[index] += take;
                    need -= take;
                }
            }
        }
        ((next[index] - sizes[index]).abs() >= 0.5).then_some(next)
    } else {
        let receiver = if index + 1 < sizes.len() {
            index + 1
        } else {
            index - 1
        };
        let give = -delta;
        next[index] -= give;
        next[receiver] += give;
        Some(next)
    }
}

fn schedule_save_of(window: &Window, cx: &mut App) {
    if let Some(shell) = shell_of(window, cx) {
        schedule_save(shell, cx);
    }
}

fn schedule_save(shell: WindowId, cx: &mut App) {
    if folder(cx).is_none() {
        return;
    }
    let task = cx.spawn(async move |cx| {
        cx.background_executor().timer(SETTLED_SAVE_DELAY).await;
        cx.update(|cx| save_now(shell, cx));
    });
    if let Some(panels) = panels_mut(shell, cx) {
        panels.pending_save = Some(task);
    }
}

fn shown_envelope(shell: WindowId, cx: &mut App) -> Option<WorkspaceEnvelope> {
    let panels = panels(shell, cx)?;
    let dock = panels.dock.clone();
    let (preset, saved_layout) = (panels.preset.clone(), panels.saved_layout.clone());
    let mut envelope = match &panels.before_node_effects {
        Some((json, _)) => serde_json::from_str(json).ok()?,
        None => DockWorkspace::capture_envelope(&dock, cx),
    };
    envelope.preset = preset;
    envelope.saved_layout = saved_layout;
    Some(envelope)
}

/// Saves the layout for the next start: the one of the window used last.
fn save_for_quit(cx: &mut App) {
    let open = windows(cx);
    let active = active_shell_window(cx);
    let Some(shell) = open
        .iter()
        .copied()
        .find(|&id| id == active)
        .or(open.first().copied())
    else {
        return;
    };
    if in_node_effects(shell, cx) {
        write_node_effects_layout(shell, When::BeforeExit, cx);
    }
    write_layout(shell, When::BeforeExit, cx);
    for window in open {
        write_side_bars(window, cx);
    }
}

fn save_now(shell: WindowId, cx: &mut App) {
    if windows(cx).first() == Some(&shell) {
        write_layout(shell, When::InBackground, cx);
    }
    write_side_bars(shell, cx);
}

fn write_side_bars(shell: WindowId, cx: &mut App) {
    let Some(panels) = panels(shell, cx) else {
        return;
    };
    let sidebars = match &panels.before_node_effects {
        Some((_, sidebars)) => sidebars.clone(),
        None => panels.dock.read(cx).sidebars().clone(),
    };
    if panels.saved_side_bars.as_ref() == Some(&sidebars) {
        return;
    }
    side_bars::write(&sidebars, cx);
    if let Some(panels) = panels_mut(shell, cx) {
        panels.saved_side_bars = Some(sidebars);
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum When {
    BeforeExit,
    InBackground,
}

fn run_save(
    save: LayoutSave,
    when: When,
    done: impl FnOnce(bool, &mut App) + 'static,
    cx: &mut App,
) {
    if when == When::BeforeExit {
        crate::background_writes::write(move || {
            save.run();
        });
        return;
    }
    let written = cx.background_spawn(async move { save.run() });
    cx.spawn(async move |cx| {
        let written = written.await;
        cx.update(|cx| done(written, cx));
    })
    .detach();
}

fn write_layout(shell: WindowId, when: When, cx: &mut App) {
    if cx.global::<ShellPanels>().layout_locked {
        return;
    }
    let Some(folder) = folder(cx) else {
        return;
    };
    let Some(json) = shown_envelope(shell, cx).and_then(|envelope| envelope.to_json().ok()) else {
        return;
    };
    let path = folder.join(LAYOUT_FILE);
    let not_written = LayoutNotice::PanelLayoutNotWritten { path: path.clone() };
    let save = LayoutSave::new(path, json).backup_to(folder.join(LAYOUT_BACKUP_FILE));
    run_save(
        save,
        when,
        move |written, cx| {
            if !written {
                add_panel_notice(shell, not_written, cx);
            } else if let Some(panels) = panels_mut(shell, cx) {
                panels.panel_notices.retain(|n| *n != not_written);
            }
        },
        cx,
    );
}

#[cfg(test)]
mod tests {
    use hikari_ass::load_ass;
    use hikari_document::{Document, SubtitleDocument};
    use hikari_plugin_protocol::PanelArea;
    use hikari_plugins_ui::{
        DeclarativePanelState, PluginRuntimeGlobal, PluginWidgetPanelRegistration,
    };
    use hikari_shell::{
        CommandRegistry, WorkspaceEntity, WorkspaceHandle, dialog_host_for, status_bar_in,
    };
    use hikari_test_support::{HeadlessSession, run_headless_no_gpu, viewport};
    use serde_json::{Value, json};

    use super::*;
    use crate::translation_question::asked_for_in;
    use crate::{ShellWindow, build_service_registry, install_standard_globals};

    pub(super) async fn open_shell(
        session: &HeadlessSession,
    ) -> gpui::Result<gpui::WindowHandle<ShellWindow>> {
        session.update(|cx| {
            let plugin_runtime = PluginRuntimeGlobal::new(None);
            let services = build_service_registry(&plugin_runtime, None);
            install_standard_globals(cx, None, services, plugin_runtime);
            let settings = cx.global::<SettingsHandle>().0.clone();
            settings.update(cx, |settings, cx| {
                settings
                    .set(hikari_settings::ids::AI_OFF, false, cx)
                    .unwrap();
            });
            let workspace = cx.global::<WorkspaceHandle>().0.clone();
            let one_line = b"[Script Info]\n\n[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,line\n";
            let document = Document::new(load_ass(one_line).document);
            workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx));
        });
        session
            .open_window(viewport(1280, 800), |window, cx| {
                cx.new(|cx| ShellWindow::new(window, cx))
            })
            .await
    }

    #[test]
    fn each_tab_keeps_its_layout_and_an_unusable_one_is_kept_in_a_file() {
        let folder =
            std::env::temp_dir().join(format!("hikari-tab-layouts-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        let user_folder = folder.clone();
        run_headless_no_gpu(|session| async move {
            let main = open_shell(&session).await?;
            let settle = || async {
                for _ in 0..50 {
                    session.update(|cx| cx.spawn(async |_| {})).await;
                }
            };
            let open = |document: SubtitleDocument| {
                session.update(|cx| {
                    let workspace = cx.global::<WorkspaceHandle>().0.clone();
                    workspace.update(cx, |ws, cx| ws.create_unsaved(document, cx))
                })
            };
            let state = |id| {
                session.update(|cx| {
                    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
                    let session = workspace.session(id, cx).expect("an open document");
                    (session.is_dirty(), session.revision())
                })
            };
            let show = |id| {
                session.update(|cx| {
                    let workspace = cx.global::<WorkspaceHandle>().0.clone();
                    workspace.update(cx, |ws, cx| ws.set_active(id, cx))
                })
            };
            let choose = |preset: &'static str| {
                session.update_window(main, |_, window, cx| apply_preset(preset, window, cx))
            };
            let preset = || session.update(|cx| current_preset(WindowId(0), cx).expect("a preset"));
            let plain = || Document::new(load_ass(b"[Script Info]\n").document);

            let first = session.update(|cx| {
                cx.global_mut::<ShellPanels>().folder = Some(user_folder.clone());
                let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
                workspace.active_document().expect("the first document")
            });
            settle().await;
            choose("Timing")?;
            let second = open(plain());
            settle().await;
            assert_eq!(preset(), "Timing", "a new tab starts with what is shown");
            choose("Typesetting")?;
            let translated = open(Document::new(
                load_ass(b"[Script Info]\nTLMode: Yes\n").document,
            ));
            settle().await;
            assert_eq!(preset(), "Translation");

            let before = [first, second, translated].map(state);
            for (id, expected) in [
                (first, "Timing"),
                (second, "Typesetting"),
                (translated, "Translation"),
                (first, "Timing"),
            ] {
                show(id);
                settle().await;
                assert_eq!(preset(), expected);
            }
            session.draw_window(main)?;
            let audio = session.update(|cx| {
                dock(WindowId(0), cx)
                    .unwrap()
                    .read(cx)
                    .is_panel_shown(ids::AUDIO, cx)
            });
            assert!(audio, "Timing shows Audio");

            let written = session.update(|cx| {
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |settings, cx| {
                    let id = hikari_settings::ids::SUBTITLES_LAYOUT_IN_FILE;
                    settings.set(id, true, cx).unwrap();
                });
                tab_layouts::layout_for_file(first, cx).expect("a layout to write")
            });
            show(translated);
            settle().await;
            let mut with_layout = plain();
            with_layout.set_hikari_property(hikari_document::LAYOUT_KEY, written);
            let from_file = open(with_layout);
            let opened = state(from_file);
            settle().await;
            assert_eq!(preset(), "Timing", "the file's layout wins over a copy");
            assert_eq!(state(from_file), opened);
            assert_eq!([first, second, translated].map(state), before);

            let unusable = [json!({ "dock": 1 }), json!({ "dock": 2 })];
            show(second);
            for value in &unusable {
                session.update(|cx| {
                    tab_layouts::set_tab_layout(second, value, Some("b.ass"), cx);
                });
            }
            settle().await;
            assert_eq!(preset(), "Editing");
            for (name, value) in ["", ".2"].iter().zip(&unusable) {
                let kept = user_folder.join(format!("layout.json.tab.unrestored{name}"));
                assert_eq!(fs::read_to_string(kept)?, value.to_string());
            }
            show(first);
            settle().await;
            assert_eq!(preset(), "Timing");

            session.update(|cx| {
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                workspace.update(cx, |ws, cx| {
                    let window = ws.window_of(first).expect("a tab");
                    ws.close(first, cx);
                    let fresh = ws.create_new_in(window, cx);
                    ws.set_active(fresh, cx);
                });
            });
            settle().await;
            assert_eq!(preset(), "Timing", "a replaced document leaves its layout");
            Ok(())
        })
        .expect("tabs switch layouts in a headless window");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_spelling_check_ends_when_its_panel_leaves_the_layout() {
        run_headless_no_gpu(|session| async move {
            let main = open_shell(&session).await?;
            let checking = || session.update(|cx| hikari_spelling_ui::spellchecker_is_checking(cx));
            let in_dock = |act: fn(&Entity<DockWorkspace>, &mut Window, &mut App)| {
                session.update_window(main, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    act(&dock, window, cx);
                })
            };
            let show = || {
                in_dock(|dock, window, cx| {
                    show_panel(dock, ids::SPELLCHECKER, window, cx);
                })
            };
            show()?;
            assert!(checking());
            in_dock(|_, window, cx| apply_preset(PRESET_TIMING, window, cx))?;
            assert!(!checking(), "a layout without the panel");

            show()?;
            let floats = session.update_window(main, |_, window, cx| {
                let dock = dock(WindowId(0), cx).expect("the window has a dock");
                DockWorkspace::toggle_floating(&dock, ids::SPELLCHECKER, window, cx)
            })?;
            assert!(floats.await.expect("the Spellchecker floats"));
            assert!(checking(), "floating the panel goes on with the check");
            in_dock(|dock, window, cx| {
                let close = hikari_dock::FloatingWindowMenuAction::Close;
                let name = ids::SPELLCHECKER;
                DockWorkspace::invoke_floating_window_menu(dock, name, close, window, cx)
                    .expect("the floating window closes");
            })?;
            assert!(!checking(), "the floating window's menu");
            Ok(())
        })
        .expect("the Spellchecker opens in a headless window");
    }

    #[test]
    fn panels_a_preset_leaves_out_first_open_beside_the_line_editor() {
        fn outline(node: &PaneNode, names: &HashMap<PanelId, String>) -> String {
            match node.kind() {
                PaneRef::Tabs { panels, .. } => {
                    let held: Vec<_> = panels
                        .iter()
                        .map(|id| names.get(id).map_or("?", String::as_str))
                        .collect();
                    held.join("+")
                }
                PaneRef::Split { axis, children, .. } => {
                    let children: Vec<_> = children.iter().map(|c| outline(c, names)).collect();
                    let mark = if axis == Axis::Vertical { "/" } else { "|" };
                    format!("({})", children.join(mark))
                }
            }
        }
        run_headless_no_gpu(|session| async move {
            let main = open_shell(&session).await?;
            let opened = |preset: &'static str, panel: &'static str| {
                session.update_window(main, |_, window, cx| apply_preset(preset, window, cx))?;
                session.update_window(main, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    let sizes = |cx: &App| {
                        let area = dock.read(cx).dock_area().read(cx);
                        let tree = area.layout(DockPlacement::Center).expect("a middle");
                        let room = placement_container_size(area, DockPlacement::Center);
                        [ids::AUDIO, ids::EDITOR, ids::GRID, ids::VIDEO].map(|name| {
                            let id = dock.read(cx).catalog().get(name)?.panel_id(cx);
                            node_size_in_tree(tree.root(), tree.find_panel_node(id)?, room)
                        })
                    };
                    let before = sizes(cx);
                    show_panel_without_focus(&dock, panel, window, cx);
                    let names = [
                        ids::AUDIO,
                        ids::EDITOR,
                        ids::GRID,
                        ids::VIDEO,
                        ids::EXPLORER,
                        ids::STYLES,
                    ]
                    .into_iter()
                    .filter_map(|name| {
                        let entry = dock.read(cx).catalog().get(name)?;
                        Some((entry.panel_id(cx), name.to_owned()))
                    })
                    .collect();
                    let area = dock.read(cx).dock_area().read(cx);
                    let tree = area.layout(DockPlacement::Center).expect("a middle");
                    (outline(tree.root(), &names), before, sizes(cx))
                })
            };
            let [audio, editor, grid, video] = [ids::AUDIO, ids::EDITOR, ids::GRID, ids::VIDEO];

            let (tree, before, after) = opened(PRESET_TIMING, ids::VIDEO)?;
            assert_eq!(tree, format!("(({video}|({audio}/{editor}))/{grid})"));
            for (before, after) in before.into_iter().zip(after).take(3) {
                let (before, after) = (before.unwrap().height, after.unwrap().height);
                assert!((before - after).abs() < px(1.0), "{before} became {after}");
            }
            let (left, right) = (after[3].unwrap().width, after[1].unwrap().width);
            assert!(left > px(300.0) && left < right, "{left} beside {right}");

            let (tree, before, after) = opened(PRESET_TYPESETTING, ids::AUDIO)?;
            assert_eq!(tree, format!("({video}/(({audio}/{editor})|{grid}))"));
            let [height, audio_height] = [after[1], after[0]].map(|size| size.unwrap().height);
            assert!(height >= before[1].unwrap().height, "{height}");
            assert!((audio_height - px(200.0)).abs() < px(1.0), "{audio_height}");

            session.update_window(main, |_, _, cx| {
                let dock = dock(WindowId(0), cx).expect("the window has a dock");
                dock.update(cx, |dock, _| {
                    dock.sidebars_mut().remove_panel(ids::STYLES);
                });
            })?;
            let (tree, ..) = opened(PRESET_TYPESETTING, ids::VIDEO)?;
            let styles = ids::STYLES;
            assert_eq!(tree, format!("(({video}|{styles})/({editor}|{grid}))"));

            let explorer = ids::EXPLORER;
            session.update_window(main, |_, window, cx| {
                let dock = dock(WindowId(0), cx).expect("the window has a dock");
                close_panel(&dock, explorer, window, cx);
            })?;
            let (tree, ..) = opened(PRESET_TIMING, explorer)?;
            assert_eq!(tree, format!("({audio}/{editor}/({explorer}|{grid}))"));
            Ok(())
        })
        .expect("the panels open in a headless window");
    }

    #[test]
    fn a_plugin_panel_leaves_its_side_bar_for_the_middle_and_for_a_window() {
        run_headless_no_gpu(|session| async move {
            let main = open_shell(&session).await?;
            let name = "plugin:org.example.kit/notes";
            session.update(|cx| {
                let spec = DeclarativePanelState {
                    plugin_id: "org.example.kit".into(),
                    panel_id: "notes".into(),
                    dock_id: name.into(),
                    title: "Notes".into(),
                    icon_role: "plugins".into(),
                    area: PanelArea::Right,
                    minimum_size: (200, 100),
                    tree: None,
                    values: serde_json::Map::new(),
                };
                cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
                    panels.register(PluginWidgetPanelRegistration::new(spec));
                });
            });
            let after = |change: fn(&Entity<DockWorkspace>, &str, &mut Window, &mut App)| {
                session.update_window(main, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    change(&dock, name, window, cx);
                    let dock = dock.read(cx);
                    let panel = dock.catalog().get(name).expect("the panel is built");
                    let docked =
                        find_panel_placement(dock.dock_area().read(cx), panel.panel_id(cx));
                    (
                        dock.sidebars().contains_panel(name).is_some(),
                        docked.is_some(),
                    )
                })
            };
            assert_eq!(
                after(show_panel)?,
                (true, false),
                "it first opens in a side bar"
            );
            assert_eq!(after(move_out_of_side_bar)?, (false, true));

            let to_side_bar =
                |dock: &Entity<DockWorkspace>, name: &str, window: &mut Window, cx: &mut App| {
                    dock.update(cx, |dock, cx| {
                        let edge = visual_edge(dock.sidebars(), false);
                        dock.move_panel_to_sidebar(name, edge, window, cx)
                            .expect("a side bar takes the panel");
                    });
                };
            assert_eq!(after(to_side_bar)?, (true, false));
            let floats = session.update_window(main, |_, window, cx| {
                let dock = dock(WindowId(0), cx).expect("the window has a dock");
                DockWorkspace::tear_out_panel(&dock, name, window, cx)
            })?;
            floats.await.expect("the panel floats");
            assert_eq!(
                after(|_, _, _, _| {})?,
                (false, false),
                "only its window shows it"
            );
            Ok(())
        })
        .expect("a plugin's panel moves in a headless window");
    }

    #[test]
    fn closing_a_project_keeps_the_explorer_in_its_side_bar() {
        run_headless_no_gpu(|session| async move {
            let main = open_shell(&session).await?;
            let explorer = ids::EXPLORER;
            let project_closed = |arrange: fn(&Entity<DockWorkspace>, &mut Window, &mut App)| {
                session.update_window(main, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    arrange(&dock, window, cx);
                    show_panel(&dock, ids::EXPLORER, window, cx);
                })?;
                session.update(|cx| {
                    crate::secondary_panels::explorer_follows_project(WindowId(0), cx)
                });
                session.update_window(main, |_, _, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    let dock = dock.read(cx);
                    let bars = dock.sidebars();
                    let edge = bars.contains_panel(explorer);
                    let place = edge.and_then(|edge| {
                        let panels = &bars.slot(edge).panels;
                        panels.iter().position(|name| name == explorer)
                    });
                    (place, dock.is_panel_shown(explorer, cx))
                })
            };
            assert_eq!(project_closed(|_, _, _| {})?, (Some(0), true));
            assert_eq!(
                project_closed(|dock, window, cx| {
                    close_panel(dock, ids::EXPLORER, window, cx);
                })?,
                (None, false),
                "an Explorer in the middle closes with the project"
            );
            Ok(())
        })
        .expect("the Explorer follows the project in a headless window");
    }

    #[test]
    fn a_floated_panel_window_has_its_own_dialog_host_until_it_closes() {
        run_headless_no_gpu(|session| async move {
            let main = open_shell(&session).await?;
            let toggle = || {
                session.update_window(main, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    DockWorkspace::toggle_floating(&dock, ids::VIDEO, window, cx)
                })
            };
            assert!(toggle()?.await.expect("Video floats"));
            let (floated, float_host, main_host) = session.update(|cx| {
                let dock = dock(WindowId(0), cx).expect("the window has a dock");
                let host = dock.read(cx).floating_host().read(cx);
                let floated = host.floating_window(ids::VIDEO).expect("a window");
                let floated = floated.window_id();
                (
                    floated,
                    dialog_host_for(floated, cx).map(|host| host.entity_id()),
                    dialog_host_for(main.window_id(), cx).map(|host| host.entity_id()),
                )
            });
            assert!(float_host.is_some());
            assert_ne!(float_host, main_host);

            assert!(!toggle()?.await.expect("Video docks"));
            session.draw_window(main)?;
            assert!(session.update(|cx| dialog_host_for(floated, cx).is_none()));
            Ok(())
        })
        .expect("Video floats and docks in a headless window");
    }

    #[test]
    fn windows_keep_their_own_layout_and_share_the_saved_ones() {
        let folder =
            std::env::temp_dir().join(format!("hikari-two-windows-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let user_folder = folder.clone();
        run_headless_no_gpu(|session| async move {
            let (first, second) = (WindowId(0), WindowId(1));
            let settle = || async {
                for _ in 0..50 {
                    session.update(|cx| cx.spawn(async |_| {})).await;
                }
            };
            let workspace = |f: &dyn Fn(&mut WorkspaceEntity, &mut Context<WorkspaceEntity>)| {
                session.update(|cx| {
                    let workspace = cx.global::<WorkspaceHandle>().0.clone();
                    workspace.update(cx, |ws, cx| f(ws, cx));
                });
            };
            let presets =
                || session.update(|cx| [first, second].map(|window| current_preset(window, cx)));
            let shown = |a: &str, b: &str| [Some(a.to_owned()), Some(b.to_owned())];
            let main = open_shell(&session).await?;
            let other = session
                .open_window(viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;
            session.update(|cx| {
                let i18n = i18n(cx).expect("the shared translations");
                cx.global_mut::<ShellPanels>().folder = Some(user_folder.clone());
                for window in [first, second] {
                    let saved =
                        SavedLayouts::read(Some(&user_folder), None, i18n.read(cx).runtime());
                    panels_mut(window, cx).expect("an open window").saved = saved;
                }
            });
            workspace(&|ws, cx| {
                let wide = load_ass(b"[Script Info]\nPlayResX: 1920\nPlayResY: 1080\n").document;
                let id = ws.create_unsaved(Document::new(wide), cx);
                ws.move_document(id, second, cx);
            });
            settle().await;

            let lock = "GLOBAL_TOGGLE_LOCK_LAYOUT";
            for (window, preset) in [(main, "Timing"), (other, "Karaoke")] {
                session.update_window(window, |_, window, cx| apply_preset(preset, window, cx))?;
            }
            session.update_window(other, |_, window, cx| {
                CommandRegistry::dispatch_global(lock, &Value::Null, Some(window), cx).unwrap();
            })?;
            assert_eq!(presets(), shown("Timing", "Karaoke"));
            session.update(|cx| {
                assert_eq!([first, second].map(|w| is_locked(w, cx)), [false, true]);
                let resolution = [first, second].map(|window| {
                    let bar = status_bar_in(window, cx).expect("a status bar");
                    let bar = bar.read(cx);
                    bar.segment("subtitles_resolution").map(|s| s.text.clone())
                });
                assert_ne!(resolution[0], resolution[1]);
            });
            session.update_window(other, |_, window, cx| set_locked(false, window, cx))?;

            let translated = session.update(|cx| {
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                workspace.update(cx, |ws, cx| {
                    let id = ws.active_in(second).expect("a tab");
                    ws.set_destination(id, Some(user_folder.join("b.ass")), cx);
                    id
                })
            });
            let asked =
                || session.update(|cx| [first, second].map(|window| asked_for_in(window, cx)));
            session.update_window(other, |_, window, cx| {
                apply_preset(PRESET_TRANSLATION, window, cx);
            })?;
            settle().await;
            assert_eq!(asked(), [None, Some(translated)]);

            session.update(|cx| {
                assert!(save_layout_as(first, "Mine", Tier::Mine, cx));
                assert!(save_layout_as(second, "Other", Tier::Mine, cx));
                assert!(rename_saved_layout(
                    first,
                    Tier::Mine,
                    "Other",
                    "Theirs",
                    cx
                ));
                let written = fs::read_to_string(user_folder.join("layouts.json")).unwrap();
                for window in [first, second] {
                    let (rows, _) = saved_layout_rows(window, cx);
                    let names: Vec<_> = rows.iter().map(|row| row.name.as_str()).collect();
                    assert_eq!(names, ["Mine", "Theirs"]);
                    assert!(names.iter().all(|name| written.contains(name)));
                }
                assert_eq!(current_saved_layout(second, cx), None);
            });

            workspace(&|ws, cx| {
                let moved = ws.active_in(first).expect("a tab");
                ws.move_document(moved, second, cx);
            });
            settle().await;
            assert_eq!(
                presets()[1].as_deref(),
                Some("Timing"),
                "a tab brings its layout"
            );
            assert_eq!(asked(), [None, None], "another file is shown");

            session.update(save_for_quit);
            crate::background_writes::finish();
            let written = fs::read_to_string(user_folder.join(LAYOUT_FILE)).unwrap();
            let written: Value = serde_json::from_str(&written).unwrap();
            assert_eq!(written["preset"], "Timing", "the window used last is saved");

            let closed = session.update(|cx| dock(second, cx).unwrap().downgrade());
            session.update_window(other, |_, window, _| window.remove_window())?;
            settle().await;
            session.update(|cx| {
                assert_eq!(windows(cx), [first]);
                assert!(status_bar_in(second, cx).is_none());
            });
            assert!(
                closed.upgrade().is_none(),
                "the closed window's dock is gone"
            );
            Ok(())
        })
        .expect("two windows open headless");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn split_resize_clamps_to_minimums_and_shifts_adjacent_siblings() {
        assert_eq!(
            resize_split_slots(&[300.0, 400.0], &[150.0, 200.0], 0, 450.0),
            Some(vec![450.0, 250.0])
        );
        assert_eq!(
            resize_split_slots(&[300.0, 400.0], &[150.0, 200.0], 0, 600.0),
            Some(vec![500.0, 200.0])
        );
        assert_eq!(
            resize_split_slots(&[300.0, 400.0], &[150.0, 200.0], 0, 100.0),
            Some(vec![150.0, 550.0])
        );
        assert_eq!(
            resize_split_slots(&[300.0, 200.0], &[150.0, 200.0], 0, 500.0),
            None
        );
        assert_eq!(
            resize_split_slots(&[468.0, 307.0, 0.0], &[397.0, 104.0, 104.0], 2, 160.0),
            Some(vec![468.0, 147.0, 160.0])
        );
        assert_eq!(
            shown_sizes(&[Some(px(200.0)), None], 500.0),
            vec![200.0, 300.0]
        );
    }
}
