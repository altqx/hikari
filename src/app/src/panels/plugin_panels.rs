use gpui::{App, BorrowAppContext as _};
use hikari_plugins_ui::{on_plugins_changed, plugin_panels};
use hikari_shell::{CommandRegistry, MenuItem, register_submenu_additions};

use super::commands::register_panel_commands;
use super::view_menu::panel_rows;

pub(super) fn register(cx: &mut App) {
    register_submenu_additions(cx, "view-panels", panel_submenus);
    add_commands(cx);
    if let Some(watch) = on_plugins_changed(cx, add_commands) {
        watch.detach();
    }
}

fn add_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let panels = plugin_panels(cx);
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for panel in panels {
            register_panel_commands(reg, &panel.dock_id);
        }
    });
}

fn panel_submenus(cx: &mut App) -> Vec<MenuItem> {
    plugin_panels(cx)
        .into_iter()
        .filter(|panel| panel.is_shown)
        .map(|panel| {
            MenuItem::submenu(
                format!("view-panels-{}", panel.dock_id),
                panel.title.replace('&', "&&"),
                panel_rows(&panel.dock_id, cx),
            )
            .submenu_icon("plugins")
            .submenu_detail(panel.plugin_name)
        })
        .collect()
}
