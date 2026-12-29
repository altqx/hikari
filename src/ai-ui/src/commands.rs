use std::sync::Arc;

use gpui::App;
use hikari_ai::agent_controller::AgentController;
use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandError, CommandRegistry, EDITOR_AI_MENU,
    GRID_AI_MENU, HotkeyWindow, WorkspaceHandle, ask_question, hotkey_actions, is_ai_command,
    show_panel,
};
use serde_json::{Value, json};

use crate::inline_menu::{CMD_INLINE_ACTION, run_row};
use crate::inline_ui::InlineAiLayer;
use crate::review::{AiReviewHub, PANEL_REVIEW};
use crate::review_panel::files_not_kept_message;

pub const CMD_AI_ACTIONS: &str = "GLOBAL_AI_ACTIONS";
pub const CMD_REPEAT_AI_ACTION: &str = "GLOBAL_REPEAT_AI_ACTION";
pub const CMD_SHOW_AI_AGENT: &str = "GLOBAL_SHOW_AI_AGENT";
pub const CMD_NEW_AI_THREAD: &str = "GLOBAL_NEW_AI_THREAD";
pub const CMD_SHOW_AI_REVIEW: &str = "GLOBAL_SHOW_AI_REVIEW";
pub const CMD_KEEP_AI_CHANGE: &str = "GLOBAL_KEEP_AI_CHANGE";
pub const CMD_UNDO_AI_CHANGE: &str = "GLOBAL_UNDO_AI_CHANGE";
pub const CMD_NEXT_AI_CHANGE: &str = "GLOBAL_NEXT_AI_CHANGE";
pub const CMD_PREVIOUS_AI_CHANGE: &str = "GLOBAL_PREVIOUS_AI_CHANGE";
pub const CMD_KEEP_ALL_AI_CHANGES: &str = "GLOBAL_KEEP_ALL_AI_CHANGES";
pub const CMD_UNDO_ALL_AI_CHANGES: &str = "GLOBAL_UNDO_ALL_AI_CHANGES";

const PANEL_AGENT: &str = crate::agent_panel::PANEL_AGENT;

pub fn has_ai_token(symbol: &str) -> bool {
    symbol.split('_').any(|part| part == "AI")
}

pub fn all_ai_hotkey_symbols() -> Vec<&'static str> {
    hotkey_actions()
        .iter()
        .filter(|action| is_ai_command(action.symbol))
        .map(|action| action.symbol)
        .collect()
}

fn show_ai_panel(panel: &str, cx: &mut App) -> Value {
    show_panel(panel, cx);
    json!({ "panel": panel })
}

type Probe = Arc<dyn Fn() -> bool + Send + Sync>;

fn ensure(registry: &mut CommandRegistry, id: &'static str) {
    if registry.descriptor(id).is_none() {
        registry.register(CommandDescriptor::custom(id, HotkeyWindow::Global));
    }
}

pub(crate) fn selected_lines(cx: &App) -> usize {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|w| {
            w.0.read(cx)
                .active_session(cx)
                .map(|s| s.selection().selected.len())
        })
        .unwrap_or(1)
        .max(1)
}

fn with_hub(cx: &mut App, f: impl FnOnce(&mut AiReviewHub, &mut gpui::Context<AiReviewHub>)) {
    if let Some(hub) = AiReviewHub::global(cx) {
        hub.update(cx, f);
    }
}

