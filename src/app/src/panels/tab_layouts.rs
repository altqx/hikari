use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{App, Entity, Pixels, Point, Task, Window, point, px};
use hikari_dock::{DockWorkspace, WorkspaceEnvelope};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{WindowId, write_file_atomically};
use hikari_shell::{
    LogSeverity, SettingsHandle, WindowDocumentChanged, WorkspaceChanged, WorkspaceHandle,
    document_settings_window, log_line,
};
use hikari_tools::translation_mode::translation_mode_on;
use hikari_workspace::{layout_in_file_enabled_for_window, saved_file_layout_for_window};
use serde_json::{Value, json};

use super::layout::{PRESET_EDITING, PRESET_TRANSLATION};
use super::saved::{LayoutNotice, MAX_LAYOUT_BYTES, QT_LAYOUT_SCHEMA, usable, with_arg};
use super::{
    LAYOUT_FILE, ShellPanels, add_panel_notice, arrangement_name, folder, i18n, in_node_effects,
    in_shell_window, install_arrangement, panels, panels_mut, schedule_save, shown_envelope,
    windows,
};

const UNUSABLE_SUFFIX: &str = ".tab.unrestored";

/// Each document tab's panel arrangement, except the shown tabs', which are the live ones.
#[derive(Default)]
pub(super) struct TabStore {
    stored: HashMap<DocumentId, Value>,
    not_kept: HashMap<DocumentId, Value>,
    /// Tabs whose file may bring an arrangement once it has loaded.
    loading: HashSet<DocumentId>,
}

/// The tab one window shows and the arrangement on its way into that window.
#[derive(Default)]
pub(super) struct WindowTabs {
    showing: Option<DocumentId>,
    installing: Option<Value>,
    waiting: Option<Value>,
    main_origin: Point<Pixels>,
}

fn store(cx: &mut App) -> &mut TabStore {
    &mut cx.global_mut::<ShellPanels>().tabs
}

fn window_tabs(window: WindowId, cx: &mut App) -> Option<&mut WindowTabs> {
    panels_mut(window, cx).map(|panels| &mut panels.tabs)
}

fn window_showing(document: DocumentId, cx: &App) -> Option<WindowId> {
    let shell = cx.try_global::<ShellPanels>()?;
    let mut windows = shell.windows.iter();
    windows
        .find(|(_, panels)| panels.tabs.showing == Some(document))
        .map(|(window, _)| *window)
}

fn knows(document: DocumentId, cx: &App) -> bool {
    cx.global::<ShellPanels>()
        .tabs
        .stored
        .contains_key(&document)
        || window_showing(document, cx).is_some()
}

fn preset_only(preset: &str) -> Value {
    json!({ "schema": QT_LAYOUT_SCHEMA, "preset": preset })
}

/// Starts to keep a layout per tab in `window`. `restoring` is the arrangement it is still loading.
pub(super) fn open(
    shell: WindowId,
    dock: &Entity<DockWorkspace>,
    restoring: Option<(Value, Task<()>)>,
    window: &mut Window,
    cx: &mut App,
) {
    let (installing, restored) = restoring.unzip();
    if let Some(tabs) = window_tabs(shell, cx) {
        tabs.installing = installing;
        tabs.main_origin = window.bounds().origin;
    }
    dock.update(cx, |_, cx| {
        cx.observe_window_bounds(window, move |_, window, cx| {
            if let Some(tabs) = window_tabs(shell, cx) {
                tabs.main_origin = window.bounds().origin;
            }
        })
        .detach();
    });
    if let Some(restored) = restored {
        cx.spawn(async move |cx| {
            restored.await;
            cx.update(|cx| installed(shell, cx));
        })
        .detach();
    }
    cx.defer(follow);
}

pub(super) fn follow_workspace(cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe(&workspace, |_, _: &WorkspaceChanged, cx| follow(cx))
        .detach();
    cx.subscribe(&workspace, |_, _: &WindowDocumentChanged, cx| follow(cx))
        .detach();
    cx.observe(&workspace, |_, cx| follow(cx)).detach();
}

