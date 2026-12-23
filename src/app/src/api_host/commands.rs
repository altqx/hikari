use std::sync::{Arc, Mutex, PoisonError};

use futures::StreamExt as _;
use futures::channel::mpsc;
use gpui::{App, AsyncApp, Window};
use hikari_api::{CommandHost, CommandState, EventBus};
use hikari_hotkeys::{hotkey_id_of, hotkey_window_of};
use hikari_shell::{
    CommandAvailability, CommandError, CommandRegistry, KeymapHandle, PanelHost as ShellPanelHost,
};
use serde_json::Value;

use super::ports::AppCell;
use super::{AfterCallQueue, AppApi, observe_changes};

/// Commands that ran and that subscribers haven't been told about yet.
#[derive(Clone, Default)]
pub(super) struct RanCommands(Arc<Mutex<Vec<String>>>);

impl RanCommands {
    fn push(&self, command: &str) {
        self.0
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push(command.to_owned());
    }

    fn take(&self) -> Vec<String> {
        std::mem::take(&mut *self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}

/// Announces the changes the commands made, then that they ran, as qt-final orders them.
fn announce_ran(cx: &mut App) {
    let Some(state) = cx.try_global::<AppApi>() else {
        return;
    };
    let mut events = state.events.clone();
    let ran = state.ran.take();
    if ran.is_empty() {
        return;
    }
    observe_changes(cx);
    for command in ran {
        events.command_ran(&command, true);
    }
}

pub(super) fn watch_commands(cx: &mut App) {
    if !cx.has_global::<CommandRegistry>() {
        return;
    }
    let ran = cx.global::<AppApi>().ran.clone();
    let (wake, mut woken) = mpsc::unbounded::<()>();
    cx.global_mut::<CommandRegistry>()
        .add_observer(move |id, _, result| {
            if result.is_ok() && hotkey_id_of(id).is_some() {
                ran.push(id);
                let _ = wake.unbounded_send(());
            }
        });
    cx.spawn(async move |cx: &mut AsyncApp| {
        while woken.next().await.is_some() {
            cx.update(announce_ran);
        }
    })
    .detach();
}

/// Runs `id` in the main window, waiting for the window when it is being updated.
pub(super) fn dispatch_in_main_window(id: &'static str, args: Value, cx: &mut App) {
    in_main_window(cx, move |window, cx| {
        let _ = CommandRegistry::dispatch_global(id, &args, window, cx);
    });
}

fn in_main_window(cx: &mut App, run: impl Fn(Option<&mut Window>, &mut App) + 'static) {
    let Some(window) = cx
        .try_global::<ShellPanelHost>()
        .map(ShellPanelHost::window)
    else {
        run(None, cx);
        return;
    };
    let run = move |window: &mut Window, cx: &mut App| {
        run(Some(window), cx);
        announce_ran(cx);
    };
    let run = std::rc::Rc::new(run);
    let now = std::rc::Rc::clone(&run);
    if window
        .update(cx, move |_, window, cx| now(window, cx))
        .is_err()
    {
        cx.defer(move |cx| {
            let _ = window.update(cx, |_, window, cx| run(window, cx));
        });
    }
}

pub(super) struct CommandsPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) after: AfterCallQueue,
    pub(super) events: EventBus,
}

impl CommandsPort<'_, '_> {
    fn availability(&self, command: &str) -> CommandAvailability {
        self.cx.read(|cx| {
            cx.try_global::<CommandRegistry>()
                .filter(|registry| registry.has_handler(command))
                .map_or(CommandAvailability::Hidden, |registry| {
                    registry.availability(command, cx)
                })
        })
    }
}

impl CommandHost for CommandsPort<'_, '_> {
    fn state(&self, command: &str) -> Option<CommandState> {
        let window = hotkey_window_of(hotkey_id_of(command)?);
        let keys = self.cx.read(|cx| {
            cx.try_global::<KeymapHandle>()
                .and_then(|keymap| {
                    keymap
                        .0
                        .read(cx)
                        .accel_of(command, window)
                        .map(str::to_owned)
                })
                .filter(|accel| !accel.is_empty())
        });
        let refused = self.cx.read(|cx| {
            let registry = cx.try_global::<CommandRegistry>()?;
            match registry.check_api(command, cx).err()? {
                CommandError::Execution(why) => Some(why),
                other => Some(other.to_string()),
            }
        });
        let available = matches!(self.availability(command), CommandAvailability::Enabled);
        Some(CommandState {
            enabled: available && refused.is_none(),
            disabled_reason: refused.unwrap_or_default(),
            keys: keys.into_iter().collect(),
        })
    }

    fn run(&mut self, command: &str) -> bool {
        let Some(symbol) = hotkey_id_of(command).and_then(hikari_hotkeys::hotkey_symbol) else {
            return false;
        };
        match self.availability(command) {
            CommandAvailability::Enabled => {
                self.after.borrow_mut().push(Box::new(move |cx| {
                    in_main_window(cx, move |window, cx| {
                        let _ = CommandRegistry::dispatch_for_api(symbol, window, cx);
                    });
                }));
                true
            }
            CommandAvailability::Disabled(_) => false,
            CommandAvailability::Hidden => {
                let mut events = self.events.clone();
                self.after
                    .borrow_mut()
                    .push(Box::new(move |_| events.command_ran(symbol, false)));
                false
            }
        }
    }
}
