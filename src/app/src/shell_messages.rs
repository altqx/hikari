use std::collections::HashMap;

use gpui::{App, AppContext as _, Entity, Global, Window};
use hikari_settings::WindowId;
use hikari_shell::{
    I18nHandle, MessageBoxOutcome, MessageBoxSpec, MessageBoxView, MessageHost, shell_window_of,
};

#[derive(Default)]
struct ShellMessages(HashMap<WindowId, Entity<MessageHost>>);

impl Global for ShellMessages {}

/// The layer that opens the questions of a shell window; the window's root holds it.
pub(crate) fn message_layer(window: &Window, cx: &mut App) -> Option<Entity<MessageBoxView>> {
    let shell = shell_window_of(window.window_handle().window_id(), cx)?;
    let hosts = &cx.default_global::<ShellMessages>().0;
    if let Some(host) = hosts.get(&shell).cloned() {
        return Some(host.read(cx).box_view().clone());
    }
    let i18n = cx.try_global::<I18nHandle>()?.0.clone();
    let host = cx.new(|cx| MessageHost::new(i18n, cx));
    let layer = host.read(cx).box_view().clone();
    let hosts = &mut cx.default_global::<ShellMessages>().0;
    hosts.insert(shell, host);
    Some(layer)
}

/// Asks over `window`, after the questions already waiting there.
pub(crate) fn ask(
    window: WindowId,
    spec: MessageBoxSpec,
    answered: impl FnOnce(MessageBoxOutcome, &mut App) + 'static,
    cx: &mut App,
) {
    let Some(host) = cx.default_global::<ShellMessages>().0.get(&window).cloned() else {
        return;
    };
    host.update(cx, |host, cx| {
        host.ask(
            spec,
            Some(Box::new(|outcome, _, cx| {
                cx.defer(move |cx| answered(outcome, cx));
            })),
            cx,
        );
    });
}