fn follow(cx: &mut App) {
    if !cx.has_global::<WorkspaceHandle>() || !cx.has_global::<ShellPanels>() {
        return;
    }
    leave_tabs(cx);
    let mut new = Vec::new();
    for window in windows(cx) {
        new.extend(add_new_tabs(window, cx));
        show_current_tab(window, cx);
    }
    let loaded = take_loaded(cx);
    for &document in &loaded {
        if translates(document, cx) {
            set_tab_layout(document, &preset_only(PRESET_TRANSLATION), None, cx);
        }
    }
    let is_loading = |id: &DocumentId| is_loading(*id, cx);
    let (loading, new): (Vec<_>, Vec<_>) = new.into_iter().partition(is_loading);
    store(cx).loading.extend(loading);
    for document in new.into_iter().chain(loaded) {
        take_from_file(document, cx);
    }
}

fn is_loading(document: DocumentId, cx: &App) -> bool {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    workspace.is_loading(document)
}

fn translates(document: DocumentId, cx: &App) -> bool {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let session = workspace.session(document, cx);
    session.is_some_and(|session| translation_mode_on(session.document()))
}

fn take_loaded(cx: &mut App) -> Vec<DocumentId> {
    let waiting = std::mem::take(&mut store(cx).loading);
    let (loading, loaded): (HashSet<_>, HashSet<_>) =
        waiting.into_iter().partition(|&id| is_loading(id, cx));
    store(cx).loading = loading;
    let is_open = |id: &DocumentId| window_of(*id, cx).is_some();
    loaded.into_iter().filter(is_open).collect()
}

/// Puts the live arrangement of each tab that is no longer shown in the store.
fn leave_tabs(cx: &mut App) {
    let workspace = cx.global::<WorkspaceHandle>().0.clone();
    for window in windows(cx) {
        let Some(document) = panels(window, cx).and_then(|panels| panels.tabs.showing) else {
            continue;
        };
        let (owner, shown) = {
            let workspace = workspace.read(cx);
            (workspace.window_of(document), workspace.active_in(window))
        };
        let moved = owner.is_some_and(|owner| owner != window);
        if shown == Some(document) || (shown.is_none() && !moved) {
            continue;
        }
        let Some(live) = live_arrangement(window, cx) else {
            continue;
        };
        if owner.is_some() {
            store(cx).stored.insert(document, live);
        }
        if let Some(tabs) = window_tabs(window, cx) {
            tabs.showing = None;
            tabs.waiting = tabs.waiting.take().filter(|_| !moved);
        }
    }
    let workspace = workspace.read(cx);
    let closed: Vec<DocumentId> = {
        let tabs = &cx.global::<ShellPanels>().tabs;
        let kept = tabs.stored.keys().chain(tabs.not_kept.keys());
        kept.copied()
            .filter(|&id| workspace.window_of(id).is_none())
            .collect()
    };
    for document in closed {
        store(cx).stored.remove(&document);
        store(cx).not_kept.remove(&document);
    }
}

fn add_new_tabs(window: WindowId, cx: &mut App) -> Vec<DocumentId> {
    let new: Vec<(DocumentId, bool)> = {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let open = workspace.documents_in(window);
        open.filter(|&id| !knows(id, cx))
            .map(|id| (id, translates(id, cx)))
            .collect()
    };
    if new.is_empty() {
        return Vec::new();
    }
    let Some(live) = live_arrangement(window, cx) else {
        return Vec::new();
    };
    for &(id, translates) in &new {
        let start = if translates {
            preset_only(PRESET_TRANSLATION)
        } else {
            live.clone()
        };
        store(cx).stored.insert(id, start);
    }
    new.into_iter().map(|(id, _)| id).collect()
}

fn show_current_tab(window: WindowId, cx: &mut App) {
    let shown = cx.global::<WorkspaceHandle>().0.read(cx).active_in(window);
    let showing = panels(window, cx).and_then(|panels| panels.tabs.showing);
    let Some(shown) = shown.filter(|&id| showing != Some(id)) else {
        return;
    };
    let Some(next) = store(cx).stored.remove(&shown) else {
        return;
    };
    let live = live_arrangement(window, cx);
    if let Some(tabs) = window_tabs(window, cx) {
        tabs.showing = Some(shown);
    }
    if live.as_ref() != Some(&next) || in_node_effects(window, cx) {
        show(window, next, cx);
    }
}

