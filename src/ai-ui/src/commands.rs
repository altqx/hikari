use std::borrow::Cow;
use std::sync::Arc;

use hikari_shell::{
    CommandAvailability, CommandDescriptor, CommandRegistry, HotkeyWindow, hotkey_actions,
    is_ai_command,
};

pub const CMD_AI_ACTIONS: &str = "GLOBAL_AI_ACTIONS";
pub const CMD_REPEAT_AI_ACTION: &str = "GLOBAL_REPEAT_AI_ACTION";
pub const CMD_SHOW_AI_AGENT: &str = "GLOBAL_SHOW_AI_AGENT";
pub const CMD_NEW_AI_THREAD: &str = "GLOBAL_NEW_AI_THREAD";
pub const CMD_SHOW_AI_REVIEW: &str = "GLOBAL_SHOW_AI_REVIEW";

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

pub fn register_ai_commands(
    registry: &mut CommandRegistry,
    ai_on: Arc<dyn Fn() -> bool + Send + Sync>,
    has_last_inline: Arc<dyn Fn() -> bool + Send + Sync>,
) {
    registry.set_ai_enabled(ai_on());
    let entries: &[(&str, &str, bool)] = &[
        (CMD_AI_ACTIONS, "command-ai-actions", false),
        (CMD_REPEAT_AI_ACTION, "command-repeat-ai-action", true),
        (CMD_SHOW_AI_AGENT, "command-show-ai-agent", false),
        (CMD_NEW_AI_THREAD, "command-new-ai-thread", false),
    ];
    for &(id, label_ftl, needs_last) in entries {
        let on_probe = Arc::clone(&ai_on);
        let last_probe = Arc::clone(&has_last_inline);
        let mut desc = CommandDescriptor::custom(Cow::Borrowed(id), HotkeyWindow::Global);
        desc.label_ftl = Some(Cow::Borrowed(label_ftl));
        registry.register(desc);
        registry.set_availability(id, move |_| {
            if !on_probe() {
                CommandAvailability::Hidden
            } else if needs_last && !last_probe() {
                CommandAvailability::Disabled(None)
            } else {
                CommandAvailability::Enabled
            }
        });
    }
}
