use gpui::{App, Keystroke, Window};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{CommandRegistry, HotkeyWindow, I18nHandle, KeymapHandle};
use serde_json::Value;

use crate::catalogue_text::field_display_name;
use crate::controller::{WireProblem, port_type_title_id};
use crate::with_bundled_i18n;

fn with<R>(cx: &App, f: impl FnOnce(&hikari_i18n::I18n) -> R) -> R {
    match cx.try_global::<I18nHandle>() {
        Some(handle) => f(handle.0.read(cx).runtime()),
        None => with_bundled_i18n(f),
    }
}

/// The current locale's text for `id`.
pub fn tr(cx: &App, id: &str) -> String {
    with(cx, |i18n| i18n.get(id).into_owned())
}

/// What the Inspector and the cards call the node field `name`.
pub fn field_title(cx: &App, name: &str) -> String {
    with(cx, |i18n| field_display_name(name, Some(i18n)))
}

/// `id` formatted with `$arg1`, `$arg2`… in order.
pub fn tr_args(cx: &App, id: &str, args: &[&str]) -> String {
    let mut fluent = FluentArgs::new();
    for (i, a) in args.iter().enumerate() {
        fluent.set(format!("arg{}", i + 1), FluentValue::from(*a));
    }
    with(cx, |i18n| i18n.format(id, &fluent))
}

/// A plural `id` with `$count` and then `$arg1`, `$arg2`….
pub fn tr_count(cx: &App, id: &str, count: usize, args: &[&str]) -> String {
    let mut fluent = FluentArgs::new();
    fluent.set("count", FluentValue::from(count));
    for (i, a) in args.iter().enumerate() {
        fluent.set(format!("arg{}", i + 1), FluentValue::from(*a));
    }
    with(cx, |i18n| i18n.format(id, &fluent))
}

/// Translates a wire refusal into the current locale.
pub fn wire_problem_text(cx: &App, problem: WireProblem) -> String {
    match problem {
        WireProblem::NoGraph => tr(cx, "node-effects-there-is-no-graph-to"),
        WireProblem::Types { from, to } => tr_args(
            cx,
            "node-effects-a-can-t-connect-to",
            &[
                &tr(cx, port_type_title_id(from)),
                &tr(cx, port_type_title_id(to)),
            ],
        ),
        WireProblem::Loop => tr(cx, "node-effects-that-wire-would-make-a"),
        WireProblem::SameNode => tr(cx, "node-effects-a-node-can-t-take"),
        WireProblem::UnknownPort => tr(cx, "node-effects-that-port-doesn-t-exist"),
    }
}

/// A shortcut as Qt menus show it: `Ctrl+Shift+A`.
pub fn shortcut_text(cx: &App, action: &str, window: hikari_shell::HotkeyWindow) -> String {
    cx.try_global::<hikari_shell::KeymapHandle>()
        .and_then(|k| k.0.read(cx).display_shortcut_for(action, Some(window)))
        .unwrap_or_default()
}

/// `label (Ctrl+0)` when `action` has a key, else `label`.
pub fn with_key(cx: &App, label: &str, action: &str) -> String {
    let key = shortcut_text(cx, action, hikari_shell::HotkeyWindow::NodeGraph);
    if key.is_empty() {
        label.to_owned()
    } else {
        format!("{label} ({key})")
    }
}

/// Runs the application-wide hotkey bound to `ks`, as Qt's application shortcuts do outside text input.
pub fn global_command(ks: &Keystroke, typing: bool, cx: &App) -> Option<String> {
    let keymap = cx.try_global::<KeymapHandle>()?.0.read(cx);
    let command = keymap
        .keymap()
        .resolve_keystroke(HotkeyWindow::Global, ks, typing, true)?;
    let has_handler = cx
        .try_global::<CommandRegistry>()
        .is_some_and(|reg| reg.has_handler(command));
    has_handler.then(|| command.to_owned())
}

pub fn dispatch_global_key(
    ks: &Keystroke,
    typing: bool,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let Some(command) = global_command(ks, typing, cx) else {
        return false;
    };
    window.defer(cx, move |window, cx| {
        let _ = CommandRegistry::dispatch_global(&command, &Value::Null, Some(window), cx);
    });
    true
}