fn live_arrangement(window: WindowId, cx: &mut App) -> Option<Value> {
    let tabs = &panels(window, cx)?.tabs;
    if let Some(value) = tabs.waiting.as_ref().or(tabs.installing.as_ref()) {
        return Some(value.clone());
    }
    serde_json::to_value(shown_envelope(window, cx)?).ok()
}

/// Keeps the arrangement of the tab that `window`, which is closing, shows.
pub(super) fn keep_shown(window: WindowId, cx: &mut App) {
    let showing = panels(window, cx).and_then(|panels| panels.tabs.showing);
    if let Some((document, live)) = showing.zip(live_arrangement(window, cx)) {
        store(cx).stored.insert(document, live);
    }
}

/// Gives the tabs that were to show `refused`, which `window` could not show, what it shows now.
pub(super) fn replace_refused(window: WindowId, refused: &Value, cx: &mut App) {
    let shown = shown_envelope(window, cx).and_then(|shown| serde_json::to_value(shown).ok());
    let shown = shown.unwrap_or_else(|| preset_only(PRESET_EDITING));
    for value in store(cx).stored.values_mut() {
        if value == refused {
            value.clone_from(&shown);
        }
    }
}

fn show(window: WindowId, value: Value, cx: &mut App) {
    let Some(tabs) = window_tabs(window, cx) else {
        return;
    };
    tabs.waiting = Some(value);
    if tabs.installing.is_none() {
        install_waiting(window, cx);
    }
}

fn install_waiting(shell: WindowId, cx: &mut App) {
    in_shell_window(shell, cx, move |dock, window, cx| {
        let Some(tabs) = window_tabs(shell, cx) else {
            return;
        };
        let Some(document) = tabs.showing.filter(|_| tabs.installing.is_none()) else {
            return;
        };
        let Some(value) = tabs.waiting.take() else {
            return;
        };
        let arrangement = match usable(&value) {
            Ok(arrangement) => arrangement,
            Err(problem) => {
                refuse(shell, document, &value, problem, None, cx);
                return;
            }
        };
        tabs_installing(shell, Some(value.clone()), cx);
        if let Some(panels) = panels_mut(shell, cx) {
            panels.name_layout(arrangement_name(&value));
        }
        let focused = dock.read(cx).focused_panel(window, cx);
        let restored = install_arrangement(arrangement, window, cx);
        if focused.is_some_and(|panel| !dock.read(cx).is_panel_shown(&panel, cx)) {
            dock.update(cx, |dock, cx| dock.focus_main_panel(window, cx));
        }
        cx.spawn(async move |cx| {
            let restored = restored.await;
            cx.update(|cx| {
                if !restored {
                    let problem = "workspace-the-docking-engine-could-not";
                    refuse(shell, document, &value, problem, None, cx);
                }
                installed(shell, cx);
                schedule_save(shell, cx);
            });
        })
        .detach();
    });
}

fn tabs_installing(window: WindowId, value: Option<Value>, cx: &mut App) {
    if let Some(tabs) = window_tabs(window, cx) {
        tabs.installing = value;
    }
}

fn installed(window: WindowId, cx: &mut App) {
    tabs_installing(window, None, cx);
    install_waiting(window, cx);
}

fn give(document: DocumentId, value: Value, cx: &mut App) {
    match window_showing(document, cx) {
        Some(window) => show(window, value, cx),
        None => {
            store(cx).stored.insert(document, value);
        }
    }
}

fn window_of(document: DocumentId, cx: &App) -> Option<WindowId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .window_of(document)
}

/// The panel arrangement of `document`'s tab, for the session and for tabs that change window.
pub(crate) fn tab_layout(document: DocumentId, cx: &mut App) -> Option<Value> {
    let tabs = &cx.try_global::<ShellPanels>()?.tabs;
    if let Some(value) = tabs.not_kept.get(&document) {
        return Some(value.clone());
    }
    match window_showing(document, cx) {
        Some(window) => live_arrangement(window, cx),
        None => tabs.stored.get(&document).cloned(),
    }
}

