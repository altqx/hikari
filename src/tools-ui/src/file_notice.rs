use std::path::PathBuf;
use std::sync::Arc;

use gpui::{App, SharedString};
use hikari_shell::{ToastButton, ToastHandle, ToastLevel};

pub(crate) fn post_file_notice(
    title: impl Into<SharedString>,
    text: impl Into<SharedString>,
    button: &'static str,
    file: PathBuf,
    cx: &mut App,
) {
    let Some(toasts) = cx.try_global::<ToastHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let show = ToastButton::new(
        button,
        Some(Arc::new(move |cx: &mut App| cx.reveal_path(&file))),
    );
    let (title, text) = (title.into(), text.into());
    toasts.update(cx, |toasts, cx| {
        toasts.push_notice_with_actions(ToastLevel::Success, title, text, vec![show], cx);
    });
}
