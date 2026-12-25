use std::collections::HashMap;

use gpui::{App, BorrowAppContext as _, Entity};
use hikari_dock::{DockPanelMeta, PanelCatalog};
use hikari_i18n::FluentArgs;
use hikari_plugins_ui::{on_plugins_changed, plugin_panels};
use hikari_shell::{CommandRegistry, I18nEntity, MenuItem, register_submenu_additions};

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

/// Gives the plugin panels in `catalog` their titles, and tooltips that name their plugins.
pub(super) fn name_in(catalog: &PanelCatalog, i18n: &Entity<I18nEntity>, cx: &App) {
    for panel in plugin_panels(cx) {
        let mut args = FluentArgs::new();
        args.set("arg1", panel.title.as_str());
        args.set("arg2", panel.plugin_name.as_str());
        let tip = i18n.read(cx).runtime().format("plugins-from", &args);
        catalog.set_title(&panel.dock_id, panel.title.into());
        catalog.set_tip(&panel.dock_id, Some(tip.into()));
    }
}

pub(super) fn apply_meta(metas: &mut [DockPanelMeta], cx: &App) {
    let plugins: HashMap<String, _> = plugin_panels(cx)
        .into_iter()
        .map(|panel| (panel.dock_id.clone(), panel))
        .collect();
    for meta in metas {
        if let Some(panel) = plugins.get(&meta.name) {
            meta.title = panel.title.clone().into();
            meta.icon = Some(panel.icon.clone().into());
        }
    }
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
            .submenu_icon(panel.icon)
            .submenu_detail(panel.plugin_name)
        })
        .collect()
}
