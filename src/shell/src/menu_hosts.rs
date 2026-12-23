use std::collections::HashMap;

use gpui::{App, Entity, Global, WeakEntity, Window, WindowId};
pub use hikari_dock::ShowFocusedContextMenu;

use crate::menu_bar::{MenuBarHost, MenuItem};
use crate::overlays::{ContextMenuHost, ContextMenuSpec, DialogHost, DialogSpec, dialog_host_of};
use crate::shell_windows::{command_window, shell_window_handle};

#[derive(Default, Clone)]
struct WindowMenus {
    menu_bar: Option<WeakEntity<MenuBarHost>>,
    context_menu: Option<WeakEntity<ContextMenuHost>>,
}

/// The menu bar and context-menu host each window renders, so panels and the key router can reach them.
#[derive(Default)]
pub struct MenuHosts {
    windows: HashMap<WindowId, WindowMenus>,
}

impl Global for MenuHosts {}

fn same<T>(slot: &Option<WeakEntity<T>>, host: &WeakEntity<T>) -> bool {
    slot.as_ref()
        .is_some_and(|s| s.entity_id() == host.entity_id())
}

pub(crate) fn register_menu_bar(window: WindowId, host: WeakEntity<MenuBarHost>, cx: &mut App) {
    let known = cx
        .try_global::<MenuHosts>()
        .and_then(|h| h.windows.get(&window))
        .is_some_and(|w| same(&w.menu_bar, &host));
    if !known {
        cx.default_global::<MenuHosts>()
            .windows
            .entry(window)
            .or_default()
            .menu_bar = Some(host);
        crate::key_router::install_menu_key_interceptor(cx);
    }
}

pub(crate) fn register_context_menu(
    window: WindowId,
    host: WeakEntity<ContextMenuHost>,
    cx: &mut App,
) {
    let known = cx
        .try_global::<MenuHosts>()
        .and_then(|h| h.windows.get(&window))
        .is_some_and(|w| same(&w.context_menu, &host));
    if !known {
        cx.default_global::<MenuHosts>()
            .windows
            .entry(window)
            .or_default()
            .context_menu = Some(host);
        crate::key_router::install_menu_key_interceptor(cx);
    }
}

/// The dialog host of `window`, or of the window a dialog `window` was opened over.
pub fn dialog_host_for(window: WindowId, cx: &App) -> Option<Entity<DialogHost>> {
    dialog_host_of(window, cx)
}

/// The dialog host of the main window a command acts on, as [`command_window`] finds it.
pub fn command_dialog_host(window: Option<&Window>, cx: &mut App) -> Option<Entity<DialogHost>> {
    let shell = command_window(window, cx)?;
    dialog_host_for(shell_window_handle(shell, cx)?.window_id(), cx)
}

/// Opens `spec` on top of `window`'s dialog stack, closing its menus first.
/// Returns `false` when the window has no dialog host (it never rendered one).
pub fn show_dialog(window: &mut Window, cx: &mut App, spec: DialogSpec) -> bool {
    let Some(host) = dialog_host_for(window.window_handle().window_id(), cx) else {
        return false;
    };
    dismiss_menus(window, cx);
    host.update(cx, |host, cx| host.open(spec, cx));
    window.refresh();
    true
}

pub fn menu_bar_for(window: WindowId, cx: &App) -> Option<Entity<MenuBarHost>> {
    cx.try_global::<MenuHosts>()?
        .windows
        .get(&window)?
        .menu_bar
        .as_ref()?
        .upgrade()
}

pub fn context_menu_for(window: WindowId, cx: &App) -> Option<Entity<ContextMenuHost>> {
    cx.try_global::<MenuHosts>()?
        .windows
        .get(&window)?
        .context_menu
        .as_ref()?
        .upgrade()
}

/// Opens `spec` in `window`'s context-menu host, closing any open menu bar menu first.
/// Returns `false` when the window has no host (it never rendered one).
pub fn show_context_menu(window: &mut Window, cx: &mut App, spec: ContextMenuSpec) -> bool {
    let id = window.window_handle().window_id();
    let Some(host) = context_menu_for(id, cx) else {
        return false;
    };
    if let Some(bar) = menu_bar_for(id, cx) {
        bar.update(cx, |bar, cx| bar.dismiss(cx));
    }
    host.update(cx, |host, cx| host.open(spec, cx));
    window.refresh();
    true
}

/// Replaces the rows of `window`'s open context menu, keeping it open (a device list that
/// changes while shown); `false` when no context menu is open there.
pub fn update_context_menu(window: &mut Window, cx: &mut App, items: Vec<MenuItem>) -> bool {
    let id = window.window_handle().window_id();
    let updated = context_menu_for(id, cx)
        .is_some_and(|host| host.update(cx, |host, cx| host.set_items(items, cx)));
    if updated {
        window.refresh();
    }
    updated
}

/// Closes the context menu and any menu bar menu in `window`.
pub fn dismiss_menus(window: &Window, cx: &mut App) {
    let id = window.window_handle().window_id();
    if let Some(host) = context_menu_for(id, cx) {
        host.update(cx, |host, cx| {
            host.close(cx);
        });
    }
    if let Some(bar) = menu_bar_for(id, cx) {
        bar.update(cx, |bar, cx| bar.dismiss(cx));
    }
}
