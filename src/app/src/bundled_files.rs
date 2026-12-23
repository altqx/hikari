use futures::channel::oneshot;
use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_settings::SeedReport;
use hikari_shell::{I18nHandle, LogSeverity, log_line};

/// Names the bundled files that were copied, removed or kept back, once the dictionaries are done.
pub(crate) fn log_seeded(
    automation: SeedReport,
    dictionaries: oneshot::Receiver<SeedReport>,
    cx: &mut App,
) {
    cx.spawn(async move |cx| {
        let seeded = automation.and(dictionaries.await.unwrap_or_default());
        cx.update(|cx| log(&seeded, cx));
    })
    .detach();
}

fn log(seeded: &SeedReport, cx: &mut App) {
    let Some(i18n) = cx.try_global::<I18nHandle>().map(|i18n| i18n.0.clone()) else {
        return;
    };
    let i18n = i18n.read(cx);
    let named = |id: &str, path: &String| {
        let mut args = FluentArgs::new();
        args.set("arg1", path.replace('/', std::path::MAIN_SEPARATOR_STR));
        i18n.format(id, &args)
    };
    let counted = |id: &str, count: usize| {
        let mut args = FluentArgs::new();
        args.set("count", count as i64);
        (count > 0).then(|| (LogSeverity::Info, i18n.format(id, &args)))
    };
    let kept = seeded.kept.iter().map(|path| {
        let text = named("main-window-kept-your-changed-the-new", path);
        (LogSeverity::Info, text)
    });
    let failed = seeded.failed.iter().map(|path| {
        let text = named("main-window-could-not-copy-the-bundled", path);
        (LogSeverity::Warning, text)
    });
    let removed = counted(
        "main-window-removed-bundled-file-s-this",
        seeded.removed.len(),
    );
    let copied = counted(
        "main-window-copied-bundled-file-s-into",
        seeded.copied.len() + seeded.updated.len(),
    );
    let lines: Vec<_> = kept.chain(failed).chain(removed).chain(copied).collect();
    let title = i18n.get("main-window-user-folder").into_owned();
    for (severity, text) in lines {
        log_line(cx, severity, title.clone(), text);
    }
}
