use std::borrow::Cow;
use std::cell::RefCell;
use std::collections::{HashMap, VecDeque};
use std::fmt;
use std::rc::Rc;
use std::sync::Arc;

use gpui::{App, Global, Keystroke, SharedString, Window};
use serde_json::{Value, json};

use crate::adapters::{ViewTabId, run_view_command};
use crate::app_log::{LogNoticeRequest, post_notice};
use crate::keymap::{
    HotkeyWindow, Keymap, hotkey_actions, hotkey_window_of, is_ai_command, is_retired_hotkey,
};
use crate::seams_adapters::WorkspaceHandle;
use crate::shell_windows::shell_window_of;

const MAX_RECENT_COMMANDS: usize = 32;

pub type CommandId = Cow<'static, str>;

pub type CommandHandler =
    Arc<dyn Fn(&Value, Option<&mut Window>, &mut App) -> Result<Value, CommandError> + Send + Sync>;
pub type AvailabilityProbe = Arc<dyn Fn(&App) -> CommandAvailability + Send + Sync>;
pub type CheckedProbe = Arc<dyn Fn(&App) -> bool + Send + Sync>;
pub type MenuRowProbe = Arc<dyn Fn(&App) -> MenuRowExtras + Send + Sync>;
/// Asks something before a command runs. `true` keeps the command from running now.
pub type AskFirst = Arc<dyn Fn(&mut Window, &mut App) -> bool + Send + Sync>;
type ApiGuard = Arc<dyn Fn(&App) -> Result<(), String> + Send + Sync>;
pub type CommandObserver = Arc<dyn Fn(&str, &Value, &Result<Value, CommandError>) + Send + Sync>;

/// Who asked for the command that is running now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CommandCaller {
    /// A menu, key or button, or Hikari itself.
    #[default]
    User,
    /// A plugin, an AI agent or a script, through the Hikari API.
    Api,
}

impl Global for CommandCaller {}

