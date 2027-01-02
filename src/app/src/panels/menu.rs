use gpui::{AnyWindowHandle, App, Bounds, Pixels, Point, point, px};
use hikari_plugins_ui::{plugin_panel_about, plugin_panel_menu, plugin_panel_missing};
use hikari_settings::WindowId;
use hikari_shell::menu_ids::{
    FLOATING_WINDOW_CLOSE, FLOATING_WINDOW_DOCK, PANEL_MENU_CLOSE, PANEL_MENU_FLOAT,
    PANEL_MENU_MOVE, PANEL_MENU_OUT_OF_SIDE_BAR, PANEL_MENU_SIDE_BAR_LEFT,
    PANEL_MENU_SIDE_BAR_RIGHT, PANEL_MENU_TAB_LEFT, PANEL_MENU_TAB_RIGHT,
    PANEL_MENU_TO_LEFT_SIDE_BAR, PANEL_MENU_TO_RIGHT_SIDE_BAR,
};
use hikari_shell::{
    ContextMenuSpec, MenuItem, panel_menu_handler, panel_menu_rows, show_context_menu,
};
use serde_json::json;

use super::{dock, ids, in_shell_window, panels_mut};

fn panel_menu_items(shell: WindowId, name: &str, cx: &mut App) -> Vec<MenuItem> {
    let mut items = panel_menu_rows(name, cx);
    items.extend(plugin_panel_menu(name, cx));
    if !items.is_empty() {
        items.push(MenuItem::Separator);
    }
    items.extend(shared_menu_items(shell, name, cx));
    items
}

fn row(command: &'static str, label_ftl: &str, icon: &'static str, cx: &App) -> MenuItem {
    MenuItem::literal(command, super::view_menu::text(label_ftl, cx))
        .icon(icon)
        .into()
}

fn shared_menu_items(shell: WindowId, name: &str, cx: &App) -> Vec<MenuItem> {
    let Some(dock) = dock(shell, cx) else {
        return Vec::new();
    };
    let dock = dock.read(cx);
    let sidebars = dock.sidebars();
    let side = sidebars.contains_panel(name);
    let on_left = side == Some(sidebars.visual_left_edge());
    let on_right = side == Some(sidebars.visual_right_edge());
    let holdable =
        ids::side_bar_may_hold(name) && dock.panel_meta(name).is_none_or(|m| m.allowed_in_sidebar);
    let side_count = side.map_or(0, |edge| sidebars.slot(edge).panels.len());
    let tab_count = if side.is_some() {
        0
    } else {
        dock.tab_position(name, cx).map_or(0, |(_, count)| count)
    };
    let floating = dock.floating_host().read(cx).floats_alone(name);

    let mut items = vec![MenuItem::command(
        PANEL_MENU_MOVE,
        "workspace-move-panel-0ae16530",
    )];
    if holdable && !on_left {
        items.push(row(
            PANEL_MENU_TO_LEFT_SIDE_BAR,
            "workspace-move-to-the-left-side",
            "side-bar-left",
            cx,
        ));
    }
    if holdable && !on_right {
        items.push(row(
            PANEL_MENU_TO_RIGHT_SIDE_BAR,
            "workspace-move-to-the-right-side",
            "side-bar-right",
            cx,
        ));
    }
    if side.is_some() {
        items.push(row(
            PANEL_MENU_OUT_OF_SIDE_BAR,
            "workspace-move-out-of-the-side",
            "side-bar-off",
            cx,
        ));
    }
    if side_count > 1 {
        items.push(row(
            PANEL_MENU_SIDE_BAR_LEFT,
            "workspace-move-left-in-the-side",
            "tab-move-left",
            cx,
        ));
        items.push(row(
            PANEL_MENU_SIDE_BAR_RIGHT,
            "workspace-move-right-in-the-side",
            "tab-move-right",
            cx,
        ));
    }
    if tab_count > 1 {
        items.push(row(
            PANEL_MENU_TAB_LEFT,
            "workspace-move-tab-left",
            "tab-move-left",
            cx,
        ));
        items.push(row(
            PANEL_MENU_TAB_RIGHT,
            "workspace-move-tab-right",
            "tab-move-right",
            cx,
        ));
    }
    items.push(if floating {
        row(PANEL_MENU_FLOAT, "workspace-dock", "panel-dock", cx)
    } else {
        row(PANEL_MENU_FLOAT, "workspace-float", "panel-float", cx)
    });
    items.push(MenuItem::Separator);
    items.push(super::view_menu::lock_layout_row(
        "workspace-lock-layout",
        cx,
    ));
    items.push(MenuItem::Separator);
    if let Some(about) = plugin_panel_about(name, cx) {
        items.extend([about, MenuItem::Separator]);
    }
    items.push(if plugin_panel_missing(name, cx) {
        let label = "main-window-remove-from-the-layout";
        row(PANEL_MENU_CLOSE, label, "remove", cx)
    } else {
        row(PANEL_MENU_CLOSE, "workspace-close", "tab-close", cx)
    });
    items
}

