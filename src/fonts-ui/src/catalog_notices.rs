use std::path::Path;

use gpui::App;
use hikari_settings::FileProblem;
use hikari_shell::{LogNoticeRequest, LogSeverity, log_line, post_notice};

use crate::collector_view::{tr, tr_args};
use crate::tiered_catalogs::{FileNews, NotSaved};

/// Tells about catalogue files that were converted or damaged, as qt-final's `listFileReport` does.
pub(crate) fn post_file_news(news: Vec<FileNews>, cx: &mut App) {
    let title = tr(cx, "main-window-settings");
    for item in news {
        match item {
            FileNews::Converted { legacy, file } => {
                let legacy = file_name(&legacy);
                let text = tr_args(
                    cx,
                    "main-window-moved-to-the-old-file",
                    &[
                        ("arg1", legacy.clone()),
                        ("arg2", file_name(&file)),
                        ("arg3", format!("{legacy}.old")),
                    ],
                );
                log_line(cx, LogSeverity::Info, title.clone(), text);
            }
            FileNews::Damaged(problem) => {
                let id = if problem.kept_as.is_some() {
                    "main-window-could-not-be-read-so-a8394731"
                } else {
                    "main-window-could-not-be-read-so-c40a5a0d"
                };
                post_problem(&title, id, &problem, cx);
            }
            FileNews::Replaced(problem) => {
                let id = "main-window-could-not-be-read-so-fb9e1bb3";
                post_problem(&title, id, &problem, cx);
            }
            FileNews::NotSaved(not_saved) => post_not_saved(&not_saved, cx),
        }
    }
}

pub(crate) fn post_not_saved(NotSaved(file): &NotSaved, cx: &mut App) {
    let title = tr(cx, "main-window-settings");
    let id = "documents-could-not-be-saved-d32f0e79";
    let text = tr_args(cx, id, &[("arg1", file_name(file))]);
    let notice = LogNoticeRequest::new(LogSeverity::Warning, title, text)
        .details(file.display().to_string());
    post_notice(cx, notice);
}

pub(crate) fn post_external_folder_failed(folder: &str, cx: &mut App) {
    let title = tr(cx, "fonts-font-catalogues");
    let text = tr(cx, "fonts-cannot-load-external-font-folder");
    let notice = LogNoticeRequest::new(LogSeverity::Warning, title, text).details(folder);
    post_notice(cx, notice);
}

pub(crate) fn post_external_font_unreadable(file: &str, cx: &mut App) {
    let title = tr(cx, "fonts-font-catalogues");
    let name = file_name(Path::new(file));
    let text = tr_args(cx, "fonts-cannot-add-external-font-file", &[("arg1", name)]);
    let notice = LogNoticeRequest::new(LogSeverity::Warning, title, text).details(file);
    post_notice(cx, notice);
}

fn post_problem(title: &str, id: &str, problem: &FileProblem, cx: &mut App) {
    let kept_as = problem.kept_as.as_deref().map(file_name);
    let text = tr_args(
        cx,
        id,
        &[
            ("arg1", file_name(&problem.file)),
            ("arg2", kept_as.unwrap_or_default()),
        ],
    );
    let file = problem.file.display().to_string();
    let failure = &problem.failure;
    let place = if failure.line == 0 {
        file
    } else {
        tr_args(
            cx,
            "main-window-line-column",
            &[
                ("arg1", file),
                ("arg2", failure.line.to_string()),
                ("arg3", failure.column.to_string()),
            ],
        )
    };
    let notice = LogNoticeRequest::new(LogSeverity::Warning, title, text)
        .details(format!("{place}: {}", failure.message));
    post_notice(cx, notice);
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}
