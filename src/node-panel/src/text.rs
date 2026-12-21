use gpui::{App, Keystroke, Window};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::{CommandRegistry, HotkeyWindow, I18nHandle, KeymapHandle};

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
pub fn dispatch_global_key(ks: &Keystroke, window: &mut Window, cx: &mut App) -> bool {
    let Some(action) = cx.try_global::<KeymapHandle>().and_then(|k| {
        k.0.read(cx)
            .keymap()
            .resolve_keystroke(HotkeyWindow::Global, ks, false, true)
            .map(str::to_owned)
    }) else {
        return false;
    };
    if !cx
        .try_global::<CommandRegistry>()
        .is_some_and(|reg| reg.has_handler(&action))
    {
        return false;
    }
    let _ = CommandRegistry::dispatch_global(&action, &serde_json::Value::Null, Some(window), cx);
    true
}
