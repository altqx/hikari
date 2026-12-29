use gpui::{App, SharedString};
use hikari_i18n::{FluentArgs, FluentValue, I18n, with_bundled};

use crate::seams_adapters::I18nHandle;

/// Calls `f` with the program language's texts, or the bundled English ones without an [`I18nHandle`].
pub fn with_i18n<R>(cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match cx.try_global::<I18nHandle>() {
        Some(handle) => f(handle.0.read(cx).runtime()),
        None => with_bundled(f),
    }
}

pub fn tr(cx: &App, id: &str) -> SharedString {
    with_i18n(cx, |i18n| i18n.get(id).into_owned().into())
}

pub fn tr_args<'a, V>(cx: &App, id: &str, args: &[(&'a str, V)]) -> String
where
    V: Clone + Into<FluentValue<'a>>,
{
    let mut fluent = FluentArgs::new();
    for (name, value) in args {
        fluent.set(*name, value.clone());
    }
    with_i18n(cx, |i18n| i18n.format(id, &fluent))
}
