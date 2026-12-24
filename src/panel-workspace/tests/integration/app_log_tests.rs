use std::sync::{Arc, Mutex};

use gpui::AppContext as _;
use hikari_panel_workspace::{LogSeverity, app_log};
use hikari_settings::WindowId;
use hikari_shell::{
    CommandRegistry, I18nEntity, LogNoticeRequest, ToastHandle, ToastHost, ToastLevel, log_line,
    log_notice, post_notice,
};

#[test]
fn every_notice_and_toast_is_in_the_one_app_log_once_and_only_notices_pop_toasts() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            let i18n = cx.new(|_| I18nEntity::bundled());
            let toasts = cx.new(|_| ToastHost::new(i18n));
            cx.set_global(ToastHandle(toasts.clone()));
            log_notice(cx, LogSeverity::Warning, "Fonts", "first");
            log_line(cx, LogSeverity::Info, "Shapes", "quiet");
            post_notice(
                cx,
                LogNoticeRequest::new(LogSeverity::Error, "Open", "second")
                    .details("why")
                    .window(WindowId(2)),
            );
            let log = app_log(cx);
            log.lock()
                .set_mask(Arc::new(|text| text.replace("s3cret", "•••")));
            post_notice(
                cx,
                LogNoticeRequest::new(LogSeverity::Info, "Save", "third s3cret")
                    .details("KEY=s3cret"),
            );

            let other_reader = app_log(cx);
            let mut store = other_reader.lock();
            let entries: Vec<_> = store
                .shown_entries()
                .iter()
                .map(|e| {
                    (
                        e.severity,
                        e.title.clone(),
                        e.text.clone(),
                        e.details.clone(),
                    )
                })
                .collect();
            assert_eq!(
                entries,
                vec![
                    (
                        LogSeverity::Warning,
                        "Fonts".into(),
                        "first".into(),
                        String::new()
                    ),
                    (
                        LogSeverity::Info,
                        "Shapes".into(),
                        "quiet".into(),
                        String::new()
                    ),
                    (
                        LogSeverity::Error,
                        "Open".into(),
                        "second".into(),
                        "why".into()
                    ),
                    (
                        LogSeverity::Info,
                        "Save".into(),
                        "third •••".into(),
                        "KEY=•••".into()
                    ),
                ]
            );
            let windows: Vec<_> = store
                .replay_notices()
                .into_iter()
                .map(|n| (n.text, n.window))
                .collect();
            assert_eq!(
                windows,
                vec![
                    ("first".into(), 0),
                    ("second".into(), 2),
                    ("third •••".into(), 0)
                ]
            );
            drop(store);
            assert_eq!(log.lock().error_count(), 1);

            let popped: Vec<_> = (1..=4)
                .filter_map(|id| toasts.read(cx).toast(id))
                .map(|t| {
                    (
                        t.level,
                        t.message.to_string(),
                        t.text.to_string(),
                        t.details,
                    )
                })
                .collect();
            assert_eq!(
                popped,
                vec![
                    (ToastLevel::Warning, "Fonts".into(), "first".into(), None),
                    (ToastLevel::Error, "Open".into(), "second".into(), Some(3)),
                    (
                        ToastLevel::Info,
                        "Save".into(),
                        "third s3cret".into(),
                        Some(4)
                    ),
                ]
            );

            toasts.update(cx, |toasts, cx| {
                toasts.push(ToastLevel::Error, "Not saved", None, cx);
                toasts.push_progress(ToastLevel::Info, "Opening", None, None, None, cx);
                toasts.set_enabled(false, cx);
                toasts.push_notice(ToastLevel::Info, "Settings", "unseen", cx);
            });
            let log = log.lock();
            let direct: Vec<_> = log
                .shown_entries()
                .iter()
                .skip(4)
                .map(|e| (e.severity, e.title.clone(), e.text.clone()))
                .collect();
            assert_eq!(
                direct,
                vec![
                    (LogSeverity::Error, String::new(), "Not saved".into()),
                    (LogSeverity::Info, "Settings".into(), "unseen".into()),
                ]
            );
            drop(log);

            toasts.update(cx, |toasts, cx| toasts.set_enabled(true, cx));
            let seen = Arc::new(Mutex::new(None));
            let captured = Arc::clone(&seen);
            cx.default_global::<CommandRegistry>().register_handler(
                "test.notice_action",
                move |args, _, _| {
                    *captured.lock().unwrap() = Some(args.clone());
                    Ok(serde_json::Value::Null)
                },
            );
            post_notice(
                cx,
                LogNoticeRequest::new(LogSeverity::Warning, "Export", "problem").action(
                    "hss-bar-show-problems",
                    "test.notice_action",
                    serde_json::json!({ "document": 7 }),
                ),
            );
            let button = toasts
                .read(cx)
                .toasts_in(WindowId(0))
                .last()
                .expect("action toast")
                .actions
                .first()
                .cloned()
                .expect("toast action button");
            assert_eq!(button.label_ftl, "hss-bar-show-problems");
            (button.action.expect("action callback"))(cx);
            assert_eq!(
                *seen.lock().unwrap(),
                Some(serde_json::json!({ "document": 7 }))
            );
        });
        Ok(())
    })
    .unwrap();
}
