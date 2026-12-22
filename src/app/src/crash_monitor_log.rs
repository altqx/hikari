use futures::channel::oneshot;
use gpui::App;
use hikari_i18n::FluentArgs;
use hikari_os_hooks::CrashError;
use hikari_shell::{I18nHandle, LogSeverity, log_line};

pub fn log_failure(failure: oneshot::Receiver<CrashError>, cx: &mut App) {
    cx.spawn(async move |cx| {
        let Ok(err) = failure.await else {
            return;
        };
        cx.update(|cx| {
            let Some(i18n) = cx.try_global::<I18nHandle>().map(|h| h.0.clone()) else {
                return;
            };
            let i18n = i18n.read(cx);
            let mut args = FluentArgs::new();
            args.set("reason", err.to_string());
            let title = i18n.get("reports-crash-report").into_owned();
            let text = i18n.format("reports-crash-monitor-did-not-start", &args);
            log_line(cx, LogSeverity::Warning, title, text);
        });
    })
    .detach();
}
