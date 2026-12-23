use gpui::{App, BorrowAppContext as _, Context, Entity, Window};
use hikari_dock::{DockWorkspace, FloatingWindowMenuAction};
use hikari_node_panel::NodeEffects;
use hikari_settings::WindowId;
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
    active_shell_window, command_window, log_notice, needs_met, request_panel_in,
};
use hikari_tools_ui::{
    FIND_NEXT_COMMAND_ID, FIND_PREVIOUS_COMMAND_ID, FindReplacePanelView, is_empty_command_args,
    run_find_replace_command,
};
use serde_json::{Value, json};

use super::timing_tools::show_history;
use crate::lifecycle::telemetry;

use super::{
    apply_preset, apply_saved_layout, current_preset, current_saved_layout, dismiss_layout_notice,
    dock, edge_slot, has_backup, hide_panel, ids, in_node_effects, in_shell_window, is_locked,
    panels, registered, reset_layout, reset_side_bars, restore_backup, saved_layout_rows,
    set_locked, set_node_effects, show_panel, update_side_bars, visual_edge,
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

    fn run(
        self,
        args: &Value,
        window: Option<&Window>,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        let shell = target(window, cx)?;
        let opened = match self.opens {
            Opens::Show => request_panel_in(shell, self.panel, PanelAction::Show, cx),
            Opens::ShowHistory => {
                in_shell_window(shell, cx, show_history);
                registered(self.panel, cx)
            }
            Opens::Toggle => request_panel_in(shell, self.panel, PanelAction::Toggle, cx),
            Opens::Find { .. } if !is_empty_command_args(args) => {
                return run_find_replace_command(args, cx);
            }
            Opens::Find { replace } => {
                in_shell_window(shell, cx, move |dock, window, cx| {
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

const PANEL_COMMANDS: [PanelCommand; 17] = [
    PanelCommand::new("GLOBAL_SHOW_EXPLORER", ids::EXPLORER, Opens::Toggle),
    PanelCommand::new("source_control.show", ids::SOURCE_CONTROL, Opens::Toggle),
    PanelCommand::new(
        "source_control.show_pull_requests",
        ids::PULL_REQUESTS,
        Opens::Toggle,
    ),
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
    PanelCommand::new("GLOBAL_SHOW_CHAPTERS", ids::CHAPTERS, Opens::Show),
    PanelCommand::new("GLOBAL_SHOW_MUX_QUEUE", ids::MUX_QUEUE, Opens::Show),
    PanelCommand::new("GLOBAL_SHOW_QC_NOTES", ids::QC_NOTES, Opens::Show),
    PanelCommand::new("GLOBAL_SHOW_AI_AGENT", ids::AGENT, Opens::Show),
    PanelCommand::new("GLOBAL_SHOW_AI_REVIEW", ids::REVIEW, Opens::Show).lane_handler_wins(),
    PanelCommand::new("audio.toggle", ids::AUDIO, Opens::Toggle).lane_handler_wins(),
];

fn find_view(dock: &Entity<DockWorkspace>, cx: &App) -> Option<Entity<FindReplacePanelView>> {
    let entry = dock.read(cx).catalog().get(ids::SEARCH)?;
    entry.any_view().downcast::<FindReplacePanelView>().ok()
}

/// The shell window a command acts on. Commands from a window with no dock are refused.
fn target(window: Option<&Window>, cx: &mut App) -> Result<WindowId, CommandError> {
    command_window(window, cx)
        .filter(|shell| dock(*shell, cx).is_some())
        .ok_or_else(|| CommandError::Execution("no window with panels".to_owned()))
}

fn run_in(
    window: Option<&Window>,
    cx: &mut App,
    f: impl FnOnce(&Entity<DockWorkspace>, &mut Window, &mut App) + 'static,
) -> Result<Value, CommandError> {
    let shell = target(window, cx)?;
    in_shell_window(shell, cx, f);
    ok()
}

fn find_again_availability(cx: &App) -> CommandAvailability {
    let busy = active_dock(cx)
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
    if is_locked(active_shell_window(cx), cx) {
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
    active_dock(cx).is_some_and(|dock| dock.read(cx).is_panel_shown(name, cx))
}

fn active_dock(cx: &App) -> Option<Entity<DockWorkspace>> {
    dock(active_shell_window(cx), cx)
}

fn menu_target(shell: WindowId, cx: &App) -> Option<String> {
    panels(shell, cx)?.menu_target.clone()
}

fn active_menu_target(cx: &App) -> Option<(String, Entity<DockWorkspace>)> {
    let shell = active_shell_window(cx);
    menu_target(shell, cx).zip(dock(shell, cx))
}

fn on_menu_target(
    window: Option<&Window>,
    cx: &mut App,
    f: impl FnOnce(&Entity<DockWorkspace>, &str, &mut Window, &mut App) + 'static,
) -> Result<Value, CommandError> {
    let shell = target(window, cx)?;
    if let Some(name) = menu_target(shell, cx) {
        in_shell_window(shell, cx, move |dock, window, cx| {
            f(dock, &name, window, cx)
        });
    }
    ok()
}

fn request_menu_target(
    window: Option<&Window>,
    action: PanelAction,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let shell = target(window, cx)?;
    if let Some(name) = menu_target(shell, cx) {
        request_panel_in(shell, &name, action, cx);
    }
    ok()
}

pub(super) fn register(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    cx.update_global::<CommandRegistry, _>(|reg, _| {
        for (id, preset) in LAYOUT_PRESET_COMMANDS {
            ensure(reg, id);
            reg.register_handler(id, move |_, window, cx| {
                run_in(window.as_deref(), cx, move |_, window, cx| {
                    apply_preset(preset, window, cx);
                    telemetry::with_analytics(cx, |a| a.layout_changed(preset));
                })
            });
            reg.set_availability(id, locked_reason);
            reg.set_checked(id, move |cx| {
                let window = active_shell_window(cx);
                current_saved_layout(window, cx).is_none()
                    && current_preset(window, cx).as_deref() == Some(preset)
            });
        }

        ensure(reg, VIEW_LAYOUT_APPLY_SAVED);
        reg.register_handler(VIEW_LAYOUT_APPLY_SAVED, |args, window, cx| {
            let Some(name) = args.get("name").and_then(Value::as_str) else {
                return ok();
            };
            let name = name.to_owned();
            run_in(window.as_deref(), cx, move |_, window, cx| {
                if apply_saved_layout(&name, window, cx) {
                    telemetry::with_analytics(cx, |a| a.layout_changed("saved"));
                }
            })
        });
        reg.set_availability(VIEW_LAYOUT_APPLY_SAVED, locked_reason);

        ensure(reg, VIEW_LAYOUT_DISMISS_NOTICE);
        reg.register_handler(VIEW_LAYOUT_DISMISS_NOTICE, |_, window, cx| {
            dismiss_layout_notice(target(window.as_deref(), cx)?, cx);
            ok()
        });

        ensure(reg, VIEW_LAYOUT_RESET);
        reg.register_handler(VIEW_LAYOUT_RESET, |_, window, cx| {
            run_in(window.as_deref(), cx, |_, window, cx| {
                reset_layout(window, cx)
            })
        });
        reg.set_availability(VIEW_LAYOUT_RESET, locked_reason);

        ensure(reg, VIEW_LAYOUT_RESTORE_PREVIOUS);
        reg.register_handler(VIEW_LAYOUT_RESTORE_PREVIOUS, |_, window, cx| {
            run_in(window.as_deref(), cx, |_, window, cx| {
                restore_backup(window, cx)
            })
        });
        reg.set_availability(VIEW_LAYOUT_RESTORE_PREVIOUS, |cx| {
            if !has_backup(cx) {
                CommandAvailability::Disabled(None)
            } else {
                locked_reason(cx)
            }
        });

        ensure(reg, VIEW_LAYOUT_SAVE_AS);
        reg.register_handler(VIEW_LAYOUT_SAVE_AS, |_, window, cx| {
            run_in(window.as_deref(), cx, |_, window, cx| {
                super::layout_dialogs::open_save_layout(window, cx);
            })
        });

        ensure(reg, VIEW_LAYOUT_MANAGE);
        reg.register_handler(VIEW_LAYOUT_MANAGE, |_, window, cx| {
            run_in(window.as_deref(), cx, |_, window, cx| {
                super::layout_dialogs::open_manage_layouts(window, cx);
            })
        });
        reg.set_availability(VIEW_LAYOUT_MANAGE, |cx| {
            if saved_layout_rows(active_shell_window(cx), cx).0.is_empty() {
                CommandAvailability::Disabled(None)
            } else {
                CommandAvailability::Enabled
            }
        });

        ensure(reg, TOGGLE_LOCK_LAYOUT);
        reg.register_handler(TOGGLE_LOCK_LAYOUT, |_, window, cx| {
            run_in(window.as_deref(), cx, |dock, window, cx| {
                let locked = dock.read(cx).is_locked(cx);
                set_locked(!locked, window, cx);
            })
        });
        reg.set_checked(TOGGLE_LOCK_LAYOUT, |cx| {
            is_locked(active_shell_window(cx), cx)
        });
        reg.set_availability(TOGGLE_LOCK_LAYOUT, |cx| {
            let floating = active_dock(cx)
                .is_some_and(|d| d.read(cx).floating_host().read(cx).floating_count() > 0);
            if floating && !is_locked(active_shell_window(cx), cx) {
                CommandAvailability::Disabled(Some("workspace-dock-floating-panels-to-lock"))
            } else {
                CommandAvailability::Enabled
            }
        });

        for (id, left) in [(TOGGLE_LEFT_SIDE_BAR, true), (TOGGLE_RIGHT_SIDE_BAR, false)] {
            ensure(reg, id);
            reg.register_handler(id, move |_, window, cx| {
                update_side_bars(
                    target(window.as_deref(), cx)?,
                    cx,
                    move |state, both_fit| {
                        let edge = visual_edge(state, left);
                        state.toggle(edge, both_fit);
                    },
                );
                ok()
            });
            reg.set_checked(id, move |cx| {
                active_dock(cx).is_some_and(|d| edge_slot(d.read(cx).sidebars(), left).open)
            });
        }
        ensure(reg, SWAP_SIDE_BARS);
        reg.register_handler(SWAP_SIDE_BARS, |_, window, cx| {
            update_side_bars(target(window.as_deref(), cx)?, cx, |state, _| state.swap());
            ok()
        });
        ensure(reg, VIEW_RESET_SIDE_BARS);
        reg.register_handler(VIEW_RESET_SIDE_BARS, |_, window, cx| {
            reset_side_bars(target(window.as_deref(), cx)?, cx);
            ok()
        });
        reg.set_availability(VIEW_RESET_SIDE_BARS, locked_reason);

        ensure(reg, EDIT_SET_UP_AGENT);
        reg.register_handler(EDIT_SET_UP_AGENT, |_, window, cx| {
            let shell = target(window.as_deref(), cx)?;
            request_panel_in(shell, ids::AGENT, PanelAction::Show, cx);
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
                let shell = target(window.as_deref(), cx)?;
                let on = !in_node_effects(shell, cx);
                in_shell_window(shell, cx, move |_, window, cx| {
                    set_node_effects(on, window, cx);
                });
                ok()
            });
            reg.set_checked(id, |cx| in_node_effects(active_shell_window(cx), cx));
            reg.set_availability(id, |cx| {
                if in_node_effects(active_shell_window(cx), cx) {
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
            let shell = target(window.as_deref(), cx)?;
            in_shell_window(shell, cx, |_, window, cx| {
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
            reg.register_handler(command.id, move |args, window, cx| {
                command.run(args, window.as_deref(), cx)
            });
            if command.opens == Opens::Toggle {
                reg.set_checked(command.id, move |cx| panel_shown(command.panel, cx));
            }
            reg.set_availability(command.id, move |cx| command.availability(cx));
        }

        for (id, find) in FIND_AGAIN_COMMANDS {
            ensure(reg, id);
            reg.register_handler(id, move |_, window, cx| {
                let view = dock(target(window.as_deref(), cx)?, cx)
                    .and_then(|dock| find_view(&dock, cx))
                    .ok_or_else(|| CommandError::Execution("the Find panel is not here".into()))?;
                view.update(cx, find);
                ok()
            });
            reg.set_availability(id, find_again_availability);
        }

        for panel in super::view_menu::panels() {
            register_panel_commands(reg, panel);
        }

        register_panel_menu(reg);
    });
}

type PanelAvailability = fn(&str, &App) -> CommandAvailability;

fn openable(panel: &str, cx: &App) -> CommandAvailability {
    if panel == ids::ORIGINAL && !in_translation_mode(cx) {
        CommandAvailability::Disabled(Some("main-window-only-in-translation-mode"))
    } else if registered(panel, cx) {
        locked_reason(cx)
    } else {
        CommandAvailability::Disabled(None)
    }
}

fn movable(panel: &str, cx: &App) -> CommandAvailability {
    if panel_shown(panel, cx) {
        locked_reason(cx)
    } else {
        CommandAvailability::Disabled(None)
    }
}

pub(super) fn register_panel_commands(reg: &mut CommandRegistry, panel: &str) {
    let commands: [(String, PanelAction, PanelAvailability); 3] = [
        (panel_show_command(panel), PanelAction::Show, openable),
        (panel_float_command(panel), PanelAction::Float, movable),
        (panel_close_command(panel), PanelAction::Close, movable),
    ];
    for (id, action, available) in commands {
        ensure(reg, &id);
        let name = panel.to_owned();
        reg.register_handler(&id, move |_, window, cx| {
            request_panel_in(target(window.as_deref(), cx)?, &name, action, cx);
            ok()
        });
        let name = panel.to_owned();
        reg.set_availability(&id, move |cx| {
            if name == ids::REVIEW && !ai_is_on(cx) {
                CommandAvailability::Hidden
            } else {
                available(&name, cx)
            }
        });
    }
}

fn register_panel_menu(reg: &mut CommandRegistry) {
    ensure(reg, PANEL_MENU_MOVE);
    reg.register_handler(PANEL_MENU_MOVE, |_, window, cx| {
        let shell = target(window.as_deref(), cx)?;
        if !is_locked(shell, cx) {
            let panel = menu_target(shell, cx);
            in_shell_window(shell, cx, move |_, window, cx| {
                super::layout_dialogs::open_move_panel(panel, window, cx);
            });
        }
        ok()
    });
    reg.set_availability(PANEL_MENU_MOVE, locked_reason);

    for (id, left) in [
        (PANEL_MENU_TO_LEFT_SIDE_BAR, true),
        (PANEL_MENU_TO_RIGHT_SIDE_BAR, false),
    ] {
        ensure(reg, id);
        reg.register_handler(id, move |_, window, cx| {
            on_menu_target(window.as_deref(), cx, move |dock, name, window, cx| {
                if dock.read(cx).floating_host().read(cx).is_floating(name) {
                    let _ = DockWorkspace::dock_back_panel(dock, name, window, cx);
                }
                dock.update(cx, |dock, cx| {
                    let edge = visual_edge(dock.sidebars(), left);
                    let _ = dock.move_panel_to_sidebar(name, edge, window, cx);
                    cx.emit(hikari_dock::DockWorkspaceEvent::SideBarsChanged);
                });
            })
        });
        reg.set_availability(id, locked_reason);
    }

    ensure(reg, PANEL_MENU_OUT_OF_SIDE_BAR);
    reg.register_handler(PANEL_MENU_OUT_OF_SIDE_BAR, |_, window, cx| {
        on_menu_target(window.as_deref(), cx, super::move_out_of_side_bar)
    });
    reg.set_availability(PANEL_MENU_OUT_OF_SIDE_BAR, locked_reason);

    for (id, step) in [
        (PANEL_MENU_SIDE_BAR_LEFT, -1isize),
        (PANEL_MENU_SIDE_BAR_RIGHT, 1),
    ] {
        ensure(reg, id);
        reg.register_handler(id, move |_, window, cx| {
            on_menu_target(window.as_deref(), cx, move |dock, name, _, cx| {
                dock.update(cx, |dock, cx| {
                    let rtl = dock.sidebars().rtl;
                    let step = if rtl { -step } else { step };
                    dock.sidebars_mut().step_panel(name, step);
                    cx.emit(hikari_dock::DockWorkspaceEvent::SideBarsChanged);
                    cx.notify();
                });
            })
        });
        reg.set_availability(id, move |cx| {
            let movable = active_menu_target(cx).is_some_and(|(name, dock)| {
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
        reg.register_handler(id, move |_, window, cx| {
            on_menu_target(window.as_deref(), cx, move |dock, name, window, cx| {
                dock.update(cx, |dock, cx| {
                    let step = if dock.is_rtl() { -step } else { step };
                    let _ = dock.move_tab(name, step, window, cx);
                });
            })
        });
        reg.set_availability(id, move |cx| {
            let movable = active_menu_target(cx).is_some_and(|(name, dock)| {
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
    reg.register_handler(PANEL_MENU_FLOAT, |_, window, cx| {
        request_menu_target(window.as_deref(), PanelAction::Float, cx)
    });
    reg.set_availability(PANEL_MENU_FLOAT, locked_reason);

    for (id, action) in [
        (FLOATING_WINDOW_DOCK, FloatingWindowMenuAction::Dock),
        (FLOATING_WINDOW_CLOSE, FloatingWindowMenuAction::Close),
    ] {
        ensure(reg, id);
        reg.register_handler(id, move |_, window, cx| {
            on_menu_target(window.as_deref(), cx, move |dock, name, window, cx| {
                let host = dock.read(cx).floating_host().read(cx);
                let closes_reference = action == FloatingWindowMenuAction::Close
                    && host
                        .floating_group_panels(name)
                        .iter()
                        .any(|panel| panel == ids::REFERENCE);
                if closes_reference {
                    crate::reference_wiring::close_reference(cx);
                }
                let _ = DockWorkspace::invoke_floating_window_menu(dock, name, action, window, cx);
            })
        });
    }

    ensure(reg, PANEL_MENU_CLOSE);
    reg.register_handler(PANEL_MENU_CLOSE, |_, window, cx| {
        request_menu_target(window.as_deref(), PanelAction::Close, cx)
    });
    reg.set_availability(PANEL_MENU_CLOSE, |cx| {
        let closable = active_menu_target(cx).is_some_and(|(name, dock)| {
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
    use gpui::Keystroke;
    use hikari_panel_grid::GridPanelView;

    use super::*;
    use crate::panels::tests::open_shell;

    #[test]
    fn panel_commands_open_and_focus_their_panel_or_fail() {
        hikari_test_support::run_headless_no_gpu(|session| async move {
            let window = open_shell(&session).await?;
            let run = |id: &'static str| -> gpui::Result<bool> {
                let ran = session
                    .update(|cx| CommandRegistry::dispatch_global(id, &Value::Null, None, cx));
                session.draw_window(window)?;
                Ok(ran.is_ok())
            };

            for command in PANEL_COMMANDS {
                session.update_window(window, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
                    hide_panel(&dock, command.panel, window, cx);
                    window.blur(cx);
                })?;
                session.draw_window(window)?;
                let ran = run(command.id)?;
                let (known, shown, focused) = session.update_window(window, |_, window, cx| {
                    let dock = dock(WindowId(0), cx).expect("the window has a dock");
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
                let grid = dock(WindowId(0), cx).and_then(|dock| {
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
                let dock = dock(WindowId(0), cx).expect("the window has a dock");
                DockWorkspace::toggle_floating(&dock, ids::AUDIO, window, cx)
            })?;
            assert!(float.await.expect("Audio floats"));
            session.update(|cx| {
                let dock = dock(WindowId(0), cx)
                    .expect("the window has a dock")
                    .read(cx);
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
