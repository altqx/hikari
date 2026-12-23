use gpui::{App, BorrowAppContext as _, Context, Entity, Window};
use hikari_dock::{DockWorkspace, FloatingWindowMenuAction};
use hikari_node_panel::NodeEffects;
use hikari_settings::ids::AI_OFF;
use hikari_shell::menu_ids::{
    EDIT_SET_UP_AGENT, FLOATING_WINDOW_CLOSE, FLOATING_WINDOW_DOCK, LAYOUT_PRESET_COMMANDS,
    PANEL_MENU_CLOSE, PANEL_MENU_FLOAT, PANEL_MENU_MOVE, PANEL_MENU_OUT_OF_SIDE_BAR,
    PANEL_MENU_SIDE_BAR_LEFT, PANEL_MENU_SIDE_BAR_RIGHT, PANEL_MENU_TAB_LEFT, PANEL_MENU_TAB_RIGHT,
    PANEL_MENU_TO_LEFT_SIDE_BAR, PANEL_MENU_TO_RIGHT_SIDE_BAR, VIEW_LAYOUT_MANAGE,
    VIEW_LAYOUT_RESET, VIEW_LAYOUT_RESTORE_PREVIOUS, VIEW_LAYOUT_SAVE_AS, VIEW_RESET_SIDE_BARS,
    panel_close_command, panel_float_command, panel_show_command,
};
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, HotkeyWindow,
    I18nHandle, LogSeverity, Need, PanelAction, SettingsHandle, active_settings_window,
    command_window, log_notice, needs_met, request_panel,
};
use hikari_tools_ui::{
    FIND_NEXT_COMMAND_ID, FIND_PREVIOUS_COMMAND_ID, FindReplacePanelView, is_empty_command_args,
    run_find_replace_command,
};
use serde_json::{Value, json};

use super::timing_tools::show_history;
use super::{
    apply_preset, apply_saved_layout, current_preset, current_saved_layout, dismiss_layout_notice,
    dock, edge_slot, has_backup, hide_panel, ids, in_main_window, in_node_effects, in_shell_window,
    is_locked, registered, reset_layout, reset_side_bars, restore_backup, saved_layout_rows,
    set_locked, set_node_effects, show_panel, toggle_node_effects, update_side_bars, visual_edge,
};

pub(super) const VIEW_LAYOUT_APPLY_SAVED: &str = "VIEW_LAYOUT_APPLY_SAVED";
pub(super) const VIEW_LAYOUT_DISMISS_NOTICE: &str = "VIEW_LAYOUT_DISMISS_NOTICE";

const TOGGLE_LOCK_LAYOUT: &str = "GLOBAL_TOGGLE_LOCK_LAYOUT";
const TOGGLE_LEFT_SIDE_BAR: &str = "GLOBAL_TOGGLE_LEFT_SIDE_BAR";
const TOGGLE_RIGHT_SIDE_BAR: &str = "GLOBAL_TOGGLE_RIGHT_SIDE_BAR";
const SWAP_SIDE_BARS: &str = "GLOBAL_SWAP_SIDE_BARS";
const NODE_EFFECTS_COMMANDS: [&str; 2] = ["GLOBAL_NODE_EFFECTS", "GLOBAL_TOGGLE_NODE_EFFECTS"];

const TYPESETTING_GRAPH: &str = "GLOBAL_TYPESETTING_GRAPH";

#[derive(Clone, Copy, PartialEq)]
enum Opens {
    Show,
    ShowHistory,
    Toggle,
    Find { replace: bool },
}

#[derive(Clone, Copy)]
struct PanelCommand {
    id: &'static str,
    panel: &'static str,
    opens: Opens,
    needs: &'static [Need],
    lane_handler_wins: bool,
}

impl PanelCommand {
    const fn new(id: &'static str, panel: &'static str, opens: Opens) -> Self {
        Self {
            id,
            panel,
            opens,
            needs: &[],
            lane_handler_wins: false,
        }
    }

