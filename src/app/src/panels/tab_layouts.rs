use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use gpui::{App, Entity, Global, Pixels, Point, Task, Window, point, px};
use hikari_dock::{DEFAULT_MAX_PANELS, DockWorkspace, RestoreOutcome, WorkspaceEnvelope};
use hikari_document::DocumentId;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::write_file_atomically;
use hikari_shell::{
    LogSeverity, ProjectsHandle, SettingsHandle, WindowDocumentChanged, WorkspaceChanged,
    WorkspaceHandle, document_settings_window, log_line,
};
use hikari_tools::translation_mode::translation_mode_on;
use hikari_workspace::{layout_in_file_enabled_for_window, saved_file_layout_for_window};
use serde_json::{Value, json};

use super::layout::{PRESET_EDITING, PRESET_TRANSLATION};
use super::saved::{
    Arrangement, LayoutNotice, MAX_LAYOUT_BYTES, QT_LAYOUT_SCHEMA, parse_arrangement, with_arg,
};
use super::{
    LAYOUT_FILE, Panels, add_panel_notice, arrangement_name, in_main_window, in_node_effects,
    install_arrangement, schedule_save, shown_envelope,
};

const UNUSABLE_SUFFIX: &str = ".tab.unrestored";

/// Each document tab's panel arrangement, except the shown tab's, which is the live one.
#[derive(Default)]
struct TabLayouts {
    showing: Option<DocumentId>,
    stored: HashMap<DocumentId, Value>,
    not_kept: HashMap<DocumentId, Value>,
    installing: Option<Value>,
    waiting: Option<Value>,
    main_origin: Point<Pixels>,
}

impl Global for TabLayouts {}

impl TabLayouts {
    fn knows(&self, id: DocumentId) -> bool {
        self.showing == Some(id) || self.stored.contains_key(&id)
    }

    fn is_current(&self, open: &[DocumentId], shown: Option<DocumentId>) -> bool {
        open.iter().all(|&id| self.knows(id))
            && self.stored.keys().all(|id| open.contains(id))
            && (shown.is_none() || shown == self.showing)
    }

    /// Takes over the open tabs and the one now shown, and returns the arrangement to show for it.
    fn follow(
        &mut self,
        open: &[DocumentId],
        shown: Option<DocumentId>,
        live: &Value,
        translates: impl Fn(DocumentId) -> bool,
    ) -> Option<Value> {
        self.stored.retain(|id, _| open.contains(id));
        self.not_kept.retain(|id, _| open.contains(id));
        for &id in open {
            if !self.knows(id) {
                let start = if translates(id) {
                    preset_only(PRESET_TRANSLATION)
                } else {
                    live.clone()
                };
                self.stored.insert(id, start);
            }
        }
        let shown = shown.filter(|&id| self.showing != Some(id))?;
        if let Some(left) = self.showing.replace(shown)
            && open.contains(&left)
        {
            self.stored.insert(left, live.clone());
        }
        self.stored.remove(&shown)
    }
}

fn preset_only(preset: &str) -> Value {
    json!({ "schema": QT_LAYOUT_SCHEMA, "preset": preset })
}

/// Starts to keep a layout per tab. `restoring` is the arrangement the window is still loading.
pub(super) fn install(
    dock: &Entity<DockWorkspace>,
    restoring: Option<(Value, Task<()>)>,
    window: &mut Window,
    cx: &mut App,
) {
    let (installing, restored) = restoring.unzip();
    cx.set_global(TabLayouts {
        installing,
        main_origin: window.bounds().origin,
        ..TabLayouts::default()
    });
    dock.update(cx, |_, cx| {
        cx.observe_window_bounds(window, |_, window, cx| {
            cx.global_mut::<TabLayouts>().main_origin = window.bounds().origin;
        })
        .detach();
    });
    if let Some(restored) = restored {
        cx.spawn(async move |cx| {
            restored.await;
            cx.update(installed);
        })
        .detach();
    }
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    cx.subscribe(&workspace, |_, _: &WorkspaceChanged, cx| follow(cx))
        .detach();
    cx.subscribe(&workspace, |_, _: &WindowDocumentChanged, cx| follow(cx))
        .detach();
    cx.defer(follow);
}

fn follow(cx: &mut App) {
    let (open, shown) = {
        let shell = cx.global::<Panels>().window.window_id();
        let window = cx
            .try_global::<ProjectsHandle>()
            .map_or(hikari_settings::WindowId(0), |projects| {
                projects.0.read(cx).settings_window(shell)
            });
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        (
            workspace.documents_in(window).collect::<Vec<_>>(),
            workspace.active_in(window),
        )
    };
    let tabs = cx.global::<TabLayouts>();
    if tabs.is_current(&open, shown) {
        return;
    }
    let new: Vec<DocumentId> = open.iter().copied().filter(|&id| !tabs.knows(id)).collect();
    let translating: Vec<DocumentId> = {
        let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
        new.iter()
            .copied()
            .filter(|&id| {
                workspace
                    .session(id, cx)
                    .is_some_and(|session| translation_mode_on(session.document()))
            })
            .collect()
    };
    let Some(live) = live_arrangement(cx) else {
        return;
    };
    let next = cx
        .global_mut::<TabLayouts>()
        .follow(&open, shown, &live, |id| translating.contains(&id));
    if let Some(next) = next
        && (next != live || in_node_effects(cx))
    {
        show(next, cx);
    }
    for id in new {
        take_from_file(id, cx);
    }
}

