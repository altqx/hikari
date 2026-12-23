use gpui::{App, SharedString};
use hikari_i18n::{FluentArgs, FluentValue};
use hikari_shell::I18nHandle;

pub(crate) fn tr(cx: &App, id: &str) -> SharedString {
    cx.try_global::<I18nHandle>()
        .map_or_else(
            || id.to_owned(),
            |i18n| i18n.0.read(cx).get(id).into_owned(),
        )
        .into()
}

pub(crate) fn tr_args<'a>(
    cx: &App,
    id: &str,
    values: impl IntoIterator<Item = (&'static str, FluentValue<'a>)>,
) -> SharedString {
    let mut args = FluentArgs::new();
    for (name, value) in values {
        args.set(name, value);
    }
    cx.try_global::<I18nHandle>()
        .map_or_else(
            || id.to_owned(),
            |i18n| i18n.0.read(cx).runtime().format(id, &args),
        )
        .into()
}

pub(crate) fn tr_name(cx: &App, id: &str, name: &str) -> SharedString {
    tr_args(cx, id, [("name", name.into())])
}

/// The names one per line, cut after a few with how many more there are.
pub(crate) fn name_list<'a>(cx: &App, names: impl ExactSizeIterator<Item = &'a str>) -> String {
    const MOST: usize = 8;
    let total = names.len();
    let shown = if total > MOST { MOST - 1 } else { total };
    let mut lines: Vec<String> = names.take(shown).map(str::to_owned).collect();
    if total > shown {
        let more = tr_args(
            cx,
            "source-control-and-more",
            [("count", (total - shown).into())],
        );
        lines.push(more.to_string());
    }
    lines.join("\n")
}