fn review_available(cx: &App, needs: impl Fn(&AiReviewHub, &App) -> bool) -> CommandAvailability {
    let Some(hub) = AiReviewHub::global(cx) else {
        return CommandAvailability::Hidden;
    };
    let hub = hub.read(cx);
    if !hub.on() {
        CommandAvailability::Hidden
    } else if needs(hub, cx) {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

/// Registers the AI commands' handlers and availability. Their descriptors are the built-in
/// hotkey actions; AI off hides every one of them.
pub fn register_ai_commands(
    registry: &mut CommandRegistry,
    ai_on: Probe,
    has_last_inline: Probe,
    agent: AgentController,
) {
    registry.set_ai_enabled(ai_on());
    for id in [
        CMD_AI_ACTIONS,
        CMD_REPEAT_AI_ACTION,
        CMD_SHOW_AI_AGENT,
        CMD_NEW_AI_THREAD,
        CMD_SHOW_AI_REVIEW,
        CMD_KEEP_AI_CHANGE,
        CMD_UNDO_AI_CHANGE,
        CMD_NEXT_AI_CHANGE,
        CMD_PREVIOUS_AI_CHANGE,
        CMD_KEEP_ALL_AI_CHANGES,
        CMD_UNDO_ALL_AI_CHANGES,
    ] {
        ensure(registry, id);
    }

    let on = Arc::clone(&ai_on);
    registry.set_availability(CMD_AI_ACTIONS, move |_| on_or_hidden(on()));
    let on = Arc::clone(&ai_on);
    registry.set_availability(CMD_SHOW_AI_AGENT, move |_| on_or_hidden(on()));
    let on = Arc::clone(&ai_on);
    registry.set_availability(CMD_NEW_AI_THREAD, move |_| on_or_hidden(on()));
    let on = Arc::clone(&ai_on);
    registry.set_availability(CMD_SHOW_AI_REVIEW, move |_| on_or_hidden(on()));
    let on = Arc::clone(&ai_on);
    let last = Arc::clone(&has_last_inline);
    registry.set_availability(CMD_REPEAT_AI_ACTION, move |_| {
        if !on() {
            CommandAvailability::Hidden
        } else if last() {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    });
    registry.set_availability(CMD_KEEP_AI_CHANGE, |cx| {
        review_available(cx, |h, cx| h.current(cx).is_some())
    });
    registry.set_availability(CMD_UNDO_AI_CHANGE, |cx| {
        review_available(cx, |h, cx| h.current(cx).is_some())
    });
    for id in [
        CMD_NEXT_AI_CHANGE,
        CMD_PREVIOUS_AI_CHANGE,
        CMD_KEEP_ALL_AI_CHANGES,
        CMD_UNDO_ALL_AI_CHANGES,
    ] {
        registry.set_availability(id, |cx| review_available(cx, |h, cx| h.waiting(cx) > 0));
    }

    registry.register_handler(CMD_AI_ACTIONS, |_, window, cx| {
        let Some(window) = window else {
            return Err(CommandError::NoHandler(CMD_AI_ACTIONS.to_owned()));
        };
        window.defer(cx, |window, cx| {
            let mut open =
                |menu| CommandRegistry::dispatch_global(menu, &Value::Null, Some(&mut *window), cx);
            if !matches!(open(EDITOR_AI_MENU), Ok(Value::Bool(true))) {
                let _ = open(GRID_AI_MENU);
            }
        });
        Ok(Value::Null)
    });
    registry.register(CommandDescriptor::custom(
        CMD_INLINE_ACTION,
        HotkeyWindow::Global,
    ));
    registry.register_handler(CMD_INLINE_ACTION, |args, window, cx| {
        run_row(args, window.as_deref(), cx)
    });
    registry.register_handler(CMD_REPEAT_AI_ACTION, |_, window, cx| {
        if let Some(layer) = InlineAiLayer::global(cx) {
            layer.update(cx, |l, cx| l.repeat(window.as_deref(), false, None, cx));
        }
        Ok(Value::Null)
    });
    registry.register_handler(CMD_SHOW_AI_AGENT, |_, _, cx| {
        Ok(show_ai_panel(PANEL_AGENT, cx))
    });
    registry.register_handler(CMD_NEW_AI_THREAD, move |_, _, cx| {
        agent.new_thread();
        Ok(show_ai_panel(PANEL_AGENT, cx))
    });
    registry.register_handler(CMD_SHOW_AI_REVIEW, |args, _, cx| {
        if let Some(change) = args.get("change").and_then(Value::as_u64) {
            let item = args.get("item").and_then(Value::as_u64).map(|i| i as usize);
            with_hub(cx, |h, cx| h.show(change, item, cx));
        }
        Ok(show_ai_panel(PANEL_REVIEW, cx))
    });
    registry.register_handler(CMD_KEEP_AI_CHANGE, |_, _, cx| {
        with_hub(cx, |h, cx| h.keep_line(cx));
        Ok(Value::Null)
    });
    registry.register_handler(CMD_UNDO_AI_CHANGE, |_, _, cx| {
        let edited = AiReviewHub::global(cx).map_or(0, |h| h.read(cx).line_edited_since(cx));
        if edited > 0 {
            with_hub(cx, |h, cx| h.ask_line_confirm(cx));
            return Ok(show_ai_panel("Editor", cx));
        }
        with_hub(cx, |h, cx| {
            h.undo_line(false, cx);
        });
        Ok(Value::Null)
    });
    registry.register_handler(CMD_NEXT_AI_CHANGE, |_, _, cx| {
        with_hub(cx, |h, cx| {
            h.step(1, cx);
        });
        Ok(Value::Null)
    });
    registry.register_handler(CMD_PREVIOUS_AI_CHANGE, |_, _, cx| {
        with_hub(cx, |h, cx| {
            h.step(-1, cx);
        });
        Ok(Value::Null)
    });
    registry.register_handler(CMD_KEEP_ALL_AI_CHANGES, |_, _, cx| {
        let kept = AiReviewHub::global(cx)
            .is_none_or(|hub| hub.update(cx, |h, cx| h.keep(None, None, cx)));
        if !kept {
            ask_question(None, files_not_kept_message(cx), cx, |_, _| {});
        }
        Ok(Value::Null)
    });
    registry.register_handler(CMD_UNDO_ALL_AI_CHANGES, |_, _, cx| {
        let edited = AiReviewHub::global(cx).map_or(0, |h| h.read(cx).edited_since(None, None, cx));
        if edited > 0 {
            with_hub(cx, |h, cx| h.ask_all_confirm(edited, cx));
            return Ok(show_ai_panel(PANEL_REVIEW, cx));
        }
        with_hub(cx, |h, cx| {
            h.undo(None, None, false, cx);
        });
        Ok(Value::Null)
    });
}

fn on_or_hidden(on: bool) -> CommandAvailability {
    if on {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Hidden
    }
}
