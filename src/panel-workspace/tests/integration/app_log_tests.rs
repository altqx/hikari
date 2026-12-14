use hikari_panel_workspace::{LogSeverity, app_log};
use hikari_settings::WindowId;
use hikari_shell::{LogNoticeRequest, log_notice, post_notice};

#[test]
fn notices_reach_the_one_app_log_in_order_with_their_windows() {
    hikari_test_support::run_headless_no_gpu(|session| async move {
        session.update(|cx| {
            log_notice(cx, LogSeverity::Warning, "Fonts", "first");
            post_notice(
                cx,
                LogNoticeRequest::new(LogSeverity::Error, "Open", "second")
                    .details("why")
                    .window(WindowId(2)),
            );
            let log = app_log(cx);
            log_notice(cx, LogSeverity::Info, "Save", "third");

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
                    ("third".into(), 0)
                ]
            );
            drop(store);
            assert_eq!(log.lock().error_count(), 1);
        });
        Ok(())
    })
    .unwrap();
}