/// Gives `document`'s tab the arrangement `value`, as [`tab_layout`] or qt-final wrote it. One
/// that can't be used is kept in a file and the tab, called `title` in the notice, shows Editing.
pub(crate) fn set_tab_layout(
    document: DocumentId,
    value: &Value,
    title: Option<&str>,
    cx: &mut App,
) {
    let Some(window) = window_of(document, cx).filter(|_| cx.has_global::<ShellPanels>()) else {
        return;
    };
    store(cx).not_kept.remove(&document);
    match usable(value) {
        Ok(_) => give(document, value.clone(), cx),
        Err(problem) => refuse(window, document, value, problem, title, cx),
    }
}

fn refuse(
    window: WindowId,
    document: DocumentId,
    value: &Value,
    problem: &'static str,
    title: Option<&str>,
    cx: &mut App,
) {
    let kept = keep(value.to_string().as_bytes(), cx);
    if kept.is_none() {
        store(cx).not_kept.insert(document, value.clone());
    }
    let title = title.map(str::to_owned);
    add_panel_notice(
        window,
        LayoutNotice::TabNotRestored {
            title,
            problem,
            kept,
        },
        cx,
    );
    give(document, preset_only(PRESET_EDITING), cx);
}

fn keep(unusable: &[u8], cx: &App) -> Option<PathBuf> {
    keep_in(&folder(cx)?, unusable)
}

fn keep_in(folder: &Path, unusable: &[u8]) -> Option<PathBuf> {
    let first = format!("{LAYOUT_FILE}{UNUSABLE_SUFFIX}");
    let names = std::iter::once(first.clone()).chain((2..).map(|n| format!("{first}.{n}")));
    for path in names.map(|name| folder.join(name)) {
        match fs::read(&path) {
            Ok(kept) if kept == unusable => return Some(path),
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                return write_file_atomically(&path, unusable, None)
                    .is_ok()
                    .then_some(path);
            }
            Err(_) => return None,
        }
    }
    None
}

/// The value for the file's `Layout` line when "Keep the layout in the file" is on.
pub(crate) fn layout_for_file(document: DocumentId, cx: &mut App) -> Option<Vec<u8>> {
    let window = document_settings_window(document, cx);
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    if !layout_in_file_enabled_for_window(settings.hub(), window) {
        return None;
    }
    let origin = main_origin(document, cx)?;
    tab_layout(document, cx).map(|value| to_file(&value, origin))
}

fn main_origin(document: DocumentId, cx: &App) -> Option<Point<Pixels>> {
    Some(panels(window_of(document, cx)?, cx)?.tabs.main_origin)
}

fn take_from_file(document: DocumentId, cx: &mut App) {
    let window = document_settings_window(document, cx);
    let Some(text) = cx.try_global::<SettingsHandle>().and_then(|settings| {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        let session = workspace.session(document, cx)?;
        saved_file_layout_for_window(settings.0.read(cx).hub(), window, session.document())
    }) else {
        return;
    };
    let Some((origin, i18n)) = main_origin(document, cx).zip(i18n(cx)) else {
        return;
    };
    match from_file(&text, origin, i18n.read(cx).runtime()) {
        Ok(value) => set_tab_layout(document, &value, None, cx),
        Err(problem) => {
            let kept = keep(&hikari_base64::decode(&text).unwrap_or(text), cx);
            let title = crate::lifecycle::tab_title(document, cx);
            let i18n = i18n.read(cx).runtime();
            let mut args = FluentArgs::new();
            args.set("arg1", title);
            args.set("arg2", problem);
            let mut message = i18n.format("workspace-the-panel-layout-saved-in", &args);
            if let Some(kept) = kept {
                message.push(' ');
                message.push_str(&with_arg(
                    i18n,
                    "workspace-the-layout-is-kept-at",
                    kept.display().to_string(),
                ));
            }
            log_line(cx, LogSeverity::Info, "", message);
        }
    }
}

fn to_file(value: &Value, main_origin: Point<Pixels>) -> Vec<u8> {
    let origin = value
        .pointer("/payload/mainWindows/0/geometry")
        .map_or(main_origin, |rect| {
            let at = |key: &str| px(rect.get(key).and_then(Value::as_f64).unwrap_or(0.0) as f32);
            point(at("x"), at("y"))
        });
    let placed = moved(value, point(-origin.x, -origin.y));
    hikari_base64::encode(placed.to_string().as_bytes()).into_bytes()
}

