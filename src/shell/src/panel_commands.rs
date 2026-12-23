use std::collections::HashMap;

use gpui::{AnyWindowHandle, App, Context, Entity, Global, Render, WeakEntity, Window};
use hikari_dock::workspace_for_window;
use hikari_settings::WindowId;
use serde_json::Value;

use crate::commands::{CommandAvailability, CommandError, CommandRegistry};
use crate::shell_windows::{active_shell_window, command_window, main_window_of, shell_window_of};

/// Commands that a dock panel carries out itself. [`register_panel_commands`] offers them to the
/// command palette, menus, plugins and the API, which run them in their window's own panel.
pub trait PanelCommands: Render {
    /// The panel's name in the dock, which builds it when a command comes before it was opened.
    const PANEL: &'static str;
    const COMMANDS: &'static [&'static str];

    /// Whether `window` has anything for these commands to act on. The panel may not exist yet.
    fn has_target(window: WindowId, cx: &App) -> bool;

    /// Whether `command` fits what is selected in the panel now.
    fn can_run(&self, _command: &str, _cx: &App) -> bool {
        true
    }

    /// Returns `false` when there was nothing to do.
    fn run_command(&mut self, command: &str, window: &mut Window, cx: &mut Context<Self>) -> bool;
}

struct PanelViews<P: 'static>(HashMap<WindowId, PanelView<P>>);

struct PanelView<P: 'static> {
    view: WeakEntity<P>,
    drawn_in: AnyWindowHandle,
}

impl<P: 'static> Global for PanelViews<P> {}

impl<P: 'static> Default for PanelViews<P> {
    fn default() -> Self {
        Self(HashMap::new())
    }
}

/// Connects `P`'s commands. Call once at start, after the command registry exists.
pub fn register_panel_commands<P: PanelCommands>(cx: &mut App) {
    let registry = cx.default_global::<CommandRegistry>();
    for &command in P::COMMANDS {
        registry.register_handler(command, move |_, window, cx| run::<P>(command, window, cx));
        registry.set_availability(command, move |cx| availability::<P>(command, cx));
    }
}

/// Makes this view the one that carries out its shell window's commands. Call it when the view is
/// built and when it draws, because a panel can move to a floating window.
pub fn offer_panel_commands<P: PanelCommands>(window: &Window, cx: &mut Context<P>) {
    let drawn_in = window.window_handle();
    let Some(shell) = shell_window_of(drawn_in.window_id(), cx) else {
        return;
    };
    let view = cx.weak_entity();
    let known = cx
        .try_global::<PanelViews<P>>()
        .and_then(|views| views.0.get(&shell))
        .is_some_and(|known| known.view == view && known.drawn_in == drawn_in);
    if !known {
        cx.default_global::<PanelViews<P>>()
            .0
            .insert(shell, PanelView { view, drawn_in });
    }
}

fn view_in<P: PanelCommands>(window: WindowId, cx: &App) -> Option<(Entity<P>, AnyWindowHandle)> {
    let known = cx.try_global::<PanelViews<P>>()?.0.get(&window)?;
    Some((known.view.upgrade()?, known.drawn_in))
}

fn availability<P: PanelCommands>(command: &str, cx: &App) -> CommandAvailability {
    let window = active_shell_window(cx);
    let runs = P::has_target(window, cx)
        && view_in::<P>(window, cx).is_none_or(|(view, _)| view.read(cx).can_run(command, cx));
    if runs {
        CommandAvailability::Enabled
    } else {
        CommandAvailability::Disabled(None)
    }
}

fn run<P: PanelCommands>(
    command: &'static str,
    mut window: Option<&mut Window>,
    cx: &mut App,
) -> Result<Value, CommandError> {
    let no_window = || CommandError::WindowRequired(command.to_owned());
    let shell = command_window(window.as_deref(), cx).ok_or_else(no_window)?;
    if !P::has_target(shell, cx) {
        return Err(nothing_to_do(command));
    }
    if view_in::<P>(shell, cx).is_none() {
        build::<P>(shell, window.as_deref_mut(), cx).ok_or_else(no_window)?;
    }
    let (view, drawn_in) = view_in::<P>(shell, cx).ok_or_else(no_window)?;
    let act = move |window: &mut Window, cx: &mut App| {
        view.update(cx, |view, cx| {
            view.can_run(command, cx) && view.run_command(command, window, cx)
        })
    };
    match in_window(drawn_in, window, cx, act.clone()) {
        Some(true) => Ok(Value::Null),
        Some(false) => Err(nothing_to_do(command)),
        None => {
            cx.defer(move |cx| {
                let _ = drawn_in.update(cx, |_, window, cx| act(window, cx));
            });
            Ok(Value::Null)
        }
    }
}

fn nothing_to_do(command: &str) -> CommandError {
    CommandError::Disabled {
        id: command.to_owned(),
        reason_ftl: None,
    }
}

