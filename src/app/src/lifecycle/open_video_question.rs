use std::path::Path;

use gpui::App;

use super::dialog_window::{tr, tr_args};
use super::message_box::{DefaultButton, Message, Severity, ask};

fn file_name(path: &Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

/// qt-final's question for a video with a subtitle file of the same name; closing it means "Video only".
pub(crate) fn ask_open_both(
    subtitles: &Path,
    video: &Path,
    answered: impl FnOnce(bool, &mut App) + 'static,
    cx: &mut App,
) {
    let message = Message {
        id: "subtitlesFromVideoPrompt",
        severity: Severity::Info,
        title: tr(cx, "tabs-open-video"),
        text: tr_args(
            cx,
            "tabs-open-with-the-video",
            &[("arg1", file_name(subtitles))],
        ),
        detail: vec![tr_args(
            cx,
            "tabs-it-is-next-to-and",
            &[("arg1", file_name(video))],
        )],
        accept: tr(cx, "tabs-open-both"),
        reject: Some(tr(cx, "tabs-video-only")),
        default: DefaultButton::Accept,
        destructive: false,
    };
    ask(message, Box::new(answered), cx);
}
