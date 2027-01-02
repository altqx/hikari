use gpui::{
    App, Bounds, FocusHandle, Global, Pixels, WeakEntity, WeakFocusHandle, Window, WindowId,
};

use crate::workspace::DockWorkspace;

const PANEL_CYCLE_ORDER: &[&str] = &[
    "video",
    "audio",
    "Original",
    "Editor",
    "grid",
    "Reference",
    "timing",
    "Postprocessor",
    "RemoveTags",
    "Attachments",
    "KanjiTimer",
    "History",
    "search",
    "SelectLines",
    "Export",
    "hikari.automation",
    "spellchecker",
    "Log",
    "styles",
    "hikari.templateEditor",
    "qc_notes",
    "Review",
    "agent",
    "NodeGraph",
    "NodeInspector",
    "NodeSources",
    "explorer",
];

/// Panels that keep keyboard focus on Escape; Escape in any other panel hands focus to the grid.
pub const ESCAPE_KEEPS_FOCUS_PANELS: &[&str] = &["grid", "Editor", "video", "audio"];

pub const GRID_PANEL_NAME: &str = "grid";

/// Sorts a panel cycle into the F6 order: the visual left side bar first, then the remaining
/// panels in the built-in panel order with unknown panels after them, then the visual right side bar.
pub fn order_panel_cycle(
    left: Option<String>,
    mut middle: Vec<String>,
    right: Option<String>,
) -> Vec<String> {
    middle.retain(|name| Some(name) != left.as_ref() && Some(name) != right.as_ref());
    middle.sort_by_key(|name| {
        PANEL_CYCLE_ORDER
            .iter()
            .position(|known| known == name)
            .unwrap_or(PANEL_CYCLE_ORDER.len())
    });
    left.into_iter()
        .chain(middle)
        .chain(right)
        .collect::<Vec<_>>()
}

#[derive(Default)]
struct PanelFocusTargets(Vec<(WeakFocusHandle, WeakFocusHandle)>);

impl Global for PanelFocusTargets {}

/// Names the control that takes keyboard focus when `panel` is focused as a whole
/// (F6, opening a document, Escape back to the grid).
pub fn set_panel_initial_focus(panel: &FocusHandle, target: &FocusHandle, cx: &mut App) {
    let targets = &mut cx.default_global::<PanelFocusTargets>().0;
    targets.retain(|(p, t)| p.upgrade().is_some_and(|p| p != *panel) && t.upgrade().is_some());
    targets.push((panel.downgrade(), target.downgrade()));
}

pub(crate) fn panel_initial_focus(panel: &FocusHandle, cx: &App) -> FocusHandle {
    cx.try_global::<PanelFocusTargets>()
        .and_then(|targets| {
            targets.0.iter().find_map(|(p, t)| {
                p.upgrade()
                    .is_some_and(|p| p == *panel)
                    .then(|| t.upgrade())
                    .flatten()
            })
        })
        .unwrap_or_else(|| panel.clone())
}

#[derive(Default)]
struct DockWorkspaces(Vec<WeakEntity<DockWorkspace>>);

impl Global for DockWorkspaces {}

pub(crate) fn register_workspace(workspace: WeakEntity<DockWorkspace>, cx: &mut App) {
    let all = cx.default_global::<DockWorkspaces>();
    all.0.retain(|ws| ws.upgrade().is_some());
    all.0.push(workspace);
}

/// Finds the workspace whose main window or one of whose floating panel windows is `window`.
pub fn workspace_for_window(window: WindowId, cx: &App) -> Option<gpui::Entity<DockWorkspace>> {
    let all = cx.try_global::<DockWorkspaces>()?;
    all.0
        .iter()
        .filter_map(WeakEntity::upgrade)
        .find(|ws| ws.read(cx).owns_window(window, cx))
}

/// Schedules moving keyboard focus to the next (or previous) panel of the workspace owning
/// `window`; returns whether such a workspace exists.
pub fn cycle_panels_in(window: &Window, reverse: bool, cx: &mut App) -> bool {
    let id = window.window_handle().window_id();
    let Some(workspace) = workspace_for_window(id, cx) else {
        return false;
    };
    let main = workspace.read(cx).main_window();
    cx.defer(move |cx| {
        let _ = main.update(cx, |_, window, cx| {
            workspace.update(cx, |ws, cx| ws.cycle_focus_f6(reverse, window, cx))
        });
    });
    true
}

/// The panel with keyboard focus in the workspace owning `window`, its header included.
pub fn focused_panel_in(window: &Window, cx: &App) -> Option<String> {
    let workspace = workspace_for_window(window.window_handle().window_id(), cx)?;
    workspace.read(cx).focused_panel_or_header(window, cx)
}

/// Where the focused panel of `window` is in it, when the panel is docked.
pub fn focused_panel_bounds_in(window: &Window, cx: &App) -> Option<Bounds<Pixels>> {
    let workspace = workspace_for_window(window.window_handle().window_id(), cx)?;
    workspace.read(cx).focused_panel_bounds(window, cx)
}

/// Whether the keyboard focus is in the panels of `window`, or in what covers them.
pub fn focus_is_in_dock(window: &Window, cx: &App) -> bool {
    workspace_for_window(window.window_handle().window_id(), cx).is_some_and(|workspace| {
        let workspace = workspace.read(cx);
        workspace.focused_panel_or_header(window, cx).is_some()
            || workspace.overlay_has_focus(window, cx)
    })
}

type MarkTabFocus = dyn Fn(&mut Window, &mut App);

struct TabFocusMarker(std::rc::Rc<MarkTabFocus>);

impl Global for TabFocusMarker {}

/// Sets what runs after the dock's Tab fallback moves focus, so the shell can show the
/// newly focused control's Tab focus ring.
pub fn set_tab_focus_marker(marker: impl Fn(&mut Window, &mut App) + 'static, cx: &mut App) {
    cx.set_global(TabFocusMarker(std::rc::Rc::new(marker)));
}

pub(crate) fn mark_tab_focus(window: &mut Window, cx: &mut App) {
    if let Some(marker) = cx.try_global::<TabFocusMarker>().map(|m| m.0.clone()) {
        marker(window, cx);
    }
}