fn from_file(text: &[u8], main_origin: Point<Pixels>, i18n: &I18n) -> Result<Value, String> {
    let text = text.trim_ascii();
    if text.len() > MAX_LAYOUT_BYTES.div_ceil(3) * 4 {
        let limit = MAX_LAYOUT_BYTES.to_string();
        return Err(with_arg(i18n, "workspace-the-file-is-larger-than", limit));
    }
    let word = |key: &str| i18n.get(key).into_owned();
    let value = hikari_base64::decode(text)
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .ok_or_else(|| word("workspace-it-is-not-a-layout"))?;
    usable(&value).map_err(word)?;
    Ok(moved(&value, main_origin))
}

fn moved(value: &Value, by: Point<Pixels>) -> Value {
    if value.get("dock").is_some() {
        return serde_json::from_value::<WorkspaceEnvelope>(value.clone())
            .ok()
            .and_then(|envelope| serde_json::to_value(envelope.for_file(point(-by.x, -by.y))).ok())
            .unwrap_or_else(|| value.clone());
    }
    let mut value = value.clone();
    for list in ["mainWindows", "floatingWindows"] {
        let windows = value
            .get_mut("payload")
            .and_then(|payload| payload.get_mut(list))
            .and_then(Value::as_array_mut);
        for window in windows.into_iter().flatten() {
            for rect in ["geometry", "normalGeometry"] {
                for (axis, by) in [("x", by.x), ("y", by.y)] {
                    if let Some(at) = window.get_mut(rect).and_then(|rect| rect.get_mut(axis)) {
                        let to = at.as_f64().unwrap_or(0.0) + f64::from(f32::from(by));
                        *at = json!(to.round() as i64);
                    }
                }
            }
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use gpui_component::dock::{DockAreaState, PanelInfo, PanelState};
    use hikari_dock::{FloatingWindowState, SavedWindowBounds};

    use super::super::ids;
    use super::super::saved::Arrangement;
    use super::super::saved::tests::QT_LAYOUTS;
    use super::*;

    #[test]
    fn a_layout_in_a_file_keeps_its_windows_beside_the_main_window() {
        let i18n = I18n::bundled();
        let (here, there) = (point(px(100.0), px(50.0)), point(px(-30.0), px(10.0)));

        let showing = |panel: &str| DockAreaState {
            center: PanelState {
                panel_name: panel.to_owned(),
                info: PanelInfo::panel(Value::Null),
                ..Default::default()
            },
            ..Default::default()
        };
        let mut envelope = WorkspaceEnvelope::new("Timing", showing(ids::GRID));
        let bounds = |x, y| SavedWindowBounds::Windowed {
            x,
            y,
            width: 300.0,
            height: 200.0,
        };
        envelope.floating_windows.push(FloatingWindowState {
            dock: showing(ids::AUDIO),
            bounds: Some(bounds(150.0, 90.0)),
            open: true,
            panels: Vec::new(),
        });
        let text = to_file(&serde_json::to_value(&envelope).unwrap(), here);
        let read = from_file(&text, there, &i18n).expect("our own layout");
        let read: WorkspaceEnvelope = serde_json::from_value(read).unwrap();
        assert_eq!(read.preset, "Timing");
        assert_eq!(read.floating_windows[0].bounds, Some(bounds(20.0, 50.0)));

        let layouts: Value = serde_json::from_str(QT_LAYOUTS).unwrap();
        let qt = &layouts["layouts"][0]["arrangement"];
        let text = hikari_base64::encode(qt.to_string().as_bytes()).into_bytes();
        let read = from_file(&text, here, &i18n).expect("a layout written by qt-final");
        let float = "/payload/floatingWindows/0/geometry/x";
        assert_eq!(
            read.pointer(float).and_then(Value::as_i64),
            qt.pointer(float).and_then(Value::as_i64).map(|x| x + 100)
        );
        assert!(matches!(usable(&read), Ok(Arrangement::Qt { .. })));

        for broken in ["", "????", "bm90IGpzb24="] {
            assert!(from_file(broken.as_bytes(), here, &i18n).is_err());
        }
    }
}
