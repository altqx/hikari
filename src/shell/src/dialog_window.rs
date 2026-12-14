use std::collections::HashMap;

use gpui::{
    AnyWindowHandle, App, Bounds, Entity, Global, Pixels, Render, SharedString, Size,
    TitlebarOptions, Window, WindowBounds, WindowKind, WindowOptions, point, px, size,
};
use hikari_settings::{SettingValue, WindowId, ids};

use crate::dialog_frame::{
    IntMargins, IntRect, IntSize, centred_dialog_rect, find_dialog_geometry,
    replace_dialog_geometry, restored_dialog_rect,
};
use crate::seams_adapters::SettingsHandle;

/// How a top-level dialog window opens: centred on its opener unless a geometry was remembered.
#[derive(Clone, Debug)]
pub struct DialogWindowSpec {
    pub id: &'static str,
    pub title: SharedString,
    pub size: Size<Pixels>,
    pub minimum: Size<Pixels>,
    pub modal: bool,
    pub resizable: bool,
}

#[derive(Default)]
struct OpenDialogWindows(HashMap<&'static str, AnyWindowHandle>);

impl Global for OpenDialogWindows {}

/// The open window of dialog `id`, if it is still on screen.
pub fn open_dialog_window_handle(id: &str, cx: &App) -> Option<AnyWindowHandle> {
    let handle = *cx.try_global::<OpenDialogWindows>()?.0.get(id)?;
    cx.windows()
        .into_iter()
        .any(|w| w.window_id() == handle.window_id())
        .then_some(handle)
}

/// Raises dialog `id` when it is open and returns `true`; `false` when it is closed.
pub fn raise_dialog_window(id: &str, cx: &mut App) -> bool {
    let Some(handle) = open_dialog_window_handle(id, cx) else {
        return false;
    };
    handle
        .update(cx, |_, window, _| window.activate_window())
        .is_ok()
}

fn int_rect(bounds: Bounds<Pixels>) -> IntRect {
    IntRect::new(
        f32::from(bounds.origin.x).round() as i32,
        f32::from(bounds.origin.y).round() as i32,
        f32::from(bounds.size.width).round() as i32,
        f32::from(bounds.size.height).round() as i32,
    )
}

fn pixel_bounds(rect: IntRect) -> Bounds<Pixels> {
    Bounds::new(
        point(px(rect.x as f32), px(rect.y as f32)),
        size(px(rect.width as f32), px(rect.height as f32)),
    )
}

fn placement(spec: &DialogWindowSpec, cx: &mut App) -> Bounds<Pixels> {
    let wanted = IntSize::new(
        f32::from(spec.size.width).round() as i32,
        f32::from(spec.size.height).round() as i32,
    );
    let minimum = IntSize::new(
        f32::from(spec.minimum.width).round() as i32,
        f32::from(spec.minimum.height).round() as i32,
    );
    let screens: Vec<IntRect> = cx.displays().iter().map(|d| int_rect(d.bounds())).collect();
    let remembered = cx.try_global::<SettingsHandle>().and_then(|s| {
        let rows =
            s.0.read(cx)
                .list(ids::WORKSPACE_DIALOG_GEOMETRY, WindowId(0));
        find_dialog_geometry(&rows, spec.id)
    });
    if let Some(saved) = remembered
        && let Some(rect) = restored_dialog_rect(
            saved,
            wanted,
            minimum,
            spec.resizable,
            &screens,
            IntMargins::ZERO,
        )
    {
        return pixel_bounds(rect);
    }
    let dialogs: Vec<AnyWindowHandle> = cx
        .try_global::<OpenDialogWindows>()
        .map(|open| open.0.values().copied().collect())
        .unwrap_or_default();
    let opener = cx
        .active_window()
        .into_iter()
        .chain(cx.windows().into_iter().filter(|w| !dialogs.contains(w)))
        .find_map(|w| w.update(cx, |_, window, _| window.bounds()).ok());
    let available = screens
        .first()
        .copied()
        .unwrap_or(IntRect::new(0, 0, 1920, 1080));
    let opener = opener.map(int_rect).unwrap_or(available);
    let (cx_mid, cy_mid) = (opener.x + opener.width / 2, opener.y + opener.height / 2);
    let screen = screens
        .iter()
        .copied()
        .find(|s| {
            cx_mid >= s.x && cx_mid < s.x + s.width && cy_mid >= s.y && cy_mid < s.y + s.height
        })
        .unwrap_or(available);
    pixel_bounds(centred_dialog_rect(
        opener,
        wanted,
        screen,
        IntMargins::ZERO,
    ))
}

fn remember_geometry(id: &'static str, bounds: Bounds<Pixels>, cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|s| s.0.clone()) else {
        return;
    };
    let rows = settings
        .read(cx)
        .list(ids::WORKSPACE_DIALOG_GEOMETRY, WindowId(0));
    let rows = replace_dialog_geometry(rows, id, int_rect(bounds));
    let _ = settings.update(cx, |s, cx| {
        s.set(ids::WORKSPACE_DIALOG_GEOMETRY, SettingValue::List(rows), cx)
    });
}

/// Opens dialog `spec.id` as its own top-level window, or raises it when already open.
pub fn open_dialog_window<V: Render + 'static>(
    spec: DialogWindowSpec,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    cx: &mut App,
) {
    if raise_dialog_window(spec.id, cx) {
        return;
    }
    // A window being updated (the menu's own window) can't report its bounds until the update ends.
    cx.defer(move |cx| open_dialog_window_now(spec, build, cx));
}

fn open_dialog_window_now<V: Render + 'static>(
    spec: DialogWindowSpec,
    build: impl FnOnce(&mut Window, &mut App) -> Entity<V> + 'static,
    cx: &mut App,
) {
    if raise_dialog_window(spec.id, cx) {
        return;
    }
    let bounds = placement(&spec, cx);
    let id = spec.id;
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        titlebar: Some(TitlebarOptions {
            title: Some(spec.title.clone()),
            ..Default::default()
        }),
        focus: true,
        show: true,
        kind: if spec.modal {
            WindowKind::Dialog
        } else {
            WindowKind::Floating
        },
        is_movable: true,
        is_resizable: spec.resizable,
        window_min_size: Some(spec.minimum),
        app_id: Some("hikarisub".into()),
        ..Default::default()
    };
    cx.open_window(options, move |window, cx| {
        cx.default_global::<OpenDialogWindows>()
            .0
            .insert(id, window.window_handle());
        window.on_window_should_close(cx, move |window, cx| {
            remember_geometry(id, window.bounds(), cx);
            true
        });
        build(window, cx)
    })
    .detach();
}

/// Closes dialog window `window`, remembering its geometry under `id` as the title-bar close does.
pub fn close_dialog_window(id: &'static str, window: &mut Window, cx: &mut App) {
    remember_geometry(id, window.bounds(), cx);
    window.remove_window();
}
