use gpui::{App, SharedString};
use hikari_hss::{HssDiagnosticKind, ReadOnlyReason};
use hikari_hss_compile::ProblemKind;
use hikari_tools_ui::{diagnostic_text, file_text, generator_text};

use crate::lifecycle::dialog_window::{tr, tr_args};

/// Whether the result lacks something that the target could have held.
pub(crate) fn is_warning(kind: &ProblemKind) -> bool {
    !matches!(
        kind,
        ProblemKind::Source(HssDiagnosticKind::IncludeChaptersDropped { .. })
    )
}

pub(crate) fn problem_text(kind: &ProblemKind, cx: &App) -> SharedString {
    match kind {
        ProblemKind::Source(kind) => diagnostic_text(kind, cx),
        ProblemKind::File(error) => file_text(error, cx),
        ProblemKind::FileChanged(file) => with(cx, "hss-problem-file-changed", "file", file),
        ProblemKind::Generator(why) => generator_text(why, cx),
        ProblemKind::FontNotFound(name) => with(cx, "hss-problem-font-not-found", "name", name),
        ProblemKind::VideoNotRead(name) => with(cx, "hss-problem-video-not-read", "video", name),
        ProblemKind::IncludesNotLoaded => tr(cx, "hss-problem-unreadable"),
        ProblemKind::CannotCompile(reasons) => read_only_text(reasons, cx),
    }
}

pub(crate) fn read_only_text(reasons: &[ReadOnlyReason], cx: &App) -> SharedString {
    match reasons.first() {
        Some(ReadOnlyReason::HigherVersion(_) | ReadOnlyReason::HigherEngine(_)) => {
            tr(cx, "hss-problem-newer-version")
        }
        Some(ReadOnlyReason::UnknownRequiredFeature(name)) => {
            with(cx, "hss-problem-unknown-feature", "name", name)
        }
        Some(ReadOnlyReason::UnsupportedTextFormat(name)) => {
            with(cx, "hss-problem-text-format", "name", name)
        }
        Some(ReadOnlyReason::GitConflictMarkers) => tr(cx, "hss-problem-git-conflict"),
        Some(ReadOnlyReason::ParseErrors) | None => tr(cx, "hss-problem-unreadable"),
    }
}

fn with(cx: &App, key: &str, name: &str, value: &str) -> SharedString {
    tr_args(cx, key, &[(name, value.to_owned())])
}
