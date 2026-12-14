use gpui::{App, Pixels, Point, point, px};
use hikari_shell::menu_ids::{
    PANEL_MENU_CLOSE, PANEL_MENU_FLOAT, PANEL_MENU_MOVE, PANEL_MENU_OUT_OF_SIDE_BAR,
    PANEL_MENU_SIDE_BAR_LEFT, PANEL_MENU_SIDE_BAR_RIGHT, PANEL_MENU_TAB_LEFT, PANEL_MENU_TAB_RIGHT,
    PANEL_MENU_TO_LEFT_SIDE_BAR, PANEL_MENU_TO_RIGHT_SIDE_BAR,
};
use hikari_shell::{ContextMenuSpec, MenuItem};

use super::{Panels, dock, ids};

fn panel_menu_items(name: &str, cx: &App) -> Vec<MenuItem> {
    let Some(dock) = dock(cx) else {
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
    let floating = dock.floating_host().read(cx).is_floating(name);

    let mut items = vec![MenuItem::command(
        PANEL_MENU_MOVE,
        "workspace-move-panel-0ae16530",
    )];
    if holdable && !on_left {
        items.push(MenuItem::command(
            PANEL_MENU_TO_LEFT_SIDE_BAR,
            "workspace-move-to-the-left-side",
        ));
    }
    if holdable && !on_right {
        items.push(MenuItem::command(
            PANEL_MENU_TO_RIGHT_SIDE_BAR,
            "workspace-move-to-the-right-side",
        ));
    }
    if side.is_some() {
        items.push(MenuItem::command(
            PANEL_MENU_OUT_OF_SIDE_BAR,
            "workspace-move-out-of-the-side",
        ));
    }
    if side_count > 1 {
        items.push(MenuItem::command(
            PANEL_MENU_SIDE_BAR_LEFT,
            "workspace-move-left-in-the-side",
        ));
        items.push(MenuItem::command(
            PANEL_MENU_SIDE_BAR_RIGHT,
            "workspace-move-right-in-the-side",
        ));
    }
    if tab_count > 1 {
        items.push(MenuItem::command(
            PANEL_MENU_TAB_LEFT,
            "workspace-move-tab-left",
        ));
        items.push(MenuItem::command(
            PANEL_MENU_TAB_RIGHT,
            "workspace-move-tab-right",
        ));
    }
    items.push(MenuItem::command(
        PANEL_MENU_FLOAT,
        if floating {
            "workspace-dock"
        } else {
            "workspace-float"
        },
    ));
    items.push(MenuItem::Separator);
    items.push(MenuItem::command(
        "GLOBAL_TOGGLE_LOCK_LAYOUT",
        "workspace-lock-layout",
    ));
    items.push(MenuItem::Separator);
    items.push(MenuItem::command(PANEL_MENU_CLOSE, "workspace-close"));
    items
}

pub(super) fn open_panel_menu(name: &str, anchor: Option<Point<Pixels>>, cx: &mut App) {
    let items = panel_menu_items(name, cx);
    let Some(panels) = cx.try_global::<Panels>() else {
        return;
    };
    let Some(host) = panels.context_menu.upgrade() else {
        return;
    };
    cx.global_mut::<Panels>().menu_target = Some(name.to_owned());
    let anchor = anchor.unwrap_or_else(|| point(px(0.0), px(0.0)));
    host.update(cx, |host, cx| {
        host.open(ContextMenuSpec { anchor, items }, cx);
    });
}