    const fn needs(mut self, needs: &'static [Need]) -> Self {
        self.needs = needs;
        self
    }

    const fn lane_handler_wins(mut self) -> Self {
        self.lane_handler_wins = true;
        self
    }

    fn run(self, args: &Value, cx: &mut App) -> Result<Value, CommandError> {
        let opened = match self.opens {
            Opens::Show => request_panel(self.panel, PanelAction::Show, cx),
            Opens::ShowHistory => {
                in_main_window(cx, show_history);
                registered(self.panel, cx)
            }
            Opens::Toggle => request_panel(self.panel, PanelAction::Toggle, cx),
            Opens::Find { .. } if !is_empty_command_args(args) => {
                return run_find_replace_command(args, cx);
            }
            Opens::Find { replace } => {
                in_main_window(cx, move |dock, window, cx| {
                    open_find(dock, replace, window, cx);
                });
                registered(self.panel, cx)
            }
        };
        if opened {
            Ok(json!({ "panel": self.panel }))
        } else {
            Err(CommandError::Execution(format!(
                "the {} panel is not here",
                self.panel
            )))
        }
    }

    fn availability(self, cx: &App) -> CommandAvailability {
        if !registered(self.panel, cx) || !needs_met(self.needs, cx) {
            CommandAvailability::Disabled(None)
        } else if self.opens == Opens::Toggle {
            locked_reason(cx)
        } else {
            CommandAvailability::Enabled
        }
    }
}

const PANEL_COMMANDS: [PanelCommand; 13] = [
    PanelCommand::new("GLOBAL_SHOW_EXPLORER", ids::EXPLORER, Opens::Toggle),
    PanelCommand::new("GLOBAL_SHOW_LOG", ids::LOG, Opens::Toggle),
    PanelCommand::new("GLOBAL_SHOW_GRID", ids::GRID, Opens::Show),
    PanelCommand::new("GLOBAL_HISTORY", ids::HISTORY, Opens::ShowHistory).needs(&[Need::Document]),
    PanelCommand::new("GLOBAL_SEARCH", ids::SEARCH, Opens::Find { replace: false })
        .needs(&[Need::ActiveLine]),
    PanelCommand::new(
        "GLOBAL_FIND_REPLACE",
        ids::SEARCH,
        Opens::Find { replace: true },
    )
    .needs(&[Need::ActiveLine]),
    PanelCommand::new("GLOBAL_SHOW_SHIFT_TIMES", ids::TIMING, Opens::Show),
    PanelCommand::new(
        "GLOBAL_SHOW_TIMING_POSTPROCESSOR",
        ids::POSTPROCESSOR,
        Opens::Show,
    ),
    PanelCommand::new("GLOBAL_OPEN_SPELLCHECKER", ids::SPELLCHECKER, Opens::Show)
        .needs(&[Need::Document])
        .lane_handler_wins(),
    PanelCommand::new("GLOBAL_SHOW_QC_NOTES", ids::QC_NOTES, Opens::Show),
    PanelCommand::new("GLOBAL_SHOW_AI_AGENT", ids::AGENT, Opens::Show),
    PanelCommand::new("GLOBAL_SHOW_AI_REVIEW", ids::REVIEW, Opens::Show).lane_handler_wins(),
    PanelCommand::new("audio.toggle", ids::AUDIO, Opens::Toggle).lane_handler_wins(),
];

fn find_view(dock: &Entity<DockWorkspace>, cx: &App) -> Option<Entity<FindReplacePanelView>> {
    let entry = dock.read(cx).catalog().get(ids::SEARCH)?;
    entry.any_view().downcast::<FindReplacePanelView>().ok()
}

