use gpui::{App, BorrowAppContext as _};
use hikari_dock::{DockWorkspace, FloatingWindowMenuAction};
use hikari_shell::menu_ids::{
    FLOATING_WINDOW_CLOSE, FLOATING_WINDOW_DOCK, LAYOUT_PRESET_COMMANDS, PANEL_MENU_CLOSE,
    PANEL_MENU_FLOAT, PANEL_MENU_MOVE, PANEL_MENU_OUT_OF_SIDE_BAR, PANEL_MENU_SIDE_BAR_LEFT,
    PANEL_MENU_SIDE_BAR_RIGHT, PANEL_MENU_TAB_LEFT, PANEL_MENU_TAB_RIGHT,
    PANEL_MENU_TO_LEFT_SIDE_BAR, PANEL_MENU_TO_RIGHT_SIDE_BAR, VIEW_LAYOUT_MANAGE,
    VIEW_LAYOUT_RESET, VIEW_LAYOUT_RESTORE_PREVIOUS, VIEW_LAYOUT_SAVE_AS, VIEW_PANEL_IDS,
    VIEW_RESET_SIDE_BARS, panel_close_command, panel_float_command, panel_show_command,
};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, HotkeyWindow, PanelAction,
    request_panel,
};
use serde_json::{Value, json};

use super::{
    apply_preset, apply_saved_layout, current_preset, current_saved_layout, dismiss_layout_notice,
    dock, edge_slot, has_backup, ids, in_main_window, in_node_effects, is_locked, registered,
    reset_layout, reset_side_bars, restore_backup, saved_layout_rows, set_locked, set_node_effects,
    update_side_bars, visual_edge,
};

pub(super) const VIEW_LAYOUT_APPLY_SAVED: &str = "VIEW_LAYOUT_APPLY_SAVED";
pub(super) const VIEW_LAYOUT_DISMISS_NOTICE: &str = "VIEW_LAYOUT_DISMISS_NOTICE";

const TOGGLE_LOCK_LAYOUT: &str = "GLOBAL_TOGGLE_LOCK_LAYOUT";
const TOGGLE_LEFT_SIDE_BAR: &str = "GLOBAL_TOGGLE_LEFT_SIDE_BAR";
const TOGGLE_RIGHT_SIDE_BAR: &str = "GLOBAL_TOGGLE_RIGHT_SIDE_BAR";
const SWAP_SIDE_BARS: &str = "GLOBAL_SWAP_SIDE_BARS";
const NODE_EFFECTS_COMMANDS: [&str; 2] = ["GLOBAL_NODE_EFFECTS", "GLOBAL_TOGGLE_NODE_EFFECTS"];

const SHOW_COMMANDS: [(&str, &str, bool); 9] = [
    ("GLOBAL_SHOW_EXPLORER", ids::EXPLORER, true),
    ("GLOBAL_SHOW_LOG", ids::LOG, true),
    ("GLOBAL_SHOW_GRID", ids::GRID, false),
    ("GLOBAL_HISTORY", ids::HISTORY, false),
    ("GLOBAL_SHOW_SOURCE_CONTROL", ids::SOURCE_CONTROL, false),
    ("GLOBAL_SHOW_MUX_QUEUE", ids::MUX_QUEUE, false),
    ("GLOBAL_SHOW_CHAPTERS", ids::CHAPTERS, false),
    ("GLOBAL_SHOW_AI_AGENT", ids::AGENT, false),
    ("audio.toggle", ids::AUDIO, true),
];

fn locked_reason(cx: &App) -> CommandAvailability {
    if is_locked(cx) {
        CommandAvailability::Disabled(Some("workspace-layout-is-locked"))
    } else {
        CommandAvailability::Enabled
    }
}

fn ensure(reg: &mut CommandRegistry, id: &str) {
    if reg.descriptor(id).is_none() {
        reg.register(CommandDescriptor::custom(
            id.to_owned(),
            HotkeyWindow::Global,
        ));
    }
}

fn ok() -> Result<Value, hikari_shell::CommandError> {
    Ok(Value::Null)
}

fn panel_shown(name: &str, cx: &App) -> bool {
    dock(cx).is_some_and(|dock| dock.read(cx).is_panel_shown(name, cx))
}

fn panel_floating(name: &str, cx: &App) -> bool {
    dock(cx).is_some_and(|dock| dock.read(cx).floating_host().read(cx).is_floating(name))
}

fn menu_target(cx: &App) -> Option<String> {
    cx.try_global::<super::Panels>()?.menu_target.clone()
}

