use std::sync::Arc;

use gpui::AppContext as _;
use hikari_panel_workspace::{LogSeverity, app_log};
use hikari_settings::WindowId;
use hikari_shell::{
    I18nEntity, LogNoticeRequest, ToastHandle, ToastHost, ToastLevel, log_line, log_notice,
    post_notice,
};

#[test]
fn posts_reach_the_one_app_log_in_order_and_only_notices_pop_toasts() {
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
            log_notice(cx, LogSeverity::Info, "Save", "third");
            post_notice(
                cx,
                LogNoticeRequest::new(LogSeverity::Info, "Key", "is s3cret").details("KEY=s3cret"),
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
                        "third".into(),
                        String::new()
                    ),
                    (
                        LogSeverity::Info,
                        "Key".into(),
                        "is •••".into(),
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
                    ("third".into(), 0),
                    ("is •••".into(), 0)
                ]
            );
            drop(store);
            assert_eq!(log.lock().error_count(), 1);

            let popped: Vec<_> = (1..=4)
                .filter_map(|id| toasts.read(cx).toast(id))
                .map(|t| (t.level, t.message.to_string(), t.expires_at.is_some()))
                .collect();
            assert_eq!(
                popped,
                vec![
                    (ToastLevel::Warning, "Fonts: first".into(), false),
                    (ToastLevel::Error, "Open: second".into(), false),
                    (ToastLevel::Info, "Save: third".into(), true),
                ]
            );
        });
        Ok(())
    })
    .unwrap();
}