fn find_again_availability(cx: &App) -> CommandAvailability {
    let busy = dock(cx)
        .and_then(|dock| find_view(&dock, cx))
        .is_some_and(|view| view.read(cx).busy());
    if busy || !needs_met(&[Need::ActiveLine], cx) {
        CommandAvailability::Disabled(None)
    } else {
        CommandAvailability::Enabled
    }
}

type FindAgain = fn(&mut FindReplacePanelView, &mut Context<FindReplacePanelView>);

const FIND_AGAIN_COMMANDS: [(&str, FindAgain); 2] = [
    (FIND_NEXT_COMMAND_ID, FindReplacePanelView::find_next_again),
    (
        FIND_PREVIOUS_COMMAND_ID,
        FindReplacePanelView::find_previous_again,
    ),
];

fn open_find(dock: &Entity<DockWorkspace>, replace: bool, window: &mut Window, cx: &mut App) {
    let has_focus = panel_has_focus(dock, ids::SEARCH, window, cx);
    let replace_shown = find_view(dock, cx).is_some_and(|view| view.read(cx).replace_shown());
    if has_focus && (!replace || replace_shown) {
        hide_panel(dock, ids::SEARCH, window, cx);
        if let Some(editor) = dock.read(cx).catalog().get(ids::EDITOR) {
            window.focus(&editor.focus_handle(cx), cx);
        }
        return;
    }
    show_panel(dock, ids::SEARCH, window, cx);
    if let Some(view) = find_view(dock, cx) {
        view.update(cx, |view, cx| {
            view.open_find(replace, cx);
            view.focus_find(window, cx);
        });
    }
}

fn panel_has_focus(
    dock: &Entity<DockWorkspace>,
    panel: &str,
    window: &Window,
    cx: &mut App,
) -> bool {
    let Some(entry) = dock.read(cx).catalog().get(panel) else {
        return false;
    };
    let focus = entry.focus_handle(cx);
    let floating = dock
        .read(cx)
        .floating_host()
        .read(cx)
        .floating_window(panel);
    match floating {
        Some(floating) => floating
            .update(cx, |_, window, cx| focus.contains_focused(window, cx))
            .unwrap_or(false),
        None => focus.contains_focused(window, cx),
    }
}

fn locked_reason(cx: &App) -> CommandAvailability {
    if is_locked(cx) {
        CommandAvailability::Disabled(Some("workspace-layout-is-locked"))
    } else {
        CommandAvailability::Enabled
    }
}

fn ai_is_on(cx: &App) -> bool {
    cx.try_global::<SettingsHandle>().is_some_and(|settings| {
        !settings
            .0
            .read(cx)
            .boolean(AI_OFF, active_settings_window(cx))
    })
}

