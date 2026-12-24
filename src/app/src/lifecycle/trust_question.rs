use std::path::Path;

use gpui::App;
use hikari_vcs_panel::is_too_wide;

use super::dialog_window::{tr, tr_args};
use super::message_box::{DefaultButton, Message, Severity, ask};
use crate::projects;

/// Asks before `folder` is added to Settings › Trusted folders. Every button that offers trust comes here.
pub(crate) fn ask_to_trust(folder: &Path, cx: &mut App) {
    if projects::trusted(folder, cx) {
        return;
    }
    let mut detail = vec!["project-trust-runs", "project-trust-uses"];
    if is_too_wide(folder) {
        detail.push("project-trust-wide");
    }
    detail.push("project-trust-change-later");
    let name = ("folder", projects::display(folder));
    let message = Message {
        id: "trustFolder",
        severity: Severity::Warning,
        title: tr(cx, "project-trust-title"),
        text: tr_args(cx, "project-trust-question", &[name]),
        detail: detail.into_iter().map(|line| tr(cx, line)).collect(),
        accept: tr(cx, "project-trust-folder"),
        reject: Some(tr(cx, "documents-cancel")),
        default: DefaultButton::Reject,
        destructive: false,
    };
    let folder = folder.to_path_buf();
    let answered = move |yes: bool, cx: &mut App| {
        if yes {
            projects::trust(&folder, cx);
        }
    };
    ask(message, Box::new(answered), cx);
}
