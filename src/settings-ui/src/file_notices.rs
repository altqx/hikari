use std::path::Path;

use gpui::App;
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::FileProblem;
use hikari_shell::{
    I18nHandle, LogNoticeRequest, LogSeverity, SettingsHandle, log_line, post_notice,
};

/// Tells the Log what opening the settings files did: moved from hikari.ini, unreadable files, ignored shortcuts.
pub(crate) fn report_settings_files(cx: &mut App) {
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let title = format("main-window-settings", &FluentArgs::new(), cx);
    let (moved, notices, ignored) = {
        let Some(store) = settings.read(cx).file_store() else {
            return;
        };
        let moved = store.files().converted().then(|| {
            let id = "main-window-your-settings-moved-from-hikari";
            format(id, &FluentArgs::new(), cx)
        });
        let notices: Vec<LogNoticeRequest> = store
            .problems()
            .iter()
            .map(|problem| LogNoticeRequest {
                severity: LogSeverity::Warning,
                title: title.clone(),
                text: problem_text(problem, cx),
                details: problem_details(problem, cx),
                window: None,
                action: None,
            })
            .collect();
        let ignored: Vec<String> = store
            .ignored()
            .iter()
            .map(|i| ignored_text(i, cx))
            .collect();
        (moved, notices, ignored)
    };
    if let Some(moved) = moved {
        log_line(cx, LogSeverity::Info, title.clone(), moved);
    }
    for notice in notices {
        post_notice(cx, notice);
    }
    for text in ignored {
        log_line(cx, LogSeverity::Info, title.clone(), text);
    }
}

fn ignored_text(ignored: &str, cx: &App) -> String {
    let mut args = FluentArgs::new();
    args.set("arg1", ignored.to_owned());
    format("main-window-hotkeys-toml", &args, cx)
}

fn problem_text(problem: &FileProblem, cx: &App) -> String {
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
}

fn problem_details(problem: &FileProblem, cx: &App) -> String {
    let file = file_name(&problem.file);
    let failure = &problem.failure;
    let place = if failure.line == 0 {
        file
    } else {
        let mut args = FluentArgs::new();
        args.set("arg1", file);
        args.set("arg2", failure.line as i64);
        args.set("arg3", failure.column as i64);
        format("main-window-line-column", &args, cx)
    };
    format!("{place}: {}", failure.message)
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