fn build<P: PanelCommands>(
    shell: WindowId,
    window: Option<&mut Window>,
    cx: &mut App,
) -> Option<()> {
    let dock = workspace_for_window(main_window_of(shell, cx)?, cx)?;
    let main = dock.read(cx).main_window();
    in_window(main, window, cx, |window, cx| {
        dock.update(cx, |dock, cx| dock.ensure_entry(P::PANEL, window, cx))
    })?
    .ok()
    .map(drop)
}

/// gpui can't update a window through its handle while that window is already being updated.
fn in_window<R>(
    target: AnyWindowHandle,
    current: Option<&mut Window>,
    cx: &mut App,
    f: impl FnOnce(&mut Window, &mut App) -> R,
) -> Option<R> {
    match current {
        Some(window) if window.window_handle() == target => Some(f(window, cx)),
        _ => target.update(cx, |_, window, cx| f(window, cx)).ok(),
    }
}

#[cfg(test)]
mod tests {
    use gpui::{
        AppContext as _, EventEmitter, FocusHandle, Focusable, IntoElement, TestAppContext, div,
    };
    use hikari_dock::{
        BasePanel, DockAreaState, DockPanelEntry, DockPanelMeta, DockWorkspace,
        FloatingWindowConfig, Panel, PanelCatalog, PanelEvent, SideBarFrameState,
        WorkspaceEnvelope,
    };

    use super::*;
    use crate::shell_windows::register_shell_window;

    const RUN: &str = "TEST_PANEL_RUN";

    struct HasTarget(bool);

    impl Global for HasTarget {}

    struct Counter {
        focus: FocusHandle,
        runs: usize,
    }

    impl EventEmitter<PanelEvent> for Counter {}

    impl Focusable for Counter {
        fn focus_handle(&self, _cx: &App) -> FocusHandle {
            self.focus.clone()
        }
    }

    impl BasePanel for Counter {
        fn panel_name(&self) -> &'static str {
            Self::PANEL
        }
    }

    impl Panel for Counter {
        fn title(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            Self::PANEL
        }
    }

    impl Render for Counter {
        fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    impl PanelCommands for Counter {
        const PANEL: &'static str = "Counter";
        const COMMANDS: &'static [&'static str] = &[RUN];

        fn has_target(_window: WindowId, cx: &App) -> bool {
            cx.global::<HasTarget>().0
        }

        fn run_command(
            &mut self,
            _command: &str,
            _window: &mut Window,
            _cx: &mut Context<Self>,
        ) -> bool {
            self.runs += 1;
            true
        }
    }

    #[gpui::test]
    fn a_command_runs_in_a_panel_that_was_never_opened(cx: &mut TestAppContext) {
        let (dock, cx) = cx.add_window_view(|window, cx| {
            gpui_component::init(cx);
            cx.set_global(HasTarget(false));
            register_panel_commands::<Counter>(cx);
            register_shell_window(window, cx);
            let mut dock = DockWorkspace::new(
                "test-dock",
                PanelCatalog::new(),
                1,
                |area, _, cx| WorkspaceEnvelope::new("Editing", area.read(cx).dump(cx)),
                WorkspaceEnvelope::new("Translation", DockAreaState::default()),
                SideBarFrameState::with_defaults(&[], &[], 1200.0),
                FloatingWindowConfig::default(),
                window,
                cx,
            );
            dock.set_panel_builder(
                std::rc::Rc::new(|_, window, cx| {
                    let view = cx.new(|cx| {
                        offer_panel_commands(window, cx);
                        Counter {
                            focus: cx.focus_handle(),
                            runs: 0,
                        }
                    });
                    let meta = DockPanelMeta::new(Counter::PANEL, Counter::PANEL);
                    Some(DockPanelEntry::new(meta, view))
                }),
                [],
            );
            dock
        });
        let from_api = |cx: &mut App| CommandRegistry::dispatch_global(RUN, &Value::Null, None, cx);

        cx.cx.update(|cx| assert!(from_api(cx).is_err()));
        dock.read_with(cx, |dock, _| {
            assert!(dock.catalog().get(Counter::PANEL).is_none());
        });

        cx.cx.update(|cx| {
            cx.set_global(HasTarget(true));
            assert_eq!(from_api(cx), Ok(Value::Null));
        });
        cx.update(|window, cx| {
            let from_menu = CommandRegistry::dispatch_global(RUN, &Value::Null, Some(window), cx);
            assert_eq!(from_menu, Ok(Value::Null));
            let (view, _) = view_in::<Counter>(WindowId(0), cx).expect("built by the first run");
            assert_eq!(view.read(cx).runs, 2);
            assert!(!dock.read(cx).is_panel_shown(Counter::PANEL, cx));
        });
    }
}