impl CommandCaller {
    pub fn current(cx: &App) -> Self {
        cx.try_global::<Self>().copied().unwrap_or_default()
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct KeyDispatchContext {
    pub scope: HotkeyWindow,
    pub in_text_field: bool,
    pub allow_numpad_hotkeys: bool,
}

impl KeyDispatchContext {
    /// Builds a dispatch context reading `editor.allowNumpadHotkeys` from [`crate::ShellPreferences`].
    pub fn from_preferences(scope: HotkeyWindow, in_text_field: bool, cx: &App) -> Self {
        let allow_numpad_hotkeys = cx
            .try_global::<crate::ShellPreferences>()
            .is_some_and(|prefs| prefs.allow_numpad_hotkeys);
        Self {
            scope,
            in_text_field,
            allow_numpad_hotkeys,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum CommandAvailability {
    #[default]
    Enabled,
    Disabled(Option<&'static str>),
    Hidden,
}

impl CommandAvailability {
    pub const fn is_enabled(self) -> bool {
        matches!(self, Self::Enabled)
    }

    pub const fn is_visible(self) -> bool {
        !matches!(self, Self::Hidden)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CommandError {
    NotFound(String),
    NoHandler(String),
    Disabled {
        id: String,
        reason_ftl: Option<&'static str>,
    },
    Hidden(String),
    WindowRequired(String),
    InvalidArgs(String),
    /// Went wrong in a way only a developer or a caller of the API can use; nothing is shown.
    Execution(String),
    /// Couldn't do what the user asked. [`CommandRegistry::dispatch_global`] shows the notice, in
    /// the command's window unless it names one, so a handler doesn't post it too.
    Failed(LogNoticeRequest),
}

impl fmt::Display for CommandError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::NotFound(id) => write!(f, "unknown command `{id}`"),
            Self::NoHandler(id) => write!(f, "command `{id}` has no handler"),
            Self::Disabled { id, .. } => write!(f, "command `{id}` is disabled"),
            Self::Hidden(id) => write!(f, "command `{id}` is hidden"),
            Self::WindowRequired(id) => write!(f, "command `{id}` requires a window"),
            Self::InvalidArgs(msg) => write!(f, "invalid command arguments: {msg}"),
            Self::Execution(msg) => f.write_str(msg),
            Self::Failed(notice) => f.write_str(&notice.text),
        }
    }
}

impl std::error::Error for CommandError {}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandDescriptor {
    pub id: CommandId,
    pub legacy_id: Option<i32>,
    pub window: HotkeyWindow,
    pub label_ftl: Option<Cow<'static, str>>,
    pub tooltip_ftl: Option<Cow<'static, str>>,
    pub is_ai: bool,
    pub checkable: bool,
}

impl CommandDescriptor {
    pub fn builtin(id: &'static str, legacy_id: i32) -> Self {
        Self {
            id: Cow::Borrowed(id),
            legacy_id: Some(legacy_id),
            window: hotkey_window_of(legacy_id),
            label_ftl: None,
            tooltip_ftl: None,
            is_ai: is_ai_command(id),
            checkable: false,
        }
    }

    pub fn custom(id: impl Into<CommandId>, window: HotkeyWindow) -> Self {
        let id = id.into();
        let is_ai = is_ai_command(&id);
        Self {
            id,
            legacy_id: None,
            window,
            label_ftl: None,
            tooltip_ftl: None,
            is_ai,
            checkable: false,
        }
    }
}

struct RegisteredCommand {
    descriptor: CommandDescriptor,
    handler: Option<CommandHandler>,
    availability: Option<AvailabilityProbe>,
    checked: Option<CheckedProbe>,
    row: Option<MenuRowProbe>,
    api_guard: Option<ApiGuard>,
    ask_first: Option<AskFirst>,
}

/// What a command's menu row shows besides its label and shortcut, read while its menu is open.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MenuRowExtras {
    /// Under the label, such as why the command can't run now.
    pub under: Option<SharedString>,
    /// On the right, when the row has no shortcut.
    pub detail: Option<SharedString>,
    pub help: Option<SharedString>,
    /// Makes the row checkable while set.
    pub checked: Option<bool>,
}

impl RegisteredCommand {
    /// The current view tab's own handler, else the registered one.
    fn handler_now(&self, id: &str, cx: &App) -> Option<CommandHandler> {
        let Some((tab, _)) = view_command(id, cx) else {
            return self.asking_handler();
        };
        let id = id.to_owned();
        Some(Arc::new(move |args, window, cx| match window {
            Some(window) => run_view_command(tab, &id, args, window, cx),
            None => Err(CommandError::WindowRequired(id.clone())),
        }))
    }

    fn asking_handler(&self) -> Option<CommandHandler> {
        let handler = self.handler.clone()?;
        let Some(ask) = self.ask_first.clone() else {
            return Some(handler);
        };
        Some(Arc::new(move |args, mut window, cx| {
            let taken = window.as_deref_mut().is_some_and(|window| ask(window, cx));
            if taken {
                return Ok(json!({ "applied": false }));
            }
            handler(args, window, cx)
        }))
    }
}

fn view_command(id: &str, cx: &App) -> Option<(ViewTabId, bool)> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .view_command(id)
}

/// Central command registry with a headless dispatch hook for tests and automation.
#[derive(Default)]
pub struct CommandRegistry {
    commands: HashMap<String, RegisteredCommand>,
    order: Vec<String>,
    observers: Vec<CommandObserver>,
    recent: RefCell<VecDeque<String>>,
    ai_enabled: bool,
}

impl Global for CommandRegistry {}

impl CommandRegistry {
    pub fn new() -> Self {
        Self::default()
    }

    /// Registers all non-retired `qt-final` hotkey symbols as command descriptors.
    pub fn with_builtin_actions() -> Self {
        let mut reg = Self::new();
        for action in hotkey_actions() {
            if is_retired_hotkey(action.id) {
                continue;
            }
            reg.register(CommandDescriptor::builtin(action.symbol, action.id));
        }
        reg
    }

    pub fn set_ai_enabled(&mut self, enabled: bool) {
        self.ai_enabled = enabled;
    }

    pub fn ai_enabled(&self) -> bool {
        self.ai_enabled
    }

    pub fn len(&self) -> usize {
        self.commands.len()
    }

    pub fn is_empty(&self) -> bool {
        self.commands.is_empty()
    }

    pub fn register(&mut self, descriptor: CommandDescriptor) {
        let key = descriptor.id.as_ref().to_owned();
        if let Some(existing) = self.commands.get_mut(&key) {
            existing.descriptor = descriptor;
        } else {
            self.order.push(key.clone());
            self.commands.insert(
                key,
                RegisteredCommand {
                    descriptor,
                    handler: None,
                    availability: None,
                    checked: None,
                    row: None,
                    api_guard: None,
                    ask_first: None,
                },
            );
        }
    }

    pub fn register_handler(
        &mut self,
        id: &str,
        handler: impl Fn(&Value, Option<&mut Window>, &mut App) -> Result<Value, CommandError>
        + Send
        + Sync
        + 'static,
    ) {
        let handler: CommandHandler = Arc::new(handler);
        if let Some(entry) = self.commands.get_mut(id) {
            entry.handler = Some(handler);
        } else {
            let desc = CommandDescriptor::custom(id.to_owned(), HotkeyWindow::Global);
            self.order.push(id.to_owned());
            self.commands.insert(
                id.to_owned(),
                RegisteredCommand {
                    descriptor: desc,
                    handler: Some(handler),
                    availability: None,
                    checked: None,
                    row: None,
                    api_guard: None,
                    ask_first: None,
                },
            );
        }
    }

    pub fn unregister(&mut self, id: &str) {
        if self.commands.remove(id).is_some() {
            self.order.retain(|known| known != id);
        }
    }

    pub fn set_availability(
        &mut self,
        id: &str,
        probe: impl Fn(&App) -> CommandAvailability + Send + Sync + 'static,
    ) {
        if let Some(entry) = self.commands.get_mut(id) {
            entry.availability = Some(Arc::new(probe));
        }
    }

    pub fn set_checked(&mut self, id: &str, probe: impl Fn(&App) -> bool + Send + Sync + 'static) {
        if let Some(entry) = self.commands.get_mut(id) {
            entry.descriptor.checkable = true;
            entry.checked = Some(Arc::new(probe));
        }
    }

    pub fn set_menu_row(
        &mut self,
        id: &str,
        probe: impl Fn(&App) -> MenuRowExtras + Send + Sync + 'static,
    ) {
        if let Some(entry) = self.commands.get_mut(id) {
            entry.row = Some(Arc::new(probe));
        }
    }

    pub fn set_ask_first(
        &mut self,
        id: &str,
        ask: impl Fn(&mut Window, &mut App) -> bool + Send + Sync + 'static,
    ) {
        if let Some(entry) = self.commands.get_mut(id) {
            entry.ask_first = Some(Arc::new(ask));
        }
    }

    /// Refuses API callers of `id`, with a reason, whenever `guard` returns an error.
    pub fn set_api_guard(
        &mut self,
        id: &str,
        guard: impl Fn(&App) -> Result<(), String> + Send + Sync + 'static,
    ) {
        if let Some(entry) = self.commands.get_mut(id) {
            entry.api_guard = Some(Arc::new(guard));
        }
    }

    /// Whether an API caller may run `id` now. Dispatching checks this again.
    pub fn check_api(&self, id: &str, cx: &App) -> Result<(), CommandError> {
        let guard = self.commands.get(id).and_then(|c| c.api_guard.as_ref());
        guard.map_or(Ok(()), |guard| guard(cx).map_err(CommandError::Execution))
    }

    fn check_caller(&self, id: &str, cx: &App) -> Result<(), CommandError> {
        match CommandCaller::current(cx) {
            CommandCaller::User => Ok(()),
            CommandCaller::Api => self.check_api(id, cx),
        }
    }

    pub fn menu_row(&self, id: &str, cx: &App) -> MenuRowExtras {
        self.commands
            .get(id)
            .and_then(|entry| entry.row.as_ref())
            .map(|probe| probe(cx))
            .unwrap_or_default()
    }

    pub fn add_observer(
        &mut self,
        observer: impl Fn(&str, &Value, &Result<Value, CommandError>) + Send + Sync + 'static,
    ) {
        self.observers.push(Arc::new(observer));
    }

    pub fn descriptor(&self, id: &str) -> Option<&CommandDescriptor> {
        self.commands.get(id).map(|c| &c.descriptor)
    }

    pub fn has_handler(&self, id: &str) -> bool {
        self.commands.get(id).is_some_and(|c| c.handler.is_some())
    }

    pub fn command_ids(&self) -> &[String] {
        &self.order
    }

    pub fn availability(&self, id: &str, cx: &App) -> CommandAvailability {
        let Some(entry) = self.commands.get(id) else {
            return CommandAvailability::Hidden;
        };
        if entry.descriptor.is_ai && !self.ai_enabled {
            return CommandAvailability::Hidden;
        }
        if let Some((_, enabled)) = view_command(id, cx) {
            return if enabled {
                CommandAvailability::Enabled
            } else {
                CommandAvailability::Disabled(None)
            };
        }
        if let Some(probe) = &entry.availability {
            probe(cx)
        } else if entry.handler.is_some() {
            CommandAvailability::Enabled
        } else {
            CommandAvailability::Disabled(None)
        }
    }

    pub fn is_checkable(&self, id: &str) -> bool {
        self.commands
            .get(id)
            .is_some_and(|entry| entry.checked.is_some())
    }

    pub fn is_checked(&self, id: &str, cx: &App) -> bool {
        self.commands
            .get(id)
            .and_then(|entry| entry.checked.as_ref())
            .is_some_and(|probe| probe(cx))
    }

    pub fn recent_commands(&self) -> Vec<String> {
        self.recent.borrow().iter().cloned().collect()
    }

    /// Headless command dispatch hook agreed with F2 (`hikari-test-support` / `hikari-perf`).
    pub fn dispatch_headless(
        &self,
        id: &str,
        args: &Value,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        let Some(entry) = self.commands.get(id) else {
            let err = Err(CommandError::NotFound(id.to_owned()));
            self.notify_observers(id, args, &err);
            return err;
        };
        match self.availability(id, cx) {
            CommandAvailability::Enabled => {}
            CommandAvailability::Disabled(reason_ftl) => {
                let err = Err(CommandError::Disabled {
                    id: id.to_owned(),
                    reason_ftl,
                });
                self.notify_observers(id, args, &err);
                return err;
            }
            CommandAvailability::Hidden => {
                let err = Err(CommandError::Hidden(id.to_owned()));
                self.notify_observers(id, args, &err);
                return err;
            }
        }
        if let Err(refused) = self.check_caller(id, cx) {
            let err = Err(refused);
            self.notify_observers(id, args, &err);
            return err;
        }
        let Some(handler) = entry.handler_now(id, cx) else {
            let err = Err(CommandError::NoHandler(id.to_owned()));
            self.notify_observers(id, args, &err);
            return err;
        };

        let result = handler(args, window, cx);
        if result.is_ok() {
            self.record_recent(id);
        }
        self.notify_observers(id, args, &result);
        result
    }

    pub fn dispatch(
        &self,
        id: &str,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        self.dispatch_headless(id, &Value::Null, window, cx)
    }

    /// Dispatches through the global [`CommandRegistry`] without holding an immutable borrow on `cx`.
    pub fn dispatch_global(
        id: &str,
        args: &Value,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        let (handler, observers) = {
            let Some(reg) = cx.try_global::<Self>() else {
                return Err(CommandError::NotFound(id.to_owned()));
            };
            let Some(entry) = reg.commands.get(id) else {
                let err = Err(CommandError::NotFound(id.to_owned()));
                reg.notify_observers(id, args, &err);
                return err;
            };
            match reg.availability(id, cx) {
                CommandAvailability::Enabled => {}
                CommandAvailability::Disabled(reason_ftl) => {
                    let err = Err(CommandError::Disabled {
                        id: id.to_owned(),
                        reason_ftl,
                    });
                    reg.notify_observers(id, args, &err);
                    return err;
                }
                CommandAvailability::Hidden => {
                    let err = Err(CommandError::Hidden(id.to_owned()));
                    reg.notify_observers(id, args, &err);
                    return err;
                }
            }
            if let Err(refused) = reg.check_caller(id, cx) {
                let err = Err(refused);
                reg.notify_observers(id, args, &err);
                return err;
            }
            let Some(handler) = entry.handler_now(id, cx) else {
                let err = Err(CommandError::NoHandler(id.to_owned()));
                reg.notify_observers(id, args, &err);
                return err;
            };
            (handler, reg.observers.clone())
        };

        let shell = window
            .as_deref()
            .and_then(|window| shell_window_of(window.window_handle().window_id(), cx));
        let result = handler(args, window, cx);
        match &result {
            Err(err @ (CommandError::Execution(_) | CommandError::InvalidArgs(_))) => {
                eprintln!("{id}: {err}");
            }
            Err(CommandError::Failed(notice)) => {
                let mut notice = notice.clone();
                notice.window = notice.window.or(shell);
                post_notice(cx, notice);
            }
            _ => {}
        }
        if result.is_ok()
            && let Some(reg) = cx.try_global::<Self>()
        {
            reg.record_recent(id);
        }
        for obs in &observers {
            obs(id, args, &result);
        }
        result
    }

    /// Runs `id` for a Hikari API caller, which can't pass arguments; the handler sees
    /// [`CommandCaller::Api`].
    pub fn dispatch_for_api(
        id: &str,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Result<Value, CommandError> {
        let before = CommandCaller::current(cx);
        cx.set_global(CommandCaller::Api);
        let result = Self::dispatch_global(id, &Value::Null, window, cx);
        cx.set_global(before);
        result
    }

    pub fn dispatch_keystroke(
        &self,
        keymap: &Keymap,
        ks: &Keystroke,
        key_ctx: KeyDispatchContext,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Option<Result<Value, CommandError>> {
        let id = keymap.resolve_keystroke(
            key_ctx.scope,
            ks,
            key_ctx.in_text_field,
            key_ctx.allow_numpad_hotkeys,
        )?;
        Some(self.dispatch_headless(id, &Value::Null, window, cx))
    }

    /// Resolves `ks` through `keymap` and dispatches via the global [`CommandRegistry`].
    pub fn dispatch_keystroke_global(
        keymap: &Keymap,
        ks: &Keystroke,
        key_ctx: KeyDispatchContext,
        window: Option<&mut Window>,
        cx: &mut App,
    ) -> Option<Result<Value, CommandError>> {
        let id = keymap.resolve_keystroke(
            key_ctx.scope,
            ks,
            key_ctx.in_text_field,
            key_ctx.allow_numpad_hotkeys,
        )?;
        Some(Self::dispatch_global(id, &Value::Null, window, cx))
    }

    fn record_recent(&self, id: &str) {
        let mut recent = self.recent.borrow_mut();
        if let Some(pos) = recent.iter().position(|item| item == id) {
            recent.remove(pos);
        }
        recent.push_front(id.to_owned());
        while recent.len() > MAX_RECENT_COMMANDS {
            recent.pop_back();
        }
    }

    fn notify_observers(&self, id: &str, args: &Value, result: &Result<Value, CommandError>) {
        for obs in &observers_clone(&self.observers) {
            obs(id, args, result);
        }
    }
}

fn observers_clone(observers: &[CommandObserver]) -> Vec<CommandObserver> {
    observers.to_vec()
}

/// How the user ran a command; code that dispatches one by itself reports nothing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CommandVia {
    Key,
    Pointer,
}

type CommandUseHook = Rc<dyn Fn(&str, CommandVia, &mut App)>;

struct CommandUse(CommandUseHook);

impl Global for CommandUse {}

/// Makes `hook` hear of every command the user runs.
pub fn on_command_use(cx: &mut App, hook: impl Fn(&str, CommandVia, &mut App) + 'static) {
    cx.set_global(CommandUse(Rc::new(hook)));
}

/// Reports that the user ran `id`; call it only where a key or a click asked for the command.
pub fn note_command_use(id: &str, via: CommandVia, cx: &mut App) {
    if let Some(hook) = cx.try_global::<CommandUse>().map(|hook| Rc::clone(&hook.0)) {
        hook(id, via, cx);
    }
}
