use std::path::Path;

use gpui::App;
use hikari_i18n::{FluentArgs, I18n};
use hikari_shell::{I18nHandle, SettingsHandle, ToastHandle, ToastLevel};

/// One warning toast per settings file that couldn't be read at start, as qt-final's main window posts.
pub(crate) fn post_settings_file_problems(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let texts: Vec<String> = {
        let Some(store) = settings.read(cx).file_store() else {
            return;
        };
        store
            .problems()
            .iter()
            .map(|problem| {
                let mut args = FluentArgs::new();
                args.set("arg1", file_name(&problem.file));
                let id = match &problem.kept_as {
                    Some(kept) => {
                        args.set("arg2", file_name(kept));
                        "main-window-could-not-be-read-so-c892bb1b"
                    }
                    None => "main-window-could-not-be-read-so-0a519615",
                };
                format(id, &args, cx)
            })
            .collect()
    };
    if texts.is_empty() {
        return;
    }
    cx.defer(move |cx| {
        let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
            return;
        };
        toasts.update(cx, |host, cx| {
            for text in texts {
                host.push(ToastLevel::Warning, text, None, cx);
            }
        });
    });
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn format(id: &str, args: &FluentArgs<'_>, cx: &App) -> String {
    match cx.try_global::<I18nHandle>() {
        Some(i18n) => i18n.0.read(cx).format(id, args),
        None => I18n::bundled().format(id, args),
    }
}