fn on_menu_target(
    cx: &mut App,
    f: impl FnOnce(&gpui::Entity<DockWorkspace>, &str, &mut gpui::Window, &mut App) + 'static,
) {
    let Some(target) = menu_target(cx) else {
        return;
    };
    in_main_window(cx, move |dock, window, cx| f(dock, &target, window, cx));
}

pub(super) fn register(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for (id, preset) in LAYOUT_PRESET_COMMANDS {
            ensure(reg, id);
            reg.register_handler(id, move |_, _, cx| {
                in_main_window(cx, move |_, window, cx| apply_preset(preset, window, cx));
                ok()
            });
            reg.set_availability(id, locked_reason);
            reg.set_checked(id, move |cx| {
                current_saved_layout(cx).is_none() && current_preset(cx).as_deref() == Some(preset)
            });
        }

        ensure(reg, VIEW_LAYOUT_APPLY_SAVED);
        reg.register_handler(VIEW_LAYOUT_APPLY_SAVED, |args, _, cx| {
            if let Some(name) = args.get("name").and_then(Value::as_str) {
                let name = name.to_owned();
                in_main_window(cx, move |_, window, cx| {
                    apply_saved_layout(&name, window, cx);
                });
            }
            ok()
        });
        reg.set_availability(VIEW_LAYOUT_APPLY_SAVED, locked_reason);

        ensure(reg, VIEW_LAYOUT_DISMISS_NOTICE);
        reg.register_handler(VIEW_LAYOUT_DISMISS_NOTICE, |_, _, cx| {
            dismiss_layout_notice(cx);
            ok()
        });

        ensure(reg, VIEW_LAYOUT_RESET);
        reg.register_handler(VIEW_LAYOUT_RESET, |_, _, cx| {
            in_main_window(cx, |_, window, cx| reset_layout(window, cx));
            ok()
        });
        reg.set_availability(VIEW_LAYOUT_RESET, locked_reason);

        ensure(reg, VIEW_LAYOUT_RESTORE_PREVIOUS);
        reg.register_handler(VIEW_LAYOUT_RESTORE_PREVIOUS, |_, _, cx| {
            in_main_window(cx, |_, window, cx| restore_backup(window, cx));
            ok()
        });
        reg.set_availability(VIEW_LAYOUT_RESTORE_PREVIOUS, |cx| {
            if !has_backup(cx) {
                CommandAvailability::Disabled(None)
            } else {
                locked_reason(cx)
            }
        });

        ensure(reg, VIEW_LAYOUT_SAVE_AS);
        reg.register_handler(VIEW_LAYOUT_SAVE_AS, |_, _, cx| {
            in_main_window(cx, |_, window, cx| {
                super::layout_dialogs::open_save_layout(window, cx);
            });
            ok()
        });

        ensure(reg, VIEW_LAYOUT_MANAGE);
        reg.register_handler(VIEW_LAYOUT_MANAGE, |_, _, cx| {
            in_main_window(cx, |_, window, cx| {
                super::layout_dialogs::open_manage_layouts(window, cx);
            });
            ok()
        });
        reg.set_availability(VIEW_LAYOUT_MANAGE, |cx| {
            if saved_layout_rows(cx).0.is_empty() {
                CommandAvailability::Disabled(None)
            } else {
                CommandAvailability::Enabled
            }
        });

        ensure(reg, TOGGLE_LOCK_LAYOUT);
        reg.register_handler(TOGGLE_LOCK_LAYOUT, |_, _, cx| {
            let locked = is_locked(cx);
            in_main_window(cx, move |_, window, cx| set_locked(!locked, window, cx));
            ok()
        });
        reg.set_checked(TOGGLE_LOCK_LAYOUT, is_locked);
        reg.set_availability(TOGGLE_LOCK_LAYOUT, |cx| {
            let floating =
                dock(cx).is_some_and(|d| d.read(cx).floating_host().read(cx).floating_count() > 0);
            if floating && !is_locked(cx) {
                CommandAvailability::Disabled(Some("workspace-dock-floating-panels-to-lock"))
            } else {
                CommandAvailability::Enabled
            }
        });

        for (id, left) in [(TOGGLE_LEFT_SIDE_BAR, true), (TOGGLE_RIGHT_SIDE_BAR, false)] {
            ensure(reg, id);
            reg.register_handler(id, move |_, _, cx| {
                update_side_bars(cx, move |state, both_fit| {
                    let edge = visual_edge(state, left);
                    state.toggle(edge, both_fit);
                });
                ok()
            });
            reg.set_checked(id, move |cx| {
                dock(cx).is_some_and(|d| edge_slot(d.read(cx).sidebars(), left).open)
            });
        }
        ensure(reg, SWAP_SIDE_BARS);
        reg.register_handler(SWAP_SIDE_BARS, |_, _, cx| {
            update_side_bars(cx, |state, _| state.swap());
            ok()
        });
        ensure(reg, VIEW_RESET_SIDE_BARS);
        reg.register_handler(VIEW_RESET_SIDE_BARS, |_, _, cx| {
            reset_side_bars(cx);
            ok()
        });
        reg.set_availability(VIEW_RESET_SIDE_BARS, locked_reason);

        for id in NODE_EFFECTS_COMMANDS {
            ensure(reg, id);
            reg.register_handler(id, |_, _, cx| {
                let on = !in_node_effects(cx);
                in_main_window(cx, move |_, window, cx| set_node_effects(on, window, cx));
                ok()
            });
            reg.set_checked(id, in_node_effects);
            reg.set_availability(id, |cx| {
                if in_node_effects(cx) {
                    CommandAvailability::Enabled
                } else {
                    locked_reason(cx)
                }
            });
        }

        for (id, panel, toggles) in SHOW_COMMANDS {
            ensure(reg, id);
            if id == "audio.toggle" && reg.has_handler(id) {
                continue;
            }
            reg.register_handler(id, move |_, _, cx| {
                let action = if toggles {
                    PanelAction::Toggle
                } else {
                    PanelAction::Show
                };
                request_panel(panel, action, cx);
                Ok(json!({ "panel": panel }))
            });
            if toggles {
                reg.set_checked(id, move |cx| panel_shown(panel, cx));
            }
            reg.set_availability(id, move |cx| {
                if !registered(panel, cx) {
                    CommandAvailability::Disabled(None)
                } else {
                    locked_reason(cx)
                }
            });
        }

        for panel in VIEW_PANEL_IDS {
            let show = panel_show_command(panel);
            ensure(reg, &show);
            reg.register_handler(&show, move |_, _, cx| {
                request_panel(panel, PanelAction::Show, cx);
                ok()
            });
            reg.set_availability(&show, move |cx| {
                if !registered(panel, cx) {
                    CommandAvailability::Disabled(None)
                } else {
                    locked_reason(cx)
                }
            });

            let float = panel_float_command(panel);
            ensure(reg, &float);
            reg.register_handler(&float, move |_, _, cx| {
                request_panel(panel, PanelAction::Float, cx);
                ok()
            });
            reg.set_checked(&float, move |cx| panel_floating(panel, cx));
            reg.set_availability(&float, move |cx| {
                if !panel_shown(panel, cx) {
                    CommandAvailability::Disabled(None)
                } else {
                    locked_reason(cx)
                }
            });

            let close = panel_close_command(panel);
            ensure(reg, &close);
            reg.register_handler(&close, move |_, _, cx| {
                request_panel(panel, PanelAction::Close, cx);
                ok()
            });
            reg.set_availability(&close, move |cx| {
                if !panel_shown(panel, cx) {
                    CommandAvailability::Disabled(None)
                } else {
                    locked_reason(cx)
                }
            });
        }

        register_panel_menu(reg);
    });
}