fn live_arrangement(cx: &mut App) -> Option<Value> {
    let tabs = cx.global::<TabLayouts>();
    if let Some(value) = tabs.waiting.as_ref().or(tabs.installing.as_ref()) {
        return Some(value.clone());
    }
    serde_json::to_value(shown_envelope(cx)?).ok()
}

fn show(value: Value, cx: &mut App) {
    let tabs = cx.global_mut::<TabLayouts>();
    tabs.waiting = Some(value);
    if tabs.installing.is_none() {
        in_main_window(cx, install_waiting);
    }
}

fn install_waiting(dock: &Entity<DockWorkspace>, window: &mut Window, cx: &mut App) {
    let tabs = cx.global_mut::<TabLayouts>();
    let Some(document) = tabs.showing.filter(|_| tabs.installing.is_none()) else {
        return;
    };
    let Some(value) = tabs.waiting.take() else {
        return;
    };
    let arrangement = match usable(&value) {
        Ok(arrangement) => arrangement,
        Err(problem) => {
            refuse(document, &value, problem, None, cx);
            return;
        }
    };
    tabs_installing(Some(value.clone()), cx);
    let panels = cx.global_mut::<Panels>();
    panels.saved_layout =
        arrangement_name(&value).and_then(|name| panels.saved.named(&name).map(str::to_owned));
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
                refuse(document, &value, problem, None, cx);
            }
            installed(cx);
            schedule_save(cx);
        });
    })
    .detach();
}

fn tabs_installing(value: Option<Value>, cx: &mut App) {
    cx.global_mut::<TabLayouts>().installing = value;
}

fn installed(cx: &mut App) {
    tabs_installing(None, cx);
    if cx.global::<TabLayouts>().waiting.is_some() {
        in_main_window(cx, install_waiting);
    }
}

fn give(document: DocumentId, value: Value, cx: &mut App) {
    let tabs = cx.global_mut::<TabLayouts>();
    if tabs.showing == Some(document) {
        show(value, cx);
    } else {
        tabs.stored.insert(document, value);
    }
}

/// The panel arrangement of `document`'s tab, for the session and for tabs that change window.
pub(crate) fn tab_layout(document: DocumentId, cx: &mut App) -> Option<Value> {
    let tabs = cx.try_global::<TabLayouts>()?;
    if let Some(value) = tabs.not_kept.get(&document) {
        return Some(value.clone());
    }
    if tabs.showing == Some(document) {
        return live_arrangement(cx);
    }
    tabs.stored.get(&document).cloned()
}

/// Gives `document`'s tab the arrangement `value`, as [`tab_layout`] or qt-final wrote it. One
/// that can't be used is kept in a file and the tab, called `title` in the notice, shows Editing.
pub(crate) fn set_tab_layout(
    document: DocumentId,
    value: &Value,
    title: Option<&str>,
    cx: &mut App,
) {
    if !cx.has_global::<TabLayouts>() {
        return;
    }
    cx.global_mut::<TabLayouts>().not_kept.remove(&document);
    match usable(value) {
        Ok(_) => give(document, value.clone(), cx),
        Err(problem) => refuse(document, value, problem, title, cx),
    }
}

fn usable(value: &Value) -> Result<Arrangement, &'static str> {
    let arrangement = parse_arrangement(value).ok_or("workspace-its-format-is-not-known")?;
    if let Arrangement::Envelope(raw) = &arrangement
        && let RestoreOutcome::Rejected { .. } =
            WorkspaceEnvelope::parse_and_validate(raw, DEFAULT_MAX_PANELS)
    {
        return Err("workspace-the-docking-engine-could-not");
    }
    Ok(arrangement)
}

fn refuse(
    document: DocumentId,
    value: &Value,
    problem: &'static str,
    title: Option<&str>,
    cx: &mut App,
) {
    let kept = keep(value.to_string().as_bytes(), cx);
    if kept.is_none() {
        cx.global_mut::<TabLayouts>()
            .not_kept
            .insert(document, value.clone());
    }
    let title = title.map(str::to_owned);
    add_panel_notice(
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
    keep_in(cx.global::<Panels>().folder.as_deref()?, unusable)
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
    let origin = cx.try_global::<TabLayouts>()?.main_origin;
    tab_layout(document, cx).map(|value| to_file(&value, origin))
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
    let origin = cx.global::<TabLayouts>().main_origin;
    let i18n = cx.global::<Panels>().i18n.clone();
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