fn in_translation_mode(cx: &App) -> bool {
    cx.global::<CommandRegistry>()
        .is_checked("GLOBAL_TRANSLATION_MODE", cx)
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

        ensure(reg, EDIT_SET_UP_AGENT);
        reg.register_handler(EDIT_SET_UP_AGENT, |_, _, cx| {
            request_panel(ids::AGENT, PanelAction::Show, cx);
            ok()
        });
        reg.set_availability(EDIT_SET_UP_AGENT, |cx| {
            if ai_is_on(cx) {
                CommandAvailability::Hidden
            } else if registered(ids::AGENT, cx) {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            }
        });

        for id in NODE_EFFECTS_COMMANDS {
            ensure(reg, id);
            reg.register_handler(id, |_, window, cx| {
                if let Some(shell) = command_window(window.as_deref(), cx) {
                    in_shell_window(shell, cx, toggle_node_effects);
                }
                ok()
            });
            reg.set_checked(id, in_node_effects);
            reg.set_availability(id, |cx| {
                if in_node_effects(cx) {
                    CommandAvailability::Enabled
                } else if !NodeEffects::active(cx).is_some_and(|e| e.read(cx).can_enter()) {
                    CommandAvailability::Disabled(Some("main-window-open-a-file-first"))
                } else {
                    locked_reason(cx)
                }
            });
        }

        ensure(reg, TYPESETTING_GRAPH);
        reg.register_handler(TYPESETTING_GRAPH, |_, window, cx| {
            let Some(shell) = command_window(window.as_deref(), cx) else {
                return ok();
            };
            in_shell_window(shell, cx, |window, cx| {
                if NodeEffects::of(window, cx).update(cx, NodeEffects::target_selected_lines) {
                    set_node_effects(true, window, cx);
                    return;
                }
                let title = cx
                    .global::<I18nHandle>()
                    .0
                    .read(cx)
                    .get("node-effects-select-the-lines-a-typesetting")
                    .into_owned();
                log_notice(cx, LogSeverity::Info, title, "");
            });
            ok()
        });
        reg.set_availability(TYPESETTING_GRAPH, |cx| {
            if needs_met(&[Need::Document], cx) {
                locked_reason(cx)
            } else {
                CommandAvailability::Disabled(None)
            }
        });

        for command in PANEL_COMMANDS {
            ensure(reg, command.id);
            if command.lane_handler_wins && reg.has_handler(command.id) {
                continue;
            }
            reg.register_handler(command.id, move |args, _, cx| command.run(args, cx));
            if command.opens == Opens::Toggle {
                reg.set_checked(command.id, move |cx| panel_shown(command.panel, cx));
            }
            reg.set_availability(command.id, move |cx| command.availability(cx));
        }

        for (id, find) in FIND_AGAIN_COMMANDS {
            ensure(reg, id);
            reg.register_handler(id, move |_, _, cx| {
                let view = dock(cx)
                    .and_then(|dock| find_view(&dock, cx))
                    .ok_or_else(|| CommandError::Execution("the Find panel is not here".into()))?;
                view.update(cx, find);
                ok()
            });
            reg.set_availability(id, find_again_availability);
        }

        for panel in super::view_menu::panels() {
            let show = panel_show_command(panel);
            ensure(reg, &show);
            reg.register_handler(&show, move |_, _, cx| {
                request_panel(panel, PanelAction::Show, cx);
                ok()
            });
            reg.set_availability(&show, move |cx| {
                if panel == ids::ORIGINAL && !in_translation_mode(cx) {
                    CommandAvailability::Disabled(Some("main-window-only-in-translation-mode"))
                } else if !registered(panel, cx) {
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
                    let closes_reference = action == FloatingWindowMenuAction::Close
                        && dock
                            .read(cx)
                            .floating_host()
                            .read(cx)
                            .floating_group_panels(&name)
                            .iter()
                            .any(|panel| panel == ids::REFERENCE);
                    if closes_reference {
                        crate::reference_wiring::close_reference(cx);
                    }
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

#[cfg(test)]
mod tests {
    use gpui::AppContext as _;
    use gpui::Keystroke;
    use hikari_ass::load_ass;
    use hikari_document::Document;
    use hikari_panel_grid::GridPanelView;
    use hikari_plugins_ui::PluginRuntimeGlobal;
    use hikari_shell::{SettingsHandle, WorkspaceHandle};

    use super::*;
    use crate::{ShellWindow, build_service_registry, install_standard_globals};

    #[test]
    fn panel_commands_open_and_focus_their_panel_or_fail() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            session.update(|cx| {
                let plugin_runtime = PluginRuntimeGlobal::new(None);
                let services = build_service_registry(&plugin_runtime, None);
                install_standard_globals(cx, None, services, plugin_runtime);
                let settings = cx.global::<SettingsHandle>().0.clone();
                settings.update(cx, |settings, cx| {
                    settings
                        .set(hikari_settings::ids::AI_OFF, false, cx)
                        .unwrap();
                });
                let workspace = cx.global::<WorkspaceHandle>().0.clone();
                let one_line = b"[Script Info]\n\n[Events]\nFormat: Start, End, Text\nDialogue: 0:00:01.00,0:00:02.00,line\n";
                let document = Document::new(load_ass(one_line).document);
                workspace.update(cx, |workspace, cx| workspace.create_unsaved(document, cx));
            });
            let window = session
                .open_window(hikari_test_support::viewport(1280, 800), |window, cx| {
                    cx.new(|cx| ShellWindow::new(window, cx))
                })
                .await?;
            let run = |id: &'static str| -> gpui::Result<bool> {
                let ran = session
                    .update(|cx| CommandRegistry::dispatch_global(id, &Value::Null, None, cx));
                session.draw_window(window)?;
                Ok(ran.is_ok())
            };

            for command in PANEL_COMMANDS {
                session.update_window(window, |_, window, cx| {
                    let dock = dock(cx).expect("the window has a dock");
                    hide_panel(&dock, command.panel, window, cx);
                    window.blur(cx);
                })?;
                session.draw_window(window)?;
                let ran = run(command.id)?;
                let (known, shown, focused) = session.update_window(window, |_, window, cx| {
                    let dock = dock(cx).expect("the window has a dock");
                    (
                        registered(command.panel, cx),
                        panel_shown(command.panel, cx),
                        panel_has_focus(&dock, command.panel, window, cx),
                    )
                })?;
                assert_eq!(
                    (ran, shown, focused),
                    (known, known, known),
                    "{}: (ran, shown, focused)",
                    command.id
                );
            }

            assert!(run("GLOBAL_FIND_REPLACE")?);
            assert!(run("GLOBAL_FIND_REPLACE")?);
            assert!(
                !session.update(|cx| panel_shown(ids::SEARCH, cx)),
                "Find and replace closes the panel that has the keys"
            );

            let set_up_agent_shown = |ai_off: bool| {
                session.update(|cx| {
                    let settings = cx.global::<SettingsHandle>().0.clone();
                    settings.update(cx, |settings, cx| {
                        settings.set(AI_OFF, ai_off, cx).unwrap();
                    });
                    cx.global_mut::<CommandRegistry>().set_ai_enabled(!ai_off);
                    cx.global::<CommandRegistry>()
                        .availability(EDIT_SET_UP_AGENT, cx)
                        .is_enabled()
                })
            };
            assert!(set_up_agent_shown(true));
            assert!(!set_up_agent_shown(false));

            assert!(run("GLOBAL_SHOW_GRID")?);
            let (send, page) = std::sync::mpsc::channel();
            session.update_window(window, |_, window, cx| {
                let grid = dock(cx).and_then(|dock| {
                    let view = dock.read(cx).catalog().get(ids::GRID)?.any_view();
                    view.downcast::<GridPanelView>().ok()
                });
                grid.expect("the Grid panel").update(cx, |_, cx| {
                    crate::lifecycle::find_guide_page(Some(window), cx, move |_, id, _| {
                        send.send(id.to_owned()).unwrap();
                    });
                });
            })?;
            assert_eq!(
                page.try_recv().as_deref(),
                Ok("Grid"),
                "Help asked for by the Grid's own key handler opens the Grid page"
            );

            let float = session.update_window(window, |_, window, cx| {
                let dock = dock(cx).expect("the window has a dock");
                DockWorkspace::toggle_floating(&dock, ids::AUDIO, window, cx)
            })?;
            assert!(float.await.expect("Audio floats"));
            session.update(|cx| {
                let dock = dock(cx).expect("the window has a dock").read(cx);
                let floated = dock.floating_host().read(cx).floating_window(ids::AUDIO);
                floated.expect("a window").update(cx, |_, window, cx| {
                    window.dispatch_keystroke(Keystroke::parse("ctrl-h").unwrap(), cx);
                })
            })?;
            assert!(
                session.update(|cx| panel_shown(ids::SEARCH, cx)),
                "Replace pressed in a floated panel opens in the main window"
            );
            Ok(())
        })
        .expect("panel commands run in a headless window");
    }
}