fn register_panel_menu(reg: &mut CommandRegistry) {
    ensure(reg, PANEL_MENU_MOVE);
    reg.register_handler(PANEL_MENU_MOVE, |_, _, cx| {
        if is_locked(cx) {
            return ok();
        }
        let target = menu_target(cx);
        in_main_window(cx, move |_, window, cx| {
            super::layout_dialogs::open_move_panel(target, window, cx);
        });
        ok()
    });
    reg.set_availability(PANEL_MENU_MOVE, locked_reason);

    for (id, left) in [
        (PANEL_MENU_TO_LEFT_SIDE_BAR, true),
        (PANEL_MENU_TO_RIGHT_SIDE_BAR, false),
    ] {
        ensure(reg, id);
        reg.register_handler(id, move |_, _, cx| {
            on_menu_target(cx, move |dock, name, window, cx| {
                if dock.read(cx).floating_host().read(cx).is_floating(name) {
                    let _ = DockWorkspace::dock_back_panel(dock, name, window, cx);
                }
                dock.update(cx, |dock, cx| {
                    let edge = visual_edge(dock.sidebars(), left);
                    let _ = dock.move_panel_to_sidebar(name, edge, window, cx);
                    cx.emit(hikari_dock::DockWorkspaceEvent::SideBarsChanged);
                });
            });
            ok()
        });
        reg.set_availability(id, locked_reason);
    }

    ensure(reg, PANEL_MENU_OUT_OF_SIDE_BAR);
    reg.register_handler(PANEL_MENU_OUT_OF_SIDE_BAR, |_, _, cx| {
        on_menu_target(cx, |dock, name, window, cx| {
            dock.update(cx, |dock, cx| {
                dock.sidebars_mut().remove_panel(name);
                cx.emit(hikari_dock::DockWorkspaceEvent::SideBarsChanged);
            });
            super::show_panel(dock, name, window, cx);
        });
        ok()
    });
    reg.set_availability(PANEL_MENU_OUT_OF_SIDE_BAR, locked_reason);

    for (id, step) in [
        (PANEL_MENU_SIDE_BAR_LEFT, -1isize),
        (PANEL_MENU_SIDE_BAR_RIGHT, 1),
    ] {
        ensure(reg, id);
        reg.register_handler(id, move |_, _, cx| {
            on_menu_target(cx, move |dock, name, _, cx| {
                dock.update(cx, |dock, cx| {
                    let rtl = dock.sidebars().rtl;
                    let step = if rtl { -step } else { step };
                    dock.sidebars_mut().step_panel(name, step);
                    cx.emit(hikari_dock::DockWorkspaceEvent::SideBarsChanged);
                    cx.notify();
                });
            });
            ok()
        });
        reg.set_availability(id, move |cx| {
            let movable = menu_target(cx).zip(dock(cx)).is_some_and(|(name, dock)| {
                dock.read(cx)
                    .sidebars()
                    .panel_move_capabilities(&name)
                    .is_some_and(|(_, left, right)| if step < 0 { left } else { right })
            });
            if movable {
                locked_reason(cx)
            } else {
                CommandAvailability::Disabled(None)
            }
        });
    }

    for (id, step) in [(PANEL_MENU_TAB_LEFT, -1isize), (PANEL_MENU_TAB_RIGHT, 1)] {
        ensure(reg, id);
        reg.register_handler(id, move |_, _, cx| {
            on_menu_target(cx, move |dock, name, window, cx| {
                dock.update(cx, |dock, cx| {
                    let step = if dock.is_rtl() { -step } else { step };
                    let _ = dock.move_tab(name, step, window, cx);
                });
            });
            ok()
        });
        reg.set_availability(id, move |cx| {
            let movable = menu_target(cx).zip(dock(cx)).is_some_and(|(name, dock)| {
                dock.read(cx)
                    .tab_position(&name, cx)
                    .is_some_and(|(ix, count)| {
                        ix.checked_add_signed(step)
                            .is_some_and(|target| target < count)
                    })
            });
            if movable {
                locked_reason(cx)
            } else {
                CommandAvailability::Disabled(None)
            }
        });
    }

    ensure(reg, PANEL_MENU_FLOAT);
    reg.register_handler(PANEL_MENU_FLOAT, |_, _, cx| {
        if let Some(name) = menu_target(cx) {
            request_panel(&name, PanelAction::Float, cx);
        }
        ok()
    });
    reg.set_availability(PANEL_MENU_FLOAT, locked_reason);

    for (id, action) in [
        (FLOATING_WINDOW_DOCK, FloatingWindowMenuAction::Dock),
        (FLOATING_WINDOW_CLOSE, FloatingWindowMenuAction::Close),
    ] {
        ensure(reg, id);
        reg.register_handler(id, move |_, _, cx| {
            if let Some(name) = menu_target(cx) {
                in_main_window(cx, move |dock, window, cx| {
                    let _ =
                        DockWorkspace::invoke_floating_window_menu(dock, &name, action, window, cx);
                });
            }
            ok()
        });
    }

    ensure(reg, PANEL_MENU_CLOSE);
    reg.register_handler(PANEL_MENU_CLOSE, |_, _, cx| {
        if let Some(name) = menu_target(cx) {
            request_panel(&name, PanelAction::Close, cx);
        }
        ok()
    });
    reg.set_availability(PANEL_MENU_CLOSE, |cx| {
        let closable = menu_target(cx).zip(dock(cx)).is_some_and(|(name, dock)| {
            dock.read(cx).panel_meta(&name).is_some_and(|m| m.closable)
        });
        if closable {
            locked_reason(cx)
        } else {
            CommandAvailability::Disabled(None)
        }
    });
}