pub(super) fn open_panel_menu(
    shell: WindowId,
    name: &str,
    window_menu: bool,
    anchor: Option<Point<Pixels>>,
    button: Option<Bounds<Pixels>>,
    from: Option<AnyWindowHandle>,
    cx: &mut App,
) {
    let items = if window_menu {
        vec![
            row(FLOATING_WINDOW_DOCK, "workspace-dock", "panel-dock", cx),
            MenuItem::Separator,
            row(FLOATING_WINDOW_CLOSE, "workspace-close", "tab-close", cx),
        ]
    } else {
        panel_menu_items(shell, name, cx)
    };
    set_menu_target(shell, name, cx);
    let anchor = anchor.unwrap_or_else(|| point(px(0.0), px(0.0)));
    let target = name.to_owned();
    let panel_handler = (!window_menu).then(|| panel_menu_handler(name, cx));
    let spec = ContextMenuSpec::new(anchor, items).on_activate(move |row, args, window, cx| {
        set_menu_target(shell, &target, cx);
        panel_handler
            .as_ref()
            .is_some_and(|run| run(row, args, window, cx))
    });
    let spec = match button {
        Some(bounds) => spec.below(bounds),
        None => spec,
    };
    match from {
        Some(handle) => cx.defer(move |cx| {
            let _ = handle.update(cx, |_, window, cx| show_context_menu(window, cx, spec));
        }),
        None => in_shell_window(shell, cx, move |_, window, cx| {
            show_context_menu(window, cx, spec);
        }),
    }
}

const SHOW_HIDDEN_PANEL: &str = "hikari.panels.showHidden";

pub(super) fn open_hidden_panels(
    shell: WindowId,
    hidden: &[String],
    button: Bounds<Pixels>,
    cx: &mut App,
) {
    let Some(dock) = dock(shell, cx) else {
        return;
    };
    let items = hidden
        .iter()
        .filter_map(|name| {
            let meta = dock.read(cx).panel_meta(name)?;
            let mut row = MenuItem::literal(SHOW_HIDDEN_PANEL, meta.title.clone())
                .args(json!(name))
                .enabled(true);
            if let Some(icon) = &meta.icon {
                row = row.icon(icon.clone());
            }
            Some(row.into())
        })
        .collect();
    let spec = ContextMenuSpec::new(button.bottom_left(), items)
        .below(button)
        .on_activate(move |_, args, _, cx| {
            if let Some(name) = args.as_str().map(str::to_owned) {
                in_shell_window(shell, cx, move |dock, window, cx| {
                    super::show_panel(dock, &name, window, cx);
                });
            }
            true
        });
    in_shell_window(shell, cx, move |_, window, cx| {
        show_context_menu(window, cx, spec);
    });
}

fn set_menu_target(shell: WindowId, name: &str, cx: &mut App) {
    if let Some(panels) = panels_mut(shell, cx) {
        panels.menu_target = Some(name.to_owned());
    }
}
